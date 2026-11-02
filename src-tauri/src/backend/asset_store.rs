//! Managed, content-addressed asset files.
//!
//! Imports are copied into `assets/<sha256>` and verified before publication.
//! Existing files such as `covers/<sha256>.png` remain where they are and can be
//! registered without moving or deleting them.
use super::{invalid, permission, scanner, Result, ServiceError};
use crate::domain::protocol::ErrorCode;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, Weak},
};

const ASSET_DIRECTORY: &str = "assets";
const MAX_RELATIVE_BYTES: usize = 4096;
const MAX_RELATIVE_PARTS: usize = 32;
const MAX_PATH_PART_BYTES: usize = 240;
const COPY_BUFFER_BYTES: usize = 64 * 1024;

static PUBLISH_LOCKS: OnceLock<Mutex<HashMap<PathBuf, Weak<Mutex<()>>>>> = OnceLock::new();

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AssetStamp {
    pub sha256: String,
    pub size_bytes: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AssetRecord {
    pub relative_path: String,
    pub sha256: String,
    pub size_bytes: u64,
    /// True only when this call installed a new managed object.
    pub published: bool,
}

#[derive(Clone, Debug)]
pub struct AssetStore {
    root: PathBuf,
    #[cfg(test)]
    test_publish: TestPublish,
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum TestPublish {
    #[default]
    Normal,
    RenameOnly,
    Fail,
}

#[derive(Clone, Debug)]
struct TempFile {
    path: Option<PathBuf>,
}

impl TempFile {
    fn new(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }

    fn path(&self) -> &Path {
        self.path.as_deref().expect("temporary path is active")
    }

    fn remove(&mut self) -> Result<()> {
        let Some(path) = self.path.as_ref() else {
            return Ok(());
        };
        match fs::remove_file(path) {
            Ok(()) => {
                self.path = None;
                Ok(())
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                self.path = None;
                Ok(())
            }
            Err(_) => Err(permission("资源临时文件无法清理。")),
        }
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            let _ = fs::remove_file(path);
        }
    }
}

impl AssetStore {
    /// Open an existing absolute data root. Managed imports live in its
    /// `assets/` child; legacy resource paths can remain elsewhere below it.
    pub fn new(root: impl AsRef<Path>) -> Result<Self> {
        let requested = root.as_ref();
        if !requested.is_absolute() {
            return Err(ServiceError(
                ErrorCode::PathInvalid,
                "资源根目录必须是绝对路径。",
            ));
        }
        let metadata = fs::symlink_metadata(requested)
            .map_err(|_| ServiceError(ErrorCode::PathInvalid, "资源根目录不存在或无法访问。"))?;
        if scanner::linked(&metadata) || !metadata.is_dir() {
            return Err(permission("资源根目录不能是链接或特殊文件。"));
        }
        let root = requested
            .canonicalize()
            .map_err(|_| permission("资源根目录无法访问。"))?;
        Ok(Self {
            root,
            #[cfg(test)]
            test_publish: TestPublish::Normal,
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Resolve a normalized relative path below the trusted root. Existing
    /// path components and the final file may not be symbolic links or Windows
    /// reparse points. A missing final file is returned as an unresolved path.
    pub fn resolve(&self, relative_path: &str) -> Result<PathBuf> {
        validate_relative_path(relative_path)?;
        let parts = relative_path.split('/').collect::<Vec<_>>();
        let mut current = self.root.clone();
        for (index, part) in parts.iter().enumerate() {
            current.push(part);
            match fs::symlink_metadata(&current) {
                Ok(metadata) => {
                    if scanner::linked(&metadata) {
                        return Err(permission("资源路径不能包含符号链接或重解析点。"));
                    }
                    if index + 1 != parts.len() && !metadata.is_dir() {
                        return Err(ServiceError(
                            ErrorCode::PathInvalid,
                            "资源路径中的目录不存在。",
                        ));
                    }
                }
                Err(error)
                    if error.kind() == std::io::ErrorKind::NotFound && index + 1 == parts.len() =>
                {
                    return Ok(current);
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    return Err(ServiceError(ErrorCode::NotFound, "资源路径不存在。"));
                }
                Err(_) => return Err(permission("资源路径无法访问。")),
            }
        }
        let canonical = current
            .canonicalize()
            .map_err(|_| permission("资源路径无法访问。"))?;
        if canonical == self.root || !canonical.starts_with(&self.root) {
            return Err(ServiceError(
                ErrorCode::PathInvalid,
                "资源路径越出了受管根目录。",
            ));
        }
        Ok(canonical)
    }

    /// Copy one source file into the managed content-addressed directory.
    ///
    /// The source is read and hashed in fixed-size chunks. The temporary file
    /// is synced and re-hashed before a no-replace publication. Existing
    /// content is reused only after verification; differing target content is
    /// reported as a conflict and is never overwritten.
    pub fn import_file(&self, source: &Path) -> Result<AssetRecord> {
        let source_metadata =
            fs::symlink_metadata(source).map_err(|_| invalid("资源源文件不存在或无法访问。"))?;
        if scanner::linked(&source_metadata) || !source_metadata.is_file() {
            return Err(invalid("资源源文件必须是普通文件，不能是链接。"));
        }
        let mut input = File::open(source).map_err(|_| permission("资源源文件无法读取。"))?;
        if !input.metadata().is_ok_and(|metadata| metadata.is_file()) {
            return Err(invalid("资源源文件必须是普通文件。"));
        }

        let directory = self.ensure_asset_directory()?;
        let temporary_path = directory.join(format!(".import-{}.tmp", super::id()));
        let mut temporary = TempFile::new(temporary_path);
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(temporary.path())
            .map_err(|_| permission("资源临时文件无法创建。"))?;
        let stamp = copy_and_hash(&mut input, &mut output)?;
        output
            .sync_all()
            .map_err(|_| permission("资源临时文件无法同步。"))?;
        drop(output);

        let written = digest_file(temporary.path())?;
        if written != stamp {
            return Err(ServiceError(
                ErrorCode::Conflict,
                "资源临时文件校验失败，未发布。",
            ));
        }

        let relative_path = managed_relative_path(&stamp.sha256)?;
        let target = directory.join(&stamp.sha256);
        let published = self.publish_verified(&mut temporary, &target, &stamp)?;
        Ok(record(relative_path, stamp, published))
    }

    /// Stream-hash and size a file already stored below the trusted root.
    /// This is the compatibility helper for unmanaged legacy directories.
    pub fn register_existing(
        &self,
        relative_path: &str,
        expected_sha256: Option<&str>,
    ) -> Result<AssetRecord> {
        if let Some(expected) = expected_sha256 {
            validate_sha256(expected)?;
        }
        let path = self.resolve(relative_path)?;
        let stamp = digest_file(&path)?;
        if let Some(expected) = expected_sha256 {
            if stamp.sha256 != expected {
                return Err(ServiceError(
                    ErrorCode::Conflict,
                    "既有资源内容与登记哈希不匹配。",
                ));
            }
        }
        Ok(record(relative_path.to_owned(), stamp, false))
    }

    pub fn inspect(&self, relative_path: &str) -> Result<AssetStamp> {
        let path = self.resolve(relative_path)?;
        digest_file(&path)
    }

    pub fn verify(&self, relative_path: &str, expected_sha256: &str) -> Result<AssetStamp> {
        validate_sha256(expected_sha256)?;
        let stamp = self.inspect(relative_path)?;
        if stamp.sha256 != expected_sha256 {
            return Err(ServiceError(
                ErrorCode::Conflict,
                "资源路径内容与预期哈希不匹配。",
            ));
        }
        Ok(stamp)
    }

    pub fn verify_managed(&self, sha256: &str) -> Result<AssetStamp> {
        self.verify(&managed_relative_path(sha256)?, sha256)
    }

    pub fn managed_relative_path(sha256: &str) -> Result<String> {
        managed_relative_path(sha256)
    }

    fn publish_verified(
        &self,
        temporary: &mut TempFile,
        target: &Path,
        expected: &AssetStamp,
    ) -> Result<bool> {
        // Backend::open holds data/app.lock for the process lifetime. This
        // second, root-scoped lock serializes independently constructed stores
        // in this process so the POSIX rename fallback cannot replace a target
        // that another caller is publishing concurrently.
        let publication_lock = publish_lock_for(&self.root);
        let _publication = publication_lock
            .lock()
            .map_err(|_| ServiceError(ErrorCode::InternalError, "资源发布服务需要重新启动。"))?;
        if target_matches(target, expected)? {
            temporary.remove()?;
            return Ok(false);
        }

        #[cfg(test)]
        match self.test_publish {
            TestPublish::RenameOnly => {
                return publish_by_rename(temporary, target, expected);
            }
            TestPublish::Fail => return Err(permission("资源发布失败测试。")),
            TestPublish::Normal => {}
        }

        match fs::hard_link(temporary.path(), target) {
            Ok(()) => {
                temporary.remove()?;
                Ok(true)
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                if !target_matches(target, expected)? {
                    return Err(permission("资源目标无法检查。"));
                }
                temporary.remove()?;
                Ok(false)
            }
            // exFAT and some network shares allow normal file writes and
            // renames but reject hard links. The temporary file stays beside
            // the target, so rename is a same-filesystem atomic publication.
            Err(_) => publish_by_rename(temporary, target, expected),
        }
    }

    fn ensure_asset_directory(&self) -> Result<PathBuf> {
        let directory = self.root.join(ASSET_DIRECTORY);
        let metadata = match fs::symlink_metadata(&directory) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                match fs::create_dir(&directory) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                    Err(_) => return Err(permission("资源目录无法创建。")),
                }
                fs::symlink_metadata(&directory).map_err(|_| permission("资源目录无法访问。"))?
            }
            Err(_) => return Err(permission("资源目录无法访问。")),
        };
        if scanner::linked(&metadata) || !metadata.is_dir() {
            return Err(permission("资源目录不能是链接或特殊文件。"));
        }
        let canonical = directory
            .canonicalize()
            .map_err(|_| permission("资源目录无法访问。"))?;
        if canonical.parent() != Some(self.root.as_path()) {
            return Err(permission("资源目录越出了受管根目录。"));
        }
        Ok(canonical)
    }
}

fn publish_lock_for(root: &Path) -> Arc<Mutex<()>> {
    let registry = PUBLISH_LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut registry = registry
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    registry.retain(|_, lock| lock.strong_count() > 0);
    if let Some(lock) = registry.get(root).and_then(Weak::upgrade) {
        return lock;
    }
    let lock = Arc::new(Mutex::new(()));
    registry.insert(root.to_owned(), Arc::downgrade(&lock));
    lock
}

fn target_matches(target: &Path, expected: &AssetStamp) -> Result<bool> {
    let metadata = match fs::symlink_metadata(target) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(_) => return Err(permission("资源目标无法检查。")),
    };
    if scanner::linked(&metadata) || !metadata.is_file() {
        return Err(permission("资源目标不能是链接或特殊文件。"));
    }
    if digest_file(target)? != *expected {
        return Err(ServiceError(
            ErrorCode::Conflict,
            "资源目标已存在但内容不匹配。",
        ));
    }
    Ok(true)
}

fn publish_by_rename(
    temporary: &mut TempFile,
    target: &Path,
    expected: &AssetStamp,
) -> Result<bool> {
    // Windows rename refuses an existing target, while POSIX rename replaces it
    // atomically. The app lock and root-scoped mutex prevent application
    // processes from creating a target after this final check.
    if target_matches(target, expected)? {
        temporary.remove()?;
        return Ok(false);
    }
    match fs::rename(temporary.path(), target) {
        Ok(()) => {
            temporary.remove()?;
            Ok(true)
        }
        Err(_) => {
            if target_matches(target, expected)? {
                temporary.remove()?;
                Ok(false)
            } else {
                Err(permission("资源文件无法原子发布。"))
            }
        }
    }
}

pub fn sha256_reader(reader: &mut impl Read) -> Result<AssetStamp> {
    let mut hash = Sha256::new();
    let mut size_bytes = 0_u64;
    let mut buffer = [0_u8; COPY_BUFFER_BYTES];
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|_| permission("资源文件读取失败。"))?;
        if read == 0 {
            break;
        }
        size_bytes = size_bytes
            .checked_add(read as u64)
            .ok_or_else(|| invalid("资源文件大小超出支持范围。"))?;
        hash.update(&buffer[..read]);
    }
    Ok(AssetStamp {
        sha256: format!("{:x}", hash.finalize()),
        size_bytes,
    })
}

fn copy_and_hash(reader: &mut impl Read, writer: &mut impl Write) -> Result<AssetStamp> {
    let mut hash = Sha256::new();
    let mut size_bytes = 0_u64;
    let mut buffer = [0_u8; COPY_BUFFER_BYTES];
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|_| permission("资源源文件读取失败。"))?;
        if read == 0 {
            break;
        }
        writer
            .write_all(&buffer[..read])
            .map_err(|_| permission("资源临时文件写入失败。"))?;
        size_bytes = size_bytes
            .checked_add(read as u64)
            .ok_or_else(|| invalid("资源文件大小超出支持范围。"))?;
        hash.update(&buffer[..read]);
    }
    Ok(AssetStamp {
        sha256: format!("{:x}", hash.finalize()),
        size_bytes,
    })
}

fn digest_file(path: &Path) -> Result<AssetStamp> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|_| ServiceError(ErrorCode::NotFound, "资源文件不存在。"))?;
    if scanner::linked(&metadata) || !metadata.is_file() {
        return Err(permission("资源文件不能是链接或特殊文件。"));
    }
    let mut file = File::open(path).map_err(|_| permission("资源文件无法读取。"))?;
    if !file.metadata().is_ok_and(|metadata| metadata.is_file()) {
        return Err(permission("资源文件不能是链接或特殊文件。"));
    }
    sha256_reader(&mut file)
}

fn record(relative_path: String, stamp: AssetStamp, published: bool) -> AssetRecord {
    AssetRecord {
        relative_path,
        sha256: stamp.sha256,
        size_bytes: stamp.size_bytes,
        published,
    }
}

fn managed_relative_path(sha256: &str) -> Result<String> {
    validate_sha256(sha256)?;
    Ok(format!("{ASSET_DIRECTORY}/{sha256}"))
}

fn validate_sha256(value: &str) -> Result<()> {
    if value.len() != 64
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(ServiceError(
            ErrorCode::PathInvalid,
            "资源哈希必须是 64 位小写 SHA-256。",
        ));
    }
    Ok(())
}

fn validate_relative_path(value: &str) -> Result<()> {
    if value.is_empty()
        || value.len() > MAX_RELATIVE_BYTES
        || value.starts_with('/')
        || value.contains('\\')
        || value.chars().any(char::is_control)
    {
        return Err(ServiceError(ErrorCode::PathInvalid, "资源相对路径无效。"));
    }
    let parts = value.split('/').collect::<Vec<_>>();
    if parts.len() > MAX_RELATIVE_PARTS {
        return Err(ServiceError(
            ErrorCode::PathInvalid,
            "资源相对路径层级过深。",
        ));
    }
    for part in parts {
        let stem = part.split('.').next().unwrap_or("").to_ascii_uppercase();
        let windows_reserved = matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.chars().count() == 4
            && matches!(stem.chars().nth(3), Some('1'..='9' | '¹' | '²' | '³')));
        if part.is_empty()
            || part == "."
            || part == ".."
            || part.len() > MAX_PATH_PART_BYTES
            || part.ends_with(['.', ' '])
            || part.chars().any(|character| "<>:\"|?*".contains(character))
            || windows_reserved
        {
            return Err(ServiceError(
                ErrorCode::PathInvalid,
                "资源相对路径包含不安全的路径段。",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "asset_store/tests.rs"]
mod tests;
