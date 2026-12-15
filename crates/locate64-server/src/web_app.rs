//! The web app: a bundle of static files (the production build of the Svelte
//! app) served on the Server's own origin.
//!
//! The bundle is embedded at build time by `build.rs` (see there for which
//! directory); tests and embedders can hand over their own with
//! [`WebApp::from_files`]. `index.html` carries the placeholder
//! `%LOCATE64_BASE_HREF%` (for `<base href="...">` or a `<meta>`), replaced
//! with `{base path}/` (`/` at the root) when the Server starts.
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use std::collections::HashMap;
use std::io::Write;
use std::sync::Arc;

include!(concat!(env!("OUT_DIR"), "/web_bundle.rs"));

/// Where `index.html` learns the base path.
pub const BASE_PLACEHOLDER: &str = "%LOCATE64_BASE_HREF%";

/// `img-src` allows `blob:` for the Thumbnails view: the page fetches its
/// pictures itself, those in view first, and shows them as object URLs
/// (`web/src/lib/thumb-loader.ts`). Only the page's own script makes those.
const CSP: &str = "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; \
style-src 'self'; img-src 'self' blob:; media-src 'self'; font-src 'self'; connect-src 'self'; \
manifest-src 'self'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'";

#[derive(Clone)]
struct Entry {
    content_type: &'static str,
    body: Bytes,
    /// Compressed once when the bundle is built; only if it is smaller.
    gzip: Option<Bytes>,
}

impl Entry {
    fn new(name: &str, body: Bytes) -> Entry {
        let content_type = content_type(name);
        let gzip = compressible(content_type)
            .then(|| gzip(&body))
            .flatten()
            .filter(|g| g.len() < body.len())
            .map(Bytes::from);
        Entry {
            content_type,
            body,
            gzip,
        }
    }
}

/// A bundle of files, cheap to clone.
#[derive(Clone)]
pub struct WebApp {
    files: Arc<HashMap<String, Entry>>,
}

impl std::fmt::Debug for WebApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "WebApp({} files)", self.files.len())
    }
}

impl WebApp {
    /// The bundle embedded at build time; `None` when the build had none.
    pub fn embedded() -> Option<WebApp> {
        (!FILES.is_empty()).then(|| {
            WebApp::from_entries(
                FILES
                    .iter()
                    .map(|(n, b)| (n.to_string(), Bytes::from_static(b))),
            )
        })
    }

    /// A bundle of `(path relative to the bundle root, content)`; it needs an
    /// `index.html`, or the app is not served. Compressible files are
    /// gzipped now, not on a request.
    pub fn from_files(files: impl IntoIterator<Item = (String, Vec<u8>)>) -> WebApp {
        WebApp::from_entries(files.into_iter().map(|(n, b)| (n, Bytes::from(b))))
    }

    fn from_entries(files: impl IntoIterator<Item = (String, Bytes)>) -> WebApp {
        let files = files
            .into_iter()
            .map(|(name, body)| {
                let entry = Entry::new(&name, body);
                (name, entry)
            })
            .collect();
        WebApp {
            files: Arc::new(files),
        }
    }

    /// Whether the bundle can serve anything.
    pub(crate) fn is_usable(&self) -> bool {
        self.files.contains_key("index.html")
    }

    /// The same bundle with the base path written into `index.html`; only
    /// that file is rebuilt.
    pub(crate) fn with_base(&self, base_path: &str) -> WebApp {
        let href = format!("{base_path}/");
        let mut files = (*self.files).clone();
        if let Some(index) = files.get_mut("index.html") {
            let text = String::from_utf8_lossy(&index.body).replace(BASE_PLACEHOLDER, &href);
            *index = Entry::new("index.html", Bytes::from(text.into_bytes()));
        }
        WebApp {
            files: Arc::new(files),
        }
    }

    /// The answer to a GET or HEAD of `path` (below the base path), or `None`
    /// for a missing file under `assets/`, which is a plain 404 and never the
    /// index.
    pub(crate) fn respond(&self, path: &str, request: &HeaderMap) -> Option<Response> {
        let name = path.trim_start_matches('/');
        let name = if name.is_empty() { "index.html" } else { name };
        let (name, entry) = match self.files.get_key_value(name) {
            Some(found) => found,
            None if name.starts_with("assets/") => return None,
            None => self.files.get_key_value("index.html")?,
        };
        // hashed build output lives under assets/
        let cache = if name.starts_with("assets/") {
            "public, max-age=31536000, immutable"
        } else {
            "no-cache"
        };
        let mut response_headers = [
            (header::CONTENT_TYPE, entry.content_type),
            (header::CACHE_CONTROL, cache),
            (header::CONTENT_SECURITY_POLICY, CSP),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::REFERRER_POLICY, "same-origin"),
        ]
        .map(|(k, v)| (k, HeaderValue::from_static(v)))
        .to_vec();
        let mut body = &entry.body;
        if compressible(entry.content_type) {
            response_headers.push((header::VARY, HeaderValue::from_static("accept-encoding")));
            if let Some(packed) = entry.gzip.as_ref().filter(|_| accepts_gzip(request)) {
                body = packed;
                response_headers.push((header::CONTENT_ENCODING, HeaderValue::from_static("gzip")));
            }
        }
        Some(
            (
                StatusCode::OK,
                HeaderMap::from_iter(response_headers),
                body.clone(),
            )
                .into_response(),
        )
    }
}

/// The plain-text answer at `/` of a build without a bundle.
pub(crate) fn hint() -> Response {
    (
        StatusCode::NOT_FOUND,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        "This locate64 build has no web app; the API is under /api/v1.\n\
         Rebuild with the web bundle in web/dist (or LOCATE64_WEB_DIST) to serve it.\n",
    )
        .into_response()
}

fn content_type(name: &str) -> &'static str {
    match name.rsplit_once('.').map(|(_, ext)| ext) {
        Some("html") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json" | "map") => "application/json",
        Some("webmanifest") => "application/manifest+json",
        Some("wasm") => "application/wasm",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("ttf") => "font/ttf",
        Some("txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn compressible(content_type: &str) -> bool {
    content_type.starts_with("text/")
        || matches!(
            content_type,
            "application/wasm"
                | "application/json"
                | "application/manifest+json"
                | "image/svg+xml"
                | "image/x-icon"
        )
}

fn accepts_gzip(headers: &HeaderMap) -> bool {
    headers
        .get_all(header::ACCEPT_ENCODING)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .any(|item| {
            let mut parts = item.split(';');
            let coding = parts.next().unwrap_or("").trim();
            let refused = parts.any(|p| {
                p.trim()
                    .strip_prefix("q=")
                    .is_some_and(|q| q.trim().parse::<f32>() == Ok(0.0))
            });
            coding.eq_ignore_ascii_case("gzip") && !refused
        })
}

fn gzip(body: &[u8]) -> Option<Vec<u8>> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(body).ok()?;
    encoder.finish().ok()
}
