use super::*;

const LOCAL: [(&str, &str); 3] = [
    ("SM_LLM_PROVIDER", "Local-Test"),
    ("SM_LLM_MODEL", "synthetic"),
    ("SM_LLM_BASE_URL", "http://localhost:9919/v1"),
];

fn service(home: &Path, vars: &[(&str, &str)]) -> Research {
    Research::open(home, load(home, None, vars).unwrap()).unwrap()
}

#[test]
fn explicit_import_creates_one_native_route_and_never_imports_unknown_settings() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let mut vars = LOCAL.to_vec();
    vars.extend([
        ("SM_LLM_MAX_TOKENS", "100"),
        ("SM_PROJECT_ROOT", "unused"),
        ("SM_PERMISSION_MODE", "full"),
        ("SM_RAG_TOP_K", "1"),
        ("SM_UNKNOWN_SECRET", "synthetic-unused"),
    ]);
    let app = service(home, &vars);
    assert!(app.providers().unwrap()[0].read_only);
    assert!(
        Research::isolated(home)
            .unwrap()
            .providers()
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        app.save_provider(ProviderEdit {
            provider: "local-test".into(),
            ..Default::default()
        }),
        Err(E::ReadOnly)
    ));
    app.import_environment_provider().unwrap();
    assert_eq!(app.import_environment_provider(), Err(E::ProviderExists));
    let reopened = Research::isolated(home).unwrap();
    let all = reopened.providers().unwrap();
    assert_eq!(all.len(), 1);
    assert!(all[0].selected && !all[0].read_only && !all[0].remote && !all[0].has_api_key);
    assert_eq!(all[0].provider, "local-test");
    assert_eq!(all[0].model, "synthetic");
    assert_eq!(all[0].api_format, "openai");
    assert_eq!(all[0].base_url, "http://127.0.0.1:9919/v1");
    assert!(reopened.current().unwrap().unwrap().generation.is_empty());
    assert_eq!(
        reopened.retrieval_limits().top_k,
        RetrievalLimits::default().top_k
    );
    assert_eq!(
        reopened.config_diagnostics().unwrap()["sources"]["provider"],
        "saved"
    );
    assert!(!home.join("config.yaml").exists());
}

#[test]
fn incomplete_or_mixed_sources_never_create_a_profile() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let mut remote = LOCAL;
    remote[2].1 = "https://example.invalid/v1";
    for vars in [&[][..], &LOCAL[..1], &LOCAL[1..], &remote[..]] {
        let app = service(home, vars);
        assert_eq!(app.import_environment_provider(), Err(E::ImportEnvironment));
    }
    let yaml = json!({"llm":{"provider":"local-test","providers":{
        "local-test":{"model":"yaml","base_url":LOCAL[2].1,"api_key":"synthetic-file-credential"}
    }}});
    let external = with_yaml(home, yaml.clone(), &LOCAL).unwrap();
    let mixed = Research::open(home, external).unwrap();
    assert_eq!(
        mixed.import_environment_provider(),
        Err(E::ImportEnvironment)
    );
    assert_eq!(
        std::fs::read(home.join("config.yaml")).unwrap(),
        serde_json::to_vec(&yaml).unwrap()
    );
    assert!(
        Research::isolated(home)
            .unwrap()
            .providers()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn colliding_or_changed_selection_preserves_native_data() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let saved = Research::isolated(home).unwrap();
    for id in ["local-test", "selected"] {
        saved
            .save_provider(ProviderEdit {
                provider: id.into(),
                model: "existing".into(),
                api_format: "openai".into(),
                base_url: "http://127.0.0.1:9920/v1".into(),
                ..Default::default()
            })
            .unwrap();
    }
    let old = serde_json::to_value(saved.providers().unwrap()).unwrap();
    let collision = service(home, &LOCAL);
    assert_eq!(
        collision.import_environment_provider(),
        Err(E::ProviderExists)
    );
    let mut changed = LOCAL;
    changed[0].1 = "new";
    let app = service(home, &changed);
    app.clone().select_provider("selected").unwrap();
    assert_eq!(app.import_environment_provider(), Err(E::ModelChanged));
    assert_eq!(
        serde_json::to_value(saved.providers().unwrap()).unwrap(),
        old
    );
}

#[test]
fn failed_selection_rolls_back_the_new_route() {
    let dir = tempfile::tempdir().unwrap();
    let app = service(dir.path(), &LOCAL);
    let db = connect(&app.db).unwrap();
    db.execute_batch(
        "CREATE TRIGGER deny_selection BEFORE INSERT ON selection
                      BEGIN SELECT RAISE(ABORT, 'synthetic_failure'); END;",
    )
    .unwrap();
    assert_eq!(app.import_environment_provider(), Err(E::Storage));
    assert!(
        !db.prepare("SELECT 1 FROM providers")
            .unwrap()
            .exists([])
            .unwrap()
    );
    assert_eq!(app.status().provider, "local-test");
}

#[test]
fn explicit_ollama_import_keeps_generic_credentials_out_of_storage() {
    let dir = tempfile::tempdir().unwrap();
    let mut vars = LOCAL.to_vec();
    vars[2].1 = "http://localhost:11434";
    vars.extend([
        ("SM_LLM_API_FORMAT", "ollama"),
        ("SM_LLM_API_KEY", "synthetic-unrelated"),
    ]);
    service(dir.path(), &vars)
        .import_environment_provider()
        .unwrap();
    let profile = Research::isolated(dir.path())
        .unwrap()
        .current()
        .unwrap()
        .unwrap();
    assert!(profile.ready() && profile.api_key.is_empty());
    assert_eq!(profile.api_format, "ollama");
}

#[test]
fn imported_credentials_require_protected_storage_and_never_appear_in_diagnostics() {
    for endpoint in ["https://example.invalid/v1", "http://localhost:9919/v1"] {
        let dir = tempfile::tempdir().unwrap();
        let secret = "synthetic-env-import-value";
        let mut vars = LOCAL.to_vec();
        vars[2].1 = endpoint;
        vars.push(("SM_LLM_API_KEY", secret));
        let app = service(dir.path(), &vars);
        let result = app.import_environment_provider();
        let reopened = Research::isolated(dir.path()).unwrap();
        if app.store.available() {
            result.unwrap();
            let profile = reopened.current().unwrap().unwrap();
            assert!(profile.api_key == secret && profile.ready());
            let sealed: bool = connect(&app.db)
                .unwrap()
                .query_row(
                    "SELECT key LIKE 'DPAPI user v1 %' OR key LIKE 'SM key file v1 %' FROM providers",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert!(sealed);
        } else {
            assert_eq!(result, Err(E::ImportKeyStorage));
            assert!(reopened.providers().unwrap().is_empty());
        }
        assert!(
            !std::fs::read(&app.db)
                .unwrap()
                .windows(secret.len())
                .any(|window| window == secret.as_bytes())
        );
        for item in [&app, &reopened] {
            assert!(
                !serde_json::to_string(&item.providers().unwrap())
                    .unwrap()
                    .contains(secret)
            );
            assert!(
                !item
                    .config_diagnostics()
                    .unwrap()
                    .to_string()
                    .contains(secret)
            );
        }
    }
}

#[test]
fn transient_environment_keys_need_an_explicit_protected_store_to_persist() {
    let dir = tempfile::tempdir().unwrap();
    let mut vars = LOCAL.to_vec();
    vars[2].1 = "https://example.invalid/v1";
    let secret = "synthetic-model-key-import";
    vars.push(("SM_LLM_API_KEY", secret));
    let mut app = service(dir.path(), &vars);
    app.store = Store::Unavailable;
    assert!(app.status().configured);
    assert_eq!(app.import_environment_provider(), Err(E::ImportKeyStorage));
    assert!(
        Research::isolated(dir.path())
            .unwrap()
            .providers()
            .unwrap()
            .is_empty()
    );
    let store = Store::file(&[7; 32]).unwrap();
    app.store = store.clone();
    app.import_environment_provider().unwrap();
    let mut saved = Research::isolated(dir.path()).unwrap();
    saved.store = Store::Unavailable;
    assert!(saved.status().key_locked && !saved.status().configured);
    saved.store = store;
    assert!(saved.current().unwrap().unwrap().api_key == secret);
    assert!(
        !saved
            .config_diagnostics()
            .unwrap()
            .to_string()
            .contains(secret)
    );
    assert!(
        !std::fs::read(&app.db)
            .unwrap()
            .windows(secret.len())
            .any(|v| v == secret.as_bytes())
    );
}
