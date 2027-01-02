//! Browser tabs, managed Web servers and desktop windows have distinct owners.
use crate::{api, chat, dom::*, projects, records, statistics, system, tools};
use js_sys::{Function, Reflect};
use std::cell::Cell;
use wasm_bindgen::JsCast;

thread_local! {
    static DESKTOP:Cell<bool>=const {Cell::new(false)};
    static PUBLISHED:Cell<Option<bool>>=const {Cell::new(None)};
    static QUEUED:Cell<bool>=const {Cell::new(false)};
    static LEAVING:Cell<bool>=const {Cell::new(false)};
}
pub(super) fn dirty() -> bool {
    !records::can_leave()
        || projects::has_drafts()
        || statistics::has_input()
        || !system::can_leave()
        || !chat::can_leave()
        || !tools::can_leave()
        || [
            "btn-save-experience",
            "btn-save-workspace",
            "btn-save-artifact",
            "btn-save-paper",
        ]
        .iter()
        .any(|id| el(id).has_attribute("disabled"))
}
fn ipc(message: &str) -> Ui {
    let ipc = Reflect::get(&window(), &"ipc".into())?;
    let send = Reflect::get(&ipc, &"postMessage".into())?.dyn_into::<Function>()?;
    send.call1(&ipc, &message.into())?;
    Ok(())
}

fn publish() {
    let pending = dirty();
    if PUBLISHED.get() != Some(pending)
        && ipc(if pending {
            "supermedicine:dirty"
        } else {
            "supermedicine:clean"
        })
        .is_ok()
    {
        PUBLISHED.set(Some(pending));
    }
}

/// Coalesce follow-up changes after async callbacks. A user edit itself
/// publishes synchronously, before a following native close request.
pub fn schedule() {
    if !DESKTOP.get() || QUEUED.replace(true) {
        return;
    }
    delay(0, || {
        QUEUED.set(false);
        publish();
    });
}
pub async fn quit() -> Ui {
    let message = if dirty() {
        "有未保存的内容或正在进行的请求。关闭当前窗口？"
    } else {
        "关闭当前窗口？"
    };
    if !crate::confirm("退出工作台", message).await {
        return Ok(());
    }
    if DESKTOP.get() {
        return ipc("supermedicine:close").map_err(|_| "请使用窗口的关闭按钮。".into());
    }
    LEAVING.set(true);
    let closed = window().close();
    // Chrome can ask for beforeunload after close() has returned. If the
    // browser refuses to close a user-opened tab, restore normal protection.
    delay(0, || LEAVING.set(false));
    closed?;
    notify("可关闭当前标签页。");
    Ok(())
}
async fn stop_service() -> Ui {
    let message = if dirty() {
        "仍有未保存的内容。停止服务会断开所有标签页，确认停止？"
    } else {
        "停止本机服务会断开所有标签页，确认停止？"
    };
    if !crate::confirm("停止本机服务", message).await {
        return Ok(());
    }
    disable("stop-service", true);
    let result = api::request("POST", "/api/v1/shutdown", None).await;
    disable("stop-service", false);
    let result = result?;
    if result["status"] != "closing" {
        return Err("服务未停止。".into());
    }
    hide("stop-service", true);
    text("status-text", "已停止");
    text("connection-help", "重新启动本机服务后可再次连接。");
    class(&el("status-indicator"), "connected", false);
    class(&el("status-indicator"), "disconnected", true);
    notify("本机服务已停止。");
    Ok(())
}
pub fn mount() -> Ui {
    let html = document()
        .document_element()
        .ok_or("无法读取工作台状态。")?;
    DESKTOP.set(html.has_attribute("data-desktop"));
    if DESKTOP.get() {
        publish();
        for event in ["input", "change"] {
            listen(&document(), event, |_| publish())?;
        }
        for event in ["click", "submit", "keyup", "close"] {
            listen(&document(), event, |_| schedule())?;
        }
    }
    hide(
        "stop-service",
        DESKTOP.get() || !html.has_attribute("data-allow-shutdown"),
    );
    // A disabled opener cannot receive focus back from a native modal.
    // Block a second request only while the shutdown call is in flight.
    click("stop-service", || {
        if !el("stop-service").has_attribute("disabled") && query("dialog[open]").is_empty() {
            task(stop_service());
        }
    })?;
    guard_unload(dirty)
}

pub(super) fn guard_unload(pending: fn() -> bool) -> Ui {
    listen(&window(), "beforeunload", move |event| {
        if !LEAVING.get() && !crate::access::signing_out() && pending() {
            event.prevent_default();
            if let Some(before) = event.dyn_ref::<web_sys::BeforeUnloadEvent>() {
                before.set_return_value("还有未保存的内容。");
            }
        }
    })
}
