//! A regenerated answer must not redirect an unsent draft to a different branch.
use super::{Page, Result};

pub(super) fn check(page: &mut Page) -> Result<()> {
    // The provider switch left the first thread's selected cursor expired.
    // Its first question has no parent and can be regenerated successfully.
    page.click("[data-tab=chat]")?;
    page.click("#chat-threads")?;
    page.click("[data-thread='1'] .thread-select")?;
    page.text("#chat-edit-label", "上下文已失效")?;
    page.fill("#chat-input", "quartzprobe kept draft")?;
    page.click("#messages [data-turn='0'] [data-chat=retry]")?;
    page.count("#messages .chat-tools", 6)?;
    let parent = page.check_stream(9, false, None)?;
    page.value("#chat-input", "quartzprobe kept draft")?;
    page.until("#chat-restart", "!e.hidden && !e.disabled")?;
    page.text("#chat-edit-label", "上下文已失效")?;
    page.text("#chat-restart", "带草稿新建")?;

    // Explicitly choose the valid answer. A second regeneration must leave
    // both the displayed parent and the next POST pinned to that choice.
    page.click("#messages [data-turn='5'] .chat-extra > summary")?;
    page.click("#messages [data-turn='5'] [data-chat=branch]")?;
    page.until("#chat-editing", "e.hidden")?;
    page.click("#messages [data-turn='0'] [data-chat=retry]")?;
    page.count("#messages .chat-tools", 7)?;
    page.check_stream(10, false, None)?;
    page.text("#chat-edit-label", "从第 6 轮继续")?;
    page.value("#chat-input", "quartzprobe kept draft")?;
    page.click("#send-btn")?;
    page.count("#messages .chat-tools", 8)?;
    page.check_stream(11, false, Some(&parent))?;
    page.value("#chat-input", "")?;
    page.until("#chat-editing", "e.hidden")?;
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: regeneration preserves expired and explicitly selected draft parents"
    );
    Ok(())
}
