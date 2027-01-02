//! Use the installed CLI protocol to mutate an inert fixture. Chrome only
//! reads its metadata and prepares parameters. No interpreter is invoked.
use super::{cdp::Page, cli, scenario};
use crate::Result;
use serde_json::Value;
use std::{fs, path::Path};

const WS: &str = "tools-review";
const EDIT: &str = "#tool-tbody [data-language=python][data-id=chart][data-action=prepare]";
const SHOW: &str = "#tool-tbody [data-language=python][data-id=chart][data-action=detail]";
const PARAMS: &str =
    r#"{ "label": "reviewed", "low": 90.33333333333331, "high": 90.33333333333333 }"#;
const CSV: &str = "group,value\nalpha,7";
const FIELDS: [&str; 3] = [
    ".app-dialog label:nth-last-child(3) textarea",
    ".app-dialog label:nth-last-child(2) textarea",
    ".app-dialog label:last-child textarea",
];

fn pin<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v[key]
        .as_str()
        .filter(|v| v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| "Missing external tool identity".into())
}

fn close(page: &mut Page) -> Result<()> {
    page.click(".app-dialog .btn-secondary")?;
    page.count(".app-dialog", 0)
}

fn stale(page: &mut Page, draft: Option<&Value>) -> Result<()> {
    page.text(".app-dialog", "工具状态已更改")?;
    page.until(
        ".app-dialog",
        "!e.textContent.includes('预检通过') && !e.querySelector('textarea:not([readonly]),.btn-primary')",
    )?;
    if let Some(previous) = draft {
        page.text(".app-dialog", pin(previous, "revision")?)?;
        page.text(".app-dialog", "草稿已保留")?;
        page.count(".app-dialog textarea[readonly]", 3)?;
        page.value(".app-dialog textarea[readonly]", PARAMS)?;
    }
    close(page)
}

fn recover(page: &mut Page, old: &Value, new: &Value) -> Result<()> {
    page.click(EDIT)?;
    page.text(".app-dialog", "核对上次的工具草稿")?;
    for receipt in [old, new] {
        page.text(".app-dialog", pin(receipt, "revision")?)?;
    }
    page.count(".app-dialog textarea[readonly]", 3)?;
    page.click(".app-dialog .btn-primary")?;
    page.count(".app-dialog textarea:not([readonly])", 3)?;
    for (selector, expected) in FIELDS.into_iter().zip([PARAMS, CSV, "json"]) {
        page.value(selector, expected)?;
    }
    Ok(())
}

fn current(page: &mut Page, receipt: &Value) -> Result<()> {
    let enabled = receipt["enabled"].as_bool().ok_or("Missing tool state")?;
    let revision = pin(receipt, "revision")?;
    page.until(
        EDIT,
        &format!(
            "e && e.dataset.revision==='{revision}' && e.disabled==={} ",
            !enabled
        ),
    )?;
    page.text(
        "#tool-tbody",
        if enabled {
            "已启用 · 仅预检"
        } else {
            "已停用"
        },
    )?;
    page.count("#tool-tbody button", 2)?;
    page.click(SHOW)?;
    page.text(".app-dialog", revision)?;
    page.text(".app-dialog", pin(receipt, "digest")?)?;
    page.text(".app-dialog", if enabled { "已启用" } else { "已停用" })?;
    page.until(
        ".app-dialog",
        "!e.textContent.includes('private-marker') && !e.querySelector('.btn-primary')",
    )?;
    close(page)
}

fn pending_inputs(page: &mut Page) -> Result<()> {
    const RESUME: &str = "#tool-draft-list [data-action=resume]";
    const VIEW: &str = "#tool-draft-list [data-action=inspect]";
    const PARTIAL: &str = r#"{"label":"draft""#;
    let before = page.external_preflights;
    page.until("#tool-drafts", "e.hidden")?;
    page.click(EDIT)?;
    for (selector, value) in FIELDS.into_iter().zip([PARTIAL, CSV, "json"]) {
        page.fill(selector, value)?;
    }
    page.click(".app-dialog .btn-primary")?;
    page.text(".app-dialog [role=alert]", "JSON")?;
    close(page)?;
    page.text("#tool-draft-count", "工具草稿 · 1")?;
    page.key("q", 2)?;
    page.text(".app-dialog", "未保存")?;
    page.key("Escape", 0)?;
    page.count(".app-dialog", 0)?;
    scenario::create(page, "other-tools", "其他工具工作区")?;
    page.click("[data-tab=tools]")?;
    page.until("#tool-drafts", "e.hidden")?;
    page.count(RESUME, 0)?;
    page.fill("#tool-ws-select", WS)?;
    page.until(EDIT, "e && !e.disabled")?;
    page.click("#tool-draft-count")?;
    page.click(RESUME)?;
    page.text(".app-dialog", "核对上次的工具草稿")?;
    close(page)?;
    page.click(RESUME)?;
    page.click(".app-dialog .btn-primary")?;
    for (selector, value) in FIELDS.into_iter().zip([PARTIAL, CSV, "json"]) {
        page.value(selector, value)?;
    }
    page.fill(FIELDS[0], PARAMS)?;
    page.key("Escape", 0)?;
    page.count(".app-dialog", 0)?;
    page.click(VIEW)?;
    page.value(".app-dialog textarea[readonly]", PARAMS)?;
    page.count(".app-dialog textarea[readonly]", 3)?;
    close(page)?;
    page.click(VIEW)?;
    page.click(".app-dialog .btn-danger")?;
    page.until("#tool-drafts", "e.hidden")?;
    page.until("#btn-refresh-tools", "e===document.activeElement")?;
    // Restoring the example by hand should also clear the parked edit.
    page.click(EDIT)?;
    page.fill(FIELDS[1], CSV)?;
    close(page)?;
    page.text("#tool-draft-count", "工具草稿 · 1")?;
    page.click("#tool-draft-count")?;
    page.click(RESUME)?;
    page.click(".app-dialog .btn-primary")?;
    page.value(FIELDS[1], CSV)?;
    page.fill(FIELDS[1], "")?;
    close(page)?;
    page.until("#tool-drafts", "e.hidden")?;
    if page.external_preflights != before {
        return Err("Draft recovery sent tool inputs without explicit preflight".into());
    }
    scenario::open_workspace_list(page)?;
    page.click("[data-action=delete-project][data-id=other-tools]")?;
    page.click(".app-dialog .btn-danger")?;
    page.text("#project-count", "1")?;
    page.click("[data-tab=tools]")?;
    page.fill("#tool-ws-select", WS)?;
    page.until(EDIT, "e && !e.disabled")?;
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: unfinished tool inputs, workspace isolation, explicit recovery and discard"
    );
    Ok(())
}

pub(super) fn check(page: &mut Page, app: &Path, dir: &Path) -> Result<()> {
    scenario::create(page, WS, "工具预检")?;
    let folder = dir.join("reviewed-tool");
    fs::create_dir(&folder)?;
    let source = folder.to_str().ok_or("Fixture needs a UTF-8 path")?;
    fs::write(
        folder.join("tool.yaml"),
        "id: chart
name: Synthetic chart
language: python
description: Inert fixture
entrypoint: runner.py
version: '1.0'
dependencies: []
inputs:
  - {name: label, type: string}
  - {name: low, type: number}
  - {name: high, type: number}
  - {name: input, type: 'path:csv_or_tsv', required: false}
outputs:
  - {name: output, type: 'path:json', required: false}
",
    )?;
    fs::write(folder.join("runner.py"), "# private-marker only\n")?;
    let external = |args: &[&str]| {
        let mut command = vec!["--workspace", WS];
        command.extend_from_slice(args);
        cli(app, dir, "external", &command)
    };
    let toggle = |action: &str, state: &Value| -> Result<Value> {
        external(&[
            action,
            "python",
            "chart",
            "--digest",
            pin(state, "digest")?,
            "--revision",
            pin(state, "revision")?,
        ])
    };
    let checked = external(&["inspect", source])?;
    let first = external(&["import", source, "--digest", pin(&checked, "digest")?])?;
    let baseline = page.external_preflights;
    page.click("[data-tab=tools]")?;
    current(page, &first)?;
    // A cached enabled button must not be enough to open a stale editor.
    let disabled = toggle("disable", &first)?;
    page.click(EDIT)?;
    stale(page, None)?;
    current(page, &disabled)?;
    let enabled = toggle("enable", &disabled)?;
    page.click("#btn-refresh-tools")?;
    current(page, &enabled)?;
    page.click(EDIT)?;
    page.text(".app-dialog", pin(&enabled, "revision")?)?;
    for (selector, value) in FIELDS.into_iter().zip([PARAMS, CSV, "json"]) {
        page.fill(selector, value)?;
    }
    // Replacement during editing must not submit data to the new version.
    fs::write(folder.join("runner.py"), "# private-marker replacement\n")?;
    let next = external(&["inspect", source])?;
    let replacement = external(&[
        "replace",
        "python",
        "chart",
        source,
        "--digest",
        pin(&next, "digest")?,
        "--expected-digest",
        pin(&enabled, "digest")?,
        "--revision",
        pin(&enabled, "revision")?,
    ])?;
    page.click(".app-dialog .btn-primary")?;
    stale(page, Some(&enabled))?;
    current(page, &replacement)?;
    if page.external_preflights != baseline {
        return Err("An obsolete edit reached preflight".into());
    }
    // The browser's last GET has already succeeded. Intercept the POST before
    // the server can load its installation. Only the server can reject this.
    page.click("#btn-refresh-tools")?;
    recover(page, &enabled, &replacement)?;
    page.hold_external_preflight(WS, "Request")?;
    let off = toggle("disable", &replacement)?;
    let active = toggle("enable", &off)?;
    if active["digest"] != replacement["digest"] || active["revision"] == replacement["revision"] {
        return Err("A new activation must invalidate the old snapshot".into());
    }
    page.release_intercept()?;
    stale(page, Some(&replacement))?;
    current(page, &active)?;
    // A valid, already-issued reply must also expire before it is displayed.
    recover(page, &replacement, &active)?;
    page.hold_external_preflight(WS, "Response")?;
    let off = toggle("disable", &active)?;
    let latest = toggle("enable", &off)?;
    page.release_intercept()?;
    stale(page, Some(&active))?;
    current(page, &latest)?;
    recover(page, &active, &latest)?;
    page.click(".app-dialog .btn-primary")?;
    page.text(".app-dialog", "预检通过")?;
    page.text(".app-dialog", pin(&latest, "revision")?)?;
    page.text(".app-dialog", "未启动脚本")?;
    // The native server and WASM are built separately. Check the resulting
    // argument strings, not just the original JSON retained in the draft.
    page.text(".app-dialog", "90.33333333333331")?;
    page.text(".app-dialog", "90.33333333333333")?;
    page.until(
        ".app-dialog",
        "!e.textContent.includes('approval') && !e.querySelector('.btn-primary')",
    )?;
    close(page)?;
    page.click(EDIT)?;
    page.count(".app-dialog textarea:not([readonly])", 3)?;
    page.value(FIELDS[0], "{}")?;
    page.value(FIELDS[1], "")?;
    close(page)?;
    if page.external_preflights != baseline + 3 {
        return Err("Unexpected number of external preflights".into());
    }
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: CLI changes, pinned preflight requests, late replies and explicit draft recovery"
    );
    pending_inputs(page)?;
    super::native_tools::check(page, app, dir, WS)?;
    // A deleted workspace must also retire its unsubmitted inputs.
    page.click(EDIT)?;
    page.fill(FIELDS[1], CSV)?;
    close(page)?;
    page.text("#tool-draft-count", "工具草稿 · 1")?;
    scenario::open_workspace_list(page)?;
    page.click("[data-action=delete-project][data-id=tools-review]")?;
    page.click(".app-dialog .btn-danger")?;
    page.text("#project-count", "0")?;
    scenario::create(page, WS, "新工具工作区")?;
    page.click("[data-tab=tools]")?;
    page.until("#tool-drafts", "e.hidden")?;
    page.count("#tool-draft-list button", 0)?;
    page.key("q", 2)?;
    page.until(".app-dialog", "e && !e.textContent.includes('未保存')")?;
    page.key("Escape", 0)?;
    page.count(".app-dialog", 0)?;
    scenario::open_workspace_list(page)?;
    page.click("[data-action=delete-project][data-id=tools-review]")?;
    page.click(".app-dialog .btn-danger")?;
    page.text("#project-count", "0")?;
    Ok(())
}
