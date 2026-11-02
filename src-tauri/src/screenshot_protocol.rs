use crate::backend::BackendState;
use crate::domain::protocol::ErrorCode;
use tauri::http::{header, Response, StatusCode};

const MAX_IMAGE_BYTES: u64 = 64 * 1024 * 1024;

fn image_content_type(body: &[u8]) -> Option<&'static str> {
    match image::guess_format(body).ok()? {
        image::ImageFormat::Jpeg => Some("image/jpeg"),
        image::ImageFormat::Png => Some("image/png"),
        image::ImageFormat::WebP => Some("image/webp"),
        image::ImageFormat::Gif => Some("image/gif"),
        _ => None,
    }
}

pub fn response(state: Option<&BackendState>, path: &str, origin: &str) -> Response<Vec<u8>> {
    let make = |status: StatusCode, body: Vec<u8>| {
        Response::builder()
            .status(status)
            .header(header::CONTENT_TYPE, "text/plain")
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin)
            .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
            .body(body)
            .expect("static screenshot response headers")
    };
    let raw_path = path.strip_prefix('/').unwrap_or("");
    let thumbnail = raw_path.strip_prefix("thumbnail/");
    let (id, requested_name) = match thumbnail {
        Some(value) => match value.split_once('/') {
            Some(parts) => (parts.0, Some(parts.1)),
            None => return make(StatusCode::BAD_REQUEST, Vec::new()),
        },
        None => (raw_path, None),
    };
    if uuid::Uuid::parse_str(id).is_err() {
        return make(StatusCode::BAD_REQUEST, Vec::new());
    }
    let Some(state) = state else {
        return make(StatusCode::SERVICE_UNAVAILABLE, Vec::new());
    };
    let Ok(backend) = state.0.as_ref() else {
        return make(StatusCode::SERVICE_UNAVAILABLE, Vec::new());
    };
    if let Some(name) = requested_name {
        let Ok(Some(relative)) = backend
            .database()
            .and_then(|db| db.screenshot_thumbnail(id))
        else {
            return make(StatusCode::NOT_FOUND, Vec::new());
        };
        if crate::backend::thumbnails::relative_name(&relative) != Some(name) {
            return make(StatusCode::BAD_REQUEST, Vec::new());
        }
        let Ok(path) = crate::backend::thumbnails::cached_path(&backend.data_directory, &relative)
        else {
            return make(StatusCode::FORBIDDEN, Vec::new());
        };
        let Ok(body) = crate::backend::thumbnails::read_bounded(&path, 1024 * 1024) else {
            return make(StatusCode::NOT_FOUND, Vec::new());
        };
        return Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "image/png")
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin)
            .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
            .header(
                header::CACHE_CONTROL,
                "private, max-age=31536000, immutable",
            )
            .body(body)
            .expect("static thumbnail headers");
    }
    let Ok(Some((raw, game_id))) = backend.database().and_then(|db| db.screenshot_path(id)) else {
        return make(StatusCode::NOT_FOUND, Vec::new());
    };
    let Ok(detail) = backend.database().and_then(|db| db.get_game(&game_id)) else {
        return make(StatusCode::NOT_FOUND, Vec::new());
    };
    let Ok(Some((asset_bound, managed, availability))) = backend
        .database()
        .and_then(|db| db.screenshot_asset_source(id))
    else {
        return make(StatusCode::NOT_FOUND, Vec::new());
    };
    let path = if asset_bound {
        let (Some(managed), Some("available")) = (managed, availability.as_deref()) else {
            return make(StatusCode::NOT_FOUND, Vec::new());
        };
        match backend.assets.resolve(&managed) {
            Ok(path) => path,
            Err(error) if error.0 == ErrorCode::NotFound => {
                return make(StatusCode::NOT_FOUND, Vec::new())
            }
            Err(_) => return make(StatusCode::FORBIDDEN, Vec::new()),
        }
    } else {
        if std::path::Path::new(&raw).ancestors().any(|p| {
            std::fs::symlink_metadata(p).is_ok_and(|m| crate::backend::scanner::linked(&m))
        }) {
            return make(StatusCode::FORBIDDEN, Vec::new());
        }
        let Ok(path) = std::path::Path::new(&raw).canonicalize() else {
            return make(StatusCode::NOT_FOUND, Vec::new());
        };
        let inside_install = detail
            .summary
            .installations
            .iter()
            .filter_map(|i| std::path::Path::new(&i.absolute_path).canonicalize().ok())
            .any(|root| path.starts_with(root));
        let inside_restored = crate::backend::screenshot_actions::restored_original(backend, &path);
        if !inside_install && !inside_restored {
            return make(StatusCode::FORBIDDEN, Vec::new());
        }
        if !matches!(
            path.extension()
                .and_then(|extension| extension.to_str())
                .map(|extension| extension.to_ascii_lowercase())
                .as_deref(),
            Some("jpg" | "jpeg" | "png" | "webp" | "gif")
        ) {
            return make(StatusCode::BAD_REQUEST, Vec::new());
        }
        path
    };
    let Ok(metadata) = std::fs::metadata(&path) else {
        return make(StatusCode::NOT_FOUND, Vec::new());
    };
    if !metadata.is_file() {
        return make(StatusCode::NOT_FOUND, Vec::new());
    }
    if metadata.len() > MAX_IMAGE_BYTES {
        return make(StatusCode::PAYLOAD_TOO_LARGE, Vec::new());
    }
    let Ok(body) = crate::backend::thumbnails::read_bounded(&path, MAX_IMAGE_BYTES) else {
        return make(StatusCode::NOT_FOUND, Vec::new());
    };
    let Some(content_type) = image_content_type(&body) else {
        return make(StatusCode::BAD_REQUEST, Vec::new());
    };
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin)
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(header::CACHE_CONTROL, "private, max-age=60")
        .body(body)
        .expect("static screenshot response headers")
}
