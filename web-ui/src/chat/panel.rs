//! Shared context meter, branch navigation, bookmarks and conversation export.
use super::{
    Paper, Surface, Workspace,
    render::{self, control},
    request,
};
use crate::{api, dom::*, nav};
use wasm_bindgen::JsCast;
use web_sys::{HtmlElement, HtmlInputElement, HtmlSelectElement, KeyboardEvent};

fn part(view: Surface, selector: &str) -> Option<HtmlElement> {
    el(view.context())
        .query_selector(selector)
        .ok()
        .flatten()
        .map(|el| el.unchecked_into())
}
fn labelled(parent: &HtmlElement, class_name: &str, label: &str) -> HtmlElement {
    child(parent, "span", class_name, label)
}
pub(super) fn mount(view: Surface) {
    let root = reset(view.context());
    let newest = control(&root, "latest", "↓ 最新");
    newest.set_class_name("chat-latest");
    newest.set_hidden(true);
    let info = labelled(&root, "context-live", "");
    attr(&info, "role", "status");
    let trigger = control(&root, "toggle", "");
    trigger.set_class_name("context-trigger");
    attr(&trigger, "aria-expanded", "false");
    attr(&trigger, "aria-haspopup", "dialog");
    labelled(&trigger, "context-ring", "");
    labelled(&trigger, "context-percent", "0%");
    let popup = child(&root, "div", "context-panel", "");
    popup.set_hidden(true);
    attr(&popup, "role", "dialog");
    attr(&popup, "aria-label", "上下文");
    let title = child(&popup, "div", "context-title", "");
    child(&title, "strong", "", "对话上下文");
    control(&title, "close", "关闭");
    let stats = child(&popup, "div", "context-values", "");
    child(&stats, "strong", "context-count", "");
    labelled(&stats, "context-remaining", "");
    let bar = child(&popup, "div", "context-progress", "");
    attr(&bar, "role", "progressbar");
    attr(&bar, "aria-label", "历史上下文占用");
    child(&bar, "div", "", "");
    child(&popup, "p", "context-note context-turns", "");
    child(&popup, "p", "context-note context-usage", "");
    let preview = child(&popup, "details", "context-preview", "");
    child(&preview, "summary", "", "最近摘要");
    child(&preview, "p", "", "");
    let settings = child(&popup, "div", "context-settings", "");
    let capacity = child(&settings, "label", "", "历史预算");
    let select = child(&capacity, "select", "context-budget", "");
    attr(&select, "aria-label", "历史上下文预算");
    for amount in [1024, 2048, 4096, 6144, 8192] {
        let option = child(&select, "option", "", &format!("{amount} Token"));
        attr(&option, "value", &amount.to_string());
    }
    let auto = child(&settings, "label", "", "自动压缩");
    let check = child(&auto, "input", "context-auto", "");
    attr(&check, "type", "checkbox");
    child(
        &popup,
        "p",
        "context-note",
        "用量为历史问答估算值。达到 80% 时调用当前模型生成摘要，失败时转为本地摘要。",
    );
    let actions = child(&popup, "div", "context-actions", "");
    for (key, label) in [
        ("compact", "立即压缩"),
        ("export", "导出"),
        ("clear", "清空对话"),
    ] {
        control(&actions, key, label).set_class_name("btn btn-sm");
    }
    let finder = child(&popup, "div", "chat-finder", "");
    let input = child(&finder, "input", "chat-find", "");
    for (k, v) in [
        ("type", "search"),
        ("aria-label", "在对话中查找"),
        ("placeholder", "查找问答"),
        ("autocomplete", "off"),
    ] {
        attr(&input, k, v);
    }
    let star = control(&finder, "stars", "☆ 收藏");
    attr(&star, "aria-pressed", "false");
    child(&popup, "div", "chat-matches", "");
    update(view);
}
fn put(view: Surface, selector: &str, value: &str) {
    if let Some(node) = part(view, selector) {
        node.set_text_content(Some(value));
    }
}
pub(super) fn live(view: Surface, value: &str) {
    put(view, ".context-live", value);
}
pub(super) fn latest(view: Surface) {
    if let Some(node) = part(view, ".chat-latest") {
        node.set_hidden(el(view.list()).child_element_count() == 0 || render::close_to_end(view));
    }
}
pub(super) fn update(view: Surface) {
    let Some(trigger) = part(view, ".context-trigger") else {
        return;
    };
    let active = view.current();
    let session = active.as_ref().map(|s| s.borrow());
    let history = session.as_ref().map(|s| &s.history);
    let busy = session.as_ref().is_some_and(|s| s.active.is_some());
    let current = history.and_then(|h| h.current());
    let editing = session.as_ref().and_then(|s| s.editing);
    let info = history.and_then(|h| h.context_for(editing));
    let used = info.map_or(0, |i| i.used);
    let budget = history.map_or(4096, |h| h.budget);
    let pct = used.saturating_mul(100) / budget;
    let pct_label = format!("{pct}%");
    let root = el(view.context());
    let _ = root
        .style()
        .set_property("--context-fill", &format!("{}%", pct.min(100)));
    attr(
        &root,
        "data-level",
        if pct >= 100 {
            "full"
        } else if pct >= 80 {
            "near"
        } else {
            "normal"
        },
    );
    put(view, ".context-percent", &pct_label);
    let label = format!("上下文占用 {pct_label} · {used} / {budget} Token");
    attr(&trigger, "title", &label);
    attr(&trigger, "aria-label", &label);
    put(
        view,
        ".context-count",
        &format!("约 {used} / {budget} Token"),
    );
    put(
        view,
        ".context-remaining",
        &format!("剩余 {}%", 100usize.saturating_sub(pct)),
    );
    if let Some(progress) = part(view, ".context-progress") {
        attr(&progress, "aria-valuenow", &pct.min(100).to_string());
    }
    let turns = info.map_or_else(
        || "暂无历史问答".to_owned(),
        |i| {
            format!(
                "{} 轮 · 保留 {} · 压缩 {} · {}",
                i.turns,
                i.retained,
                i.compacted,
                i.method()
            )
        },
    );
    put(view, ".context-turns", &turns);
    let usage = if editing.is_some() {
        "用量按原问题之前的上下文计算。退出编辑后可手动压缩。".to_owned()
    } else {
        current.map(|turn| turn.usage()).unwrap_or_default()
    };
    put(view, ".context-usage", &usage);
    if let Some(preview) = part(view, ".context-preview") {
        preview.set_hidden(info.is_none_or(|i| i.summary.is_empty()));
    }
    put(
        view,
        ".context-preview p",
        info.map_or("", |i| i.summary.as_str()),
    );
    if let Some(select) = part(view, ".context-budget") {
        let select = select.unchecked_into::<HtmlSelectElement>();
        select.set_value(&budget.to_string());
        select.set_disabled(busy || session.is_none());
    }
    if let Some(check) = part(view, ".context-auto") {
        let checkbox = check.unchecked_into::<HtmlInputElement>();
        checkbox.set_checked(history.is_none_or(|h| h.auto));
        checkbox.set_disabled(busy || session.is_none());
    }
    for (name, disabled) in [
        (
            "compact",
            busy || editing.is_some() || history.is_none_or(|h| !h.can_compact()),
        ),
        ("export", current.is_none()),
        ("clear", busy || current.is_none()),
    ] {
        if let Some(button) = part(view, &format!("[data-chat={name}]")) {
            flag(&button, "disabled", disabled);
        }
    }
    if !busy {
        live(view, "");
    }
    drop(session);
    latest(view);
    if part(view, ".context-panel").is_some_and(|el| !el.hidden()) {
        find(view);
        position(view);
    }
}

fn position(view: Surface) {
    let Some(anchor) = part(view, ".context-trigger") else {
        return;
    };
    let Some(popup) = part(view, ".context-panel") else {
        return;
    };
    if popup.hidden() {
        return;
    }
    let bounds = anchor.get_bounding_client_rect();
    let Some(root) = document().document_element() else {
        return;
    };
    let left = (bounds.right() - f64::from(popup.offset_width()))
        .min(f64::from(root.client_width() - popup.offset_width() - 12))
        .max(10.);
    let bottom = (f64::from(root.client_height()) - bounds.top() + 10.)
        .min(f64::from(root.client_height() - popup.offset_height() - 10))
        .max(10.);
    let _ = popup.style().set_property("left", &format!("{left}px"));
    let _ = popup.style().set_property("bottom", &format!("{bottom}px"));
}

pub(super) fn close(view: Surface, focus: bool) {
    if let Some(node) = part(view, ".context-panel") {
        node.set_hidden(true);
    }
    if let Some(trigger) = part(view, ".context-trigger") {
        attr(&trigger, "aria-expanded", "false");
        if focus {
            let _ = trigger.focus();
        }
    }
}
pub(super) fn open(view: Surface, search: bool) {
    if let Some(node) = part(view, ".context-panel") {
        node.set_hidden(false);
    }
    if let Some(trigger) = part(view, ".context-trigger") {
        attr(&trigger, "aria-expanded", "true");
    }
    update(view);
    if let Some(field) = part(
        view,
        if search {
            ".chat-find"
        } else {
            "[data-chat=close]"
        },
    ) {
        let _ = field.focus();
    }
}
fn find(view: Surface) {
    let Some(root) = part(view, ".chat-matches") else {
        return;
    };
    root.set_text_content(None);
    let Some(session) = view.current() else {
        return;
    };
    let query = part(view, ".chat-find")
        .map(|node| node.unchecked_into::<HtmlInputElement>().value())
        .unwrap_or_default();
    let stars = part(view, "[data-chat=stars]")
        .and_then(|b| b.get_attribute("aria-pressed"))
        .as_deref()
        == Some("true");
    let term = query.trim().to_lowercase();
    let state = session.borrow();
    for (index, turn) in state
        .history
        .log
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, turn)| turn.matches(&term, stars))
        .take(100)
    {
        let btn = control(&root, "jump", "");
        btn.set_class_name("chat-match");
        attr(&btn, "data-index", &index.to_string());
        let label = format!(
            "{}{} · {}",
            if turn.starred { "★ " } else { "" },
            index + 1,
            turn.question.text.chars().take(56).collect::<String>()
        );
        child(&btn, "span", "", &label);
        child(
            &btn,
            "span",
            "context-note",
            &turn.searchable.chars().take(86).collect::<String>(),
        );
    }
    if root.child_element_count() == 0 && (stars || !term.is_empty()) {
        child(&root, "p", "context-note", "没有匹配的问答。");
    }
}
pub(super) fn export(view: Surface) {
    let Some(session) = view.current() else {
        return;
    };
    let state = session.borrow();
    if state.history.log.is_empty() {
        return;
    }
    let content = state
        .history
        .export(&format!("{} · {}", state.title, state.name()));
    let name = format!(
        "{}-{}.md",
        state.owner.ws,
        if view == Paper { "reader" } else { "chat" }
    );
    drop(state);
    if let Err(err) = download(&name, "text/markdown;charset=utf-8", content.as_bytes()) {
        warn(&api::reason(&err));
    } else {
        close(view, false);
    }
}
fn jump(view: Surface, index: usize) {
    close(view, false);
    let Ok(Some(row)) = el(view.list()).query_selector(&format!("[data-turn='{index}']")) else {
        return;
    };
    let options = web_sys::ScrollIntoViewOptions::new();
    options.set_block(web_sys::ScrollLogicalPosition::Center);
    row.scroll_into_view_with_scroll_into_view_options(&options);
    class(&row, "chat-located", true);
    delay(1300, move || class(&row, "chat-located", false));
}
pub(super) fn listen_controls() -> Ui {
    for view in [Workspace, Paper] {
        on(view.context(), "click", move |ev| {
            let Some(node) = target(&ev, "[data-chat]") else {
                return;
            };
            ev.prevent_default();
            match data(&node, "chat").as_str() {
                "toggle" if node.get_attribute("aria-expanded").as_deref() == Some("true") => {
                    close(view, true)
                }
                "toggle" => open(view, false),
                "close" => close(view, true),
                "compact" => request::manage(view, false),
                "clear" => request::manage(view, true),
                "export" => export(view),
                "latest" => render::scroll(view, true),
                "stars" => {
                    let on = node.get_attribute("aria-pressed").as_deref() != Some("true");
                    attr(&node, "aria-pressed", if on { "true" } else { "false" });
                    node.set_text_content(Some(if on { "★ 收藏" } else { "☆ 收藏" }));
                    find(view);
                }
                "jump" => {
                    if let Ok(index) = data(&node, "index").parse() {
                        jump(view, index);
                    }
                }
                _ => {}
            }
        })?;
        on(view.context(), "change", move |ev| {
            let Some(s) = view.current() else {
                return;
            };
            if view.busy() {
                return;
            }
            if let Some(node) = target(&ev, ".context-budget") {
                if let Ok(n) = node.unchecked_into::<HtmlSelectElement>().value().parse()
                    && (1024..=8192).contains(&n)
                {
                    s.borrow_mut().history.budget = n;
                }
            } else if let Some(node) = target(&ev, ".context-auto") {
                s.borrow_mut().history.auto = node.unchecked_into::<HtmlInputElement>().checked();
            }
            update(view);
        })?;
        on(view.context(), "input", move |ev| {
            if target(&ev, ".chat-find").is_some() {
                find(view);
            }
        })?;
        on(view.context(), "keydown", move |ev| {
            let Some(key) = ev.dyn_ref::<KeyboardEvent>() else {
                return;
            };
            if key.is_composing() || key.key_code() == 229 || key.default_prevented() {
                return;
            }
            // The trigger keeps focus after dismissal. A subsequent Escape
            // belongs to the reader (or the workspace), not the hidden panel.
            if key.key() == "Escape"
                && part(view, ".context-panel").is_some_and(|panel| !panel.hidden())
            {
                ev.prevent_default();
                ev.stop_propagation();
                close(view, true);
            }
            if key.key() == "Tab" && key.shift_key() && target(&ev, "[data-chat=close]").is_some() {
                ev.prevent_default();
                close(view, true);
            }
            if key.key() == "Enter" && target(&ev, ".chat-find").is_some() {
                ev.prevent_default();
                if let Some(btn) = part(view, ".chat-match") {
                    btn.click();
                }
            }
        })?;
    }
    listen(&window(), "resize", |_| {
        position(Workspace);
        position(Paper);
    })?;
    for event in ["pointerdown", "focusin"] {
        listen(&document(), event, |ev| {
            for view in [Workspace, Paper] {
                if part(view, ".context-panel").is_some_and(|node| !node.hidden())
                    && target(&ev, &format!("#{}", view.context())).is_none()
                {
                    close(view, false);
                }
            }
        })?;
    }
    listen(&document(), "keydown", |event| {
        let Some(key) = event.dyn_ref::<KeyboardEvent>() else {
            return;
        };
        if key.default_prevented()
            || key.is_composing()
            || key.key_code() == 229
            || !(key.ctrl_key() || key.meta_key())
            || !key.key().eq_ignore_ascii_case("f")
        {
            return;
        }
        let view = if target(&event, "#reader-conversation").is_some() {
            Paper
        } else if nav::page() == "chat"
            && !el("main").has_attribute("inert")
            && query("dialog[open]").is_empty()
        {
            Workspace
        } else {
            return;
        };
        event.prevent_default();
        open(view, true);
    })
}
