use super::*;
use crate::app::{App, Conversation, Error, PaperQuestion};
use crate::research::AskOptions;
use axum::{Json, Router, http::HeaderMap};
use serde_json::json;

fn load(home: &Path, path: Option<&str>, vars: &[(&str, &str)]) -> Result<External> {
    External::load_with(path.map(Into::into), || Some(home.to_owned()), &|name| {
        Ok(vars
            .iter()
            .find(|(key, _)| name == *key)
            .map(|(_, v)| v.to_string()))
    })
}

fn with_yaml(home: &Path, config: Value, vars: &[(&str, &str)]) -> Result<External> {
    let bytes = serde_json::to_vec(&config).unwrap();
    let file = home.join("config.yaml");
    std::fs::write(&file, &bytes).unwrap();
    let result = load(home, Some("  ~/config.yaml  "), vars);
    assert_eq!(std::fs::read(file).unwrap(), bytes);
    result
}

#[test]
fn explicit_path_is_read_only_and_unknown_sm_keys_do_not_override_settings() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let blank = load(home, Some("  "), &[]).unwrap();
    assert!(blank.policies.is_empty() && blank.profiles.is_empty());
    assert_eq!(blank.retrieval.top_k, 6);
    assert_eq!(blank.retrieval.max_context_chars, 12_000);
    assert!(matches!(
        load(home, Some("~/missing.yaml"), &[]),
        Err(E::Config)
    ));
    let config = r#"
llm:
  provider: ''
  last_provider: OpenRouter
  providers:
  - name: OpenRouter
    timeout: '12.5'
    format: openai_responses
    max_tokens: "42"
    temperature: '0.75'
    top_p: '0.8'
  - baseURL: http://localhost:9988/v1
    model: m1
agents: {max_steps: "2", max_retries: "0"}
rag: {top_k: '9', max_context_chars: '1200', min_score: '0.25'}
"#;
    std::fs::write(home.join("config.yaml"), config).unwrap();
    let settings = load(
        home,
        Some(" ~/config.yaml "),
        &[
            ("OPENROUTER_API_KEY", "fake-provider-key"),
            ("SM_AGENTS_MAX_STEPS", "10"),
            ("SM_RAG_TOP_K", "30"),
            ("SM_PROJECT_ROOT", "elsewhere"),
            ("SM_LLM_MAX_TOKENS", "5000"),
        ],
    )
    .unwrap();
    assert_eq!(settings.policies[0].0, home.join("policies"));
    assert_eq!(settings.selected.as_deref(), Some("openrouter"));
    assert_eq!(
        settings.profiles["provider_1"].base_url,
        "http://127.0.0.1:9988/v1"
    );
    let profile = &settings.profiles["openrouter"];
    assert_eq!(profile.base_url, "https://openrouter.ai/api/v1");
    assert_eq!(profile.model, "anthropic/claude-3.5-sonnet");
    assert!(profile.ready());
    assert_eq!(profile.timeout, 12.5);
    assert_eq!(profile.generation["max_output_tokens"], 42);
    assert_eq!(profile.generation["temperature"], 0.75);
    assert_eq!(profile.generation["top_p"], 0.8);
    assert_eq!(settings.authorize(true, true), Err(E::Policy));
    assert_eq!(settings.max_retries, Some(0));
    assert_eq!(settings.retrieval.top_k, 9);
    assert_eq!(settings.retrieval.max_context_chars, 1200);
    assert_eq!(settings.retrieval.min_score, 0.25);
    assert_eq!(
        std::fs::read_to_string(home.join("config.yaml")).unwrap(),
        config
    );
    let no_path = load(home, None, &[]).unwrap();
    assert!(no_path.profiles.is_empty());
}

#[test]
fn invalid_legacy_limits_fail_closed_without_echoing_values() {
    let home = tempfile::tempdir().unwrap();
    for bad in [
        json!(null),
        json!({"top_k":0}),
        json!({"top_k":"33"}),
        json!({"top_k":true}),
        json!({"max_context_chars":-1}),
        json!({"max_context_chars":"1.5"}),
        json!({"max_context_chars":65537}),
        json!({"min_score":"NaN"}),
        json!({"min_score":-0.001}),
        json!({"min_score":"test-private-value"}),
    ] {
        let Err(error) = with_yaml(home.path(), json!({"rag":bad}), &[]) else {
            panic!("invalid limits accepted")
        };
        assert_eq!(error.code(), "invalid_retrieval_limits");
        assert!(error.to_string().contains("max_context_chars"));
        assert!(!error.to_string().contains("test-private-value"));
    }
    for (field, value) in [
        ("max_tokens", json!("2.0")),
        ("top_k", json!("4")),
        ("timeout", json!("181")),
        ("temperature", json!("Infinity")),
        ("top_p", json!(false)),
        ("max_output_tokens", json!("5")),
        ("max_tokens", json!(1_000_001)),
        ("max_tokens", json!("0")),
    ] {
        let mut item = json!({"base_url":"http://localhost:9898/v1","model":"local"});
        item[field] = value;
        assert!(matches!(
            with_yaml(home.path(), json!({"llm":{"providers":{"x":item}}}), &[]),
            Err(E::Config)
        ));
    }
    for bad in [
        json!({"max_steps":"0"}),
        json!({"max_retries":-1}),
        json!({"max_retries":true}),
    ] {
        assert!(matches!(
            with_yaml(home.path(), json!({"agents":bad}), &[]),
            Err(E::Config)
        ));
    }
}

#[test]
fn key_inference_respects_opt_out_and_changes_of_origin_or_protocol() {
    let home = tempfile::tempdir().unwrap();
    let mut raw = json!({"llm":{"provider":"openai","providers":{
        "openai":{"baseURL":"https://example.invalid/v1","model":"m1"},
        "custom-proxy":{"baseURL":"https://other.invalid/v1","model":"m2"}
    }}});
    let cloud = [("OPENAI_API_KEY", "test-cloud-credential")];
    let loaded = with_yaml(home.path(), raw.clone(), &cloud).unwrap();
    assert!(loaded.profiles["openai"].ready());
    assert!(!loaded.profiles["custom-proxy"].ready());
    for opt_out in [json!(""), json!("  "), json!(null)] {
        raw["llm"]["providers"]["openai"]["api_key_env"] = opt_out;
        let loaded = with_yaml(home.path(), raw.clone(), &cloud).unwrap();
        assert!(loaded.profiles["openai"].api_key.is_empty());
    }
    raw["llm"]["providers"]["openai"]["api_key"] = json!("file-test-key");
    for change in [
        ("SM_LLM_BASE_URL", "https://elsewhere.invalid/v1"),
        ("SM_LLM_BASE_URL", "http://localhost:8081/v1"),
        ("SM_LLM_API_FORMAT", "anthropic"),
    ] {
        let loaded = with_yaml(
            home.path(),
            raw.clone(),
            &[change, ("SM_LLM_API_KEY", "test-generic-key")],
        )
        .unwrap();
        assert!(loaded.profiles["openai"].api_key.is_empty());
    }
    let loaded = with_yaml(home.path(), raw, &[("SM_LLM_MODEL", "m3")]).unwrap();
    assert_eq!(loaded.profiles["openai"].api_key, "file-test-key");
}

#[test]
fn startup_provider_respects_later_explicit_switches_and_never_persists_environment_secrets() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let service = Research::isolated(home).unwrap();
    for provider in ["first", "saved"] {
        service
            .save_provider(ProviderEdit {
                provider: provider.into(),
                model: "m".into(),
                api_format: "openai".into(),
                base_url: "http://localhost:9876/v1".into(),
                ..Default::default()
            })
            .unwrap();
    }
    let named = load(home, None, &[("SM_LLM_PROVIDER", "first")]).unwrap();
    let only_id = Research::open(home, named).unwrap();
    assert_eq!(only_id.status().provider, "first");
    assert_eq!(service.status().provider, "saved");
    let secret = "fake-environment-secret";
    let env = load(
        home,
        None,
        &[
            ("SM_LLM_PROVIDER", "runtime"),
            ("SM_LLM_MODEL", "temporary"),
            ("SM_LLM_BASE_URL", "http://localhost:7777/v1"),
            ("SM_LLM_API_KEY", secret),
        ],
    )
    .unwrap();
    let app = Research::open(home, env).unwrap();
    assert_eq!(app.status().provider, "runtime");
    assert_eq!(app.current().unwrap().unwrap().api_key, secret);
    let list = app.providers().unwrap();
    assert!(!serde_json::to_string(&list).unwrap().contains(secret));
    assert_eq!(list.iter().filter(|item| item.selected).count(), 1);
    assert_eq!(service.status().provider, "saved");
    app.clone().select_provider("first").unwrap();
    assert_eq!(app.status().provider, "first");
    assert!(
        !service
            .providers()
            .unwrap()
            .iter()
            .any(|p| p.provider == "runtime" || p.has_api_key)
    );
    only_id.delete_provider("first").unwrap();
    assert!(only_id.status().provider.is_empty());
    assert!(service.status().provider.is_empty());
}

#[tokio::test]
async fn workspace_and_reader_send_only_bounded_verified_text_and_the_bound_local_key() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let mut app = App::isolated(home).unwrap();
    let w = app.library.create_workspace("sample", None).unwrap();
    let ws = &w.id;
    let instance = &w.instance_id;
    let scoped = app.library.for_workspace(ws, instance);
    let first = "quartz 中🧪甲";
    let second = "quartz 中🧪乙";
    let paper = scoped
        .import_bytes(ws, "one.txt", first.as_bytes())
        .unwrap()
        .paper;
    scoped
        .import_bytes(ws, "two.txt", second.as_bytes())
        .unwrap();
    assert_eq!(scoped.search(ws, "quartz", 6).unwrap().len(), 2);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let router = Router::new().fallback(move |headers: HeaderMap, Json(body): Json<Value>| {
        tx.send((headers, body)).unwrap();
        async { Json(json!({"status":"completed","output_text":"Answer [1]"})) }
    });
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let vars = [
        ("SM_LLM_API_KEY", "generic-test-cloud-key"),
        ("OPENAI_API_KEY", "test-provider-cloud-key"),
        ("UNIT_PROXY_KEY", "test-local-credential"),
    ];
    let mut config = json!({
        "llm":{"provider":"openai","providers":{"openai":{
            "base_url":url,"model":"local", "api_format":"responses", "max_tokens":"42"
        }}},
        "rag":{"top_k":"1","max_context_chars":12_000}
    });
    let service = |config: &Value| {
        Research::open(home, with_yaml(home, config.clone(), &vars).unwrap()).unwrap()
    };
    app.research = service(&config);
    let answer = app
        .ask(ws, instance, "quartz", AskOptions::default())
        .await
        .unwrap();
    assert_eq!(answer.sources.len(), 1);
    assert_eq!(answer.sources[0].text.chars().count(), 10);
    let (headers, body) = rx.try_recv().unwrap();
    assert!(!headers.contains_key("authorization") && !headers.contains_key("x-api-key"));
    assert_eq!(body["max_output_tokens"], 42);
    assert!(body.get("max_tokens").is_none());

    config["llm"]["providers"]["openai"]["api_key_env"] = json!("UNIT_PROXY_KEY");
    config["rag"] = json!({"top_k":2,"max_context_chars":19});
    app.research = service(&config);
    let (answer, _) = app
        .ask_conversation(
            ws,
            instance,
            "quartz",
            crate::app::source_options(&app.research, false, false, false),
            Conversation::default(),
        )
        .await
        .unwrap();
    assert_eq!(answer.sources.len(), 2);
    assert_eq!(answer.sources[1].text, "quartz 中🧪");
    assert_eq!(answer.sources[1].page, 1);
    assert_eq!(answer.citations, [1]);
    let (headers, body) = rx.try_recv().unwrap();
    assert_eq!(headers["authorization"], "Bearer test-local-credential");
    let payload: Value = serde_json::from_str(body["input"].as_str().unwrap()).unwrap();
    assert_eq!(payload["passages"][1]["text"], answer.sources[1].text);
    assert_eq!(payload["passages"][1]["source"], 2);
    assert!(!body.to_string().contains("credential"));
    let question = |selection: &str| PaperQuestion {
        message: "quartz".into(),
        page: 1,
        selection: selection.into(),
        history: vec![],
    };
    config["rag"]["max_context_chars"] = json!(9);
    app.research = service(&config);
    let (answer, _) = app
        .ask_paper(
            ws,
            instance,
            &paper.id,
            question(""),
            AskOptions::default(),
            None,
        )
        .await
        .unwrap();
    assert_eq!(answer.sources[0].text, "quartz 中🧪");
    assert_eq!(answer.sources[0].paper_id, paper.id);
    let (_, body) = rx.try_recv().unwrap();
    assert!(!body.to_string().contains('甲'));
    assert_eq!(scoped.history(ws).unwrap().len(), 3);
    assert!(
        matches!(app.ask_paper(ws,instance,&paper.id,question(first),AskOptions::default(),None).await,
        Err(Error::Invalid(message)) if message.contains("max_context_chars"))
    );
    for limits in [
        json!({"max_context_chars":0}),
        json!({"min_score":1_000_000}),
    ] {
        config["rag"] = limits;
        app.research = service(&config);
        assert!(matches!(
            app.ask(ws, instance, "quartz", AskOptions::default()).await,
            Err(Error::Research(E::NoEvidence))
        ));
    }
    assert!(rx.try_recv().is_err());
    assert_eq!(scoped.history(ws).unwrap().len(), 3);
    server.abort();
}
