//! A redirected command must fail before reading settings or opening a store.
#[path = "support/cli.rs"]
mod support;
use support::{cli, sandbox};

#[test]
fn redirected_tui_leaves_the_data_directory_untouched_and_supports_dry_run() {
    let (_tmp, root) = sandbox();
    let denied = cli(&root, &["tui"])
        .env("SM_CONFIG", root.join("not-read.yaml"))
        .output()
        .unwrap();
    assert!(!denied.status.success() && denied.stdout.is_empty());
    let message = String::from_utf8(denied.stderr).unwrap();
    assert!(
        message.starts_with("[ERROR]CLI_COMMAND_FAILED:") && message.contains("请从交互终端启动")
    );
    assert!(!root.join("data").exists());
    let probe = cli(&root, &["tui", "--dry-run"]).output().unwrap();
    assert!(probe.status.success() && probe.stderr.is_empty());
    let status: serde_json::Value = serde_json::from_slice(&probe.stdout).unwrap();
    assert_eq!(status["runtime"], "ratatui");
    assert_eq!(status["status"]["workspace_count"], 0);
    assert!(root.join("data/library.sqlite3").is_file());
}
