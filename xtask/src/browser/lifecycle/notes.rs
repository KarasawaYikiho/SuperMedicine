//! A separate CLI process edits the same temporary library as the browser.
use super::{Page, Path, Result};
use crate::browser::cli;
use serde_json::Value;

const WS: &str = "draft-a";

fn second_occurrence(page: &mut Page) -> Result<()> {
    page.until(
        "#reader-text mark",
        r#"e?.textContent === '统计结果' && e.previousSibling?.textContent === '🧭统计结果\n第二处：'"#,
    )
}

pub(super) fn excerpt(page: &mut Page, app: &Path, dir: &Path) -> Result<()> {
    let chats = page.chat_requests;
    let path = dir.join("repeated.txt");
    std::fs::write(&path, "🧭统计结果\n第二处：统计结果")?;
    page.fill("#exp-ws-select", "draft-b")?;
    page.click("[data-tab=papers]")?;
    page.click("#btn-add-paper")?;
    page.upload("#paper-file", &path)?;
    page.click("#btn-save-paper")?;
    page.text("#paper-import-status", "已导入")?;
    page.click(".reader-link")?;
    page.text("#reader-text", "第二处")?;
    page.click("#reader-search")?;
    page.fill("#reader-query", "统计结果")?;
    page.text("#reader-count", "1/2")?;
    page.click("#reader-find-next")?;
    page.text("#reader-count", "2/2")?;
    second_occurrence(page)?;
    page.select_text("#reader-text mark")?;
    page.click("#reader-note")?;
    page.text("#exp-excerpt", "统计结果")?;
    page.fill("#exp-title", "重复段落")?;
    page.click("#btn-suggest-experience")?;
    page.text(".app-dialog", "分析")?;
    page.click(".app-dialog .btn-primary")?;
    page.value("#exp-tags", "分析")?;
    page.click("#btn-save-experience")?;
    page.text("#experience-tbody", "重复段落")?;
    page.count("[data-action=source-experience]", 1)?;
    page.click("[data-action=edit-experience]")?;
    page.fill("#exp-title", "核对重复段落")?;
    page.click("#btn-save-experience")?;
    page.text("#experience-tbody", "核对重复段落")?;
    let notes = cli(app, dir, "experience", &["--workspace", "draft-b", "list"])?;
    let note_id = notes[0]["id"].as_str().ok_or("Missing linked note")?;
    page.hold_note_source("draft-b", note_id, 2)?;
    page.fill("#exp-ws-select", WS)?;
    page.release_intercept()?;
    page.text("#experience-tbody", "恢复草稿")?;
    page.until("#paper-reader", "!e.open")?;
    page.count("[data-action=source-experience]", 0)?;
    page.fill("#exp-ws-select", "draft-b")?;
    page.text("#experience-tbody", "核对重复段落")?;
    let lookups = page.source_lookups;
    let reads = page.paper_reads;
    page.click("[data-action=source-experience]")?;
    second_occurrence(page)?;
    if page.source_lookups != lookups + 1 || page.paper_reads != reads {
        return Err("A note jump must load its verified page in a single request".into());
    }
    page.click("#reader-note")?;
    page.text("#exp-excerpt", "统计结果")?;
    page.fill("#exp-title", "已删除原文的摘录")?;
    page.fill("#exp-summary", "保留批注")?;
    let papers = cli(app, dir, "paper", &["--workspace", "draft-b", "list"])?;
    let id = papers[0]["id"].as_str().ok_or("Missing repeated paper")?;
    cli(
        app,
        dir,
        "paper",
        &["--workspace", "draft-b", "delete", id, "--confirm", id],
    )?;
    page.save_removed_excerpt("draft-b")?;
    page.key("Escape", 0)?;
    page.count(".app-dialog", 0)?;
    page.text("#exp-excerpt", "统计结果")?;
    page.value("#exp-summary", "保留批注")?;
    page.save_removed_excerpt("draft-b")?;
    page.click(".app-dialog .btn-primary")?;
    page.until("#exp-source", "e.hidden")?;
    page.value("#exp-title", "已删除原文的摘录")?;
    page.until(
        "#exp-summary",
        r#"e.value.endsWith('统计结果\n\n批注\n保留批注')"#,
    )?;
    page.count("[data-action=source-experience]", 0)?;
    page.count("[data-action=view-experience]", 1)?;
    page.click("#btn-save-experience")?;
    page.count("[data-action=view-experience]", 2)?;
    page.count("[data-action=source-experience]", 0)?;
    if page.chat_requests != chats {
        return Err("Clipping or verifying a note must not submit a question".into());
    }
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: exact repeated excerpt, tags, source navigation and recovery after paper removal"
    );
    Ok(())
}

fn list(app: &Path, dir: &Path) -> Result<Vec<Value>> {
    let reply = cli(app, dir, "experience", &["--workspace", WS, "list"])?;
    Ok(serde_json::from_value(reply)?)
}

pub(super) fn conflict(page: &mut Page, app: &Path, dir: &Path) -> Result<()> {
    let original = list(app, dir)?;
    let [old] = original.as_slice() else {
        return Err("Expected exactly one private note before concurrent deletion".into());
    };
    if old["revision"] != 2 || old["summary"] != "第一行\n第二行\n继续编辑" {
        return Err("The parked note did not resume at the right revision".into());
    }
    let id = old["id"].as_str().ok_or("Missing original note ID")?;
    page.click("[data-action=edit-experience]")?;
    page.fill("#exp-title", "恢复草稿")?;
    page.fill("#exp-summary", "待复核")?;
    page.fill("#exp-tags", "阅读、核对")?;
    cli(
        app,
        dir,
        "experience",
        &[
            "--workspace",
            WS,
            "delete",
            id,
            "--confirm",
            id,
            "--revision",
            "2",
        ],
    )?;
    page.save_removed_note(WS, id)?;
    page.key("Escape", 0)?;
    page.count(".app-dialog", 0)?;
    page.until("#exp-scope", "e.disabled && e.value === 'workspace'")?;
    page.value("#exp-summary", "待复核")?;
    page.save_removed_note(WS, id)?;
    page.click(".app-dialog .btn-primary")?;
    page.text("#exp-heading", "添加笔记")?;
    page.until("#exp-scope", "!e.disabled && e.value === 'workspace'")?;
    page.value("#exp-title", "恢复草稿")?;
    page.value("#exp-summary", "待复核")?;
    page.value("#exp-tags", "阅读、核对")?;
    page.text("#experience-tbody", "暂无笔记")?;
    if !list(app, dir)?.is_empty() {
        return Err("Converting a conflict to a draft must not write a note".into());
    }

    // Reverting an edit is itself an edit. The pending receipt may advance
    // the revision but may not dismiss the editor, even with identical text.
    page.focus("#exp-summary")?;
    page.hold_note_save(WS)?;
    page.fill("#exp-summary", "再改一次")?;
    page.fill("#exp-summary", "待复核")?;
    page.release_note()?;
    page.text("#exp-heading", "编辑笔记")?;
    page.until("#exp-scope", "e.disabled")?;
    page.fill("#exp-summary", "已复核")?;
    page.fail_note_refresh(WS)?;
    page.until("#experience-form", "!e.getClientRects().length")?;
    page.click("[data-action=view-experience]")?;
    page.text(".app-dialog", "已复核")?;
    page.key("Escape", 0)?;
    page.count(".app-dialog", 0)?;
    page.click("#btn-refresh-experiences")?;
    page.until("#btn-refresh-experiences", "!e.disabled")?;
    page.count("[data-action=view-experience]", 1)?;
    page.click("[data-action=view-experience]")?;
    page.text(".app-dialog", "已复核")?;
    page.key("Escape", 0)?;
    page.count(".app-dialog", 0)?;
    let notes = list(app, dir)?;
    if notes.len() != 1
        || notes[0]["id"] == id
        || notes[0]["revision"] != 2
        || notes[0]["summary"] != "已复核"
        || notes[0]["scope"] != "workspace"
        || notes[0]["title"] != "恢复草稿"
        || notes[0]["tags"] != serde_json::json!(["核对", "阅读"])
    {
        return Err("Conflict recovery duplicated or changed the private note".into());
    }
    late_create(page, app, dir)?;
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: concurrent note deletion, explicit recovery, undo during save and failed refresh"
    );
    Ok(())
}

/// The POST has committed, but a manual refresh and a confirmed deletion
/// can both finish before the editor receives its original response.
fn late_create(page: &mut Page, app: &Path, dir: &Path) -> Result<()> {
    page.click("#btn-add-experience")?;
    page.fill("#exp-title", "迟到回执")?;
    page.fill("#exp-summary", "提交内容")?;
    page.focus("#exp-summary")?;
    page.hold_note_save(WS)?;
    page.fill("#exp-summary", "保留后续输入")?;
    page.fill("#exp-filter", "迟到回执")?;
    page.click("#btn-refresh-experiences")?;
    page.text("#experience-tbody", "迟到回执")?;
    page.click("[data-action=delete-experience]")?;
    page.click(".app-dialog .btn-danger")?;
    page.text("#experience-tbody", "没有匹配的笔记")?;
    page.until(
        "#experience-tbody",
        r#"(() => {
            e.smReappeared = false;
            e.smWatch = new MutationObserver(changes => {
                for (const change of changes) for (const node of change.addedNodes) {
                    if (node.querySelector?.('[data-action=view-experience]')) e.smReappeared = true;
                }
            });
            e.smWatch.observe(e, {childList:true});
            return true;
        })()"#,
    )?;
    page.release_note()?;
    page.until(
        "#experience-tbody",
        r#"(() => {
            e.smWatch.disconnect();
            delete e.smWatch;
            if (e.smReappeared) throw Error('A late receipt restored the deleted note');
            delete e.smReappeared;
            return true;
        })()"#,
    )?;
    page.value("#exp-summary", "保留后续输入")?;
    page.text("#exp-heading", "添加笔记")?;
    page.until("#exp-scope", "!e.disabled")?;
    page.click("#btn-cancel-experience")?;
    page.click(".app-dialog .btn-danger")?;
    page.fill("#exp-filter", "")?;
    page.count("[data-action=view-experience]", 1)?;
    if list(app, dir)?.len() != 1 {
        return Err("The original create was repeated after deletion".into());
    }
    Ok(())
}
