//! Content-addressed cover assets shared through cloud sync.
//!
//! Only validated `covers/<sha256>.<ext>` cache entries are visible here. The
//! remote storage never receives arbitrary library paths or game-directory data.
use crate::{
    backend::{invalid, permission, scanner, Backend, Result, ServiceError},
    database::cloud_sync::Snapshot,
    domain::protocol::ErrorCode,
};
use image::{ImageFormat, ImageReader, Limits};
#[cfg(test)]
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use super::transport::Storage;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const MAX_COVER_BYTES: u64 = 512 * 1024 * 1024;
const MAX_COVER_EDGE: u32 = 16_384;
const MAX_COVER_PIXELS: u64 = 67_108_864;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CoverExtension {
    Jpg,
    Png,
    WebP,
    Gif,
}

impl CoverExtension {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "jpg" => Some(Self::Jpg),
            "png" => Some(Self::Png),
            "webp" => Some(Self::WebP),
            "gif" => Some(Self::Gif),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Jpg => "jpg",
            Self::Png => "png",
            Self::WebP => "webp",
            Self::Gif => "gif",
        }
    }

    fn image_format(self) -> ImageFormat {
        match self {
            Self::Jpg => ImageFormat::Jpeg,
            Self::Png => ImageFormat::Png,
            Self::WebP => ImageFormat::WebP,
            Self::Gif => ImageFormat::Gif,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct CoverRef {
    hash: String,
    extension: CoverExtension,
}

impl CoverRef {
    fn parse(path: &str) -> Result<Self> {
        let filename = path
            .strip_prefix("covers/")
            .ok_or_else(|| invalid("同步封面路径必须是 covers 目录中的内容寻址文件。"))?;
        if filename.contains('/') || filename.contains('\\') {
            return Err(invalid("同步封面路径不能包含子目录。"));
        }
        let (hash, extension) = filename
            .rsplit_once('.')
            .ok_or_else(|| invalid("同步封面路径缺少扩展名。"))?;
        if hash.len() != 64
            || !hash
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err(invalid("同步封面文件名必须是小写 SHA-256 哈希。"));
        }
        let extension = CoverExtension::parse(extension)
            .ok_or_else(|| invalid("同步封面只支持 JPG、PNG、WebP 或 GIF。"))?;
        Ok(Self {
            hash: hash.to_owned(),
            extension,
        })
    }

    fn remote_name(&self) -> String {
        format!("cover-{}.{}", self.hash, self.extension.as_str())
    }
}

fn local_cover_error() -> ServiceError {
    ServiceError(
        ErrorCode::NotFound,
        "引用的本地封面缓存已丢失或损坏，请重新刮削该条目后再同步。",
    )
}

fn invalid_remote_cover() -> ServiceError {
    ServiceError(
        ErrorCode::InvalidResponse,
        "原图已损坏、超过 512 MiB 或与文件名哈希不符，请检查文件后重试。",
    )
}

fn cover_directory(data_directory: &Path, create: bool) -> Result<Option<PathBuf>> {
    let directory = data_directory.join("covers");
    let metadata = match fs::symlink_metadata(&directory) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && !create => return Ok(None),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir(&directory).map_err(|_| permission("无法创建本地封面缓存目录。"))?;
            fs::symlink_metadata(&directory)
                .map_err(|_| permission("无法访问本地封面缓存目录。"))?
        }
        Err(_) => return Err(permission("无法访问本地封面缓存目录。")),
    };
    if scanner::linked(&metadata) || !metadata.is_dir() {
        return Err(permission("本地封面缓存目录不能是链接或特殊文件。"));
    }
    let canonical = directory
        .canonicalize()
        .map_err(|_| permission("无法访问本地封面缓存目录。"))?;
    let canonical_data = data_directory
        .canonicalize()
        .map_err(|_| permission("无法访问应用数据目录。"))?;
    if canonical.parent() != Some(canonical_data.as_path()) {
        return Err(permission("本地封面缓存目录越出了应用数据目录。"));
    }
    Ok(Some(canonical))
}

fn marker_key(scope: &str, cover: &CoverRef) -> String {
    format!("cloud_sync.asset.{scope}.{}", cover.hash)
}

fn upload_pending(b: &Backend, scope: &str, cover: &CoverRef) -> Result<bool> {
    Ok(!b
        .database()?
        .setting::<bool>(&marker_key(scope, cover))?
        .unwrap_or(false))
}

fn valid_scope(scope: &str) -> bool {
    (1..=128).contains(&scope.len())
        && scope
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssetFailure {
    pub object: String,
    pub direction: String,
    pub size_bytes: Option<u64>,
    pub code: ErrorCode,
    pub reason: String,
}

#[derive(Default)]
pub struct TransferSummary {
    pub uploaded: usize,
    pub downloaded: usize,
    pub failures: Vec<AssetFailure>,
    pub manifest: BTreeMap<String, crate::database::cloud_sync::AssetInfo>,
}

fn valid_image_file(path: &Path, cover: &CoverRef) -> bool {
    let open = || ImageReader::open(path).ok()?.with_guessed_format().ok();
    let Some(mut reader) = open() else {
        return false;
    };
    if reader.format() != Some(cover.extension.image_format()) {
        return false;
    }
    let Some((width, height)) = open().and_then(|reader| reader.into_dimensions().ok()) else {
        return false;
    };
    if width == 0
        || height == 0
        || width > MAX_COVER_EDGE
        || height > MAX_COVER_EDGE
        || u64::from(width) * u64::from(height) > MAX_COVER_PIXELS
    {
        return false;
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_COVER_EDGE);
    limits.max_image_height = Some(MAX_COVER_EDGE);
    limits.max_alloc = Some(512 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().is_ok()
}

fn checked_file(b: &Backend, cover: &CoverRef) -> Result<Option<(PathBuf, u64)>> {
    let Some(directory) = cover_directory(&b.data_directory, false)? else {
        return Ok(None);
    };
    let path = directory.join(format!("{}.{}", cover.hash, cover.extension.as_str()));
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(permission("无法读取本地原图。")),
    };
    if scanner::linked(&metadata) || !metadata.is_file() {
        return Err(permission("原图缓存不能是链接或特殊文件。"));
    }
    if metadata.len() > MAX_COVER_BYTES {
        return Err(invalid("原图超过 512 MiB 同步上限，请减小图片后重试。"));
    }
    if super::transport::file_hash(&path)?.1 != cover.hash || !valid_image_file(&path, cover) {
        return Ok(None);
    }
    Ok(Some((path, metadata.len())))
}

pub(super) fn retry_transfer(mut transfer: impl FnMut() -> Result<()>) -> Result<()> {
    for attempt in 0..3 {
        match transfer() {
            Err(error)
                if matches!(
                    error.0,
                    ErrorCode::NetworkUnavailable | ErrorCode::RateLimited
                ) && attempt < 2 =>
            {
                std::thread::sleep(Duration::from_millis(250 << attempt));
            }
            result => return result,
        }
    }
    unreachable!()
}

pub fn pending_manifest(b: &Backend, snapshot: &mut Snapshot, scope: &str) -> Result<()> {
    let mut manifest = BTreeMap::new();
    for path in snapshot.cover_paths() {
        let cover = CoverRef::parse(&path)?;
        let previous = snapshot.assets.get(&path);
        let size_bytes = fs::symlink_metadata(b.data_directory.join(&path))
            .ok()
            .filter(|metadata| metadata.is_file() && !scanner::linked(metadata))
            .map(|metadata| metadata.len())
            .or_else(|| previous.and_then(|asset| asset.size_bytes));
        let available = !upload_pending(b, scope, &cover)?
            || previous.is_some_and(|asset| asset.status == "available");
        manifest.insert(
            path,
            crate::database::cloud_sync::AssetInfo {
                size_bytes,
                sha256: cover.hash.clone(),
                remote_key: cover.remote_name(),
                variant: "original".into(),
                status: if available { "available" } else { "pending" }.into(),
            },
        );
    }
    snapshot.assets = manifest;
    Ok(())
}

/// Process all batches in this task. Validated object files and upload markers
/// are durable checkpoints, so retrying a failed queue skips finished objects.
pub fn synchronize(
    b: &Backend,
    storage: &Storage,
    snapshot: &Snapshot,
    scope: &str,
    remote_paths: &BTreeSet<String>,
    mut progress: impl FnMut(usize, usize, &str, &TransferSummary) -> Result<()>,
) -> Result<TransferSummary> {
    if !valid_scope(scope) {
        return Err(invalid("云同步资产作用域无效。"));
    }
    let mut covers = snapshot
        .cover_paths()
        .into_iter()
        .map(|path| {
            let size = fs::metadata(b.data_directory.join(&path))
                .ok()
                .map(|m| m.len())
                .or_else(|| {
                    snapshot
                        .assets
                        .get(&path)
                        .and_then(|asset| asset.size_bytes)
                })
                .unwrap_or(0);
            (size, path)
        })
        .collect::<Vec<_>>();
    covers.sort(); // Small objects finish before large originals.
    let total = covers.len();
    let mut summary = TransferSummary::default();
    for (index, (size, path)) in covers.into_iter().enumerate() {
        let cover = CoverRef::parse(&path)?;
        let name = cover.remote_name();
        progress(index, total, &name, &summary)?;
        let mut direction = "upload";
        let mut actual_size = (size > 0).then_some(size);
        let result = (|| -> Result<()> {
            let local = checked_file(b, &cover)?;
            if let Some((local, bytes)) = local {
                actual_size = Some(bytes);
                if upload_pending(b, scope, &cover)? {
                    retry_transfer(|| {
                        storage.upload_file(b, scope, &name, &local, bytes, &cover.hash)
                    })?;
                    b.database()?
                        .put_setting(&marker_key(scope, &cover), &true)?;
                    summary.uploaded += 1;
                }
            } else {
                direction = "download";
                if !remote_paths.contains(&path) {
                    return Err(local_cover_error());
                }
                let directory = cover_directory(&b.data_directory, true)?.unwrap();
                let partial = directory.join(format!(".sync-{scope}-{}.part", cover.hash));
                retry_transfer(|| {
                    actual_size = Some(storage.download_file(&name, &partial, MAX_COVER_BYTES)?);
                    Ok(())
                })?;
                if super::transport::file_hash(&partial)?.1 != cover.hash
                    || !valid_image_file(&partial, &cover)
                {
                    let _ = fs::remove_file(&partial);
                    return Err(invalid_remote_cover());
                }
                let _guard = b.cover_lock.lock().map_err(|_| {
                    ServiceError(ErrorCode::InternalError, "封面服务需要重新启动。")
                })?;
                let target = directory.join(format!("{}.{}", cover.hash, cover.extension.as_str()));
                if let Ok(metadata) = fs::symlink_metadata(&target) {
                    if scanner::linked(&metadata) || !metadata.is_file() {
                        return Err(permission("原图缓存不能是链接或特殊文件。"));
                    }
                    fs::remove_file(&target).map_err(|_| permission("无法替换损坏的原图缓存。"))?;
                }
                fs::rename(&partial, &target)
                    .map_err(|_| permission("无法原子保存已校验的原图。"))?;
                let _ = fs::remove_file(partial.with_extension("resume.json"));
                b.database()?
                    .put_setting(&marker_key(scope, &cover), &true)?;
                summary.downloaded += 1;
            }
            Ok(())
        })();
        let available = result.is_ok();
        if let Err(error) = result {
            summary.failures.push(AssetFailure {
                object: name.clone(),
                direction: direction.into(),
                size_bytes: actual_size,
                code: error.0,
                reason: error.1.into(),
            });
        }
        summary.manifest.insert(
            path,
            crate::database::cloud_sync::AssetInfo {
                size_bytes: actual_size,
                sha256: cover.hash,
                remote_key: name.clone(),
                variant: "original".into(),
                status: if available { "available" } else { "pending" }.into(),
            },
        );
        progress(index + 1, total, &name, &summary)?;
    }
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (PathBuf, Backend) {
        let root = std::env::temp_dir().join(format!("nekobox-assets-{}", crate::backend::id()));
        let b = Backend::open(root.join("data")).unwrap();
        (root, b)
    }

    #[test]
    fn cover_paths_reject_arbitrary_paths_and_use_fixed_object_names() {
        let hash = "a".repeat(64);
        let cover = CoverRef::parse(&format!("covers/{hash}.png")).unwrap();
        assert_eq!(cover.remote_name(), format!("cover-{hash}.png"));
        for path in [
            "/private/a.png",
            "covers/../a.png",
            "https://example.com/a.png",
            "covers/a.png",
        ] {
            assert!(CoverRef::parse(path).is_err());
        }
    }

    #[test]
    fn original_over_eight_mib_is_validated_without_downscaling() {
        let (root, b) = fixture();
        let png = super::super::e2e_tests::large_png();
        assert!(png.len() > 8 * 1024 * 1024);
        let cover = CoverRef {
            hash: format!("{:x}", Sha256::digest(&png)),
            extension: CoverExtension::Png,
        };
        let directory = cover_directory(&b.data_directory, true).unwrap().unwrap();
        let path = directory.join(format!("{}.png", cover.hash));
        fs::write(&path, &png).unwrap();
        assert_eq!(
            checked_file(&b, &cover).unwrap().unwrap().1,
            png.len() as u64
        );
        assert_eq!(fs::read(path).unwrap(), png);
        drop(b);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn corrupt_and_oversized_originals_have_explicit_outcomes() {
        let (root, b) = fixture();
        let cover = CoverRef {
            hash: "a".repeat(64),
            extension: CoverExtension::Png,
        };
        let directory = cover_directory(&b.data_directory, true).unwrap().unwrap();
        let path = directory.join(format!("{}.png", cover.hash));
        fs::write(&path, b"not an image").unwrap();
        assert!(checked_file(&b, &cover).unwrap().is_none());
        fs::File::create(&path)
            .unwrap()
            .set_len(MAX_COVER_BYTES + 1)
            .unwrap();
        let error = checked_file(&b, &cover).unwrap_err();
        assert!(error.1.contains("512 MiB"));
        drop(b);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn linked_cover_directory_is_rejected() {
        let (root, b) = fixture();
        let outside = root.join("outside");
        fs::create_dir(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, b.data_directory.join("covers")).unwrap();
        assert!(cover_directory(&b.data_directory, true).is_err());
        drop(b);
        fs::remove_dir_all(root).unwrap();
    }
}
