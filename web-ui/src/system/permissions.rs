//! Preview and approval are separate. Full directory names are fetched only
//! while the user has explicitly opened the directory list.
use super::{Gate, SETTINGS, settings};
use crate::{api, dom::*};
use serde_json::{Value, json};
use std::cell::Cell;
use wasm_bindgen::JsValue;

thread_local! {
    static DIRECTORY_REV:Cell<u64>=const{Cell::new(0)};
    static CHECK_REV:Cell<u64>=const{Cell::new(0)};
    static MODE_DRAFT:Cell<bool>=const{Cell::new(false)};
    static REVOKING:Cell<bool>=const{Cell::new(false)};
}
pub(super) fn pending() -> bool {
    REVOKING.get()
        || ["btn-permission-mode", "btn-permission-add"]
            .iter()
            .any(|id| el(id).has_attribute("disabled"))
}

fn clear_decision() {
    CHECK_REV.set(CHECK_REV.get() + 1);
    text("permission-decision", "");
}
fn clear_list() {
    DIRECTORY_REV.set(DIRECTORY_REV.get() + 1);
    reset("permission-list");
}
fn clear_grant() {
    set("permission-code", "");
    set("permission-directory", "");
}
pub(super) fn leave() {
    flag(&el("permission-roots"), "open", false);
    flag(&el("permission-add"), "open", false);
    clear_grant();
    clear_list();
    clear_decision();
    set("permission-path", "");
}
pub(super) fn mount() -> Ui {
    on("permission-mode", "change", |_| MODE_DRAFT.set(true))?;
    on("permission-path", "input", |_| clear_decision())?;
    on("permission-operation", "change", |_| clear_decision())?;
    on("permission-roots", "toggle", |_| refresh_list())?;
    on("permission-add", "toggle", |_| {
        if !el("permission-add").has_attribute("open") {
            clear_grant()
        }
    })?;
    on("permission-list", "click", |event| {
        let Some(button) = target(&event, "[data-action=revoke-root]") else {
            return;
        };
        if REVOKING.replace(true) {
            return;
        }
        let path = data(&button, "path");
        let rev = DIRECTORY_REV.get();
        task(async move {
            let result = revoke(path, rev).await;
            REVOKING.set(false);
            result
        });
    })?;
    action("btn-permission-mode", mode)?;
    action("btn-permission-check", check)?;
    action("btn-permission-add", authorize)
}

pub(super) fn display(policy: &Value) -> Result<&'static str, JsValue> {
    let mode = field(policy, "mode");
    let label = match mode {
        "sandbox" => "沙盒模式",
        "conservative" => "保守模式",
        "full" if policy["full_mode_confirmed"] == true => "完全访问模式",
        _ => return Err("权限状态不可用，请刷新设置。".into()),
    };
    let count = policy["root_count"]
        .as_u64()
        .ok_or("无法读取授权目录数量。")?;
    let block = reset("permission-mode-info");
    child(&block, "strong", "", label);
    child(&block, "p", "text-muted", field(policy, "status"));
    if !MODE_DRAFT.get() {
        set("permission-mode", mode)
    }
    text(
        "permission-count",
        &format!("已授权 {count} 个目录。授权仅在保守模式下生效，切换模式不会清除授权。"),
    );
    clear_decision();
    refresh_list();
    Ok(label)
}
fn refresh_list() {
    clear_list();
    if el("permission-roots").has_attribute("open") {
        let rev = DIRECTORY_REV.get();
        task(async move {
            let response = api::get("/api/v1/permissions/roots").await;
            if DIRECTORY_REV.get() != rev || !el("permission-roots").has_attribute("open") {
                return Ok(());
            }
            let roots = response?;
            let paths = roots.as_array().ok_or("无法读取授权目录。")?;
            let list = reset("permission-list");
            if paths.is_empty() {
                child(&list, "p", "text-muted", "尚未授权外部目录。");
            }
            for item in paths {
                let path = item.as_str().ok_or("目录列表有误，请刷新。")?;
                let row = child(&list, "div", "status-row", "");
                child(&row, "bdi", "", path);
                let revoke = button(&row, "revoke-root", "撤销");
                attr(&revoke, "data-path", path);
            }
            Ok(())
        });
    }
}

async fn applied(message: &str) -> Ui {
    clear_decision();
    clear_list();
    SETTINGS.with(Gate::invalidate);
    notify(message);
    settings().await
}
async fn mode() -> Ui {
    let mode = value("permission-mode");
    let full = mode == "full";
    if full && !crate::confirm("确认完全访问","路径策略将允许核对当前用户可访问的外部文件，直到再次切换模式。不会为网页、模型或脚本授予额外权限。确定切换？").await{
        MODE_DRAFT.set(false);
        return settings().await;
    }
    if value("permission-mode") != mode {
        return Ok(());
    }
    let result = api::request(
        "POST",
        "/api/v1/permissions/mode",
        Some(&json!({"mode":mode,"confirm_full":full})),
    )
    .await?;
    if result["mode"] != mode {
        return Err("无法确认模式，请刷新设置。".into());
    }
    if value("permission-mode") == mode {
        MODE_DRAFT.set(false)
    }
    applied("路径策略已更新。").await
}

async fn check() -> Ui {
    clear_decision();
    let rev = CHECK_REV.get();
    let body = json!({"path":value("permission-path"),"operation":value("permission-operation")});
    let output = api::request("POST", "/api/v1/permissions/check", Some(&body)).await;
    if rev != CHECK_REV.get() {
        return Ok(());
    }
    let data = output?;
    let label = match field(&data, "status") {
        "allowed" => "策略允许",
        "denied" => "策略拒绝",
        "prompt_required" => "需要授权",
        _ => return Err("无法核对策略。".into()),
    };
    text(
        "permission-decision",
        &format!("{label}。{}", field(&data, "message")),
    );
    Ok(())
}

async fn authorize() -> Ui {
    let path = value("permission-directory");
    let code = value("permission-code");
    if path.trim().is_empty() || code.len() != 32 || !code.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err("请填写原目录和本机生成的 32 位确认码。".into());
    }
    if !crate::confirm("添加外部目录","请核对上方目录与终端中的请求一致。保守模式将允许核对该目录及其子目录中的文件，直至撤销。确认添加？").await
        || path!=value("permission-directory") || code!=value("permission-code"){return Ok(())}
    set("permission-code", "");
    api::request(
        "POST",
        "/api/v1/permissions/authorize",
        Some(&json!({"path":path,"code":code})),
    )
    .await?;
    if path == value("permission-directory") && value("permission-code").is_empty() {
        clear_grant();
        flag(&el("permission-add"), "open", false);
    }
    applied("已添加外部目录授权。").await
}
async fn revoke(path: String, rev: u64) -> Ui {
    if !crate::confirm(
        "撤销所选目录",
        "将同时撤销该目录未使用的确认码。其他授权及完全访问模式不受影响。",
    )
    .await
        || rev != DIRECTORY_REV.get()
    {
        return Ok(());
    }
    api::request(
        "POST",
        "/api/v1/permissions/revoke",
        Some(&json!({"path":path})),
    )
    .await?;
    applied("已撤销所选目录的授权。").await
}
