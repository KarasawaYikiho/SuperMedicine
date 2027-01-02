//! Exercise the real, noninteractive CLI with a disposable library. No inherited
//! application settings, user config paths or outbound requests are needed.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn cli(root: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_supermedicine"));
    command.current_dir(root).env_clear();
    for name in ["HOME", "USERPROFILE", "TMP", "TEMP", "TMPDIR"] {
        command.env(name, root);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
        for name in ["SystemRoot", "WINDIR"] {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
    }
    command.env("SM_DATA_DIR", root.join("private-library"));
    command
}

fn read(command: &mut Command) -> Value {
    let out = command.output().unwrap();
    assert!(out.status.success());
    assert!(out.stderr.is_empty());
    let raw = String::from_utf8(out.stdout).unwrap();
    for private in [
        "private-",
        "unrelated",
        "CUSTOM_PROXY_SECRET",
        "SM_UNKNOWN_OPTION",
        "SM_PROJECT_ROOT",
    ] {
        assert!(!raw.contains(private));
    }
    serde_json::from_str(&raw).unwrap()
}

#[test]
fn config_command_reports_only_effective_fixed_names_and_explains_ignored_values() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path();
    let yaml = root.join("private-file.yaml");
    let config = r#"
rag: {top_k: 3, min_score: 0.25}
agents: {max_steps: 2}
llm:
  provider: proxy
  providers:
    proxy:
      model: private-original
      base_url: http://127.0.0.1:8080/v1
      api_key_env: CUSTOM_PROXY_SECRET
"#;
    fs::write(&yaml, config).unwrap();
    let result = read(
        cli(root)
            .args(["diagnose", "config", "--data-dir", "private-override"])
            .env("SM_CONFIG", &yaml)
            .env("CUSTOM_PROXY_SECRET", "private-bound")
            .env("SM_LLM_MODEL", "private-runtime")
            .env("SM_LLM_API_KEY", "unrelated")
            .env("SM_AGENTS_MAX_STEPS", "3")
            .env("SM_RAG_TOP_K", "1")
            .env("SM_RAG_MIN_SCORE", "0")
            .env("SM_UNKNOWN_OPTION", "private-unused")
            .env("SM_PROJECT_ROOT", "private-unused"),
    );
    assert_eq!(result["ok"], true);
    assert_eq!(result["config_file_loaded"], true);
    assert_eq!(result["providers"], 1);
    assert!(result.get("install").is_none() && result.get("llm").is_none());
    let sources = &result["sources"];
    assert_eq!(sources["data_dir"], "--data-dir");
    assert_eq!(sources["model"], "SM_LLM_MODEL");
    assert_eq!(sources["api_key"], "api_key_env");
    assert_eq!(sources["rag.top_k"], "SM_RAG_TOP_K");
    assert_eq!(sources["rag.min_score"], "SM_CONFIG");
    assert_eq!(sources["agents.max_steps"], "SM_CONFIG");
    assert_eq!(sources["agents.max_retries"], "default");
    let ignored = result["ignored_env"].as_array().unwrap();
    for (name, reason) in [
        ("SM_DATA_DIR", "command_line"),
        ("SM_AGENTS_MAX_STEPS", "would_relax_limit"),
        ("SM_RAG_MIN_SCORE", "would_relax_limit"),
        ("SM_LLM_API_KEY", "local_proxy"),
    ] {
        assert!(ignored.contains(&json!({"name":name,"reason":reason})));
    }
    assert_eq!(
        result["env_override_keys"],
        json!(["SM_CONFIG", "SM_LLM_MODEL", "SM_RAG_TOP_K"])
    );
    assert!(root.join("private-override/library.sqlite3").is_file());
    assert!(!root.join("private-library").exists());
    assert_eq!(fs::read_to_string(yaml).unwrap(), config);
    let clean = read(cli(root).args(["--data-dir", "private-override", "diagnose", "config"]));
    assert_eq!(clean["providers"], 0);
    assert_eq!(clean["config_file_loaded"], false);
}

#[test]
fn no_topic_keeps_the_summary_and_invalid_configuration_cannot_fall_back() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path();
    let result = read(cli(root).arg("diagnose"));
    assert_eq!(result["config"]["sources"]["data_dir"], "SM_DATA_DIR");
    assert_eq!(
        result["config"]["env_override_keys"],
        json!(["SM_DATA_DIR"])
    );
    assert_eq!(result["config"]["sources"]["rag.top_k"], "default");
    assert_eq!(result["llm"]["network_tested"], false);
    assert!(result["install"].is_object());
    assert!(
        read(cli(root).args(["diagnose", "llm"]))
            .get("config")
            .is_none()
    );
    for (name, value) in [
        ("SM_CONFIG", "private-absent.yaml"),
        ("SM_RAG_TOP_K", "0"),
        ("SM_RAG_MIN_SCORE", "private-invalid"),
        ("SM_AGENTS_MAX_STEPS", "0"),
        ("SM_AGENTS_MAX_RETRIES", "private-invalid"),
    ] {
        let out = cli(root)
            .args(["diagnose", "config"])
            .env(name, value)
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(out.stdout.is_empty());
        let error = String::from_utf8(out.stderr).unwrap();
        assert!(error.contains("CLI_COMMAND_FAILED") && !error.contains("private-"));
    }
}

fn query(root: &Path, key: &str) -> Command {
    let mut command = cli(root);
    command.args(["diagnose", "config", "--key", key]);
    command
}

#[test]
fn key_aliases_explain_the_effective_validated_limit_and_rejected_relaxations() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path();
    let yaml = root.join("private-rules.yml");
    let config = "rag: {top_k: 3, min_score: 0.25, max_context_chars: 600}\nagents: {max_steps: 2, max_retries: 1}\n";
    fs::write(&yaml, config).unwrap();
    for key in ["SM_RAG_TOP_K", "rag-top-k", "RAG_TOP_K", "sM-rag_TOP-k"] {
        let v = read(
            query(root, key)
                .env("SM_CONFIG", &yaml)
                .env("SM_RAG_TOP_K", "1"),
        );
        assert_eq!(v["key"], "SM_RAG_TOP_K");
        assert_eq!(v["field"], "rag.top_k");
        assert_eq!(v["source"], "SM_RAG_TOP_K");
        assert_eq!(v["applied"], true);
        assert!(v["reason"].is_null() && v["rule"].is_string());
        assert_eq!(v["effective_value"], 1);
    }
    for (key, value, effective, reason) in [
        ("SM_RAG_TOP_K", "9", json!(3), "would_relax_limit"),
        ("SM_RAG_MIN_SCORE", "0", json!(0.25), "would_relax_limit"),
        ("SM_RAG_MAX_CONTEXT_CHARS", "600", json!(600), "same_limit"),
        ("SM_AGENTS_MAX_STEPS", "3", json!(2), "would_relax_limit"),
        ("SM_AGENTS_MAX_RETRIES", "1", json!(1), "same_limit"),
    ] {
        let v = read(query(root, key).env("SM_CONFIG", &yaml).env(key, value));
        assert_eq!(v["source"], "SM_CONFIG");
        assert_eq!(v["applied"], false);
        assert_eq!(v["reason"], reason);
        assert_eq!(v["effective_value"], effective);
    }
    for (key, value) in [
        ("SM_RAG_MAX_CONTEXT_CHARS", "0"),
        ("SM_AGENTS_MAX_RETRIES", "0"),
    ] {
        let v = read(query(root, key).env(key, value));
        assert_eq!(v["applied"], true);
        assert_eq!(v["effective_value"], 0);
    }
    let stricter = read(
        query(root, "rag-min-score")
            .env("SM_CONFIG", &yaml)
            .env("SM_RAG_MIN_SCORE", "0.5"),
    );
    assert_eq!(stricter["source"], "SM_RAG_MIN_SCORE");
    assert_eq!(stricter["applied"], true);
    assert_eq!(stricter["effective_value"], 0.5);
    assert_eq!(fs::read_to_string(&yaml).unwrap(), config);
    let default = read(&mut query(root, "agents-max-steps"));
    assert_eq!(default["source"], "default");
    assert_eq!(default["reason"], "not_set");
    assert_eq!(default["effective_value"], 4);
}

#[test]
fn one_setting_never_discloses_a_route_binding_path_or_key() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path();
    let yaml = root.join("private-model.yml");
    fs::write(
        &yaml,
        r#"
llm:
  provider: proxy
  providers:
    proxy:
      model: private-original
      base_url: http://127.0.0.1:8080/v1
      api_key_env: CUSTOM_PROXY_SECRET
"#,
    )
    .unwrap();
    let v = read(
        query(root, "llm-api-key")
            .env("SM_CONFIG", &yaml)
            .env("CUSTOM_PROXY_SECRET", "private-binding")
            .env("SM_LLM_API_KEY", "private-generic"),
    );
    assert_eq!(v["source"], "api_key_env");
    assert_eq!(v["applied"], false);
    assert_eq!(v["reason"], "local_proxy");
    assert!(v.get("effective_value").is_none() && !v.to_string().contains("127.0.0.1"));
    let v = read(query(root, "config").env("SM_CONFIG", &yaml));
    assert_eq!(v["source"], "SM_CONFIG");
    assert_eq!(v["applied"], true);
    let v = read(&mut query(root, "data-dir"));
    assert_eq!(v["source"], "SM_DATA_DIR");
    assert_eq!(v["applied"], true);
    let v = read(query(root, "data-dir").args(["--data-dir", "private-override"]));
    assert_eq!(v["source"], "--data-dir");
    assert_eq!(v["reason"], "command_line");
    assert_eq!(v["applied"], false);
    for key in [
        "SM_LLM_PROVIDER",
        "SM_LLM_MODEL",
        "SM_LLM_BASE_URL",
        "SM_LLM_API_FORMAT",
        "SM_LLM_API_KEY",
    ] {
        let v = read(
            query(root, key)
                .env("SM_LLM_PROVIDER", "private-service")
                .env("SM_LLM_MODEL", "private-model")
                .env("SM_LLM_BASE_URL", "https://example.invalid/v1")
                .env("SM_LLM_API_FORMAT", "openai")
                .env("SM_LLM_API_KEY", "private-runtime-key"),
        );
        assert_eq!(v["source"], key);
        assert_eq!(v["applied"], true);
        assert!(v.get("effective_value").is_none());
        let text = v.to_string();
        assert!(!text.contains("example.invalid") && !text.contains("openai"));
    }
    let clean = read(&mut query(root, "llm-model"));
    assert_eq!(clean["source"], "none");
    assert_eq!(clean["applied"], false);
}

#[test]
fn key_file_reports_the_active_backend_without_opening_a_second_file() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().canonicalize().unwrap();
    let file = root.join("private-model.key");
    let v = read(query(&root, "model-key-file").env("SM_MODEL_KEY_FILE", &file));
    assert_eq!(v["field"], "credential_storage");
    assert_eq!(v["applied"], false);
    assert!(!file.exists() && v.get("effective_value").is_none());
    #[cfg(windows)]
    {
        assert_eq!(v["source"], "windows_dpapi_user");
        assert_eq!(v["reason"], "platform_managed");
    }
    #[cfg(unix)]
    {
        assert_eq!(v["source"], "unavailable");
        assert_eq!(v["reason"], "missing_or_unusable");
        read(cli(&root).args(["llm", "create-key-file"]).arg(&file));
        let active = read(query(&root, "SM_MODEL_KEY_FILE").env("SM_MODEL_KEY_FILE", &file));
        assert_eq!(active["source"], "model_key_file");
        assert_eq!(active["applied"], true);
        assert!(active["reason"].is_null() && active.get("effective_value").is_none());
    }
}

#[test]
fn one_setting_still_validates_the_complete_configuration() {
    let scratch = tempfile::tempdir().unwrap();
    for (name, value) in [
        ("SM_CONFIG", "private-absent.yaml"),
        ("SM_RAG_TOP_K", "0"),
        ("SM_RAG_MIN_SCORE", "private-invalid"),
        ("SM_AGENTS_MAX_STEPS", "0"),
        ("SM_AGENTS_MAX_RETRIES", "private-invalid"),
    ] {
        let out = query(scratch.path(), "rag-top-k")
            .env(name, value)
            .output()
            .unwrap();
        assert!(!out.status.success() && out.stdout.is_empty());
        let error = String::from_utf8(out.stderr).unwrap();
        assert!(error.contains("CLI_COMMAND_FAILED") && !error.contains("private-"));
    }
}

#[test]
fn invalid_keys_and_other_topics_fail_before_initialization_or_config_access() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path();
    let invoke = |args: &[&str]| {
        cli(root)
            .args(args)
            .env("SM_CONFIG", root.join("private-missing.yml"))
            .env("SM_UNKNOWN_OPTION", "private-secret")
            .env("SM_PERMISSION_MODE", "full")
            .output()
            .unwrap()
    };
    for args in [
        &["diagnose", "config", "--key", "SM_UNKNOWN_OPTION"][..],
        &["diagnose", "config", "--key", "SM_PERMISSION_MODE"],
        &["diagnose", "config", "--key", "CUSTOM_PROXY_SECRET"],
        &["diagnose", "config", "--key", "private-user-text"],
        &[
            "diagnose",
            "config",
            "--key",
            "llm-api-key",
            "--key",
            "data-dir",
        ],
        &["diagnose", "--key", "data-dir"],
        &["diagnose", "all", "--key", "config"],
        &["diagnose", "llm", "--key", "llm-model"],
        &["diagnose", "install", "--key", "config"],
        &["diagnose", "data", "--key", "rag-top-k"],
    ] {
        let out = invoke(args);
        assert!(!out.status.success() && out.stdout.is_empty());
        let message = String::from_utf8(out.stderr).unwrap();
        assert!(
            message.contains("CLI_ARGUMENT_PARSE_FAILED")
                || message.contains("--key 仅用于 diagnose config")
        );
        for hidden in [
            "private-",
            "SM_UNKNOWN_OPTION",
            "CUSTOM_PROXY_SECRET",
            "SM_PERMISSION_MODE",
        ] {
            assert!(!message.contains(hidden));
        }
        assert_eq!(fs::read_dir(root).unwrap().count(), 0);
    }
    let help = invoke(&["diagnose", "--help"]);
    assert!(help.status.success() && help.stderr.is_empty());
    let text = String::from_utf8(help.stdout).unwrap();
    assert!(text.contains("--key") && text.contains("rag-top-k"));
    for key in supermedicine::app::ConfigKey::names() {
        assert!(text.contains(key), "missing help for {key}");
    }
    assert_eq!(fs::read_dir(root).unwrap().count(), 0);
}
