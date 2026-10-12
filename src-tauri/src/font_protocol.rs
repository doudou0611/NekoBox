use crate::backend::{fonts, Backend};
use tauri::http::{header, Response, StatusCode};

pub fn response(backend: Option<&Backend>, path: &str, origin: &str) -> Response<Vec<u8>> {
    let filename = path.strip_prefix('/').unwrap_or_default();
    let bytes = backend.and_then(|b| fonts::read_cached(b, filename).ok());
    let status = if !fonts::valid_filename(filename) {
        StatusCode::BAD_REQUEST
    } else if bytes.is_some() {
        StatusCode::OK
    } else {
        StatusCode::NOT_FOUND
    };
    Response::builder()
        .status(status)
        .header(
            header::CONTENT_TYPE,
            if filename.ends_with(".otf") {
                "font/otf"
            } else {
                "font/ttf"
            },
        )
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
        .body(bytes.unwrap_or_default())
        .expect("static font response")
}
