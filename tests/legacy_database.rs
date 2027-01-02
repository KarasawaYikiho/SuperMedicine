//! Exercise the real command with a synthetic legacy folder. The data root
//! deliberately does not exist. Even error paths must leave it that way.
use rusqlite::Connection;
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn run(dir: &Path, args: &[&str]) -> Output {
    let native = dir.join("unused-native");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_supermedicine"));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let result = cmd
        .current_dir(dir)
        .env("SM_DATA_DIR", &native)
        .env("SM_CONFIG", dir.join("not-read/config.yaml"))
        .args(["workspace", "inspect-legacy-db"])
        .args(args)
        .output()
        .unwrap();
    assert!(!native.exists());
    for bytes in [&result.stdout, &result.stderr] {
        let text = String::from_utf8_lossy(bytes);
        assert!(!text.contains("PRIVATE") && !text.contains("not-read"));
    }
    result
}

#[test]
fn legacy_database_cli_reports_without_initializing_or_exposing_data() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let old = dir.join("PRIVATE-project/.supermedicine");
    fs::create_dir_all(&old).unwrap();
    let path = old.join("data.db");
    {
        let db = Connection::open(&path).unwrap();
        db.execute_batch("PRAGMA journal_mode=WAL").unwrap();
        db.execute_batch(include_str!("fixtures/legacy_database.sql"))
            .unwrap();
        db.execute_batch(
            "INSERT INTO users(id,username,email) VALUES('abc','PRIVATE-name','PRIVATE-mail')",
        )
        .unwrap();
    }
    let bytes = fs::read(&path).unwrap();
    let source = "PRIVATE-project";
    let output = run(dir, &[source]);
    assert!(output.status.success());
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        report["counts"],
        json!({"users":1,"sessions":0,"agents":0,"plugins":0,"migrations":0})
    );
    assert_eq!(report["inspection"], "checked");
    assert_eq!(report["backup"], "none");
    let name = "PRIVATE-copy.db";
    let copy = dir.join(name);
    assert!(!run(dir, &[source, "--backup", name]).status.success());
    assert!(!copy.exists());
    let save = [source, "--backup", name, "--confirm"];
    assert!(run(dir, &save).status.success());
    assert!(!run(dir, &save).status.success());
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(fs::read(&copy).unwrap(), bytes);
    assert_eq!(fs::read_dir(old).unwrap().count(), 1);
    fs::write(&copy, &bytes[..bytes.len() - 1]).unwrap();
    let result = run(dir, &[name]);
    assert!(!result.status.success());
    let report: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(report["inspection"], "truncated");
    assert_eq!(report["checked"], false);
    assert!(report["counts"].is_null());
    let raw = run(dir, &[name, "--backup", "recovery.db", "--confirm"]);
    assert!(raw.status.success());
    let receipt: Value = serde_json::from_slice(&raw.stdout).unwrap();
    assert_eq!(receipt["inspection"], "truncated");
    assert_eq!(receipt["backup"], "raw_unverified");
    assert_eq!(
        fs::read(dir.join("recovery.db")).unwrap(),
        bytes[..bytes.len() - 1]
    );
    assert!(!run(dir, &["PRIVATE-missing.db"]).status.success());
    assert_eq!(fs::read_dir(dir).unwrap().count(), 3);
}
