//! Test real key events and pointer hit targets at both navigation breakpoints.
use super::cdp::Page;
use crate::Result;

pub(super) fn reader_keys(page: &mut Page) -> Result<()> {
    page.click("#reader-search")?;
    page.compose("中文")?;
    page.value("#reader-query", "中文")?;
    page.text("#reader-count", "无匹配")?;
    page.fill("#reader-query", "")?;
    page.compose("qprobe")?;
    page.text("#reader-count", "1/1")?;
    page.text("#reader-text mark", "qProbe")?;
    page.key("Escape", 0)?;
    page.until("#reader-find", "e.hidden")?;
    page.click("#reader-context .context-trigger")?;
    page.key("Escape", 0)?;
    page.until("#reader-context .context-panel", "e.hidden")?;
    page.until(
        "#reader-context .context-trigger",
        "e===document.activeElement",
    )?;
    page.until("#paper-reader", "e.open")?;
    page.key("Escape", 0)?;
    page.until("#paper-reader", "!e.open")?;
    page.until(".reader-link", "e===document.activeElement")?;
    page.click("#btn-search-papers")?;
    page.compose("中文检索")?;
    page.check_search_ime()?;
    page.value("#paper-search-query", "中文检索")?;
    page.fill("#paper-search-query", "")?;
    page.click("#btn-close-paper-search")?;
    page.key("k", 2)?;
    page.fill("#navigation-search", "证据问答")?;
    page.ime_enter()?;
    page.until(
        "#navigation-search",
        "e===document.activeElement && e.closest('dialog').open",
    )?;
    page.fill("#navigation-search", "")?;
    page.key("Escape", 0)?;
    page.click(".reader-link")?;
    page.text("#reader-text", "First")?;
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: IME commit, guarded online search, finder and layered Escape"
    );
    Ok(())
}

fn finder(page: &mut Page) -> Result<()> {
    // The active workspace lets us distinguish Import from Create workspace.
    page.value("#global-ws-select", "demo")?;
    page.key("k", 2)?;
    page.until("#navigation-search", "e === document.activeElement")?;
    page.key("Tab", 0)?;
    page.key("Tab", 0)?;
    let import = "#finder-options [data-start=import]";
    let focused = "e === document.activeElement && e.classList.contains('selected')";
    page.until(import, focused)?;
    page.key("ArrowDown", 0)?;
    page.until("#finder-options [data-start=models]", focused)?;
    page.key("ArrowUp", 0)?;
    page.until(import, focused)?;
    page.key("Enter", 0)?;
    page.until(
        "#tab-papers.active #paper-form",
        "e?.getClientRects().length",
    )?;
    page.key("k", 2)?;
    page.fill("#navigation-search", "证据问答")?;
    page.key("Enter", 0)?;
    page.until("#tab-chat.active #chat-input", "e?.getClientRects().length")
}

fn resize_focus(page: &mut Page) -> Result<()> {
    let focused = "e === document.activeElement && e.getClientRects().length";
    page.focus("#drawer-menu [data-tab=settings]")?;
    page.mobile_viewport(Some((355, 650)))?;
    page.until("#hamburger-btn", focused)?;
    page.key("Enter", 0)?;
    page.until("#drawer-close-btn", focused)?;
    page.mobile_viewport(None)?;
    page.until("#drawer-menu [aria-current=page]", focused)?;
    page.focus("#open-statistics")?;
    page.key("Enter", 0)?;
    page.until("#statistics-dialog", "e.open")?;
    page.mobile_viewport(Some((355, 650)))?;
    page.until("#drawer-menu", "e.inert")?;
    page.key("Escape", 0)?;
    page.until("#statistics-dialog", "!e.open")?;
    page.until("#hamburger-btn", focused)?;
    page.mobile_viewport(None)?;
    page.until("#drawer-menu [aria-current=page]", focused)
}

pub(super) fn drawer(page: &mut Page) -> Result<()> {
    let focused = "e === document.activeElement";
    page.click("#hamburger-btn")?;
    page.until("#drawer-close-btn", focused)?;
    page.until("header", "e.inert && document.querySelector('main').inert")?;
    page.key("f", 2)?;
    page.until("#chat-context .context-panel", "e.hidden")?;
    page.until("#drawer-close-btn", focused)?;
    page.key("Tab", 8)?; // Shift+Tab
    page.until("#drawer-menu [data-tab=settings]", focused)?;
    page.key("Tab", 0)?;
    page.until("#drawer-close-btn", focused)?;
    page.key("Escape", 0)?;
    page.until("#hamburger-btn", focused)?;
    page.until(
        "header",
        "!e.inert && !document.querySelector('main').inert",
    )?;
    page.click("#hamburger-btn")?;
    page.click("#drawer-close-btn")?;
    page.until("#hamburger-btn", focused)
}

pub(super) fn context_keys(page: &mut Page, root: &str, send: &str) -> Result<()> {
    let toggle = format!("{root} .context-trigger");
    let popup = format!("{root} .context-panel");
    page.click(&toggle)?;
    page.key("Tab", 8)?;
    page.until(&popup, "e.hidden")?;
    page.until(&toggle, "e === document.activeElement")?;
    page.click(&toggle)?;
    // Search results, if present, follow the filter. Once focus exits, the
    // panel must not cover the next action, even at the narrow breakpoint.
    page.fill(
        &format!("{root} .chat-find"),
        "no-such-question-in-the-fixture",
    )?;
    page.focus(&format!("{root} [data-chat=stars]"))?;
    page.key("Tab", 0)?;
    page.until(&popup, "e.hidden")?;
    page.until(
        send,
        "e === document.activeElement && (() => {
        const r=e.getBoundingClientRect();
        return e.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2));
    })()",
    )
}

pub(super) fn options_keys(page: &mut Page) -> Result<()> {
    let trigger = "#chat-options > summary";
    page.click(trigger)?;
    page.key("Tab", 0)?;
    page.until("#chat-agent-mode", "e === document.activeElement")?;
    page.key("Escape", 0)?;
    page.until("#chat-options", "!e.open")?;
    page.until(trigger, "e === document.activeElement")?;
    page.key("Enter", 0)?;
    page.focus("#chat-options .chat-help > summary")?;
    page.key("Tab", 0)?;
    page.until("#chat-options", "!e.open")?;
    page.until("#messages", "e === document.activeElement")?;
    page.click("#status-bar")?;
    page.key("Tab", 0)?;
    page.until("#web-auth-save", "e === document.activeElement")?;
    page.key("Escape", 0)?;
    page.until("#connection", "!e.open")?;
    page.until("#status-bar", "e === document.activeElement")
}

pub(super) fn check(page: &mut Page) -> Result<()> {
    finder(page)?;
    resize_focus(page)?;
    page.mobile_viewport(Some((390, 844)))?;
    page.until("#drawer-menu", "e.inert")?;
    drawer(page)?;
    finder(page)?;
    // On short viewports the context panel may overlap the fixed header.
    // Click checks the actual element under the pointer, not just its bounds.
    page.mobile_viewport(Some((320, 450)))?;
    page.until("html", "e.clientWidth === 320 && e.scrollWidth === 320")?;
    page.click("#chat-context .context-trigger")?;
    page.click("#chat-context [data-chat=close]")?;
    page.until(
        "#chat-context .context-trigger",
        "e === document.activeElement",
    )?;
    page.fill("#chat-input", "窄屏草稿")?;
    context_keys(page, "#chat-context", "#send-btn")?;
    page.fill("#chat-input", "")?;
    page.mobile_viewport(None)?;
    page.until("#drawer-menu", "!e.inert && innerWidth > 900")?;
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: keyboard finder, mobile drawer focus and context panel hit targets"
    );
    Ok(())
}
