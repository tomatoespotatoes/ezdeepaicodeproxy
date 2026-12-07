//! The built web UI, compiled into the binary.
//!
//! `ui/dist` is produced by `npm run build` in `ui/` and embedded here, so the
//! shipped executable serves its own control room with no asset folder next to
//! it. A directory on disk still wins when present, which is what makes a Vite
//! dev server or a quick edit-and-reload workflow possible without rebuilding.

use axum::http::{header, HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "ui/dist"]
pub struct Assets;

/// Serve one embedded file, falling back to `index.html` for unknown paths so
/// client-side routing works on a refresh.
pub async fn serve(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };

    let file = Assets::get(path).or_else(|| Assets::get("index.html"));
    let Some(file) = file else {
        return (
            StatusCode::NOT_FOUND,
            "ui/dist is empty: run `npm run build` in ui/ and rebuild",
        )
            .into_response();
    };

    let mime = mime_for(path);
    // Hashed asset names are immutable; index.html must never be cached or a
    // stale shell would point at assets that no longer exist.
    let cache = if path == "index.html" {
        "no-cache"
    } else {
        "public, max-age=31536000, immutable"
    };

    let mut response = file.data.into_owned().into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    if let Ok(value) = HeaderValue::from_str(cache) {
        headers.insert(header::CACHE_CONTROL, value);
    }
    response
}

fn mime_for(path: &str) -> &'static str {
    match path.rsplit('.').next() {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("map") => "application/json",
        _ => "application/octet-stream",
    }
}
