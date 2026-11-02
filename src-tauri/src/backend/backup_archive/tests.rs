use super::*;

use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
use zip::{write::SimpleFileOptions, ZipWriter};

static FIXTURE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let sequence = FIXTURE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "nekobox-backup-archive-test-{}-{sequence}",
            std::process::id()
        ));
        fs::create_dir(&root).unwrap();
        Self {
            root: root.canonicalize().unwrap(),
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn limits() -> Limits {
    Limits::new(32, 64 * 1024 * 1024, 32 * 1024 * 1024)
}

fn digest(bytes: &[u8]) -> FileStamp {
    FileStamp {
        size_bytes: bytes.len() as u64,
        sha256: format!("{:x}", Sha256::digest(bytes)),
    }
}

fn zip64_extra(extra: &[u8]) -> Option<&[u8]> {
    let mut offset = 0;
    while offset + 4 <= extra.len() {
        let id = u16::from_le_bytes([extra[offset], extra[offset + 1]]);
        let size = usize::from(u16::from_le_bytes([extra[offset + 2], extra[offset + 3]]));
        offset += 4;
        if offset + size > extra.len() {
            return None;
        }
        if id == 0x0001 {
            return Some(&extra[offset..offset + size]);
        }
        offset += size;
    }
    None
}

fn u16_at(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(bytes[offset..offset + 2].try_into().unwrap())
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn u64_at(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())
}

fn partial_entries(parent: &Path) -> Vec<PathBuf> {
    fs::read_dir(parent)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.ends_with(".partial"))
        })
        .collect()
}

#[test]
fn small_entries_use_readable_zip64_headers() {
    let fixture = Fixture::new();
    let source = fixture.root.join("small.bin");
    let destination = fixture.root.join("small.zip");
    fs::write(&source, b"zip64-compatible").unwrap();
    write_archive(&destination, [Entry::file("small.bin", &source)], limits()).unwrap();

    let bytes = fs::read(&destination).unwrap();
    let mut archive = ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    let entry = archive.by_name("small.bin").unwrap();
    let size = entry.size();
    let compressed_size = entry.compressed_size();
    let local = usize::try_from(entry.header_start()).unwrap();
    let central = usize::try_from(entry.central_header_start()).unwrap();
    drop(entry);
    drop(archive);

    assert_eq!(&bytes[local..local + 4], b"PK\x03\x04");
    assert!(u16_at(&bytes, local + 4) >= 45);
    assert_eq!(u32_at(&bytes, local + 18), u32::MAX);
    assert_eq!(u32_at(&bytes, local + 22), u32::MAX);
    let local_name = usize::from(u16_at(&bytes, local + 26));
    let local_extra_len = usize::from(u16_at(&bytes, local + 28));
    let local_extra = local + 30 + local_name;
    let local_zip64 = zip64_extra(&bytes[local_extra..local_extra + local_extra_len]).unwrap();
    assert_eq!(local_zip64.len(), 16);
    assert_eq!(u64_at(local_zip64, 0), size);
    assert_eq!(u64_at(local_zip64, 8), compressed_size);

    assert_eq!(&bytes[central..central + 4], b"PK\x01\x02");
    assert!(u16_at(&bytes, central + 6) >= 45);
    assert_eq!(u32_at(&bytes, central + 20), u32::MAX);
    assert_eq!(u32_at(&bytes, central + 24), u32::MAX);
    let central_name = usize::from(u16_at(&bytes, central + 28));
    let central_extra_len = usize::from(u16_at(&bytes, central + 30));
    let central_extra = central + 46 + central_name;
    let central_zip64 =
        zip64_extra(&bytes[central_extra..central_extra + central_extra_len]).unwrap();
    assert_eq!(central_zip64.len(), 16);
    assert_eq!(u64_at(central_zip64, 0), size);
    assert_eq!(u64_at(central_zip64, 8), compressed_size);

    verify_archive(&destination, limits()).unwrap();
}

#[test]
fn streams_large_file_and_hashes_every_entry() {
    let fixture = Fixture::new();
    let large = fixture.root.join("large.bin");
    let mut output = File::create(&large).unwrap();
    let chunk = vec![0x5a; COPY_BUFFER];
    for _ in 0..512 {
        output.write_all(&chunk).unwrap();
    }
    output.sync_all().unwrap();
    drop(output);

    let json = br#"{"version":1}"#;
    let stamps = stamp_entries(
        [
            Entry::file("saves/large.bin", &large),
            Entry::bytes("data.json", json),
        ],
        Limits::new(4, 64 * 1024 * 1024, 40 * 1024 * 1024),
    )
    .unwrap();
    assert_eq!(stamps["data.json"], digest(json));
    let manifest = format!(
        r#"{{"format":1,"files":{{"saves/large.bin":{{"size":{},"sha256":"{}"}},"data.json":{{"size":{},"sha256":"{}"}}}}}}"#,
        stamps["saves/large.bin"].size_bytes,
        stamps["saves/large.bin"].sha256,
        stamps["data.json"].size_bytes,
        stamps["data.json"].sha256
    )
    .into_bytes();
    let destination = fixture.root.join("backup.gmbak");
    let info = write_archive(
        &destination,
        [
            Entry::file("saves/large.bin", &large),
            Entry::bytes("data.json", json),
            Entry::bytes("manifest.json", &manifest),
        ],
        Limits::new(4, 64 * 1024 * 1024, 40 * 1024 * 1024),
    )
    .unwrap();

    assert_eq!(
        info.entries["saves/large.bin"].size_bytes,
        512 * COPY_BUFFER as u64
    );
    assert_eq!(
        info.entries["data.json"],
        digest(json),
        "the JSON bytes must have a real SHA-256 stamp"
    );
    assert!(info.entries.contains_key("manifest.json"));
    assert_eq!(info, verify_archive(&destination, limits()).unwrap());
    assert!(destination.is_file());

    let extracted = fixture.root.join("extracted");
    let extracted_info =
        extract_to_staging(&destination, &extracted, Some(&info), limits()).unwrap();
    assert_eq!(extracted_info, info);
    assert_eq!(
        fs::metadata(extracted.join("saves/large.bin"))
            .unwrap()
            .len(),
        512 * COPY_BUFFER as u64
    );
    assert_eq!(fs::read(extracted.join("data.json")).unwrap(), json);
}

#[test]
fn rejects_truncated_and_corrupt_archives_without_outputs() {
    let fixture = Fixture::new();
    let source = fixture.root.join("source.txt");
    fs::write(&source, b"payload").unwrap();
    let valid = fixture.root.join("valid.zip");
    write_archive(&valid, [Entry::file("payload.txt", &source)], limits()).unwrap();

    let truncated = fixture.root.join("truncated.zip");
    let bytes = fs::read(&valid).unwrap();
    fs::write(&truncated, &bytes[..bytes.len() / 2]).unwrap();
    assert!(verify_archive(&truncated, limits()).is_err());

    let malformed = fixture.root.join("malformed.zip");
    fs::write(&malformed, b"not a zip archive").unwrap();
    assert!(verify_archive(&malformed, limits()).is_err());
    assert!(
        extract_to_staging(&malformed, &fixture.root.join("bad-output"), None, limits()).is_err()
    );
    assert!(!fixture.root.join("bad-output").exists());
    assert!(partial_entries(&fixture.root).is_empty());
}

#[test]
fn rejects_traversal_duplicates_and_symbolic_links() {
    let fixture = Fixture::new();
    let traversal = fixture.root.join("traversal.zip");
    write_manual_zip(&traversal, |writer| {
        writer
            .start_file("../escape.txt", SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"escape").unwrap();
    });
    assert!(verify_archive(&traversal, limits()).is_err());
    assert!(extract_to_staging(
        &traversal,
        &fixture.root.join("traversal-output"),
        None,
        limits()
    )
    .is_err());
    assert!(!fixture.root.join("traversal-output").exists());
    assert!(partial_entries(&fixture.root).is_empty());

    let duplicate = fixture.root.join("duplicate.zip");
    write_manual_zip(&duplicate, |writer| {
        for name in ["Same.txt", "same.txt"] {
            writer
                .start_file(name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"duplicate").unwrap();
        }
    });
    assert!(verify_archive(&duplicate, limits()).is_err());

    let symlink = fixture.root.join("symlink.zip");
    write_manual_zip(&symlink, |writer| {
        writer
            .add_symlink("link", "target", SimpleFileOptions::default())
            .unwrap();
    });
    assert!(verify_archive(&symlink, limits()).is_err());
}

#[cfg(unix)]
#[test]
fn rejects_symbolic_link_sources() {
    use std::os::unix::fs::symlink;

    let fixture = Fixture::new();
    let target = fixture.root.join("target.txt");
    let link = fixture.root.join("link.txt");
    fs::write(&target, b"target").unwrap();
    symlink(&target, &link).unwrap();

    let destination = fixture.root.join("backup.zip");
    assert!(write_archive(&destination, [Entry::file("link.txt", &link)], limits()).is_err());
    assert!(!destination.exists());
}

#[test]
fn failed_write_cleans_partial_files_and_never_publishes() {
    let fixture = Fixture::new();
    let source = fixture.root.join("source.txt");
    fs::write(&source, b"actual").unwrap();
    let destination = fixture.root.join("failed.zip");
    let wrong = FileStamp {
        size_bytes: 6,
        sha256: "0".repeat(64),
    };
    assert!(write_archive(
        &destination,
        [Entry::file_checked("source.txt", &source, wrong)],
        limits()
    )
    .is_err());
    assert!(!destination.exists());
    assert!(partial_entries(&fixture.root).is_empty());
}

#[test]
fn enforces_configured_per_file_and_total_limits() {
    let fixture = Fixture::new();
    let source = fixture.root.join("source.bin");
    fs::write(&source, vec![1_u8; 64]).unwrap();

    let per_file = fixture.root.join("per-file.zip");
    assert!(write_archive(
        &per_file,
        [Entry::file("source.bin", &source)],
        Limits::new(4, 1024, 63)
    )
    .is_err());
    assert!(!per_file.exists());

    let total = fixture.root.join("total.zip");
    assert!(write_archive(
        &total,
        [
            Entry::file("one.bin", &source),
            Entry::file("two.bin", &source),
        ],
        Limits::new(4, 100, 64)
    )
    .is_err());
    assert!(!total.exists());
}

fn write_manual_zip(path: &Path, build: impl FnOnce(&mut ZipWriter<File>)) {
    let mut writer = ZipWriter::new(File::create(path).unwrap());
    build(&mut writer);
    writer.finish().unwrap().sync_all().unwrap();
}
