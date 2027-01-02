use super::*;
use axum::{
    body::{Body, to_bytes},
    http::Request as HttpRequest,
};
use tower::ServiceExt;

mod access_gate;
mod chat_archives;
mod conversation;
mod logs;
mod native_tools;
mod notes;
mod numeric_json;
mod providers;
mod reader;
mod studies;
mod upload;

async fn send(
    router: &Router,
    verb: &str,
    path: &str,
    body: Value,
    instance: Option<&str>,
) -> (u16, Value) {
    let mut request = HttpRequest::builder()
        .uri(format!("/api/v1{path}"))
        .method(verb)
        .header("host", "127.0.0.1:8421")
        .header("x-supermedicine", "1")
        .header("content-type", "application/json");
    if let Some(instance) = instance {
        request = request.header("x-workspace-instance", instance);
    }
    let response = router
        .clone()
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let code = response.status().as_u16();
    assert_eq!(response.headers()["cache-control"], "no-store");
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (code, serde_json::from_slice(&bytes).unwrap())
}

#[test]
fn browser_boundary_requires_local_host_and_explicit_api_header() {
    let host = "127.0.0.1:8421";
    let scope = Boundary::new(host.parse().unwrap(), None).unwrap();
    for (origin, declared, header, ok) in [
        ("http://127.0.0.1:8421", host, "1", true),
        ("http://127.0.0.1:8421", host, "0", false),
        ("https://example.test", host, "1", false),
        ("null", host, "1", false),
        ("http://127.0.0.1:8421", "other.test:8421", "1", false),
    ] {
        let req = HttpRequest::builder()
            .method("POST")
            .uri("/api/v1/workspaces")
            .header("host", declared)
            .header("origin", origin)
            .header("x-supermedicine", header)
            .body(Body::empty())
            .unwrap();
        assert_eq!(permitted(&req, &scope), ok);
    }
}

#[tokio::test]
async fn only_an_opted_in_server_can_be_stopped_via_http() {
    let dir = tempfile::tempdir().unwrap();
    let app = App::isolated(dir.path()).unwrap();
    let desktop = router(app.clone(), 8421);
    let (code, body) = send(&desktop, "POST", "/shutdown", Value::Null, None).await;
    assert_eq!(code, 503);
    assert_eq!(body["error"]["code"], "shutdown_unavailable");
    let signal = std::sync::Arc::new(tokio::sync::Notify::new());
    let managed = routes(app, 8421, Control(Some(signal.clone())), false);
    let (code, body) = send(&managed, "POST", "/shutdown", Value::Null, None).await;
    assert_eq!(code, 200);
    assert_eq!(body["status"], "closing");
    tokio::time::timeout(std::time::Duration::from_secs(1), signal.notified())
        .await
        .unwrap();
}

#[tokio::test]
async fn rejects_stale_writes_and_never_reflects_secret_or_cross_workspace_data() {
    let dir = tempfile::tempdir().unwrap();
    let app = App::isolated(dir.path()).unwrap();
    let server = router(app.clone(), 8421);
    let (code, created) = send(
        &server,
        "POST",
        "/workspaces",
        json!({"id":"project","name":"文献回顾"}),
        None,
    )
    .await;
    assert_eq!(code, 200);
    let generation = created["instance_id"].as_str();
    let url = "/workspaces/project";
    assert_eq!(send(&server, "GET", url, Value::Null, None).await.0, 403);
    let bad = json!({"api_key":"sensitive field value","provider":[]});
    let (code, response) = send(&server, "POST", "/llm/providers", bad, None).await;
    assert!(code >= 400);
    assert!(!response.to_string().contains("sensitive field value"));
    assert!(
        send(&server, "DELETE", url, json!({"confirm":true}), generation)
            .await
            .0
            >= 400
    );
    assert_eq!(
        send(
            &server,
            "DELETE",
            url,
            json!({"confirm":"project"}),
            generation
        )
        .await
        .0,
        200
    );
    app.library.create_workspace("project", None).unwrap();
    assert_eq!(
        send(
            &server,
            "DELETE",
            url,
            json!({"confirm":"project"}),
            generation
        )
        .await
        .0,
        409
    );
    assert_eq!(app.library.workspaces().unwrap().len(), 1);
}

#[tokio::test]
async fn page_provenance_round_trips_from_file_upload_to_search() {
    let dir = tempfile::tempdir().unwrap();
    let app = App::isolated(dir.path()).unwrap();
    let w = app.library.create_workspace("study", None).unwrap();
    let server = router(app, 8421);
    let body = "Only synthetic evidence about outcome assessment.";
    let req = HttpRequest::builder()
        .method("POST")
        .uri("/api/v1/workspaces/study/papers/upload?filename=sample.txt")
        .header("host", "127.0.0.1:8421")
        .header("x-supermedicine", "1")
        .header("x-workspace-instance", &w.instance_id)
        .body(Body::from(body))
        .unwrap();
    let r = server.clone().oneshot(req).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let (_, hits) = send(
        &server,
        "GET",
        "/workspaces/study/search?q=synthetic",
        Value::Null,
        Some(&w.instance_id),
    )
    .await;
    let paper = hits[0]["paper_id"].as_str().unwrap();
    let (code, report) = send(
        &server,
        "GET",
        "/workspaces/study/search?q=synthetic&diagnostics=true",
        Value::Null,
        Some(&w.instance_id),
    )
    .await;
    assert_eq!(code, 200);
    assert_eq!(report["hits"], hits);
    assert_eq!(report["diagnostics"]["indexed_passages"], 1);
    assert_eq!(report["diagnostics"]["matched_terms"], 1);
    assert_eq!(report["diagnostics"]["truncated"], false);
    let (_, page) = send(
        &server,
        "GET",
        &format!("/workspaces/study/papers/{paper}/pages/1"),
        Value::Null,
        Some(&w.instance_id),
    )
    .await;
    assert_eq!(page["text"], body);
}

#[tokio::test]
async fn preview_execution_and_review_are_bound_to_the_selected_instance() {
    let root = tempfile::tempdir().unwrap();
    let app = App::isolated(root.path()).unwrap();
    let a = app.library.create_workspace("a", None).unwrap();
    let b = app.library.create_workspace("b", None).unwrap();
    let instance = Some(a.instance_id.as_str());
    let server = router(app.clone(), 8421);
    let base = "/workspaces/a/tools/rust/stats.descriptive";
    let args = json!({"data":[2,4,6]});
    assert_ne!(
        send(
            &server,
            "POST",
            &format!("{base}/run"),
            args.clone(),
            instance
        )
        .await
        .0,
        200
    );
    assert_eq!(
        send(
            &server,
            "POST",
            "/workspaces/a/tools",
            json!({"selections":["rust/stats.descriptive"]}),
            instance
        )
        .await
        .0,
        200
    );
    let (code, preview) = send(
        &server,
        "POST",
        &format!("{base}/prepare"),
        json!({"dry_run":true,"parameters":args}),
        instance,
    )
    .await;
    assert_eq!(code, 200);
    assert_eq!(preview["executed"], false);
    assert!(preview.get("output").is_none());
    let (code, value) = send(
        &server,
        "POST",
        &format!("{base}/run"),
        args.clone(),
        instance,
    )
    .await;
    assert_eq!(code, 200);
    assert_eq!(value["output"]["mean"].as_f64(), Some(4.0));
    let (code, item) = send(
        &server,
        "POST",
        "/self-evolution/generate",
        json!({"workspace_id":"a","instruction":"核对文献出处"}),
        instance,
    )
    .await;
    assert_eq!(code, 200);
    let id = item["id"].as_str().unwrap();
    let request = format!("/self-evolution/{id}/confirm");
    let (code, _) = send(
        &server,
        "POST",
        &format!("{request}?workspace_id=b"),
        Value::Null,
        Some(&b.instance_id),
    )
    .await;
    assert_ne!(code, 200);
    let (code, approved) = send(
        &server,
        "POST",
        &format!("{request}?workspace_id=a"),
        Value::Null,
        instance,
    )
    .await;
    assert_eq!(code, 200);
    assert_eq!(approved["result"]["download_ready"], true);
    assert_ne!(approved["id"], id);
    app.library.delete_workspace("a", "a").unwrap();
    app.library.create_workspace("a", None).unwrap();
    assert_eq!(
        send(&server, "POST", &format!("{base}/run"), args, instance)
            .await
            .0,
        409
    );
    assert_eq!(
        send(
            &server,
            "GET",
            "/self-evolution?workspace_id=a",
            Value::Null,
            instance
        )
        .await
        .0,
        409
    );
}

#[tokio::test]
async fn desktop_appearance_survives_reopen_and_is_private_to_the_desktop() {
    let dir = tempfile::tempdir().unwrap();
    let path = "/settings/appearance";
    let open = || App::isolated(dir.path()).unwrap();
    let desktop = || routes(open(), 8421, Control(None), true);
    let server = desktop();
    assert_eq!(
        send(&server, "GET", path, Value::Null, None).await,
        (200, Value::Null)
    );
    let mut data = json!({"mode":"dark", "accent":"#3281AB", "background":"",
        "image":"data:image/jpeg;base64,/9j/2Q==","opacity":32,"glass":true,"motion":false,"fold":true});
    assert_eq!(send(&server, "POST", path, data.clone(), None).await.0, 200);
    drop(server);
    let server = desktop();
    assert_eq!(send(&server, "GET", path, Value::Null, None).await.1, data);
    data.as_object_mut().unwrap().remove("image");
    data["opacity"] = json!(0);
    assert_eq!(send(&server, "POST", path, data.clone(), None).await.0, 200);
    let stored = send(&server, "GET", path, Value::Null, None).await.1;
    assert_eq!(stored["opacity"], 0);
    assert_eq!(stored["image"], "data:image/jpeg;base64,/9j/2Q==");
    for (key, value) in [
        ("image", json!("https://example.invalid/image")),
        ("image", json!("data:image/jpeg;base64,ZmFrZQ==")),
        ("accent", json!("url(file:///secret)")),
        ("opacity", json!(101)),
        ("mode", json!("other")),
    ] {
        let mut invalid = data.clone();
        invalid[key] = value;
        assert_eq!(send(&server, "POST", path, invalid, None).await.0, 422);
    }
    data["image"] = json!("");
    assert_eq!(send(&server, "POST", path, data.clone(), None).await.0, 200);
    assert_eq!(send(&server, "GET", path, Value::Null, None).await.1, data);
    drop(server);
    let browser = router(open(), 8421);
    assert_eq!(send(&browser, "GET", path, Value::Null, None).await.0, 404);
}

#[tokio::test]
async fn damaged_desktop_fields_are_isolated_and_reads_never_rewrite_them() {
    let dir = tempfile::tempdir().unwrap();
    let app = App::isolated(dir.path()).unwrap();
    let path = "/settings/appearance";
    let server = routes(app.clone(), 8421, Control(None), true);
    let mut data = json!({"mode":"light","accent":"#345678","background":"#333333",
        "opacity":42,"glass":false,"motion":false,"fold":false});
    assert_eq!(send(&server, "POST", path, data.clone(), None).await.0, 200);
    app.library
        .transaction(None, true, |tx| {
            tx.execute(
                "UPDATE desktop_appearance SET image='invalid-old-image'",
                [],
            )?;
            Ok(())
        })
        .unwrap();
    let mut expected = data.clone();
    expected["image"] = json!("");
    assert_eq!(
        send(&server, "GET", path, Value::Null, None).await,
        (200, expected.clone())
    );
    data["opacity"] = json!(28);
    assert_eq!(send(&server, "POST", path, data, None).await.0, 200);
    expected["opacity"] = json!(28);
    assert_eq!(
        send(&server, "GET", path, Value::Null, None).await.1,
        expected
    );
    app.library
        .transaction(None, true, |tx| {
            let raw: String =
                tx.query_row("SELECT image FROM desktop_appearance", [], |r| r.get(0))?;
            assert_eq!(raw, "invalid-old-image");
            tx.execute(
                "UPDATE desktop_appearance SET mode='bad', accent='not-a-color', opacity=1000",
                [],
            )?;
            Ok(())
        })
        .unwrap();
    expected["mode"] = json!("system");
    expected["accent"] = json!("");
    expected["opacity"] = json!(32);
    assert_eq!(
        send(&server, "GET", path, Value::Null, None).await.1,
        expected
    );
    expected["image"] = json!("data:image/jpeg;base64,/9j/2Q==");
    assert_eq!(
        send(&server, "POST", path, expected.clone(), None).await.0,
        200
    );
    drop(server);
    drop(app);
    let reopened = routes(
        App::isolated(dir.path()).unwrap(),
        8421,
        Control(None),
        true,
    );
    assert_eq!(
        send(&reopened, "GET", path, Value::Null, None).await.1,
        expected
    );
}
