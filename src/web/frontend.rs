//! The renderer is compiled from Rust. Never serve a path from disk.
use super::{App, Router, get, header};
use axum::response::Html;

const WORKBENCH: &str = include_str!("../../web-ui/assets/index.html");
const STATISTICS: &str = include_str!("../../web-ui/assets/statistics.html");
const STYLE: &str = "text/css; charset=utf-8";
const SCRIPT: &str = "text/javascript; charset=utf-8";
const BINDINGS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/supermedicine_ui.js"));
const WASM: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/supermedicine_ui_bg.wasm"));
const BOOT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/start.mjs"));

const ASSETS: &[(&str, &str, &[u8])] = &[
    ("/static/start.mjs", SCRIPT, BOOT),
    (
        "/favicon.ico",
        "image/x-icon",
        include_bytes!("../../assets/logo.ico"),
    ),
    ("/static/supermedicine_ui.js", SCRIPT, BINDINGS),
    ("/static/supermedicine_ui_bg.wasm", "application/wasm", WASM),
    (
        "/static/style.css",
        STYLE,
        include_bytes!("../../web-ui/assets/style.css"),
    ),
    (
        "/static/context.css",
        STYLE,
        include_bytes!("../../web-ui/assets/context.css"),
    ),
    (
        "/static/reader.css",
        STYLE,
        include_bytes!("../../web-ui/assets/reader.css"),
    ),
    (
        "/static/records.css",
        STYLE,
        include_bytes!("../../web-ui/assets/records.css"),
    ),
    (
        "/static/statistics.css",
        STYLE,
        include_bytes!("../../web-ui/assets/statistics.css"),
    ),
    (
        "/static/record-templates.json",
        "application/json",
        crate::records::CATALOG.as_bytes(),
    ),
];

fn asset_ok(path: &str, content_type: &str, body: &[u8]) -> bool {
    let text = || std::str::from_utf8(body).unwrap_or_default();
    match content_type {
        "application/wasm" => body.len() > 8 && body.starts_with(b"\0asm\x01\0\0\0"),
        "image/x-icon" => {
            body.len() >= 22 && body.starts_with(b"\0\0\x01\0") && body[4..6] != [0, 0]
        }
        "application/json" => {
            serde_json::from_slice::<crate::records::Catalog>(body).is_ok_and(|c| c.len() > 0)
        }
        STYLE => {
            text().contains('{')
                && text().contains('}')
                && (WORKBENCH.contains(path) || STATISTICS.contains(path))
        }
        SCRIPT if path.ends_with("start.mjs") => text().contains("./supermedicine_ui.js"),
        SCRIPT => text().contains("supermedicine_ui_bg.wasm"),
        _ => false,
    }
}

/// Inspect the same embedded bytes as the router. Never look up a web asset
/// beside the executable or use a filename supplied by an HTTP client.
pub(crate) fn embedded_inventory() -> std::collections::BTreeMap<&'static str, bool> {
    let mut checks = std::collections::BTreeMap::new();
    for (id, html) in [("workbench", WORKBENCH), ("statistics", STATISTICS)] {
        checks.insert(
            id,
            html.contains("/static/start.mjs") && html.contains("</html>"),
        );
    }
    for &(path, kind, body) in ASSETS {
        let id = path.rsplit('/').next().unwrap_or_default();
        checks.insert(id, asset_ok(path, kind, body));
    }
    checks
}

pub(super) fn public_asset(method: &axum::http::Method, path: &str) -> bool {
    matches!(*method, axum::http::Method::GET | axum::http::Method::HEAD)
        && (matches!(path, "/" | "/statistics")
            || ASSETS.iter().any(|(asset, _, _)| path == *asset))
}

pub(super) fn routes(desktop: bool, allow_shutdown: bool, protected: bool) -> Router<App> {
    let html = move |body: &'static str| {
        Html(if protected {
            body.replacen("<html ", "<html data-auth-required=\"true\" ", 1)
        } else if desktop {
            body.replacen("<html ", "<html data-desktop=\"true\" ", 1)
        } else if allow_shutdown {
            body.replacen("<html ", "<html data-allow-shutdown=\"true\" ", 1)
        } else {
            body.to_owned()
        })
    };
    let mut routes = Router::new()
        .route("/", get(move || async move { html(WORKBENCH) }))
        .route("/statistics", get(move || async move { html(STATISTICS) }));
    for &(path, kind, body) in ASSETS {
        routes = routes.route(
            path,
            get(move || async move { ([(header::CONTENT_TYPE, kind)], body) }),
        );
    }
    routes
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{Body, to_bytes},
        http::Request,
    };
    use tower::ServiceExt;

    #[test]
    fn embedded_inventory_validates_the_bytes_served_without_disk_fallback() {
        let checks = embedded_inventory();
        assert_eq!(checks.len(), ASSETS.len() + 2);
        assert!(checks.values().all(|&ok| ok), "{checks:?}");
        for &(path, kind, _) in ASSETS {
            assert!(!asset_ok(path, kind, b""));
        }
        assert!(!asset_ok("", "application/wasm", b"not a module"));
        assert!(!asset_ok("", "application/json", b"{}"));
        assert!(!asset_ok("", SCRIPT, b"export default {}"));
    }

    #[tokio::test]
    async fn each_mode_serves_the_complete_local_renderer() {
        let root = tempfile::tempdir().unwrap();
        let app = App::isolated(root.path()).unwrap();
        for desktop in [true, false] {
            let router =
                super::super::routes(app.clone(), 8421, super::super::Control(None), desktop);
            for (path, kind) in [
                ("/", "text/html"),
                ("/statistics", "text/html"),
                ("/static/start.mjs", "text/javascript"),
                ("/static/supermedicine_ui.js", "text/javascript"),
                ("/static/supermedicine_ui_bg.wasm", "application/wasm"),
                ("/static/style.css", "text/css"),
            ] {
                let request = Request::get(path)
                    .header("host", "127.0.0.1:8421")
                    .body(Body::empty())
                    .unwrap();
                let response = router.clone().oneshot(request).await.unwrap();
                assert_eq!(response.status(), 200);
                assert!(
                    response.headers()[header::CONTENT_TYPE]
                        .to_str()
                        .unwrap()
                        .starts_with(kind)
                );
                let csp = response.headers()[header::CONTENT_SECURITY_POLICY]
                    .to_str()
                    .unwrap();
                assert!(csp.contains("'wasm-unsafe-eval'"));
                assert!(!csp.contains("'unsafe-eval'"));
                let bytes = to_bytes(response.into_body(), 16 * 1024 * 1024)
                    .await
                    .unwrap();
                assert!(!bytes.is_empty());
                match kind {
                    "text/html" => {
                        let html = std::str::from_utf8(&bytes).unwrap();
                        assert!(html.contains("/static/start.mjs"));
                        assert_eq!(html.contains("data-desktop=\"true\""), desktop);
                    }
                    "application/wasm" => assert!(bytes.starts_with(b"\0asm")),
                    _ => {}
                }
            }
        }
    }

    #[test]
    fn binding_initialization_points_at_the_embedded_module() {
        let bindings = std::str::from_utf8(BINDINGS).unwrap();
        assert!(bindings.contains("supermedicine_ui_bg.wasm"));
        assert!(
            std::str::from_utf8(BOOT)
                .unwrap()
                .contains("supermedicine_ui.js")
        );
    }
}
