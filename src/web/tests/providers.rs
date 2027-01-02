use super::*;

fn edit(id: &str, model: &str) -> Value {
    json!({"provider":id,"model":model,"api_format":"openai","base_url":"http://127.0.0.1:11434/v1"})
}

#[tokio::test]
async fn installed_models_are_scoped_to_one_saved_route_and_never_select_or_disclose_a_model() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let count = Arc::new(AtomicUsize::new(0));
    let calls = Arc::clone(&count);
    let daemon = Router::new().route(
        "/team/api/tags",
        get(move |headers: HeaderMap| async move {
            calls.fetch_add(1, Ordering::SeqCst);
            assert!(headers.get("authorization").is_none());
            assert!(headers.get("x-api-key").is_none());
            Json(json!({"models":[
                {"name":"sample:local","size":42,"digest":"synthetic-private-digest"},
                {"name":"sample:cloud"},
                {"name":"hosted","remote_host":"synthetic-private-server"}
            ]}))
        }),
    );
    let listener = listen(0).await.unwrap();
    let address = listener.local_addr().unwrap();
    let mock = tokio::spawn(async move { axum::serve(listener, daemon).await.unwrap() });
    let root = tempfile::tempdir().unwrap();
    let server = router(App::isolated(root.path()).unwrap(), 8421);
    let provider = json!({"provider":"local","model":"original","api_format":"ollama",
        "base_url":format!("http://{address}/team/api/chat")});
    let saved = request(&server, "POST", "/llm/providers", provider, 200).await;
    let revision = saved["revision"].as_str().unwrap();
    let other = request(
        &server,
        "POST",
        "/llm/providers",
        edit("other", "other-model"),
        200,
    )
    .await;
    let list = "/llm/providers/local/models";
    for query in ["", "?expected_revision=", "?expected_revision=%20"] {
        let invalid = request(&server, "GET", &format!("{list}{query}"), Value::Null, 422).await;
        assert_eq!(invalid["error"]["code"], "invalid_input");
    }
    for path in [
        "/llm/ollama/models?base_url=synthetic-private-url",
        "/llm/providers/local/models?expected_revision=old&url=synthetic-private-url",
        "/llm/providers/local/models?expected_revision=old&expected_revision=fake",
    ] {
        request(&server, "GET", path, Value::Null, 400).await;
    }
    request(
        &server,
        "GET",
        &format!("{list}?expected_revision=old"),
        Value::Null,
        409,
    )
    .await;
    let incompatible = format!(
        "/llm/providers/other/models?expected_revision={}",
        other["revision"].as_str().unwrap()
    );
    let invalid = request(&server, "GET", &incompatible, Value::Null, 422).await;
    assert_eq!(invalid["error"]["code"], "invalid_provider_options");
    assert_eq!(count.load(Ordering::SeqCst), 0);
    let results = request(
        &server,
        "GET",
        &format!("{list}?expected_revision={revision}"),
        Value::Null,
        200,
    )
    .await;
    assert_eq!(
        results,
        json!({"revision":revision,"models":[{"name":"sample:local","size":42}]})
    );
    let current = request(&server, "GET", "/llm/current", Value::Null, 200).await;
    assert_eq!(current["provider"], "other");
    let local = request(&server, "GET", "/llm/providers/local", Value::Null, 200).await;
    assert_eq!(local["model"], "original");
    assert_eq!(local["revision"], revision);
    assert_eq!(count.load(Ordering::SeqCst), 1);
    mock.abort();
}

async fn request(server: &Router, verb: &str, path: &str, body: Value, expected: u16) -> Value {
    let (code, data) = send(server, verb, path, body, None).await;
    assert_eq!(code, expected, "{verb} {path}");
    if expected == 409 {
        assert_eq!(data["error"]["code"], "model_changed");
    }
    assert!(!data.to_string().contains("synthetic-private"));
    data
}

#[tokio::test]
async fn rejected_edits_do_not_clear_the_new_credential_or_change_the_selected_provider() {
    let root = tempfile::tempdir().unwrap();
    let server = router(App::isolated(root.path()).unwrap(), 8421);
    let create = "/llm/providers?create_only=true";
    let first = request(&server, "POST", create, edit("demo", "v1"), 200).await;
    request(&server, "POST", create, edit("demo", "overwrite"), 409).await;
    let revision = first["revision"].as_str().unwrap();
    let update = format!("/llm/providers?expected_revision={revision}");
    let mut protected = edit("demo", "v2");
    protected["api_key"] = json!("synthetic-private-credential-2");
    let saved = request(&server, "POST", &update, protected, 200).await;
    assert_ne!(saved["revision"], revision);
    assert_eq!(saved["has_api_key"], true);
    let current = request(&server, "GET", "/llm/current", Value::Null, 200).await;
    let list = request(&server, "GET", "/llm/providers", Value::Null, 200).await;
    assert_eq!(list["current_provider"], "demo");
    assert_eq!(current["revision"], saved["revision"]);
    assert_eq!(list["providers"][0]["revision"], saved["revision"]);
    assert_eq!(
        request(&server, "GET", "/llm/providers/demo", Value::Null, 200).await,
        saved
    );
    request(
        &server,
        "POST",
        "/llm/providers",
        edit("other", "another"),
        200,
    )
    .await;
    let mut clear = edit("demo", "stale");
    clear["clear_api_key"] = json!(true);
    request(&server, "POST", &update, clear.clone(), 409).await;
    request(
        &server,
        "DELETE",
        &format!("/llm/providers/demo?expected_revision={revision}"),
        Value::Null,
        409,
    )
    .await;
    request(
        &server,
        "POST",
        &format!("/llm/switch?expected_revision={revision}"),
        json!({"provider":"demo"}),
        409,
    )
    .await;
    let after = request(&server, "GET", "/llm/providers/demo", Value::Null, 200).await;
    assert_eq!(after["model"], "v2");
    assert_eq!(after["has_api_key"], true);
    assert_eq!(after["revision"], saved["revision"]);
    assert_eq!(after["selected"], false);
    let latest = after["revision"].as_str().unwrap();
    request(
        &server,
        "POST",
        &format!("/llm/switch?expected_revision={latest}"),
        json!({"provider":"demo"}),
        200,
    )
    .await;
    let current = request(&server, "GET", "/llm/current", Value::Null, 200).await;
    assert_eq!(current["revision"], latest);
    let cleared = request(
        &server,
        "POST",
        &format!("/llm/providers?expected_revision={latest}"),
        clear,
        200,
    )
    .await;
    assert_eq!(cleared["has_api_key"], false);
    assert_ne!(cleared["revision"], latest);
}

#[tokio::test]
async fn deleted_or_recreated_names_do_not_revalidate_old_actions_and_legacy_writes_still_work() {
    let root = tempfile::tempdir().unwrap();
    let app = App::isolated(root.path()).unwrap();
    let server = router(app.clone(), 8421);
    let saved = request(
        &server,
        "POST",
        "/llm/providers",
        edit("demo", "original"),
        200,
    )
    .await;
    let version = saved["revision"].as_str().unwrap();
    let delete = format!("/llm/providers/demo?expected_revision={version}");
    let update = format!("/llm/providers?expected_revision={version}");
    let switch = format!("/llm/switch?expected_revision={version}");
    request(&server, "DELETE", &delete, Value::Null, 200).await;
    assert!(app.research.status().provider.is_empty());
    for recreate in [false, true] {
        if recreate {
            let replaced = request(
                &server,
                "POST",
                "/llm/providers?create_only=true",
                edit("demo", "original"),
                200,
            )
            .await;
            assert_ne!(replaced["revision"], version);
        }
        request(&server, "POST", &update, edit("demo", "stale"), 409).await;
        request(&server, "POST", &switch, json!({"provider":"demo"}), 409).await;
        request(&server, "DELETE", &delete, Value::Null, 409).await;
        assert_eq!(
            app.research.providers().unwrap().len(),
            usize::from(recreate)
        );
    }
    let next = request(
        &server,
        "POST",
        "/llm/providers",
        edit("demo", "legacy"),
        200,
    )
    .await;
    assert_eq!(next["model"], "legacy");
    request(
        &server,
        "POST",
        "/llm/switch",
        json!({"provider":"demo"}),
        200,
    )
    .await;
    request(&server, "DELETE", "/llm/providers/demo", Value::Null, 200).await;
    assert!(app.research.providers().unwrap().is_empty());
}

#[tokio::test]
async fn malformed_preconditions_are_rejected_without_reflecting_query_or_writing() {
    let root = tempfile::tempdir().unwrap();
    let app = App::isolated(root.path()).unwrap();
    let server = router(app.clone(), 8421);
    for (method, path, body) in [
        ("POST", "/llm/providers", edit("demo", "bad")),
        ("DELETE", "/llm/providers/demo", Value::Null),
        ("POST", "/llm/switch", json!({"provider":"demo"})),
    ] {
        for (query, expected) in [
            ("expected_revision=", 422),
            ("expected_revision=%20%20", 422),
            (
                "expected_revision=synthetic-private&expected_revision=again",
                400,
            ),
            ("unexpected_revision=synthetic-private", 400),
            ("create_only=synthetic-private", 400),
        ] {
            request(
                &server,
                method,
                &format!("{path}?{query}"),
                body.clone(),
                expected,
            )
            .await;
        }
        let status = if path == "/llm/providers" { 422 } else { 400 };
        request(
            &server,
            method,
            &format!("{path}?create_only=true&expected_revision=synthetic-private"),
            body,
            status,
        )
        .await;
    }
    assert!(app.research.providers().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_writes_to_one_revision_have_exactly_one_winner() {
    let root = tempfile::tempdir().unwrap();
    let app = App::isolated(root.path()).unwrap();
    let server = router(app.clone(), 8421);
    let mut query = "create_only=true".to_string();
    for _ in 0..2 {
        let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(3));
        let start = |model: &'static str| {
            let gate = barrier.clone();
            let server = server.clone();
            let path = format!("/llm/providers?{query}");
            tokio::spawn(async move {
                gate.wait().await;
                send(&server, "POST", &path, edit("demo", model), None).await
            })
        };
        let left = start("left");
        let right = start("right");
        barrier.wait().await;
        let mut replies = [left.await.unwrap(), right.await.unwrap()];
        replies.sort_by_key(|r| r.0);
        assert_eq!([replies[0].0, replies[1].0], [200, 409]);
        assert_eq!(replies[1].1["error"]["code"], "model_changed");
        let current = app.research.status();
        assert_eq!(replies[0].1["revision"], current.revision);
        assert_eq!(replies[0].1["model"], current.model);
        query = format!("expected_revision={}", current.revision);
    }
}

#[tokio::test]
async fn broken_native_routes_are_redacted_and_must_be_explicitly_reconfigured() {
    let root = tempfile::tempdir().unwrap();
    let app = App::isolated(root.path()).unwrap();
    let server = router(app.clone(), 8421);
    let good = request(
        &server,
        "POST",
        "/llm/providers",
        edit("good", "available"),
        200,
    )
    .await;
    let mut broken = edit("demo", "before");
    broken["api_key"] = json!("synthetic-private-old-key");
    let original = request(&server, "POST", "/llm/providers", broken, 200).await;
    let db = rusqlite::Connection::open(root.path().join("research.sqlite3")).unwrap();
    db.execute("UPDATE providers SET model='synthetic-private-model',url='http://localhost:0/?token=synthetic-private-url' WHERE name='demo'",[]).unwrap();
    let list = request(&server, "GET", "/llm/providers", Value::Null, 200).await;
    assert_eq!(list["providers"].as_array().unwrap().len(), 2);
    let bad = request(&server, "GET", "/llm/providers/demo", Value::Null, 200).await;
    assert_eq!(bad["invalid_config"], true);
    assert_eq!(bad["key_locked"], true);
    assert_eq!(bad["has_api_key"], true);
    assert_eq!(bad["selected"], true);
    for field in ["api_format", "base_url", "model"] {
        assert_eq!(bad[field], "");
    }
    let version = bad["revision"].as_str().unwrap();
    assert_ne!(original["revision"], version);
    assert_eq!(
        app.research.provider_for_edit("demo").unwrap().unwrap().1,
        version
    );
    let current = request(&server, "GET", "/llm/current", Value::Null, 200).await;
    assert_eq!(current["configured"], false);
    let good_revision = good["revision"].as_str().unwrap();
    request(
        &server,
        "POST",
        &format!("/llm/switch?expected_revision={good_revision}"),
        json!({"provider":"good"}),
        200,
    )
    .await;
    request(
        &server,
        "POST",
        &format!("/llm/switch?expected_revision={version}"),
        json!({"provider":"demo"}),
        422,
    )
    .await;
    assert_eq!(app.research.status().model, "available");
    let target = format!("/llm/providers?expected_revision={version}");
    let blocked = request(&server, "POST", &target, edit("demo", "repaired"), 422).await;
    assert_eq!(blocked["error"]["code"], "credential_unavailable");
    let mut replacement = edit("demo", "repaired");
    replacement["clear_api_key"] = json!(true);
    let repaired = request(&server, "POST", &target, replacement, 200).await;
    assert_eq!(repaired["invalid_config"], false);
    assert_eq!(repaired["has_api_key"], false);
    assert_ne!(repaired["revision"], version);
    assert!(app.research.status().configured);
    request(
        &server,
        "DELETE",
        &format!("/llm/providers/demo?expected_revision={version}"),
        Value::Null,
        409,
    )
    .await;
}
