//! Exercise thread identity through native keyboard events and real model calls.
use super::cdp::Page;
use crate::Result;

pub(super) fn paper(page: &mut Page) -> Result<()> {
    page.click("#reader-new")?;
    page.value("#reader-question", "")?;
    page.until("#reader-editing", "e?.hidden")?;
    page.until("#reader-quoted", "e?.hidden")?;
    page.count("#reader-messages .reader-turn", 0)?;
    page.until("#reader-context .chat-latest", "e.hidden")?;
    page.fill("#reader-question", "另一条未发出的草稿")?;
    page.click("#reader-threads")?;
    page.count(".thread-row", 2)?;
    page.fill("#thread-search", "论文草稿")?;
    page.count(".thread-row", 1)?;
    page.text("#thread-list .thread-row:not(.active)", "第 1 页选文")?;
    page.key("Enter", 0)?;
    page.until("#thread-dialog", "!e.open")?;
    page.value("#reader-question", "论文草稿")?;
    page.text("#reader-excerpt", "quartzprobe")?;
    page.text("#reader-scope", "选文")?;
    page.until("#reader-editing", "e?.getClientRects().length")?;
    page.count("#reader-messages .reader-turn", 1)?;
    super::navigation::context_keys(page, "#reader-context", "#reader-send")?;
    Ok(())
}

pub(super) fn workspace(page: &mut Page, parent: &str) -> Result<()> {
    super::navigation::options_keys(page)?;
    page.fill("#chat-input", "保留原问题及分支")?;
    page.focus("#messages")?;
    page.key("Home", 0)?;
    page.until(
        "#messages",
        "e.scrollTop === 0 && e.scrollHeight > e.clientHeight",
    )?;
    page.click("#new-chat")?;
    page.count("#messages .chat-turn", 0)?;
    page.value("#chat-input", "")?;
    page.text("#chat-context .context-count", "0 / 1024")?;
    page.fill("#chat-input", "quartzprobe independent")?;
    page.click("#send-btn")?;
    page.count("#messages .chat-tools", 1)?;
    page.check_stream(6, false, None)?;
    page.fill("#chat-input", "/chats")?;
    page.key("Enter", 0)?;
    page.until("#thread-search", "e === document.activeElement")?;
    page.count("#thread-list .thread-row", 2)?;
    page.click("[data-thread='1'] [data-action=options]")?;
    page.click("[data-thread='1'] [data-action=rename]")?;
    page.fill(".app-dialog input", "日期复核 <img>")?;
    page.key("Enter", 0)?;
    page.text("#thread-list", "日期复核 <img>")?;
    page.count("#thread-list img", 0)?;
    page.click("[data-thread='1'] [data-action=options]")?;
    page.click("[data-thread='1'] [data-action=pin]")?;
    page.text("#thread-list .thread-row:first-child", "已置顶")?;
    page.mobile_viewport(Some((320, 450)))?;
    page.until(
        "#thread-dialog",
        "e.open && e.scrollWidth === e.clientWidth",
    )?;
    page.fill("#thread-search", "quartzprobe fork")?;
    page.count(".thread-row", 1)?;
    page.key("ArrowDown", 0)?;
    page.until(".thread-select", "e === document.activeElement")?;
    page.key("Enter", 0)?;
    page.until("#thread-dialog", "!e.open")?;
    page.text("#chat-thread-title", "日期复核")?;
    page.value("#chat-input", "保留原问题及分支")?;
    page.count("#messages .chat-turn", 4)?;
    page.until(
        "#messages",
        "e.scrollTop === 0 && e.scrollHeight > e.clientHeight",
    )?;
    page.click("#chat-threads")?;
    page.click("#thread-list .thread-row:not(.active) [data-action=options]")?;
    page.click("#thread-list .thread-row:not(.active) [data-action=delete]")?;
    page.click(".app-dialog .btn-secondary")?;
    page.count(".thread-row", 2)?;
    page.click("#thread-list .thread-row:not(.active) [data-action=delete]")?;
    page.click(".app-dialog .btn-danger")?;
    page.text("#chat-hint", "已删除对话")?;
    page.value("#chat-input", "保留原问题及分支")?;
    page.click("#chat-threads")?;
    page.count(".thread-row", 1)?;
    page.key("ArrowDown", 0)?;
    page.key("Tab", 0)?;
    page.key("Enter", 0)?;
    page.key("Tab", 0)?;
    page.until(
        "#thread-list [data-action=pin]",
        "e === document.activeElement",
    )?;
    page.key("Escape", 0)?;
    page.until("#thread-dialog", "e.open")?;
    page.until(
        "#thread-list [data-action=options]",
        "e === document.activeElement && e.getAttribute('aria-expanded') === 'false'",
    )?;
    page.until("#thread-list .thread-tools", "e.hidden")?;
    page.key("Escape", 0)?;
    page.until("#chat-threads", "e === document.activeElement")?;
    page.mobile_viewport(None)?;
    page.until("html", "innerWidth > 900")?;
    page.fill("#chat-input", "quartzprobe continued")?;
    page.click("#send-btn")?;
    page.count("#messages .chat-tools", 5)?;
    page.check_stream(7, false, Some(parent))?;
    page.fill("#chat-input", "/new")?;
    page.key("Enter", 0)?;
    page.count("#messages .chat-turn", 0)?;
    page.click("#chat-threads")?;
    page.count(".thread-row", 2)?;
    page.text("#thread-list .thread-row:first-child", "日期复核")?;
    page.key("Escape", 0)?;
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: conversation switching, draft and quote isolation, pinning, deletion and cursor reuse"
    );
    Ok(())
}
