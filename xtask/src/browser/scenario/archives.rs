//! Drive the same archive picker from both conversations. Fixture model.verify()
//! separately checks there were no additional calls or changes of branch.
use super::super::cli;
use super::{Page, Path, Result, SUMMARY, download};

pub(super) fn empty(page: &mut Page) -> Result<()> {
    page.click("#thread-archives")?;
    page.text("#archive-list", "还没有存档")?;
    page.count("#archive-list [data-action=inspect]", 0)?;
    page.click("#thread-live")
}

fn save(page: &mut Page, title: &str) -> Result<()> {
    page.click("#thread-list .thread-row.active [data-action=options]")?;
    page.click("#thread-list .thread-row.active [data-action=archive]")?;
    page.text(".app-dialog", "不附带草稿")?;
    page.fill(".app-dialog input", title)?;
    page.key("Enter", 0)?;
    page.text("#archive-status", "已保存")?;
    page.text("#archive-list", title)?;
    page.count("#archive-list img", 0)
}

fn restore_original(
    page: &mut Page,
    picker: &str,
    field: &str,
    original: &str,
    draft: &str,
) -> Result<()> {
    page.click(picker)?;
    page.count("#thread-list .thread-row", 2)?;
    page.click("#thread-list .thread-row:not(.active) .thread-select")?;
    page.value(field, original)?;
    page.click(picker)?;
    page.click("#thread-list .thread-row:not(.active) .thread-select")?;
    page.value(field, draft)?;
    page.click(picker)?;
    page.click("#thread-list .thread-row.active [data-action=options]")?;
    page.click("#thread-list .thread-row.active [data-action=delete]")?;
    page.click(".app-dialog .btn-danger")?;
    page.value(field, original)
}

pub(super) fn workspace(page: &mut Page, app: &Path, dir: &Path, downloads: &Path) -> Result<()> {
    page.click("#chat-threads")?;
    empty(page)?;
    page.click("#thread-list [data-action=options]")?;
    page.click("#thread-list [data-action=archive]")?;
    page.click(".app-dialog .btn-secondary")?;
    empty(page)?;
    let title = "归档样例 <img> · 100%_A";
    save(page, title)?;
    let id = page.archive_id()?;
    page.mobile_viewport(Some((320, 450)))?;
    page.fill("#archive-search", "保留的草稿")?;
    page.key("Enter", 0)?;
    page.text("#archive-list", "没有匹配")?;
    page.fill("#archive-search", "100%_a")?;
    page.click("#archive-find button")?;
    page.text("#archive-list", title)?;
    page.fill("#archive-search", "不存在的问答")?;
    page.key("Enter", 0)?;
    page.text("#archive-list", "没有匹配")?;
    page.fill("#archive-search", "已找到日期")?;
    page.key("Enter", 0)?;
    page.text("#archive-list", title)?;
    page.key("ArrowDown", 0)?;
    page.until("#archive-list .thread-select", "e===document.activeElement")?;
    page.key("Enter", 0)?;
    page.until(
        "#archive-detail",
        "e===document.activeElement && !e.hidden && e.scrollHeight>e.clientHeight",
    )?;
    page.until("#thread-dialog", "e.scrollWidth===e.clientWidth")?;
    page.text("#archive-status", "工作区只读存档")?;
    page.text("#archive-detail", "quartzprobe report")?;
    page.count("#archive-detail section", 2)?;
    page.count("#archive-detail [data-action=copy-question]", 2)?;
    page.count("#archive-detail [data-action=draft-question]", 2)?;
    page.until("#archive-detail", "e.scrollWidth===e.clientWidth")?;
    page.count("#archive-detail .chat-math-view math", 2)?;
    page.count(
        "#archive-detail img, #archive-detail [data-chat], #archive-detail textarea",
        0,
    )?;
    page.click("#archive-download")?;
    let md = String::from_utf8(download(downloads, &format!("chat-archive-{id}.md"))?)?;
    let list = cli(
        app,
        dir,
        "archive",
        &["list", "-w", "demo", "--query", "100%_a"],
    )?;
    let saved = cli(app, dir, "archive", &["show", "-w", "demo", &id])?;
    if list["total"] != 1
        || list["items"][0]["id"] != id
        || saved["turns"][1]["parent"] != 1
        || saved["title"] != title
    {
        return Err("CLI did not retrieve the saved branch".into());
    }
    let args = ["export", "-w", "demo", &id, "-o", "conversation.md"];
    let first = cli(app, dir, "archive", &args)?;
    let output = dir.join("conversation.md");
    if first["exported"] != true || std::fs::read_to_string(&output)? != md {
        return Err("CLI and browser Markdown differ".into());
    }
    std::fs::write(&output, "existing file")?;
    if cli(app, dir, "archive", &args).is_ok()
        || std::fs::read_to_string(&output)? != "existing file"
        || cli(
            app,
            dir,
            "archive",
            &["delete", "-w", "demo", &id, "--confirm", "wrong"],
        )
        .is_ok()
    {
        return Err("CLI archive export or deletion ignored confirmation".into());
    }
    for item in [
        "归档样例 &lt;img&gt; · 100%_A",
        "工作区对话存档",
        "## 问答 2",
        "quartzprobe report",
        "$x^2$",
        "### 来源",
        "第 1 页",
    ] {
        if !md.contains(item) {
            return Err(format!("Missing public archive content: {item}").into());
        }
    }
    if [
        SUMMARY,
        "<img>",
        "Verified report issued",
        "保留的草稿",
        "private-fixture",
        "cursor",
    ]
    .iter()
    .any(|item| md.contains(item))
    {
        return Err("Private archive content reached a Markdown file".into());
    }
    page.click("#archive-back")?;
    page.until("#archive-list .thread-select", "e===document.activeElement")?;
    page.value("#archive-search", "已找到日期")?;
    page.click("#archive-list .thread-select")?;
    let before = page.chat_requests;
    let new_draft = "#archive-detail [data-action=draft-question][data-question='1']";
    page.click(new_draft)?;
    page.text(".app-dialog", "当前工作区的新对话")?;
    page.text(".app-dialog", "样本工作区")?;
    page.text(".app-dialog", "quartzprobe report")?;
    page.text(".app-dialog", "不会自动发送")?;
    page.click(".app-dialog .btn-secondary")?;
    page.text("#archive-detail", title)?;
    page.value("#chat-input", "保留的草稿")?;
    page.count("#messages .chat-turn", 2)?;
    page.click(new_draft)?;
    page.click(".app-dialog .btn-primary")?;
    page.until("#chat-input", "e===document.activeElement")?;
    page.value("#chat-input", "quartzprobe report")?;
    page.count("#messages .chat-turn", 0)?;
    page.until("#chat-editing", "e.hidden")?;
    page.text("#chat-context .context-turns", "暂无历史问答")?;
    page.until(
        "#chat-context .context-preview",
        "!e.textContent.includes('quartzprobe')",
    )?;
    page.mobile_viewport(None)?;
    page.until("html", "innerWidth > 900")?;
    restore_original(
        page,
        "#chat-threads",
        "#chat-input",
        "保留的草稿",
        "quartzprobe report",
    )?;
    if before != page.chat_requests
        || cli(app, dir, "archive", &["show", "-w", "demo", &id])? != saved
    {
        return Err("An archive draft changed its source or contacted chat".into());
    }
    page.click("#chat-threads")?;
    page.click("#thread-archives")?;
    page.click("#archive-list .thread-select")?;
    page.text("#archive-detail", title)?;
    page.click("#archive-delete")?;
    page.text(".app-dialog", title)?;
    page.click(".app-dialog .btn-secondary")?;
    page.text("#archive-detail", title)?;
    page.click("#archive-delete")?;
    page.click(".app-dialog .btn-danger")?;
    page.text("#archive-status", "已删除存档")?;
    page.count("#archive-list [data-action=inspect]", 0)?;
    if cli(app, dir, "archive", &["list", "-w", "demo"])?["total"] != 0 {
        return Err("CLI retained a deleted workspace archive".into());
    }
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: shared CLI archive listing, branch links, Markdown and no-clobber export"
    );
    // Escape inside a search field first clears its value in Chromium.
    page.focus("#thread-archives")?;
    page.key("Escape", 0)?;
    page.until("#thread-dialog", "!e.open")?;
    page.mobile_viewport(None)?;
    page.until("html", "innerWidth > 900")?;
    page.value("#chat-input", "保留的草稿")?;
    page.count("#messages .chat-turn", 2)
}

pub(super) fn paper(page: &mut Page) -> Result<()> {
    page.click("#reader-threads")?;
    empty(page)?;
    save(page, "论文存档")?;
    page.key("Escape", 0)?;
    page.until("#thread-dialog", "!e.open")?;
    page.click("#reader-threads")?;
    page.click("#thread-archives")?;
    page.text("#archive-list", "论文存档")?;
    page.click("#archive-list .thread-select")?;
    page.text("#archive-detail", "问答 1 · 第 1 页")?;
    page.text("#archive-detail", "已找到日期")?;
    page.until(
        "#archive-detail",
        "!e.textContent.includes('Verified report issued') && !e.textContent.includes('论文草稿')",
    )?;
    let before = page.chat_requests;
    let new_draft = "#archive-detail [data-action=draft-question]";
    page.click(new_draft)?;
    page.text(".app-dialog", "当前论文的新对话")?;
    page.text(".app-dialog", "report")?;
    page.text(".app-dialog", "第 1 页")?;
    page.stale_archive_paper()?;
    page.text("#archive-status", "仍可复制问题")?;
    page.until(
        "#archive-detail [data-action=copy-question]",
        "!e.disabled && !e.closest('[inert]')",
    )?;
    page.value("#reader-question", "论文草稿")?;
    page.text("#reader-scope", "选文")?;
    page.click(new_draft)?;
    page.click(".app-dialog .btn-primary")?;
    page.until("#archive-detail", "e.hidden && !e.childElementCount")?;
    page.until("#reader-question", "e===document.activeElement")?;
    page.value("#reader-question", "quartzprobe")?;
    page.until("#reader-quoted", "e.hidden")?;
    page.until("#reader-editing", "e.hidden")?;
    page.text("#reader-scope", "本文 · 第 1 页")?;
    page.count("#reader-messages .reader-turn", 0)?;
    page.text("#reader-context .context-turns", "暂无历史问答")?;
    restore_original(
        page,
        "#reader-threads",
        "#reader-question",
        "论文草稿",
        "quartzprobe",
    )?;
    page.until("#reader-editing", "!e.hidden")?;
    page.count("#reader-messages .reader-turn", 1)?;
    if before != page.chat_requests {
        return Err("A reader draft submitted a model or context request".into());
    }
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: archive draft destination, cancellation, reimport rejection, preserved edits and zero chat requests"
    );
    page.value("#reader-question", "论文草稿")?;
    page.text("#reader-excerpt", "quartzprobe")?;
    page.text("#reader-scope", "选文")?;
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: opt-in archives, public-only Markdown, search, keyboard, confirmed deletion and reader draft isolation"
    );
    Ok(())
}
