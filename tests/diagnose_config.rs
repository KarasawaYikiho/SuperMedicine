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
