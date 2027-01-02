//! Native details, keyboard activation, refresh and a narrow viewport.
//! The ordinary browser suite uses its existing model fixture unchanged.
use super::cdp::Page;
use crate::Result;
use std::{fs, path::Path, process::Command};

pub(super) fn configure(server: &mut Command, dir: &Path, url: &str) -> Result<()> {
    let path = dir.join("private-diagnostic-source.yaml");
    let file = serde_json::json!({"llm":{"provider":"demo","providers":{"demo":{
        "model":"file-model","base_url":url,"api_format":"openai"
    }}}});
    fs::write(&path, serde_json::to_vec(&file)?)?;
    server
        .env("SM_CONFIG", path)
        .env("SM_LLM_API_KEY", "synthetic-private-marker")
        .env("SM_RAG_TOP_K", "32")
        .env("SM_AGENTS_MAX_RETRIES", "0");
    Ok(())
}

pub(super) fn check(page: &mut Page, isolated: bool) -> Result<()> {
    const DETAILS: &str = "#config-sources";
    const TOGGLE: &str = "#config-sources-toggle";
    page.text("#status-text", "已连接")?;
    page.click("[data-tab=diagnose]")?;
    page.text(
        "#diagnose-config-info .config-current",
        "当前模型由环境变量指定",
    )?;
    page.until(DETAILS, "e?.tagName === 'DETAILS' && !e.open")?;
    page.until(TOGGLE, "e?.tagName === 'SUMMARY' && e.tabIndex === 0")?;
    page.focus(TOGGLE)?;
    page.key("Enter", 0)?;
    page.until(
        DETAILS,
        "e?.open && e.querySelector('dl')?.getClientRects().length",
    )?;
    page.text(DETAILS, "SM_LLM_MODEL")?;
    page.text(DETAILS, "SM_DATA_DIR")?;
    page.text(DETAILS, "数据目录")?;
    page.text(DETAILS, "保存密钥")?;
    #[cfg(windows)]
    page.text(DETAILS, "Windows 当前用户加密")?;
    #[cfg(unix)]
    page.text(
        DETAILS,
        if isolated {
            "加密存储不可用"
        } else {
            "独立密钥文件加密"
        },
    )?;
    page.text(DETAILS, "检索与任务限制")?;
    if isolated {
        page.text(TOGGLE, "2 项未采用")?;
        page.text(DETAILS, "保留更严格的限制")?;
        page.text(DETAILS, "本机代理仅使用专门绑定的密钥")?;
        page.text(DETAILS, "SM_AGENTS_MAX_RETRIES")?;
        page.until("#diagnose-config-info",
            "!/synthetic-private-marker|private-diagnostic-source|file-model|127\\.0\\.0\\.1/.test(e.textContent)")?;
    }
    // A fresh response rebuilds the disclosure. Make sure this actually
    // observes replacement, and that the open state survives the update.
    page.until(DETAILS, "(e.dataset.oldSnapshot='true')")?;
    page.click("#btn-diagnose-config")?;
    page.until(DETAILS, "e?.open && !e.dataset.oldSnapshot")?;
    page.count(DETAILS, 1)?;
    page.mobile_viewport(Some((320, 450)))?;
    page.until("html", "e.clientWidth === 320 && e.scrollWidth === 320")?;
    page.until(DETAILS,"e?.open && Array.from(e.querySelectorAll('dt,dd,summary')).every(n=>n.scrollWidth<=n.clientWidth+1)")?;
    page.click(TOGGLE)?;
    page.until(DETAILS, "e && !e.open")?;
    page.mobile_viewport(None)?;
    page.until("#drawer-menu", "!e.inert && innerWidth > 900")?;
    #[cfg(unix)]
    if isolated {
        page.click("[data-tab=settings]")?;
        page.click("[data-settings=models]")?;
        page.click("#btn-add-llm")?;
        page.text("#credential-storage", "SM_MODEL_KEY_FILE")?;
        page.until("#llm-api-key", "e.disabled")?;
        page.click("#btn-cancel-llm")?;
    }
    println!("[INFO]BROWSER_SCENARIO_PASSED: configuration sources, disclosure and narrow layout");
    Ok(())
}
