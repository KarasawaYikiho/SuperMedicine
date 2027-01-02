//! Exercise actual errors in the workbench and the modal reader.
use super::{Page, Result};

const HIT: &str = "e && (() => {
    const r = e.getBoundingClientRect();
    return r.width >= 24 && r.height >= 24 &&
        e.contains(document.elementFromPoint(r.x+r.width/2, r.y+r.height/2));
})()";

fn details(page: &mut Page, scope: &str, text: &str) -> Result<()> {
    let notice = format!("{scope} .toast:last-child[role=alert]");
    let preview = format!("{notice} .toast-text");
    let close = format!("{notice} .toast-close");
    page.until(&preview, HIT)?;
    page.until(&close, HIT)?;
    page.until("html", "e.scrollWidth <= innerWidth")?;
    page.focus(&preview)?;
    page.key("Enter", 0)?;
    page.text(".app-dialog[open] .app-dialog-body", text)?;
    page.key("Escape", 0)?;
    page.until(&preview, "e === document.activeElement")?;
    page.key("Tab", 0)?;
    page.until(
        &close,
        "e === document.activeElement && e.ariaLabel === '关闭通知'",
    )?;
    page.key("Enter", 0)?;
    page.until(scope, &format!("!e.textContent.includes('{}')", text))?;
    Ok(())
}

pub(super) fn workspace(page: &mut Page) -> Result<()> {
    page.mobile_viewport(Some((320, 450)))?;
    page.until("#send-btn", HIT)?;
    page.until("#chat-input", HIT)?;
    details(page, "#toast-container", "请填写 1 到 4000 字的问题。")?;
    page.value("#chat-input", &"改".repeat(4001))?;
    page.mobile_viewport(None)
}

pub(super) fn reader(page: &mut Page) -> Result<()> {
    page.mobile_viewport(Some((320, 360)))?;
    page.select_reader_space()?;
    page.click("#reader-save-bookmark")?;
    page.click("#reader-chat-tab")?;
    page.until("#reader-send", HIT)?;
    page.until("#reader-question", HIT)?;
    details(
        page,
        "#paper-reader .notice-slot",
        "请选择 1 至 4,000 个字。",
    )?;
    page.until("#paper-reader", "e.open")?;
    page.value("#reader-question", "")?;
    page.mobile_viewport(None)?;
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: narrow chat and reader notices, details and keyboard dismissal"
    );
    Ok(())
}
