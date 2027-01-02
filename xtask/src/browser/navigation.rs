//! Test real key events and pointer hit targets at both navigation breakpoints.
use super::cdp::Page;
use crate::Result;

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

fn drawer(page: &mut Page) -> Result<()> {
    let focused = "e === document.activeElement";
    page.click("#hamburger-btn")?;
    page.until("#drawer-close-btn", focused)?;
    page.until("header", "e.inert && document.querySelector('main').inert")?;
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

pub(super) fn check(page: &mut Page) -> Result<()> {
    finder(page)?;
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
    page.mobile_viewport(None)?;
    page.until("#drawer-menu", "!e.inert && innerWidth > 900")?;
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: keyboard finder, mobile drawer focus and context panel hit targets"
    );
    Ok(())
}
