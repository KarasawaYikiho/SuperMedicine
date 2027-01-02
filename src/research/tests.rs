use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::{Json, Router, routing::post};
use serde_json::Value;

use super::{ResearchError as E, *};

mod streaming;

fn sample() -> Vec<Evidence> {
    vec![Evidence {
        paper_id: "paper-1".into(),
        page: 2,
        title: "Local paper".into(),
        text: "原始片段。A confirmed passage. PMID: 123 and 10.1234/abc".into(),
    }]
}

fn edit(url: &str) -> ProviderEdit {
    ProviderEdit {
        provider: "demo".into(),
        model: "m1".into(),
        api_format: "openai".into(),
        base_url: url.to_string(),
        ..Default::default()
    }
}

fn service(root: &Path) -> Research {
    Research::open(root, External::default()).unwrap()
}

#[test]
fn provider_credentials_stay_at_their_authorized_endpoint() {
    let dir = tempfile::tempdir().unwrap();
    let app = service(dir.path());
    let url = "https://example.invalid/v1";
    let mut first = edit(url);
    first.api_key = Some("private-key-123456".to_owned());
    let info = app.save_provider(first).unwrap();
    assert!(info.has_api_key && info.remote);
    assert!(
        !serde_json::to_string(&info)
            .unwrap()
            .contains("private-key-123456")
    );
    let revision = app.status().revision;
    assert!(app.save_provider(edit(url)).unwrap().has_api_key);
    assert_ne!(revision, app.status().revision);
    assert!(matches!(
        app.save_provider(edit("https://other.invalid")),
        Err(E::KeyChange)
    ));
    assert_eq!(service(dir.path()).status().base_url, url);
    let mut clear = edit(url);
    clear.clear_api_key = true;
    assert!(!app.save_provider(clear).unwrap().has_api_key);
    assert!(!app.status().configured);
    app.delete_provider("demo").unwrap();
    assert!(app.providers().unwrap().is_empty());
    assert!(matches!(
        app.select_provider("unknown"),
        Err(E::Unconfigured)
    ));
}

#[test]
#[cfg(windows)]
fn protected_credentials_migrate_once_and_cannot_move_between_endpoints() {
    let dir = tempfile::tempdir().unwrap();
    let app = service(dir.path());
    let db = harness::connect(&app.db).unwrap();
    let url = "http://127.0.0.1:8765/v1";
    let secret = "synthetic-value-for-dpapi";
    let stored = || {
        db.query_row("SELECT key FROM providers WHERE name='demo'", [], |r| {
            r.get::<_, String>(0)
        })
        .unwrap()
    };
    let mut provider = edit(url);
    provider.api_key = Some(secret.into());
    app.save_provider(provider).unwrap();
    let first = stored();
    assert!(first.starts_with("DPAPI user v1 ") && !first.contains(secret));
    assert!(
        !std::fs::read(&app.db)
            .unwrap()
            .windows(secret.len())
            .any(|w| w == secret.as_bytes())
    );
    db.execute("UPDATE providers SET key=?1", [secret]).unwrap();
    let migrated = service(dir.path());
    let sealed = stored();
    assert_ne!(sealed, secret);
    assert_eq!(migrated.current().unwrap().unwrap().api_key, secret);
    assert!(service(dir.path()).status().configured);
    assert_eq!(stored(), sealed);
    // If a backup comes from a different account or the binding changes, the
    // program must not silently use even a local profile without its key.
    db.execute("UPDATE providers SET url='http://127.0.0.1:8766/v1'", [])
        .unwrap();
    let locked = migrated.status();
    assert!(locked.key_locked && !locked.configured);
    assert!(migrated.providers().unwrap()[0].key_locked);
    assert!(matches!(
        migrated.save_provider(edit(url)),
        Err(E::LockedKey)
    ));
    let mut replace = edit(url);
    replace.api_key = Some("replacement-key".into());
    migrated.save_provider(replace).unwrap();
    assert_eq!(
        migrated.current().unwrap().unwrap().api_key,
        "replacement-key"
    );
    db.execute("UPDATE providers SET key='DPAPI user v1 invalid'", [])
        .unwrap();
    assert!(migrated.status().key_locked);
    let mut clear = edit(url);
    clear.clear_api_key = true;
    migrated.save_provider(clear).unwrap();
    assert!(stored().is_empty() && migrated.status().configured);
}

#[test]
fn provider_names_must_survive_url_path_normalization() {
    let dir = tempfile::tempdir().unwrap();
    let app = service(dir.path());
    let url = "http://127.0.0.1:8080/v1";
    for raw in [".", "..", " . ", " .. ", "%2e", "%2E%2E", "a/b"] {
        let mut provider = edit(url);
        provider.provider = raw.into();
        assert!(
            matches!(app.save_provider(provider), Err(E::Config)),
            "{raw}"
        );
    }
    assert!(app.providers().unwrap().is_empty());
    let mut provider = edit(url);
    provider.provider = "a.b".to_string();
    assert_eq!(app.save_provider(provider).unwrap().provider, "a.b");
}

#[test]
fn endpoint_locality_and_confirmation_cannot_be_coerced() {
    let dir = tempfile::tempdir().unwrap();
    let app = service(dir.path());
    for url in [
        "http://localhost.example/",
        "http://[::2]/",
        "http://127.0.0.1@evil.invalid",
        "https://example.org/v1?key=abc",
        "http://127.0.0.1:0/v1",
        "http://127.0.0.1:8080/proxy/../v1",
        "http://127.0.0.1:8080/proxy/%2e%2E/v1",
        "http://127.0.0.1:8080/proxy%2fv1",
        "http://127.0.0.1:8080/proxy%zz/v1",
        "http://127.0.0.1:8080/proxy%01/v1",
        "http://127.0.0.1:8080/proxy%ff/v1",
        "http://127.1:8080/v1",
        "http://2130706433:8080/v1",
        "http://127.0.0.1:8080/proxy%255cv1",
        "http://127.0.0.1:8080//proxy/v1",
        "http://127.0.0.1:8080/v1/chat/completions/chat/completions",
        "http://127.0.0.1:8080/v1/messages",
        "http://127.0.0.1:8080/v1/responses",
        "http://127.0.0.1:8080/v1#fragment",
        "http://@127.0.0.1:8080/v1",
        "http://192.168.12.34:8080/v1",
        "http://0.0.0.0:8080/v1",
        "file:///tmp/data",
    ] {
        assert!(
            matches!(app.save_provider(edit(url)), Err(E::Config)),
            "{url}"
        );
    }
    assert!(
        !app.save_provider(edit("http://localhost:8080/v1"))
            .unwrap()
            .remote
    );
    assert_eq!(app.status().base_url, "http://127.0.0.1:8080/v1");
    for url in [
        "http://127.45.2.18:3210/local/model",
        "http://[::1]:1234/v1",
        "http://127.0.0.1:9999",
    ] {
        let full = format!("{url}/chat/completions/");
        let info = app.save_provider(edit(&full)).unwrap();
        assert_eq!(info.base_url, url);
        assert!(!info.remote && !info.has_api_key);
        assert!(app.status().configured);
    }
    let remote = app
        .save_provider(edit("https://proxy.invalid/gateway/v1/chat/completions"))
        .unwrap();
    assert!(remote.remote && !app.status().configured);
    assert_eq!(remote.base_url, "https://proxy.invalid/gateway/v1");
    for invalid in [json!(1), json!("true"), json!(null)] {
        assert!(serde_json::from_value::<AskOptions>(json!({"allow_remote":invalid})).is_err());
    }
}

#[test]
fn local_yaml_providers_never_infer_a_cloud_key_variable() {
    let dir = tempfile::tempdir().unwrap();
    let mut external = External::default();
    let config = json!({"llm":{"provider":"local-proxy","providers":[{
        "name":"local-proxy","baseURL":"http://localhost:1234/reverse/v1/chat/completions",
        "model":"local-m"
    }] }});
    external.read_legacy(config).unwrap();
    let app = Research::open(dir.path(), external).unwrap();
    let status = app.status();
    assert!(status.configured && !status.remote);
    assert_eq!(status.base_url, "http://127.0.0.1:1234/reverse/v1");
    assert!(!app.providers().unwrap()[0].has_api_key);
}

#[tokio::test]
async fn missing_explicit_proxy_key_blocks_answers_and_summaries() {
    let dir = tempfile::tempdir().unwrap();
    let mut external = External::default();
    let missing = format!("SM_TEST_{}", uuid::Uuid::new_v4().simple());
    external
        .read_legacy(json!({"llm":{"provider":"local-proxy","providers":[{
            "name":"local-proxy","baseURL":"http://localhost:1234/reverse/v1",
            "model":"local-m","api_key_env":missing
        }]}}))
        .unwrap();
    let app = Research::open(dir.path(), external).unwrap();
    let status = app.status();
    assert!(!status.configured && !status.remote);
    let options = AskOptions::default();
    assert!(matches!(
        app.ask("w", "q", &sample(), options.clone()).await,
        Err(E::Unconfigured)
    ));
    let data = json!({"summary":"","turns":[{"user":"q","assistant":"a"}]});
    assert_eq!(
        app.summarize_conversation("w", &data, 256, &options, &|| true)
            .await,
        Err(E::Unconfigured)
    );
    assert_eq!(app.monitor("w").unwrap()["permission_audit"]["allowed"], 0);
}

#[tokio::test]
async fn mapped_model_routes_preserve_prefix_and_send_only_the_selected_authentication() {
    use axum::{
        http::{HeaderMap, Uri},
        response::{IntoResponse, Redirect},
    };
    let root = tempfile::tempdir().unwrap();
    let app = service(root.path());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let router = Router::new().fallback(move |uri: Uri, headers: HeaderMap, Json(body): Json<Value>| {
        tx.send((uri.path().to_string(), headers, body)).unwrap();
        async move {
            if uri.path().starts_with("/redirect/") {
                return Redirect::temporary("/never").into_response();
            }
            let output = if uri.path().ends_with("/responses") {
                json!({"status":"completed","output_text":"Answer [1]"})
            } else if uri.path().ends_with("/messages") {
                json!({"stop_reason":"end_turn","content":[{"type":"text","text":"Answer [1]"}]})
            } else {
                json!({"choices":[{"finish_reason":"stop","message":{"content":"Answer [1]"}}]})
            };
            Json(output).into_response()
        }
    });
    let worker = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    for (format, base, expected, keyed) in [
        ("openai", "", "/chat/completions", false),
        (
            "openai",
            "/local/proxy/v1/chat/completions/",
            "/local/proxy/v1/chat/completions",
            true,
        ),
        ("openrouter", "/api/v1", "/api/v1/chat/completions", false),
        (
            "responses",
            "/gateway/responses",
            "/gateway/responses",
            true,
        ),
        (
            "anthropic",
            "/prefix/v1/messages",
            "/prefix/v1/messages",
            false,
        ),
        ("anthropic", "/prefix/v1", "/prefix/v1/messages", true),
    ] {
        let mut provider = edit(&format!("http://localhost:{port}{base}"));
        provider.api_format = format.into();
        provider.api_key = keyed.then(|| "proxy-test-credential".into());
        provider.clear_api_key = !keyed;
        let saved = app.save_provider(provider).unwrap();
        assert_eq!(saved.has_api_key, keyed);
        assert!(!saved.remote);
        let answer = app
            .ask("w", "q", &sample(), AskOptions::default())
            .await
            .unwrap();
        assert_eq!(answer.text, "Answer [1]");
        let (path, headers, body) = rx.try_recv().unwrap();
        assert_eq!(path, expected);
        assert_eq!(
            headers.get("authorization").map(|v| v.to_str().unwrap()),
            (keyed && format != "anthropic").then_some("Bearer proxy-test-credential")
        );
        assert_eq!(
            headers.get("x-api-key").map(|v| v.to_str().unwrap()),
            (keyed && format == "anthropic").then_some("proxy-test-credential")
        );
        assert!(!body.to_string().contains("proxy-test-credential"));
    }
    let mut provider = edit(&format!("http://localhost:{port}/redirect"));
    provider.api_key = Some("proxy-test-credential".into());
    app.save_provider(provider).unwrap();
    assert!(matches!(
        app.ask("w", "q", &sample(), AskOptions::default()).await,
        Err(E::Transport)
    ));
    assert_eq!(rx.try_recv().unwrap().0, "/redirect/chat/completions");
    assert!(rx.try_recv().is_err());
    worker.abort();
}

#[tokio::test]
async fn summary_requests_require_the_pinned_remote_grant_and_revision() {
    let root = tempfile::tempdir().unwrap();
    let app = service(root.path());
    let mut provider = edit("https://example.invalid/v1");
    provider.api_key = Some("synthetic-test-credential".into());
    app.save_provider(provider).unwrap();
    let data = json!({"summary":"","turns":[{"user":"q","assistant":"answer [1]"}]});
    let mut options = AskOptions {
        expected_revision: Some(app.status().revision),
        ..Default::default()
    };
    assert_eq!(
        app.summarize_conversation("w", &data, 256, &options, &|| true)
            .await
            .unwrap(),
        None
    );
    assert!(app.runs("w", 10).unwrap().is_empty());
    options.allow_remote = true;
    options.expected_revision = Some("outdated".into());
    assert_eq!(
        app.summarize_conversation("w", &data, 256, &options, &|| true)
            .await,
        Err(E::ModelChanged)
    );
    assert_eq!(app.monitor("w").unwrap()["permission_audit"]["allowed"], 0);
}

#[test]
fn existing_yaml_is_read_only_and_malformed_limits_fail_closed() {
    let dir = tempfile::tempdir().unwrap();
    let mut external = External::default();
    let raw = json!({"llm":{"provider":"demo","providers":[{"name":"demo","base_url":"https://example.invalid",
            "api_format":"responses","model":"demo-m","api_key":"sensitive-123","max_output_tokens":72}]}});
    external.read_legacy(raw.clone()).unwrap();
    let app = Research::open(dir.path(), external).unwrap();
    assert!(app.providers().unwrap()[0].read_only);
    assert_eq!(
        app.current().unwrap().unwrap().generation["max_output_tokens"],
        72
    );
    assert!(matches!(app.delete_provider("demo"), Err(E::ReadOnly)));
    assert!(matches!(
        app.save_provider(edit("https://example.invalid")),
        Err(E::ReadOnly)
    ));
    let mut incompatible = raw;
    incompatible["llm"]["providers"][0]["max_tokens"] = json!(7);
    assert!(matches!(
        External::default().read_legacy(incompatible),
        Err(E::Config)
    ));
    let policy = dir.path().join("policy.yaml");
    for value in ["false", "\"false\""] {
        std::fs::write(&policy,format!("agent_id: delta\npermissions:\n  allowed:\n    - {{action: '*', scope: '*'}}\n  hard_limits:\n    network_access: {value}")).unwrap();
        assert_eq!(
            guard::permissions(dir.path(), false, true, true),
            Err(E::Policy)
        );
    }
}

#[test]
fn all_protocols_reject_incomplete_output_or_private_reasoning() {
    for (format, data) in [
        (
            "openai",
            json!({"choices":[{"message":{"content":"partial"},"finish_reason":"length"}]}),
        ),
        (
            "openai",
            json!({"choices":[{"message":{"content":"partial"}}]}),
        ),
        (
            "openai",
            json!({"choices":[{"finish_reason":"stop","message":{"role":"user","content":"unexpected"}}]}),
        ),
        (
            "openai",
            json!({"choices":[{"finish_reason":"stop","message":{"content":"<think>private</think>answer"}}]}),
        ),
        (
            "openai",
            json!({"choices":[{"finish_reason":"stop","message":{"content":"<reasoning>private</reasoning>answer"}}]}),
        ),
        (
            "anthropic",
            json!({"stop_reason":"end_turn","content":[{"type":"text","text":"<THI"},
                {"type":"text","text":"NK class='internal'>private"}]}),
        ),
        (
            "responses",
            json!({"status":"completed","output_text":"<|channel|> analysis private"}),
        ),
        (
            "responses",
            json!({"status":"completed","output":{},"output_text":"fallback"}),
        ),
        (
            "anthropic",
            json!({"role":"user","stop_reason":"end_turn","content":[{"type":"text","text":"unexpected"}]}),
        ),
        (
            "anthropic",
            json!({"stop_reason":"max_tokens","content":[{"type":"text","text":"partial"}]}),
        ),
        (
            "responses",
            json!({"status":"incomplete","output_text":"partial"}),
        ),
        (
            "responses",
            json!({"status":"completed","output":[{"type":"reasoning","text":"private"}]}),
        ),
    ] {
        assert_eq!(model::parse(format, &data), Err(E::Incomplete));
    }
    let blocks = json!({"stop_reason":"end_turn","content":[
        {"type":"thinking","thinking":"private"},{"type":"text","text":"public"}]});
    assert_eq!(model::parse("anthropic", &blocks).unwrap(), "public");
    let completed = json!({"status":"completed","output":[{"type":"message","role":"assistant",
            "content":[{"type":"output_text","text":"public"}]}]});
    assert_eq!(model::parse("responses", &completed).unwrap(), "public");
    assert_eq!(
        model::parse(
            "openai",
            &json!({"choices":[{"finish_reason":"stop",
        "message":{"role":"assistant","content":"public","tool_calls":[]}}]})
        )
        .unwrap(),
        "public"
    );
}

#[test]
fn citations_are_checked_against_supplied_text_and_reviewed_excerpts() {
    let sources = sample();
    assert_eq!(
        guard::review("PMID 123, 10.1234/ABC [1][1]", &sources, &[]).unwrap(),
        vec![1]
    );
    for text in [
        "[0]",
        "[2]",
        "[1, 2]",
        "unreferenced",
        "[01]",
        "[1](foo)",
        "[1]见PMID：124",
        "[1] 10.1000/other",
        "[1] and [999",
        "[1] and [-1]",
        "[1] and [+1]",
        "[1] and 【０】",
    ] {
        assert_eq!(
            guard::review(text, &sources, &[]),
            Err(E::Citation),
            "{text}"
        );
    }
    let excerpts = guard::extract(r#"[{"source":1,"quote":"原始片段"}]"#, &sources).unwrap();
    assert_eq!(
        guard::review("[1] PMID 123", &sources, &excerpts),
        Err(E::Citation)
    );
    assert!(guard::extract(r#"[{"source":1,"quote":"not in evidence"}]"#, &sources).is_err());
    assert!(guard::select(r#"{"approved":"true","selected":[1]}"#, &excerpts).is_err());
    assert!(matches!(
        guard::select(r#"{"approved":false,"selected":[]}"#, &excerpts),
        Err(E::Rejected)
    ));
}

#[tokio::test]
async fn consent_missing_evidence_and_secret_checks_precede_network() {
    let dir = tempfile::tempdir().unwrap();
    let app = service(dir.path());
    let mut provider = edit("https://example.invalid/v1");
    provider.api_key = Some("hidden-value".to_owned());
    app.save_provider(provider).unwrap();
    let ws = "workspace-id";
    let question = "secret-question-text";
    assert!(matches!(
        app.ask(ws, question, &[], AskOptions::default()).await,
        Err(E::NoEvidence)
    ));
    assert!(matches!(
        app.ask(ws, question, &sample(), AskOptions::default())
            .await,
        Err(E::Consent)
    ));
    let mut grants = AskOptions {
        allow_remote: true,
        ..Default::default()
    };
    assert!(matches!(
        app.ask(ws, question, &sample(), grants.clone()).await,
        Err(E::ModelChanged)
    ));
    grants.expected_revision = Some(app.status().revision);
    assert!(matches!(
        app.ask(ws, "api_key=private", &sample(), grants).await,
        Err(E::Sensitive)
    ));
    let runs = app.runs(ws, 10).unwrap();
    assert_eq!(runs.len(), 4);
    assert!(runs.iter().all(|r| r.state == "failed"));
    assert!(
        !serde_json::to_string(&runs)
            .unwrap()
            .contains("secret-question-text")
    );
    assert!(app.runs("different", 10).unwrap().is_empty());
    let stats = app.monitor(ws).unwrap();
    assert_eq!(stats["denied_actions"], 3);
    assert_eq!(stats["checkpoints"]["runs"], 4);
    assert_eq!(stats["performance"]["single"]["failed"], 4);
    assert_eq!(stats["failure_patterns"][0]["consecutive_failures"], 4);
    assert_eq!(app.monitor("different").unwrap()["checkpoints"]["runs"], 0);
    app.health().unwrap();
}

#[test]
fn a_removed_or_invalid_policy_never_grants_new_access() {
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("policies");
    let app = service(dir.path());
    assert!(app.authorize_online().is_ok());
    fs::create_dir(&root).unwrap();
    let file = root.join("active.YAML");
    for value in ["false", "null", "'false'"] {
        fs::write(&file,format!("agent_id: delta\npermissions:\n  allowed: [{{action: '*', scope: '*'}}]\n  hard_limits:\n    external_api: {value}")).unwrap();
        assert_eq!(app.authorize_online(), Err(E::Policy));
    }
    fs::write(
        &file,
        "agent_id: delta\npermissions:\n  allowed: [{action: '*', scope: '*'}]",
    )
    .unwrap();
    assert!(app.authorize_online().is_ok());
    assert!(app.external.authorize(false, true).is_ok());
    assert_eq!(app.external.authorize(true, true), Err(E::Policy));
    fs::write(&file, "agent_id: delta\npermissions:\n  allowed: [{action: '*', scope: '*'}]\n  denied: [{action: 'rag.*', scope: '*'}]").unwrap();
    assert_eq!(app.authorize_online(), Err(E::Policy));
    fs::rename(&root, dir.path().join("moved")).unwrap();
    assert_eq!(app.authorize_online(), Err(E::Policy));
}

#[test]
fn harness_detects_gaps_in_a_superseded_attempt() {
    let dir = tempfile::tempdir().unwrap();
    let app = service(dir.path());
    let opts = AskOptions::default();
    let mut first = Run::begin(&app, "w", "q", &sample(), None, &opts).unwrap();
    first.authorized(false).unwrap();
    first.finalize("timeout").unwrap();
    let mut second = Run::begin(
        &app,
        "w",
        "q",
        &sample(),
        None,
        &AskOptions {
            resume: true,
            ..opts
        },
    )
    .unwrap();
    second.finalize("cancelled").unwrap();
    assert_eq!(app.monitor("w").unwrap()["checkpoints"]["attempts"], 2);
    harness::connect(&app.db)
        .unwrap()
        .execute("DELETE FROM research_events WHERE attempt=1 AND seq=1", [])
        .unwrap();
    assert_eq!(app.monitor("w"), Err(E::Storage));
}

#[test]
fn missing_audit_event_prevents_resume() {
    let dir = tempfile::tempdir().unwrap();
    let app = service(dir.path());
    let mut options = AskOptions::default();
    let run = Run::begin(&app, "one", "q", &sample(), None, &options).unwrap();
    drop(run);
    let db = harness::connect(&app.db).unwrap();
    assert_eq!(
        db.execute("DELETE FROM research_events WHERE seq=0", [])
            .unwrap(),
        1
    );
    options.resume = true;
    assert!(matches!(
        Run::begin(&app, "one", "q", &sample(), None, &options),
        Err(E::Storage)
    ));
    assert!(matches!(app.monitor("one"), Err(E::Storage)));
}

#[test]
fn role_checkpoints_select_each_stage_by_workspace_and_ignore_single_runs() {
    let dir = tempfile::tempdir().unwrap();
    let app = service(dir.path());
    let multi = AskOptions {
        multi_agent: true,
        ..Default::default()
    };
    let mut older = Run::begin(&app, "w", "first", &sample(), None, &multi).unwrap();
    older.advance("delta", vec![]).unwrap();
    older.authorized(false).unwrap();
    let selections = guard::extract(r#"[{"source":1,"quote":"原始片段"}]"#, &sample()).unwrap();
    older.advance("alpha", selections).unwrap();
    older.finalize("timeout").unwrap();
    let mut newer = Run::begin(&app, "w", "second", &sample(), None, &multi).unwrap();
    newer.advance("delta", vec![]).unwrap();
    newer.finalize("cancelled").unwrap();
    let mut other = Run::begin(&app, "other", "second", &sample(), None, &multi).unwrap();
    other.advance("delta", vec![]).unwrap();
    other.finalize("timeout").unwrap();
    let mut single =
        Run::begin(&app, "w", "third", &sample(), None, &AskOptions::default()).unwrap();
    single.authorized(false).unwrap();
    single.finalize("success").unwrap();
    let report = app.monitor("w").unwrap();
    let stages = &report["role_checkpoints"];
    assert_eq!(stages.as_object().unwrap().len(), 2);
    assert_eq!(stages["delta"]["run_id"], newer.id);
    assert_eq!(stages["alpha"]["run_id"], older.id);
    assert_eq!(stages["alpha"]["seq"], 3);
    assert_eq!(
        app.monitor("other").unwrap()["role_checkpoints"]["delta"]["run_id"],
        other.id
    );
}

#[test]
fn resume_does_not_trust_unrecorded_review_stages() {
    let dir = tempfile::tempdir().unwrap();
    let app = service(dir.path());
    let evidence = sample();
    let mut options = AskOptions {
        multi_agent: true,
        ..Default::default()
    };
    let mut run = Run::begin(&app, "w", "q", &evidence, None, &options).unwrap();
    run.advance("delta", vec![]).unwrap();
    run.finalize("timeout").unwrap();
    let checkpoint = &app.monitor("w").unwrap()["role_checkpoints"]["delta"];
    assert_eq!(checkpoint["run_id"], run.id);
    assert_eq!(checkpoint["run_state"], "failed");
    assert_eq!(checkpoint["attempt"], 1);
    assert_eq!(checkpoint["seq"], 1);
    assert_eq!(app.monitor("other").unwrap()["role_checkpoints"], json!({}));
    let spoofed = json!({"roles":["delta","alpha","beta"],
        "excerpts":[{"source":1,"start":0,"end":12}],
        "usage":{"input_tokens":0,"output_tokens":0}});
    harness::connect(&app.db)
        .unwrap()
        .execute(
            "UPDATE research_runs SET snapshot=?1 WHERE id=?2",
            [spoofed.to_string(), run.id.clone()],
        )
        .unwrap();
    options.resume = true;
    assert!(matches!(
        Run::begin(&app, "w", "q", &evidence, None, &options),
        Err(E::Storage)
    ));
    assert!(matches!(app.runs("w", 10), Err(E::Storage)));
    assert_eq!(app.monitor("w"), Err(E::Storage));
}

#[test]
fn cancellation_releases_claim_without_accepting_cross_workspace_or_stale_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let app = service(dir.path());
    let evidence = sample();
    let mut ask = AskOptions {
        multi_agent: true,
        ..Default::default()
    };
    let mut pending = Run::begin(&app, "one", "q", &evidence, None, &ask).unwrap();
    pending.advance("delta", vec![]).unwrap();
    assert!(matches!(
        Run::begin(&app, "one", "q", &evidence, None, &ask),
        Err(E::Busy)
    ));
    drop(pending);
    ask.resume = true;
    assert!(matches!(
        Run::begin(&app, "two", "q", &evidence, None, &ask),
        Err(E::NoCheckpoint)
    ));
    let mut changed = sample();
    changed[0].page = 3;
    assert!(matches!(
        Run::begin(&app, "one", "q", &changed, None, &ask),
        Err(E::NoCheckpoint)
    ));
    let resumed = Run::begin(&app, "one", "q", &evidence, None, &ask).unwrap();
    assert_eq!(resumed.progress.roles, vec!["delta"]);
    drop(resumed);
    assert_eq!(app.runs("one", 10).unwrap()[0].state, "cancelled");
    app.health().unwrap();
}

#[tokio::test]
async fn final_response_is_discarded_after_a_provider_switch_or_policy_revocation() {
    for policy in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let app = service(root.path());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        app.save_provider(edit(&url)).unwrap();
        let external = app.clone();
        let dir = root.path().join("policies");
        let router=Router::new().route("/v1/chat/completions",post(move ||{
            if policy {
                std::fs::create_dir(&dir).unwrap();
                std::fs::write(dir.join("withdraw.yaml"),"agent_id: delta\npermissions:\n  allowed: []").unwrap();
            } else {
                let mut next=edit(&url);
                next.model="replacement".into();
                external.save_provider(next).unwrap();
            }
            async move {Json(json!({"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"原始片段 [1]"}}]}))}
        }));
        let worker = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        let expected = if policy { E::Policy } else { E::ModelChanged };
        let result = app.ask("w", "q", &sample(), AskOptions::default()).await;
        assert!(matches!(result,Err(reason) if reason==expected));
        let runs = app.runs("w", 1).unwrap();
        assert_eq!(runs[0].state, "failed");
        assert_eq!(runs[0].status, expected.code());
        let audit = app.monitor("w").unwrap();
        assert_eq!(audit["permission_audit"]["allowed"], 1);
        assert_eq!(audit["permission_audit"]["denied"], 1);
        worker.abort();
    }
}

#[tokio::test]
async fn stale_evidence_stops_each_dispatch_and_suppresses_the_final_answer() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let router = Router::new().route(
        "/v1/chat/completions",
        post(move || {
            let index = counter.fetch_add(1, Ordering::SeqCst);
            async move {
                let content = match index {
                    0 => r#"[{"source":1,"quote":"原始片段"}]"#,
                    1 => r#"{"approved":true,"selected":[1]}"#,
                    _ => "原始片段 [1]",
                };
                Json(json!({"choices":[{"finish_reason":"stop","message":{"content":content}}]}))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let worker = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    let dir = tempfile::tempdir().unwrap();
    let app = service(dir.path());
    app.save_provider(edit(&url)).unwrap();
    let evidence = sample();
    for limit in 0..=3 {
        let options = AskOptions {
            multi_agent: true,
            resume: limit > 0,
            ..Default::default()
        };
        let active = || calls.load(Ordering::SeqCst) < limit;
        let result = app.ask_checked("w", "q", &evidence, options, &active).await;
        assert!(matches!(result, Err(E::SourceChanged)), "{limit}");
        assert_eq!(calls.load(Ordering::SeqCst), limit);
        let audit = app.monitor("w").unwrap();
        assert_eq!(audit["permission_audit"]["denied"], limit + 1);
        assert_eq!(audit["permission_audit"]["allowed"], limit);
        assert_eq!(app.runs("w", 10).unwrap()[0].status, "evidence_changed");
    }
    assert!(matches!(
        app.ask_checked("single", "q", &evidence, AskOptions::default(), &|| false)
            .await,
        Err(E::SourceChanged)
    ));
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    worker.abort();
}

#[tokio::test]
async fn review_resumes_after_provider_failure_without_repeating_approved_steps() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let router = Router::new().route(
        "/v1/chat/completions",
        post(move |Json(data): Json<Value>| {
            let ix = counter.fetch_add(1, Ordering::SeqCst);
            async move {
                assert!(!data.to_string().contains("paper-1"));
                let message = match ix {
                    0 => r#"[{"source":1,"quote":"原始片段"}]"#,
                    1 => r#"{"approved":true,"selected":[1]}"#,
                    2 => "discarded partial content",
                    _ => "原始片段 [1]",
                };
                Json(
                    json!({"choices":[{"finish_reason":if ix==2 {"length"} else {"stop"},
               "message":{"content":message}}],"usage":{"prompt_tokens":2,"completion_tokens":1}}),
                )
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let worker = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    let dir = tempfile::tempdir().unwrap();
    let app = service(dir.path());
    app.save_provider(edit(&url)).unwrap();
    let mut opts = AskOptions {
        multi_agent: true,
        ..Default::default()
    };
    assert!(matches!(
        app.ask("w", "q", &sample(), opts.clone()).await,
        Err(E::Incomplete)
    ));
    opts.resume = true;
    let answer = service(dir.path())
        .ask("w", "q", &sample(), opts.clone())
        .await
        .unwrap();
    assert_eq!(answer.citations, vec![1]);
    assert_eq!(answer.roles, vec!["delta", "alpha", "beta", "gamma"]);
    assert_eq!(answer.usage.input_tokens, 6);
    assert!(answer.requires_human_review && !answer.claim_support_checked);
    assert!(matches!(
        app.ask("w", "q", &sample(), opts).await,
        Err(E::NoCheckpoint)
    ));
    let runs = app.runs("w", 10).unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].state, "completed");
    assert_eq!(runs[0].attempts, 2);
    let stats = app.monitor("w").unwrap();
    assert_eq!(stats["performance"]["multi"]["retry_attempts"], 1);
    assert_eq!(stats["permission_audit"]["allowed"], 4);
    assert_eq!(stats["performance"]["multi"]["success_rate"], 0.5);
    let reopened = service(dir.path()).monitor("w").unwrap();
    let checkpoints = &reopened["role_checkpoints"];
    assert_eq!(checkpoints.as_object().unwrap().len(), 4);
    for (name, attempt) in [("delta", 1), ("alpha", 1), ("beta", 1), ("gamma", 2)] {
        assert_eq!(checkpoints[name]["run_id"], runs[0].id);
        assert_eq!(checkpoints[name]["attempt"], attempt);
        assert_eq!(checkpoints[name]["run_state"], "completed");
    }
    assert!(!checkpoints.to_string().contains("原始片段"));
    assert_eq!(calls.load(Ordering::SeqCst), 4);
    app.health().unwrap();
    worker.abort();
}
