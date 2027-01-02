//! The CLI must inspect measurement tokens before converting them to doubles.
//! These entry points are offline and do not need a database or model profile.
use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};

fn cli(root: &Path, args: &[&str], input: &str) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_supermedicine"));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd
        .current_dir(root)
        .env("SM_DATA_DIR", root.join("unused"))
        .env("SM_CONFIG", root.join("missing.yaml"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let result = child.wait_with_output().unwrap();
    assert!(!root.join("unused").exists());
    result
}

fn output(result: Output) -> Value {
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    serde_json::from_slice(&result.stdout).unwrap()
}

#[test]
fn stdin_and_saved_plot_reject_lossy_numbers_without_echoing_them() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let plot = ["figure", "figure-profile.profile"];
    let file = ["figure", "figure-profile.profile", "--file", "data.json"];
    let spec = r#"{"series":[{"name":"9007199254740993","values":[0.25,null,2.5]}]}"#;
    let direct = output(cli(root, &plot, spec));
    fs::write(root.join("data.json"), spec).unwrap();
    let stored = output(cli(root, &file, ""));
    assert_eq!(
        direct["output"]["profile"]["columns"],
        stored["output"]["profile"]["columns"]
    );
    let column = &stored["output"]["profile"]["columns"][0];
    assert_eq!(column["name"], "9007199254740993");
    assert_eq!(column["n"], 2);
    for raw in ["-9007199254740993", "9.007199254740993e15", "1e-999"] {
        let invalid = spec.replace("2.5", raw);
        fs::write(root.join("data.json"), &invalid).unwrap();
        let sample = format!(r#"{{"action":"stats.descriptive","data":[1,{raw},3]}}"#);
        for result in [
            cli(root, &["analyze"], &sample),
            cli(root, &plot, &invalid),
            cli(root, &file, ""),
        ] {
            assert!(!result.status.success());
            for bytes in [&result.stdout, &result.stderr] {
                assert!(!String::from_utf8_lossy(bytes).contains(raw));
            }
        }
    }
}

#[test]
fn censoring_and_tiny_values_survive_the_command_line_round_trip() {
    let tmp = tempfile::tempdir().unwrap();
    let analysis = |input| output(cli(tmp.path(), &["analyze"], input));
    let tiny = analysis(r#"{"action":"stats.descriptive","data":[1e-220,2e-220,3e-220]}"#);
    assert!((tiny["output"]["std"].as_f64().unwrap() / 1e-220 - 1.).abs() < 1e-12);
    let km = analysis(r#"{"action":"r.survival.km","times":[2,3,3,4],"events":[0,1,0,0]}"#);
    let rows = km["output"]["time_points"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    for (row, (risk, events)) in rows.iter().zip([(4, 0), (3, 1), (1, 0)]) {
        assert_eq!(row["at_risk"], risk);
        assert_eq!(row["events"], events);
        assert_eq!(row["censored"], 1);
    }
    assert_eq!(rows[1]["survival_prob"], rows[2]["survival_prob"]);
}
