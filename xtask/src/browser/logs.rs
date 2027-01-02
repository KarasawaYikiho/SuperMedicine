//! Exercise logical log selectors from both the CLI and the Web UI. The
//! temporary service and the CLI operate on the same disposable database.
use super::{cdp::Page, isolated};
use crate::Result;
use serde_json::Value;
use std::{fs, path::Path, process::Stdio};

pub(super) fn check(page: &mut Page, app: &Path, dir: &Path) -> Result<()> {
    let cli = |args: &[&str]| -> Result<Value> {
        let mut command = isolated(app, dir);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        let out = command
            .current_dir(dir)
            .env("SM_DATA_DIR", dir.join("data"))
            .arg("log")
            .args(args)
            .stdin(Stdio::null())
            .output()?;
        if !out.status.success() {
            return Err("Log CLI failed".into());
        }
        Ok(serde_json::from_slice(&out.stdout)?)
    };
    cli(&["write", "other-session-only", "--session-id", "other"])?;
    page.click("[data-tab=logs]")?;
    page.text("#log-content", "other-session-only")?;
    page.click("#btn-write-log")?;
    page.fill("#log-session", "demo-log")?;
    page.fill("#log-write-level", "WARN")?;
    page.fill("#log-message", "Cookie: synthetic-private-marker")?;
    page.click("#btn-save-log")?;
    page.value("#log-message", "")?;
    page.value("#log-select", "session-demo-log.json")?;
    page.text("#log-content", "[WARN]LOG_MANUAL_ENTRY: 已省略")?;
    page.until("#log-content","!e.textContent.includes('synthetic-private-marker') && !e.textContent.includes('other-session-only')")?;
    let file = "session-demo-log.json";
    let list = cli(&["list", "--source", "web"])?;
    let loc = cli(&["location", "--session-id", "demo-log"])?;
    let view = cli(&["show", "--file", file, "--json"])?;
    let one = cli(&[
        "follow",
        "--session-id",
        "demo-log",
        "--json",
        "--iterations",
        "2",
        "--interval",
        "0.05",
        "--no-clear",
    ])?;
    if list[0]["file"] != file
        || loc["file"] != file
        || loc["logical"] != true
        || one != view["entries"][0]
        || one["source"] != "web"
        || one.to_string().contains("synthetic-private-marker")
    {
        return Err("Web log did not round-trip through the CLI".into());
    }
    page.fill("#log-level", "INFO")?;
    page.fill("#log-source", "cli")?;
    page.fill("#log-event", "LOG_MANUAL_ENTRY")?;
    page.text("#log-content", "暂无匹配")?;
    page.click("#btn-follow-logs")?;
    page.text("#btn-follow-logs", "暂停跟随")?;
    cli(&[
        "write",
        "--message",
        "arrived-from-cli",
        "--session-id",
        "demo-log",
    ])?;
    page.text("#log-content", "arrived-from-cli")?;
    page.until(
        "#log-content",
        "!e.textContent.includes('WARN') && !e.textContent.includes('other-session-only')",
    )?;
    page.click("#btn-follow-logs")?;
    page.until(
        "#btn-follow-logs",
        "e.getAttribute('aria-pressed')==='false'",
    )?;
    let old = dir.join("sample.log");
    let text = "[WARN]REVIEW_SAVED: saved\t[2026-10-12 01:02:03.456] [CLI] [session.Review]\n";
    fs::write(&old, text)?;
    let args = ["migrate", "--file", "sample.log", "--confirm"];
    if cli(&args)?["imported"] != 1
        || cli(&args)?["duplicates"] != 1
        || fs::read_to_string(old)? != text
        || cli(&["follow", "--once", "--json", "--event", "REVIEW_SAVED"])?["origin"] != "legacy"
    {
        return Err("Legacy log import changed its source or duplicated a record".into());
    }
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: shared log sessions, redaction, filters, live follow and legacy import"
    );
    Ok(())
}
