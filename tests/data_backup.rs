//! Run an entire offline transfer through separate CLI processes. A broken
//! config and a decoy data directory must never influence an offline command.
#![cfg(any(unix, windows))]

#[path = "support/cli.rs"]
mod support;
use serde_json::Value;
use std::{fs, path::Path, process::Output};
use support::{cli, sandbox};

const ORIGINAL: &str = "PRIVATE 引文核验。\nAn independent quartzprobe marker for this paper.\r\n";
const SOURCE: &str = "PRIVATE 资料";
const BACKUP: &str = "PRIVATE 离线备份";
const TARGET: &str = "PRIVATE 新设备";
const SECRET: &str = "synthetic-backup-credential";
const STORES: [&str; 2] = ["library.sqlite3", "research.sqlite3"];

fn offline(root: &Path, args: &[&str], success: bool) -> Value {
    let trap = root.join("PRIVATE-unselected");
    let missing = root.join("PRIVATE-no-config");
    let out = cli(root, args)
        .env("SM_DATA_DIR", &trap)
        .env("SM_CONFIG", missing.join("config.yaml"))
        .output()
        .unwrap();
    assert!(!trap.exists() && !missing.exists());
    for stream in [&out.stdout, &out.stderr] {
        let text = String::from_utf8_lossy(stream);
        for private in ["PRIVATE", "quartzprobe", "private-model-cli-", SECRET] {
            assert!(!text.contains(private));
        }
    }
    assert_eq!(out.status.success(), success, "{out:?}");
    if success {
        assert!(out.stderr.is_empty());
    } else {
        assert!(String::from_utf8_lossy(&out.stderr).starts_with("[ERROR]CLI_"));
    }
    if out.stdout.is_empty() {
        assert!(!success);
        Value::Null
    } else {
        serde_json::from_slice(&out.stdout).unwrap()
    }
}

fn json(out: Output) -> Value {
    for stream in [&out.stdout, &out.stderr] {
        assert!(!String::from_utf8_lossy(stream).contains(SECRET));
    }
    assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

fn images(path: &Path) -> [Vec<u8>; 2] {
    STORES.map(|file| fs::read(path.join(file)).unwrap())
}

#[test]
fn offline_inspection_never_creates_a_missing_store_or_reads_default_settings() {
    let (_tmp, root) = sandbox();
    let inspect = ["diagnose", "data", "--data-dir", SOURCE];
    let create = [
        "backup",
        "create",
        BACKUP,
        "--data-dir",
        SOURCE,
        "--confirm",
    ];
    offline(&root, &["diagnose", "data"], false);
    offline(&root, &["backup", "create", BACKUP, "--confirm"], false);
    assert_eq!(
        offline(&root, &inspect, false)["inspection"],
        "missing_directory"
    );
    assert!(!root.join(SOURCE).exists());
    json(
        cli(&root, &["init", "--data-dir", SOURCE])
            .output()
            .unwrap(),
    );
    let path = root.join(SOURCE);
    let saved = images(&path);
    fs::remove_file(path.join(STORES[1])).unwrap();
    let report = offline(&root, &inspect, false);
    assert_eq!(report["inspection"], "missing_research");
    assert_eq!(report["library"]["inspection"], "checked");
    assert_eq!(report["research"]["inspection"], "missing");
    offline(&root, &create, false);
    assert!(!root.join(BACKUP).exists() && !path.join(STORES[1]).exists());
    assert!(fs::read(path.join(STORES[0])).unwrap() == saved[0]);
    fs::write(path.join(STORES[1]), &saved[1]).unwrap();
    fs::write(path.join("library.sqlite3-wal"), b"PRIVATE").unwrap();
    let report = offline(&root, &inspect, false);
    assert_eq!(report["library"]["inspection"], "sidecars");
    offline(&root, &create, false);
    assert!(!root.join(BACKUP).exists() && images(&path) == saved);
    assert_eq!(
        fs::read(path.join("library.sqlite3-wal")).unwrap(),
        b"PRIVATE"
    );
}

#[test]
fn restore_preserves_originals_and_evidence_but_never_reuses_credentials() {
    let (_tmp, root) = sandbox();
    let source = root.join(SOURCE);
    let backup = root.join(BACKUP);
    let target = root.join(TARGET);
    let key = root.join("PRIVATE.key");
    let process = |directory: &str, args: &[&str]| {
        let mut cmd = cli(&root, &["--data-dir", directory, "-w", "demo"]);
        cmd.env("SM_MODEL_KEY_FILE", &key).args(args);
        cmd
    };
    let read = |dir: &str, args: &[&str]| json(process(dir, args).output().unwrap());
    read(SOURCE, &["workspace", "init"]);
    #[cfg(unix)]
    json(
        cli(&root, &["--data-dir", SOURCE, "llm", "create-key-file"])
            .arg(&key)
            .output()
            .unwrap(),
    );
    let imported = json(
        process(SOURCE, &["init", "--import-llm-env"])
            .env("SM_LLM_PROVIDER", "synthetic")
            .env("SM_LLM_BASE_URL", "https://example.invalid/v1")
            .env("SM_LLM_MODEL", "demo")
            .env("SM_LLM_API_KEY", SECRET)
            .output()
            .unwrap(),
    );
    assert_eq!(imported["imported_provider"], true);
    let profile = ["llm", "show", "synthetic"];
    assert_eq!(read(SOURCE, &profile)["key_locked"], false);
    fs::write(root.join("report.txt"), ORIGINAL).unwrap();
    let import = read(SOURCE, &["paper", "import", "report.txt"]);
    let id = import["paper"]["id"].as_str().unwrap();
    read(
        SOURCE,
        &["collection", "store", "markers", "--query", "quartzprobe"],
    );
    let export = ["collection", "export", "markers"];
    let evidence = read(SOURCE, &export);
    assert!(evidence["found"] == true && evidence.to_string().contains("quartzprobe"));
    let before = images(&source);
    let report = offline(&root, &["diagnose", "data", "--data-dir", SOURCE], true);
    assert_eq!(report["library"]["counts"]["papers"], 1);
    assert_eq!(report["research"]["counts"]["providers"], 1);
    let create = [
        "backup",
        "create",
        BACKUP,
        "--data-dir",
        SOURCE,
        "--confirm",
    ];
    offline(&root, &create[..5], false);
    for command in [
        [&["-w", "demo"][..], &create].concat(),
        [&create[..], &["--workspace", "demo"]].concat(),
        vec!["diagnose", "data", "--data-dir", SOURCE, "-w", "demo"],
    ] {
        assert!(offline(&root, &command, false).is_null());
    }
    assert!(!backup.exists());
    let created = offline(&root, &create, true);
    assert_eq!(created["action"], "backup_created");
    assert_eq!(created["workspace_scope"], "all");
    let digest = created["manifest_sha256"]
        .as_str()
        .unwrap()
        .to_ascii_uppercase();
    let receipt = fs::read(backup.join("manifest.json")).unwrap();
    let transferable = images(&backup);
    assert!(before[1] != transferable[1]);
    assert_eq!(fs::read_dir(&backup).unwrap().count(), 3);
    let verify = ["backup", "verify", BACKUP, "--sha256", &digest];
    assert_eq!(offline(&root, &verify, true)["action"], "backup_verified");
    let wrong = "0".repeat(64);
    offline(
        &root,
        &["backup", "verify", BACKUP, "--sha256", &wrong],
        false,
    );
    let restore = |to: &str, pin: &str, ok| {
        offline(
            &root,
            &[
                "backup",
                "restore",
                BACKUP,
                "--sha256",
                pin,
                "--confirm",
                "--data-dir",
                to,
            ],
            ok,
        )
    };
    restore(TARGET, &wrong, false);
    assert!(!target.exists());
    for existing in [SOURCE, BACKUP, "PRIVATE 离线备份/child"] {
        restore(existing, &digest, false);
    }
    offline(&root, &create, false);
    let restored = restore(TARGET, &digest, true);
    assert_eq!(restored["action"], "backup_restored");
    assert_eq!(restored["activated"], false);
    assert_eq!(restored["manifest_sha256"], created["manifest_sha256"]);
    restore(TARGET, &digest, false);
    assert_eq!(fs::read_dir(&target).unwrap().count(), 2);
    assert!(images(&target) == transferable && images(&source) == before);
    assert_eq!(
        offline(&root, &["diagnose", "data", "--data-dir", TARGET], true),
        report
    );
    assert_eq!(read(TARGET, &profile)["key_locked"], true);
    assert_eq!(read(TARGET, &["llm", "status"])["configured"], false);
    assert_eq!(read(TARGET, &export), evidence);
    read(TARGET, &["paper", "export", id, "restored.txt"]);
    assert_eq!(
        fs::read(root.join("restored.txt")).unwrap(),
        ORIGINAL.as_bytes()
    );
    assert!(
        images(&backup) == transferable
            && fs::read(backup.join("manifest.json")).unwrap() == receipt
    );
    assert_eq!(read(SOURCE, &profile)["key_locked"], false);
    assert!(!root.join("data").exists());
}
