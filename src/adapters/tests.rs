use super::*;
use clap::Parser;
use std::{fs, path::Path};

#[derive(Parser)]
struct TestCli {
    #[command(flatten)]
    options: Options,
}

fn opts(args: &[&str]) -> Options {
    TestCli::try_parse_from(std::iter::once("adapter").chain(args.iter().copied()))
        .unwrap()
        .options
}
fn request(options: &Options, id: &str, params: Value) -> Value {
    let options = Options {
        platform: options.platform,
        action: Some(Action::ToolCall { tool_id: id.into() }),
        project_dir: options.project_dir.clone(),
        allow_read: options.allow_read,
        allow_write: options.allow_write.clone(),
        ..Default::default()
    };
    invoke(&options, &params, None)
}
fn fixture(path: &Path) -> Options {
    Options {
        project_dir: Some(path.into()),
        allow_read: true,
        allow_write: Some("notes.txt".into()),
        ..Default::default()
    }
}

#[test]
fn bare_cli_discovers_three_hosts_without_loading_external_state() {
    let all = run(opts(&[]));
    assert_eq!(all["result"]["default"], "standalone");
    assert_eq!(all["result"]["adapters"].as_array().unwrap().len(), 3);
    assert!(!all.to_string().contains("command_path"));
    let core = run(opts(&["list", "--core-only"]));
    assert_eq!(core["result"]["adapters"].as_array().unwrap().len(), 1);
    let limits = run(opts(&["permissions"]));
    assert_eq!(limits["result"]["read"], false);
    assert!(TestCli::try_parse_from(["adapter", "--allow-read", "permissions"]).is_err());
}

#[test]
fn advertised_model_formats_match_the_runtime_and_describe_local_ollama() {
    let manifest: Value =
        serde_json::from_str(include_str!("../../adapters/opencode/plugin.json")).unwrap();
    let reply = run(opts(&["--platform", "opencode", "capabilities"]));
    let formats = &reply["result"]["ai_provider"]["supported_api_formats"];
    let advertised = manifest["ai_provider"]["supported_api_formats"]
        .as_array()
        .unwrap();
    assert_eq!(formats.as_object().unwrap().len(), advertised.len());
    for name in advertised {
        let id = name.as_str().unwrap();
        assert_eq!(crate::research::protocol(id).unwrap().0, id);
        assert_eq!(formats[id]["api_format"], id);
    }
    assert_eq!(formats["ollama"]["loopback_only"], true);
    assert_eq!(formats["ollama"]["accepts_api_key"], false);
    assert_eq!(formats["openrouter"]["wire_format"], "openai");
}

#[test]
fn six_embedded_skills_are_explicit_and_not_accessible_by_path() {
    let manifest: Value =
        serde_json::from_str(include_str!("../../adapters/opencode/plugin.json")).unwrap();
    assert_eq!(
        manifest["permissions"]["tools"],
        json!(catalog::tools(Platform::Opencode))
    );
    assert_eq!(manifest["agents"].as_array().unwrap().len(), 1);
    let opencode = run(opts(&["--platform", "opencode", "capabilities"]));
    assert_eq!(opencode["result"]["status"], "degraded");
    assert_eq!(opencode["result"]["skills"].as_array().unwrap().len(), 6);
    for path in manifest["skills"].as_array().unwrap() {
        let path = path.as_str().unwrap().strip_prefix("skills/").unwrap();
        let result = run(opts(&["--platform", "opencode", "skill-load", path]));
        assert!(result["result"].as_str().unwrap().starts_with("---"));
    }
    let invalid = run(opts(&[
        "--platform",
        "opencode",
        "skill-load",
        "../rag-query",
    ]));
    assert_eq!(invalid["status"], "error");
    for host in ["standalone", "claude-code"] {
        let neutral = run(opts(&["--platform", host, "skill-load", "rag-query"]));
        assert_eq!(neutral["result"]["native_skill_loaded"], false);
    }
}

#[test]
fn role_dispatch_reports_its_partial_capabilities_and_redacts_sensitive_fields() {
    let task = json!({"subject":"sample","api_key":"private-marker","nested":{"detail":"Bearer private-marker"}});
    for role in ["alpha", "beta", "gamma", "delta"] {
        let options = opts(&["--platform", "opencode", "subagent-dispatch", role]);
        let reply = invoke(&options, &task, None);
        assert_eq!(reply["status"], "degraded");
        assert_eq!(reply["context"]["native_dispatch_executed"], false);
        assert_eq!(reply["context"]["user_facing"], false);
        assert!(!reply.to_string().contains("private-marker"));
    }
    let sim = invoke(&opts(&["subagent-dispatch", "alpha"]), &task, None);
    assert_eq!(sim["result"]["simulated"], true);
    assert!(!sim.to_string().contains("private-marker"));
    let disabled = invoke(
        &opts(&["--platform", "claude-code", "subagent-dispatch", "beta"]),
        &task,
        None,
    );
    assert_eq!(disabled["status"], "unavailable");
    assert_eq!(
        invoke(&opts(&["subagent-dispatch", "unknown"]), &task, None)["error_code"],
        "unknown_agent"
    );
}

#[test]
fn runtime_bridge_requires_independent_host_permission() {
    struct Bridge(std::cell::Cell<u32>);
    impl Orchestrator for Bridge {
        fn dispatch(&self, role: &str, _: &Value) -> Result<Value, BridgeError> {
            assert_eq!(role, "gamma");
            self.0.set(self.0.get() + 1);
            Ok(json!({"state":"finished","secret":"private-marker"}))
        }
    }
    let bridge = Bridge(std::cell::Cell::new(0));
    let mut options = opts(&["--platform", "opencode", "tool-call", "task"]);
    let task = json!({"agent_id":"gamma","task":"test","allow_task":true});
    assert_eq!(invoke(&options, &task, Some(&bridge))["status"], "denied");
    assert_eq!(bridge.0.get(), 0);
    options.allow_task = true;
    let response = invoke(&options, &task, Some(&bridge));
    assert_eq!(response["result"]["state"], "finished");
    assert!(!response.to_string().contains("private-marker"));
    assert_eq!(bridge.0.get(), 1);
}

#[test]
fn input_cannot_grant_itself_file_or_process_access() {
    let dir = tempfile::tempdir().unwrap();
    let options = Options {
        project_dir: Some(dir.path().into()),
        ..Default::default()
    };
    let body = json!({"allow_write":"notes.txt","allow_read":true,"agent_id":"delta","content":"unapproved","filePath":"notes.txt","command":["example"]});
    for tool in ["read", "edit", "write", "glob", "grep", "bash"] {
        assert_eq!(request(&options, tool, body.clone())["status"], "denied");
    }
    assert!(!dir.path().join("notes.txt").exists());
    let ok = request(
        &options,
        "bash",
        json!({"command":["echo","a && b","$(echo no)"]}),
    );
    assert_eq!(ok["result"], "a && b $(echo no)\n");
    let unknown = request(&options, "secret-marker", json!({}));
    assert_eq!(unknown["error_code"], "unsupported_tool");
    assert!(!unknown.to_string().contains("secret-marker"));
}

#[test]
fn reads_and_mutations_are_bound_to_one_explicit_target() {
    let dir = tempfile::tempdir().unwrap();
    let options = fixture(dir.path());
    let path = dir.path().join("notes.txt");
    let body = json!({"filePath":path,"content":"first\r\nsecond\r\n"});
    assert_eq!(request(&options, "write", body)["status"], "ok");
    assert_eq!(
        request(
            &options,
            "read",
            json!({"filePath":"notes.txt","offset":2,"limit":1})
        )["result"],
        "second"
    );
    assert_eq!(
        request(
            &options,
            "edit",
            json!({"filePath":"notes.txt","oldString":"first\nsecond","newString":"a\nb"})
        )["status"],
        "ok"
    );
    assert_eq!(fs::read(&path).unwrap(), b"a\r\nb\r\n");
    assert_eq!(
        request(
            &options,
            "write",
            json!({"filePath":"other.txt","content":"forbidden"})
        )["status"],
        "denied"
    );
    assert!(!dir.path().join("other.txt").exists());
    fs::write(&path, b"one\ncaf\xe9\nthree").unwrap();
    assert_eq!(
        request(
            &options,
            "read",
            json!({"filePath":"notes.txt","offset":2,"limit":1})
        )["result"],
        "café"
    );
    assert_eq!(
        request(
            &options,
            "read",
            json!({"filePath":"notes.txt","offset":-1})
        )["status"],
        "error"
    );
}

#[test]
fn failed_edits_leave_mixed_line_endings_intact() {
    let dir = tempfile::tempdir().unwrap();
    let options = fixture(dir.path());
    let path = dir.path().join("notes.txt");
    fs::write(&path, b"x\r\nx\n").unwrap();
    for body in [
        json!({"filePath":"notes.txt","oldString":"x","newString":"y"}),
        json!({"filePath":"notes.txt","oldString":"x","newString":"y","replaceAll":"false"}),
        json!({"filePath":"notes.txt","oldString":"missing","newString":"y","replaceAll":true}),
        json!({"filePath":"notes.txt","oldString":"x"}),
        json!({"filePath":"notes.txt","oldString":"","newString":"y"}),
    ] {
        assert_eq!(request(&options, "edit", body)["status"], "error");
        assert_eq!(fs::read(&path).unwrap(), b"x\r\nx\n");
    }
    assert_eq!(
        request(
            &options,
            "edit",
            json!({"filePath":"notes.txt","oldString":"x","newString":"y","replaceAll":true})
        )["status"],
        "ok"
    );
    assert_eq!(fs::read(&path).unwrap(), b"y\r\ny\n");
}

#[test]
fn traversal_sensitive_names_and_linked_files_never_reach_search_or_mutation() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("review");
    fs::create_dir(&root).unwrap();
    let options = fixture(&root);
    let other = dir.path().join("private");
    fs::write(&other, b"exposure").unwrap();
    fs::hard_link(&other, root.join("notes.txt")).unwrap();
    fs::write(root.join(".env"), "exposure").unwrap();
    fs::write(root.join("config.yaml"), "exposure").unwrap();
    fs::write(root.join("normal.txt"), "ok\nsample").unwrap();
    for bad in [
        "../private",
        ".env",
        "config.yaml",
        "notes.txt",
        "notes.txt:stream",
        "NUL.txt",
        ".git/config",
        "abc.",
    ] {
        assert_eq!(
            request(&options, "read", json!({"filePath":bad}))["status"],
            "denied",
            "{bad}"
        );
    }
    assert_eq!(
        request(
            &options,
            "write",
            json!({"filePath":"notes.txt","content":"overwrite"})
        )["status"],
        "denied"
    );
    assert_eq!(fs::read(other).unwrap(), b"exposure");
    assert_eq!(
        request(&options, "glob", json!({"pattern":"**/*.txt"}))["result"],
        "normal.txt"
    );
    assert_eq!(
        request(&options, "grep", json!({"pattern":"exposure"}))["result"],
        ""
    );
    assert_eq!(
        request(
            &options,
            "grep",
            json!({"pattern":"sam.le","include":"*.txt"})
        )["result"],
        "normal.txt:2: sample"
    );
    assert_eq!(
        request(&options, "glob", json!({"pattern":"../*"}))["status"],
        "error"
    );
}

#[test]
fn malformed_and_large_requests_have_bounded_errors() {
    assert_eq!(
        read_request(b"{".as_slice()).unwrap_err().1,
        "invalid_input"
    );
    assert_eq!(
        read_request(vec![b' '; MAX_BYTES + 1].as_slice())
            .unwrap_err()
            .1,
        "resource_limit"
    );
    assert_eq!(
        invoke(&opts(&["tool-call", "read"]), &json!([]), None)["status"],
        "error"
    );
    assert_eq!(safe_text("Bearer private-marker"), "<redacted>");
}

#[test]
fn line_ranges_and_search_cannot_reveal_partial_private_key_blocks() {
    let temp = tempfile::tempdir().unwrap();
    let options = fixture(temp.path());
    fs::write(
        temp.path().join("notes.txt"),
        "-----BEGIN PRIVATE KEY-----\nsynthetic-marker\n-----END PRIVATE KEY-----",
    )
    .unwrap();
    let view = request(
        &options,
        "read",
        json!({"filePath":"notes.txt","offset":2,"limit":1}),
    );
    assert_eq!(view["result"], "<redacted>");
    let found = request(&options, "grep", json!({"pattern":"synthetic"}));
    assert_eq!(found["result"], "");
}
