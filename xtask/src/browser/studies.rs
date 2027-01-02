//! Exercise the visible form controls and inspect only files downloaded into
//! this scenario's disposable folder. No direct database or API shortcuts.
use super::{POLL, WAIT, cdp::Page};
use crate::Result;
use serde_json::Value;
use std::{fs, path::Path, thread, time::Instant};

const LIST: &str = "#record-session-list";
const ACCEPT: &str = ".app-dialog[open] .btn-primary";
const DRAFT_TITLE: &str = "周会待办清单";
const UPDATED: &str = "核对文字与附件，补充会议地点。";

fn downloaded(dir: &Path, revision: u32) -> Result<Value> {
    let suffix = format!("-r{revision}.json");
    let until = Instant::now() + WAIT;
    loop {
        for item in fs::read_dir(dir)? {
            let item = item?;
            let name = item.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("session-")
                && name.ends_with(&suffix)
                && item.file_type()?.is_file()
            {
                let bytes = fs::read(item.path())?;
                let payload: Value = serde_json::from_slice(&bytes)?;
                let id = payload["session_file"]
                    .as_str()
                    .ok_or("Missing session key")?;
                if name != format!("session-{id}{suffix}") || payload["revision"] != revision {
                    return Err("The selected revision and exported snapshot differ".into());
                }
                return Ok(payload);
            }
        }
        if Instant::now() >= until {
            return Err(format!("Missing session download {suffix}").into());
        }
        thread::sleep(POLL);
    }
}
fn decision(page: &mut Page, action: &str, notes: &str) -> Result<()> {
    page.click(&format!("button[data-study={action}]"))?;
    page.fill(".app-dialog[open] textarea[maxlength='120']", "复核员 A")?;
    page.fill(".app-dialog[open] textarea[maxlength='2000']", notes)?;
    page.click(ACCEPT)
}
fn submit(page: &mut Page, revision: u32) -> Result<()> {
    page.click("button[data-study=review]")?;
    page.text(".app-dialog[open]", "关联文献")?;
    page.click(ACCEPT)?;
    page.text(LIST, &format!("待复核 · 修订 {revision}"))?;
    page.count("button[data-study=draft]", 0)
}
pub(super) fn empty(page: &mut Page) -> Result<()> {
    page.text(LIST, "暂无会话")?;
    page.count("#record-session-list [data-session]", 0)
}
pub(super) fn check(page: &mut Page, downloads: &Path) -> Result<()> {
    page.click("[data-tab=experiments]")?;
    page.text("#record-state", "已保存 · 修订 2")?;
    page.click("#record-sessions > summary")?;
    empty(page)?;
    page.click("button[data-study=start]")?;
    page.text(".app-dialog[open]", "已保存记录 · 修订 2")?;
    page.click(ACCEPT)?;
    page.text(LIST, "草稿 · 修订 1")?;
    page.click("button[data-study=draft]")?;
    page.fill(".app-dialog[open] textarea[maxlength='160']", DRAFT_TITLE)?;
    page.fill(
        ".app-dialog[open] textarea[maxlength='8000']",
        "准备会议纪要。",
    )?;
    page.count(".record-papers input", 2)?;
    page.click(".record-papers input")?;
    page.click(ACCEPT)?;
    page.text(LIST, "草稿 · 修订 2")?;
    page.text(LIST, DRAFT_TITLE)?;
    submit(page, 3)?;
    decision(page, "return", "请补充地点。")?;
    page.text(LIST, "草稿 · 修订 4")?;
    page.click("button[data-study=draft]")?;
    page.count(".record-papers input:checked", 1)?;
    page.fill(".app-dialog[open] textarea[maxlength='8000']", UPDATED)?;
    page.click(ACCEPT)?;
    page.text(LIST, "草稿 · 修订 5")?;
    submit(page, 6)?;
    decision(page, "archive", "核对完成。")?;
    page.text(LIST, "已归档 · 修订 7")?;
    for action in ["draft", "review", "return", "archive"] {
        page.count(&format!("button[data-study={action}]"), 0)?;
    }
    page.click("button[data-study=history]")?;
    page.fill(".app-dialog[open] textarea", "1")?;
    page.click(ACCEPT)?;
    page.text(".app-dialog[open]", "演示记录")?;
    page.click(ACCEPT)?;
    let old = downloaded(downloads, 1)?;
    page.click("button[data-study=export]")?;
    let archived = downloaded(downloads, 7)?;
    if old["session_file"] != archived["session_file"]
        || old["origin"]["revision"] != 2
        || old["data"]["fields"]["results"] != "合成数据均值 4"
        || old["phase"] != "draft"
        || !old["archive_id"].is_null()
        || old["papers"] != serde_json::json!([])
        || archived["phase"] != "archived"
        || archived["data"]["fields"]["results"] != UPDATED
        || archived["data"]["fields"]["review"] != "核对完成。"
        || archived["papers"].as_array().map(Vec::len) != Some(1)
    {
        return Err(
            "Reviewed record or immutable session history differs from the visible form".into(),
        );
    }
    let source = old["origin"]["id"]
        .as_str()
        .ok_or("Missing source record")?;
    let copy = archived["archive_id"]
        .as_str()
        .ok_or("Missing archived record")?;
    if source == copy {
        return Err("Archiving replaced the source record".into());
    }
    page.click("#record-saved")?;
    page.text("#record-choices", DRAFT_TITLE)?;
    page.click(&format!("#record-choices [data-key='{copy}']"))?;
    page.value("#record-results", UPDATED)?;
    page.click(&format!("#record-choices [data-key='{source}']"))?;
    page.value("#record-results", "合成数据均值 4")?;
    page.click("button[data-study=config]")?;
    page.fill(".app-dialog[open] textarea", "meeting-notes")?;
    page.fill(
        ".app-dialog[open] label:nth-of-type(2) textarea",
        "会议清单",
    )?;
    page.click(ACCEPT)?;
    page.text(LIST, "命名表单 · meeting-notes · v1")?;
    page.click("button[data-study=use]")?;
    page.text(".app-dialog[open]", "会议清单")?;
    page.click(ACCEPT)?;
    page.text(LIST, "草稿 · 修订 1")?;
    page.count("button[data-study=show]", 2)?;
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: record copy, paper links, review, return, archive, snapshot export and named forms"
    );
    Ok(())
}
