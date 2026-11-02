use super::*;
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(1);

struct Fixture {
    base: PathBuf,
    root: PathBuf,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let id = NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!(
            "nekobox-asset-store-{}-{id}-{name}",
            std::process::id()
        ));
        let root = base.join("data");
        fs::create_dir_all(&root).unwrap();
        Self { base, root }
    }

    fn store(&self) -> AssetStore {
        AssetStore::new(&self.root).unwrap()
    }

    fn source(&self, bytes: &[u8]) -> PathBuf {
        let path = self.base.join("source.bin");
        fs::write(&path, bytes).unwrap();
        path
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn managed_files(root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(root.join("assets")) else {
        return Vec::new();
    };
    entries.map(|entry| entry.unwrap().path()).collect()
}

#[test]
fn import_is_streamed_content_addressed_and_deduplicated() {
    let fixture = Fixture::new("dedup");
    let bytes = vec![0x5a; 3 * COPY_BUFFER_BYTES + 17];
    let expected = format!("{:x}", Sha256::digest(&bytes));
    let source = fixture.source(&bytes);
    let store = fixture.store();

    let first = store.import_file(&source).unwrap();
    let second = store.import_file(&source).unwrap();

    assert!(first.published);
    assert!(!second.published);
    assert_eq!(first.sha256, expected);
    assert_eq!(second.sha256, expected);
    assert_eq!(first.relative_path, format!("assets/{expected}"));
    assert_eq!(first.size_bytes, bytes.len() as u64);
    assert_eq!(
        store.verify_managed(&expected).unwrap(),
        AssetStamp {
            sha256: expected.clone(),
            size_bytes: bytes.len() as u64,
        }
    );
    assert_eq!(
        managed_files(&fixture.root),
        vec![fixture.root.join("assets").join(&expected)]
    );
    assert_eq!(fs::read(&source).unwrap(), bytes);
}

#[test]
fn mismatched_existing_target_fails_without_overwriting_or_leaking_temp() {
    let fixture = Fixture::new("mismatch");
    let bytes = b"verified source bytes";
    let source = fixture.source(bytes);
    let store = fixture.store();
    let imported = store.import_file(&source).unwrap();
    let target = fixture.root.join(
        imported
            .relative_path
            .replace('/', std::path::MAIN_SEPARATOR_STR),
    );
    fs::write(&target, b"corrupt target").unwrap();

    let error = store.import_file(&source).unwrap_err();

    assert_eq!(error.0, ErrorCode::Conflict);
    assert_eq!(fs::read(&target).unwrap(), b"corrupt target");
    assert_eq!(fs::read(&source).unwrap(), bytes);
    assert!(managed_files(&fixture.root).iter().all(|path| !path
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with(".import-")));
    assert!(store.verify_managed(&imported.sha256).is_err());
}

#[test]
fn relative_paths_cannot_escape_or_pass_through_links() {
    let fixture = Fixture::new("escape");
    let store = fixture.store();
    for relative in [
        "../outside",
        "covers/../../outside",
        "/absolute",
        "C:/absolute",
        "covers\\..\\outside",
    ] {
        assert!(store.resolve(relative).is_err(), "{relative}");
    }

    #[cfg(unix)]
    {
        let outside = fixture.base.join("outside");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("image.png"), b"outside").unwrap();
        std::os::unix::fs::symlink(&outside, fixture.root.join("covers")).unwrap();
        let error = store.resolve("covers/image.png").unwrap_err();
        assert_eq!(error.0, ErrorCode::PermissionDenied);
    }
}

#[test]
fn existing_resource_directories_can_be_validated_without_being_moved() {
    let fixture = Fixture::new("legacy");
    let bytes = b"legacy cover";
    let hash = format!("{:x}", Sha256::digest(bytes));
    let relative = format!("covers/{hash}.png");
    let path = fixture.root.join("covers").join(format!("{hash}.png"));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, bytes).unwrap();
    let store = fixture.store();

    let registered = store.register_existing(&relative, Some(&hash)).unwrap();

    assert_eq!(registered.relative_path, relative);
    assert_eq!(registered.sha256, hash);
    assert_eq!(registered.size_bytes, bytes.len() as u64);
    assert!(!registered.published);
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert!(!fixture.root.join("assets").exists());

    fs::write(&path, b"changed").unwrap();
    let error = store
        .register_existing(&relative, Some(&registered.sha256))
        .unwrap_err();
    assert_eq!(error.0, ErrorCode::Conflict);
}

#[test]
fn rename_fallback_publishes_and_deduplicates_without_hard_links() {
    let fixture = Fixture::new("rename-success");
    let bytes = b"fallback publication";
    let expected = format!("{:x}", Sha256::digest(bytes));
    let source = fixture.source(bytes);
    let mut store = fixture.store();
    store.test_publish = TestPublish::RenameOnly;

    let first = store.import_file(&source).unwrap();
    let second = store.import_file(&source).unwrap();

    assert!(first.published);
    assert!(!second.published);
    assert_eq!(first.sha256, expected);
    assert_eq!(
        fs::read(fixture.root.join("assets").join(&expected)).unwrap(),
        bytes
    );
    assert_eq!(
        managed_files(&fixture.root),
        vec![fixture.root.join("assets").join(&expected)]
    );
}

#[test]
fn rename_fallback_preserves_a_mismatched_existing_target() {
    let fixture = Fixture::new("rename-conflict");
    let bytes = b"source for rename conflict";
    let expected = format!("{:x}", Sha256::digest(bytes));
    let target = fixture.root.join("assets").join(&expected);
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::write(&target, b"different existing bytes").unwrap();
    let source = fixture.source(bytes);
    let mut store = fixture.store();
    store.test_publish = TestPublish::RenameOnly;

    let error = store.import_file(&source).unwrap_err();

    assert_eq!(error.0, ErrorCode::Conflict);
    assert_eq!(fs::read(&target).unwrap(), b"different existing bytes");
    assert_eq!(fs::read(&source).unwrap(), bytes);
    assert_eq!(managed_files(&fixture.root), vec![target]);
}

#[test]
fn injected_publish_failure_cleans_temp_without_publishing() {
    let fixture = Fixture::new("publish-error");
    let bytes = b"publish failure";
    let source = fixture.source(bytes);
    let mut store = fixture.store();
    store.test_publish = TestPublish::Fail;

    let error = store.import_file(&source).unwrap_err();

    assert_eq!(error.0, ErrorCode::PermissionDenied);
    assert!(managed_files(&fixture.root).is_empty());
    assert_eq!(fs::read(&source).unwrap(), bytes);
}
