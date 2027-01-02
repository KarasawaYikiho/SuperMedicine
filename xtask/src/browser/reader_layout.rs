//! Check the layout on a PDF with a scan and on a text report with bookmarks.
use super::cdp::Page;
use crate::Result;

pub(super) fn preview(page: &mut Page) -> Result<()> {
    let decoded = "e && !e.hidden && e.src.startsWith('blob:') && e.complete
        && e.naturalHeight > 1000 && e.naturalHeight * e.naturalWidth <= 2000000";
    page.until("#reader-image", decoded)?;
    page.until("#reader-sheet", "e.hidden")?;
    page.until(
        "#reader-original",
        "e.getAttribute('aria-pressed') === 'true'",
    )?;
    for size in [(320, 568), (568, 320)] {
        page.mobile_viewport(Some(size))?;
        page.until(".reader-controls", "e.scrollWidth <= e.clientWidth")?;
        page.until(
            "#reader-scroll",
            "e.clientHeight >= 80 && e.scrollWidth <= e.clientWidth",
        )?;
        page.click("#reader-zoom-in")?;
        page.text("#reader-zoom-fit", "125%")?;
        page.until("#reader-scroll", "e.scrollWidth > e.clientWidth")?;
        page.click("#reader-zoom-fit")?;
        page.until("#reader-scroll", "e.scrollWidth <= e.clientWidth")?;
    }
    page.mobile_viewport(None)?;
    page.click("#reader-transcript")?;
    page.until("#reader-image", "e.hidden && !e.hasAttribute('src')")?;
    page.until("#reader-text", "e.getClientRects().length > 0")?;
    page.click("#reader-next")?;
    page.until("#reader-image", decoded)?;
    page.until(
        "#reader-image",
        "e.alt.includes('第 2 页') && (() => {
        const c = document.createElement('canvas').getContext('2d');
        c.drawImage(e, 0, 0, 1, 1);
        const [r,g,b,a] = c.getImageData(0,0,1,1).data;
        return r < 65 && g > 100 && b > 100 && a === 255;
    })()",
    )?;
    page.until("#reader-send", "e.disabled")?;
    page.click("#reader-prev")?;
    page.until(
        "#reader-transcript",
        "e.getAttribute('aria-pressed') === 'true' && !e.disabled",
    )?;
    page.click("#reader-original")?;
    page.until("#reader-image", decoded)?;
    page.until("#reader-image", "e.alt.includes('第 1 页')")?;
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: original PDF layout, image-only page, zoom and text switch"
    );
    super::navigation::reader_keys(page)
}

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

fn resize_focus(page: &mut Page) -> Result<()> {
    let focused = "e === document.activeElement && e.getClientRects().length";
    let selected = "e.getAttribute('aria-pressed') === 'true'";
    page.value("#reader-question", "")?;
    page.fill("#reader-question", "单栏保留草稿")?;
    page.mobile_viewport(Some((360, 650)))?;
    page.until("#reader-chat-tab", selected)?;
    page.until("#reader-question", focused)?;
    page.value("#reader-question", "单栏保留草稿")?;
    page.focus("#reader-chat-tab")?;
    page.mobile_viewport(None)?;
    page.until("#reader-question", focused)?;
    page.fill("#reader-question", "")?;
    page.focus("#reader-scroll")?;
    page.mobile_viewport(Some((360, 650)))?;
    page.until("#reader-read-tab", selected)?;
    page.until("#reader-scroll", focused)?;
    page.mobile_viewport(None)?;
    page.focus("#reader-grip")?;
    page.mobile_viewport(Some((360, 650)))?;
    page.until("#reader-scroll", focused)
}

pub(super) fn check(page: &mut Page) -> Result<()> {
    resize_focus(page)?;
    page.mobile_viewport(Some((320, 568)))?;
    page.click("#reader-search")?;
    let phrases = ["quartzprobe", "Verified", "report", "issued", "May"];
    for (i, term) in phrases.iter().enumerate() {
        page.fill("#reader-query", term)?;
        page.text("#reader-text mark", term)?;
        page.select_text("#reader-text mark")?;
        page.text("#reader-save-bookmark", "保存选文")?;
        page.until("#reader-note", "e.getClientRects().length")?;
        page.until(".reader-foot", "e.scrollWidth <= e.clientWidth")?;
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
    page.mobile_viewport(Some((320, 410)))?;
    page.key("Escape", 0)?;
    page.until(
        ".reader-link",
        "e === document.activeElement && (() => {
            const r = e.getBoundingClientRect();
            return e.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2));
        })()",
    )?;
    page.mobile_viewport(None)?;
    page.until("html", "innerWidth > 900")?;
    page.key("Enter", 0)?;
    page.text("#reader-text", "quartzprobe")?;
    println!("[INFO]BROWSER_SCENARIO_PASSED: reader rotation, bookmark focus and search resume");
    Ok(())
}

pub(super) fn excerpt(page: &mut Page) -> Result<()> {
    page.fill("#exp-ws-select", "demo")?;
    page.click("[data-tab=papers]")?;
    page.fill("#paper-filter", "report")?;
    page.text(".reader-link", "report")?;
    page.click(".reader-link")?;
    page.text("#reader-text", "quartzprobe")?;
    page.until("#reader-note", "e.hidden")?;
    page.click("#reader-search")?;
    page.fill("#reader-query", "Verified")?;
    page.text("#reader-text mark", "Verified")?;
    page.until("#reader-note", "e.hidden")?;
    page.select_text("#reader-text mark")?;
    page.click("#reader-save-bookmark")?;
    page.click(".reader-bookmark-jump")?;
    page.text("#reader-text mark", "Verified")?;
    page.until("#reader-note", "!e.hidden")?;
    page.focus("#reader-save-bookmark")?;
    page.key("Tab", 0)?;
    page.until("#reader-note", "e === document.activeElement")?;
    page.key("Enter", 0)?;
    page.until("#exp-summary", "e === document.activeElement")?;
    page.text("#exp-citation", "第 1 页")?;
    page.text("#exp-excerpt", "Verified")?;
    page.until("#exp-scope", "e.disabled && e.value === 'workspace'")?;
    page.fill("#exp-title", "书签摘录")?;
    page.fill("#exp-summary", "尚未保存")?;
    page.fill("#exp-ws-select", "second")?;
    page.until("#exp-source", "e.hidden && !e.textContent.trim()")?;
    page.value("#exp-summary", "")?;
    page.fill("#exp-ws-select", "demo")?;
    page.text("#exp-excerpt", "Verified")?;
    page.value("#exp-summary", "尚未保存")?;
    page.text("#experience-tbody", "第一份记录")?;
    page.count("#experience-tbody [data-action=view-experience]", 1)?;

    // A second transfer cannot silently replace the parked excerpt.
    page.click("[data-tab=papers]")?;
    page.fill("#paper-filter", "report")?;
    page.text(".reader-link", "report")?;
    page.click(".reader-link")?;
    page.text("#reader-text", "quartzprobe")?;
    page.select_text("#reader-text")?;
    page.click("#reader-note")?;
    page.text(".app-dialog", "已有笔记")?;
    page.click(".app-dialog .btn-primary")?;
    page.text("#exp-excerpt", "Verified")?;
    page.value("#exp-summary", "尚未保存")?;
    page.click("#btn-cancel-experience")?;
    page.click(".app-dialog .btn-danger")?;
    page.until("#exp-source", "e.hidden")?;
    page.click("[data-tab=papers]")?;
    page.click(".reader-link")?;
    page.text("#reader-text", "quartzprobe")?;
    page.select_text("#reader-text")?;
    page.click("#reader-note")?;
    page.text(
        "#exp-excerpt",
        "quartzprobe. Verified report issued in May.",
    )?;
    page.fill("#exp-title", "原文和批注")?;
    page.fill("#exp-summary", "我的批注")?;
    page.fill("#exp-tags", "阅读")?;
    page.click("#btn-save-experience")?;
    page.text("#experience-tbody", "原文和批注")?;
    page.fill("#exp-filter", "我的批注")?;
    page.count("#experience-tbody [data-action=view-experience]", 1)?;
    page.click("[data-action=view-experience]")?;
    page.text(
        ".app-dialog",
        "第 1 页\n\nquartzprobe. Verified report issued in May.\n\n批注\n我的批注",
    )?;
    page.text(".app-dialog", "阅读")?;
    page.key("Escape", 0)?;
    page.fill("#exp-ws-select", "second")?;
    page.text("#experience-tbody", "暂无笔记")?;
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: reviewed private notes from a bookmark or selection, draft protection and keyboard access"
    );
    Ok(())
}
