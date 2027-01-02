//! Exercise the reader with the existing report.txt fixture open and no bookmarks.
use super::cdp::Page;
use crate::Result;

fn focused(page: &mut Page, slot: usize) -> Result<()> {
    let button = if slot.is_multiple_of(2) {
        "jump"
    } else {
        "remove"
    };
    page.until(
        &format!(
            "#reader-bookmark-list [data-index='{}'] .reader-bookmark-{button}",
            slot / 2
        ),
        "e === document.activeElement && (() => {
            const r = e.getBoundingClientRect();
            return e.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2));
        })()",
    )
}

pub(super) fn check(page: &mut Page) -> Result<()> {
    page.mobile_viewport(Some((320, 568)))?;
    page.click("#reader-search")?;
    let phrases = ["quartzprobe", "Verified", "report", "issued", "May"];
    for (i, term) in phrases.iter().enumerate() {
        page.fill("#reader-query", term)?;
        page.text("#reader-text mark", term)?;
        page.select_text("#reader-text mark")?;
        page.text("#reader-save-bookmark", "保存选文")?;
        page.click("#reader-save-bookmark")?;
        page.count(".reader-bookmark-row", i + 1)?;
    }

    // Rotate with both panels visible and keep the query in progress.
    page.key("f", 2)?;
    page.until("#reader-query", "e === document.activeElement")?;
    page.mobile_viewport(Some((568, 320)))?;
    page.until("#reader-bookmarks", "e.hidden")?;
    page.until("#reader-scroll", "e.clientHeight >= 60")?;
    page.click("#reader-show-bookmarks")?;
    page.until("#reader-find", "e.hidden")?;
    page.until("#reader-scroll", "e.clientHeight >= 60")?;
    focused(page, 0)?;
    for slot in 1..phrases.len() * 2 {
        page.key("Tab", 0)?;
        focused(page, slot)?;
    }
    for slot in (0..phrases.len() * 2 - 1).rev() {
        page.key("Tab", 8)?;
        focused(page, slot)?;
    }

    // Removing the last row should keep its predecessor in view. Removing
    // the final bookmark leaves the stable close button as the focus target.
    for i in (0..phrases.len()).rev() {
        let remove = format!("#reader-bookmark-list [data-index='{i}'] .reader-bookmark-remove");
        page.click(&remove)?;
        page.text(&remove, "确认移除")?;
        page.click(&remove)?;
        if i > 0 {
            page.count(".reader-bookmark-row", i)?;
            focused(page, (i - 1) * 2)?;
        }
    }
    page.text("#reader-bookmark-status", "还没有书签")?;
    page.until("#reader-close-bookmarks", "e === document.activeElement")?;
    page.key("Escape", 0)?;
    page.until("#reader-show-bookmarks", "e === document.activeElement")?;
    page.key("f", 2)?;
    page.value("#reader-query", "May")?;
    page.text("#reader-count", "1/1")?;
    page.click("#reader-find-close")?;
    page.mobile_viewport(None)?;
    page.until("html", "innerWidth > 900")?;
    println!("[INFO]BROWSER_SCENARIO_PASSED: reader rotation, bookmark focus and search resume");
    Ok(())
}
