//! Public supplemental image download, validation, registration and DTO projection.
use super::{http_retry, invalid, network, permission, scanner, Backend, Result};
use crate::database::assets::AssetAvailability;
use crate::database::supplemental::{content_sha256, SupplementalMedia, SupplementalSnapshot};
use crate::domain::protocol::ErrorCode;
use image::{ImageFormat, ImageReader, Limits};
use reqwest::redirect::Policy;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};

pub(crate) const MAX_IMAGE_BYTES: u64 = 20 * 1024 * 1024;
pub(crate) const MAX_IMAGE_EDGE: u32 = 8192;
pub(crate) const MAX_IMAGE_PIXELS: u64 = 32_000_000;
const SOURCE_ATTRIBUTION: &str = "鲲 Galgame Catalog";

#[derive(Debug, Clone)]
pub(crate) struct MediaSlot {
    pub slot_key: String,
    pub semantic_role: String,
    pub source_url: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SupplementalMediaDto {
    pub slot_key: String,
    pub asset_id: Option<String>,
    pub local_url: Option<String>,
    pub state: String,
    pub source_attribution: String,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct SupplementalMediaSummary {
    pub total: usize,
    pub ready: usize,
    pub missing: usize,
}

#[derive(Debug, Clone)]
pub(crate) struct SupplementalMediaProjection {
    pub media: Vec<SupplementalMediaDto>,
    pub summary: SupplementalMediaSummary,
}

struct TemporaryFile(PathBuf);

impl Drop for TemporaryFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn valid_source_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 20
        && value.bytes().all(|byte| byte.is_ascii_digit())
        && value.bytes().any(|byte| byte != b'0')
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn add_image(
    slots: &mut BTreeMap<String, MediaSlot>,
    source_id: &str,
    slot_prefix: &str,
    suffix: &str,
    semantic_role: &str,
    image: Option<&Value>,
) {
    if !valid_source_id(source_id) {
        return;
    }
    let Some(image) = image.filter(|value| value.is_object()) else {
        return;
    };
    if matches!(text(image, "sexual"), Some("explicit" | "sexual")) {
        return;
    }
    let slot_key = format!("{slot_prefix}:{source_id}:{suffix}");
    if slot_key.len() > 512 {
        return;
    }
    let source_url = text(image, "url")
        .filter(|url| url.len() <= 4096 && super::kun::trusted_image(url))
        .map(str::to_owned);
    slots.entry(slot_key.clone()).or_insert(MediaSlot {
        slot_key,
        semantic_role: semantic_role.into(),
        source_url,
    });
}

pub(crate) fn story_slots(payload: &Value) -> Vec<MediaSlot> {
    let mut slots = BTreeMap::new();
    for character in payload
        .get("characters")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(id) = text(character, "id").filter(|id| valid_source_id(id)) else {
            continue;
        };
        add_image(
            &mut slots,
            id,
            "character",
            "portrait",
            "portrait",
            character.get("image"),
        );
        add_image(
            &mut slots,
            id,
            "character",
            "figure",
            "figure",
            character.get("figure"),
        );
    }
    for relation in payload
        .get("relations")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(work) = relation.get("work").filter(|value| value.is_object()) else {
            continue;
        };
        let Some(id) = text(work, "id").filter(|id| valid_source_id(id)) else {
            continue;
        };
        add_image(
            &mut slots,
            id,
            "related-work",
            "cover",
            "cover",
            work.get("cover"),
        );
    }
    slots.into_values().collect()
}

pub(crate) fn character_slots(payload: &Value) -> Vec<MediaSlot> {
    let character = payload.get("character").unwrap_or(payload);
    let Some(id) = text(character, "id").filter(|id| valid_source_id(id)) else {
        return Vec::new();
    };
    let mut slots = BTreeMap::new();
    add_image(
        &mut slots,
        id,
        "character",
        "portrait",
        "portrait",
        character.get("image"),
    );
    add_image(
        &mut slots,
        id,
        "character",
        "figure",
        "figure",
        character.get("figure"),
    );
    slots.into_values().collect()
}

pub(crate) fn snapshot_media(
    backend: &Backend,
    snapshot: &SupplementalSnapshot,
    slots: &[MediaSlot],
) -> Result<SupplementalMediaProjection> {
    let revision = content_sha256(&snapshot.payload)?;
    let snapshot_id = crate::database::supplemental::supplemental_snapshot_id(
        &snapshot.provider,
        &snapshot.subject_type,
        &snapshot.subject_id,
        snapshot.kind,
        &snapshot.variant,
    );
    let stored = backend
        .database()?
        .supplemental_media_for_revision(&snapshot_id, &revision)?;
    let mut by_slot = stored
        .into_iter()
        .map(|item| (item.slot_key.clone(), item))
        .collect::<BTreeMap<_, _>>();
    let mut media = Vec::with_capacity(slots.len());
    let mut ready = 0;
    for slot in slots {
        let item = by_slot.remove(&slot.slot_key);
        let available = item
            .as_ref()
            .and_then(|item| item.asset_sha256.as_deref())
            .filter(|hash| {
                backend
                    .database()
                    .and_then(|database| database.get_asset(hash))
                    .ok()
                    .flatten()
                    .is_some_and(|asset| {
                        asset.availability == AssetAvailability::Available
                            && asset.managed_relative_path == format!("assets/{hash}")
                            && backend.assets.verify_managed(hash).is_ok()
                    })
            })
            .map(str::to_owned);
        if available.is_some() {
            ready += 1;
        }
        media.push(SupplementalMediaDto {
            slot_key: slot.slot_key.clone(),
            asset_id: available.clone(),
            local_url: available.as_deref().map(libraryasset_url),
            state: if available.is_some() {
                "available"
            } else {
                "missing"
            }
            .into(),
            source_attribution: SOURCE_ATTRIBUTION.into(),
        });
    }
    Ok(SupplementalMediaProjection {
        summary: SupplementalMediaSummary {
            total: media.len(),
            ready,
            missing: media.len().saturating_sub(ready),
        },
        media,
    })
}

pub(crate) fn prepare_media(
    backend: &Backend,
    snapshot: &SupplementalSnapshot,
    slots: &[MediaSlot],
) -> Result<Vec<SupplementalMedia>> {
    if slots.is_empty() {
        return Ok(Vec::new());
    }
    let revision = content_sha256(&snapshot.payload)?;
    let snapshot_id = crate::database::supplemental::supplemental_snapshot_id(
        &snapshot.provider,
        &snapshot.subject_type,
        &snapshot.subject_id,
        snapshot.kind,
        &snapshot.variant,
    );
    let existing = backend
        .database()?
        .supplemental_media_for_revision(&snapshot_id, &revision)?
        .into_iter()
        .map(|item| (item.slot_key.clone(), item))
        .collect::<BTreeMap<_, _>>();
    let mut result = Vec::with_capacity(slots.len());
    for slot in slots {
        let previous = existing.get(&slot.slot_key);
        let reusable = previous
            .filter(|item| slot.source_url.as_deref() == Some(item.source_url.as_str()))
            .and_then(|item| item.asset_sha256.as_deref())
            .filter(|hash| backend.assets.verify_managed(hash).is_ok())
            .map(str::to_owned);
        let asset_sha256 = if reusable.is_some() {
            reusable
        } else {
            prepare_slot(backend, slot)?
        };
        let Some(source_url) = slot.source_url.as_deref() else {
            continue;
        };
        result.push(SupplementalMedia {
            snapshot_id: snapshot_id.clone(),
            content_revision: revision.clone(),
            slot_key: slot.slot_key.clone(),
            semantic_role: slot.semantic_role.clone(),
            source_url: source_url.into(),
            fetched_at: asset_sha256.as_ref().map(|_| super::now()),
            asset_sha256,
        });
    }
    Ok(result)
}

fn prepare_slot(backend: &Backend, slot: &MediaSlot) -> Result<Option<String>> {
    let Some(url) = slot.source_url.as_deref() else {
        return Ok(None);
    };
    match download_url(backend, url).and_then(|path| register_download(backend, &path)) {
        Ok(hash) => Ok(Some(hash)),
        Err(error) if error.0 == ErrorCode::Cancelled => Err(error),
        Err(_) => Ok(None),
    }
}

#[cfg(test)]
thread_local! {
    static TEST_ENDPOINT: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

fn download_url(backend: &Backend, url: &str) -> Result<TemporaryFile> {
    if !super::kun::trusted_image(url) {
        return Err(invalid("补充图片来源不在允许的主机。"));
    }
    let http = network::builder()
        .timeout(Duration::from_secs(20))
        .redirect(Policy::none())
        .user_agent(concat!(
            "NekoBox/",
            env!("CARGO_PKG_VERSION"),
            " (supplemental media)"
        ))
        .build()
        .map_err(|_| {
            super::ServiceError(ErrorCode::NetworkUnavailable, "无法初始化补充图片下载。")
        })?;
    #[cfg(test)]
    let request_url = TEST_ENDPOINT
        .with(|endpoint| endpoint.borrow().clone())
        .ok_or(super::ServiceError(
            ErrorCode::NetworkUnavailable,
            "测试未配置媒体来源。",
        ))?;
    #[cfg(not(test))]
    let request_url = url.to_owned();
    let response = http_retry::send_checked(
        || {
            http.get(&request_url).header(
                reqwest::header::ACCEPT,
                "image/png,image/jpeg,image/webp,image/gif",
            )
        },
        || backend.ensure_search_active(),
    )?;
    if !response.status().is_success() {
        return Err(super::ServiceError(
            match response.status().as_u16() {
                401 | 403 => ErrorCode::PermissionDenied,
                404 => ErrorCode::NotFound,
                429 => ErrorCode::RateLimited,
                _ => ErrorCode::NetworkUnavailable,
            },
            "补充图片暂时无法获取。",
        ));
    }
    if response
        .content_length()
        .is_some_and(|length| length > MAX_IMAGE_BYTES)
    {
        return Err(invalid("补充图片超过大小限制。"));
    }
    let directory = media_staging_directory(backend)?;
    let temporary = TemporaryFile(directory.join(format!(".download-{}.tmp", super::id())));
    let mut output =
        File::create(&temporary.0).map_err(|_| permission("无法创建补充图片临时文件。"))?;
    let mut limited = response.take(MAX_IMAGE_BYTES + 1);
    let size = std::io::copy(&mut limited, &mut output)
        .map_err(|_| super::ServiceError(ErrorCode::NetworkUnavailable, "补充图片下载中断。"))?;
    output
        .sync_all()
        .map_err(|_| permission("无法同步补充图片临时文件。"))?;
    if size > MAX_IMAGE_BYTES {
        return Err(invalid("补充图片超过大小限制。"));
    }
    validate_image_file(&temporary.0)?;
    Ok(temporary)
}

fn media_staging_directory(backend: &Backend) -> Result<PathBuf> {
    let directory = backend.data_directory.join("assets");
    match fs::symlink_metadata(&directory) {
        Ok(metadata) if scanner::linked(&metadata) || !metadata.is_dir() => {
            return Err(permission("补充媒体暂存目录必须是普通目录。"));
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir(&directory).map_err(|_| permission("无法创建补充媒体暂存目录。"))?;
            let metadata = fs::symlink_metadata(&directory)
                .map_err(|_| permission("无法检查补充媒体暂存目录。"))?;
            if scanner::linked(&metadata) || !metadata.is_dir() {
                return Err(permission("补充媒体暂存目录必须是普通目录。"));
            }
        }
        Err(_) => return Err(permission("补充媒体暂存目录无法访问。")),
    }
    Ok(directory)
}

fn register_download(backend: &Backend, path: &TemporaryFile) -> Result<String> {
    let record = backend.assets.import_file(&path.0)?;
    let hash = record.sha256.clone();
    let format = ImageReader::open(&path.0)
        .map_err(|_| invalid("补充图片无法读取。"))?
        .with_guessed_format()
        .map_err(|_| invalid("补充图片格式无效。"))?
        .format()
        .ok_or_else(|| invalid("补充图片格式无效。"))?;
    backend.database()?.store_asset(
        &backend.assets,
        &hash,
        &record.relative_path,
        record.size_bytes,
        format.to_mime_type(),
        AssetAvailability::Available,
    )?;
    Ok(hash)
}

pub(crate) fn validate_image_file(path: &Path) -> Result<(u32, u32)> {
    let metadata = fs::metadata(path).map_err(|_| invalid("补充图片临时文件无法检查。"))?;
    if !metadata.is_file() {
        return Err(invalid("补充图片必须是普通文件。"));
    }
    if metadata.len() > MAX_IMAGE_BYTES {
        return Err(invalid("补充图片超过大小限制。"));
    }
    let format_reader = ImageReader::open(path)
        .map_err(|_| invalid("补充图片无法读取。"))?
        .with_guessed_format()
        .map_err(|_| invalid("无法识别补充图片格式。"))?;
    if !matches!(
        format_reader.format(),
        Some(ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP | ImageFormat::Gif)
    ) {
        return Err(invalid("补充图片格式必须是 PNG、JPEG、WebP 或 GIF。"));
    }
    let (width, height) = format_reader
        .into_dimensions()
        .map_err(|_| invalid("补充图片已损坏或无法读取尺寸。"))?;
    if width == 0
        || height == 0
        || width > MAX_IMAGE_EDGE
        || height > MAX_IMAGE_EDGE
        || u64::from(width) * u64::from(height) > MAX_IMAGE_PIXELS
    {
        return Err(invalid("补充图片尺寸超过限制。"));
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_EDGE);
    limits.max_image_height = Some(MAX_IMAGE_EDGE);
    limits.max_alloc = Some(192 * 1024 * 1024);
    let mut reader = ImageReader::open(path)
        .map_err(|_| invalid("补充图片无法读取。"))?
        .with_guessed_format()
        .map_err(|_| invalid("无法识别补充图片格式。"))?;
    reader.limits(limits);
    let _decoded = reader
        .decode()
        .map_err(|_| invalid("补充图片已损坏或超过解码限制。"))?;
    Ok((width, height))
}

fn libraryasset_url(hash: &str) -> String {
    #[cfg(target_os = "windows")]
    {
        format!("http://libraryasset.localhost/{hash}")
    }
    #[cfg(not(target_os = "windows"))]
    {
        format!("libraryasset://localhost/{hash}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downloads_registers_and_reuses_validated_media_offline() {
        use std::io::{Read, Write};
        let root = std::env::temp_dir().join(format!("neko-media-download-{}", super::super::id()));
        let backend = Backend::open(root.join("data")).unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/image", listener.local_addr().unwrap());
        let mut image = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(2, 3)
            .write_to(&mut image, ImageFormat::Png)
            .unwrap();
        let bytes = image.into_inner();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                let mut byte = [0u8];
                stream.read_exact(&mut byte).unwrap();
                request.push(byte[0]);
            }
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                bytes.len()
            )
            .unwrap();
            stream.write_all(&bytes).unwrap();
        });
        let snapshot = SupplementalSnapshot {
            provider: "kun".into(),
            subject_type: "work".into(),
            subject_id: "517".into(),
            kind: crate::database::supplemental::SupplementalKind::Story,
            variant: String::new(),
            payload: serde_json::json!({"characters":[{"id":"12","image":{"url":"https://image.kungal.iloveren.link/test.png"}}]}),
            result_state: "found".into(),
            fetched_at: "2026-11-04T00:00:00Z".into(),
            next_cursor: None,
        };
        let slots = story_slots(&snapshot.payload);
        TEST_ENDPOINT.with(|e| *e.borrow_mut() = Some(endpoint));
        let media = prepare_media(&backend, &snapshot, &slots).unwrap();
        TEST_ENDPOINT.with(|e| *e.borrow_mut() = None);
        server.join().unwrap();
        backend
            .database()
            .unwrap()
            .save_supplemental_snapshot_with_media(&snapshot, None, None, None, &media)
            .unwrap();
        let hash = media[0].asset_sha256.as_deref().unwrap();
        assert_eq!(
            backend
                .database()
                .unwrap()
                .get_asset(hash)
                .unwrap()
                .unwrap()
                .media_type,
            "image/png"
        );
        assert_eq!(
            snapshot_media(&backend, &snapshot, &slots)
                .unwrap()
                .summary
                .ready,
            1
        );
        let reused = prepare_media(&backend, &snapshot, &slots).unwrap();
        assert_eq!(reused[0].asset_sha256, media[0].asset_sha256);
        drop(backend);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn extracts_stable_public_story_and_relation_slots() {
        let payload: Value =
            serde_json::from_str(include_str!("fixtures/kun-517-story.json")).unwrap();
        let slots = story_slots(&payload);
        assert!(slots
            .iter()
            .any(|slot| slot.slot_key == "character:181856:portrait"));
        assert!(slots
            .iter()
            .any(|slot| slot.slot_key.starts_with("related-work:")));
        assert!(slots
            .iter()
            .filter(|slot| slot.source_url.is_some())
            .all(|slot| slot
                .source_url
                .as_deref()
                .is_some_and(super::super::kun::trusted_image)));
        assert_eq!(
            slots
                .iter()
                .map(|slot| slot.slot_key.as_str())
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            slots.len()
        );
    }

    #[test]
    fn validates_the_real_image_format_before_publication() {
        let root = std::env::temp_dir().join(format!("neko-media-format-{}", super::super::id()));
        fs::create_dir_all(&root).unwrap();
        let valid = root.join("valid.png");
        image::RgbaImage::from_pixel(16, 24, image::Rgba([12, 34, 56, 255]))
            .save(&valid)
            .unwrap();
        assert_eq!(validate_image_file(&valid).unwrap(), (16, 24));
        let fake = root.join("fake.png");
        fs::write(&fake, b"<svg><script>alert(1)</script></svg>").unwrap();
        assert!(validate_image_file(&fake).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
