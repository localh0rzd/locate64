//! The Server serves the web app on the same origin as the API: routing,
//! the base path, caching, compression and security headers, with a fixture
//! bundle injected (no Node needed).
use locate64_server::{BasePath, Seed, Server, ServerOptions, WebApp};
use std::io::Read;

const INDEX: &str = "<!doctype html><base href=\"%LOCATE64_BASE_HREF%\"><title>fixture</title>";
const WASM: &[u8] = b"\0asm\x01\0\0\0 padding padding padding padding padding padding padding";

fn bundle() -> WebApp {
    WebApp::from_files([
        ("index.html".to_string(), INDEX.as_bytes().to_vec()),
        (
            "assets/app-3f9a1c.js".to_string(),
            b"console.log(1);".repeat(50),
        ),
        (
            "assets/locate64_wasm_bg-77aa.wasm".to_string(),
            WASM.to_vec(),
        ),
        ("favicon.svg".to_string(), b"<svg/>".to_vec()),
    ])
}

struct Harness {
    _server: locate64_server::RunningServer,
    _state: tempfile::TempDir,
    http: reqwest::Client,
    base: String,
    root: String,
}

async fn start(base_path: &str, web_app: Option<WebApp>) -> Harness {
    let state = tempfile::tempdir().unwrap();
    let mut options = ServerOptions::new(state.path().to_path_buf(), Seed::default());
    options.base_path = BasePath::parse(base_path).unwrap();
    options.web_app = web_app;
    let server = Server::start(options).await.unwrap();
    Harness {
        root: format!("http://{}", server.addr()),
        base: format!("http://{}{base_path}", server.addr()),
        http: reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap(),
        _server: server,
        _state: state,
    }
}

impl Harness {
    async fn get(&self, path: &str) -> reqwest::Response {
        self.http
            .get(format!("{}{path}", self.base))
            .send()
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn the_root_and_unknown_paths_serve_index_html_but_unknown_api_paths_stay_json_404s() {
    let h = start("", Some(bundle())).await;
    for path in [
        "/",
        "/settings",
        "/some/deep/route",
        "/open?db=media&path=%2Fa%20b%2F%231",
    ] {
        let r = h.get(path).await;
        assert_eq!(r.status(), 200, "{path}");
        assert_eq!(r.headers()["content-type"], "text/html; charset=utf-8");
        assert!(r.text().await.unwrap().contains("<title>fixture</title>"));
    }
    let r = h.get("/api/v1/nonsense").await;
    assert_eq!(r.status(), 404);
    assert_eq!(r.headers()["content-type"], "application/json");
    let body: serde_json::Value = r.json().await.unwrap();
    assert_eq!(body["status"], 404);
    // a POST to an unknown path is not the app either
    let r = h
        .http
        .post(format!("{}/settings", h.base))
        .send()
        .await
        .unwrap();
    assert_eq!(r.headers()["content-type"], "application/json");
    // the API and /healthz still work
    assert_eq!(h.get("/healthz").await.text().await.unwrap(), "ok");
    assert_eq!(h.get("/api/v1/version").await.status(), 200);
}

#[tokio::test]
async fn under_a_base_path_the_app_loads_there_and_nothing_is_served_at_the_root() {
    let h = start("/locate64", Some(bundle())).await;
    let r = h.get("/").await;
    assert_eq!(r.status(), 200);
    // the base path reaches the app through index.html
    assert!(
        r.text()
            .await
            .unwrap()
            .contains("<base href=\"/locate64/\">")
    );
    assert_eq!(h.get("/settings").await.status(), 200);
    assert_eq!(h.get("/assets/app-3f9a1c.js").await.status(), 200);
    for path in ["/", "/settings", "/assets/app-3f9a1c.js", "/api/v1/version"] {
        let r = h
            .http
            .get(format!("{}{path}", h.root))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 404, "root {path}");
        assert_eq!(r.headers()["content-type"], "application/json");
    }
}

#[tokio::test]
async fn the_root_base_path_is_injected_as_a_single_slash() {
    let h = start("", Some(bundle())).await;
    assert!(
        h.get("/")
            .await
            .text()
            .await
            .unwrap()
            .contains("<base href=\"/\">")
    );
}

#[tokio::test]
async fn hashed_assets_are_immutable_index_is_no_cache_and_wasm_has_its_type() {
    let h = start("", Some(bundle())).await;
    let js = h.get("/assets/app-3f9a1c.js").await;
    assert_eq!(
        js.headers()["cache-control"],
        "public, max-age=31536000, immutable"
    );
    assert_eq!(
        js.headers()["content-type"],
        "text/javascript; charset=utf-8"
    );
    let wasm = h.get("/assets/locate64_wasm_bg-77aa.wasm").await;
    assert_eq!(wasm.headers()["content-type"], "application/wasm");
    assert_eq!(wasm.bytes().await.unwrap().as_ref(), WASM);
    assert_eq!(h.get("/").await.headers()["cache-control"], "no-cache");
    assert_eq!(
        h.get("/settings").await.headers()["cache-control"],
        "no-cache"
    );
    assert_eq!(
        h.get("/favicon.svg").await.headers()["cache-control"],
        "no-cache"
    );
    assert_eq!(
        h.get("/favicon.svg").await.headers()["content-type"],
        "image/svg+xml"
    );
    // a missing file under assets/ is not an immutable index.html
    let r = h.get("/assets/gone-1234.js").await;
    assert_eq!(r.status(), 404);
}

#[tokio::test]
async fn app_responses_carry_the_security_headers() {
    let h = start("", Some(bundle())).await;
    for path in [
        "/",
        "/settings",
        "/assets/app-3f9a1c.js",
        "/assets/locate64_wasm_bg-77aa.wasm",
    ] {
        let r = h.get(path).await;
        let csp = r.headers()["content-security-policy"].to_str().unwrap();
        for part in [
            "script-src 'self' 'wasm-unsafe-eval'",
            "style-src 'self'",
            "img-src 'self' blob:",
            "media-src 'self'",
            "connect-src 'self'",
            "frame-ancestors 'none'",
        ] {
            assert!(csp.contains(part), "{path}: `{csp}` lacks `{part}`");
        }
        assert!(!csp.contains("unsafe-inline"), "{csp}");
        assert_eq!(r.headers()["x-content-type-options"], "nosniff");
        assert_eq!(r.headers()["referrer-policy"], "same-origin");
    }
}

#[tokio::test]
async fn responses_are_gzipped_when_the_client_accepts_it() {
    let h = start("", Some(bundle())).await;
    let url = format!("{}/assets/app-3f9a1c.js", h.base);
    let plain = h.http.get(&url).send().await.unwrap();
    assert!(plain.headers().get("content-encoding").is_none());
    assert_eq!(plain.headers()["vary"], "accept-encoding");
    let original = plain.bytes().await.unwrap();

    let r = h
        .http
        .get(&url)
        .header("accept-encoding", "br, gzip")
        .send()
        .await
        .unwrap();
    assert_eq!(r.headers()["content-encoding"], "gzip");
    assert_eq!(
        r.headers()["cache-control"],
        "public, max-age=31536000, immutable"
    );
    let packed = r.bytes().await.unwrap();
    assert!(packed.len() < original.len());
    let mut unpacked = Vec::new();
    flate2::read::GzDecoder::new(packed.as_ref())
        .read_to_end(&mut unpacked)
        .unwrap();
    assert_eq!(unpacked, original.as_ref());
}

#[tokio::test]
async fn a_build_without_the_bundle_serves_the_api_and_a_plain_text_hint() {
    let h = start("", None).await;
    let r = h.get("/").await;
    assert_eq!(r.status(), 404);
    assert!(
        r.headers()["content-type"]
            .to_str()
            .unwrap()
            .starts_with("text/plain")
    );
    assert!(r.text().await.unwrap().contains("web app"));
    assert_eq!(h.get("/api/v1/version").await.status(), 200);
    assert_eq!(h.get("/healthz").await.status(), 200);
    assert_eq!(
        h.get("/api/v1/nonsense").await.headers()["content-type"],
        "application/json"
    );
}

#[tokio::test]
async fn a_bad_sign_in_link_lands_on_an_app_page_when_there_is_an_app() {
    let h = start("/locate64", Some(bundle())).await;
    let r = h.get("/api/v1/sign-in/nonsense").await;
    assert_eq!(r.status(), 303);
    let to = r.headers()["location"].to_str().unwrap().to_string();
    assert_eq!(to, "/locate64/sign-in-link-invalid");
    let page = h.http.get(format!("{}{to}", h.root)).send().await.unwrap();
    assert_eq!(page.status(), 200);
    assert!(
        page.text()
            .await
            .unwrap()
            .contains("<title>fixture</title>")
    );
}

#[tokio::test]
async fn a_post_to_the_base_root_is_a_json_404() {
    let h = start("/locate64", Some(bundle())).await;
    let r = h.http.post(format!("{}/", h.base)).send().await.unwrap();
    assert_eq!(r.status(), 404);
    assert_eq!(r.headers()["content-type"], "application/json");
}

/// Every file of the built web app (`web/dist`, `npm run build`), keyed by its
/// path below the bundle root; `None` when the app has not been built, and
/// the test that asked then passes without checking anything. Set
/// `LOCATE64_REQUIRE_WEB_DIST` (to anything) to fail instead, as CI should
/// after building the app.
pub(crate) fn built_bundle() -> Option<Vec<(String, Vec<u8>)>> {
    fn walk(dir: &std::path::Path, root: &std::path::Path, out: &mut Vec<(String, Vec<u8>)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, root, out);
            } else {
                let name = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push((name, std::fs::read(&path).unwrap()));
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/dist");
    if !root.join("index.html").is_file() {
        assert!(
            std::env::var_os("LOCATE64_REQUIRE_WEB_DIST").is_none(),
            "LOCATE64_REQUIRE_WEB_DIST is set but web/dist is not built (run `npm run build` in web/)"
        );
        eprintln!("web/dist is not built; skipping (run `npm run build` in web/)");
        return None;
    }
    let mut files = Vec::new();
    walk(&root, &root, &mut files);
    Some(files)
}

#[tokio::test]
async fn the_built_web_app_fits_the_content_security_policy_and_the_bundle_contract() {
    let Some(files) = built_bundle() else { return };
    let h = start("/locate64", Some(WebApp::from_files(files.clone()))).await;
    let index = h.get("/").await.text().await.unwrap();

    // the Server's base path is written in; nothing else is left to replace
    assert!(index.contains("<base href=\"/locate64/\""), "{index}");
    assert!(!index.contains("%LOCATE64"), "{index}");
    // CSP: no inline script, no inline style, no style attribute, no event handler
    for tag in index.split("<script").skip(1) {
        let open_end = tag.find('>').unwrap();
        let (open, rest) = (&tag[..open_end], &tag[open_end + 1..]);
        assert!(
            open.contains(" src=\"./assets/"),
            "inline script: <script{open}>"
        );
        assert!(rest.starts_with("</script>"), "script with a body: {rest}");
    }
    assert!(!index.contains("<style"), "inline style element");
    assert!(!index.contains(" style="), "style attribute");
    assert!(
        !index.contains(" onload=") && !index.contains(" onclick="),
        "event handler attribute"
    );
    assert!(!index.contains("javascript:"));

    // every URL the page loads is relative and below assets/ (cached for good),
    // but for the icon, which keeps its name and so must not be
    let mut urls = Vec::new();
    for attr in ["src=\"", "href=\""] {
        for part in index.split(attr).skip(1) {
            let url = &part[..part.find('"').unwrap()];
            if url != "/locate64/" {
                urls.push(url.to_string());
            }
        }
    }
    assert!(urls.len() >= 2, "{urls:?}");
    for url in &urls {
        let icon = url == "./favicon.svg";
        assert!(
            icon || url.starts_with("./assets/"),
            "{url} is not a relative asset URL"
        );
        let r = h.get(&format!("/{}", url.trim_start_matches("./"))).await;
        assert_eq!(r.status(), 200, "{url}");
        let cache = r.headers()["cache-control"].to_str().unwrap();
        assert_eq!(cache.contains("immutable"), !icon, "{url}: {cache}");
    }

    // the model module is part of the bundle and served as WebAssembly
    let wasm = files
        .iter()
        .find(|(n, _)| n.ends_with(".wasm"))
        .expect("a .wasm file")
        .0
        .clone();
    assert!(wasm.starts_with("assets/"), "{wasm}");
    let r = h.get(&format!("/{wasm}")).await;
    assert_eq!(r.headers()["content-type"], "application/wasm");

    // no script in the bundle builds code from strings
    for (name, body) in files.iter().filter(|(n, _)| n.ends_with(".js")) {
        let js = String::from_utf8_lossy(body);
        assert!(!js.contains("new Function("), "{name}");
        assert!(!js.contains("eval("), "{name}");
        assert!(!js.contains("setAttribute(\"style\""), "{name}");
    }

    // a client route (the bad sign-in link page) serves the same app
    let r = h.get("/sign-in-link-invalid").await;
    assert_eq!(r.status(), 200);
    assert!(
        r.text()
            .await
            .unwrap()
            .contains("<base href=\"/locate64/\"")
    );
    let csp = h.get("/").await.headers()["content-security-policy"]
        .to_str()
        .unwrap()
        .to_string();
    assert!(
        csp.contains("script-src 'self' 'wasm-unsafe-eval'") && !csp.contains("unsafe-inline"),
        "{csp}"
    );
}
