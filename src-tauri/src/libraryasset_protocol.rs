//! Serve only verified supplemental assets that remain publicly referenced.
use crate::backend::BackendState;
use crate::database::assets::{valid_sha256, AssetAvailability};
use std::io::Read;
use tauri::http::{header, Response, StatusCode};

use crate::backend::supplemental_media::MAX_IMAGE_BYTES;

fn requested_hash(path: &str) -> Option<&str> {
    let hash = path.strip_prefix('/')?;
    (!hash.contains('/') && valid_sha256(hash)).then_some(hash)
}

fn image_content_type(bytes: &[u8]) -> Option<&'static str> {
    match image::guess_format(bytes).ok()? {
        image::ImageFormat::Png => Some("image/png"),
        image::ImageFormat::Jpeg => Some("image/jpeg"),
        image::ImageFormat::WebP => Some("image/webp"),
        image::ImageFormat::Gif => Some("image/gif"),
        _ => None,
    }
}

fn response(
    status: StatusCode,
    origin: &str,
    content_type: &str,
    body: Vec<u8>,
) -> Response<Vec<u8>> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin)
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(
            header::CACHE_CONTROL,
            if status == StatusCode::OK {
                "private, max-age=31536000, immutable"
            } else {
                "no-store"
            },
        )
        .body(body)
        .expect("static libraryasset response headers")
}

pub fn serve(state: Option<&BackendState>, path: &str, origin: &str) -> Response<Vec<u8>> {
    let Some(hash) = requested_hash(path) else {
        return response(StatusCode::BAD_REQUEST, origin, "text/plain", Vec::new());
    };
    let Some(state) = state else {
        return response(
            StatusCode::SERVICE_UNAVAILABLE,
            origin,
            "text/plain",
            Vec::new(),
        );
    };
    let Ok(backend) = state.0.as_ref() else {
        return response(
            StatusCode::SERVICE_UNAVAILABLE,
            origin,
            "text/plain",
            Vec::new(),
        );
    };
    let public = backend
        .database()
        .and_then(|database| database.public_supplemental_asset_reference(hash));
    if !public.unwrap_or(false) {
        return response(StatusCode::NOT_FOUND, origin, "text/plain", Vec::new());
    }
    let asset = backend
        .database()
        .and_then(|database| database.get_asset(hash));
    let Ok(Some(asset)) = asset else {
        return response(StatusCode::NOT_FOUND, origin, "text/plain", Vec::new());
    };
    if asset.availability != AssetAvailability::Available
        || asset.managed_relative_path != format!("assets/{hash}")
        || backend.assets.verify_managed(hash).is_err()
    {
        return response(StatusCode::NOT_FOUND, origin, "text/plain", Vec::new());
    }
    let Ok(path) = backend.assets.resolve(&asset.managed_relative_path) else {
        return response(StatusCode::NOT_FOUND, origin, "text/plain", Vec::new());
    };
    let Ok(file) = std::fs::File::open(path) else {
        return response(StatusCode::NOT_FOUND, origin, "text/plain", Vec::new());
    };
    if !file
        .metadata()
        .is_ok_and(|metadata| metadata.is_file() && metadata.len() <= MAX_IMAGE_BYTES)
    {
        return response(
            StatusCode::PAYLOAD_TOO_LARGE,
            origin,
            "text/plain",
            Vec::new(),
        );
    }
    let mut bytes = Vec::new();
    if file
        .take(MAX_IMAGE_BYTES + 1)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() as u64 > MAX_IMAGE_BYTES
    {
        return response(StatusCode::NOT_FOUND, origin, "text/plain", Vec::new());
    }
    let Some(content_type) = image_content_type(&bytes) else {
        return response(StatusCode::BAD_REQUEST, origin, "text/plain", Vec::new());
    };
    response(StatusCode::OK, origin, content_type, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_a_single_lowercase_content_hash() {
        let valid = "a".repeat(64);
        assert_eq!(requested_hash(&format!("/{valid}")), Some(valid.as_str()));
        for path in [
            "/",
            "/file.png",
            "/../galgame-manager.sqlite3",
            "/assets/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "/AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        ] {
            assert!(requested_hash(path).is_none(), "{path}");
        }
    }
}
