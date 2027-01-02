use super::*;

fn ignored(report: &Value, name: &str, reason: &str) -> bool {
    report["ignored_env"]
        .as_array()
        .unwrap()
        .contains(&json!({"name":name,"reason":reason}))
}

#[test]
fn explicit_limits_tighten_defaults_and_yaml_without_opening_new_permissions() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let limits = [
        ("SM_RAG_TOP_K", "2"),
        ("SM_RAG_MAX_CONTEXT_CHARS", "0"),
        ("SM_RAG_MIN_SCORE", "0.5"),
        ("SM_AGENTS_MAX_STEPS", "1"),
        ("SM_AGENTS_MAX_RETRIES", "0"),
        ("SM_PERMISSION_MODE", "full"),
        ("SM_AGENTS_MODE", "multi"),
        ("SM_LLM_MAX_TOKENS", "0"),
    ];
    let settings = load(root, None, &limits).unwrap();
    assert_eq!(settings.retrieval.top_k, 2);
    assert_eq!(settings.retrieval.max_context_chars, 0);
    assert_eq!(settings.retrieval.min_score, 0.5);
    assert_eq!(settings.retry_limit(), 0);
    assert_eq!(settings.authorize(true, false), Err(E::Policy));
    assert!(settings.authorize(false, false).is_ok());
    let service = Research::open(root, settings).unwrap();
    let report = service.config_diagnostics().unwrap();
    assert_eq!(report["config_file_loaded"], false);
    assert_eq!(report["env_override_keys"].as_array().unwrap().len(), 5);
    for (name, _) in &limits[5..] {
        assert!(!report.to_string().contains(name));
    }
    let restricted = json!({"rag":{"top_k":1,"min_score":1.0,"max_context_chars":0},"agents":{"max_steps":1,"max_retries":0}});
    let settings = with_yaml(
        root,
        restricted,
        &[
            ("SM_RAG_TOP_K", "2"),
            ("SM_RAG_MIN_SCORE", "0"),
            ("SM_RAG_MAX_CONTEXT_CHARS", "20"),
            ("SM_AGENTS_MAX_STEPS", "4"),
            ("SM_AGENTS_MAX_RETRIES", "1"),
        ],
    )
    .unwrap();
    assert_eq!(settings.retrieval.top_k, 1);
    assert_eq!(settings.retrieval.min_score, 1.0);
    assert_eq!(settings.retrieval.max_context_chars, 0);
    assert_eq!(settings.retry_limit(), 0);
    assert_eq!(settings.authorize(true, true), Err(E::Policy));
    let report = Research::open(root, settings)
        .unwrap()
        .config_diagnostics()
        .unwrap();
    assert_eq!(report["env_override_keys"], json!(["SM_CONFIG"]));
    for (name, _) in &limits[..5] {
        assert!(ignored(&report, name, "would_relax_limit"));
    }
}

#[test]
fn empty_default_equal_and_malformed_limits_preserve_validation_boundaries() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let settings = load(
        root,
        None,
        &[("SM_RAG_MIN_SCORE", "0"), ("SM_AGENTS_MAX_RETRIES", "3")],
    )
    .unwrap();
    assert_eq!(settings.retrieval.top_k, 6);
    assert_eq!(settings.retrieval.max_context_chars, 12_000);
    assert_eq!(settings.retry_limit(), 3);
    assert!(settings.authorize(true, false).is_ok());
    let report = Research::open(root, settings)
        .unwrap()
        .config_diagnostics()
        .unwrap();
    assert!(ignored(&report, "SM_RAG_MIN_SCORE", "same_limit"));
    assert!(ignored(&report, "SM_AGENTS_MAX_RETRIES", "same_limit"));
    for (name, bad) in [
        ("SM_RAG_TOP_K", "0"),
        ("SM_RAG_TOP_K", "33"),
        ("SM_RAG_MAX_CONTEXT_CHARS", "65537"),
        ("SM_RAG_MAX_CONTEXT_CHARS", "-1"),
        ("SM_RAG_MIN_SCORE", "NaN"),
        ("SM_RAG_MIN_SCORE", "-0.1"),
        ("SM_RAG_MIN_SCORE", "inf"),
        ("SM_AGENTS_MAX_STEPS", "0"),
        ("SM_AGENTS_MAX_STEPS", "1.5"),
        ("SM_AGENTS_MAX_RETRIES", "-1"),
        ("SM_AGENTS_MAX_RETRIES", "4294967296"),
    ] {
        let expected = if name.starts_with("SM_RAG") {
            E::RetrievalConfig
        } else {
            E::AgentLimits
        };
        assert_eq!(load(root, None, &[(name, bad)]).err(), Some(expected));
    }
    // A seemingly safe environment value must not mask an invalid file.
    for (file, name) in [
        (json!({"rag":{"top_k":0}}), "SM_RAG_TOP_K"),
        (
            json!({"rag":{"max_context_chars":-1}}),
            "SM_RAG_MAX_CONTEXT_CHARS",
        ),
        (json!({"rag":{"min_score":"NaN"}}), "SM_RAG_MIN_SCORE"),
        (json!({"agents":{"max_steps":0}}), "SM_AGENTS_MAX_STEPS"),
        (
            json!({"agents":{"max_retries":-1}}),
            "SM_AGENTS_MAX_RETRIES",
        ),
    ] {
        assert!(with_yaml(root, file, &[(name, "1")]).is_err());
    }
}

#[test]
fn diagnosis_follows_the_actual_active_selection_without_exposing_credential_bindings() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let service = Research::isolated(root).unwrap();
    service
        .save_provider(ProviderEdit {
            provider: "saved-local".into(),
            model: "local".into(),
            api_format: "openai".into(),
            base_url: "http://localhost:9090/v1".into(),
            ..Default::default()
        })
        .unwrap();
    let yaml = json!({"llm":{"provider":"demo","providers":{"demo":{
        "model":"private-model","base_url":"https://example.invalid/v1","api_key_env":"PRIVATE_BOUND_KEY"
    }}}});
    let settings = with_yaml(
        root,
        yaml.clone(),
        &[
            ("SM_LLM_PROVIDER", "demo"),
            ("SM_LLM_MODEL", "private-runtime"),
            ("PRIVATE_BOUND_KEY", "private-value"),
        ],
    )
    .unwrap();
    let service = Research::open(root, settings).unwrap();
    let before = service.config_diagnostics().unwrap();
    assert_eq!(before["sources"]["provider"], "SM_LLM_PROVIDER");
    assert_eq!(before["sources"]["base_url"], "SM_CONFIG");
    assert_eq!(before["sources"]["api_format"], "default");
    assert_eq!(before["sources"]["model"], "SM_LLM_MODEL");
    assert_eq!(before["sources"]["api_key"], "api_key_env");
    for hidden in [
        "PRIVATE_BOUND_KEY",
        "private-",
        "example.invalid",
        "saved-local",
    ] {
        assert!(!before.to_string().contains(hidden));
    }
    service.clone().select_provider("saved-local").unwrap();
    let after = service.config_diagnostics().unwrap();
    assert_eq!(after["sources"]["provider"], "saved");
    assert_eq!(after["sources"]["model"], "saved");
    assert_eq!(after["sources"]["api_key"], "none");
    assert!(ignored(&after, "SM_LLM_PROVIDER", "saved_selection"));
    assert!(ignored(&after, "SM_LLM_MODEL", "inactive_provider"));
    assert_eq!(after["env_override_keys"], json!(["SM_CONFIG"]));
    service.select_provider("demo").unwrap();
    let switched_back = service.config_diagnostics().unwrap();
    assert_eq!(switched_back["sources"]["provider"], "saved");
    assert_eq!(switched_back["sources"]["model"], "SM_LLM_MODEL");
    assert!(ignored(
        &switched_back,
        "SM_LLM_PROVIDER",
        "saved_selection"
    ));
    let missing = Research::open(root, with_yaml(root, yaml, &[]).unwrap()).unwrap();
    assert!(!missing.status().configured);
    assert_eq!(
        missing.config_diagnostics().unwrap()["sources"]["api_key"],
        "missing_binding"
    );
}

#[test]
fn rejected_generic_credentials_are_not_reported_as_effective() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let yaml = json!({"llm":{"provider":"demo","providers":{"demo":{
        "model":"m", "base_url":"https://example.invalid","api_key":"private-yaml"
    }}}});
    let report = |vars: &[(&str, &str)]| {
        let cfg = with_yaml(root, yaml.clone(), vars).unwrap();
        Research::open(root, cfg)
            .unwrap()
            .config_diagnostics()
            .unwrap()
    };
    assert_eq!(report(&[])["sources"]["api_key"], "SM_CONFIG");
    let key = ("SM_LLM_API_KEY", "private-generic");
    assert_eq!(report(&[key])["sources"]["api_key"], "SM_LLM_API_KEY");
    let changed = report(&[key, ("SM_LLM_API_FORMAT", "anthropic")]);
    assert!(ignored(&changed, "SM_LLM_API_KEY", "route_changed"));
    assert_eq!(changed["sources"]["api_key"], "none");
    let native = load(
        root,
        None,
        &[
            key,
            ("SM_LLM_API_FORMAT", "ollama"),
            ("SM_LLM_BASE_URL", "http://localhost:11434"),
            ("SM_LLM_MODEL", "local"),
        ],
    )
    .unwrap();
    let ollama = Research::open(root, native)
        .unwrap()
        .config_diagnostics()
        .unwrap();
    assert!(ignored(&ollama, "SM_LLM_API_KEY", "ollama"));
    assert_eq!(ollama["sources"]["api_key"], "none");
    assert_eq!(ollama["sources"]["provider"], "environment");
    let inferred = with_yaml(
        root,
        json!({"llm":{"provider":"openrouter","providers":{"openrouter":{}}}}),
        &[("OPENROUTER_API_KEY", "private-inferred")],
    )
    .unwrap();
    let inferred = Research::open(root, inferred)
        .unwrap()
        .config_diagnostics()
        .unwrap();
    assert_eq!(inferred["sources"]["api_key"], "provider_env");
    assert_eq!(inferred["sources"]["base_url"], "default");
    for result in [changed, ollama, inferred] {
        assert!(!result.to_string().contains("private-"));
    }
}
