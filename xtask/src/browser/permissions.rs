//! A local CLI issues the one-time grant. The browser cannot enumerate or
//! read host files. None of the command output is printed, even on failure.
use super::{cdp::Page, isolated};
use crate::Result;
use serde_json::Value;
use std::{fs, path::Path, process::Stdio};

pub(super) fn check(page: &mut Page, app: &Path, dir: &Path) -> Result<()> {
    let external = dir.join("external-review");
    fs::create_dir(&external)?;
    #[cfg(unix)]
    let external = external.canonicalize()?;
    let file = external.join("demo.txt");
    fs::write(&file, b"hello")?;
    let name = external.to_str().ok_or("Test path requires UTF-8")?;
    let path = file.to_str().ok_or("Test path requires UTF-8")?;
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
            .arg("permission")
            .args(args)
            .stdin(Stdio::null())
            .output()?;
        if !out.status.success() {
            return Err("Permission CLI failed".into());
        }
        Ok(serde_json::from_slice(&out.stdout)?)
    };
    page.text("#status-text", "已连接")?;
    page.click("[data-tab=settings]")?;
    page.click("[data-settings=permissions]")?;
    page.text("#permission-mode-info", "沙盒模式")?;
    page.fill("#permission-mode", "full")?;
    page.click("#btn-permission-mode")?;
    page.click(".app-dialog .btn-secondary")?;
    page.value("#permission-mode", "sandbox")?;
    page.fill("#permission-mode", "conservative")?;
    page.click("#btn-permission-mode")?;
    page.text("#permission-mode-info", "保守模式")?;
    page.fill("#permission-path", path)?;
    page.click("#btn-permission-check")?;
    page.text("#permission-decision", "需要授权")?;
    let ticket = cli(&["authorize", name, "--prepare"])?;
    let code = ticket["code"].as_str().ok_or("Missing local approval")?;
    page.click("#permission-add > summary")?;
    page.fill("#permission-directory", name)?;
    page.fill("#permission-code", code)?;
    page.click("#btn-permission-add")?;
    page.click(".app-dialog .btn-danger")?;
    page.text("#permission-count", "已授权 1 个目录")?;
    page.value("#permission-code", "")?;
    page.count("#permission-list [data-action=revoke-root]", 0)?;
    page.click("#btn-permission-check")?;
    page.text("#permission-decision", "策略允许")?;
    if cli(&["inspect", path])?["size_bytes"] != 5 {
        return Err("Metadata reader did not honor the approved root".into());
    }
    page.click("#permission-roots > summary")?;
    page.text("#permission-list", "external-review")?;
    page.click("[data-action=revoke-root]")?;
    page.click(".app-dialog .btn-danger")?;
    page.text("#permission-count", "已授权 0 个目录")?;
    page.text("#permission-list", "尚未授权")?;
    if cli(&["check", path])?["status"] != "prompt_required" {
        return Err("The revoked grant survived in the CLI".into());
    }
    page.fill("#permission-mode", "sandbox")?;
    page.click("#btn-permission-mode")?;
    page.text("#permission-mode-info", "沙盒模式")?;
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: path preview, local one-time grant, metadata and revocation"
    );
    Ok(())
}
