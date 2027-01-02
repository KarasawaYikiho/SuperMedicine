//! Inline notices share the active title bar. A modal with no title slot
//! temporarily covers its owner, so its owner's reading time is paused.
use super::*;
use crate::dialog::Dialog;

fn layer(node: &Element) -> Option<Element> {
    node.closest("dialog[open]").ok().flatten()
}

fn foreground() -> Option<Element> {
    let doc = document();
    doc.active_element()
        .as_ref()
        .and_then(layer)
        .or_else(|| doc.element_from_point(1., 1.).as_ref().and_then(layer))
}

fn expire(entry: HtmlElement, remaining: i32) {
    let step = remaining.min(500);
    delay(step, move || {
        if !entry.is_connected() {
            return;
        }
        let paused = document().hidden()
            || entry.offset_height() == 0
            || entry.matches(":hover, :focus-within").unwrap_or(false)
            || entry.closest("[inert]").ok().flatten().is_some()
            || layer(&entry) != foreground();
        if paused {
            expire(entry, remaining);
        } else if remaining > step {
            expire(entry, remaining - step);
        } else {
            entry.remove();
        }
    });
}

pub(super) fn show(message: &str, error: bool) {
    let doc = document();
    let Some(root) = doc.get_element_by_id("toast-container") else {
        if let Some(status) = doc.get_element_by_id("result-status") {
            status.set_text_content(Some(message));
        }
        return;
    };
    let parent = foreground()
        .and_then(|dialog| dialog.query_selector(".notice-slot").ok().flatten())
        .or_else(|| query("dialog[open] .notice-slot").pop())
        .unwrap_or(root);
    while parent.child_element_count() >= 4 {
        let Some(first) = parent
            .query_selector(".toast:not(:focus-within)")
            .ok()
            .flatten()
        else {
            break;
        };
        first.remove();
    }
    let entry = create("div", if error { "toast error" } else { "toast" }, "");
    attr(&entry, "role", if error { "alert" } else { "status" });
    let preview = child(&entry, "button", "toast-text", message);
    attr(&preview, "type", "button");
    attr(&preview, "aria-haspopup", "dialog");
    attr(&preview, "title", "查看完整通知");
    let close = child(&entry, "button", "toast-close", "×");
    attr(&close, "type", "button");
    attr(&close, "aria-label", "关闭通知");
    if parent.append_child(&entry).is_ok() {
        expire(entry, if error { 7500 } else { 3800 });
    }
}

pub fn activate(event: &Event) -> bool {
    let Some(entry) = target(event, ".toast") else {
        return false;
    };
    if target(event, ".toast-text").is_some() {
        let message = entry
            .query_selector(".toast-text")
            .ok()
            .flatten()
            .and_then(|text| text.text_content())
            .unwrap_or_default();
        task(async move {
            let dialog = Dialog::new("通知详情");
            dialog.body.set_text_content(Some(&message));
            dialog.show("", false).await;
            Ok(())
        });
    } else if target(event, ".toast-close").is_some() {
        let owner = entry.parent_element();
        let focused = entry.matches(":focus-within").unwrap_or(false);
        entry.remove();
        if focused
            && let Some(owner) = owner
            && let Some(next) = owner
                .query_selector(".toast:last-child .toast-close")
                .ok()
                .flatten()
                .or_else(|| owner.parent_element()?.next_element_sibling())
            && let Some(button) = next.dyn_ref::<HtmlElement>()
        {
            let _ = button.focus();
        }
    }
    true
}
