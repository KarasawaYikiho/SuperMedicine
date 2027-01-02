//! Optional browser access gate. Local Web and Desktop skip it entirely.
mod session;

use crate::{api, dom::*, lifecycle, projects, statistics};
use session::Session;
use std::cell::RefCell;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::spawn_local;
use web_sys::{Headers, HtmlDialogElement};

pub const VERIFY: &str = "/api/v1/access";
pub const LOCKED: &str = "上次操作因登录失效而中断。请核对结果后手动重试。";
const DENIED: &str = "访问密钥无效，请重新粘贴。";

thread_local! {
    static SESSION: RefCell<Session> = RefCell::new(Session::default());
}
pub fn required() -> bool {
    document()
        .document_element()
        .is_some_and(|root| data(&root, "auth-required") == "true")
}
pub fn revision() -> u64 {
    SESSION.with_borrow(|s| s.revision)
}
pub fn signing_out() -> bool {
    SESSION.with_borrow(Session::signing_out)
}
pub fn safe_error(message: &str) -> &str {
    SESSION.with_borrow(|s| {
        if let Ok(Some(key)) = s.key("GET", VERIFY)
            && message.contains(key)
        {
            return "请求未完成，请检查服务状态。";
        }
        message
    })
}
pub fn authorize(method: &str, path: &str, headers: &Headers) -> Result<u64, JsValue> {
    SESSION.with_borrow(|s| {
        if let Some(key) = s.key(method, path)? {
            headers
                .set("Authorization", &format!("Bearer {key}"))
                .map_err(|_| DENIED)?;
        }
        Ok(s.revision)
    })
}
pub fn ensure_current(sent: u64) -> Ui {
    if sent != revision() {
        return Err(LOCKED.into());
    }
    Ok(())
}
pub fn check_response(sent: u64, status: u16) -> Ui {
    ensure_current(sent)?;
    if status == 401 && SESSION.with_borrow(Session::protected) {
        if SESSION.with_borrow_mut(|s| s.expire(sent)) {
            crate::chat::access_expired();
            prompt("登录已失效，请重新登录。刚才的操作不会自动重试。")?;
            return Err(LOCKED.into());
        }
        return Err(DENIED.into());
    }
    Ok(())
}

fn dialog() -> HtmlDialogElement {
    el("access-dialog").unchecked_into()
}
fn prompt(message: &str) -> Ui {
    let root = document().document_element().ok_or("无法读取登录状态。")?;
    flag(&root, "data-authenticated", false);
    set("access-key", "");
    disable("access-key", false);
    disable("access-submit", false);
    text("access-status", message);
    if !dialog().open() {
        dialog().show_modal()?;
    }
    el("access-key").focus()
}

async fn verify(sent: u64) {
    let response = if let Ok(controller) = web_sys::AbortController::new() {
        let signal = controller.signal();
        delay(15_000, move || controller.abort());
        api::controlled("GET", VERIFY, None, Some(&signal)).await
    } else {
        api::get(VERIFY).await
    };
    let verified = response.as_ref().is_ok_and(|v| v["authenticated"] == true);
    if !SESSION.with_borrow_mut(|s| s.finish(sent, verified)) {
        return;
    }
    if !verified {
        let denied = response.is_ok()
            || response.err().and_then(|e| e.as_string()).as_deref() == Some(DENIED);
        let _ = prompt(if denied {
            DENIED
        } else {
            "无法验证访问密钥，请检查连接后重试。"
        });
        return;
    }
    let Some(root) = document().document_element() else {
        return;
    };
    flag(&root, "data-authenticated", true);
    dialog().close();
    let first = SESSION.with_borrow_mut(|s| !std::mem::replace(&mut s.mounted, true));
    if first {
        if crate::mount_app().is_err() {
            SESSION.with_borrow_mut(Session::logout);
            let _ = prompt("页面加载失败，请刷新后重试。");
            disable("access-submit", true);
            disable("access-key", true);
            return;
        }
    } else if document().get_element_by_id("main").is_some() {
        // Refresh metadata only. Never replay a failed operation.
        task(projects::status());
        task(projects::refresh());
    }
    if document()
        .active_element()
        .is_none_or(|e| e.tag_name() == "BODY")
        && let Some(main) = document().query_selector("main").ok().flatten()
    {
        attr(&main, "tabindex", "-1");
        let _ = main.unchecked_ref::<web_sys::HtmlElement>().focus();
    }
}

fn submit() {
    let raw = value("access-key");
    set("access-key", "");
    if !window().is_secure_context() {
        return;
    }
    if !SESSION.with_borrow_mut(|s| s.begin(raw)) {
        text(
            "access-status",
            "请粘贴完整的访问密钥，长度为 32 至 512 个字符。",
        );
        let _ = el("access-key").focus();
        return;
    }
    disable("access-key", true);
    disable("access-submit", true);
    text("access-status", "正在验证…");
    spawn_local(verify(revision()));
}

async fn logout() {
    let sent = revision();
    let dirty = if document().get_element_by_id("main").is_some() {
        lifecycle::dirty()
    } else {
        statistics::has_input()
    };
    if dirty
        && !crate::confirm(
            "退出登录",
            "此标签页有未保存的内容或正在进行的请求。退出后将清除本页内容，确认退出？",
        )
        .await
    {
        return;
    }
    if sent != revision() {
        return;
    }
    SESSION.with_borrow_mut(Session::logout);
    let _ = prompt("已退出登录。请刷新页面后重新登录。");
    disable("access-key", true);
    disable("access-submit", true);
    // Discard all previous drafts and in-flight callbacks, without shutting
    // down the service or changing another tab's authorization.
    let _ = window().location().reload();
}

pub fn mount() -> Ui {
    SESSION.with_borrow_mut(Session::lock);
    let doc = document();
    let body = doc.body().ok_or("页面尚未就绪。")?;
    if window()
        .match_media("(prefers-color-scheme: dark)")?
        .is_some_and(|m| m.matches())
        && let Some(root) = doc.document_element()
    {
        attr(&root, "data-theme", "dark");
    }
    let standalone = doc.get_element_by_id("main").is_none();
    let host = doc
        .query_selector("#web-auth-controls, body > .stats-bar")?
        .ok_or("缺少连接菜单。")?;
    let exit = child(&host, "button", "btn btn-secondary", "退出登录");
    exit.set_id("access-logout");
    attr(&exit, "type", "button");
    if standalone {
        if let Some(label) = host.query_selector("span")? {
            flag(&label, "hidden", true);
        }
    } else {
        text("connection-help", "退出登录只会清除此标签页的会话。");
    }
    click("access-logout", || spawn_local(logout()))?;

    let modal = child(&body, "dialog", "", "");
    modal.set_id("access-dialog");
    attr(&modal, "aria-labelledby", "access-title");
    let form = child(&modal, "form", "", "");
    form.set_id("access-form");
    attr(&form, "method", "dialog");
    attr(&form, "autocomplete", "off");
    child(&form, "strong", "access-brand", "SuperMedicine");
    let title = if standalone {
        "登录统计分析"
    } else {
        "登录研究工作台"
    };
    child(&form, "h2", "", title).set_id("access-title");
    child(
        &form,
        "p",
        "",
        "请粘贴服务管理员提供的访问密钥。密钥仅在此标签页有效，刷新后需重新登录。",
    )
    .set_id("access-help");
    let label = child(&form, "label", "", "访问密钥");
    attr(&label, "for", "access-key");
    let key = child(&form, "input", "", "");
    key.set_id("access-key");
    for (name, value) in [
        ("type", "password"),
        ("autocomplete", "off"),
        ("autocapitalize", "none"),
        ("spellcheck", "false"),
        ("aria-describedby", "access-help access-status"),
    ] {
        attr(&key, name, value);
    }
    let status = child(&form, "p", "", "");
    status.set_id("access-status");
    attr(&status, "role", "status");
    let login = child(&form, "button", "btn btn-primary", "登录");
    login.set_id("access-submit");
    attr(&login, "type", "submit");
    guard_secret("access-key", 512, || {
        text("access-status", "未粘贴。请使用不含空格的单行访问密钥。");
    })?;
    on("access-dialog", "cancel", |e| e.prevent_default())?;
    on("access-dialog", "keydown", |e| e.stop_propagation())?;
    on("access-form", "submit", |event| {
        event.prevent_default();
        event.stop_propagation();
        submit();
    })?;
    if !window().is_secure_context() {
        prompt("请通过 HTTPS 安全连接打开工作台，再输入访问密钥。")?;
        disable("access-key", true);
        disable("access-submit", true);
        return Ok(());
    }
    // A page restored from the back-forward cache must not revive its key.
    listen(&window(), "pagehide", |_| {
        SESSION.with_borrow_mut(Session::lock);
        crate::chat::access_expired();
        set("access-key", "");
        if let Some(root) = document().document_element() {
            flag(&root, "data-authenticated", false);
        }
    })?;
    listen(&window(), "pageshow", |_| {
        if SESSION.with_borrow(Session::locked)
            && (!dialog().open() || el("access-key").has_attribute("disabled"))
        {
            let _ = prompt("");
        }
    })?;
    prompt("")
}
