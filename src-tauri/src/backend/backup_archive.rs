//! Streaming ZIP storage for versioned backup containers.
//!
//! This module owns archive mechanics only. It does not define a backup schema,
//! interpret manifest contents, or handle credentials.

use super::{invalid, permission, saves::files, Result, ServiceError};
use publish::publish_no_replace;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

mod publish;

const COPY_BUFFER: usize = 64 * 1024;
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_entries: usize,
    pub max_total_bytes: u64,
    pub max_file_bytes: u64,
}

impl Limits {
    pub const fn new(max_entries: usize, max_total_bytes: u64, max_file_bytes: u64) -> Self {
        Self {
            max_entries,
            max_total_bytes,
            max_file_bytes,
        }
    }

    fn validate(self) -> Result<()> {
        if self.max_entries == 0
            || self.max_total_bytes == 0
            || self.max_file_bytes == 0
            || self.max_file_bytes > self.max_total_bytes
        {
            return Err(invalid("Backup archive limits are invalid."));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileStamp {
    pub size_bytes: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ArchiveInfo {
    pub size_bytes: u64,
    pub sha256: String,
    pub entries: BTreeMap<String, FileStamp>,
}

#[derive(Clone, Debug)]
pub enum EntrySource<'a> {
    File(&'a Path),
    Bytes(&'a [u8]),
}

#[derive(Clone, Debug)]
pub struct Entry<'a> {
    pub name: &'a str,
    pub source: EntrySource<'a>,
    pub expected: Option<FileStamp>,
}

impl<'a> Entry<'a> {
    pub fn file(name: &'a str, path: &'a Path) -> Self {
        Self {
            name,
            source: EntrySource::File(path),
            expected: None,
        }
    }

    pub fn file_checked(name: &'a str, path: &'a Path, expected: FileStamp) -> Self {
        Self {
            name,
            source: EntrySource::File(path),
            expected: Some(expected),
        }
    }

    pub fn bytes(name: &'a str, bytes: &'a [u8]) -> Self {
        Self {
            name,
            source: EntrySource::Bytes(bytes),
            expected: None,
        }
    }

    pub fn bytes_checked(name: &'a str, bytes: &'a [u8], expected: FileStamp) -> Self {
        Self {
            name,
            source: EntrySource::Bytes(bytes),
            expected: Some(expected),
        }
    }
}

/// Stream entries into a temporary ZIP beside `destination`.
///
/// The finished temporary archive is reopened and verified before it is
/// published without replacing an existing destination.
///
/// Filesystems without a no-replace rename are coordinated between NekoBox
/// publishers in the application process; writers that ignore that boundary
/// are unsupported.
pub fn write_archive<'a>(
    destination: &Path,
    entries: impl IntoIterator<Item = Entry<'a>>,
    limits: Limits,
) -> Result<ArchiveInfo> {
    limits.validate()?;
    let entries = entries.into_iter().collect::<Vec<_>>();
    validate_entry_list(&entries, limits)?;
    ensure_missing(destination)?;
    let parent = destination
        .parent()
        .filter(|value| !value.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    files::plain(parent)?;
    if !fs::metadata(parent).map_err(io_error)?.is_dir() {
        return Err(invalid(
            "Backup archive destination parent is not a directory.",
        ));
    }

    let (temporary, mut output) = create_temporary_file(parent)?;
    let mut cleanup = RemoveFileOnDrop::new(temporary.clone());
    // Package and per-file limits may exceed u32::MAX, so every entry reserves
    // ZIP64 fields even when this particular file is small.
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .large_file(true)
        .unix_permissions(0o600);
    let mut writer = ZipWriter::new(&mut output);
    let mut written = BTreeMap::new();
    let mut total = 0_u64;

    for entry in &entries {
        writer
            .start_file(entry.name, options)
            .map_err(archive_error)?;
        let stamp = match &entry.source {
            EntrySource::File(path) => write_file_entry(path, &mut writer, limits.max_file_bytes)?,
            EntrySource::Bytes(bytes) => {
                write_bytes_entry(bytes, &mut writer, limits.max_file_bytes)?
            }
        };
        total = total
            .checked_add(stamp.size_bytes)
            .ok_or_else(|| invalid("Backup archive size overflowed."))?;
        if total > limits.max_total_bytes {
            return Err(invalid("Backup archive expanded size exceeds its limit."));
        }
        ensure_expected(entry, &stamp)?;
        written.insert(entry.name.to_owned(), stamp);
    }
    writer
        .finish()
        .map_err(archive_error)?
        .sync_all()
        .map_err(io_error)?;
    drop(output);

    let verified = verify_archive(&temporary, limits)?;
    if verified.entries != written {
        return Err(invalid(
            "Backup archive verification did not match written entries.",
        ));
    }
    ensure_missing(destination)?;
    publish_no_replace(&temporary, destination)?;
    cleanup.disarm();
    Ok(verified)
}

/// Publish a complete archive already verified by this module without reading
/// it back into memory. The destination is never replaced.
pub(crate) fn publish_verified_archive(source: &Path, destination: &Path) -> Result<()> {
    files::ancestors(source)?;
    if !fs::metadata(source).map_err(io_error)?.is_file() {
        return Err(invalid(
            "Backup archive staging file is not a regular file.",
        ));
    }
    let parent = destination
        .parent()
        .filter(|value| !value.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    files::plain(parent)?;
    if !fs::metadata(parent).map_err(io_error)?.is_dir() {
        return Err(invalid(
            "Backup archive destination parent is not a directory.",
        ));
    }
    publish_no_replace(source, destination)
}

/// Hash entry sources before the caller serializes its versioned manifest.
///
/// The caller owns the manifest schema. It can serialize the returned stamps
/// as `manifest.json`, append that JSON with [`Entry::bytes`], and pass checked
/// copies of the payload entries to [`write_archive`].
pub fn stamp_entries<'a>(
    entries: impl IntoIterator<Item = Entry<'a>>,
    limits: Limits,
) -> Result<BTreeMap<String, FileStamp>> {
    limits.validate()?;
    let entries = entries.into_iter().collect::<Vec<_>>();
    validate_entry_list(&entries, limits)?;
    let mut stamps = BTreeMap::new();
    let mut total = 0_u64;
    for entry in &entries {
        let stamp = match &entry.source {
            EntrySource::File(path) => {
                files::ancestors(path)?;
                let before = fs::metadata(path).map_err(io_error)?;
                if !before.is_file() {
                    return Err(invalid("Backup archive source is not a regular file."));
                }
                if before.len() > limits.max_file_bytes {
                    return Err(invalid(
                        "Backup archive entry exceeds its source file size limit.",
                    ));
                }
                let stamp =
                    hash_reader(File::open(path).map_err(io_error)?, limits.max_file_bytes)?;
                let after = fs::metadata(path).map_err(io_error)?;
                if before.len() != stamp.size_bytes || after.len() != stamp.size_bytes {
                    return Err(invalid(
                        "Backup archive source file changed while it was hashed.",
                    ));
                }
                stamp
            }
            EntrySource::Bytes(bytes) => {
                let mut input = *bytes;
                hash_reader(&mut input, limits.max_file_bytes)?
            }
        };
        ensure_expected(entry, &stamp)?;
        total = total
            .checked_add(stamp.size_bytes)
            .ok_or_else(|| invalid("Backup archive size overflowed."))?;
        if total > limits.max_total_bytes {
            return Err(invalid("Backup archive expanded size exceeds its limit."));
        }
        stamps.insert(entry.name.to_owned(), stamp);
    }
    Ok(stamps)
}

/// Verify a ZIP and hash its decompressed entries without retaining file data.
pub fn verify_archive(path: &Path, limits: Limits) -> Result<ArchiveInfo> {
    limits.validate()?;
    files::ancestors(path)?;
    let metadata = fs::metadata(path).map_err(io_error)?;
    if !metadata.is_file() {
        return Err(invalid("Backup archive is not a regular file."));
    }
    let file = File::open(path).map_err(io_error)?;
    let mut archive = ZipArchive::new(file).map_err(archive_error)?;
    if archive.is_empty() {
        return Err(invalid("Backup archive contains no entries."));
    }
    if archive.len() > limits.max_entries {
        return Err(invalid("Backup archive contains too many entries."));
    }

    let mut entries = BTreeMap::new();
    let mut names = HashSet::new();
    let mut total = 0_u64;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(archive_error)?;
        let name = checked_entry_name(&mut entry, &mut names)?;
        let expected_size = entry.size();
        precheck_entry_size(&name, expected_size, total, limits)?;
        let stamp = hash_reader(&mut entry, limits.max_file_bytes)?;
        if stamp.size_bytes != expected_size {
            return Err(invalid(
                "Backup archive entry size does not match its header.",
            ));
        }
        total += stamp.size_bytes;
        entries.insert(name, stamp);
    }
    drop(archive);

    let file = File::open(path).map_err(io_error)?;
    let stamp = hash_reader(file, metadata.len())?;
    if stamp.size_bytes != metadata.len() {
        return Err(invalid(
            "Backup archive changed while it was being verified.",
        ));
    }
    Ok(ArchiveInfo {
        size_bytes: stamp.size_bytes,
        sha256: stamp.sha256,
        entries,
    })
}

/// Verify and extract a ZIP into a private sibling staging directory.
///
/// The staging directory is published to `destination` only after all entries
/// have been streamed, bounded, hashed, and checked, without replacing an
/// existing destination. `destination` must not already exist.
///
/// Filesystems without a no-replace rename use the same process-scoped
/// destination coordination as [`write_archive`].
pub fn extract_to_staging(
    archive_path: &Path,
    destination: &Path,
    expected: Option<&ArchiveInfo>,
    limits: Limits,
) -> Result<ArchiveInfo> {
    limits.validate()?;
    files::ancestors(archive_path)?;
    ensure_missing(destination)?;
    let parent = destination
        .parent()
        .filter(|value| !value.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    files::plain(parent)?;
    if !fs::metadata(parent).map_err(io_error)?.is_dir() {
        return Err(invalid("Backup extraction parent is not a directory."));
    }

    let temporary = create_temporary_directory(parent)?;
    let mut cleanup = RemoveDirectoryOnDrop::new(temporary.clone());
    let file = File::open(archive_path).map_err(io_error)?;
    let mut archive = ZipArchive::new(file).map_err(archive_error)?;
    if archive.is_empty() {
        return Err(invalid("Backup archive contains no entries."));
    }
    if archive.len() > limits.max_entries {
        return Err(invalid("Backup archive contains too many entries."));
    }

    let mut entries = BTreeMap::new();
    let mut names = HashSet::new();
    let mut total = 0_u64;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(archive_error)?;
        let name = checked_entry_name(&mut entry, &mut names)?;
        let expected_size = entry.size();
        precheck_entry_size(&name, expected_size, total, limits)?;
        let target = temporary.join(&name);
        let target_parent = target
            .parent()
            .ok_or_else(|| invalid("Backup archive entry path has no parent."))?;
        fs::create_dir_all(target_parent).map_err(io_error)?;
        files::ancestors(target_parent)?;
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
            .map_err(io_error)?;
        let stamp = copy_limited(&mut entry, &mut output, limits.max_file_bytes)?;
        output.sync_all().map_err(io_error)?;
        if stamp.size_bytes != expected_size {
            return Err(invalid(
                "Backup archive entry size does not match its header.",
            ));
        }
        total = total
            .checked_add(stamp.size_bytes)
            .ok_or_else(|| invalid("Backup archive expanded size overflowed."))?;
        if total > limits.max_total_bytes {
            return Err(invalid("Backup archive expanded size exceeds its limit."));
        }
        entries.insert(name, stamp);
    }
    drop(archive);

    let metadata = fs::metadata(archive_path).map_err(io_error)?;
    let archive_stamp = hash_reader(File::open(archive_path).map_err(io_error)?, metadata.len())?;
    if archive_stamp.size_bytes != metadata.len() {
        return Err(invalid(
            "Backup archive changed while it was being extracted.",
        ));
    }
    let info = ArchiveInfo {
        size_bytes: archive_stamp.size_bytes,
        sha256: archive_stamp.sha256,
        entries,
    };
    if expected.is_some_and(|value| value != &info) {
        return Err(invalid(
            "Backup archive verification did not match the expected report.",
        ));
    }

    ensure_missing(destination)?;
    publish_no_replace(&temporary, destination)?;
    cleanup.disarm();
    Ok(info)
}

fn validate_entry_list(entries: &[Entry<'_>], limits: Limits) -> Result<()> {
    if entries.is_empty() {
        return Err(invalid("Backup archive contains no entries."));
    }
    if entries.len() > limits.max_entries {
        return Err(invalid("Backup archive contains too many entries."));
    }
    let mut names = HashSet::new();
    let mut total = 0_u64;
    for entry in entries {
        validate_name(entry.name)?;
        if !names.insert(entry.name.to_lowercase()) {
            return Err(invalid("Backup archive contains duplicate entry names."));
        }
        if let Some(expected) = &entry.expected {
            validate_stamp(expected)?;
            total = total
                .checked_add(expected.size_bytes)
                .ok_or_else(|| invalid("Backup archive size overflowed."))?;
        }
    }
    if total > limits.max_total_bytes {
        return Err(invalid("Backup archive expanded size exceeds its limit."));
    }
    Ok(())
}

fn validate_name(name: &str) -> Result<()> {
    if !files::valid_name(name)
        || !Path::new(name)
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
    {
        return Err(invalid("Backup archive contains an unsafe entry path."));
    }
    Ok(())
}

fn validate_stamp(stamp: &FileStamp) -> Result<()> {
    if stamp.sha256.len() != 64 || !stamp.sha256.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(invalid("Backup archive expected hash is invalid."));
    }
    Ok(())
}

fn checked_entry_name(
    entry: &mut zip::read::ZipFile<'_, File>,
    names: &mut HashSet<String>,
) -> Result<String> {
    let name = entry.name().to_owned();
    validate_name(&name)?;
    if entry.is_dir() || entry.is_symlink() {
        return Err(invalid(
            "Backup archive contains a directory or symbolic link.",
        ));
    }
    if !names.insert(name.to_lowercase()) {
        return Err(invalid("Backup archive contains duplicate entry names."));
    }
    Ok(name)
}

fn precheck_entry_size(name: &str, size: u64, total: u64, limits: Limits) -> Result<()> {
    if size > limits.max_file_bytes {
        return Err(invalid("Backup archive entry exceeds its file size limit."));
    }
    if total
        .checked_add(size)
        .is_none_or(|value| value > limits.max_total_bytes)
    {
        return Err(invalid("Backup archive expanded size exceeds its limit."));
    }
    if name.is_empty() {
        return Err(invalid("Backup archive contains an empty entry name."));
    }
    Ok(())
}

fn write_file_entry(
    path: &Path,
    writer: &mut impl Write,
    max_file_bytes: u64,
) -> Result<FileStamp> {
    files::ancestors(path)?;
    let before = fs::metadata(path).map_err(io_error)?;
    if !before.is_file() {
        return Err(invalid("Backup archive source is not a regular file."));
    }
    if before.len() > max_file_bytes {
        return Err(invalid(
            "Backup archive entry exceeds its source file size limit.",
        ));
    }
    let mut input = File::open(path).map_err(io_error)?;
    let stamp = copy_limited(&mut input, writer, max_file_bytes)?;
    let after = fs::metadata(path).map_err(io_error)?;
    if after.len() != stamp.size_bytes || before.len() != stamp.size_bytes {
        return Err(invalid(
            "Backup archive source file changed while it was packed.",
        ));
    }
    Ok(stamp)
}

fn write_bytes_entry(
    bytes: &[u8],
    writer: &mut impl Write,
    max_file_bytes: u64,
) -> Result<FileStamp> {
    let mut input = bytes;
    copy_limited(&mut input, writer, max_file_bytes)
}

fn ensure_expected(entry: &Entry<'_>, actual: &FileStamp) -> Result<()> {
    if entry.expected.as_ref().is_some_and(|value| value != actual) {
        return Err(invalid(
            "Backup archive source does not match its expected stamp.",
        ));
    }
    Ok(())
}

fn hash_reader(reader: impl Read, limit: u64) -> Result<FileStamp> {
    copy_limited(reader, io::sink(), limit)
}

fn copy_limited(mut reader: impl Read, mut writer: impl Write, limit: u64) -> Result<FileStamp> {
    let mut hash = Sha256::new();
    let mut size = 0_u64;
    let mut buffer = [0_u8; COPY_BUFFER];
    loop {
        let read = match reader.read(&mut buffer) {
            Ok(value) => value,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(io_error(error)),
        };
        if read == 0 {
            break;
        }
        size = size
            .checked_add(read as u64)
            .ok_or_else(|| invalid("Backup archive size overflowed."))?;
        if size > limit {
            return Err(invalid("Backup archive entry exceeds its size limit."));
        }
        hash.update(&buffer[..read]);
        writer.write_all(&buffer[..read]).map_err(io_error)?;
    }
    Ok(FileStamp {
        size_bytes: size,
        sha256: format!("{:x}", hash.finalize()),
    })
}

fn ensure_missing(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(_) => Err(invalid("Backup archive destination already exists.")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(io_error(error)),
    }
}

fn create_temporary_file(parent: &Path) -> Result<(PathBuf, File)> {
    for _ in 0..128 {
        let path = parent.join(temporary_name("archive", "partial"));
        match OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => {
                if let Err(error) = set_private_permissions(&path, false) {
                    drop(file);
                    let _ = fs::remove_file(&path);
                    return Err(error);
                }
                return Ok((path, file));
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(io_error(error)),
        }
    }
    Err(permission("Could not allocate a temporary backup archive."))
}

fn create_temporary_directory(parent: &Path) -> Result<PathBuf> {
    for _ in 0..128 {
        let path = parent.join(temporary_name("extract", "partial"));
        match fs::create_dir(&path) {
            Ok(()) => {
                if let Err(error) = set_private_permissions(&path, true) {
                    let _ = fs::remove_dir(&path);
                    return Err(error);
                }
                return Ok(path);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(io_error(error)),
        }
    }
    Err(permission(
        "Could not allocate a temporary backup extraction directory.",
    ))
}

fn temporary_name(kind: &str, suffix: &str) -> String {
    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    format!(".nekobox-{kind}-{}-{sequence}.{suffix}", std::process::id())
}

fn set_private_permissions(path: &Path, directory: bool) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if directory { 0o700 } else { 0o600 };
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).map_err(io_error)?;
    }
    #[cfg(not(unix))]
    let _ = (path, directory);
    Ok(())
}

fn archive_error(error: zip::result::ZipError) -> ServiceError {
    match error {
        zip::result::ZipError::Io(error) => io_error(error),
        _ => invalid("Backup archive is invalid or truncated."),
    }
}

fn io_error(_: io::Error) -> ServiceError {
    permission("Backup archive could not be read or written.")
}

struct RemoveFileOnDrop(Option<PathBuf>);

impl RemoveFileOnDrop {
    fn new(path: PathBuf) -> Self {
        Self(Some(path))
    }

    fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for RemoveFileOnDrop {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = fs::remove_file(path);
        }
    }
}

struct RemoveDirectoryOnDrop(Option<PathBuf>);

impl RemoveDirectoryOnDrop {
    fn new(path: PathBuf) -> Self {
        Self(Some(path))
    }

    fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for RemoveDirectoryOnDrop {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = fs::remove_dir_all(path);
        }
    }
}

#[cfg(test)]
mod tests;
