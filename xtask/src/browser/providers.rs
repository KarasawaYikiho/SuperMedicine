//! The fixture owns both compatibility and native routes on an ephemeral port.
//! A preset only fills the form. Listing models and asking questions are
//! separate user actions.
use super::{cdp::Page, fixture::Model};
use crate::Result;
use std::path::Path;

pub(super) fn conflict(page: &mut Page, app: &Path, dir: &Path, model: &Model) -> Result<()> {
    let address = model.ollama();
    let update = |name: &str| {
        super::cli(
            app,
            dir,
            "llm",
            &[
                "add",
                "concurrent",
                "--api-format",
                "ollama",
                "--model",
                name,
                "--base-url",
                &address,
            ],
        )
    };
    update("first")?;
    page.click("[data-tab=settings]")?;
    page.click("[data-settings=models]")?;
    page.text("#llm-current-info", "concurrent · first")?;
    page.click("[data-provider=concurrent][data-action=edit-llm]")?;
    page.value("#llm-model", "first")?;
    page.fill("#llm-model", "unsaved")?;
    update("revised")?;
    page.click("#btn-refresh-llm")?;
    page.text("#llm-current-info", "concurrent · revised")?;
    page.reject_stale_provider()?;
    page.value("#llm-model", "unsaved")?;
    if super::cli(app, dir, "llm", &["show", "concurrent"])?["model"] != "revised" {
        return Err("A stale browser edit overwrote the CLI update".into());
    }
    page.click("#btn-cancel-llm")?;
    let available = super::cli(app, dir, "llm", &["models", "concurrent"])?;
    if available["models"]
        != serde_json::json!([
            {"name":"alpha:small"}, {"name":"sample:local","size":1610612736}
        ])
    {
        return Err("CLI inventory contained missing or private model details".into());
    }
    let revision = available["revision"]
        .as_str()
        .ok_or("Missing provider revision")?;
    let select = [
        "models",
        "concurrent",
        "--select",
        "alpha:small",
        "--revision",
        revision,
        "--confirm",
        "concurrent",
    ];
    let changed = super::cli(app, dir, "llm", &select)?;
    if changed["model"] != "alpha:small"
        || changed["revision"] == revision
        || changed["selected"] != true
    {
        return Err("Confirmed CLI model choice was not applied".into());
    }
    if super::cli(app, dir, "llm", &select).is_ok() {
        return Err("An outdated CLI selection reused its old provider revision".into());
    }
    model.inventories(3)?;
    page.click("#btn-refresh-llm")?;
    page.text("#llm-current-info", "concurrent · alpha:small")?;
    page.click("[data-provider=demo][data-action=switch-llm]")?;
    page.text("#llm-current-info", "demo · local")?;
    page.click("[data-provider=concurrent][data-action=delete-llm]")?;
    page.click(".app-dialog .btn-danger")?;
    page.count("#llm-tbody [data-provider=concurrent]", 0)?;
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: concurrent CLI model update preserves the browser draft and newer revision"
    );
    Ok(())
}

pub(super) fn check(page: &mut Page, model: &Model) -> Result<()> {
    page.click("[data-tab=settings]")?;
    page.click("[data-settings=models]")?;
    page.text("#llm-current-info", "demo · local")?;
    #[cfg(windows)]
    page.text("#credential-storage", "Windows 为当前用户加密")?;
    #[cfg(unix)]
    page.text("#credential-storage", "独立的密钥文件加密")?;
    page.click("#btn-add-llm")?;
    page.value("#llm-api-format", "openai")?;
    page.fill("#llm-provider-name", "local-service")?;
    page.fill("#llm-api-key", "temporary-input")?;
    page.secret_input("#llm-api-key")?;
    page.text("#toast-container", "单行模型密钥")?;
    page.click("#llm-local-presets [data-format=ollama]")?;
    page.value("#llm-api-format", "ollama")?;
    page.until("#llm-installed", "!e.hidden")?;
    page.value("#llm-base-url", "http://127.0.0.1:11434")?;
    page.value("#llm-api-key", "")?;
    page.until("#llm-api-key", "e.disabled && !e.getClientRects().length")?;
    page.text("#llm-endpoint-help", "11434/api/chat")?;
    page.fill("#llm-base-url", "https://example.invalid/api")?;
    page.text("#llm-endpoint-help", "本机回环")?;
    page.until("#llm-installed", "e.hidden")?;
    page.click("#llm-local-presets [data-endpoint='http://127.0.0.1:11434/v1']")?;
    page.value("#llm-api-format", "openai")?;
    page.text("#llm-endpoint-help", "11434/v1/chat/completions")?;
    page.fill("#llm-model", "sample:initial")?;
    page.fill("#llm-api-key", "synthetic-credential")?;
    page.click("#btn-save-llm")?;
    page.text("#llm-current-info", "local-service · sample:initial")?;
    page.click("[data-provider=local-service][data-action=edit-llm]")?;
    page.until("#llm-clear-key", "e.getClientRects().length && !e.checked")?;
    page.value("#llm-api-key", "")?;
    page.fill("#llm-api-key", "another-input")?;
    page.fill("#llm-api-format", "ollama")?;
    page.value("#llm-api-key", "")?;
    page.fill("#llm-base-url", &model.ollama())?;
    page.text("#llm-endpoint-help", &model.ollama())?;
    page.click("#btn-save-llm")?;
    page.text("#toast-container", "明确清除原密钥")?;
    page.click("#llm-clear-key")?;
    page.click("#btn-save-llm")?;
    page.text(".app-dialog", "清除已保存的密钥")?;
    page.key("Escape", 0)?;
    page.count(".app-dialog", 0)?;
    page.until("#llm-clear-key", "e.checked")?;
    page.click("#btn-save-llm")?;
    page.click(".app-dialog .btn-danger")?;
    page.until("#llm-form", "!e.getClientRects().length")?;
    page.click("[data-provider=local-service][data-action=edit-llm]")?;
    page.value("#llm-model", "sample:initial")?;
    page.until("#llm-installed", "!e.hidden")?;
    model.inventories(0)?;
    page.click("#btn-llm-installed")?;
    page.count("#llm-installed-list option", 3)?;
    page.text("#llm-installed-list", "sample:local · 1.5 GiB")?;
    page.until(
        "#llm-installed-list",
        "!e.hidden && !/cloud|private-fixture|bridge/.test(e.textContent)",
    )?;
    page.value("#llm-model", "sample:initial")?;
    page.fill("#llm-installed-list", "sample:local")?;
    page.value("#llm-model", "sample:local")?;
    page.text("#llm-current-info", "local-service · sample:initial")?;
    page.fill("#llm-base-url", "http://127.0.0.1:11434/other")?;
    page.until("#llm-installed", "e.hidden")?;
    page.count("#llm-installed-list option", 0)?;
    page.fill("#llm-base-url", &model.ollama())?;
    page.click("#btn-save-llm")?;
    page.text("#llm-current-info", "local-service · sample:local")?;
    model.inventories(1)?;
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: explicit Ollama inventory, saved proxy prefix and draft-only model choice"
    );
    page.click("[data-provider=local-service][data-action=show-llm]")?;
    page.text(".app-dialog", "Ollama")?;
    page.text(".app-dialog", "未配置")?;
    page.key("Escape", 0)?;
    page.click("[data-tab=chat]")?;
    // A different model cannot adopt a previous provider's context. The
    // recovery action can move the draft only, and must not send it yet.
    page.click("#chat-threads")?;
    page.click("[data-thread='1'] .thread-select")?;
    page.count("#messages .chat-turn", 5)?;
    page.rejected_message("quartzprobe native", "#chat-edit-label", "上下文已失效")?;
    page.until("#chat-agent-mode", "!e.disabled")?;
    page.until("#resume-chat", "!e.disabled")?;
    page.count("#messages .chat-turn", 5)?;
    page.text("#chat-restart", "带草稿新建")?;
    page.click("#chat-restart")?;
    page.count("#messages .chat-turn", 0)?;
    page.value("#chat-input", "quartzprobe native")?;
    page.until("#chat-editing", "e.hidden")?;
    page.text("#chat-context .context-count", "0 / 1024")?;
    page.click("#send-btn")?;
    page.text(
        "#messages .pending .chat-process summary",
        "正在接收模型响应",
    )?;
    page.until(
        "#messages",
        "!/private-fixture|原生服务/.test(e.textContent) && e.querySelector('.pending .chat-prose')?.childNodes.length === 0",
    )?;
    page.until("#chat-agent-mode", "e.disabled")?;
    page.until("#resume-chat", "e.disabled")?;
    model.finish_native_answer()?;
    page.count("#messages .chat-tools", 1)?;
    page.until("#chat-agent-mode", "!e.disabled")?;
    page.until("#resume-chat", "!e.disabled")?;
    page.check_stream(8, false, None)?;
    page.text("#messages", "原生服务")?;
    page.until("#messages", "!e.textContent.includes('private-fixture')")?;
    page.text("#chat-context .context-usage", "输入 79 · 输出 23")?;
    page.click("[data-tab=settings]")?;
    page.click("[data-provider=demo][data-action=switch-llm]")?;
    page.text("#llm-current-info", "demo · local")?;
    page.click("[data-provider=local-service][data-action=delete-llm]")?;
    page.click(".app-dialog .btn-danger")?;
    page.count("#llm-tbody [data-provider=local-service]", 0)?;
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: model presets, credential isolation, native Ollama NDJSON, usage and switching"
    );
    Ok(())
}
