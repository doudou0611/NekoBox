use super::{
    client::Service,
    types::{
        upload_complete_body, upload_reservation_body, AssetDownload, AssetUploadComplete,
        AssetUploadReservation,
    },
};
use crate::backend::{permission, Backend, Result, ServiceError};
use crate::database::hosted_sync::{HostedSyncState, LocalAssetReference};
use crate::domain::protocol::ErrorCode;
use image::{ImageFormat, ImageReader};
use nekobox_account_sync_core::Record as AccountRecord;
use reqwest::Method;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

const MAX_MEDIA_BYTES: u64 = 16 * 1024 * 1024;
const MAX_MEDIA_EDGE: u32 = 16_384;
const MAX_MEDIA_PIXELS: u64 = 67_108_864;
const ASSET_PREFIX: &str = "nekobox-asset:";

#[derive(Debug, Clone)]
pub(crate) struct ReadyAsset {
    pub relative_path: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub media_type: &'static str,
}

#[derive(Debug, Default)]
pub(crate) struct MediaApplyReport {
    pub downloaded: usize,
    pub failures: Vec<String>,
}

pub(crate) fn upload_asset(
    service: &Service,
    backend: &Backend,
    state: &mut HostedSyncState,
    source: &str,
) -> Result<LocalAssetReference> {
    let ready = prepare_local_asset(backend, source)?;
    if let Some(asset_id) = state.asset_ids_by_hash.get(&ready.sha256) {
        if let Some(reference) = state.assets_by_id.get(asset_id) {
            return Ok(reference.clone());
        }
    }
    let bytes = fs::read(ready.relative_path_or_absolute(backend))
        .map_err(|_| permission("NekoBox 账号媒体文件无法读取。"))?;
    if bytes.len() as u64 != ready.size_bytes || sha256(&bytes) != ready.sha256 {
        return Err(ServiceError(
            ErrorCode::Conflict,
            "NekoBox 账号媒体在准备上传期间发生变化。",
        ));
    }
    let filename = Path::new(&ready.relative_path)
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| crate::backend::invalid("NekoBox 账号媒体文件名无效。"))?;
    let mut reservation_body =
        upload_reservation_body(filename, ready.media_type, &ready.sha256, ready.size_bytes);
    let category = if source.starts_with("assets/") {
        "supplemental"
    } else if Path::new(source).is_absolute() {
        "avatar"
    } else {
        "cover"
    };
    reservation_body["category"] = Value::String(category.into());
    let reservation: AssetUploadReservation =
        service.authorized_json(Method::POST, "/assets/uploads", Some(&reservation_body))?;
    if reservation.upload_id.trim().is_empty() {
        return Err(ServiceError(
            ErrorCode::InvalidResponse,
            "NekoBox 账号媒体上传申请缺少标识。",
        ));
    }
    let asset_id = match reservation.asset_id {
        Some(asset_id) if !asset_id.trim().is_empty() => asset_id,
        _ => {
            let upload_url = reservation.upload_url.as_deref().ok_or({
                ServiceError(
                    ErrorCode::InvalidResponse,
                    "NekoBox 账号媒体上传申请缺少签名地址。",
                )
            })?;
            service.send_signed_put(upload_url, &reservation.headers, bytes)?;
            let complete_body =
                upload_complete_body(&ready.sha256, ready.size_bytes, ready.media_type);
            let completed: AssetUploadComplete = service.authorized_json(
                Method::POST,
                &format!("/assets/uploads/{}/complete", reservation.upload_id),
                Some(&complete_body),
            )?;
            if completed.sha256 != ready.sha256 || completed.size_bytes != ready.size_bytes {
                return Err(ServiceError(
                    ErrorCode::Conflict,
                    "NekoBox 账号服务确认的媒体哈希或大小不一致。",
                ));
            }
            completed.asset_id
        }
    };
    if asset_id.trim().is_empty() || asset_id.len() > 512 {
        return Err(ServiceError(
            ErrorCode::InvalidResponse,
            "NekoBox 账号服务返回的媒体标识无效。",
        ));
    }
    let reference = LocalAssetReference {
        asset_id,
        sha256: ready.sha256,
        size_bytes: ready.size_bytes,
        relative_path: ready.relative_path,
        media_type: ready.media_type.into(),
        updated_at: crate::backend::now(),
    };
    state.remember_asset(reference.clone());
    crate::database::hosted_sync::save_state(&*backend.database()?, state)?;
    Ok(reference)
}

pub(crate) fn rewrite_for_upload(
    service: &Service,
    backend: &Backend,
    state: &mut HostedSyncState,
    snapshot: &crate::database::cloud_sync::Snapshot,
    records: &mut [AccountRecord],
) -> Result<Vec<String>> {
    let mut by_path = BTreeMap::new();
    let mut failures = Vec::new();
    for path in snapshot.cover_paths() {
        match upload_asset(service, backend, state, &path) {
            Ok(reference) => {
                by_path.insert(path, Some(reference.asset_id));
            }
            Err(error) => {
                by_path.insert(path, None);
                failures.push(format!("图片等待上传：{}", error.1));
            }
        }
    }
    for record in records {
        let record_key = record.key();
        for (name, field) in &mut record.fields {
            let key = format!("{record_key}:{name}");
            let waiting = by_path
                .iter()
                .any(|(path, id)| id.is_none() && field.value.to_string().contains(path));
            if waiting {
                state.pending_media.insert(key.clone(), field.value.clone());
            } else {
                state.pending_media.remove(&key);
            }
            rewrite_value(&mut field.value, &by_path);
            if waiting {
                field.value = state
                    .known
                    .get(&record_key)
                    .and_then(|r| r.fields.get(name))
                    .map(|f| f.value.clone())
                    .unwrap_or(Value::Null);
            }
        }
    }
    failures.sort();
    failures.dedup();
    Ok(failures)
}

pub(crate) fn rewrite_for_local(
    service: &Service,
    backend: &Backend,
    state: &mut HostedSyncState,
    records: &mut [AccountRecord],
) -> Result<MediaApplyReport> {
    let ids = records
        .iter()
        .flat_map(|record| record.fields.values())
        .flat_map(|field| collect_asset_ids(&field.value))
        .collect::<BTreeSet<_>>();
    let mut report = MediaApplyReport::default();
    let mut paths = BTreeMap::new();
    for asset_id in ids {
        match download_asset(service, backend, state, &asset_id) {
            Ok(reference) => {
                paths.insert(asset_id, cover_preview_path(backend, &reference)?);
                report.downloaded = report.downloaded.saturating_add(1);
            }
            Err(_) => report.failures.push(asset_id),
        }
    }
    for record in records {
        for field in record.fields.values_mut() {
            rewrite_local_value(&mut field.value, &paths);
        }
    }
    Ok(report)
}

pub(crate) fn prepare_local_asset(backend: &Backend, source: &str) -> Result<ReadyAsset> {
    let source_path = Path::new(source);
    let stamp = if source_path.is_absolute() {
        backend.assets.import_file(source_path)?
    } else {
        backend.assets.register_existing(source, None)?
    };
    if stamp.size_bytes == 0 || stamp.size_bytes > MAX_MEDIA_BYTES {
        return Err(crate::backend::invalid(
            "NekoBox 账号媒体必须大于 0 且不超过 16 MiB。",
        ));
    }
    let actual_path = backend.assets.resolve(&stamp.relative_path)?;
    let media_type = detect_media_type(&actual_path)?;
    if !matches!(
        media_type,
        "image/png" | "image/jpeg" | "image/webp" | "image/gif"
    ) {
        return Err(crate::backend::invalid(
            "NekoBox 账号媒体首版仅支持 PNG、JPEG、WebP 和 GIF 图片。",
        ));
    }
    let path = backend.assets.resolve(&stamp.relative_path)?;
    if !valid_image(&path, media_type) {
        return Err(ServiceError(
            ErrorCode::Conflict,
            "NekoBox 账号媒体内容无效、尺寸过大或扩展名不一致。",
        ));
    }
    Ok(ReadyAsset {
        relative_path: stamp.relative_path,
        sha256: stamp.sha256,
        size_bytes: stamp.size_bytes,
        media_type,
    })
}

pub(super) fn download_asset(
    service: &Service,
    backend: &Backend,
    state: &mut HostedSyncState,
    asset_id: &str,
) -> Result<LocalAssetReference> {
    if let Some(reference) = state.assets_by_id.get(asset_id).cloned() {
        let path = backend.assets.resolve(&reference.relative_path)?;
        if path.is_file()
            && fs::read(&path).ok().is_some_and(|bytes| {
                bytes.len() as u64 == reference.size_bytes && sha256(&bytes) == reference.sha256
            })
        {
            return Ok(reference);
        }
    }
    let descriptor: AssetDownload =
        service.authorized_json(Method::GET, &format!("/assets/{asset_id}/download"), None)?;
    if descriptor.asset_id != asset_id
        || descriptor.sha256.len() != 64
        || descriptor.size_bytes == 0
        || descriptor.size_bytes > MAX_MEDIA_BYTES
    {
        return Err(ServiceError(
            ErrorCode::InvalidResponse,
            "NekoBox 账号媒体下载响应无效。",
        ));
    }
    let media_type = descriptor
        .media_type
        .as_deref()
        .unwrap_or("application/octet-stream");
    if !matches!(
        media_type,
        "image/png" | "image/jpeg" | "image/webp" | "image/gif"
    ) {
        return Err(ServiceError(
            ErrorCode::InvalidResponse,
            "NekoBox 账号媒体类型不受支持。",
        ));
    }
    let bytes = service.send_signed_get(&descriptor.download_url, MAX_MEDIA_BYTES)?;
    if bytes.len() as u64 != descriptor.size_bytes || sha256(&bytes) != descriptor.sha256 {
        return Err(ServiceError(
            ErrorCode::Conflict,
            "NekoBox 账号媒体下载哈希或大小校验失败。",
        ));
    }
    let directory = backend.data_directory.join("nekobox-account-media");
    fs::create_dir_all(&directory)
        .map_err(|_| permission("无法创建 NekoBox 账号媒体临时目录。"))?;
    let temporary = directory.join(format!(".download-{}.part", crate::backend::id()));
    let write_result = (|| -> Result<()> {
        fs::write(&temporary, &bytes)
            .map_err(|_| permission("无法写入 NekoBox 账号媒体临时文件。"))?;
        Ok(())
    })();
    if let Err(error) = write_result {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    let extension = match media_type {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        _ => return Err(crate::backend::invalid("图片类型无效。")),
    };
    let covers = backend.data_directory.join("covers");
    fs::create_dir_all(&covers).map_err(|_| permission("封面目录无法创建。"))?;
    let relative = format!("covers/{}.{}", descriptor.sha256, extension);
    let final_path = backend.data_directory.join(&relative);
    fs::rename(&temporary, &final_path).map_err(|_| permission("下载图片无法发布。"))?;
    let imported = backend
        .assets
        .register_existing(&relative, Some(&descriptor.sha256));
    let _ = fs::remove_file(&temporary);
    let imported = imported?;
    if imported.sha256 != descriptor.sha256 || imported.size_bytes != descriptor.size_bytes {
        let _ = fs::remove_file(backend.assets.resolve(&imported.relative_path)?);
        return Err(ServiceError(
            ErrorCode::Conflict,
            "NekoBox 账号媒体发布后的哈希或大小不一致。",
        ));
    }
    let resolved = backend.assets.resolve(&imported.relative_path)?;
    if !valid_image(&resolved, media_type) {
        return Err(ServiceError(
            ErrorCode::Conflict,
            "NekoBox 账号下载媒体无法验证为有效图片。",
        ));
    }
    let reference = LocalAssetReference {
        asset_id: asset_id.into(),
        sha256: descriptor.sha256,
        size_bytes: descriptor.size_bytes,
        relative_path: imported.relative_path,
        media_type: media_type.into(),
        updated_at: crate::backend::now(),
    };
    state.remember_asset(reference.clone());
    crate::database::hosted_sync::save_state(&*backend.database()?, state)?;
    Ok(reference)
}

pub(super) fn cover_preview_path(
    backend: &Backend,
    reference: &LocalAssetReference,
) -> Result<String> {
    if reference.relative_path.starts_with("covers/") {
        return Ok(reference.relative_path.clone());
    }
    let extension = match reference.media_type.as_str() {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        _ => return Err(crate::backend::invalid("头像类型无效。")),
    };
    let relative = format!("covers/{}.{extension}", reference.sha256);
    let destination = backend.data_directory.join(&relative);
    if !destination.is_file() {
        fs::create_dir_all(backend.data_directory.join("covers"))
            .map_err(|_| permission("头像目录无法创建。"))?;
        fs::copy(
            backend.assets.resolve(&reference.relative_path)?,
            destination,
        )
        .map_err(|_| permission("头像预览无法创建。"))?;
    }
    Ok(relative)
}

impl ReadyAsset {
    fn relative_path_or_absolute(&self, backend: &Backend) -> PathBuf {
        backend.data_directory.join(&self.relative_path)
    }
}

fn rewrite_value(value: &mut Value, paths: &BTreeMap<String, Option<String>>) {
    match value {
        Value::String(text) => {
            if let Some(reference) = paths.get(text).cloned() {
                match reference {
                    Some(asset_id) => *text = format!("{ASSET_PREFIX}{asset_id}"),
                    None => *value = Value::Null,
                }
            } else if let Ok(mut encoded) = serde_json::from_str::<Value>(text) {
                rewrite_value(&mut encoded, paths);
                if let Ok(wire) = serde_json::to_string(&encoded) {
                    *text = wire;
                }
            }
        }
        Value::Array(values) => {
            for value in values {
                rewrite_value(value, paths);
            }
        }
        Value::Object(values) => {
            for value in values.values_mut() {
                rewrite_value(value, paths);
            }
        }
        _ => {}
    }
}

fn rewrite_local_value(value: &mut Value, paths: &BTreeMap<String, String>) {
    match value {
        Value::String(text) => {
            if let Some(asset_id) = text.strip_prefix(ASSET_PREFIX) {
                if let Some(path) = paths.get(asset_id) {
                    *text = path.clone();
                } else {
                    *value = Value::Null;
                }
            } else if let Ok(mut encoded) = serde_json::from_str::<Value>(text) {
                rewrite_local_value(&mut encoded, paths);
                if let Ok(local) = serde_json::to_string(&encoded) {
                    *text = local;
                }
            }
        }
        Value::Array(values) => {
            for value in values {
                rewrite_local_value(value, paths);
            }
        }
        Value::Object(values) => {
            for value in values.values_mut() {
                rewrite_local_value(value, paths);
            }
        }
        _ => {}
    }
}

fn collect_asset_ids(value: &Value) -> Vec<String> {
    let mut ids = Vec::new();
    match value {
        Value::String(text) => {
            if let Some(asset_id) = text.strip_prefix(ASSET_PREFIX) {
                ids.push(asset_id.into());
            } else if let Ok(encoded) = serde_json::from_str::<Value>(text) {
                ids.extend(collect_asset_ids(&encoded));
            }
        }
        Value::Array(values) => {
            for value in values {
                ids.extend(collect_asset_ids(value));
            }
        }
        Value::Object(values) => {
            for value in values.values() {
                ids.extend(collect_asset_ids(value));
            }
        }
        _ => {}
    }
    ids
}

fn detect_media_type(path: &Path) -> Result<&'static str> {
    let reader = ImageReader::open(path)
        .map_err(|_| permission("图片无法读取。"))?
        .with_guessed_format()
        .map_err(|_| crate::backend::invalid("图片格式无效。"))?;
    match reader.format() {
        Some(ImageFormat::Png) => Ok("image/png"),
        Some(ImageFormat::Jpeg) => Ok("image/jpeg"),
        Some(ImageFormat::WebP) => Ok("image/webp"),
        Some(ImageFormat::Gif) => Ok("image/gif"),
        _ => Err(crate::backend::invalid("图片类型不支持。")),
    }
}

fn valid_image(path: &Path, media_type: &str) -> bool {
    let expected = match media_type {
        "image/png" => ImageFormat::Png,
        "image/jpeg" => ImageFormat::Jpeg,
        "image/webp" => ImageFormat::WebP,
        "image/gif" => ImageFormat::Gif,
        _ => return false,
    };
    let Ok(reader) = ImageReader::open(path) else {
        return false;
    };
    let Ok(reader) = reader.with_guessed_format() else {
        return false;
    };
    if reader.format() != Some(expected) {
        return false;
    }
    let Ok((width, height)) = reader.into_dimensions() else {
        return false;
    };
    width > 0
        && height > 0
        && width <= MAX_MEDIA_EDGE
        && height <= MAX_MEDIA_EDGE
        && u64::from(width) * u64::from(height) <= MAX_MEDIA_PIXELS
}

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
