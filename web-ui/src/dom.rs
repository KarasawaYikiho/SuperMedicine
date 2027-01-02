//! DOM primitives shared by the workbench. Only the static shell owns listeners.
//! Dynamic rows and conversation actions use delegated events.
use js_sys::{Array, Uint8Array};
use serde_json::Value;
use std::{cell::Cell, future::Future, rc::Rc};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    Blob, BlobPropertyBag, Document, Element, Event, EventTarget, HtmlAnchorElement, HtmlElement,
    HtmlInputElement, HtmlSelectElement, HtmlTextAreaElement, Url, Window,
};

pub type Ui = Result<(), JsValue>;

pub fn window() -> Window {
    web_sys::window().expect("browser window")
}
pub fn document() -> Document {
    window().document().expect("application document")
}
pub fn el(id: &str) -> HtmlElement {
    document()
        .get_element_by_id(id)
        .unwrap_or_else(|| panic!("missing UI element: {id}"))
        .unchecked_into()
}
pub fn query(selector: &str) -> Vec<Element> {
    let nodes = document()
        .query_selector_all(selector)
        .expect("static selector");
    (0..nodes.length())
        .filter_map(|i| nodes.item(i)?.dyn_into().ok())
        .collect()
}
pub fn target(event: &Event, selector: &str) -> Option<Element> {
    event
        .target()?
        .dyn_into::<Element>()
        .ok()?
        .closest(selector)
        .ok()
        .flatten()
}
pub fn attr(el: &Element, name: &str, value: &str) {
    el.set_attribute(name, value).expect("static attribute");
}
pub fn data(el: &Element, key: &str) -> String {
    el.get_attribute(&format!("data-{key}")).unwrap_or_default()
}
pub fn flag(el: &Element, name: &str, enabled: bool) {
    let _ = el.toggle_attribute_with_force(name, enabled);
}
pub fn class(el: &Element, name: &str, enabled: bool) {
    let _ = el.class_list().toggle_with_force(name, enabled);
}
pub fn create(tag: &str, class_name: &str, content: &str) -> HtmlElement {
    let child = document().create_element(tag).expect("static element");
    if !class_name.is_empty() {
        child.set_class_name(class_name);
    }
    if !content.is_empty() {
        child.set_text_content(Some(content));
    }
    child.unchecked_into()
}
pub fn child(parent: &Element, tag: &str, class_name: &str, content: &str) -> HtmlElement {
    let node = create(tag, class_name, content);
    parent.append_child(&node).expect("valid HTML parent");
    node
}
pub fn button(parent: &Element, action: &str, label: &str) -> HtmlElement {
    let node = child(parent, "button", "btn btn-sm btn-secondary", label);
    attr(&node, "type", "button");
    attr(&node, "data-action", action);
    node
}
pub fn reset(id: &str) -> HtmlElement {
    let node = el(id);
    node.set_text_content(None);
    node
}
pub fn text(id: &str, value: &str) {
    el(id).set_text_content(Some(value));
}
pub fn hide(id: &str, hidden: bool) {
    el(id).set_hidden(hidden);
}
pub fn panel(id: &str, open: bool) {
    class(&el(id), "hidden", !open);
}
pub fn disable(id: &str, disabled: bool) {
    flag(&el(id), "disabled", disabled);
}
pub fn value(id: &str) -> String {
    let field = el(id);
    if let Some(area) = field.dyn_ref::<HtmlTextAreaElement>() {
        area.value()
    } else if let Some(select) = field.dyn_ref::<HtmlSelectElement>() {
        select.value()
    } else {
        field.unchecked_into::<HtmlInputElement>().value()
    }
}
pub fn set(id: &str, s: &str) {
    let field = el(id);
    if let Some(area) = field.dyn_ref::<HtmlTextAreaElement>() {
        area.set_value(s);
    } else if let Some(select) = field.dyn_ref::<HtmlSelectElement>() {
        select.set_value(s);
    } else {
        field.unchecked_into::<HtmlInputElement>().set_value(s);
    }
}
pub fn input(id: &str) -> HtmlInputElement {
    el(id).unchecked_into()
}
pub fn field<'a>(obj: &'a Value, key: &str) -> &'a str {
    obj[key].as_str().unwrap_or_default()
}
pub fn strings(obj: &Value, key: &str) -> String {
    obj[key]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join("、")
}
pub fn encode(value: &str) -> String {
    js_sys::encode_uri_component(value).into()
}

fn local_time(date: js_sys::Date) -> String {
    if !date.get_time().is_finite() {
        return "—".into();
    }
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        date.get_full_year(),
        date.get_month() + 1,
        date.get_date(),
        date.get_hours(),
        date.get_minutes()
    )
}
pub fn short_time(raw: &str) -> String {
    local_time(js_sys::Date::new(&JsValue::from_str(raw)))
}
pub fn unix_time(seconds: i64) -> String {
    local_time(js_sys::Date::new(&JsValue::from_f64(
        seconds as f64 * 1000.0,
    )))
}

pub fn download_json(name: &str, data: &impl serde::Serialize) -> Ui {
    let bytes = serde_json::to_vec_pretty(data).map_err(|_| "无法生成 JSON 文件。")?;
    download(name, "application/json", &bytes)
}

pub fn listen(node: &EventTarget, name: &str, callback: impl Fn(Event) + 'static) -> Ui {
    let callback = Closure::<dyn Fn(Event)>::new(callback);
    node.add_event_listener_with_callback(name, callback.as_ref().unchecked_ref())?;
    callback.forget();
    Ok(())
}
pub fn on(id: &str, name: &str, callback: impl Fn(Event) + 'static) -> Ui {
    listen(&el(id), name, callback)
}

#[path = "../../shared/credential_input.rs"]
mod credential_input;

/// A password input strips embedded CR and LF before firing the input event.
/// Read only the text attached to this paste; never access the system clipboard.
pub fn guard_secret(id: &str, max: usize, rejected: impl Fn() + 'static) -> Ui {
    on(id, "drop", |event| event.prevent_default())?;
    on(id, "paste", move |event| {
        let data = event
            .dyn_ref::<web_sys::ClipboardEvent>()
            .and_then(web_sys::ClipboardEvent::clipboard_data)
            .and_then(|data| data.get_data("text/plain").ok());
        if data
            .as_deref()
            .and_then(|raw| credential_input::single_line(raw, max))
            .is_none()
        {
            event.prevent_default();
            rejected();
        }
    })
}

/// Chromium can blur a hidden control before or after the media query event.
/// Handle the transition once, while the outgoing control is still known.
pub fn on_layout_change(query: &str, callback: impl Fn(bool, Option<Element>) + 'static) -> Ui {
    let Some(media) = window().match_media(query)? else {
        return Ok(());
    };
    let previous = Cell::new(media.matches());
    let layout = media.clone();
    let update = Rc::new(move |active| {
        let matches = layout.matches();
        if previous.replace(matches) != matches {
            callback(matches, active);
        }
    });
    let blur = update.clone();
    listen(&document(), "focusout", move |event| {
        blur(event.target().and_then(|node| node.dyn_into().ok()))
    })?;
    listen(&media, "change", move |_| {
        update(document().active_element())
    })
}

pub fn click(id: &str, callback: impl Fn() + 'static) -> Ui {
    on(id, "click", move |event| {
        event.prevent_default();
        callback();
    })
}
pub fn task(future: impl Future<Output = Ui> + 'static) {
    spawn_local(async move {
        if let Err(error) = future.await {
            warn(&crate::api::reason(&error));
        }
        crate::lifecycle::schedule();
    });
}
pub fn action(id: &'static str, f: impl AsyncFn() -> Ui + Copy + 'static) -> Ui {
    click(id, move || {
        if el(id).has_attribute("disabled") {
            return;
        }
        disable(id, true);
        task(async move {
            let result = f().await;
            disable(id, false);
            result
        });
    })
}
pub fn delay(ms: i32, callback: impl FnOnce() + 'static) -> i32 {
    let f = Closure::once_into_js(callback);
    window()
        .set_timeout_with_callback_and_timeout_and_arguments_0(f.unchecked_ref(), ms)
        .unwrap_or_default()
}
pub fn notify(message: &str) {
    toast(message, false);
}
pub fn warn(message: &str) {
    // The access prompt already explains the failure. Do not leave a stale
    // toast over the composer after a successful re-login.
    if message != crate::access::LOCKED {
        toast(message, true);
    }
}
fn toast(message: &str, error: bool) {
    let doc = document();
    let Some(container) = doc.get_element_by_id("toast-container") else {
        if let Some(status) = doc.get_element_by_id("result-status") {
            status.set_text_content(Some(message));
        }
        return;
    };
    // The reader lives in the modal top layer. A later, closed sibling
    // dialog must not route its notifications behind that layer.
    let parent = if let Some(dialog) = doc.query_selector("#paper-reader[open]").ok().flatten() {
        dialog
            .query_selector(".reader-toasts")
            .ok()
            .flatten()
            .unwrap_or_else(|| {
                let notices = child(&dialog, "div", "reader-toasts", "");
                attr(&notices, "role", "status");
                notices.into()
            })
    } else {
        container
    };
    while parent.child_element_count() >= 4 {
        let Some(first) = parent.first_element_child() else {
            break;
        };
        first.remove();
    }
    let entry = child(
        &parent,
        "button",
        if error { "toast error" } else { "toast" },
        message,
    );
    attr(&entry, "type", "button");
    attr(&entry, "title", "点击关闭");
    if error {
        attr(&entry, "role", "alert");
    }
    parent.set_scroll_top(parent.scroll_height());
    delay(if error { 7500 } else { 3800 }, move || entry.remove());
}

pub fn download(name: &str, mime: &str, bytes: &[u8]) -> Ui {
    let parts = Array::new();
    parts.push(&Uint8Array::from(bytes));
    let props = BlobPropertyBag::new();
    props.set_type(mime);
    let file = Blob::new_with_u8_array_sequence_and_options(&parts, &props)?;
    let link = create("a", "", "").dyn_into::<HtmlAnchorElement>()?;
    let url = Url::create_object_url_with_blob(&file)?;
    link.set_href(&url);
    link.set_download(name);
    link.set_hidden(true);
    document()
        .body()
        .ok_or("无法保存文件。")?
        .append_child(&link)?;
    link.click();
    link.remove();
    delay(30_000, move || {
        let _ = Url::revoke_object_url(&url);
    });
    Ok(())
}

/// Build responsive cells with the same label as the visible header.
pub fn row(parent: &Element, values: &[&str]) -> HtmlElement {
    let tr = child(parent, "tr", "", "");
    let headers = parent
        .closest("table")
        .ok()
        .flatten()
        .and_then(|t| t.query_selector_all("thead th").ok());
    for (i, value) in values.iter().enumerate() {
        let cell = child(&tr, "td", "", value);
        if let Some(name) = headers
            .as_ref()
            .and_then(|h| h.item(i as u32))
            .and_then(|h| h.text_content())
        {
            attr(&cell, "data-label", name.trim());
        }
    }
    tr
}
pub fn empty(parent: &Element, cols: u32, message: &str) {
    let tr = child(parent, "tr", "", "");
    let cell = child(&tr, "td", "empty-state", message);
    attr(&cell, "colspan", &cols.to_string());
}
