//! Optional supplemental-data protocol layered beside core v3.
//!
//! The extension uses a sibling storage prefix and the existing object
//! transport. It never invokes a source-site adapter: received media can only be
//! obtained from the configured cloud storage, verified, and then published to
//! the local AssetStore.

use super::{
    snapshot_cache, storage_scope,
    transport::{file_hash, Storage, StorageConfig},
    Config, SyncReport,
};
use crate::{
    backend::{invalid, permission, Backend, Result, ServiceError},
    database::{
        assets::AssetAvailability,
        supplemental_sync::{
            SupplementalExtensionSnapshot, SupplementalMediaDescriptor, EXTENSION_SCHEMA_VERSION,
            EXTENSION_SUFFIX,
        },
    },
    domain::protocol::ErrorCode,
};
use image::{ImageFormat, ImageReader};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

const MAX_EXTENSION_SNAPSHOT_BYTES: u64 = 64 * 1024 * 1024;
const MAX_SUPPLEMENTAL_ASSET_BYTES: u64 = crate::backend::supplemental_media::MAX_IMAGE_BYTES;
const MAX_REMOTE_DEVICES: usize = 10_000;

pub(super) use super::AssetFailure;

#[derive(Debug, Default)]
pub(super) struct SupplementalSyncReport {
    pub uploaded: usize,
    pub downloaded: usize,
    pub snapshot_bytes: usize,
    pub failures: Vec<AssetFailure>,
    pub complete: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct AssetExpectation {
    media_type: String,
    size_bytes: u64,
}

trait RemoteStore {
    fn list_snapshots(&self) -> Result<Vec<String>>;
    fn download_object(&self, name: &str, partial: &Path, limit: u64) -> Result<u64>;
    fn put_snapshot(&self, name: &str, bytes: Vec<u8>) -> Result<()>;
    fn upload_asset(
        &self,
        backend: &Backend,
        scope: &str,
        name: &str,
        path: &Path,
        size: u64,
        hash: &str,
    ) -> Result<()>;
}

struct ProductionStore<'a> {
    storage: &'a Storage,
}

impl RemoteStore for ProductionStore<'_> {
    fn list_snapshots(&self) -> Result<Vec<String>> {
        self.storage.list()
    }

    fn download_object(&self, name: &str, partial: &Path, limit: u64) -> Result<u64> {
        self.storage.download_file(name, partial, limit)
    }

    fn put_snapshot(&self, name: &str, bytes: Vec<u8>) -> Result<()> {
        self.storage.put(name, bytes)
    }

    fn upload_asset(
        &self,
        backend: &Backend,
        scope: &str,
        name: &str,
        path: &Path,
        size: u64,
        hash: &str,
    ) -> Result<()> {
        self.storage
            .upload_file(backend, scope, name, path, size, hash)
    }
}

pub(super) fn synchronize(
    backend: &Backend,
    config: &Config,
    core_storage: &Storage,
    device_id: &str,
) -> Result<SupplementalSyncReport> {
    let storage_config = supplemental_storage_config(&config.storage)?;
    let storage = core_storage.sibling(&storage_config)?;
    let scope = storage_scope(&storage_config);
    let remote = ProductionStore { storage: &storage };
    synchronize_with_remote(backend, &remote, &scope, device_id, &config.device_name)
}

pub(super) fn merge_into_report(
    report: &mut SyncReport,
    result: Result<SupplementalSyncReport>,
    core_prefix: &str,
) {
    let supplemental_complete = match result {
        Ok(supplemental) => {
            report.uploaded = report.uploaded.saturating_add(supplemental.uploaded);
            report.downloaded = report.downloaded.saturating_add(supplemental.downloaded);
            report.snapshot_bytes = report
                .snapshot_bytes
                .saturating_add(supplemental.snapshot_bytes);
            report.failures.extend(supplemental.failures);
            supplemental.complete
        }
        Err(error) => {
            report.failures.push(AssetFailure {
                object: format!("{core_prefix}-{EXTENSION_SUFFIX}"),
                direction: "download".into(),
                size_bytes: None,
                code: error.0,
                reason: error.1.into(),
            });
            false
        }
    };
    report.deferred = report.failures.len();
    report.complete =
        report.failures.is_empty() && report.missing_fonts.is_empty() && supplemental_complete;
}

fn supplemental_storage_config(core: &StorageConfig) -> Result<StorageConfig> {
    let mut extension = core.clone();
    let prefix = core.prefix.trim().trim_matches('/');
    if prefix.is_empty() || prefix.len() > 480 {
        return Err(invalid("核心云同步前缀无法派生补充资料同级前缀。"));
    }
    extension.prefix = format!("{prefix}-{EXTENSION_SUFFIX}");
    Ok(extension)
}

fn synchronize_with_remote(
    backend: &Backend,
    remote: &dyn RemoteStore,
    scope: &str,
    device_id: &str,
    device_name: &str,
) -> Result<SupplementalSyncReport> {
    let mut report = SupplementalSyncReport::default();
    let directory = snapshot_cache(backend, scope)?;

    let prepared = {
        let mut database = backend.database()?;
        database.supplemental_sync_snapshot(scope, device_id, device_name)?
    };
    prepared.validate()?;

    let files = remote.list_snapshots()?;
    if files.len() > MAX_REMOTE_DEVICES {
        return Err(invalid("补充资料云端设备快照数量异常。"));
    }
    let mut remote_snapshots = Vec::new();
    let mut seen = BTreeSet::new();
    let mut block_publish = false;
    for file in files {
        let remote_device = match extension_device_from_name(&file) {
            Some(device) => device,
            None => {
                report.failures.push(failure(
                    &file,
                    "download",
                    None,
                    ErrorCode::InvalidResponse,
                    "补充资料扩展对象名称无效。",
                ));
                continue;
            }
        };
        if !seen.insert(remote_device.clone()) {
            report.failures.push(failure(
                &file,
                "download",
                None,
                ErrorCode::InvalidResponse,
                "同一设备存在多个补充资料扩展快照。",
            ));
            continue;
        }
        let partial = directory.join(format!("{file}.part"));
        let loaded = (|| -> Result<SupplementalExtensionSnapshot> {
            remote.download_object(&file, &partial, MAX_EXTENSION_SNAPSHOT_BYTES)?;
            let bytes =
                fs::read(&partial).map_err(|_| permission("无法读取已下载的补充资料设备快照。"))?;
            let snapshot: SupplementalExtensionSnapshot = serde_json::from_slice(&bytes)
                .map_err(|_| invalid("补充资料云端设备快照格式无效。"))?;
            if snapshot.schema_version != EXTENSION_SCHEMA_VERSION {
                return Err(invalid("补充资料云同步扩展版本不受支持，已保留本地数据。"));
            }
            snapshot.validate()?;
            if snapshot.device_id != remote_device {
                return Err(invalid("补充资料设备快照与文件名不一致。"));
            }
            Ok(snapshot)
        })();
        let _ = fs::remove_file(&partial);
        let _ = fs::remove_file(partial.with_extension("resume.json"));
        match loaded {
            Ok(snapshot) => remote_snapshots.push(snapshot),
            Err(error) => {
                if remote_device == device_id {
                    block_publish = true;
                }
                report.failures.push(service_failure(&file, error));
            }
        }
    }

    let expected = expected_assets(&prepared, &remote_snapshots)?;
    let mut confirmed = confirmed_markers(backend, scope, expected.keys())?;
    let mut local_ready = BTreeSet::new();
    for (hash, expectation) in &expected {
        let local = verify_local_asset(backend, hash, expectation)?;
        let remote_available = prepared_media(&prepared, hash)
            .chain(remote_media(&remote_snapshots, hash))
            .any(|media| media.remote_available);
        let marker = confirmed.contains(hash);
        let mut current_ready = local.is_some();
        if let Some((path, size)) = local {
            if !marker {
                let object = asset_object_name(hash, &expectation.media_type)?;
                match remote.upload_asset(backend, scope, &object, &path, size, hash) {
                    Ok(()) => {
                        confirmed.insert(hash.clone());
                        report.uploaded += 1;
                        if let Err(error) = put_asset_marker(backend, scope, hash) {
                            confirmed.remove(hash);
                            report.failures.push(service_failure(&object, error));
                        }
                    }
                    Err(error) => report.failures.push(service_failure(&object, error)),
                }
            }
        } else if remote_available || marker {
            let object = asset_object_name(hash, &expectation.media_type)?;
            let partial = directory.join(format!(".{}-{hash}.asset.part", safe_slot(scope)));
            let downloaded = (|| -> Result<()> {
                remote.download_object(&object, &partial, MAX_SUPPLEMENTAL_ASSET_BYTES)?;
                let size = file_hash(&partial)?.0;
                if size != expectation.size_bytes {
                    return Err(invalid("云端补充资料图片大小与快照描述不一致。"));
                }
                if file_hash(&partial)?.1 != *hash {
                    return Err(invalid("云端补充资料图片 SHA-256 校验失败。"));
                }
                if !valid_image_file(&partial, &expectation.media_type) {
                    return Err(invalid("云端补充资料不是有效且受支持的图片。"));
                }
                Ok(())
            })();
            match downloaded {
                Ok(()) => {
                    let imported = (|| -> Result<()> {
                        let imported = backend.assets.import_file(&partial)?;
                        if imported.sha256 != *hash || imported.size_bytes != expectation.size_bytes
                        {
                            return Err(invalid("补充资料图片发布校验失败。"));
                        }
                        backend.database()?.store_asset(
                            &backend.assets,
                            hash,
                            &imported.relative_path,
                            imported.size_bytes,
                            &expectation.media_type,
                            AssetAvailability::Available,
                        )?;
                        put_asset_marker(backend, scope, hash)?;
                        Ok(())
                    })();
                    match imported {
                        Ok(()) => {
                            confirmed.insert(hash.clone());
                            report.downloaded += 1;
                            current_ready = true;
                        }
                        Err(error) => report.failures.push(service_failure(&object, error)),
                    }
                }
                Err(error) => report.failures.push(service_failure(&object, error)),
            }
            let _ = fs::remove_file(&partial);
            let _ = fs::remove_file(partial.with_extension("resume.json"));
        } else {
            report.failures.push(failure(
                hash,
                "download",
                Some(expectation.size_bytes),
                ErrorCode::NotFound,
                "补充资料图片既不在本机，也未在云端声明为可用。",
            ));
        }
        if current_ready {
            local_ready.insert(hash.clone());
        }
    }

    let merged = {
        let mut database = backend.database()?;
        database.supplemental_sync_merge(
            scope,
            device_id,
            device_name,
            remote_snapshots,
            &confirmed,
        )?
    };
    merged.snapshot.validate()?;

    let object = extension_object_name(device_id)?;
    let bytes = serde_json::to_vec(&merged.snapshot)
        .map_err(|_| invalid("补充资料云同步设备快照无法序列化。"))?;
    if bytes.len() as u64 > MAX_EXTENSION_SNAPSHOT_BYTES {
        return Err(invalid("补充资料云同步设备快照超过 64 MiB 限制。"));
    }
    report.snapshot_bytes = bytes.len();
    if block_publish {
        report.failures.push(failure(
            &object,
            "upload",
            None,
            ErrorCode::InvalidResponse,
            "检测到当前设备的未知扩展格式，未覆盖云端扩展对象。",
        ));
    } else {
        if let Err(error) = remote.put_snapshot(&object, bytes) {
            report.failures.push(service_failure(&object, error));
        } else {
            report.uploaded += 1;
        }
    }

    add_missing_projection_failures(backend, device_id, &local_ready, &mut report.failures)?;
    report.complete = report.failures.is_empty();
    Ok(report)
}

fn expected_assets(
    prepared: &SupplementalExtensionSnapshot,
    remote: &[SupplementalExtensionSnapshot],
) -> Result<BTreeMap<String, AssetExpectation>> {
    let mut expected = BTreeMap::new();
    for media in prepared
        .documents
        .values()
        .flat_map(|document| document.media.iter())
        .chain(
            remote
                .iter()
                .flat_map(|snapshot| snapshot.documents.values())
                .flat_map(|document| document.media.iter()),
        )
    {
        let Some(hash) = &media.asset_sha256 else {
            continue;
        };
        let Some(media_type) = &media.media_type else {
            return Err(invalid("补充资料媒体资产缺少类型。"));
        };
        let Some(size_bytes) = media.size_bytes else {
            return Err(invalid("补充资料媒体资产缺少大小。"));
        };
        let expectation = AssetExpectation {
            media_type: media_type.clone(),
            size_bytes,
        };
        if let Some(previous) = expected.insert(hash.clone(), expectation.clone()) {
            if previous != expectation {
                return Err(invalid("同一补充资料哈希对应了不同媒体描述。"));
            }
        }
    }
    Ok(expected)
}

fn prepared_media<'a>(
    snapshot: &'a SupplementalExtensionSnapshot,
    hash: &'a str,
) -> impl Iterator<Item = &'a SupplementalMediaDescriptor> {
    snapshot
        .documents
        .values()
        .flat_map(|document| document.media.iter())
        .filter(move |media| media.asset_sha256.as_deref() == Some(hash))
}

fn remote_media<'a>(
    snapshots: &'a [SupplementalExtensionSnapshot],
    hash: &'a str,
) -> impl Iterator<Item = &'a SupplementalMediaDescriptor> {
    snapshots
        .iter()
        .flat_map(|snapshot| snapshot.documents.values())
        .flat_map(|document| document.media.iter())
        .filter(move |media| media.asset_sha256.as_deref() == Some(hash))
}

fn verify_local_asset(
    backend: &Backend,
    hash: &str,
    expectation: &AssetExpectation,
) -> Result<Option<(PathBuf, u64)>> {
    let database = backend.database()?;
    let (relative_path, size_bytes) = match database.get_asset(hash)? {
        Some(asset) => (asset.managed_relative_path, asset.size_bytes),
        None => (
            crate::backend::asset_store::AssetStore::managed_relative_path(hash)?,
            0,
        ),
    };
    let path = match backend.assets.resolve(&relative_path) {
        Ok(path) if path.is_file() => path,
        Ok(_) => return Ok(None),
        Err(error) if error.0 == ErrorCode::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let stamp = match backend.assets.verify(&relative_path, hash) {
        Ok(stamp) => stamp,
        Err(error) if matches!(error.0, ErrorCode::NotFound | ErrorCode::Conflict) => {
            return Ok(None)
        }
        Err(error) => return Err(error),
    };
    if stamp.size_bytes != expectation.size_bytes
        || (size_bytes != 0 && size_bytes != stamp.size_bytes)
        || !valid_image_file(&path, &expectation.media_type)
    {
        return Ok(None);
    }
    database.store_asset(
        &backend.assets,
        hash,
        &relative_path,
        stamp.size_bytes,
        &expectation.media_type,
        AssetAvailability::Available,
    )?;
    Ok(Some((path, stamp.size_bytes)))
}

fn confirmed_markers<'a>(
    backend: &Backend,
    scope: &str,
    hashes: impl Iterator<Item = &'a String>,
) -> Result<BTreeSet<String>> {
    let database = backend.database()?;
    let mut confirmed = BTreeSet::new();
    for hash in hashes {
        if database
            .setting::<bool>(&asset_marker_key(scope, hash))?
            .unwrap_or(false)
        {
            confirmed.insert(hash.clone());
        }
    }
    Ok(confirmed)
}

fn put_asset_marker(backend: &Backend, scope: &str, hash: &str) -> Result<()> {
    backend
        .database()?
        .put_setting(&asset_marker_key(scope, hash), &true)
}

fn asset_marker_key(scope: &str, hash: &str) -> String {
    format!("cloud_sync.supplemental.asset.{scope}.{hash}")
}

fn add_missing_projection_failures(
    backend: &Backend,
    device_id: &str,
    local_ready: &BTreeSet<String>,
    failures: &mut Vec<AssetFailure>,
) -> Result<()> {
    let projection = backend
        .database()?
        .supplemental_local_projection(device_id)?;
    let mut reported = failures
        .iter()
        .map(|failure| failure.object.clone())
        .collect::<BTreeSet<_>>();
    for media in projection
        .documents
        .into_iter()
        .flat_map(|document| document.media)
    {
        let ready = media
            .asset_sha256
            .as_ref()
            .is_some_and(|hash| local_ready.contains(hash))
            && media.local_url.is_some();
        if !ready && reported.insert(media.slot_key.clone()) {
            failures.push(failure(
                &media.slot_key,
                "download",
                None,
                ErrorCode::NotFound,
                "补充资料图片尚未在本机验证，离线资料仍不完整。",
            ));
        }
    }
    Ok(())
}

fn valid_image_file(path: &Path, media_type: &str) -> bool {
    let expected = match media_type {
        "image/jpeg" => ImageFormat::Jpeg,
        "image/png" => ImageFormat::Png,
        "image/webp" => ImageFormat::WebP,
        "image/gif" => ImageFormat::Gif,
        _ => return false,
    };
    crate::backend::supplemental_media::validate_image_file(path).is_ok()
        && ImageReader::open(path)
            .ok()
            .and_then(|r| r.with_guessed_format().ok())
            .is_some_and(|r| r.format() == Some(expected))
}

fn asset_object_name(hash: &str, media_type: &str) -> Result<String> {
    let extension =
        media_extension(media_type).ok_or_else(|| invalid("补充资料图片媒体类型不受支持。"))?;
    Ok(format!("supplemental-{hash}.{extension}"))
}

fn extension_object_name(device_id: &str) -> Result<String> {
    let parsed =
        uuid::Uuid::parse_str(device_id).map_err(|_| invalid("补充资料云同步设备标识无效。"))?;
    if parsed.to_string() != device_id {
        return Err(invalid("补充资料云同步设备标识格式不一致。"));
    }
    Ok(format!("{device_id}.{EXTENSION_SUFFIX}.json"))
}

fn extension_device_from_name(name: &str) -> Option<String> {
    let id = name
        .strip_suffix(".json")?
        .strip_suffix(&format!(".{EXTENSION_SUFFIX}"))?;
    let parsed = uuid::Uuid::parse_str(id).ok()?;
    (parsed.to_string() == id).then(|| parsed.to_string())
}

fn media_extension(media_type: &str) -> Option<&'static str> {
    match media_type {
        "image/jpeg" => Some("jpg"),
        "image/png" => Some("png"),
        "image/webp" => Some("webp"),
        "image/gif" => Some("gif"),
        _ => None,
    }
}

fn safe_slot(scope: &str) -> String {
    format!("{:x}", Sha256::digest(scope.as_bytes()))
}

fn failure(
    object: &str,
    direction: &str,
    size_bytes: Option<u64>,
    code: ErrorCode,
    reason: &'static str,
) -> AssetFailure {
    AssetFailure {
        object: object.to_owned(),
        direction: direction.to_owned(),
        size_bytes,
        code,
        reason: reason.to_owned(),
    }
}

fn service_failure(object: &str, error: ServiceError) -> AssetFailure {
    failure(object, "download", None, error.0, error.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::supplemental::{
        SupplementalKind, SupplementalMedia, SupplementalSnapshot,
    };
    use image::{Rgba, RgbaImage};
    use std::{
        collections::BTreeMap,
        path::PathBuf,
        sync::{
            atomic::{AtomicBool, AtomicUsize, Ordering},
            Mutex,
        },
    };

    const A: &str = "11111111-1111-4111-8111-111111111111";
    const B: &str = "22222222-2222-4222-8222-222222222222";
    const SCOPE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    struct Fixture {
        root: PathBuf,
        backend: Option<Backend>,
    }

    impl Fixture {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!(
                "nekobox-supplemental-sync-{name}-{}",
                crate::backend::id()
            ));
            fs::create_dir_all(&root).unwrap();
            let backend = Backend::open(root.join("data")).unwrap();
            Self {
                root,
                backend: Some(backend),
            }
        }

        fn backend(&self) -> &Backend {
            self.backend.as_ref().unwrap()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            drop(self.backend.take());
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[derive(Default)]
    struct FakeStore {
        objects: Mutex<BTreeMap<String, Vec<u8>>>,
        uploads: AtomicUsize,
        downloads: AtomicUsize,
        source_requests: AtomicUsize,
        fail_next_asset_download: AtomicBool,
    }

    impl FakeStore {
        fn object_names(&self) -> Vec<String> {
            self.objects
                .lock()
                .unwrap()
                .keys()
                .filter(|name| name.ends_with(&format!(".{EXTENSION_SUFFIX}.json")))
                .cloned()
                .collect()
        }

        fn fail_next_asset_download(&self) {
            self.fail_next_asset_download.store(true, Ordering::SeqCst);
        }
    }

    impl RemoteStore for FakeStore {
        fn list_snapshots(&self) -> Result<Vec<String>> {
            Ok(self.object_names())
        }

        fn download_object(&self, name: &str, partial: &Path, _limit: u64) -> Result<u64> {
            if name.starts_with("supplemental-")
                && self.fail_next_asset_download.swap(false, Ordering::SeqCst)
            {
                return Err(ServiceError(
                    ErrorCode::NetworkUnavailable,
                    "模拟云端图片下载失败。",
                ));
            }
            let bytes = self
                .objects
                .lock()
                .unwrap()
                .get(name)
                .cloned()
                .ok_or(ServiceError(ErrorCode::NotFound, "模拟云端对象不存在。"))?;
            if name.starts_with("supplemental-") {
                self.downloads.fetch_add(1, Ordering::SeqCst);
            }
            fs::write(partial, &bytes).unwrap();
            Ok(bytes.len() as u64)
        }

        fn put_snapshot(&self, name: &str, bytes: Vec<u8>) -> Result<()> {
            self.objects.lock().unwrap().insert(name.into(), bytes);
            Ok(())
        }

        fn upload_asset(
            &self,
            _backend: &Backend,
            _scope: &str,
            name: &str,
            path: &Path,
            size: u64,
            hash: &str,
        ) -> Result<()> {
            let bytes = fs::read(path).unwrap();
            let digest = format!("{:x}", Sha256::digest(&bytes));
            if bytes.len() as u64 != size || digest != hash {
                return Err(ServiceError(
                    ErrorCode::Conflict,
                    "模拟上传时本地图片已变化。",
                ));
            }
            self.objects.lock().unwrap().insert(name.into(), bytes);
            self.uploads.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    fn seed_snapshot_with_asset(fixture: &Fixture) -> String {
        let image_path = fixture.root.join("portrait.png");
        RgbaImage::from_pixel(2, 2, Rgba([12, 34, 56, 255]))
            .save(&image_path)
            .unwrap();
        let imported = fixture.backend().assets.import_file(&image_path).unwrap();
        fixture
            .backend()
            .database()
            .unwrap()
            .store_asset(
                &fixture.backend().assets,
                &imported.sha256,
                &imported.relative_path,
                imported.size_bytes,
                "image/png",
                AssetAvailability::Available,
            )
            .unwrap();
        let payload = serde_json::json!({
            "name": "Fixture",
            "source_url": "https://source.example/character/1"
        });
        let snapshot = SupplementalSnapshot {
            provider: "kun".into(),
            subject_type: "character".into(),
            subject_id: "1".into(),
            kind: SupplementalKind::CharacterDetail,
            variant: String::new(),
            payload: payload.clone(),
            result_state: "found".into(),
            fetched_at: "2026-11-01T00:00:00Z".into(),
            next_cursor: None,
        };
        let snapshot_id = fixture
            .backend()
            .database()
            .unwrap()
            .save_supplemental_snapshot(&snapshot, None, None, None)
            .unwrap();
        fixture
            .backend()
            .database()
            .unwrap()
            .save_supplemental_media(&[SupplementalMedia {
                snapshot_id: snapshot_id.clone(),
                content_revision: crate::database::supplemental::content_sha256(&payload).unwrap(),
                slot_key: "character:1:portrait".into(),
                semantic_role: "portrait".into(),
                source_url: "https://source.example/media/portrait.png".into(),
                asset_sha256: Some(imported.sha256.clone()),
                fetched_at: Some("2026-11-01T00:00:00Z".into()),
            }])
            .unwrap();
        imported.sha256
    }

    #[test]
    fn dual_device_failure_retry_converges_and_second_sync_transfers_zero_assets() {
        let source = Fixture::new("source");
        let target = Fixture::new("target");
        let hash = seed_snapshot_with_asset(&source);
        let remote = FakeStore::default();

        let first =
            synchronize_with_remote(source.backend(), &remote, SCOPE, A, "Device A").unwrap();
        assert!(first.complete);
        assert_eq!(remote.uploads.load(Ordering::SeqCst), 1);
        let cloud_snapshot = remote
            .objects
            .lock()
            .unwrap()
            .get(&format!("{A}.{EXTENSION_SUFFIX}.json"))
            .cloned()
            .unwrap();
        let cloud_snapshot = String::from_utf8(cloud_snapshot).unwrap();
        assert!(!cloud_snapshot.contains("libraryasset://"));
        assert!(!cloud_snapshot.contains("\"assets/"));

        remote.fail_next_asset_download();
        let failed =
            synchronize_with_remote(target.backend(), &remote, SCOPE, B, "Device B").unwrap();
        assert!(!failed.complete);
        assert!(failed
            .failures
            .iter()
            .any(|failure| failure.code == ErrorCode::NetworkUnavailable));
        let failed_projection = target
            .backend()
            .database()
            .unwrap()
            .supplemental_local_projection(B)
            .unwrap();
        assert!(failed_projection
            .documents
            .iter()
            .flat_map(|document| document.media.iter())
            .all(|media| media.local_url.is_none()));

        let retried =
            synchronize_with_remote(target.backend(), &remote, SCOPE, B, "Device B").unwrap();
        assert!(retried.complete);
        let local_projection = target
            .backend()
            .database()
            .unwrap()
            .supplemental_local_projection(B)
            .unwrap();
        let expected_local_url = format!("libraryasset://{hash}");
        assert!(local_projection
            .documents
            .iter()
            .flat_map(|document| document.media.iter())
            .all(|media| media.local_url.as_deref() == Some(expected_local_url.as_str())));
        let downloaded = remote.downloads.load(Ordering::SeqCst);
        let uploaded = remote.uploads.load(Ordering::SeqCst);

        let second =
            synchronize_with_remote(target.backend(), &remote, SCOPE, B, "Device B").unwrap();
        assert!(second.complete);
        assert_eq!(remote.downloads.load(Ordering::SeqCst), downloaded);
        assert_eq!(remote.uploads.load(Ordering::SeqCst), uploaded);
        assert_eq!(remote.source_requests.load(Ordering::SeqCst), 0);

        let asset = target
            .backend()
            .database()
            .unwrap()
            .get_asset(&hash)
            .unwrap()
            .unwrap();
        assert_eq!(asset.availability, AssetAvailability::Available);
        assert!(asset.managed_relative_path.starts_with("assets/"));
    }

    #[test]
    fn extension_error_clears_a_false_core_complete_result() {
        let mut report = SyncReport {
            games: 1,
            sessions: 0,
            collections: 0,
            records: 1,
            conflicts: 0,
            uploaded: 1,
            downloaded: 0,
            deferred: 0,
            snapshot_bytes: 1,
            published: true,
            phase: "published".into(),
            synced_at: "2026-11-01T00:00:00Z".into(),
            failures: Vec::new(),
            missing_fonts: Vec::new(),
            complete: true,
        };
        merge_into_report(
            &mut report,
            Err(ServiceError(
                ErrorCode::InvalidResponse,
                "模拟扩展协议失败。",
            )),
            "library",
        );
        assert!(!report.complete);
        assert_eq!(report.deferred, 1);
        assert_eq!(report.failures[0].object, "library-supplemental-v1");
    }
}
