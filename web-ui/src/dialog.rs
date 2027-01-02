//! Modal prompts hold their callbacks only while they are on screen.
use crate::dom::*;
use futures_channel::oneshot;
use std::cell::RefCell;
use wasm_bindgen::{JsCast, closure::Closure};
use web_sys::{Event, HtmlDialogElement, HtmlElement, HtmlInputElement, HtmlTextAreaElement};

pub struct Dialog {
    pub body: HtmlElement,
    panel: HtmlElement,
    node: HtmlDialogElement,
}
impl Dialog {
    pub fn new(title: &str) -> Self {
        let node = create("dialog", "app-dialog", "").unchecked_into::<HtmlDialogElement>();
        attr(&node, "aria-label", title);
        let panel = child(&node, "div", "app-dialog-panel", "");
        child(&panel, "h3", "", title);
        let body = child(&panel, "div", "app-dialog-body", "");
        Self { body, panel, node }
    }

    pub fn line(&self, label: &str, value: &str) {
        if !value.is_empty() {
            let row = child(&self.body, "div", "detail-row", "");
            child(&row, "strong", "", label);
            child(&row, "p", "", value);
        }
    }

    pub fn field(&self, label: &str, value: &str, rows: u32) -> HtmlTextAreaElement {
        let wrap = child(&self.body, "label", "form-group", label);
        let field = child(&wrap, "textarea", "", "").unchecked_into::<HtmlTextAreaElement>();
        field.set_value(value);
        field.set_rows(rows);
        field
    }

    /// A native dialog form handles Enter, including IME composition, without
    /// retaining a keyboard callback after the prompt has closed.
    pub fn single_line(&self, label: &str, value: &str) -> HtmlInputElement {
        let form = child(&self.body, "form", "", "");
        attr(&form, "method", "dialog");
        attr(&form, "autocomplete", "off");
        let wrap = child(&form, "label", "form-group", label);
        let field = child(&wrap, "input", "", "").unchecked_into::<HtmlInputElement>();
        field.set_value(value);
        attr(&field, "autofocus", "");
        let submit = child(&form, "button", "", "");
        attr(&submit, "type", "submit");
        attr(&submit, "value", "accept");
        submit.set_hidden(true);
        field
    }

    pub async fn show(self, accept: &str, danger: bool) -> bool {
        let form = child(&self.panel, "form", "app-dialog-actions", "");
        attr(&form, "method", "dialog");
        let cancel = child(
            &form,
            "button",
            "btn btn-secondary",
            if accept.is_empty() {
                "关闭"
            } else {
                "取消"
            },
        );
        attr(&cancel, "value", "cancel");
        if !accept.is_empty() {
            let ok = child(
                &form,
                "button",
                if danger {
                    "btn btn-danger"
                } else {
                    "btn btn-primary"
                },
                accept,
            );
            attr(&ok, "value", "accept");
        }
        let (tx, rx) = oneshot::channel();
        let tx = RefCell::new(Some(tx));
        let done = Closure::<dyn Fn(Event)>::new(move |_| {
            if let Some(s) = tx.take() {
                let _ = s.send(());
            }
        });
        let Some(parent) = document().body() else {
            return false;
        };
        self.node.set_onclose(Some(done.as_ref().unchecked_ref()));
        if parent.append_child(&self.node).is_err() || self.node.show_modal().is_err() {
            self.node.remove();
            return false;
        }
        if danger {
            let _ = cancel.focus();
        }
        let accepted = rx.await.is_ok() && self.node.return_value() == "accept";
        self.node.set_onclose(None);
        self.node.remove();
        accepted
    }
}

pub async fn confirm(title: &str, message: &str) -> bool {
    let dialog = Dialog::new(title);
    dialog.body.set_text_content(Some(message));
    dialog.show("确认", true).await
}
