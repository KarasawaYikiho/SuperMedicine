//! Exercise native input and navigation. Pause the HTTP response after the
//! server commit, so the workspace switch never depends on machine speed.
use super::{POLL, Process, WAIT, cdp::Page, scenario};
use crate::Result;
use std::{path::Path, thread, time::Instant};
mod notes;

fn cancel_quit(page: &mut Page) -> Result<()> {
    page.key("q", 2)?;
    page.text(".app-dialog", "未保存")?;
    page.key("Escape", 0)?;
    page.count(".app-dialog", 0)
}

pub(super) fn editor(page: &mut Page, app: &Path, dir: &Path) -> Result<()> {
    page.key("k", 2)?;
    page.until("#finder", "e?.open")?;
    page.key("Escape", 0)?;
    page.until("#finder", "e && !e.open")?;
    page.key("3", 2)?;
    page.text("#current-page", "工作区")?;
    page.click("#btn-add-workspace")?;
    page.fill("#ws-name", "未提交的工作区")?;
    cancel_quit(page)?;
    page.value("#ws-name", "未提交的工作区")?;
    page.fill("#ws-name", "")?;
    page.click("#btn-cancel-workspace")?;
    scenario::create(page, "draft-a", "笔记甲")?;
    scenario::create(page, "draft-b", "笔记乙")?;
    page.fill("#global-ws-select", "draft-a")?;
    page.key("5", 2)?;
    page.text("#current-page", "研究笔记")?;
    page.click("#btn-add-experience")?;
    page.fill("#exp-title", "跨区保存")?;
    page.fill("#exp-summary", "第一行")?;
    page.key("Enter", 0)?;
    page.insert("第二行")?;
    page.value("#exp-summary", "第一行\n第二行")?;
    page.fill("#exp-ws-select", "draft-b")?;
    page.value("#exp-title", "")?;
    cancel_quit(page)?;
    page.fill("#exp-ws-select", "draft-a")?;
    page.value("#exp-summary", "第一行\n第二行")?;
    page.focus("#exp-summary")?;
    page.hold_note_save("draft-a")?;
    page.until("#exp-scope", "e.disabled && e.value === 'workspace'")?;
    page.fill("#exp-summary", "第一行\n第二行\n继续编辑")?;
    page.fill("#exp-ws-select", "draft-b")?;
    page.until("#exp-scope", "!e.disabled")?;
    page.release_note()?;
    page.value("#exp-summary", "")?;
    page.text("#experience-tbody", "暂无笔记")?;
    // Assert cancellation with a parked, unsaved draft after releasing the
    // write. A cancelled navigation must not race installation of its interceptor.
    page.reject_reload()?;
    page.value("#exp-ws-select", "draft-b")?;
    page.fill("#exp-ws-select", "draft-a")?;
    page.value("#exp-summary", "第一行\n第二行\n继续编辑")?;
    page.until("#exp-scope", "e?.disabled")?;
    page.text("#exp-heading", "编辑笔记")?;
    page.focus("#exp-summary")?;
    page.key("s", 2)?;
    page.until("#experience-form", "e && !e.getClientRects().length")?;
    page.count("#experience-tbody [data-action=view-experience]", 1)?;
    page.click("[data-action=view-experience]")?;
    page.text(".app-dialog", "第一行\n第二行\n继续编辑")?;
    page.key("Escape", 0)?;
    page.count(".app-dialog", 0)?;
    page.key("q", 2)?;
    page.until(".app-dialog", "e && !e.textContent.includes('未保存')")?;
    page.key("Escape", 0)?;
    page.count(".app-dialog", 0)?;
    notes::conflict(page, app, dir)?;
    notes::excerpt(page, app, dir)?;
    scenario::open_workspace_list(page)?;
    for id in ["draft-a", "draft-b"] {
        let selector = format!("[data-action=delete-project][data-id={id}]");
        page.click(&selector)?;
        page.click(".app-dialog .btn-danger")?;
        page.count(&selector, 0)?;
    }
    page.text("#project-count", "0")?;
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: native reload cancellation, shortcuts, multiline notes and late save across workspaces"
    );
    Ok(())
}

pub(super) fn stop(page: &mut Page, server: &mut Process) -> Result<()> {
    page.click("#status-bar")?;
    page.click("#stop-service")?;
    page.text(".app-dialog", "断开所有标签页")?;
    page.key("Escape", 0)?;
    page.count(".app-dialog", 0)?;
    page.text("#status-text", "已连接")?;
    page.until("#stop-service", "e === document.activeElement")?;
    page.click("#stop-service")?;
    page.click(".app-dialog .btn-danger")?;
    page.text("#status-text", "已停止")?;
    let until = Instant::now() + WAIT;
    while Instant::now() < until {
        if let Some(exit) = server.0.try_wait()? {
            if !exit.success() {
                return Err("Temporary workbench exited with an error".into());
            }
            println!(
                "[INFO]BROWSER_SCENARIO_PASSED: cancellation followed by confirmed graceful shutdown"
            );
            return Ok(());
        }
        thread::sleep(POLL);
    }
    Err("Confirmed shutdown did not stop the temporary workbench".into())
}
