use super::*;
use crate::research::ProviderEdit;

const PATH: &str = "/workspaces/a/chat-archives";

fn sample() -> Value {
    json!({"title":"文献对照","turns":[{"question":"有多少组?","answer":"**两组** [1]。","page":3,"sources":[{"title":"论文甲","page":3}]}]})
}

#[tokio::test]
async fn archive_is_neither_a_cursor_nor_a_reviewed_activity() {
    let dir = tempfile::tempdir().unwrap();
    let app = App::isolated(dir.path()).unwrap();
    let owner = app.library.create_workspace("a", None).unwrap();
    let token = Some(owner.instance_id.as_str());
    let server = router(app.clone(), 8421);
    let before = app.library.history("a").unwrap();
    assert_eq!(send(&server, "POST", PATH, sample(), None).await.0, 403);
    assert_eq!(
        send(&server, "POST", PATH, sample(), Some("stale")).await.0,
        409
    );
    let (code, summary) = send(&server, "POST", PATH, sample(), token).await;
    assert_eq!(code, 200, "{summary}");
    assert_eq!(summary["turn_count"], 1);
    assert_eq!(summary["verified"], false);
    assert!(summary.get("turns").is_none());
    let id = summary["id"].as_str().unwrap();
    let detail = format!("{PATH}/{id}");
    let search = format!("{PATH}/search");
    let (code, all) = send(&server, "GET", PATH, Value::Null, token).await;
    assert_eq!(code, 200);
    assert_eq!(
        all,
        json!({"items":[summary],"offset":0,"total":1,"limit":20})
    );
    let (code, found) = send(
        &server,
        "POST",
        &search,
        json!({"q":"两组","offset":0}),
        token,
    )
    .await;
    assert_eq!(code, 200);
    assert_eq!(found, all);
    let (code, copy) = send(&server, "GET", &detail, Value::Null, token).await;
    assert_eq!(code, 200);
    assert_eq!(copy["turns"], sample()["turns"]);
    assert_eq!(copy["verified"], false);
    assert_eq!(send(&server, "PUT", &detail, sample(), token).await.0, 405);
    assert_eq!(send(&server, "POST", &detail, sample(), token).await.0, 405);
    let reuse = json!({"message":"继续","workspace_id":"a","expected_revision":"",
        "agent_mode":"single","conversation":{"cursor":id,"budget":4096,"auto":true}});
    let (status, rejected) = send(&server, "POST", "/chat", reuse, token).await;
    assert_eq!(status, 409, "{rejected}");
    assert_eq!(rejected["error"]["code"], "context_expired");
    assert_eq!(app.library.history("a").unwrap(), before);
    assert_eq!(
        send(
            &server,
            "DELETE",
            &detail,
            json!({"confirm":"another"}),
            token
        )
        .await
        .0,
        422
    );
    let remove = json!({"confirm":id});
    assert_eq!(
        send(&server, "DELETE", &detail, remove.clone(), token)
            .await
            .1,
        json!({"ok":true})
    );
    assert_eq!(
        send(&server, "GET", &detail, Value::Null, token).await.0,
        404
    );
    assert_eq!(
        send(&server, "DELETE", &detail, remove.clone(), token)
            .await
            .0,
        404
    );
    app.library.delete_workspace("a", "a").unwrap();
    app.library.create_workspace("a", None).unwrap();
    for (verb, uri, body) in [
        ("GET", PATH, Value::Null),
        ("POST", PATH, sample()),
        ("POST", &search, json!({"q":"test"})),
        ("GET", &detail, Value::Null),
        ("DELETE", &detail, remove),
    ] {
        assert_eq!(send(&server, verb, uri, body.clone(), token).await.0, 409);
        assert_eq!(send(&server, verb, uri, body, None).await.0, 403);
    }
}

#[tokio::test]
async fn snapshots_never_echo_or_store_credentials_drafts_or_transport_fields() {
    let dir = tempfile::tempdir().unwrap();
    let app = App::isolated(dir.path()).unwrap();
    let owner = app.library.create_workspace("a", None).unwrap();
    let token = Some(owner.instance_id.as_str());
    let server = router(app.clone(), 8421);
    let secret = "opaque-synthetic-value";
    app.research
        .save_provider(ProviderEdit {
            provider: "test".into(),
            model: "chat".into(),
            api_format: "openai".into(),
            base_url: "https://example.invalid/v1".into(),
            api_key: Some(secret.into()),
            ..Default::default()
        })
        .unwrap();
    for (path, field) in [
        ("", "draft"),
        ("", "verified"),
        ("", "request"),
        ("/turns/0", "cursor"),
        ("/turns/0", "reasoning"),
        ("/turns/0", "response"),
        ("/turns/0", "history"),
        ("/turns/0/sources/0", "text"),
        ("/turns/0/sources/0", "path"),
        ("/turns/0/sources/0", "paper_id"),
    ] {
        let mut raw = sample();
        raw.pointer_mut(path).unwrap()[field] = json!(secret);
        let (code, error) = send(&server, "POST", PATH, raw, token).await;
        assert_eq!(code, 422, "{error}");
        assert!(!error.to_string().contains(secret));
    }
    let mut raw = sample();
    raw["turns"][0]["answer"] = json!(format!("回答 {secret}"));
    let (code, error) = send(&server, "POST", PATH, raw, token).await;
    assert_eq!(code, 422, "{error}");
    assert!(!error.to_string().contains(secret));
    assert_eq!(error["error"]["code"], "sensitive_input");
    app.research
        .save_provider(ProviderEdit {
            provider: "second".into(),
            model: "local".into(),
            api_format: "ollama".into(),
            base_url: "http://127.0.0.1:11434".into(),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(app.research.status().provider, "second");
    let mut old_key = sample();
    old_key["turns"][0]["sources"][0]["title"] = json!(format!("旧服务 {secret}"));
    let (code, error) = send(&server, "POST", PATH, old_key, token).await;
    assert_eq!(code, 422, "{error}");
    assert_eq!(error["error"]["code"], "sensitive_input");
    assert!(!error.to_string().contains(secret));
    let mut oversized = sample();
    oversized["turns"][0]["answer"] = json!("x".repeat(2 * 1024 * 1024));
    assert_eq!(send(&server, "POST", PATH, oversized, token).await.0, 413);
    let (code, list) = send(&server, "GET", PATH, Value::Null, token).await;
    assert_eq!(code, 200);
    assert_eq!(list["total"], 0);
}
