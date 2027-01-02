//! Exercise the real CLI with disposable providers and a fresh process per step.
#![cfg(any(unix, windows))]

#[path = "support/cli.rs"]
mod support;
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};
use support::{cli, sandbox};

const SECRET: &str = "synthetic-cli-credential-no-output";
const KEY_FILE: &str = "SM_MODEL_KEY_FILE";
const KEY_NAME: &str = "private-model-test.key";
const ADD: &[&str] = &[
    "llm",
    "add",
    "demo",
    "--model",
    "sample",
    "--base-url",
    "http://127.0.0.1:9920/v1",
];

fn run(cmd: &mut Command) -> Output {
    let needs_key = cmd.get_args().any(|arg| arg == "--key-stdin");
    run_input(cmd, needs_key.then_some(SECRET.as_bytes()))
}

fn run_input(cmd: &mut Command, input: Option<&[u8]>) -> Output {
    let mut child = cmd
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if let Some(input) = input {
        child.stdin.take().unwrap().write_all(input).unwrap();
    }
    let out = child.wait_with_output().unwrap();
    for stream in [&out.stdout, &out.stderr] {
        let text = String::from_utf8_lossy(stream);
        for private in [
            SECRET,
            "private-model-",
            "SM key file v1 ",
            "DPAPI user v1 ",
        ] {
            assert!(!text.contains(private));
        }
    }
    out
}

#[test]
fn key_stdin_requires_one_nonempty_line_and_preserves_the_saved_key_on_error() {
    let (_dir, root) = sandbox();
    let path = root.join(KEY_NAME);
    #[cfg(unix)]
    create(&root, &path);
    let edit = |value: &[u8]| {
        let result = run_input(
            cli(&root, ADD).arg("--key-stdin").env(KEY_FILE, &path),
            Some(value),
        );
        for stream in [&result.stdout, &result.stderr] {
            assert!(!String::from_utf8_lossy(stream).contains("ZZZZZZZZ"));
        }
        result
    };
    let longest = "Z".repeat(4096);
    for ending in ["", "\n", "\r\n"] {
        let out = edit(format!("{longest}{ending}").as_bytes());
        assert!(out.status.success() && out.stderr.is_empty());
        let status = read(cli(&root, &["llm", "show", "demo"]).env(KEY_FILE, &path));
        assert!(status["has_api_key"] == true && status["key_locked"] == false);
    }
    let before = stored(&root, "demo");
    for bad in [
        b"".as_slice(),
        b"\n",
        b"\r\n",
        b"one\ntwo",
        b"value\r",
        b"inner space",
        b"\theader",
        b"one\n\n",
        b"\xff",
        b"\0",
        format!("{longest}Z").as_bytes(),
        format!("{longest}Z\r\n").as_bytes(),
    ] {
        let out = edit(bad);
        assert!(!out.status.success() && out.stdout.is_empty());
        assert!(String::from_utf8_lossy(&out.stderr).starts_with("[ERROR]CLI_COMMAND_FAILED:"));
        assert!(stored(&root, "demo") == before);
    }
}

fn read(cmd: &mut Command) -> Value {
    let out = run(cmd);
    assert!(out.status.success() && out.stderr.is_empty());
    serde_json::from_slice(&out.stdout).unwrap()
}

fn refused(cmd: &mut Command) {
    let out = run(cmd);
    assert!(!out.status.success() && out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("CLI_COMMAND_FAILED"));
}

fn db(root: &Path) -> Connection {
    Connection::open_with_flags(
        root.join("data/research.sqlite3"),
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .unwrap()
}

fn stored(root: &Path, name: &str) -> Vec<u8> {
    db(root)
        .query_row(
            "SELECT CAST(key AS BLOB) FROM providers WHERE name=?1",
            [name],
            |row| row.get(0),
        )
        .unwrap()
}

#[cfg(unix)]
fn create(root: &Path, path: &Path) {
    assert_eq!(
        read(cli(root, &["llm", "create-key-file"]).arg(path)),
        json!({"created":true})
    );
}

#[test]
fn environment_import_persists_only_when_requested_and_protected() {
    let (_dir, root) = sandbox();
    let path = root.join(KEY_NAME);
    let runtime = |args: &[&str]| {
        let mut cmd = cli(&root, args);
        cmd.env("SM_LLM_PROVIDER", "remote")
            .env("SM_LLM_MODEL", "synthetic")
            .env("SM_LLM_API_FORMAT", "openai")
            .env("SM_LLM_BASE_URL", "https://example.invalid/v1")
            .env("SM_LLM_API_KEY", SECRET);
        cmd
    };
    let import = ["init", "--import-llm-env"];
    assert_eq!(read(&mut runtime(&["llm", "status"]))["configured"], true);
    assert_eq!(read(&mut cli(&root, &["llm", "list"])), json!([]));
    #[cfg(unix)]
    {
        refused(&mut runtime(&import));
        assert_eq!(read(&mut cli(&root, &["llm", "list"])), json!([]));
        create(&root, &path);
    }
    let result = read(runtime(&import).env(KEY_FILE, &path));
    assert!(result == json!({"initialized":true, "imported_provider":true}));
    let sealed = stored(&root, "remote");
    #[cfg(unix)]
    assert!(sealed.starts_with(b"SM key file v1 "));
    #[cfg(windows)]
    assert!(sealed.starts_with(b"DPAPI user v1 ") && !path.exists());
    refused(runtime(&import).env(KEY_FILE, &path));
    assert!(stored(&root, "remote") == sealed);
    // No SM_LLM_* overrides on subsequent launches.
    let saved = |args: &[&str]| read(cli(&root, args).env(KEY_FILE, &path));
    let list = saved(&["llm", "list"]);
    assert_eq!(list.as_array().unwrap().len(), 1);
    let profile = saved(&["llm", "show", "remote"]);
    assert!(list[0] == profile && profile["provider"] == "remote");
    assert!(profile["read_only"] == false && profile["selected"] == true);
    assert!(profile["has_api_key"] == true && profile["key_locked"] == false);
    let status = saved(&["llm", "status"]);
    assert!(status["configured"] == true && status["model"] == "synthetic");
    let config = saved(&["diagnose", "config"]);
    assert_eq!(config["sources"]["api_key"], "saved");
    let llm = saved(&["diagnose", "llm"]);
    let storage = if cfg!(windows) {
        "windows_dpapi_user"
    } else {
        "model_key_file"
    };
    assert!(config["credential_storage"] == storage && llm["credential_storage"] == storage);
    assert_eq!(llm["network_tested"], false);
    assert!(
        !fs::read(root.join("data/research.sqlite3"))
            .unwrap()
            .windows(SECRET.len())
            .any(|bytes| bytes == SECRET.as_bytes())
    );
}

#[cfg(windows)]
#[test]
fn windows_rejects_unix_commands_and_keeps_dpapi_even_with_a_file_setting() {
    let (_dir, root) = sandbox();
    let path = root.join(KEY_NAME);
    let help = run(&mut cli(&root, &["llm", "--help"]));
    assert!(help.status.success());
    let help = String::from_utf8(help.stdout).unwrap();
    for action in ["create-key-file", "protect-legacy-keys"] {
        assert!(!help.contains(action));
        let mut cmd = cli(&root, &["llm", action]);
        if action == "create-key-file" {
            cmd.arg(&path);
        }
        let out = run(cmd.env(KEY_FILE, &path));
        assert!(!out.status.success() && out.stdout.is_empty());
        assert!(String::from_utf8_lossy(&out.stderr).contains("CLI_ARGUMENT_PARSE_FAILED"));
    }
    assert!(!path.exists() && !root.join("data").exists());
    read(cli(&root, ADD).arg("--key-stdin").env(KEY_FILE, &path));
    assert!(stored(&root, "demo").starts_with(b"DPAPI user v1 "));
    let status = || read(cli(&root, &["status", "--json"]).env(KEY_FILE, &path));
    assert_eq!(status()["credential_storage"], "windows_dpapi_user");
    db(&root)
        .execute("UPDATE providers SET key=?1", [SECRET])
        .unwrap();
    assert_eq!(status()["model"]["configured"], true);
    let migrated = stored(&root, "demo");
    assert!(migrated.starts_with(b"DPAPI user v1 "));
    assert_eq!(status()["model"]["key_locked"], false);
    assert!(stored(&root, "demo") == migrated);
    let foreign = "SM key file v1 Zm9v";
    db(&root)
        .execute("UPDATE providers SET key=?1", [foreign])
        .unwrap();
    let locked = status();
    assert!(locked["model"]["key_locked"] == true && locked["model"]["configured"] == false);
    assert!(stored(&root, "demo") == foreign.as_bytes() && !path.exists());
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

    #[test]
    fn only_the_authorized_private_file_unlocks_a_saved_credential_across_processes() {
        let (_dir, root) = sandbox();
        let path = root.join(KEY_NAME);
        let other = root.join("private-model-other.key");
        let missing = root.join("private-model-missing.key");
        let linked = root.join("private-model-alias.key");
        let status = || cli(&root, &["status", "--json"]);

        refused(cli(&root, ADD).arg("--key-stdin"));
        assert_eq!(read(&mut cli(&root, &["llm", "list"])), json!([]));
        read(&mut cli(&root, ADD));
        assert_eq!(read(&mut status())["model"]["configured"], true);
        create(&root, &path);
        let meta = fs::symlink_metadata(&path).unwrap();
        assert!(meta.is_file() && meta.len() == 32 && meta.nlink() == 1);
        assert_eq!(meta.uid(), rustix::process::geteuid().as_raw());
        assert!(matches!(meta.mode() & 0o7777, 0o400 | 0o600));
        assert_eq!(read(&mut status())["credential_storage"], "unavailable");
        read(cli(&root, ADD).arg("--key-stdin").env(KEY_FILE, &path));
        let sealed = stored(&root, "demo");
        assert!(sealed.starts_with(b"SM key file v1 "));
        let active = read(status().env(KEY_FILE, &path));
        assert!(
            active["credential_storage"] == "model_key_file"
                && active["model"]["configured"] == true
        );
        create(&root, &other);
        symlink(&path, &linked).unwrap();
        let alias = read(status().env(KEY_FILE, &linked));
        assert!(
            alias["credential_storage"] == "unavailable" && alias["model"]["key_locked"] == true
        );
        fs::create_dir(root.join("data/nested")).unwrap();
        for invalid in [
            path.clone(),
            linked.clone(),
            root.join("data/key"),
            root.join("data/nested/key"),
            "relative.key".into(),
        ] {
            refused(cli(&root, &["llm", "create-key-file"]).arg(invalid));
        }
        assert!(!root.join("data/key").exists() && !root.join("data/nested/key").exists());
        assert!(!root.join("relative.key").exists());

        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        for candidate in [None, Some(&missing), Some(&path), Some(&other)] {
            let mut check = status();
            let mut keep = cli(&root, ADD);
            if let Some(file) = candidate {
                check.env(KEY_FILE, file);
                keep.env(KEY_FILE, file);
            }
            let result = read(&mut check);
            let storage = if candidate == Some(&other) {
                "model_key_file"
            } else {
                "unavailable"
            };
            assert_eq!(result["credential_storage"], storage);
            assert!(
                result["model"]["key_locked"] == true && result["model"]["configured"] == false
            );
            refused(&mut keep);
            assert!(stored(&root, "demo") == sealed);
        }
        assert!(!missing.exists());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o400)).unwrap();
        let recovered = read(status().env(KEY_FILE, &path));
        assert!(
            recovered["model"]["configured"] == true && recovered["model"]["key_locked"] == false
        );
    }

    // Preserve private revisions and the selection as well as each key's raw
    // bytes. Do not print these values, even if a comparison fails.
    fn snapshot(root: &Path) -> Vec<([String; 6], Vec<u8>)> {
        db(root)
            .prepare(
                "SELECT name,model,url,format,revision,(SELECT name FROM selection WHERE id=1),
                    CAST(key AS BLOB) FROM providers ORDER BY name",
            )
            .unwrap()
            .query_map([], |r| {
                Ok((
                    [
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                    ],
                    r.get(6)?,
                ))
            })
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    #[test]
    fn legacy_plaintext_requires_explicit_atomic_and_idempotent_migration() {
        let (_dir, root) = sandbox();
        let path = root.join(KEY_NAME);
        create(&root, &path);
        read(&mut cli(&root, ADD));
        {
            let db = db(&root);
            db.execute("UPDATE providers SET key=?1 WHERE name='demo'", [SECRET])
                .unwrap();
            for (name, key) in [
                ("foreign", "DPAPI user v1 Zm9v"),
                ("future", "SM key file v2 Zm9v"),
                ("unknown", "unknown sealed data"),
                ("damaged", ""),
            ] {
                db.execute(
                    "INSERT INTO providers(name,model,url,format,key,revision)
                     SELECT ?1,model,url,format,?2,?3 FROM providers WHERE name='demo'",
                    rusqlite::params![name, key, uuid::Uuid::new_v4().to_string()],
                )
                .unwrap();
            }
            db.execute(
                "UPDATE providers SET key=CAST(X'FF' AS TEXT) WHERE name='damaged'",
                [],
            )
            .unwrap();
        }
        let before = snapshot(&root);
        let protect = || cli(&root, &["llm", "protect-legacy-keys"]);
        let status = || read(cli(&root, &["llm", "status"]).env(KEY_FILE, &path));
        refused(&mut protect());
        let locked = status();
        assert!(locked["key_locked"] == true && locked["configured"] == false);
        assert!(snapshot(&root) == before);
        db(&root)
            .execute_batch(
                "CREATE TRIGGER deny_update AFTER UPDATE OF key ON providers
             BEGIN SELECT RAISE(ABORT,'synthetic'); END;",
            )
            .unwrap();
        refused(protect().env(KEY_FILE, &path));
        assert!(snapshot(&root) == before);
        db(&root).execute_batch("DROP TRIGGER deny_update").unwrap();
        assert_eq!(read(protect().env(KEY_FILE, &path)), json!({"protected":1}));
        let after = snapshot(&root);
        assert_eq!(before.len(), after.len());
        for ((old, original), (new, sealed)) in before.iter().zip(&after) {
            assert!(old == new);
            if old[0] == "demo" {
                assert!(original == SECRET.as_bytes() && sealed.starts_with(b"SM key file v1 "));
            } else {
                assert!(original == sealed);
            }
        }
        let unlocked = status();
        assert!(unlocked["configured"] == true && unlocked["key_locked"] == false);
        assert_eq!(read(protect().env(KEY_FILE, &path)), json!({"protected":0}));
        assert!(snapshot(&root) == after);
    }
}
