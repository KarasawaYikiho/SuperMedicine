mod inventory;

use super::{
    Gate,
    endpoint::{self, Endpoint, sensitive},
    load,
};
use crate::{api, dialog::Dialog, dom::*};
use serde::Deserialize;
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use wasm_bindgen::JsValue;

const PROVIDERS: &str = "/api/v1/llm/providers";
const UNAVAILABLE: &str = "服务配置不完整，请刷新提供商列表。";

#[derive(Clone, Deserialize)]
struct Provider {
    provider: String,
    revision: String,
    #[serde(default)]
    invalid_config: bool,
    model: String,
    api_format: String,
    base_url: String,
    has_api_key: bool,
    key_locked: bool,
    read_only: bool,
    remote: bool,
    selected: bool,
}
impl Provider {
    fn identity_ok(&self) -> bool {
        valid_name(&self.provider)
            && self.revision.len() == 64
            && self.revision.bytes().all(|b| b.is_ascii_hexdigit())
            && if self.invalid_config {
                !self.read_only
                    && self.model.is_empty()
                    && self.api_format.is_empty()
                    && self.base_url.is_empty()
            } else {
                !self.model.is_empty() && self.model.len() <= 256 && !sensitive(&self.model)
            }
    }
    fn guarded(&self, path: &str) -> String {
        format!("{path}?expected_revision={}", self.revision)
    }
    fn destination(&self) -> Result<Endpoint, &'static str> {
        let endpoint = endpoint::parse(&self.base_url, &self.api_format)?;
        if endpoint.remote != self.remote {
            return Err(UNAVAILABLE);
        }
        Ok(endpoint)
    }
    fn check_update(&self, endpoint: &Endpoint, replacing: bool) -> Result<(), &'static str> {
        if self.read_only {
            return Err("该提供商使用只读配置，无法修改。");
        }
        if self.key_locked && !replacing {
            return Err("原密钥不可用，请重新输入或明确清除。");
        }
        if !replacing && self.has_api_key && self.destination().as_ref() != Ok(endpoint) {
            return Err("地址或接口格式已改变。请重新输入密钥，或明确清除原密钥。");
        }
        Ok(())
    }
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !matches!(name, "." | "..")
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || "-_.".contains(c))
        && !sensitive(name)
}

thread_local! {
    static LIST:Gate=const{Gate::new()};
    static CACHE:RefCell<Vec<Provider>>=const{RefCell::new(Vec::new())};
    static REVISION:Cell<u64>=const{Cell::new(0)};
    // A reload may update the table, but must not rebase an open edit.
    static EDITING:RefCell<Option<Provider>>=const{RefCell::new(None)};
    static DIRTY:Cell<bool>=const{Cell::new(false)};
    static BUSY:Cell<bool>=const{Cell::new(false)};
    static KEY_STORAGE:Cell<bool>=const{Cell::new(false)};
}

pub(crate) fn credential_storage(kind: &str) {
    let available = matches!(kind, "windows_dpapi_user" | "model_key_file");
    if KEY_STORAGE.replace(available) && !available {
        revision();
        clear_key();
    }
    disable(
        "llm-api-key",
        !available || value("llm-api-format") == "ollama",
    );
    text(
        "credential-storage",
        match kind {
            "windows_dpapi_user" => "密钥由 Windows 为当前用户加密。",
            "model_key_file" => "模型密钥使用独立的密钥文件加密。",
            "unavailable" => {
                "保存密钥前请设置 SM_MODEL_KEY_FILE 并重启。也可使用临时环境配置或无密钥的本机服务。"
            }
            _ => "暂时无法确认密钥保护方式，请重新连接服务。",
        },
    );
}

pub(super) fn pending() -> bool {
    DIRTY.get() || BUSY.get()
}
fn revision() -> u64 {
    REVISION.replace(REVISION.get() + 1) + 1
}
fn cached(name: &str) -> Option<Provider> {
    CACHE.with_borrow(|items| items.iter().find(|p| p.provider == name).cloned())
}
fn editing(name: &str) -> Option<Provider> {
    EDITING.with_borrow(|item| item.as_ref().filter(|p| p.provider == name).cloned())
}
fn clear_key() {
    set("llm-api-key", "");
    input("llm-clear-key").set_checked(false);
}
pub(super) fn leave() {
    revision();
    inventory::reset_lookup();
    clear_key();
}

fn fill(p: Option<&Provider>) {
    leave();
    DIRTY.set(false);
    EDITING.set(p.cloned());
    hide("llm-repair", !p.is_some_and(|item| item.invalid_config));
    hide("llm-key-locked", !p.is_some_and(|item| item.key_locked));
    set("llm-provider-name", p.map_or("", |p| &p.provider));
    set(
        "llm-api-format",
        p.filter(|p| !p.invalid_config)
            .map_or("openai", |p| &p.api_format),
    );
    set("llm-base-url", p.map_or("", |p| &p.base_url));
    set("llm-model", p.map_or("", |p| &p.model));
    describe();
}
fn describe() {
    let url = value("llm-base-url");
    let format = value("llm-api-format");
    let native = format == "ollama";
    hide("llm-secret-field", native);
    disable("llm-api-key", native || !KEY_STORAGE.get());
    let name = value("llm-provider-name").trim().to_lowercase();
    let stored = editing(&name)
        .or_else(|| cached(&name))
        .is_some_and(|p| !p.read_only && (p.has_api_key || p.key_locked));
    hide("llm-clear-field", !stored);
    if !stored {
        input("llm-clear-key").set_checked(false);
    }
    let help = if native && url.trim().is_empty() {
        "选择本机 Ollama 预设，或填写地址及代理前缀。使用本机已下载的模型。".to_owned()
    } else if url.trim().is_empty() {
        "支持本机服务、反向代理及自定义路径。请填写服务实际提供的模型名称。".to_owned()
    } else {
        match endpoint::parse(&url, &format) {
            Ok(p) if native => format!(
                "本机 Ollama · {}{}。使用已下载的模型，原生接口无需密钥。{}",
                p.base,
                p.route,
                if stored {
                    "保存前请确认清除旧密钥。"
                } else {
                    ""
                }
            ),
            // Do not echo the address or expose partial password matches as
            // someone types. The complete key is checked on submission.
            Ok(p) if !value("llm-api-key").is_empty() => format!(
                "{} · 接口路径 {}。请核对接收文献和密钥的服务。",
                if p.remote {
                    "远程服务"
                } else {
                    "本机服务"
                },
                p.route
            ),
            Ok(p) => format!(
                "{} · {}{}{}",
                if p.remote {
                    "远程服务"
                } else {
                    "本机服务"
                },
                p.base,
                p.route,
                if p.remote {
                    "。请核对接收文献的服务。"
                } else {
                    "。无鉴权时可留空密钥。使用反向代理时，请核对上游服务。"
                }
            ),
            Err(msg) => msg.into(),
        }
    };
    text("llm-endpoint-help", &help);
    inventory::sync();
}
fn render(items: &[Provider]) {
    let table = reset("llm-tbody");
    let active = items.iter().find(|p| p.selected);
    let mut summary = active.map_or("未选择提供商".to_owned(), |p| {
        format!(
            "{} · {}",
            p.provider,
            if p.invalid_config {
                "需重新配置"
            } else {
                &p.model
            }
        )
    });
    if active.is_some_and(|p| p.key_locked) {
        summary.push_str(" · 密钥不可用，请恢复密钥。");
    }
    text("llm-current-info", &summary);
    if items.is_empty() {
        empty(&table, 4, "尚未配置提供商");
    }
    for p in items {
        let tr = row(&table, &[&p.provider, &p.model, "", ""]);
        let cell = tr.last_element_child().expect("action cell");
        let status = cell.previous_element_sibling().expect("status cell");
        let label = if p.invalid_config {
            "需重新配置"
        } else if p.key_locked {
            "密钥不可用"
        } else if p.selected {
            "当前"
        } else {
            "可用"
        };
        child(
            &status,
            "span",
            if p.selected && !p.key_locked && !p.invalid_config {
                "status-badge success"
            } else {
                "status-badge info"
            },
            label,
        );
        let control = |action: &str, label: &str| {
            let b = button(&cell, action, label);
            attr(&b, "data-provider", &p.provider);
            attr(&b, "aria-label", &format!("{label} · {}", p.provider));
            b
        };
        if !p.invalid_config {
            control("show-llm", "详情");
        }
        if !p.invalid_config && !p.key_locked && !p.selected {
            control("switch-llm", "切换");
        }
        if p.read_only {
            child(&cell, "span", "text-muted", "只读");
        } else {
            control(
                "edit-llm",
                if p.invalid_config {
                    "重新配置"
                } else if p.key_locked {
                    "恢复密钥"
                } else {
                    "编辑"
                },
            );
            control("delete-llm", "删除").set_class_name("btn btn-sm btn-danger");
        }
    }
}

pub(super) async fn refresh() -> Ui {
    let Some(data) = load(&LIST, PROVIDERS).await? else {
        return Ok(());
    };
    let items: Vec<Provider> =
        serde_json::from_value(data["providers"].clone()).map_err(|_| UNAVAILABLE)?;
    if !items.iter().all(Provider::identity_ok) {
        return Err(UNAVAILABLE.into());
    }
    render(&items);
    CACHE.set(items);
    describe();
    Ok(())
}
async fn replace_form(token: u64) -> bool {
    (!DIRTY.get() || crate::confirm("替换服务配置", "当前配置尚未保存，确定放弃这些更改？").await)
        && token == REVISION.get()
}
async fn inspect(name: String, edit: bool) -> Ui {
    let token = revision();
    if edit && !replace_form(token).await {
        return Ok(());
    }
    let data = api::get(&format!("{PROVIDERS}/{}", encode(&name))).await;
    if token != REVISION.get() {
        return Ok(());
    }
    let p: Provider = serde_json::from_value(data?).map_err(|_| UNAVAILABLE)?;
    if p.provider != name || !p.identity_ok() {
        return Err(UNAVAILABLE.into());
    }
    if edit {
        if p.read_only {
            return Err("该提供商使用只读配置。".into());
        }
        if !p.invalid_config {
            p.destination()?;
        }
        fill(Some(&p));
        panel("llm-form", true);
        return el(if p.invalid_config {
            "llm-api-format"
        } else if p.key_locked && KEY_STORAGE.get() {
            "llm-api-key"
        } else {
            "llm-provider-name"
        })
        .focus();
    }
    let destination = p.destination()?;
    let detail = Dialog::new("模型服务详情");
    for (name, value) in [
        ("提供商", p.provider.as_str()),
        ("模型", p.model.as_str()),
        ("接口格式", endpoint::format_label(destination.format)),
        ("BaseURL", destination.base.as_str()),
        (
            "连接范围",
            if p.remote {
                "远程服务"
            } else {
                "本机服务"
            },
        ),
        ("配置权限", if p.read_only { "只读" } else { "可编辑" }),
        (
            "密钥状态",
            if p.key_locked {
                "密钥不可用，需重新输入或清除"
            } else if p.has_api_key {
                "已配置"
            } else {
                "未配置"
            },
        ),
    ] {
        detail.line(name, value);
    }
    detail.show("", false).await;
    Ok(())
}

// Do not cache a password, use it in diagnostics, or copy it between endpoints.
fn payload(
    name: &str,
    model: &str,
    destination: &Endpoint,
    key: &str,
    clear: bool,
) -> Result<Value, &'static str> {
    if !valid_name(name) {
        return Err("提供商名称只能包含字母、数字、短横线、下划线和点。");
    }
    if model.is_empty() || model.len() > 256 || sensitive(model) {
        return Err("请检查模型名称。");
    }
    if destination.format == "ollama" {
        if endpoint::ollama_cloud(model) {
            return Err("请填写 Ollama 已下载的本机模型，移除云端标签。");
        }
        if !key.is_empty() {
            return Err("Ollama 本机原生接口不使用密钥。");
        }
    }
    if !key.is_empty() && clear {
        return Err("不能同时填写新密钥和清除旧密钥。");
    }
    if key.len() > 4096
        || !key.bytes().all(|b| b.is_ascii_graphic())
        || destination.contains_key(key)
        || (!key.is_empty() && (name.contains(key) || model.contains(key)))
    {
        return Err("请检查密钥格式，密钥只能填写在专用输入框中。");
    }
    let mut data = json!({"provider":name,"model":model,"base_url":destination.base,"api_format":destination.format,"clear_api_key":clear});
    if !key.is_empty() {
        data["api_key"] = json!(key);
    }
    Ok(data)
}
async fn save() -> Ui {
    let name = value("llm-provider-name").trim().to_lowercase();
    let model = value("llm-model").trim().to_owned();
    let destination = endpoint::parse(&value("llm-base-url"), &value("llm-api-format"))?;
    let clear = input("llm-clear-key").checked();
    let has_new_key = !value("llm-api-key").is_empty();
    if has_new_key && !KEY_STORAGE.get() {
        return Err("密钥存储不可用，请核对保护设置。".into());
    }
    let token = revision();
    let original = editing(&name);
    let overwrite = original.is_none();
    let prior = original.or_else(|| cached(&name));
    if let Some(prior) = &prior {
        prior.check_update(&destination, clear || has_new_key)?;
        let erase = clear && (prior.has_api_key || prior.key_locked);
        if overwrite || erase {
            let action = if erase {
                "更新配置并清除已保存的密钥"
            } else {
                "覆盖该提供商的现有配置"
            };
            if !crate::confirm("更新模型服务", &format!("确定为「{name}」{action}？")).await
                || token != REVISION.get()
            {
                return Ok(());
            }
        }
    }
    let body = payload(&name, &model, &destination, &value("llm-api-key"), clear)?;
    set("llm-api-key", "");
    let path = prior.map_or_else(
        || format!("{PROVIDERS}?create_only=true"),
        |p| p.guarded(PROVIDERS),
    );
    let saved = api::request("POST", &path, Some(&body))
        .await
        .map_err(|err| {
            JsValue::from_str(if api::Problem::ModelChanged.matches(&err) {
                "配置已在其他窗口更改。请刷新列表并重新打开编辑。"
            } else if has_new_key {
                "保存失败，请核对服务配置并重新输入密钥。"
            } else {
                "保存失败，请核对服务地址、接口格式及密钥状态。"
            })
        })?;
    if field(&saved, "provider") != name {
        return Err(UNAVAILABLE.into());
    }
    if token == REVISION.get() {
        fill(None);
        panel("llm-form", false);
    }
    notify("模型服务已保存并选中。");
    changed().await
}
async fn change(action: &str, name: &str) -> Ui {
    let p = cached(name).ok_or(UNAVAILABLE)?;
    if action == "delete-llm" {
        if p.read_only {
            return Err("该提供商使用只读配置。".into());
        }
        if !crate::confirm(
            "删除模型服务",
            &format!("确定删除「{name}」及其已保存的密钥？"),
        )
        .await
        {
            return Ok(());
        }
        api::request(
            "DELETE",
            &p.guarded(&format!("{PROVIDERS}/{}", encode(name))),
            None,
        )
        .await?;
        if editing(name).is_some() {
            fill(None);
            panel("llm-form", false);
        }
        notify("模型服务已删除。");
    } else {
        if p.invalid_config {
            return Err("请先重新配置模型服务。".into());
        }
        if p.key_locked {
            return Err("请先恢复密钥。".into());
        }
        api::request(
            "POST",
            &p.guarded("/api/v1/llm/switch"),
            Some(&json!({"provider":name})),
        )
        .await?;
        notify("当前模型服务已切换。");
    }
    changed().await
}
async fn changed() -> Ui {
    LIST.with(Gate::invalidate);
    super::invalidate_diagnostics();
    task(crate::projects::status());
    refresh().await
}

fn write(future: impl std::future::Future<Output = Ui> + 'static) {
    if BUSY.replace(true) {
        return;
    }
    disable("btn-save-llm", true);
    task(async move {
        let result = future.await;
        BUSY.set(false);
        disable("btn-save-llm", false);
        result
    })
}

pub(super) fn mount() -> Ui {
    inventory::mount()?;
    guard_secret("llm-api-key", 4096, || {
        notify("未粘贴。请使用不含空格的单行模型密钥。");
    })?;
    action("btn-refresh-llm", refresh)?;
    click("btn-add-llm", || {
        let token = revision();
        task(async move {
            if replace_form(token).await {
                fill(None);
                panel("llm-form", true);
                el("llm-provider-name").focus()?;
            }
            Ok(())
        });
    })?;
    click("btn-cancel-llm", || {
        fill(None);
        panel("llm-form", false);
    })?;
    on("llm-form", "input", |event| {
        let Some(field) = target(&event, "input, select") else {
            return;
        };
        if field.id() == "llm-installed-list" {
            return;
        }
        revision();
        DIRTY.set(true);
        match field.id().as_str() {
            "llm-model" => inventory::reset_lookup(),
            "llm-provider-name" | "llm-api-format" | "llm-base-url" => {
                clear_key();
                if field.id() == "llm-provider-name" {
                    hide("llm-key-locked", true);
                    hide("llm-repair", true);
                }
                describe();
            }
            "llm-clear-key" if input("llm-clear-key").checked() => {
                set("llm-api-key", "");
                describe();
            }
            "llm-api-key" => {
                input("llm-clear-key").set_checked(false);
                describe();
            }
            _ => {}
        }
    })?;
    on("llm-local-presets", "click", |event| {
        let Some(btn) = target(&event, "button[data-endpoint]") else {
            return;
        };
        let preset = data(&btn, "endpoint");
        let format = btn
            .get_attribute("data-format")
            .unwrap_or_else(|| "openai".into());
        if !endpoint::parse(&preset, &format).is_ok_and(|p| !p.remote) {
            return;
        }
        clear_key();
        set("llm-api-format", &format);
        set("llm-base-url", &preset);
        revision();
        DIRTY.set(true);
        describe();
        let _ = el("llm-model").focus();
    })?;
    click("btn-save-llm", || write(save()))?;
    on("llm-tbody", "click", |event| {
        let Some(btn) = target(&event, "button[data-provider]") else {
            return;
        };
        let provider = data(&btn, "provider");
        if !valid_name(&provider) || BUSY.get() {
            return;
        }
        let action = data(&btn, "action");
        match action.as_str() {
            "show-llm" | "edit-llm" => task(inspect(provider, action == "edit-llm")),
            "switch-llm" | "delete-llm" => write(async move { change(&action, &provider).await }),
            _ => {}
        }
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn prior() -> Provider {
        Provider {
            provider: "local".into(),
            revision: "a".repeat(64),
            invalid_config: false,
            model: "test".into(),
            api_format: "openai".into(),
            base_url: "http://127.0.0.1:1234/v1".into(),
            has_api_key: true,
            key_locked: false,
            read_only: false,
            remote: false,
            selected: true,
        }
    }
    #[test]
    fn an_edit_keeps_its_original_revision_across_a_background_refresh() {
        let original = prior();
        let mut refreshed = original.clone();
        refreshed.revision = "b".repeat(64);
        EDITING.set(Some(original.clone()));
        CACHE.set(vec![refreshed.clone()]);
        assert_eq!(
            editing("local").unwrap().guarded(PROVIDERS),
            format!("{PROVIDERS}?expected_revision={}", original.revision)
        );
        assert_eq!(cached("local").unwrap().revision, refreshed.revision);
        assert!(editing("other").is_none());
        EDITING.set(None);
        CACHE.set(Vec::new());
    }
    #[test]
    fn repair_only_accepts_redacted_unusable_profiles_and_safe_revisions() {
        let mut broken = prior();
        broken.invalid_config = true;
        assert!(!broken.identity_ok());
        broken.api_format.clear();
        broken.base_url.clear();
        broken.model.clear();
        broken.key_locked = true;
        assert!(broken.identity_ok());
        let destination = prior().destination().unwrap();
        assert!(broken.check_update(&destination, false).is_err());
        assert!(broken.check_update(&destination, true).is_ok());
        broken.revision.replace_range(..1, "&");
        assert!(!broken.identity_ok());
    }
    #[test]
    fn credentials_are_not_reused_for_changed_destinations_or_protocols() {
        let mut prior = prior();
        let alias = endpoint::parse("http://localhost:1234/v1/chat/completions", "openai").unwrap();
        assert!(prior.check_update(&alias, false).is_ok());
        for changed in [
            endpoint::parse("http://localhost:1234/v1", "responses").unwrap(),
            endpoint::parse("https://example.invalid/v1", "openai").unwrap(),
        ] {
            assert!(prior.check_update(&changed, false).is_err());
            assert!(prior.check_update(&changed, true).is_ok());
        }
        prior.key_locked = true;
        assert!(prior.check_update(&alias, false).is_err());
        prior.read_only = true;
        assert!(prior.check_update(&alias, true).is_err());
    }
    #[test]
    fn local_ollama_requires_a_downloaded_model_and_explicit_credential_removal() {
        let dest = endpoint::parse("http://localhost:11434/proxy/api/chat", "ollama").unwrap();
        assert_eq!(endpoint::format_label(dest.format), "Ollama");
        assert!(prior().check_update(&dest, false).is_err());
        assert!(prior().check_update(&dest, true).is_ok());
        let body = payload("local", "cloud-team/sample:latest", &dest, "", true).unwrap();
        assert_eq!(body["api_format"], "ollama");
        assert_eq!(body["base_url"], "http://127.0.0.1:11434/proxy");
        assert!(body.get("api_key").is_none());
        assert_eq!(body["clear_api_key"], true);
        assert!(payload("local", "sample:7b-cloud", &dest, "", false).is_err());
        assert!(payload("local", "sample", &dest, "marker", false).is_err());
    }
    #[test]
    fn payload_omits_blank_password_and_never_places_it_in_another_field() {
        let dest = prior().destination().unwrap();
        let blank = payload("local", "test", &dest, "", false).unwrap();
        assert!(blank.get("api_key").is_none());
        let fresh = payload("local", "test", &dest, "synthetic", false).unwrap();
        assert_eq!(fresh["api_key"], "synthetic");
        assert!(payload("local", "test", &dest, "synthetic", true).is_err());
        assert!(payload("local", "test-synthetic", &dest, "synthetic", false).is_err());
        assert!(payload("local", "test", &dest, "has spaces", false).is_err());
        assert!(payload("..", "test", &dest, "", false).is_err());
        let encoded = endpoint::parse("https://example.invalid/synth%65tic/v1", "openai").unwrap();
        assert!(payload("local", "test", &encoded, "synthetic", false).is_err());
    }
}
