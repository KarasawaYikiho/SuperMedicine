use crate::{
    app::App,
    web::{Router, router},
};
use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use serde_json::{Value, json};
use tower::ServiceExt;

async fn call(server: &Router, method: &str, route: &str, body: Value) -> (u16, Value) {
    let request = Request::builder()
        .method(method)
        .uri(format!("/api/v1/{route}"))
        .header("host", "127.0.0.1:8421")
        .header("x-supermedicine", "1")
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = server.clone().oneshot(request).await.unwrap();
    let code = response.status().as_u16();
    let bytes = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    (code, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test]
async fn web_previews_are_not_host_queries_and_never_reflect_input() {
    let data = tempfile::tempdir().unwrap();
    let sample = tempfile::tempdir().unwrap();
    let app = App::isolated(data.path()).unwrap();
    let server = router(app, 8421);
    let folder = sample.path().join("private-probe");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("notes"), b"confidential").unwrap();
    for body in [
        json!({"mode":"full"}),
        json!({"mode":"full","confirm_full":"true"}),
    ] {
        assert!(call(&server, "POST", "permissions/mode", body).await.0 >= 400)
    }
    let (code, mode) = call(
        &server,
        "POST",
        "permissions/mode",
        json!({"mode":"full","confirm_full":true}),
    )
    .await;
    assert_eq!(code, 200);
    assert_eq!(mode["mode"], "full");
    let mut previous = None;
    for target in [folder.clone(), folder.join("notes"), folder.join("missing")] {
        let (code, preview) =
            call(&server, "POST", "permissions/check", json!({"path":target})).await;
        assert_eq!(code, 200);
        assert_eq!(preview["preview"], true);
        assert!(preview.get("path").is_none());
        assert!(preview.get("size_bytes").is_none());
        assert!(!preview.to_string().contains("private-probe"));
        if let Some(value) = previous {
            assert_eq!(preview, value)
        }
        previous = Some(preview);
        let (code, err) = call(
            &server,
            "POST",
            "permissions/authorize",
            json!({"path":target,"code":"00000000000000000000000000000000"}),
        )
        .await;
        assert!(code >= 400);
        assert!(!err.to_string().contains("private-probe"));
    }
    for request in [
        json!({"path":folder,"read":true}),
        json!({"path":r"\\host\share\private-probe"}),
        json!({"path":"../private-probe"}),
    ] {
        let (code, value) = call(&server, "POST", "permissions/check", request).await;
        assert!(code >= 400);
        assert!(!value.to_string().contains("private-probe"));
    }
    for route in [
        "permissions/read",
        "permissions/write",
        "permissions/inspect",
        "permissions/list",
    ] {
        assert!(call(&server, "POST", route, json!({"path":folder})).await.0 >= 400);
    }
}

#[tokio::test]
async fn web_grant_requires_a_cli_ticket_and_roots_are_disclosed_only_on_request() {
    let data = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    let app = App::isolated(data.path()).unwrap();
    let server = router(app.clone(), 8421);
    let path = external.path().to_str().unwrap();
    let grant = app.permission_authorize(path, true).unwrap();
    let request = json!({"path":path,"code":grant["code"]});
    let (code, accepted) = call(&server, "POST", "permissions/authorize", request.clone()).await;
    assert_eq!(code, 200);
    assert_eq!(accepted["root_count"], 1);
    assert!(
        call(&server, "POST", "permissions/authorize", request)
            .await
            .0
            >= 400
    );
    for route in ["permissions", "settings"] {
        let (code, settings) = call(&server, "GET", route, Value::Null).await;
        assert_eq!(code, 200);
        assert!(
            !settings
                .to_string()
                .contains(external.path().file_name().unwrap().to_str().unwrap())
        );
        assert!(
            !settings
                .to_string()
                .contains(grant["code"].as_str().unwrap())
        );
    }
    let (code, roots) = call(&server, "GET", "permissions/roots", Value::Null).await;
    assert_eq!(code, 200);
    assert_eq!(roots, json!([path]));
    assert_eq!(
        call(&server, "POST", "permissions/revoke", json!({"path":path}))
            .await
            .1["root_count"],
        0
    );
}
