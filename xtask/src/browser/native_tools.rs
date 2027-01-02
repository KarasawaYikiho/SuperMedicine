//! Exercise the same native installation from two clients. A change between
//! preview and confirmation must invalidate the approval and preserve input.
use super::{cdp::Page, cli};
use crate::Result;
use std::path::Path;

const ID: &str = "stats.descriptive";
const SET: &str =
    "#tool-tbody [data-language=rust][data-id='stats.descriptive'][data-action=detail]";
const RUN: &str =
    "#tool-tbody [data-language=rust][data-id='stats.descriptive'][data-action=prepare]";
const OK: &str = ".app-dialog .btn-primary";
const PARAMS: &str = r#"{"data":[7,11,15]}"#;

fn mode(page: &mut Page, from: &str, to: &str, label: &str) -> Result<()> {
    page.click(SET)?;
    page.value("#native-tool-mode", from)?;
    page.text(".app-dialog", "示例参数")?;
    page.click(".tool-history summary")?;
    page.text(".tool-history", "添加")?;
    page.fill("#native-tool-mode", to)?;
    page.click(OK)?;
    page.count(".app-dialog", 0)?;
    page.until(
        SET,
        &format!("e?.closest('tr').cells[3].textContent==='{label}'"),
    )
}

pub(super) fn check(page: &mut Page, app: &Path, dir: &Path, ws: &str) -> Result<()> {
    let start = page.native_runs;
    page.click("#btn-add-tool")?;
    page.fill("#tool-filter", ID)?;
    page.click("#tool-scan-list input[value='rust/stats.descriptive']")?;
    page.click("#btn-add-scanned-tools")?;
    page.text(RUN, "检查并计算")?;
    mode(page, "enabled", "preview", "仅预检")?;
    page.text(RUN, "预检参数")?;
    page.click(RUN)?;
    page.fill(".app-dialog textarea", PARAMS)?;
    page.click(OK)?;
    page.text(".app-dialog", "仅预检")?;
    page.until("#tool-drafts", "e.hidden")?;
    page.count(OK, 0)?;
    page.count(".app-dialog textarea[readonly]", 1)?;
    page.key("Escape", 0)?;
    page.count(".app-dialog", 0)?;
    mode(page, "preview", "disabled", "已停用")?;
    page.until(RUN, "e?.disabled")?;
    mode(page, "disabled", "enabled", "已启用")?;
    page.click(RUN)?;
    page.fill(".app-dialog textarea", PARAMS)?;
    page.click(OK)?;
    page.text(OK, "确认计算")?;
    let old = cli(app, dir, "tool", &["--workspace", ws, "state", ID])?;
    let revision = old["revision"].as_str().ok_or("Missing native revision")?;
    let toggle = |revision: &str, preview: &str| {
        cli(
            app,
            dir,
            "tool",
            &[
                "--workspace",
                ws,
                "configure",
                ID,
                "--expected-revision",
                revision,
                "--enabled",
                "true",
                "--preview-only",
                preview,
            ],
        )
    };
    let changed = toggle(revision, "true")?;
    page.click(OK)?;
    page.text(".app-dialog", "工具状态已更改")?;
    page.value(".app-dialog textarea[readonly]", PARAMS)?;
    page.count(OK, 0)?;
    page.key("Escape", 0)?;
    page.count(".app-dialog", 0)?;
    page.text(RUN, "预检参数")?;
    let active = toggle(
        changed["revision"]
            .as_str()
            .ok_or("Missing preview revision")?,
        "false",
    )?;
    page.click("#btn-refresh-tools")?;
    page.text(RUN, "检查并计算")?;
    page.click(RUN)?;
    page.text(".app-dialog", "核对上次的工具草稿")?;
    page.text(".app-dialog", revision)?;
    page.text(
        ".app-dialog",
        active["revision"]
            .as_str()
            .ok_or("Missing current revision")?,
    )?;
    page.click(OK)?;
    page.value(".app-dialog textarea:not([readonly])", PARAMS)?;
    page.click(OK)?;
    page.text(OK, "确认计算")?;
    if page.native_runs != start {
        return Err("A preview or a stale confirmation ran a native tool".into());
    }
    page.click(OK)?;
    page.text(".app-dialog", "计算结果")?;
    page.text(".app-dialog", "均值　11")?;
    page.until("#tool-drafts", "e.hidden")?;
    page.key("Escape", 0)?;
    page.count(".app-dialog", 0)?;
    let history = cli(
        app,
        dir,
        "tool",
        &["--workspace", ws, "history", "--id", ID, "--limit", "8"],
    )?;
    if page.native_runs != start + 1
        || history["events"].as_array().map(Vec::len) != Some(6)
        || history["events"][0]["revision"] != active["revision"]
        || history.to_string().contains("7,11,15")
    {
        return Err("Native execution count or configuration history did not match".into());
    }
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: native modes, history, stale confirmations, restored inputs and calculation"
    );
    failed_review(page)
}

fn failed_review(page: &mut Page) -> Result<()> {
    const RUN_REVIEW: &str = "#tool-tbody [data-id='standard.prisma'][data-action=prepare]";
    const UNLINKED: &str = r#"{"text":"Mortality was 3.2%."}"#;
    let start = page.native_runs;
    page.click("#btn-add-tool")?;
    page.fill("#tool-filter", "standard.prisma")?;
    page.click("#tool-scan-list input[value='rust/standard.prisma']")?;
    page.click("#btn-add-scanned-tools")?;
    page.click(RUN_REVIEW)?;
    page.fill(".app-dialog textarea", UNLINKED)?;
    page.click(OK)?;
    page.text(OK, "确认计算")?;
    page.click(OK)?;
    page.text(".app-dialog", "质量检查未通过")?;
    page.text(".app-dialog", "未通过的论断　1")?;
    page.count(OK, 0)?;
    page.key("Escape", 0)?;
    page.count(".app-dialog", 0)?;
    page.text("#tool-draft-count", "工具草稿 · 1")?;
    page.click(RUN_REVIEW)?;
    page.text(".app-dialog", "核对上次的工具草稿")?;
    page.click(OK)?;
    page.value(".app-dialog textarea:not([readonly])", UNLINKED)?;
    page.fill(".app-dialog textarea", r#"{"text":"Review methods."}"#)?;
    page.click(OK)?;
    page.text(OK, "确认计算")?;
    page.click(OK)?;
    page.text(".app-dialog", "计算结果")?;
    page.until("#tool-drafts", "e.hidden")?;
    page.key("Escape", 0)?;
    page.count(".app-dialog", 0)?;
    if page.native_runs != start + 2 {
        return Err("Draft review repeated a calculation".into());
    }
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: failed quality review retains editable parameters until a successful calculation"
    );
    Ok(())
}
