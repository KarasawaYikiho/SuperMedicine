use super::*;
use crate::research::Evidence;
use axum::{
    body::Body,
    http::{Uri, header::CONTENT_TYPE},
    routing::post,
};

fn edit(url: &str) -> ProviderEdit {
    ProviderEdit {
        provider: "native".into(),
        model: "local-cloud:latest".into(),
        api_format: "ollama".into(),
        base_url: url.into(),
        ..Default::default()
    }
}

fn sample() -> Vec<Evidence> {
    vec![Evidence {
        paper_id: "local-paper".into(),
        title: "Synthetic title".into(),
        page: 2,
        text: "原文证据".into(),
    }]
}

#[test]
fn explicit_protocol_does_not_inherit_credentials_or_change_existing_compatible_profiles() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path();
    let url = "http://localhost:11434";
    let imported = load(
        home,
        None,
        &[
            ("SM_LLM_API_FORMAT", "ollama"),
            ("SM_LLM_MODEL", "local"),
            ("SM_LLM_BASE_URL", url),
            ("SM_LLM_API_KEY", "synthetic-cloud-value"),
        ],
    )
    .unwrap();
    let profile = &imported.profiles["environment"];
    assert!(profile.ready() && !profile.remote && profile.api_key.is_empty());
    let legacy = with_yaml(home,json!({"llm":{"providers":{"ollama":{"base_url":"http://localhost:11434/v1","model":"legacy"}}}}),&[]).unwrap();
    assert_eq!(legacy.profiles["ollama"].api_format, "openai");
    for (field, value) in [
        ("api_key", "synthetic"),
        ("api_key_env", "IGNORED"),
        ("model", "native:8b-cloud"),
        ("base_url", "https://example.invalid"),
    ] {
        let mut item = json!({"api_format":"ollama","model":"local","base_url":url});
        item[field] = json!(value);
        assert!(matches!(
            with_yaml(home, json!({"llm":{"providers":{"demo":item}}}), &[]),
            Err(E::Config)
        ));
    }
    let app = Research::isolated(home).unwrap();
    let mut saved = edit(url);
    saved.api_key = Some("synthetic-key-for-tests".into());
    assert!(matches!(app.save_provider(saved), Err(E::Config)));
    let mut old = edit(url);
    old.api_format = "openai".into();
    old.api_key = Some("synthetic-key-for-tests".into());
    app.save_provider(old).unwrap();
    assert!(matches!(app.save_provider(edit(url)), Err(E::KeyChange)));
    assert_eq!(app.status().api_format, "openai");
    let mut clear = edit(url);
    clear.clear_api_key = true;
    let info = app.save_provider(clear).unwrap();
    assert!(!info.has_api_key && !info.remote && app.status().configured);
}

#[tokio::test]
async fn native_messages_and_summary_preserve_local_policy_caps_usage_and_sources() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!(
        "http://localhost:{}/proxy/api/chat/",
        listener.local_addr().unwrap().port()
    );
    let config = json!({"llm":{"provider":"native","providers":{"native":{
        "api_format":"ollama","base_url":url,"model":"local:7b","max_tokens":512,
        "top_k":12,"top_p":0.7,"temperature":0.2
    }}}});
    let app = Research::open(
        home,
        with_yaml(home, config, &[("SM_LLM_API_KEY", "unrelated-cloud-value")]).unwrap(),
    )
    .unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let router = Router::new().fallback(post(move |uri:Uri,headers:HeaderMap,Json(body):Json<Value>| {
        let summary=body["options"]["num_predict"] == 64;
        tx.send((uri,headers,body)).unwrap();
        async move {
            let (mime,body) = if summary {
                ("application/json",r#"{"message":{"role":"assistant","content":"摘要","thinking":"private"},"done":true,"done_reason":"stop","prompt_eval_count":10,"eval_count":2}"#)
            } else {
                ("application/x-ndjson",r#"{"model":"local:7b","message":{"role":"assistant","thinking":"private","content":""},"done":false}
{"model":"local:7b","message":{"role":"assistant","content":"原文"},"done":false}
{"model":"local:7b","message":{"role":"assistant","content":"证据 [1]"},"done":false}
{"model":"local:7b","message":{"role":"assistant","content":""},"done":true,"done_reason":"stop","prompt_eval_count":7,"eval_count":3}
"#)
            };
            let chunks=body.bytes().map(|b|Ok::<_,std::convert::Infallible>(vec![b]));
            ([(CONTENT_TYPE,mime)],Body::from_stream(futures_util::stream::iter(chunks)))
        }
    }));
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let options = AskOptions::default();
    let answer = app.ask("w", "q", &sample(), options.clone()).await.unwrap();
    assert_eq!(answer.text, "原文证据 [1]");
    assert_eq!(answer.citations, [1]);
    assert!(answer.sources == sample());
    assert_eq!(
        (answer.usage.input_tokens, answer.usage.output_tokens),
        (7, 3)
    );
    let summary = app
        .summarize_conversation("w", &json!({"turns":[]}), 64, &options, &|| true)
        .await
        .unwrap();
    assert_eq!(summary.as_deref(), Some("摘要"));
    let runs = app.runs("w", 5).unwrap();
    assert_eq!(runs.len(), 2);
    assert_eq!(
        (runs[0].usage.input_tokens, runs[0].usage.output_tokens),
        (10, 2)
    );
    for limit in [512, 64] {
        let (uri, headers, body) = rx.try_recv().unwrap();
        assert_eq!(uri.path(), "/proxy/api/chat");
        assert!(!headers.contains_key("authorization") && !headers.contains_key("x-api-key"));
        assert_eq!(body["model"], "local:7b");
        assert_eq!(body["stream"], false);
        assert_eq!(
            body["options"],
            json!({"num_predict":limit,"top_k":12,"top_p":0.7,"temperature":0.2})
        );
        assert!(body.get("max_tokens").is_none());
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["messages"][1]["role"], "user");
        assert!(!body.to_string().contains("unrelated-cloud-value"));
    }
    assert!(rx.try_recv().is_err());
    server.abort();
}

#[tokio::test]
async fn native_replies_and_diagnostics_cannot_bypass_review_or_pollute_a_summary() {
    let root = tempfile::tempdir().unwrap();
    let app = Research::isolated(root.path()).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    app.save_provider(edit(&format!(
        "http://{}/api",
        listener.local_addr().unwrap()
    )))
    .unwrap();
    let replies=std::sync::Arc::new(std::sync::Mutex::new([
        json!({"message":{"role":"assistant","content":"Answer [2]"},"done":true,"done_reason":"stop"}),
        json!({"message":{"role":"assistant","content":"api_key=untrusted [1]"},"done":true,"done_reason":"stop"}),
        json!({"error":"untrusted diagnostic","done":true,"done_reason":"stop"}),
        json!({"message":{"role":"assistant","content":"untrusted [1]"},"done":true,"done_reason":"stop","details":{"is_cloud":true}}),
        json!({"message":{"role":"assistant","content":"<think>untrusted</think>"},"done":true,"done_reason":"stop"}),
        json!({"message":{"role":"assistant","content":"untrusted summary"},"done":true,"done_reason":"stop","remote":true}),
    ].into_iter()));
    let router = Router::new().route(
        "/api/chat",
        post(move || {
            let next = replies.lock().unwrap().next().unwrap();
            async move { Json(next) }
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let options = AskOptions::default();
    for expected in [E::Citation, E::Incomplete, E::Incomplete, E::Incomplete] {
        let error = app
            .ask("w", "q", &sample(), options.clone())
            .await
            .err()
            .unwrap();
        assert_eq!(error, expected);
        assert!(!error.to_string().contains("untrusted"));
    }
    for _ in 0..2 {
        let result = app
            .summarize_conversation("w", &json!({"turns":[]}), 64, &options, &|| true)
            .await
            .unwrap();
        assert_eq!(result, None);
    }
    let runs = app.runs("w", 10).unwrap();
    assert_eq!(runs.len(), 6);
    assert!(runs.iter().all(|run| run.state == "failed"));
    assert!(!serde_json::to_string(&runs).unwrap().contains("untrusted"));
    server.abort();
}
