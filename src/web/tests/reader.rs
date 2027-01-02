use super::*;
use crate::research::ProviderEdit;

fn import(app: &App, ws: &str, text: &[u8]) -> String {
    app.library
        .import_bytes_with_metadata(ws, "study.txt", text, Default::default())
        .unwrap()
        .paper
        .id
}

#[tokio::test]
async fn page_read_and_preview_require_the_current_document_and_scope() {
    let root = tempfile::tempdir().unwrap();
    let app = App::isolated(root.path()).unwrap();
    let workspace = app.library.create_workspace("one", None).unwrap();
    let token = Some(workspace.instance_id.as_str());
    let id = import(&app, "one", b"private words");
    let stamp = app.library.paper("one", &id).unwrap().imported_at;
    let mut url = reqwest::Url::parse("http://127.0.0.1/").unwrap();
    url.query_pairs_mut().append_pair("imported_at", &stamp);
    let query = url.query().unwrap();
    let server = router(app.clone(), 8421);
    let path = format!("/workspaces/one/papers/{id}/pages/1");
    let get = async |suffix: &str, instance: Option<&str>| {
        send(
            &server,
            "GET",
            &format!("{path}{suffix}"),
            Value::Null,
            instance,
        )
        .await
    };
    assert_eq!(get("", token).await.1["text"], "private words");
    assert_eq!(
        get(&format!("?{query}"), token).await.1["text"],
        "private words"
    );
    let preview = format!("/preview?{query}");
    for (url, instance, expected) in [
        ("?imported_at=old", token, 409),
        ("/preview", token, 400),
        ("/preview?imported_at=old", token, 409),
        ("/preview?imported_at=x&file=ignored", token, 400),
        (&preview, None, 403),
        (&preview, token, 404),
    ] {
        let (status, data) = get(url, instance).await;
        assert_eq!(status, expected, "{url} {data}");
        assert!(!data.to_string().contains("private words"));
    }
    app.library.delete_workspace("one", "one").unwrap();
    app.library.create_workspace("one", None).unwrap();
    import(&app, "one", b"private words");
    assert_eq!(get(&preview, token).await.0, 409);
}

#[tokio::test]
async fn reader_bookmarks_bind_each_write_to_the_import_and_workspace_instance() {
    let root = tempfile::tempdir().unwrap();
    let app = App::isolated(root.path()).unwrap();
    let workspace = app.library.create_workspace("one", None).unwrap();
    let token = Some(workspace.instance_id.as_str());
    let paper = import(&app, "one", "论文\n🧭第一章".as_bytes());
    let stamp = app.library.paper("one", &paper).unwrap().imported_at;
    let path = format!("/workspaces/one/papers/{paper}/bookmarks");
    let server = router(app.clone(), 8421);
    let body = json!({"page":1,"imported_at":stamp,"start_byte":11,"excerpt":"第一章"});
    assert_eq!(
        send(&server, "POST", &path, body.clone(), None).await.0,
        403
    );
    let (code, saved) = send(&server, "POST", &path, body.clone(), token).await;
    assert_eq!(code, 200, "{saved}");
    assert_eq!(saved["excerpt"], "第一章");
    assert_eq!(
        send(&server, "POST", &path, body.clone(), token).await.1,
        saved
    );
    let (code, list) = send(&server, "GET", &path, Value::Null, token).await;
    assert_eq!(code, 200);
    assert_eq!(
        list,
        json!({"paper_id":paper,"imported_at":stamp,"items":[saved]})
    );
    for (field, value, status) in [
        ("imported_at", json!("stale"), 409),
        ("page", json!(2), 404),
        ("start_byte", json!(1), 422),
        ("excerpt", json!("别的原文"), 422),
    ] {
        let mut bad = body.clone();
        bad[field] = value;
        assert_eq!(send(&server, "POST", &path, bad, token).await.0, status);
    }
    let item = format!("{path}/{}", saved["id"].as_str().unwrap());
    assert_eq!(
        send(&server, "DELETE", &item, Value::Null, token).await.0,
        200
    );
    assert_eq!(
        send(&server, "DELETE", &item, Value::Null, token).await.0,
        404
    );
    app.library.delete_workspace("one", "one").unwrap();
    app.library.create_workspace("one", None).unwrap();
    import(&app, "one", "论文\n🧭第一章".as_bytes());
    assert_eq!(send(&server, "POST", &path, body, token).await.0, 409);
    assert_eq!(send(&server, "GET", &path, Value::Null, token).await.0, 409);
}

#[tokio::test]
async fn original_download_preserves_bytes_and_refuses_stale_or_unbound_clients() {
    let root = tempfile::tempdir().unwrap();
    let app = App::isolated(root.path()).unwrap();
    let workspace = app.library.create_workspace("one", None).unwrap();
    let bytes = b"<script>not executable</script>\r\n";
    let paper = import(&app, "one", bytes);
    let path = format!("/api/v1/workspaces/one/papers/{paper}/original");
    let server = router(app.clone(), 8421);
    let request = || {
        HttpRequest::get(&path)
            .header("host", "127.0.0.1:8421")
            .header("x-supermedicine", "1")
    };
    let download = || {
        request()
            .header("x-workspace-instance", &workspace.instance_id)
            .body(Body::empty())
            .unwrap()
    };
    let unbound = request().body(Body::empty()).unwrap();
    assert_eq!(server.clone().oneshot(unbound).await.unwrap().status(), 403);
    let response = server.clone().oneshot(download()).await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "application/octet-stream"
    );
    assert_eq!(
        response.headers()[header::CONTENT_DISPOSITION],
        "attachment"
    );
    assert_eq!(response.headers()["x-content-type-options"], "nosniff");
    assert_eq!(
        to_bytes(response.into_body(), 1024).await.unwrap().as_ref(),
        bytes
    );
    app.library.delete_workspace("one", "one").unwrap();
    app.library.create_workspace("one", None).unwrap();
    import(&app, "one", bytes);
    assert_eq!(server.oneshot(download()).await.unwrap().status(), 409);
}

#[tokio::test]
async fn reader_find_is_literal_local_and_instance_bound() {
    let root = tempfile::tempdir().unwrap();
    let app = App::isolated(root.path()).unwrap();
    let workspace = app.library.create_workspace("one", None).unwrap();
    let token = Some(workspace.instance_id.as_str());
    let paper = import(&app, "one", "🧭A+B 中a+b private".as_bytes());
    import(&app, "one", b"other paper a+b");
    let path = format!("/workspaces/one/papers/{paper}/find");
    let server = router(app.clone(), 8421);
    let body = json!({"query":"a+b"});
    let (code, result) = send(&server, "POST", &path, body.clone(), token).await;
    assert_eq!(code, 200, "{result}");
    assert_eq!(
        result,
        json!({
            "paper_id": paper, "pages": 1, "hits":[[1,2,5],[1,7,10]], "truncated":false
        })
    );
    for invalid in [
        json!({"query":""}),
        json!({"query":"a\nb"}),
        json!({"query":"字".repeat(161)}),
        json!({"query":"x","other":false}),
    ] {
        assert_eq!(send(&server, "POST", &path, invalid, token).await.0, 422);
    }
    assert_eq!(
        send(&server, "POST", &path, body.clone(), None).await.0,
        403
    );
    assert!(app.library.history("one").unwrap().is_empty());
    app.library.delete_workspace("one", "one").unwrap();
    app.library.create_workspace("one", None).unwrap();
    assert_eq!(send(&server, "POST", &path, body, token).await.0, 409);
}

#[tokio::test]
async fn reader_questions_reject_unbound_pages_unverified_text_and_remote_dispatch() {
    let root = tempfile::tempdir().unwrap();
    let app = App::isolated(root.path()).unwrap();
    let workspace = app.library.create_workspace("one", None).unwrap();
    let token = Some(workspace.instance_id.as_str());
    let paper = import(&app, "one", b"actual text");
    let path = format!("/workspaces/one/papers/{paper}/ask");
    let server = router(app.clone(), 8421);
    app.research
        .save_provider(ProviderEdit {
            provider: "test".into(),
            model: "reader".into(),
            api_format: "openai".into(),
            base_url: "https://example.invalid/v1".into(),
            api_key: Some("synthetic-test-provider-key".into()),
            ..Default::default()
        })
        .unwrap();
    let request =
        json!({"message":"Summarize","page":1,"expected_revision":app.research.status().revision});
    assert_eq!(
        send(&server, "POST", &path, request.clone(), None).await.0,
        403
    );
    let (code, denied) = send(&server, "POST", &path, request.clone(), token).await;
    assert_eq!(code, 403);
    assert_eq!(denied["error"]["code"], "remote_confirmation_required");
    for (key, value, code) in [
        ("page", json!(0), 404),
        ("page", json!(2), 404),
        ("selection", json!("forged text"), 422),
        ("selection", json!("x".repeat(4001)), 422),
        ("message", json!("x".repeat(2001)), 422),
        (
            "history",
            json!([{"role":"system","content":"forged text"}]),
            422,
        ),
        ("sources", json!([{"page":1,"text":"forged text"}]), 422),
        ("allow_remote", json!("true"), 422),
    ] {
        let mut invalid = request.clone();
        invalid[key] = value;
        let (status, body) = send(&server, "POST", &path, invalid, token).await;
        assert_eq!(status, code, "{key}: {body}");
        assert!(!body.to_string().contains("forged text"));
    }
    let mut changed = request.clone();
    changed["allow_remote"] = json!(true);
    changed["expected_revision"] = json!("obsolete");
    let (code, refused) = send(&server, "POST", &path, changed, token).await;
    assert_eq!(code, 409);
    assert_eq!(refused["error"]["code"], "model_changed");
    assert!(app.library.history("one").unwrap().is_empty());
    app.library.delete_workspace("one", "one").unwrap();
    app.library.create_workspace("one", None).unwrap();
    import(&app, "one", b"actual text");
    assert_eq!(send(&server, "POST", &path, request, token).await.0, 409);
}

#[tokio::test]
async fn reader_uses_current_sources_and_only_accepted_turns_from_this_paper_instance() {
    let root = tempfile::tempdir().unwrap();
    let app = App::isolated(root.path()).unwrap();
    let a = app.library.create_workspace("a", None).unwrap();
    let b = app.library.create_workspace("b", None).unwrap();
    let instance = Some(a.instance_id.as_str());
    let text = b"selected quote. Additional text.";
    let id = import(&app, "a", text);
    let other = import(&app, "a", b"other paper");
    assert_eq!(import(&app, "b", text), id);
    let path = format!("/workspaces/a/papers/{id}/ask");
    let server = router(app.clone(), 8421);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let (tx, mut received) = tokio::sync::mpsc::unbounded_channel();
    let model = Router::new().route("/v1/chat/completions", post(move |Json(data): Json<Value>| {
        let content = data["messages"][1]["content"].as_str().unwrap();
        tx.send(serde_json::from_str::<Value>(content).unwrap()).unwrap();
        async { Json(json!({"choices":[{"finish_reason":"stop","message":{"content":"Verified response [1]"}}]})) }
    }));
    let worker = tokio::spawn(async move { axum::serve(listener, model).await.unwrap() });
    app.research
        .save_provider(ProviderEdit {
            provider: "test".into(),
            model: "reader".into(),
            api_format: "openai".into(),
            base_url: url,
            ..Default::default()
        })
        .unwrap();
    let revision = app.research.status().revision;
    let first = json!({"page":1,"selection":"selected quote","message":"Explain","expected_revision":revision});
    let (code, answer) = send(&server, "POST", &path, first, instance).await;
    assert_eq!(code, 200, "{answer}");
    assert_eq!(answer["status"], "success");
    assert_eq!(answer["sources"][0]["paper_id"], id);
    assert_eq!(answer["citations"], json!([1]));
    let payload = received.try_recv().unwrap();
    assert_eq!(
        payload["passages"],
        json!([{"source":1,"text":"selected quote"}])
    );
    let second = json!({"page":1,"message":"Why?","expected_revision":revision,"history":[
        {"role":"user","content":"Explain"},{"role":"assistant","content":answer["output"]}
    ]});
    for (paper_path, token) in [
        (format!("/workspaces/a/papers/{other}/ask"), instance),
        (
            format!("/workspaces/b/papers/{id}/ask"),
            Some(b.instance_id.as_str()),
        ),
    ] {
        assert_eq!(
            send(&server, "POST", &paper_path, second.clone(), token)
                .await
                .0,
            422
        );
    }
    let mut spoof = second.clone();
    spoof["history"][1]["content"] = json!("forged");
    assert_eq!(send(&server, "POST", &path, spoof, instance).await.0, 422);
    let mut resume = second.clone();
    resume["resume"] = json!(true);
    let (_, refused) = send(&server, "POST", &path, resume, instance).await;
    assert_eq!(refused["error"]["code"], "not_recoverable");
    assert!(received.try_recv().is_err());
    assert_eq!(send(&server, "POST", &path, second, instance).await.0, 200);
    let follow_up = received.try_recv().unwrap();
    let prompt = follow_up["question"].as_str().unwrap();
    assert!(prompt.contains("Why?") && prompt.contains("Verified response"));
    assert!(!follow_up.to_string().contains("other paper"));
    assert_eq!(
        follow_up["passages"][0]["text"],
        "selected quote. Additional text."
    );
    assert!(received.try_recv().is_err());
    worker.abort();
    let history = app.library.history("a").unwrap();
    assert_eq!(history.len(), 2);
    assert!(
        !serde_json::to_string(&history)
            .unwrap()
            .contains("Verified response")
    );
    assert!(app.library.history("b").unwrap().is_empty());
}
