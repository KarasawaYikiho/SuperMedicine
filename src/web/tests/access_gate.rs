use super::*;
use crate::web::access::AccessToken;
use axum::http::request::Builder;
use std::path::Path;

const SECRET: &str = "Synthetic-Browser-Access-Check-0123456789";
const HOST: &str = "127.0.0.1:9443";
const ORIGIN: &str = "https://127.0.0.1:9443";

fn token() -> AccessToken {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("token");
    std::fs::write(&file, SECRET).unwrap();
    AccessToken::load(&file).unwrap()
}

fn protected(app: &App) -> Router {
    let scope = Boundary::new(HOST.parse().unwrap(), Some(token())).unwrap();
    application(app.clone(), scope, Control(None), false)
}

fn api(method: &str, path: &str) -> Builder {
    HttpRequest::builder()
        .method(method)
        .uri(format!("/api/v1{path}"))
        .header("host", HOST)
        .header("origin", ORIGIN)
        .header("sec-fetch-site", "same-origin")
        .header("x-supermedicine", "1")
        .header("content-type", "application/json")
}

fn authorized(req: Builder) -> Builder {
    req.header(header::AUTHORIZATION, format!("Bearer {SECRET}"))
}

async fn check(router: &Router, req: Builder, body: &str, expected: u16) -> String {
    let response = router
        .clone()
        .oneshot(req.body(Body::from(body.to_owned())).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), expected);
    let headers = response.headers();
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    assert_eq!(headers[header::REFERRER_POLICY], "no-referrer");
    assert!(!headers.contains_key(header::SET_COOKIE));
    assert!(!headers.contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));
    if expected == 401 {
        assert_eq!(
            headers[header::WWW_AUTHENTICATE],
            "Bearer realm=\"SuperMedicine\""
        );
    }
    let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    let text = String::from_utf8(body.to_vec()).unwrap();
    assert!(!text.contains(SECRET));
    text
}

#[tokio::test]
async fn login_shell_is_public_but_data_requires_one_valid_bearer() {
    let dir = tempfile::tempdir().unwrap();
    let app = App::isolated(dir.path()).unwrap();
    let server = protected(&app);
    for path in ["/", "/statistics"] {
        let html = check(
            &server,
            HttpRequest::get(path).header("host", HOST),
            "",
            200,
        )
        .await;
        assert!(html.contains("data-auth-required=\"true\""));
        assert!(
            !html.contains("data-desktop=\"true\"")
                && !html.contains("data-allow-shutdown=\"true\"")
        );
    }
    check(
        &server,
        HttpRequest::get("/static/style.css").header("host", HOST),
        "",
        200,
    )
    .await;
    for path in [
        "/status",
        "/health",
        "/access",
        "/workspaces",
        "/settings",
        "/missing",
    ] {
        let response = check(&server, api("GET", path), "", 401).await;
        assert!(response.contains("access_required"));
    }
    let write = || api("POST", "/workspaces");
    for req in [
        write(),
        write().header("authorization", format!("Bearer {SECRET}X")),
        authorized(authorized(write())),
        write().header("cookie", format!("access={SECRET}")),
        api("POST", &format!("/workspaces?token={SECRET}")),
    ] {
        check(&server, req, r#"{"id":"never"}"#, 401).await;
    }
    assert!(app.library.workspaces().unwrap().is_empty());
    let response = check(&server, authorized(api("GET", "/access")), "", 200).await;
    assert_eq!(
        serde_json::from_str::<Value>(&response).unwrap(),
        json!({"authenticated":true})
    );
}

#[tokio::test]
async fn login_never_overrides_the_origin_or_workspace_binding() {
    let dir = tempfile::tempdir().unwrap();
    let app = App::isolated(dir.path()).unwrap();
    let server = protected(&app);
    for (name, value) in [
        ("host", "other.test:9443"),
        ("origin", "http://127.0.0.1:9443"),
        ("origin", "https://127.0.0.1:9444"),
        ("origin", "null"),
        ("sec-fetch-site", "cross-site"),
        ("x-supermedicine", "0"),
    ] {
        let mut req = authorized(api("GET", "/workspaces"));
        req.headers_mut()
            .unwrap()
            .insert(name, value.parse().unwrap());
        check(&server, req, "", 403).await;
        let duplicate = authorized(api("GET", "/workspaces")).header(name, value);
        check(&server, duplicate, "", 403).await;
    }
    check(
        &server,
        authorized(HttpRequest::get("/api/v1/status").header("host", HOST)),
        "",
        403,
    )
    .await;
    let created = check(
        &server,
        authorized(api("POST", "/workspaces")),
        r#"{"id":"one"}"#,
        200,
    )
    .await;
    let ws: Value = serde_json::from_str(&created).unwrap();
    let current = ws["instance_id"].as_str().unwrap();
    let read = || authorized(api("GET", "/workspaces/one/papers"));
    check(&server, read(), "", 403).await;
    check(
        &server,
        read().header("x-workspace-instance", "stale"),
        "",
        409,
    )
    .await;
    assert_eq!(
        check(
            &server,
            read().header("x-workspace-instance", current),
            "",
            200
        )
        .await,
        "[]"
    );
}

#[tokio::test]
async fn protected_workbench_has_no_local_admin_endpoints() {
    let dir = tempfile::tempdir().unwrap();
    let app = App::isolated(dir.path()).unwrap();
    let server = protected(&app);
    for (method, path) in [
        ("GET", "/settings"),
        ("POST", "/settings/application-log"),
        ("GET", "/llm/providers"),
        ("POST", "/llm/providers"),
        ("POST", "/llm/switch"),
        ("GET", "/llm/ollama/models"),
        ("POST", "/multi-agent"),
        ("GET", "/permissions/roots"),
        ("POST", "/permissions/authorize"),
        ("GET", "/diagnose"),
        ("GET", "/diagnose/config"),
        ("GET", "/logs"),
        ("POST", "/shutdown"),
        ("GET", "/settings/appearance"),
    ] {
        check(&server, authorized(api(method, path)), "{}", 404).await;
    }
    let body = check(&server, authorized(api("GET", "/status")), "", 200).await;
    let value: Value = serde_json::from_str(&body).unwrap();
    assert!(value.get("credential_storage").is_none());
    let caps = value["capabilities"].as_array().unwrap();
    assert!(caps.contains(&json!("reader")));
    for feature in ["models", "permissions", "logs", "diagnostics", "adapters"] {
        assert!(!caps.contains(&json!(feature)));
    }
}

#[test]
fn only_the_selected_ip_scheme_and_port_are_same_origin() {
    for (addr, authority, scheme, tls) in [
        ("127.0.0.1:80", "127.0.0.1", "http", false),
        ("[::1]:80", "[::1]", "http", false),
        ("192.0.2.1:443", "192.0.2.1", "https", true),
        ("[2001:db8::1]:443", "[2001:db8::1]", "https", true),
        ("[::1]:8000", "[::1]:8000", "http", false),
        ("[::1]:8443", "[::1]:8443", "https", true),
    ] {
        let scope = Boundary::new(addr.parse().unwrap(), tls.then(token)).unwrap();
        for host in [addr, authority] {
            assert!(scope.allows_host(host));
            assert!(scope.allows_origin(&format!("{scheme}://{host}")));
            assert!(!scope.allows_origin(&format!("{scheme}://{host}/")));
            assert!(!scope.allows_host(&format!("{host}:65500")));
        }
    }
    for addr in [
        "0.0.0.0:80",
        "[::]:443",
        "224.0.0.1:80",
        "255.255.255.255:80",
        "[ff02::1]:443",
        "[::ffff:127.0.0.1]:443",
        "127.0.0.1:0",
    ] {
        assert!(Boundary::new(addr.parse().unwrap(), Some(token())).is_err());
    }
    assert!(Boundary::new("192.0.2.1:8000".parse().unwrap(), None).is_err());
}

#[tokio::test]
async fn partial_credentials_and_authenticated_shutdown_are_rejected_before_listening() {
    let local = "127.0.0.1:0".parse().unwrap();
    let missing = Some(Path::new("missing-test-file"));
    for (token, cert, key, shutdown) in [
        (missing, None, None, false),
        (None, missing, missing, false),
        (missing, missing, None, false),
        (missing, None, missing, false),
        (missing, missing, missing, true),
    ] {
        let err = Server::bind(local, token, cert, key, shutdown)
            .await
            .err()
            .unwrap();
        assert!(err.to_string().contains("--auth-token-file"));
    }
    let plain = Server::bind(local, None, None, None, true).await.unwrap();
    assert!(plain.origin().starts_with("http://127.0.0.1:"));
}
