//! Local settings, provider configuration, journal and diagnostics.
mod endpoint;
mod logs;
mod permissions;
mod providers;
pub(crate) use providers::credential_storage;
mod sources;
#[cfg(test)]
mod tests;

use crate::{api, dom::*};
use serde_json::{Value, json};
use std::{cell::Cell, thread::LocalKey};
use wasm_bindgen::JsValue;

// Coalesce repeated reads. A successful mutation retires pending snapshots
// before refreshing, so an older read cannot overwrite the newer result.
struct Gate {
    revision: Cell<u64>,
    pending: Cell<bool>,
}
impl Gate {
    const fn new() -> Self {
        Self {
            revision: Cell::new(0),
            pending: Cell::new(false),
        }
    }
    fn start(&self) -> Option<u64> {
        if self.pending.replace(true) {
            return None;
        }
        Some(self.revision.get())
    }
    fn invalidate(&self) {
        self.revision.set(self.revision.get() + 1);
        self.pending.set(false);
    }
    fn finish(&self, token: u64) -> bool {
        if token != self.revision.get() {
            return false;
        }
        self.invalidate();
        true
    }
}
async fn load(gate: &'static LocalKey<Gate>, url: &str) -> Result<Option<Value>, JsValue> {
    let Some(token) = gate.with(Gate::start) else {
        return Ok(None);
    };
    let result = api::get(url).await;
    if !gate.with(|g| g.finish(token)) {
        return Ok(None);
    }
    result.map(Some)
}
thread_local! {
    static SETTINGS:Gate=const{Gate::new()};
    static DIAGNOSTICS:Gate=const{Gate::new()};
    static LOG_DRAFT:Cell<bool>=const{Cell::new(false)};
    static MULTI_DRAFT:Cell<bool>=const{Cell::new(false)};
    static MOUNTED:Cell<bool>=const{Cell::new(false)};
}

pub fn can_leave() -> bool {
    !MOUNTED.get()
        || (!providers::pending()
            && !permissions::pending()
            && !LOG_DRAFT.get()
            && !MULTI_DRAFT.get()
            && value("log-message").trim().is_empty()
            && ![
                "btn-save-log",
                "btn-set-multi-agent",
                "btn-save-log-settings",
            ]
            .iter()
            .any(|id| el(id).has_attribute("disabled")))
}
pub fn clear_credentials() {
    if MOUNTED.get() {
        providers::leave();
        permissions::leave();
    }
}

pub fn mount() -> Ui {
    if MOUNTED.get() || document().get_element_by_id("tab-settings").is_none() {
        return Ok(());
    }
    providers::mount()?;
    permissions::mount()?;
    logs::mount()?;
    on("settings-log-limit-gib", "input", |_| LOG_DRAFT.set(true))?;
    on("multi-agent-enabled", "change", |_| MULTI_DRAFT.set(true))?;
    action("btn-refresh-settings", async || {
        task(providers::refresh());
        settings().await
    })?;
    action("btn-refresh-permissions", settings)?;
    action("btn-save-log-settings", set_limit)?;
    action("btn-set-multi-agent", set_multi)?;
    for (id, topic) in [
        ("btn-refresh-diagnose", "all"),
        ("btn-run-all-diagnostics", "all"),
        ("btn-diagnose-config", "config"),
        ("btn-diagnose-llm", "llm"),
        ("btn-diagnose-install", "install"),
    ] {
        click(id, move || task(diagnose(topic)))?;
    }
    MOUNTED.set(true);
    Ok(())
}

pub fn refresh(page: &str) {
    if !MOUNTED.get() {
        return;
    }
    if page != "settings" || el("settings-permissions").hidden() {
        permissions::leave();
    }
    match page {
        "settings" if !el("settings-models").hidden() => task(providers::refresh()),
        "settings" if !el("settings-general").hidden() || !el("settings-permissions").hidden() => {
            task(settings())
        }
        "logs" => task(logs::refresh()),
        "diagnose" => task(diagnose("all")),
        _ => {}
    }
}

const GIB: u64 = 1 << 30;
const CAPACITY: &str = "日志容量须在 1 KiB 至 1024 GiB 之间。";
const SETTINGS_URL: &str = "/api/v1/settings";
fn limit(data: &Value) -> Result<u64, &'static str> {
    data["application_log"]["max_total_bytes"]
        .as_u64()
        .filter(|n| (1024..=1024 * GIB).contains(n))
        .ok_or("当前日志容量不可用，请刷新设置。")
}
fn parse_limit(input: &str) -> Result<u64, &'static str> {
    let bytes = input.trim().parse::<f64>().map_err(|_| CAPACITY)? * GIB as f64;
    if !(1024.0..=(1024 * GIB) as f64).contains(&bytes) {
        return Err(CAPACITY);
    }
    Ok(bytes.round() as u64)
}
fn display_limit(bytes: u64) {
    let gib = (bytes as f64 / GIB as f64).to_string();
    if !LOG_DRAFT.get() {
        set("settings-log-limit-gib", &gib);
    }
    text(
        "settings-log-info",
        &format!("当前上限为 {gib} GiB（{bytes} 字节）"),
    );
}
fn display_multi(enabled: bool) {
    if !MULTI_DRAFT.get() {
        set(
            "multi-agent-enabled",
            if enabled { "true" } else { "false" },
        );
    }
    text(
        "multi-agent-info",
        if enabled {
            "已启用。任务将经过完整的四角色流程。"
        } else {
            "已关闭。任务使用单流程。"
        },
    );
}
async fn settings() -> Ui {
    let Some(data) = load(&SETTINGS, SETTINGS_URL).await? else {
        return Ok(());
    };
    let enabled = match field(&data["agents"], "mode") {
        "multi" => true,
        "single" => false,
        _ => return Err("协作状态不可用，请刷新设置。".into()),
    };
    display_limit(limit(&data)?);
    display_multi(enabled);
    let permission = permissions::display(&data["permission"])?;
    let overview = reset("settings-overview-info");
    for (label, value) in [
        (
            "协作流程",
            if enabled {
                "四角色协作".into()
            } else {
                "单流程".into()
            },
        ),
        ("权限", permission.to_owned()),
        (
            "RAG",
            if data["rag"]["provider"] == "local" {
                "本机检索".into()
            } else {
                "待检查".into()
            },
        ),
        (
            "实验记录",
            data["study_records"]["templates"]
                .as_u64()
                .map(|n| format!("{n} 个模板"))
                .unwrap_or_else(|| "待检查".into()),
        ),
    ] {
        let line = child(&overview, "div", "status-row", "");
        child(&line, "span", "", label);
        child(&line, "strong", "", &value);
    }
    Ok(())
}

async fn set_limit() -> Ui {
    let name = "settings-log-limit-gib";
    let bytes = parse_limit(&value(name))?;
    // Request the live baseline even when an older settings page remains open.
    let current = limit(&api::get(SETTINGS_URL).await?)?;
    if parse_limit(&value(name)) != Ok(bytes) {
        return Ok(());
    }
    if bytes<current && !crate::confirm("降低日志容量上限",&format!(
        "上限将从 {current} 字节降低至 {bytes} 字节。超出容量的旧日志会立即删除且无法恢复。确定继续？")).await{
        return Ok(())
    }
    if parse_limit(&value(name)) != Ok(bytes) {
        return Ok(());
    }
    if bytes != current {
        let reply = api::request(
            "POST",
            "/api/v1/settings/application-log",
            Some(&json!({"max_total_bytes":bytes})),
        )
        .await?;
        if reply["max_total_bytes"] != bytes {
            return Err("未能确认新容量，请刷新设置。".into());
        }
        SETTINGS.with(Gate::invalidate);
        invalidate_diagnostics();
        logs::invalidate();
    }
    if parse_limit(&value(name)) == Ok(bytes) {
        LOG_DRAFT.set(false);
    }
    display_limit(bytes);
    notify("日志容量设置已应用。");
    Ok(())
}
async fn set_multi() -> Ui {
    let choice = value("multi-agent-enabled");
    let enabled = choice.parse::<bool>().map_err(|_| "请选择协作模式。")?;
    let reply = api::request(
        "POST",
        "/api/v1/multi-agent",
        Some(&json!({"enabled":enabled})),
    )
    .await?;
    if reply["enabled"] != enabled {
        return Err("未能确认协作模式，请重新读取。".into());
    }
    if value("multi-agent-enabled") == choice {
        MULTI_DRAFT.set(false);
    }
    SETTINGS.with(Gate::invalidate);
    display_multi(enabled);
    notify("协作模式已应用。");
    task(crate::projects::status());
    settings().await
}

fn installation_mode(section: &Value) -> &'static str {
    match section["mode"].as_str() {
        Some("installed_cli") => "Rust · 命令行安装",
        Some("installed_desktop") => "Rust · 完整安装",
        Some("portable") => "Rust · 便携运行",
        Some("absent") => "Rust · 原程序已移除或移动",
        _ => "Rust · 安装状态待核对",
    }
}

fn diagnostic(topic: &str, section: &Value) {
    let disclosure = (topic == "config").then(sources::Disclosure::capture);
    let container = reset(&format!("diagnose-{topic}-info"));
    let ok = section["ok"] == true;
    let label = match (topic, ok) {
        ("config", true) => "配置可用",
        ("config", false) => "配置不可用",
        ("llm", true) => "模型配置完整",
        ("llm", false) => "模型配置不完整",
        (_, true) => "安装环境可用",
        (_, false) => "安装环境需检查",
    };
    child(
        &container,
        "span",
        if ok {
            "status-badge success"
        } else {
            "status-badge error"
        },
        label,
    );
    match topic {
        "config" => {
            if let Some(count) = section["providers"].as_u64() {
                child(&container, "p", "", &format!("已配置 {count} 个模型服务。"));
            }
            if let Some(bytes) = section["log_limit"].as_u64() {
                child(&container, "p", "", &format!("日志上限为 {bytes} 字节。"));
            }
            if let Some(state) = disclosure {
                state.render(&container, section);
            }
        }
        "llm" => {
            let name = field(section, "provider");
            let model = field(section, "model");
            if !name.is_empty() && !endpoint::sensitive(name) && !endpoint::sensitive(model) {
                child(&container, "p", "", &format!("{name} · {model}"));
            }
            if section["key_locked"] == true {
                child(
                    &container,
                    "p",
                    "text-error",
                    "密钥已锁定，请检查模型服务的密钥保护设置。",
                );
            } else if !ok {
                child(&container, "p", "text-error", "请检查服务配置和密钥。");
            }
            if section["network_tested"] != true {
                child(
                    &container,
                    "p",
                    "text-muted",
                    "仅核对本机设置，未测试网络连接。",
                );
            }
        }
        _ => {
            child(&container, "p", "", installation_mode(section));
            for key in [
                "entrypoints",
                "installation",
                "cli",
                "gui",
                "resources",
                "removal",
                "data_root",
                "library",
                "runtime",
            ] {
                let check = &section["checks"][key];
                if check.is_null() {
                    continue;
                }
                let line = child(&container, "p", "", "");
                let passed = check["ok"] == true;
                child(
                    &line,
                    "span",
                    if passed {
                        "diagnostic-mark success"
                    } else {
                        "diagnostic-mark error"
                    },
                    if passed { "✓ " } else { "✗ " },
                );
                child(
                    &line,
                    "span",
                    "",
                    &format!("{} · {}", field(check, "label"), field(check, "detail")),
                );
            }
        }
    }
    let date = js_sys::Date::new(&JsValue::from_str(field(section, "checked_at")));
    if date.get_time().is_finite() {
        let local = String::from(date.to_locale_string("zh-CN", &JsValue::UNDEFINED));
        child(
            &container,
            "p",
            "diagnostic-checked-at",
            &format!("本次检查 {local}"),
        );
    }
}
fn invalidate_diagnostics() {
    DIAGNOSTICS.with(Gate::invalidate);
    for button in query("#tab-diagnose button") {
        flag(&button, "disabled", false);
    }
    if el("tab-diagnose").class_list().contains("active") {
        task(diagnose("all"));
    }
}
async fn diagnose(topic: &str) -> Ui {
    let Some(token) = DIAGNOSTICS.with(Gate::start) else {
        return Ok(());
    };
    let buttons = query("#tab-diagnose button");
    for button in &buttons {
        flag(button, "disabled", true);
    }
    let url = if topic == "all" {
        "/api/v1/diagnose".to_owned()
    } else {
        format!("/api/v1/diagnose/{topic}")
    };
    let result = api::get(&url).await;
    if !DIAGNOSTICS.with(|g| g.finish(token)) {
        return Ok(());
    }
    for button in &buttons {
        flag(button, "disabled", false);
    }
    let sections = if topic == "all" {
        &["config", "llm", "install"][..]
    } else {
        std::slice::from_ref(&topic)
    };
    for &key in sections {
        match &result {
            Ok(data) => diagnostic(key, if topic == "all" { &data[key] } else { data }),
            Err(_) => text(&format!("diagnose-{key}-info"), "检查未完成，请重试。"),
        }
    }
    result.map(|_| ())
}
