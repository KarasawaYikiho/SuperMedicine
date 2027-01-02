use super::*;
use std::{
    fs,
    time::{Duration, Instant},
};
use tempfile::TempDir;

mod discovery;
mod examples;
mod interpreters;
mod lifecycle;

#[test]
fn output_must_match_the_requested_format() {
    for format in ["png", "jpg", "svg", "json"] {
        assert!(process::validate_output(format, b"not a result").is_err());
    }
    assert!(process::validate_output("json", br#"{"score":42}"#).is_ok());
    assert!(process::validate_output("json", br#"{"score":42} leftover"#).is_err());
    assert!(process::validate_output("svg", b"<?xml version=\"1.0\"?>\n<svg/>").is_ok());
    assert!(process::validate_output("svg", b"<html><svg/></html>").is_err());
    assert!(process::validate_output("txt", b"token=private").is_err());
}

#[tokio::test]
async fn timeout_also_stops_interpreter_descendants() {
    use std::io::ErrorKind;
    use tokio::{io::AsyncReadExt, net::TcpListener, time::timeout};

    let Some(python) = process::runtime("python") else {
        return;
    };
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let script = format!(
        r#"import subprocess, sys, time
if len(sys.argv) == 1:
    subprocess.Popen([sys.executable, "-I", "-B", __file__, "worker"],
                     creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
else:
    import socket
    connection = socket.create_connection(("127.0.0.1", {}))
    connection.sendall(b"ready")
time.sleep(30)
"#,
        listener.local_addr().unwrap().port()
    );
    let (_dir, _app, source, _) = setup(&script);
    let snapshot = Snapshot::inspect(&source).unwrap();
    // Interpreter cold-start and scheduling latency must not decide whether
    // this test exercises a real descendant. Expire only after its handshake.
    let mut worker = None;
    let deadline = async {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut ready = [0u8; 5];
        socket.read_exact(&mut ready).await.unwrap();
        assert_eq!(&ready, b"ready");
        worker = Some(socket);
    };
    let result = timeout(
        Duration::from_secs(20),
        process::execute_until(&python, &snapshot, &Invocation::default(), &[], deadline),
    )
    .await
    .expect("interpreter descendant did not start");
    assert!(result.unwrap_err().to_string().contains("超时"));
    let mut worker = worker.expect("missing worker handshake");
    let closed = timeout(Duration::from_secs(2), worker.read(&mut [0u8]))
        .await
        .expect("worker still holds a connection after timeout");
    match closed {
        Ok(0) => {}
        Err(e)
            if matches!(
                e.kind(),
                ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted
            ) => {}
        other => panic!("unexpected worker response: {other:?}"),
    }
}

const YAML: &str = r#"
id: chart
language: python
name: Local chart
description: Summarize a small table
entrypoint: runner.py
version: '1.0'
dependencies: [optional-library]
inputs:
  - {name: input, type: 'path:csv_or_tsv', required: false}
  - {name: label, type: string}
  - {name: count, type: integer, default: 1}
outputs:
  - {name: output, type: 'path:json', required: false}
"#;

fn setup(script: &str) -> (TempDir, App, std::path::PathBuf, String) {
    let root = tempfile::tempdir().unwrap();
    let app = App::isolated(root.path()).unwrap();
    app.library.create_workspace("one", None).unwrap();
    app.library.create_workspace("two", None).unwrap();
    let folder = root.path().join("workspaces/one/tools/python/chart");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("tool.yaml"), YAML).unwrap();
    fs::write(folder.join("runner.py"), script).unwrap();
    let info = inspect(&folder).unwrap();
    let digest = info["digest"].as_str().unwrap().to_owned();
    (root, app, folder, digest)
}

#[test]
fn legacy_manifest_import_is_atomic_pinned_and_workspace_scoped() {
    let (dir, app, source, digest) = setup("print('verified')\n");
    let lib = &app.library;
    let one = lib.workspace("one").unwrap();
    let scoped = lib.for_workspace("one", &one.instance_id);
    assert_eq!(list(lib, "one").unwrap()["tools"], json!([]));
    assert!(import(&scoped, "two", &source, &digest).is_err());
    assert!(import(lib, "one", &source, "incorrect").is_err());
    assert_eq!(
        import(lib, "one", &source, &digest).unwrap()["status"],
        "imported"
    );
    assert_eq!(
        import(lib, "one", &source, &digest).unwrap()["status"],
        "exists"
    );
    assert!(show(lib, "two", "python", "chart").is_err());
    assert!(show(lib, "one", "r", "chart").is_err());
    fs::write(source.join("runner.py"), b"print('changed')").unwrap();
    let other = inspect(&source).unwrap();
    assert!(import(lib, "one", &source, &digest).is_err());
    assert!(import(lib, "one", &source, other["digest"].as_str().unwrap()).is_err());
    let reopened = Library::open(dir.path()).unwrap();
    let shown = show(&reopened, "one", "python", "chart").unwrap();
    assert_eq!(shown["digest"], digest);
    assert!(!shown.to_string().contains("verified"));
    reopened.health().unwrap();
    lib.transaction(Some("one"), true, |tx| {
        tx.execute(
            "UPDATE external_tools SET script=x'2020' WHERE workspace='one'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    assert!(show(lib, "one", "python", "chart").is_err());
    lib.delete_workspace("one", "one").unwrap();
    lib.create_workspace("one", None).unwrap();
    assert!(list(&scoped, "one").is_err());
    assert_eq!(list(lib, "one").unwrap()["tools"], json!([]));
}

#[test]
fn scanner_rejects_ambiguous_manifests_traversal_and_oversized_files() {
    let (_dir, _app, source, _) = setup("pass");
    for invalid in [
        YAML.replace("runner.py", "../other.py"),
        YAML.replace("runner.py", "C:/runner.py"),
        YAML.replace("runner.py", "evil\\runner.py"),
        YAML.replace("runner.py", "runner.R"),
        YAML.replace("id: chart", "id: ../chart"),
        YAML.replace("label", "count"),
        YAML.replace("Local chart", "token=private"),
        YAML.replace("language: python", "language: bash"),
        format!("{YAML}\nid: chart\n"),
        "a".repeat(MANIFEST_BYTES + 1),
    ] {
        fs::write(source.join("tool.yaml"), invalid).unwrap();
        let err = inspect(&source).unwrap_err().to_string();
        assert!(!err.contains("private") && !err.contains("runner.py"));
    }
    fs::write(
        source.join("tool.yaml"),
        YAML.replace("Summarize a small table", "token=private"),
    )
    .unwrap();
    let redacted = inspect(&source).unwrap();
    assert!(!redacted.to_string().contains("private"));
    fs::write(source.join("tool.yaml"), YAML).unwrap();
    fs::write(source.join("runner.py"), vec![b'a'; SCRIPT_BYTES + 1]).unwrap();
    assert!(inspect(&source).is_err());
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        fs::write(source.join("elsewhere.py"), "pass").unwrap();
        symlink("elsewhere.py", source.join("alias.py")).unwrap();
        fs::write(
            source.join("tool.yaml"),
            YAML.replace("runner.py", "alias.py"),
        )
        .unwrap();
        assert!(inspect(&source).is_err());
    }
}

#[test]
fn preflight_honors_declared_options_policy_reload_and_audit_without_running_code() {
    let (root, app, source, digest) = setup("raise RuntimeError('not executed')");
    import(&app.library, "one", &source, &digest).unwrap();
    let request: Invocation = serde_json::from_value(json!({
        "input": "col\n1\n", "parameters":{"count":5,"label":"两组"}, "output_format":"json"
    }))
    .unwrap();
    let plan = || prepare(&app, "one", "python", "chart", &request);
    let value = plan().unwrap();
    assert_eq!(value["dry_run"], true);
    assert_eq!(
        value["arguments"],
        json!([
            "--input",
            "input.csv",
            "--output",
            "output.json",
            "--count",
            "5",
            "--label",
            "两组"
        ])
    );
    assert!(!value.to_string().contains("not executed"));
    for invalid in [
        json!({"input_path":"../file"}),
        json!({"output_format":"../file"}),
        json!({"command":"anything"}),
        json!({"parameters":{"count":true}}),
        json!({"parameters":{"unknown":"x"}}),
        json!({"parameters":{"label":"--help"}}),
        json!({"parameters":{"label":"../file"}}),
        json!({"parameters":{"label":"token=private"}}),
        json!({"input_format":"csv"}),
        json!({"check_dependencies":true,"input":"data"}),
    ] {
        if let Ok(req) = serde_json::from_value::<Invocation>(invalid) {
            assert!(prepare(&app, "one", "python", "chart", &req).is_err());
        }
    }
    let policy_dir = root.path().join("policies");
    fs::create_dir(&policy_dir).unwrap();
    let file = policy_dir.join("policy.yaml");
    let allowed = "agent_id: delta\npermissions:\n  allowed: [{action: tool.run, scope: 'workspaces/one/tools/python/*'}]\n";
    fs::write(&file, allowed).unwrap();
    assert!(plan().is_ok());
    for suffix in [
        "  denied: [{action: tool.run, scope: '*'}]\n",
        "  denied: [{action: execute, scope: tool.run}]\n",
        "  hard_limits: {network_access: false}\n",
        "  denied: [{action: 'tool.*', scope: '*.py'}]\n",
    ] {
        fs::write(&file, format!("{allowed}{suffix}")).unwrap();
        assert_eq!(plan().unwrap_err().code(), "permission_denied");
    }
    fs::rename(&policy_dir, root.path().join("removed")).unwrap();
    assert!(plan().is_err());
    let denied: i64 = app
        .library
        .transaction(Some("one"), false, |tx| {
            Ok(tx.query_row(
                "SELECT count(*) FROM external_tool_events WHERE event='denied'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(denied, 5);
}

#[tokio::test]
async fn preflight_distinguishes_adjacent_float_parameters() {
    let (_root, app, source, _) = setup("# preflight only\n");
    fs::write(
        source.join("tool.yaml"),
        YAML.replace("outputs:", "  - {name: score, type: number}\noutputs:"),
    )
    .unwrap();
    let info = inspect(&source).unwrap();
    import(
        &app.library,
        "one",
        &source,
        info["digest"].as_str().unwrap(),
    )
    .unwrap();
    let request = |raw: &str| {
        serde_json::from_str::<Invocation>(&format!(r#"{{"parameters":{{"score":{raw}}}}}"#))
            .unwrap()
    };
    let plan = |r: &Invocation| Plan::build(&app, "one", "python", "chart", r, None).unwrap();

    // The old native parser rounded both literals to the lower value.
    let previous = plan(&request("90.33333333333331"));
    let high = request("90.33333333333333");
    let corrected = plan(&high);
    assert_eq!(previous.args, ["--score", "90.33333333333331"]);
    assert_eq!(corrected.args, ["--score", "90.33333333333333"]);
    assert!(previous.approval != corrected.approval);
    assert!(plan(&request("9.033333333333333e1")).approval == corrected.approval);

    let err = run(&app, "one", "python", "chart", &high, &previous.approval)
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), CHANGED.to_string());
    let events: (i64, i64) = app
        .library
        .transaction(Some("one"), false, |tx| {
            Ok(tx.query_row(
                "SELECT sum(event='denied'), sum(event='started') FROM external_tool_events",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!(events, (1, 0));
}

#[test]
fn native_preflight_uses_legacy_parameter_bounds_and_declared_flags() {
    let (root, app, source, _) = setup("pass");
    let names = "  - {name: tool-kind, type: string}\n  - {name: columns, type: string}\n  - {name: clusters, type: integer}\n  - {name: n-neighbors, type: integer}\n  - {name: n-components, type: integer}\n  - {name: seed, type: integer}\n";
    let make = |id: &str, language: &str| {
        let runner = if language == "r" {
            "runner.R"
        } else {
            "runner.py"
        };
        let yaml = YAML
            .replace("id: chart", &format!("id: {id}"))
            .replace("language: python", &format!("language: {language}"))
            .replace("runner.py", runner)
            .replace("outputs:", &format!("{names}outputs:"));
        fs::write(source.join("tool.yaml"), yaml).unwrap();
        fs::write(source.join(runner), "# preflight only").unwrap();
        let metadata = inspect(&source).unwrap();
        import(
            &app.library,
            "one",
            &source,
            metadata["digest"].as_str().unwrap(),
        )
        .unwrap();
    };
    make("umap", "python");
    make("r-heatmap", "r");
    make("python-data-analysis", "python");
    let plan = |lang: &str, id: &str, parameters| {
        let req = serde_json::from_value(json!({"parameters":parameters})).unwrap();
        prepare(&app, "one", lang, id, &req)
    };
    let map = plan("python", "umap", json!({"n_neighbors":8, "seed":0})).unwrap();
    assert!(
        map["arguments"]
            .as_array()
            .unwrap()
            .contains(&json!("--n-neighbors"))
    );
    for bad in [
        json!({"seed":-1}),
        json!({"n_neighbors":20}),
        json!({"n_components":0}),
        json!({"n_components":2,"n-components":3}),
    ] {
        assert!(plan("python", "umap", bad).is_err());
    }
    assert_eq!(
        plan("r", "r-heatmap", json!({})).unwrap()["arguments"],
        json!(["--tool-kind", "heatmap"])
    );
    for invalid in [
        json!({"tool_kind":"kmeans","clusters":1}),
        json!({"tool_kind":"pca","columns":"x,x"}),
        json!({"tool_kind":"time-series","columns":"x,y"}),
        json!({"clusters":5}),
        json!({"tool_kind":"arbitrary"}),
    ] {
        assert!(plan("python", "python-data-analysis", invalid).is_err());
    }
    assert!(
        plan(
            "python",
            "python-data-analysis",
            json!({"tool_kind":"kmeans","columns":"x, y","clusters":5})
        )
        .is_ok()
    );
    assert!(!root.path().join("runner.py").exists());
}

#[tokio::test]
async fn approved_fixture_runs_with_isolated_io_and_exact_preflight_receipt() {
    // An interpreter is optional for the native application and its build.
    if process::runtime("python").is_none() {
        return;
    }
    let (_dir, app, source, digest) = setup(
        r#"import pathlib,sys,os
assert sys.flags.isolated and 'SM_LLM_API_KEY' not in os.environ
if '--check-deps' in sys.argv:
    print('checked')
else:
    assert pathlib.Path('input.csv').read_text(encoding='utf-8') == 'a,b\n1,2\n'
    pathlib.Path('output.txt').write_text('ready', encoding='utf-8')
    print('completed')
"#,
    );
    import(&app.library, "one", &source, &digest).unwrap();
    let invocation: Invocation =
        serde_json::from_value(json!({"input":"a,b\n1,2\n","output_format":"txt"})).unwrap();
    let preflight = prepare(&app, "one", "python", "chart", &invocation).unwrap();
    let approval = preflight["approval"].as_str().unwrap();
    assert!(
        run(&app, "one", "python", "chart", &invocation, "")
            .await
            .is_err()
    );
    let changed = Invocation {
        check_dependencies: true,
        ..Default::default()
    };
    assert!(
        run(&app, "one", "python", "chart", &changed, approval)
            .await
            .is_err()
    );
    // Edits outside the database cannot change an approved snapshot.
    let initial = fs::read(source.join("runner.py")).unwrap();
    fs::write(source.join("runner.py"), "raise RuntimeError('unexpected')").unwrap();
    let receipt = run(&app, "one", "python", "chart", &invocation, approval)
        .await
        .unwrap();
    assert_eq!(receipt["status"], "completed");
    assert_eq!(receipt["stdout"].as_str().unwrap().trim(), "completed");
    assert_eq!(receipt["output"]["base64"], "cmVhZHk=");
    assert!(!source.join("output.txt").exists());
    let approved = prepare(&app, "one", "python", "chart", &changed).unwrap();
    let response = run(
        &app,
        "one",
        "python",
        "chart",
        &changed,
        approved["approval"].as_str().unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(response["dependency_status"], "check_completed");
    assert_eq!(response["stdout"].as_str().unwrap().trim(), "checked");
    // Recreating the same workspace id must invalidate the prior approval,
    // even if the new workspace imports a byte-for-byte identical tool.
    fs::write(source.join("runner.py"), initial).unwrap();
    app.library.delete_workspace("one", "one").unwrap();
    app.library.create_workspace("one", None).unwrap();
    let replacement = inspect(&source).unwrap();
    assert_eq!(replacement["digest"], digest);
    import(
        &app.library,
        "one",
        &source,
        replacement["digest"].as_str().unwrap(),
    )
    .unwrap();
    assert!(
        run(&app, "one", "python", "chart", &invocation, approval)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn legacy_dependency_failure_and_large_output_are_bounded() {
    let Some(python) = process::runtime("python") else {
        return;
    };
    let (_dir, _app, source, _) = setup(
        r#"import sys
if "--check-deps" in sys.argv:
    print('{"status":"missing","packages":["optional-library"],"error":"private"}')
    sys.exit(2)
with open("output.txt", "wb") as handle:
    handle.truncate(8 * 1024 * 1024 + 1)
"#,
    );
    let snapshot = Snapshot::inspect(&source).unwrap();
    let run = async |req: Invocation| {
        let args = req.arguments(&snapshot.manifest).unwrap();
        process::execute(&python, &snapshot, &req, &args, Duration::from_secs(5)).await
    };
    let missing = run(Invocation {
        check_dependencies: true,
        ..Default::default()
    })
    .await
    .unwrap();
    assert_eq!(missing["dependency_status"], "missing");
    assert_eq!(missing["missing_dependencies"], json!(["optional-library"]));
    assert!(!missing.to_string().contains("private"));
    assert!(
        run(Invocation {
            output_format: Some("txt".into()),
            ..Default::default()
        })
        .await
        .is_err()
    );
}

#[tokio::test]
async fn isolated_process_reaps_timeouts_and_never_returns_partial_or_secret_output() {
    let Some(python) = process::runtime("python") else {
        return;
    };
    let request = Invocation::default();
    for (script, seconds) in [
        ("import time; time.sleep(15)", 1),
        ("import sys; sys.stderr.write('x'*1100000)", 5),
        ("print('x'*1100000)", 5),
        ("print('token=secret')", 5),
        ("import sys; print('partial'); sys.exit(2)", 5),
    ] {
        let (_dir, _app, source, _) = setup(script);
        let snapshot = Snapshot::inspect(&source).unwrap();
        let started = Instant::now();
        let output = process::execute(
            &python,
            &snapshot,
            &request,
            &[],
            Duration::from_secs(seconds),
        )
        .await;
        assert!(started.elapsed() < Duration::from_secs(9));
        if script.contains("sys.exit") {
            let value = output.unwrap();
            assert_eq!(value["exit_code"], 2);
            assert_eq!(value["status"], "failed");
            assert!(!value.to_string().contains("partial"));
        } else {
            let error = output.unwrap_err().to_string();
            assert!(!error.contains("secret"));
            if seconds == 1 {
                assert!(error.contains("超时"));
            }
        }
    }
}
