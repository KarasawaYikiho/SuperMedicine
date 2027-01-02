mod archives;
mod notices;
mod retry;

use super::{
    POLL, WAIT,
    cdp::Page,
    fixture::{self, Model, SUMMARY},
};
use crate::Result;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::Value;
use std::{fs, path::Path, thread, time::Instant};

pub(super) fn download(dir: &Path, name: &str) -> Result<Vec<u8>> {
    let end = Instant::now() + WAIT;
    loop {
        if let Ok(bytes) = fs::read(dir.join(name))
            && !bytes.is_empty()
        {
            return Ok(bytes);
        }
        if Instant::now() >= end {
            return Err(format!("Missing download {name}").into());
        }
        thread::sleep(POLL);
    }
}

pub(super) fn create(page: &mut Page, id: &str, name: &str) -> Result<()> {
    page.click("[data-tab=workspaces]")?;
    page.click("#btn-add-workspace")?;
    page.fill("#ws-id", id)?;
    page.fill("#ws-name", name)?;
    page.click("#btn-save-workspace")?;
    page.value("#global-ws-select", id)?;
    page.text("#hero-title", name)?;
    page.until("#paper-form", "e?.getClientRects().length")
}

fn theme_and_records(page: &mut Page, downloads: &Path) -> Result<()> {
    page.click("[data-tab=settings]")?;
    page.click("[data-settings=appearance]")?;
    page.fill("#appearance-mode", "dark")?;
    page.until("html", "e.dataset.theme==='dark'")?;
    let image = downloads.join("pixel.png");
    fs::write(&image, STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=")?)?;
    page.upload("#appearance-file", &image)?;
    page.until("#appearance-remove", "e && !e.hidden")?;
    page.fill("#appearance-opacity", "67")?;
    page.click("[data-tab=experiments]")?;
    page.click("#record-choices [data-key=custom]")?;
    page.text("#record-name", "通用实验记录")?;
    page.fill("#record-title", "演示记录")?;
    page.fill("#record-results", "合成数据 2、4、6")?;
    page.click("#record-save")?;
    page.text("#record-state", "已保存 · 修订 1")?;
    page.fill("#record-results", "合成数据均值 4")?;
    page.click("#record-save")?;
    page.text("#record-state", "已保存 · 修订 2")?;
    page.click("#record-export")?;
    let saved: Value = serde_json::from_slice(&download(downloads, "custom-record.json")?)?;
    if saved["template"] != "custom"
        || saved["title"] != "演示记录"
        || saved["fields"]["results"] != "合成数据均值 4"
    {
        return Err("Exported record does not match the second revision".into());
    }
    page.reload()?;
    page.until("html", "e.dataset.theme==='dark'")?;
    page.until("html","e.hasAttribute('data-wall') && getComputedStyle(document.body,'::before').backgroundImage.startsWith('url(')")?;
    page.value("#appearance-opacity", "67")?;
    page.fill("#global-ws-select", "demo")?;
    page.click("[data-tab=experiments]")?;
    page.click("#record-saved")?;
    page.text("#record-choices", "演示记录")?;
    page.click("#record-choices [data-key]")?;
    page.value("#record-results", "合成数据均值 4")?;
    page.text("#record-state", "已保存 · 修订 2")
}

fn paper(page: &mut Page, dir: &Path, name: &str, data: &[u8], count: usize) -> Result<()> {
    let path = dir.join(name);
    fs::write(&path, data)?;
    page.click("#btn-add-paper")?;
    page.upload("#paper-file", &path)?;
    page.click("#btn-save-paper")?;
    page.count("#paper-tbody .reader-link", count)?;
    page.text("#paper-import-status", "已导入")
}

pub(super) fn paper_drafts(page: &mut Page, path: &Path, owner: &str) -> Result<()> {
    let original = fs::read(path)?;
    page.click("#btn-add-paper")?;
    page.upload("#paper-file", path)?;
    page.fill("#paper-title", "选错的文件")?;
    page.click("#btn-search-papers")?;
    page.fill("#paper-search-source", "crossref")?;
    page.fill("#paper-search-query", "尚未联网")?;
    page.fill("#evidence-query", "正文检索草稿")?;
    page.fill("#paper-ws-select", "")?;
    page.until("#paper-file", "e.files.length === 0")?;
    page.value("#paper-title", "")?;
    page.value("#paper-search-query", "")?;
    page.value("#paper-search-source", "pubmed")?;
    page.value("#evidence-query", "")?;
    page.until("#evidence-query", "e.disabled")?;
    for button in ["#btn-add-paper", "#btn-search-papers"] {
        page.click(button)?;
        page.until("#paper-ws-select", "e===document.activeElement")?;
        page.until("#paper-form", "!e.getClientRects().length")?;
        page.until("#paper-search-form", "!e.getClientRects().length")?;
    }
    page.fill("#paper-ws-select", owner)?;
    page.until(
        "#paper-file",
        "e.getClientRects().length && e.files.length===1",
    )?;
    page.value("#paper-title", "选错的文件")?;
    page.until("#paper-search-query", "e.getClientRects().length")?;
    page.value("#paper-search-query", "尚未联网")?;
    page.value("#paper-search-source", "crossref")?;
    page.value("#evidence-query", "正文检索草稿")?;
    page.click("#btn-cancel-paper")?;
    page.text(".app-dialog", "放弃本次导入")?;
    page.key("Escape", 0)?;
    page.until("#btn-cancel-paper", "e===document.activeElement")?;
    page.until("#paper-file", "e.files.length===1")?;
    page.value("#paper-title", "选错的文件")?;
    page.click("#btn-cancel-paper")?;
    page.click(".app-dialog .btn-danger")?;
    page.until("#btn-add-paper", "e===document.activeElement")?;
    page.until("#paper-form", "!e.getClientRects().length")?;
    page.value("#paper-search-query", "尚未联网")?;
    page.fill("#evidence-query", "")?;
    page.fill("#paper-search-query", "")?;
    page.fill("#paper-search-source", "pubmed")?;
    page.click("#btn-close-paper-search")?;
    page.until("#btn-search-papers", "e===document.activeElement")?;
    page.click("#btn-add-paper")?;
    page.until("#paper-file", "e.files.length===0")?;
    page.value("#paper-title", "")?;
    if fs::read(path)? != original {
        return Err("Cancelling an import changed the source file".into());
    }
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: unbound import, parked file, search scope, cancellation and confirmed discard"
    );
    Ok(())
}

fn reimport_evidence(page: &mut Page, app: &Path, dir: &Path, downloads: &Path) -> Result<()> {
    page.click("#evidence-results [data-hit]")?;
    page.click("#collection-save")?;
    page.fill(".app-dialog[open] textarea", "markers")?;
    page.click(".app-dialog[open] .btn-primary")?;
    page.text("#collection-list", "markers")?;
    let export = || {
        super::cli(
            app,
            dir,
            "collection",
            &["--workspace", "demo", "export", "markers"],
        )
    };
    let original = export()?;
    if original["segments"] != 1
        || original["data"][0]["text"] != "quartzprobe. Verified report issued in May."
    {
        return Err("Saved evidence does not match the selected paragraph".into());
    }
    let id = original["id"].as_str().ok_or("Missing collection ID")?;
    let copy = dir.join("renamed.txt");
    fs::copy(dir.join("report.txt"), &copy)?;
    page.click("#btn-add-paper")?;
    page.upload("#paper-file", &copy)?;
    page.click("#btn-save-paper")?;
    page.text("#paper-import-status", "已有文献《report")?;
    page.count("#paper-tbody .reader-link", 2)?;
    if export()? != original {
        return Err("Reimport changed the saved evidence coordinates".into());
    }
    page.click("#collection-list [data-operation=export]")?;
    let downloaded: Value =
        serde_json::from_slice(&download(downloads, &format!("evidence-{id}.json"))?)?;
    if downloaded != original {
        return Err("Web and CLI evidence exports differ after reimport".into());
    }
    page.click("#evidence-collections > summary")?;
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: duplicate upload, evidence coordinates and matching Web and CLI exports"
    );
    Ok(())
}

fn reader(page: &mut Page, app: &Path, dir: &Path, downloads: &Path) -> Result<()> {
    page.click("[data-tab=papers]")?;
    let bytes = fixture::pdf();
    let pdf = dir.join("tiny.pdf");
    fs::write(&pdf, &bytes)?;
    paper_drafts(page, &pdf, "demo")?;
    page.click("#btn-add-paper")?;
    page.upload("#paper-file", &pdf)?;
    page.cancel_paper_upload("demo")?;
    page.count("#paper-tbody .reader-link", 0)?;
    page.click("#btn-save-paper")?;
    page.count("#paper-tbody .reader-link", 1)?;
    page.text("#paper-import-status", "已导入")?;
    paper(
        page,
        dir,
        "report.txt",
        b"quartzprobe. Verified report issued in May.",
        2,
    )?;
    page.fill("#evidence-query", "quartzprobe nonexistentterm")?;
    page.click("#evidence-form button")?;
    page.count("#evidence-results [data-hit]", 1)?;
    page.until("#evidence-results .activity-detail", "e && !e.open")?;
    page.click("#evidence-results .activity-detail summary")?;
    page.text("#evidence-results .activity-detail", "命中 1/2 个检索词")?;
    reimport_evidence(page, app, dir, downloads)?;
    page.fill("#evidence-query", "nonexistentterm")?;
    page.click("#evidence-form button")?;
    page.text("#evidence-results", "未找到相关段落")?;
    page.count("#evidence-results [data-hit]", 0)?;
    page.fill("#evidence-query", "")?;
    page.fill("#paper-filter", "tiny")?;
    page.count("#paper-tbody .reader-link", 1)?;
    page.click("[data-action=paper-export]")?;
    if download(downloads, "tiny.pdf")? != bytes {
        return Err("Export changed the original PDF".into());
    }
    page.click(".reader-link")?;
    page.text("#reader-text", "First")?;
    super::reader_layout::preview(page)?;
    page.click("#reader-search")?;
    page.until("#reader-image", "e.hidden && !e.hasAttribute('src')")?;
    page.until("#reader-text", "e.getClientRects().length > 0")?;
    page.fill("#reader-query", ".*")?;
    page.text("#reader-count", "无匹配")?;
    page.fill("#reader-query", "qprobe")?;
    page.text("#reader-count", "1/1")?;
    page.key("f", 10)?; // Ctrl+Shift+F
    page.text("#reader-count", "1/3")?;
    page.key("Enter", 0)?;
    page.value("#reader-page", "3")?;
    page.text("#reader-text mark", "Qprobe")?;
    page.key("Enter", 0)?;
    page.text("#reader-text mark", "qprobe")?;
    page.key("Enter", 8)?;
    page.text("#reader-count", "2/3")?;
    page.select_text("#reader-text mark")?;
    page.text("#reader-save-bookmark", "保存选文")?;
    page.click("#reader-save-bookmark")?;
    page.text("#reader-bookmark-status", "已保存")?;
    page.text(".reader-bookmark-jump", "Qprobe")?;
    page.count(".reader-bookmark-row", 1)?;
    page.click("#reader-close")?;
    page.fill("#paper-filter", "report")?;
    page.text(".reader-link", "report")?;
    page.click(".reader-link")?;
    page.text("#reader-text", "quartzprobe")?;
    page.until("#reader-views", "e.hidden")?;
    page.value("#reader-query", "")?;
    page.click("#reader-show-bookmarks")?;
    page.text("#reader-bookmark-status", "还没有书签")?;
    page.count(".reader-bookmark-row", 0)?;
    page.key("Escape", 0)?;
    page.until("#reader-bookmarks", "e?.hidden")?;
    page.until("#paper-reader", "e?.open")?;
    super::reader_layout::check(page)?;
    page.click("#reader-close")?;
    page.fill("#paper-filter", "tiny")?;
    page.click(".reader-link")?;
    page.text("#reader-text", "Third")?;
    page.click("#reader-prev")?;
    page.text("#reader-page-status", "没有可读文字")?;
    page.until("#reader-send", "e?.disabled")?;
    page.until("#reader-scroll", "e === document.activeElement")?;
    page.key("d", 2)?; // Ctrl+D on a blank page creates a page-only bookmark.
    page.text("#reader-bookmark-status", "已保存")?;
    page.count(".reader-bookmark-row", 2)?;
    page.text(".reader-bookmark-jump", "整页")?;
    page.click("[data-index='1'] .reader-bookmark-jump")?;
    page.value("#reader-page", "3")?;
    page.text("#reader-text mark", "Qprobe")?;
    page.until("#reader-bookmarks", "e?.hidden")?;
    page.click("#reader-show-bookmarks")?;
    page.click("[data-index='1'] .reader-bookmark-remove")?;
    page.text("[data-index='1'] .reader-bookmark-remove", "确认移除")?;
    page.click("[data-index='1'] .reader-bookmark-remove")?;
    page.text("#reader-bookmark-status", "已移除")?;
    page.count(".reader-bookmark-row", 1)?;
    page.click(".reader-bookmark-jump")?;
    page.value("#reader-page", "2")?;
    page.text("#reader-page-status", "没有可读文字")?;
    page.until("#reader-note", "e.hidden")?;
    page.fill("#reader-question", "留在原论文的草稿")?;
    page.click("#reader-close")
}

fn chat(page: &mut Page, app: &Path, dir: &Path, downloads: &Path) -> Result<String> {
    page.click("[data-tab=chat]")?;
    page.click("#chat-context .context-trigger")?;
    page.fill("#chat-context .context-budget", "1024")?;
    page.key("Escape", 0)?;
    page.fill("#chat-input", "quartzprobe")?;
    page.click("#send-btn")?;
    page.text("#messages .context-checkpoint", SUMMARY)?;
    page.until(
        "#messages .chat-process",
        "e && !e.open && e.dataset.active==='false'",
    )?;
    page.until(
        "#messages .chat-process ol",
        "e && Array.from(e.children, item => item.textContent).join('|') === '检索文献|生成回答|接收模型响应|复核证据|压缩上下文|显示回答'",
    )?;
    let first = page.check_stream(1, true, None)?;
    page.fill("#chat-input", "quartzprobe report")?;
    // Capture the first completed layout before CDP polling can miss a short
    // transition. The answer must not slide away between press and release.
    page.until(
        "#messages",
        r#"(() => {
            const watch = new MutationObserver(changes => {
                for (const {target} of changes) {
                    if (!target.matches('.chat-process[data-active="false"]:not([open])')
                        || !target.closest('article')?.querySelector('.chat-analysis')) continue;
                    const header = target.querySelector('summary');
                    e.smProcessGap = target.getBoundingClientRect().bottom - header.getBoundingClientRect().bottom;
                    watch.disconnect();
                    return;
                }
            });
            watch.observe(e, {subtree:true, attributes:true, attributeFilter:['data-active']});
            return true;
        })()"#,
    )?;
    page.click("#send-btn")?;
    page.count("#messages .chat-tools", 2)?;
    let second = page.check_stream(2, false, Some(&first))?;
    page.until(
        "#messages",
        r#"(() => {
            const gap = e.smProcessGap;
            delete e.smProcessGap;
            if (!(Math.abs(gap) < 1)) throw Error('Processing steps still shift the answer by ' + gap + 'px');
            return true;
        })()"#,
    )?;
    page.count("#messages .chat-math", 2)?;
    page.count("#messages [data-sm-md-action=copy-math]", 2)?;
    page.until(
        "#messages .chat-math-view math",
        "e?.namespaceURI === 'http://www.w3.org/1998/Math/MathML' && !!e.querySelector('msup') && e.getBoundingClientRect().height > 0",
    )?;
    page.count("#messages .chat-math-block math mfrac", 1)?;
    page.text("#messages .chat-literal", r"$\unknown{x}$")?;
    page.text("#messages .chat-prose code", "$x^3$")?;
    page.until("#messages .chat-analysis", "e && !e.open")?;
    page.click("#messages .chat-analysis > summary")?;
    page.until(
        "#messages .chat-analysis",
        "e?.open && e.innerText.includes('资料提到五月')",
    )?;
    page.click("#messages .chat-analysis > summary")?;
    page.until(
        "#messages",
        "!e.innerText.includes('资料提到五月') && e.innerText.includes('时间精度仅到月份')",
    )?;
    page.click("#chat-context .context-trigger")?;
    page.text("#chat-context .context-usage", "输入 160")?;
    page.click("#chat-context [data-chat=export]")?;
    let md = String::from_utf8(download(downloads, "demo-chat.md")?)?;
    for item in [
        "## 问答 1",
        "## 问答 2",
        "### 来源",
        SUMMARY,
        "quartzprobe report",
        "五月",
        "$x^2$",
        r"$$\frac{a}{b}$$",
        r"$\unknown{x}$",
    ] {
        if !md.contains(item) {
            return Err(format!("Chat export missing {item}").into());
        }
    }
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: local MathML, literal fallback, code boundaries and lossless Markdown export"
    );
    page.fill("#chat-input", "保留的草稿")?;
    archives::workspace(page, app, dir, downloads)?;
    page.click("#open-statistics")?;
    page.fill("stats:#values", "2,4,6")?;
    page.click("stats:button.primary")?;
    page.text("stats:#output", "均值")?;
    page.text("stats:#output", "4")?;
    page.key("Escape", 0)?;
    page.until("#statistics-dialog", "e && !e.open")?;
    page.value("#chat-input", "保留的草稿")?;
    page.click("#open-statistics")?;
    page.value("stats:#values", "2,4,6")?;
    page.text("stats:#output", "均值")?;
    page.click("stats:.stats-bar a")?;
    page.until("#statistics-dialog", "e && !e.open")?;
    Ok(second)
}

fn edit_branches(page: &mut Page, second: &str) -> Result<()> {
    page.click("[data-tab=chat]")?;
    page.value("#chat-input", "保留的草稿")?;
    page.fill("#chat-input", "")?;
    page.click("#messages [data-turn='0'] .chat-extra > summary")?;
    page.click("#messages [data-turn='0'] [data-chat=edit]")?;
    page.value("#chat-input", "quartzprobe")?;
    page.fill("#chat-input", "")?;
    page.until("#chat-editing", "e?.getClientRects().length")?;
    page.text("#chat-edit-label", "第 1 轮")?;
    page.text("#chat-context .context-count", "约 0 / 1024")?;
    page.text("#chat-context .context-turns", "暂无历史问答")?;
    page.until("#chat-context [data-chat=compact]", "e.disabled")?;
    page.fill("#chat-input", "/compact")?;
    page.key("Enter", 0)?;
    page.text("#chat-hint", "请先退出编辑")?;
    page.text("#chat-edit-label", "第 1 轮")?;
    page.until("#send-btn", "e?.disabled")?;

    // A rejected request must leave both the draft and its original parent intact.
    page.reject_chat(&"改".repeat(4001), "请填写 1 到 4000 字的问题。")?;
    notices::workspace(page)?;
    page.until(
        "#chat-cancel-edit",
        "e?.getClientRects().length && !e.disabled",
    )?;
    page.count("#messages .chat-turn", 2)?;
    page.fill("#chat-input", "quartzprobe rewrite")?;
    page.click("#send-btn")?;
    page.count("#messages .chat-tools", 3)?;
    page.check_stream(4, false, None)?;
    page.until("#chat-editing", "e?.hidden")?;
    page.text("#chat-context .context-turns", "1 轮 · 保留 1")?;
    page.text("#messages [data-turn='1'] .user", "quartzprobe report")?;

    // Choosing a branch while editing overrides the edit parent, not the draft.
    page.click("#messages [data-turn='1'] .chat-extra > summary")?;
    page.click("#messages [data-turn='1'] [data-chat=edit]")?;
    page.text("#chat-context .context-turns", "1 轮 · 保留 0")?;
    page.text("#chat-context .context-preview p", SUMMARY)?;
    page.fill("#chat-input", "quartzprobe fork")?;
    page.click("#messages [data-turn='1'] [data-chat=branch]")?;
    page.text("#chat-edit-label", "从第 2 轮继续")?;
    page.text("#chat-cancel-edit", "回到最新")?;
    page.click("#chat-cancel-edit")?;
    page.until("#chat-editing", "e?.hidden")?;
    page.value("#chat-input", "quartzprobe fork")?;
    page.click("#messages [data-turn='1'] [data-chat=branch]")?;
    page.text("#chat-edit-label", "从第 2 轮继续")?;
    page.value("#chat-input", "quartzprobe fork")?;
    page.click("#send-btn")?;
    page.count("#messages .chat-tools", 4)?;
    let last = page.check_stream(5, false, Some(second))?;
    page.text("#chat-context .context-turns", "3 轮 · 保留 2")?;
    super::conversations::workspace(page, &last)
}

fn reader_chat(page: &mut Page) -> Result<()> {
    page.click("[data-tab=papers]")?;
    page.fill("#paper-filter", "report")?;
    page.text(".reader-link", "report")?;
    page.click(".reader-link")?;
    page.text("#reader-text", "quartzprobe")?;
    page.value("#reader-question", "")?;
    notices::reader(page)?;
    page.fill("#reader-question", "这份草稿不应被覆盖")?;
    page.click("#reader-start button")?;
    page.click(".app-dialog .btn-secondary")?;
    page.value("#reader-question", "这份草稿不应被覆盖")?;
    page.click("#reader-start button")?;
    page.click(".app-dialog .btn-danger")?;
    page.value("#reader-question", "概括研究问题和主要发现")?;
    page.fill("#reader-question", "")?;
    page.select_text("#reader-text")?;
    page.click("#reader-quote")?;
    page.text("#reader-scope", "选文")?;
    // No turn or draft contains this phrase yet. Only the pending quote matches.
    page.click("#reader-threads")?;
    page.fill("#thread-search", "verified report issued")?;
    page.text("#thread-list .thread-row.active", "第 1 页选文")?;
    // Chromium clears a nonempty search field before cancelling the modal.
    page.key("Escape", 0)?;
    page.value("#thread-search", "")?;
    page.until("#thread-dialog", "e.open")?;
    page.key("Escape", 0)?;
    page.until("#thread-dialog", "!e.open")?;
    page.text("#reader-excerpt", "Verified report issued")?;
    page.fill("#reader-question", "quartzprobe")?;
    page.click("#reader-send")?;
    page.count("#reader-messages .chat-tools", 1)?;
    page.check_stream(3, false, None)?;
    page.count("#reader-messages .chat-analysis", 1)?;
    page.text("#reader-messages .reader-turn > small", "选文")?;
    page.click("#reader-messages .chat-extra > summary")?;
    page.click("#reader-messages [data-chat=edit]")?;
    page.value("#reader-question", "quartzprobe")?;
    page.fill("#reader-question", "")?;
    page.until("#reader-editing", "e?.getClientRects().length")?;
    page.text("#reader-scope", "选文")?;
    page.fill("#reader-question", "论文草稿")?;
    archives::paper(page)?;
    super::conversations::paper(page)?;
    page.click("#reader-cancel-edit")?;
    page.until("#reader-editing", "e?.hidden")?;
    page.value("#reader-question", "论文草稿")?;
    page.fill("#reader-question", "")?;
    page.click("#reader-unquote")?;
    page.click("#reader-messages .chat-references > summary")?;
    page.click("#reader-messages .source-list summary")?;
    page.click("#reader-messages [data-action=source-read]")?;
    page.text("#reader-text mark", "quartzprobe")?;
    page.click("#reader-context .context-trigger")?;
    page.click("#reader-context [data-chat=compact]")?;
    page.text("#reader-messages .context-checkpoint", SUMMARY)?;
    page.click("#reader-context .context-trigger")?;
    page.click("#reader-context [data-chat=clear]")?;
    page.click(".app-dialog .btn-danger")?;
    page.count("#reader-messages .reader-turn", 0)?;
    page.click("#reader-close")?;
    page.fill("#paper-filter", "tiny")?;
    page.click(".reader-link")?;
    page.text("#reader-page-status", "没有可读文字")?;
    page.value("#reader-question", "留在原论文的草稿")?;
    page.click("#reader-close")
}

fn activity(page: &mut Page, downloads: &Path) -> Result<()> {
    page.click("[data-tab=dialog]")?;
    page.text("#dialog-tbody", "证据问答")?;
    page.count("#dialog-tbody tr", 3)?;
    page.click("#btn-run-monitor")?;
    page.text(".app-dialog", "本地模型授权")?;
    page.click(".app-dialog .btn-primary")?;
    let data: Value = serde_json::from_slice(&download(downloads, "demo-activity.json")?)?;
    let report = &data["monitor"];
    let audit = &report["permission_audit"];
    let runs = data["runs"].as_array().ok_or("Missing run list")?;
    if runs.len() < 3
        || report["checkpoints"]["runs"] != runs.len()
        || report["checkpoints"]["running"] != 0
        || report["checkpoints"]["structurally_complete"] != true
        || audit["entries"][0]["code"] != "authorized_local"
        || audit["allowed"].as_u64().is_none_or(|count| count < 3)
        || audit["denied"] != 0
    {
        return Err("Run report does not match the local requests".into());
    }
    Ok(())
}

fn notes(page: &mut Page, downloads: &Path) -> Result<()> {
    create(page, "second", "第二工作区")?;
    page.fill("#global-ws-select", "demo")?;
    page.click("[data-tab=experiences]")?;
    page.click("#btn-add-experience")?;
    page.fill("#exp-title", "第一份记录")?;
    page.fill("#exp-summary", "文献的统计数据 <img alt='合成数据'>")?;
    page.click("#btn-suggest-experience")?;
    page.text(".app-dialog", "文献")?;
    page.click(".app-dialog .btn-primary")?;
    page.value("#exp-tags", "分析, 文献")?;
    page.fill("#exp-ws-select", "second")?;
    page.value("#exp-title", "")?;
    page.fill("#exp-ws-select", "demo")?;
    page.value("#exp-title", "第一份记录")?;
    page.click("#btn-save-experience")?;
    page.text("#experience-tbody", "第一份记录")?;
    page.count("#experience-tbody img", 0)?;
    page.click("[data-action=edit-experience]")?;
    page.fill("#exp-summary", "保留的修改")?;
    page.fill("#exp-ws-select", "second")?;
    page.resume_note_and_save("demo", "保留的修改", "第一份记录")?;
    page.until("#experience-form", "e && !e.getClientRects().length")?;
    page.click("[data-action=view-experience]")?;
    page.text(".app-dialog", "保留的修改")?;
    page.release_intercept()?;
    page.until("#btn-save-experience", "!e.disabled")?;
    page.text(".app-dialog", "保留的修改")?;
    page.key("Escape", 0)?;
    page.click("#btn-add-experience")?;
    page.fill("#exp-scope", "general")?;
    page.fill("#exp-title", "共享笔记")?;
    page.fill("#exp-summary", "跨工作区")?;
    page.click("#btn-save-experience")?;
    page.click(".app-dialog .btn-danger")?;
    page.count("#experience-tbody tr", 2)?;
    page.fill("#exp-filter", "跨工")?;
    page.count("#experience-tbody tr", 1)?;
    page.text("#experience-tbody", "共享笔记")?;
    page.fill("#exp-filter", "")?;
    page.click("#btn-export-experiences")?;
    page.click(".app-dialog .btn-primary")?;
    let rows: Vec<Value> = serde_json::from_slice(&download(downloads, "demo-notes.json")?)?;
    if rows.len() != 1 || rows[0]["revision"] != 2 || rows[0]["summary"] != "保留的修改" {
        return Err("Default note export must contain only the revised private note".into());
    }
    page.fill("#exp-filter", "第一份记录")?;
    page.count("#experience-tbody tr", 1)?;
    page.click("[data-action=view-experience]")?;
    page.click(".app-dialog .btn-primary")?;
    page.fill(".app-dialog select", "md")?;
    page.count(".app-dialog input[type=checkbox]", 0)?;
    page.click(".app-dialog .btn-primary")?;
    let name = format!(
        "demo-note-{}.md",
        rows[0]["id"].as_str().ok_or("Missing note ID")?
    );
    let private = String::from_utf8(download(downloads, &name)?)?;
    if !private.contains("保留的修改")
        || !private.contains("修订 2")
        || private.contains("共享笔记")
    {
        return Err("Single-note Markdown export did not match the reviewed revision".into());
    }
    page.fill("#exp-filter", "")?;
    page.click("#btn-export-experiences")?;
    page.fill(".app-dialog select", "md")?;
    page.click(".app-dialog input[type=checkbox]")?;
    page.click(".app-dialog .btn-primary")?;
    let all = String::from_utf8(download(downloads, "demo-notes.md")?)?;
    if !all.contains("保留的修改") || !all.contains("跨工作区") {
        return Err("Markdown export omitted a selected scope".into());
    }
    page.fill("#exp-ws-select", "second")?;
    page.count("#experience-tbody tr", 1)?;
    page.text("#experience-tbody", "共享笔记")?;
    page.click("[data-action=delete-experience]")?;
    page.fail_deleted_note_refresh("second")?;
    page.count("[data-action=view-experience]", 0)?;
    page.text("#experience-tbody", "暂无笔记")?;
    page.click("#btn-refresh-experiences")?;
    page.until("#btn-refresh-experiences", "!e.disabled")?;
    page.text("#experience-tbody", "暂无笔记")
}

fn templates(page: &mut Page, downloads: &Path) -> Result<()> {
    let instruction = "核对文献来源<script>bad()</script>";
    page.click("[data-tab=self-evolution]")?;
    page.click("#btn-generate-artifacts")?;
    page.fill("#se-instruction", instruction)?;
    page.fill("#se-artifact-type", "r_tool")?;
    page.fill("#se-ws-select", "demo")?;
    page.value("#se-instruction", "")?;
    page.fill("#se-ws-select", "second")?;
    page.value("#se-artifact-type", "r_tool")?;
    page.value("#se-instruction", instruction)?;
    // Hold a real successful response, then give a second workspace the
    // same text and type. Only the parked original may be cleared.
    let writes = page.template_writes;
    page.hold_template_write()?;
    page.fill("#se-ws-select", "demo")?;
    page.click("#btn-generate-artifacts")?;
    page.fill("#se-artifact-type", "r_tool")?;
    page.fill("#se-instruction", instruction)?;
    page.release_intercept()?;
    page.until("#btn-save-artifact", "!e.disabled")?;
    page.value("#se-instruction", instruction)?;
    page.until("#se-instruction", "e.getClientRects().length")?;
    page.text("#self-evolution-tbody", "暂无模板")?;
    page.fill("#se-ws-select", "second")?;
    page.value("#se-instruction", "")?;
    page.until("#self-evolution-form", "!e.getClientRects().length")?;
    page.text("#self-evolution-tbody", "待复核")?;
    // Submitting the same instruction is idempotent. Even an edit back to
    // the submitted text must survive the old receipt, in either workspace.
    page.click("#btn-generate-artifacts")?;
    page.fill("#se-instruction", instruction)?;
    page.hold_template_write()?;
    page.fill("#se-instruction", "新的修改")?;
    page.fill("#se-instruction", instruction)?;
    page.fill("#se-ws-select", "demo")?;
    page.fill("#se-instruction", "另一工作区的新草稿")?;
    page.release_intercept()?;
    page.until("#btn-save-artifact", "!e.disabled")?;
    page.value("#se-instruction", "另一工作区的新草稿")?;
    page.fill("#se-ws-select", "second")?;
    page.until("#se-instruction", "e.getClientRects().length")?;
    page.value("#se-instruction", instruction)?;
    page.text("#self-evolution-tbody", "待复核")?;
    page.hold_template_write()?;
    page.fill("#se-instruction", "等待回复时继续编辑")?;
    page.release_intercept()?;
    page.until("#btn-save-artifact", "!e.disabled")?;
    page.value("#se-instruction", "等待回复时继续编辑")?;
    page.fill("#se-instruction", instruction)?;
    page.fail_template_refresh()?;
    page.value("#se-instruction", "")?;
    page.until("#self-evolution-form", "!e.getClientRects().length")?;
    page.click("#btn-refresh-self-evolution")?;
    page.until("#btn-refresh-self-evolution", "!e.disabled")?;
    page.count("#self-evolution-tbody [data-ticket]", 1)?;
    if page.template_writes != writes + 4 {
        return Err("A template refresh retried a write".into());
    }
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: template receipts, parked drafts, edits during submission and failed post-save refresh"
    );
    page.count("[data-file='review.md']", 0)?;
    page.click("[data-action=confirm-artifact]")?;
    page.count(".review-preview", 2)?;
    page.count(".review-preview script", 0)?;
    page.text(".app-dialog", instruction)?;
    page.click(".app-dialog .btn-primary")?;
    page.text("#self-evolution-tbody", "已复核")?;
    page.click("[data-file='review.md']")?;
    if !String::from_utf8(download(downloads, "review.md")?)?.contains(instruction) {
        return Err("Review download differs from the submitted text".into());
    }
    page.click("[data-action=delete-artifact]")?;
    page.click(".app-dialog .btn-danger")?;
    page.text("#self-evolution-tbody", "暂无模板")?;
    page.click("[data-tab=dialog]")?;
    page.text("#dialog-tbody", "暂无对话历史")?;
    page.click("#btn-run-monitor")?;
    page.text(".app-dialog", "共 0 个任务")?;
    page.text(".app-dialog", "允许 0 次 · 拒绝 0 次")?;
    page.key("Escape", 0)
}

pub(super) fn open_workspace_list(page: &mut Page) -> Result<()> {
    page.click("[data-tab=workspaces]")?;
    // Navigation starts an async reload that replaces the rows. A second,
    // explicit refresh owns the latest revision and disables this button
    // until the new rows are installed, including on a slow machine.
    page.click("#btn-refresh-workspaces")?;
    page.until("#btn-refresh-workspaces", "e && !e.disabled")
}

fn recreate(page: &mut Page, dir: &Path) -> Result<()> {
    page.click("[data-tab=papers]")?;
    page.fill("#paper-ws-select", "demo")?;
    page.click("#btn-add-paper")?;
    page.upload("#paper-file", &dir.join("report.txt"))?;
    page.fill("#paper-title", "上一实例")?;
    page.click("#btn-search-papers")?;
    page.fill("#paper-search-source", "crossref")?;
    page.fill("#paper-search-query", "旧检索词")?;
    page.fill("#evidence-query", "旧正文检索词")?;
    page.fill("#paper-ws-select", "second")?;
    page.until("#paper-file", "e.files.length===0")?;
    page.value("#paper-title", "")?;
    page.value("#paper-search-source", "pubmed")?;
    page.value("#evidence-query", "")?;
    open_workspace_list(page)?;
    page.click("[data-action=delete-project][data-id=second]")?;
    page.click(".app-dialog .btn-danger")?;
    page.count("[data-action=delete-project][data-id=second]", 0)?;
    page.click("[data-action=delete-project][data-id=demo]")?;
    page.click(".app-dialog .btn-danger")?;
    page.count("[data-action=delete-project][data-id=demo]", 0)?;
    page.text("#project-count", "0")?;
    create(page, "demo", "同名新工作区")?;
    page.until("#paper-file", "e.files.length===0")?;
    page.value("#paper-title", "")?;
    page.value("#paper-search-query", "")?;
    page.value("#paper-search-source", "pubmed")?;
    page.value("#evidence-query", "")?;
    page.until("#paper-search-form", "!e.getClientRects().length")?;
    page.fill("#paper-filter", "")?;
    page.text("#paper-total", "0 篇")?;
    page.count("#paper-tbody .reader-link", 0)?;
    page.click("[data-tab=chat]")?;
    page.value("#chat-input", "")?;
    page.count("#messages .chat-turn", 0)?;
    page.click("#chat-threads")?;
    page.count("#thread-list .thread-row", 1)?;
    page.text("#thread-list", "新对话 1")?;
    archives::empty(page)?;
    page.key("Escape", 0)?;
    page.click("[data-tab=dialog]")?;
    page.text("#dialog-tbody", "暂无对话历史")?;
    page.click("[data-tab=experiments]")?;
    page.click("#record-saved")?;
    page.text("#record-count", "没有匹配的记录")?;
    super::studies::empty(page)
}

pub(super) fn check(
    page: &mut Page,
    app: &Path,
    dir: &Path,
    downloads: &Path,
    model: &Model,
) -> Result<()> {
    page.text("#status-text", "已连接")?;
    page.text("#project-count", "0")?;
    page.click("[data-tab=chat]")?;
    page.until(
        "#chat-input",
        "e.disabled && e.placeholder.includes('选择工作区')",
    )?;
    create(page, "demo", "样本工作区")?;
    page.until("#chat-input", "!e.disabled && !e.value")?;
    theme_and_records(page, downloads)?;
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: workspace, record revisions, export, theme persistence"
    );
    reader(page, app, dir, downloads)?;
    super::studies::check(page, downloads)?;
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: paper upload, original download, cross-page find, bookmarks and resume"
    );
    let second = chat(page, app, dir, downloads)?;
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: actual NDJSON replies, automatic summary, Markdown export, statistics"
    );
    reader_chat(page)?;
    activity(page, downloads)?;
    edit_branches(page, &second)?;
    super::providers::check(page, model)?;
    retry::check(page)?;
    model.verify()?;
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: edit, erase, failed retry, draft cancellation and branch cursors"
    );
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: isolated reader chat, manual compaction, clear and activity report"
    );
    notes(page, downloads)?;
    super::reader_layout::excerpt(page)?;
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: note revision, draft isolation, sharing and private export"
    );
    templates(page, downloads)?;
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: template review and download, empty second workspace activity"
    );
    recreate(page, dir)
}
