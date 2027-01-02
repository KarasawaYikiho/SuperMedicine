use super::*;
use crate::app::{App, Conversation, Error, PaperQuestion};
use crate::research::AskOptions;
use axum::{Json, Router, http::HeaderMap};
use serde_json::json;

mod import;
mod ollama;
mod sources;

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
fn malformed_replacement_credentials_never_silently_reuse_or_change_a_key() {
    let dir = tempfile::tempdir().unwrap();
    let app = Research::isolated(dir.path()).unwrap();
    let edit = |key: &str| ProviderEdit {
        provider: "lab".into(),
        model: "sample".into(),
        api_format: "openai".into(),
        base_url: "https://example.invalid/v1".into(),
        api_key: Some(key.into()),
        ..Default::default()
    };
    let initial = app.save_provider(edit("synthetic-model-key")).unwrap();
    for bad in [" ", "\t", " spaced", "trailing ", "two\nlines", "\r\n"] {
        assert!(matches!(app.save_provider(edit(bad)), Err(E::Config)));
        let current = app.current().unwrap().unwrap();
        assert!(current.api_key == "synthetic-model-key" && current.revision == initial.revision);
    }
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

#[test]
fn endpoint_uses_the_exact_transport_spelling_and_checks_the_decoded_key() {
    for (raw, format, expected) in [
        (
            "http://LOCALHOST:80/proxy/chat/completions",
            "openai",
            "http://127.0.0.1/proxy",
        ),
        (
            "http://[::1]:4100/proxy/v1/messages",
            "anthropic",
            "http://[::1]:4100/proxy/v1",
        ),
        (
            "https://[::ffff:127.0.0.1]:8100/test",
            "responses",
            "https://[::ffff:7f00:1]:8100/test",
        ),
        (
            "https://gateway.invalid/tenant/a%20b/%E4%B8%AD/responses",
            "openai_responses",
            "https://gateway.invalid/tenant/a%20b/%E4%B8%AD",
        ),
        (
            "https://gateway.invalid/{item}/chat/completions",
            "openai",
            "https://gateway.invalid/%7Bitem%7D",
        ),
    ] {
        let dest = destination(raw, format).unwrap();
        assert_eq!(dest.base, expected);
        assert_eq!(dest.route, api_path(dest.format).unwrap());
        assert_eq!(destination(&dest.base, dest.format).unwrap(), dest);
    }
    let edit = ProviderEdit {
        provider: "test".into(),
        model: "basic".into(),
        api_format: "openai".into(),
        base_url: "https://example.invalid/synth%65tic/v1".into(),
        ..Default::default()
    };
    assert!(matches!(
        Profile::new(&edit, "synthetic".into(), String::new()),
        Err(E::Config)
    ));
    assert!(Profile::new(&edit, "different".into(), String::new()).is_ok());
}

#[test]
fn unverifiable_native_identities_remain_hidden_and_cannot_be_overwritten_or_deleted() {
    let root = tempfile::tempdir().unwrap();
    let app = Research::isolated(root.path()).unwrap();
    let edit = |id: &str| ProviderEdit {
        provider: id.into(),
        model: "sample".into(),
        api_format: "openai".into(),
        base_url: "http://localhost:11434/v1".into(),
        ..Default::default()
    };
    let good = app.save_provider(edit("good")).unwrap();
    let db = connect(&app.db).unwrap();
    let sensitive_id = format!("sk-{}", "x".repeat(24));
    for (name, revision) in [
        ("bad-id", "not-a-uuid".to_owned()),
        ("noncanonical Name", Uuid::new_v4().to_string()),
        (sensitive_id.as_str(), Uuid::new_v4().to_string()),
        ("nil", Uuid::nil().to_string()),
    ] {
        db.execute("INSERT INTO providers(name,model,format,url,key,revision) VALUES(?1,'synthetic-private','openai','http://localhost:1122','',?2)",params![name,revision]).unwrap();
    }
    let all = app.providers().unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].revision, good.revision);
    assert_eq!(all[0].provider, "good");
    for id in ["bad-id", "nil"] {
        assert!(matches!(app.provider_for_edit(id), Err(E::Storage)));
        assert!(matches!(app.save_provider(edit(id)), Err(E::Storage)));
        assert!(matches!(
            app.save_provider_checked(edit(id), None),
            Err(E::Storage)
        ));
        assert_eq!(app.select_provider(id), Err(E::Storage));
        assert_eq!(app.delete_provider(id), Err(E::Storage));
        assert_eq!(
            app.delete_provider_checked(id, Some("stale")),
            Err(E::Storage)
        );
    }
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM providers WHERE model='synthetic-private'",
            [],
            |r| r.get::<_, u32>(0)
        )
        .unwrap(),
        4
    );
    assert_eq!(app.status().provider, "good");
}

#[tokio::test]
async fn repair_rechecks_a_broken_protocol_and_never_reuses_a_decryptable_old_key() {
    let root = tempfile::tempdir().unwrap();
    let app = Research::isolated(root.path()).unwrap();
    let edit = || ProviderEdit {
        provider: "legacy".into(),
        model: "local".into(),
        api_format: "openai".into(),
        base_url: "http://localhost:11434/v1".into(),
        ..Default::default()
    };
    let original = app.save_provider(edit()).unwrap();
    let db = connect(&app.db).unwrap();
    let revision: String = db
        .query_row("SELECT revision FROM providers", [], |r| r.get(0))
        .unwrap();
    let legacy_format = "obsolete-synthetic-private";
    let original_key = Binding {
        provider: "legacy",
        format: legacy_format,
        url: &original.base_url,
        revision: &revision,
    }
    .seal(&app.store, "synthetic-private-old")
    .unwrap();
    db.execute(
        "UPDATE providers SET format=?1,key=?2",
        params![legacy_format, original_key],
    )
    .unwrap();
    let (info, first) = app.provider_for_edit("legacy").unwrap().unwrap();
    assert!(info.invalid_config && info.has_api_key && info.key_locked);
    assert!(
        !serde_json::to_string(&info)
            .unwrap()
            .contains("synthetic-private")
    );
    assert!(app.current().unwrap().is_none());
    assert_eq!(app.select_provider("legacy"), Err(E::Config));
    assert!(matches!(app.save_provider(edit()), Err(E::LockedKey)));
    assert!(matches!(
        app.save_provider_checked(edit(), Some(&first)),
        Err(E::LockedKey)
    ));
    let evidence = crate::research::Evidence {
        paper_id: "id".into(),
        title: "Synthetic".into(),
        page: 1,
        text: "A passage.".into(),
    };
    assert_eq!(
        app.ask("w", "q", &[evidence], AskOptions::default())
            .await
            .err(),
        Some(E::Unconfigured)
    );
    assert_eq!(app.monitor("w").unwrap()["permission_audit"]["allowed"], 0);
    db.execute("UPDATE providers SET model='changed-synthetic-private'", [])
        .unwrap();
    let replace = || ProviderEdit {
        api_key: Some("synthetic-private-new".into()),
        ..edit()
    };
    assert!(matches!(
        app.save_provider_checked(replace(), Some(&first)),
        Err(E::ModelChanged)
    ));
    let second = app.providers().unwrap().pop().unwrap().revision;
    assert_ne!(first, second);
    let repaired = app.save_provider_checked(replace(), Some(&second)).unwrap();
    assert!(!repaired.invalid_config && repaired.has_api_key && !repaired.key_locked);
    assert_eq!(
        app.current().unwrap().unwrap().api_key,
        "synthetic-private-new"
    );
    assert_eq!(app.status().revision, repaired.revision);
}

#[test]
fn invalid_utf8_credentials_stay_locked_until_cleared_or_replaced() {
    let root = tempfile::tempdir().unwrap();
    let edit = |id: &str| ProviderEdit {
        provider: id.into(),
        model: "sample".into(),
        api_format: "openai".into(),
        base_url: "http://localhost:11434/v1".into(),
        ..Default::default()
    };
    let open = || Research::isolated(root.path()).unwrap();
    let app = open();
    app.save_provider(edit("healthy")).unwrap();
    app.save_provider(edit("locked")).unwrap();
    let db = connect(&app.db).unwrap();
    drop(app);
    for clear in [true, false] {
        db.execute(
            "UPDATE providers SET key=CAST(X'FF' AS TEXT) WHERE name='locked'",
            [],
        )
        .unwrap();
        let app = open();
        let locked = app.status();
        assert!(locked.key_locked && !locked.configured);
        let list = app.providers().unwrap();
        assert_eq!(list.len(), 2);
        let bad = list.iter().find(|p| p.provider == "locked").unwrap();
        assert!(bad.key_locked && !bad.invalid_config);
        app.select_provider("healthy").unwrap();
        assert!(app.status().configured);
        assert!(matches!(
            app.save_provider(edit("locked")),
            Err(E::LockedKey)
        ));
        let raw: Vec<u8> = db
            .query_row(
                "SELECT CAST(key AS BLOB) FROM providers WHERE name='locked'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(raw, [0xff]);
        let repaired = app
            .save_provider_checked(
                ProviderEdit {
                    clear_api_key: clear,
                    api_key: (!clear).then(|| "synthetic-private-replaced".into()),
                    ..edit("locked")
                },
                Some(&bad.revision),
            )
            .unwrap();
        assert!(!repaired.key_locked && app.status().configured);
        assert_eq!(repaired.has_api_key, !clear);
        assert_ne!(bad.revision, repaired.revision);
    }
}

#[test]
fn an_unreadable_selection_preserves_other_profiles_without_choosing_a_fallback() {
    let root = tempfile::tempdir().unwrap();
    let mut app = Research::isolated(root.path()).unwrap();
    app.save_provider(ProviderEdit {
        provider: "valid".into(),
        model: "local".into(),
        api_format: "openai".into(),
        base_url: "http://localhost:1234/v1".into(),
        ..Default::default()
    })
    .unwrap();
    app.external.selected = Some("valid".into());
    let db = connect(&app.db).unwrap();
    db.execute("UPDATE selection SET name=CAST(X'FF' AS TEXT)", [])
        .unwrap();
    assert!(!app.status().configured);
    let entries = app.providers().unwrap();
    assert_eq!(entries.len(), 1);
    assert!(!entries[0].selected && !entries[0].invalid_config);
    let original: Vec<u8> = db
        .query_row("SELECT CAST(name AS BLOB) FROM selection", [], |r| r.get(0))
        .unwrap();
    assert_eq!(original, [0xff]);
    app.select_provider("valid").unwrap();
    assert!(app.status().configured);
}

#[test]
fn damaged_route_bytes_do_not_hide_healthy_rows_or_turn_into_reusable_destinations() {
    let root = tempfile::tempdir().unwrap();
    let app = Research::isolated(root.path()).unwrap();
    let edit = |id: &str| ProviderEdit {
        provider: id.into(),
        model: "sample".into(),
        api_format: "openai".into(),
        base_url: "http://localhost:11434/v1".into(),
        ..Default::default()
    };
    app.save_provider(edit("healthy")).unwrap();
    let db = connect(&app.db).unwrap();
    for field in ["model", "format", "url"] {
        app.save_provider(edit("damaged")).unwrap();
        db.execute(
            &format!("UPDATE providers SET {field}=CAST(X'FF' AS TEXT) WHERE name='damaged'"),
            [],
        )
        .unwrap();
        let list = app.providers().unwrap();
        assert_eq!(list.len(), 2);
        let damaged = list.iter().find(|p| p.provider == "damaged").unwrap();
        assert!(
            damaged.invalid_config
                && damaged.model.is_empty()
                && damaged.base_url.is_empty()
                && damaged.api_format.is_empty()
        );
        assert!(!app.status().configured);
        assert_eq!(app.select_provider("damaged"), Err(E::Config));
        app.select_provider("healthy").unwrap();
        assert!(app.status().configured);
        db.execute(
            &format!("UPDATE providers SET {field}=CAST(X'FE' AS TEXT) WHERE name='damaged'"),
            [],
        )
        .unwrap();
        assert!(matches!(
            app.save_provider_checked(edit("damaged"), Some(&damaged.revision)),
            Err(E::ModelChanged)
        ));
        let (_, revision) = app.provider_for_edit("damaged").unwrap().unwrap();
        assert!(
            !app.save_provider_checked(edit("damaged"), Some(&revision))
                .unwrap()
                .invalid_config
        );
    }
}
