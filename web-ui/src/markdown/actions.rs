//! The application owns a single delegated click listener. No per-button
//! callbacks, forgotten wasm closures, or transcript copies in DOM attributes.
use super::document;
use js_sys::{Function, Promise, Reflect};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{Element, Event, FocusOptions, HtmlDocument, HtmlElement, HtmlTextAreaElement};

pub fn handle_click(event: &Event) -> Result<bool, JsValue> {
    let Some(target) = event.target().and_then(|t| t.dyn_into::<Element>().ok()) else {
        return Ok(false);
    };
    let Some(button) = target.closest("button[data-sm-md-action]")? else {
        return Ok(false);
    };
    if button.closest(".chat-prose")?.is_none() {
        return Ok(false);
    }
    match button.get_attribute("data-sm-md-action").as_deref() {
        Some("wrap") => {
            let Some(pre) = descendant(&button, ".chat-code", "pre")? else {
                return Ok(false);
            };
            let state = if pre.get_attribute("data-wrap").as_deref() == Some("true") {
                "false"
            } else {
                "true"
            };
            pre.set_attribute("data-wrap", state)?;
            button.set_attribute("aria-pressed", state)?;
        }
        Some(kind @ ("copy-code" | "copy-url" | "copy-math")) => {
            let (container, selector) = match kind {
                "copy-code" => (".chat-code", "pre > code"),
                "copy-math" => (".chat-math", ".chat-math-source"),
                _ => (".chat-link", "bdi"),
            };
            let Some(value) = descendant(&button, container, selector)? else {
                return Ok(false);
            };
            copy_text(&button, value.text_content().unwrap_or_default())?;
        }
        _ => return Ok(false),
    }
    event.prevent_default();
    Ok(true)
}
fn descendant(
    button: &Element,
    container: &str,
    selector: &str,
) -> Result<Option<Element>, JsValue> {
    match button.closest(container)? {
        Some(parent) => parent.query_selector(selector),
        None => Ok(None),
    }
}

// Some WebView2 configurations omit the clipboard or throw synchronously.
// Invoke during the original gesture and catch rejection as a separate step.
fn write(text: &str) -> Option<Promise> {
    let navigator = web_sys::window()?.navigator();
    let clipboard = Reflect::get(&navigator, &"clipboard".into()).ok()?;
    let method = Reflect::get(&clipboard, &"writeText".into())
        .ok()?
        .dyn_into::<Function>()
        .ok()?;
    method
        .call1(&clipboard, &text.into())
        .ok()?
        .dyn_into::<Promise>()
        .ok()
}
fn fallback(button: &Element, text: &str) -> Result<bool, JsValue> {
    if !button.is_connected() {
        return Ok(false);
    }
    let doc = document(button)?;
    let focused = doc.active_element();
    let field = doc
        .create_element("textarea")?
        .dyn_into::<HtmlTextAreaElement>()?;
    field.set_class_name("chat-copy-field");
    field.set_read_only(true);
    field.set_value(text);
    let Some(parent) = button.parent_element() else {
        return Ok(false);
    };
    parent.append_child(&field)?;
    field.select();
    let copied = doc
        .dyn_ref::<HtmlDocument>()
        .is_some_and(|html| html.exec_command("copy").unwrap_or(false));
    if doc
        .active_element()
        .as_ref()
        .is_some_and(|e| e.is_same_node(Some(&field)))
        && let Some(previous) = focused.and_then(|e| e.dyn_into::<HtmlElement>().ok())
    {
        let options = FocusOptions::new();
        options.set_prevent_scroll(true);
        let _ = previous.focus_with_options(&options);
    }
    field.remove();
    Ok(copied)
}
async fn feedback_delay() {
    let Some(window) = web_sys::window() else {
        return;
    };
    let delay = Promise::new(&mut |resolve, reject| {
        if window
            .set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, 1350)
            .is_err()
        {
            let _ = reject.call0(&JsValue::UNDEFINED);
        }
    });
    let _ = JsFuture::from(delay).await;
}

pub fn copy_text(trigger: &Element, text: String) -> Result<(), JsValue> {
    if trigger.has_attribute("data-sm-copying") {
        return Ok(());
    }
    trigger.set_attribute("aria-live", "polite")?;
    trigger.set_attribute("aria-disabled", "true")?;
    trigger.set_attribute("data-sm-copying", "")?;
    let button = trigger.clone();
    let original = button.text_content().unwrap_or_default();
    let request = write(&text);
    spawn_local(async move {
        let success = match request {
            Some(promise) => JsFuture::from(promise).await.is_ok(),
            None => false,
        };
        let copied = success || fallback(&button, &text).unwrap_or(false);
        drop(text);
        button.set_text_content(Some(if copied {
            "已复制"
        } else {
            "请手动复制"
        }));
        feedback_delay().await;
        button.set_text_content(Some(&original));
        let _ = button.remove_attribute("data-sm-copying");
        let _ = button.set_attribute("aria-disabled", "false");
    });
    Ok(())
}
