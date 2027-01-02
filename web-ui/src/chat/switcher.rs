//! A single modal serves the workbench and the reader. All lookups stay in
//! the current owner, including callbacks that resume after another dialog.
mod archives;

use super::{ALL, Paper, Surface, Thread, Threads, Workspace, panel, request, threads};
use crate::{dialog::Dialog, dom::*, reader};
use std::cell::Cell;
use wasm_bindgen::JsCast;
use web_sys::{HtmlDialogElement, HtmlElement, KeyboardEvent};

thread_local! {
    static OPEN: Cell<Option<Surface>> = const { Cell::new(None) };
}

fn dialog() -> HtmlDialogElement {
    el("thread-dialog").unchecked_into()
}

fn in_owner<T>(view: Surface, f: impl FnOnce(&mut Threads) -> T) -> Option<T> {
    let owner = view.current()?.borrow().owner.clone();
    ALL.with_borrow_mut(|all| all.get_mut(&owner).map(f))
}

pub(super) fn controls(view: Surface) {
    let thread = view.current();
    let busy = view.busy() || thread.is_none();
    let opener = view.name("chat-threads", "reader-threads");
    if view == Workspace {
        hide("chat-ws-select", thread.is_some());
        hide(opener, thread.is_none());
    }
    disable(opener, busy);
    disable(view.name("new-chat", "reader-new"), busy);
    let title = view.name("chat-thread-title", "reader-thread-title");
    let name = thread
        .map(|t| t.borrow().name())
        .unwrap_or_else(|| view.name("对话列表", "论文问答").into());
    if el(title).text_content().as_deref() != Some(&name) {
        text(title, &name);
        attr(
            &el(opener),
            "aria-label",
            &format!("切换对话，当前为{name}"),
        );
        attr(&el(opener), "title", &format!("{name} · 切换对话"));
    }
}

fn reset_list() {
    OPEN.set(None);
    for toast in query("#thread-dialog .toast") {
        toast.remove();
    }
    archives::clear();
    reset("thread-list");
    set("thread-search", "");
    text("thread-heading", "切换对话");
    text("thread-status", "");
}

pub(super) fn dismiss(view: Surface) {
    if OPEN.get() == Some(view) {
        dialog().close();
        reset_list();
    }
}

fn choose(view: Surface, id: u64) {
    if view.busy() {
        return;
    }
    if let Some(thread) = in_owner(view, |list| list.select(id)).flatten() {
        dismiss(view);
        if !view.owns(&thread) {
            view.activate(Some(thread));
        }
        view.focus();
    }
}

pub(super) fn new_thread(view: Surface) {
    start(view, false);
}

pub(super) fn restart(view: Surface) {
    start(view, true);
}

fn start(view: Surface, move_draft: bool) {
    let Some(current) = view.current() else {
        view.feedback("请先选择工作区。", true);
        return;
    };
    if view.busy() {
        return;
    }
    if move_draft {
        let state = current.borrow();
        if !state.history.needs_restart(state.editing) {
            return;
        }
    }
    let quoted = view == Paper && reader::question_scope().is_some_and(|(_, _, q)| q.is_some());
    if !quoted && current.borrow().fresh() {
        dismiss(view);
        view.focus();
        return;
    }
    if let Some(next) = in_owner(view, Threads::create).flatten() {
        if move_draft {
            // Allocate first. At the thread limit, leave the original editor,
            // quote and draft untouched. Never carry a stale evidence selection.
            let mut old = current.borrow_mut();
            next.borrow_mut().draft = std::mem::take(&mut old.draft);
            old.editing = None;
        }
        view.activate(Some(next));
        if move_draft {
            view.feedback("已新建对话。请核对草稿后发送。", false);
        }
        view.focus();
    } else {
        open(view);
        text(
            "thread-status",
            &format!("已达 {} 个对话，请先删除一个。", threads::LIMIT),
        );
    }
}

pub(super) fn removed(view: Surface, target: &Thread) {
    if let Some(next) = in_owner(view, |list| list.remove(target)).flatten()
        && !view.owns(&next)
    {
        view.activate(Some(next));
    }
    view.feedback("已删除对话。", false);
    view.focus();
}

fn draw(view: Surface) {
    let query = value("thread-search");
    let active_quote = match view {
        Paper => reader::question_scope().and_then(|(_, page, quote)| quote.map(|s| (page, s))),
        Workspace => None,
    };
    let active_text = active_quote.as_ref().map(|(_, text)| text.as_str());
    let Some(list) = in_owner(view, |list| list.visible(&query, active_text)) else {
        return;
    };
    let root = reset("thread-list");
    if list.is_empty() {
        child(&root, "p", "context-note", "没有匹配的对话。");
    }
    for thread in list {
        let state = thread.borrow();
        let selected = view.owns(&thread);
        let row = child(&root, "div", "thread-row", "");
        attr(&row, "role", "listitem");
        attr(&row, "data-thread", &state.id.to_string());
        class(&row, "active", selected);
        let open = button(&row, "choose", "");
        open.set_class_name("thread-select");
        if selected {
            attr(&open, "aria-current", "true");
        }
        let name = state.name();
        child(&open, "strong", "", &name);
        let mut info = vec![format!("{} 轮", state.history.log.len())];
        if state.pinned {
            info.push("已置顶".into());
        }
        if !state.draft.trim().is_empty() {
            info.push("草稿".into());
        }
        let quote = if selected {
            &active_quote
        } else {
            &state.parked_quote
        };
        if let Some((page, _)) = quote {
            info.push(format!("第 {page} 页选文"));
        }
        if selected {
            info.push("当前".into());
        }
        child(&open, "small", "", &info.join(" · "));
        let more = button(&row, "options", "···");
        more.set_class_name("icon-btn");
        attr(&more, "aria-label", &format!("管理{name}"));
        attr(&more, "aria-expanded", "false");
        let tools = child(&row, "div", "thread-tools", "");
        tools.set_hidden(true);
        for (key, label) in [
            (
                "pin",
                if state.pinned {
                    "取消置顶"
                } else {
                    "置顶"
                },
            ),
            ("rename", "重命名"),
            ("archive", "保存到存档"),
            ("delete", "删除"),
        ] {
            let action = button(&tools, key, label);
            action.set_class_name("");
            if key == "archive" && state.history.log.is_empty() {
                flag(&action, "disabled", true);
                attr(&action, "title", "有已完成的问答后才能保存");
            }
        }
    }
    class(&el("thread-status"), "error", false);
    text("thread-status", "仅在本窗口保留。点「···」可保存到工作区。");
}

pub(super) fn open(view: Surface) {
    let Some(current) = view.current() else {
        view.feedback("请先选择工作区。", true);
        return;
    };
    if view.busy() || dialog().open() {
        return;
    }
    panel::close(view, false);
    // A close event may still be queued when the picker is reopened.
    archives::clear();
    set("thread-search", "");
    let hint = view.name("搜索标题、草稿和问答", "搜索标题、草稿、选文和问答");
    input("thread-search").set_placeholder(hint);
    attr(&el("thread-search"), "aria-label", hint);
    text(
        "thread-heading",
        &format!("切换对话 · {}", current.borrow().title),
    );
    OPEN.set(Some(view));
    draw(view);
    if dialog().show_modal().is_err() {
        reset_list();
        view.feedback("无法打开对话列表。", true);
        return;
    }
    let _ = el("thread-search").focus();
}

fn refocus(view: Surface, id: u64) {
    draw(view);
    if let Some(btn) = query(&format!("[data-thread='{id}'] [data-action=options]")).first() {
        let _ = btn.unchecked_ref::<HtmlElement>().focus();
    } else {
        let _ = el("thread-search").focus();
    }
}

fn rename(view: Surface, thread: Thread) {
    let Some(current) = view.current() else {
        return;
    };
    let prompt = Dialog::new("重命名对话");
    let field = prompt.single_line("标题", &thread.borrow().name());
    attr(&field, "maxlength", "64");
    attr(&field, "placeholder", "留空则使用首个问题");
    task(async move {
        if prompt.show("保存", false).await && OPEN.get() == Some(view) && view.owns(&current) {
            thread.borrow_mut().rename(&field.value());
            let id = thread.borrow().id;
            controls(view);
            refocus(view, id);
        }
        Ok(())
    });
}

fn navigate(event: web_sys::Event) {
    let Some(key) = event.dyn_ref::<KeyboardEvent>() else {
        return;
    };
    if key.is_composing() || key.key_code() == 229 || key.default_prevented() {
        return;
    }
    let options = query(
        "#thread-window:not([hidden]) .thread-select, #archive-list:not([hidden]) .thread-select",
    );
    if options.is_empty() {
        return;
    }
    let active = options
        .iter()
        .position(|node| node.matches(":focus").unwrap_or(false));
    let search = target(&event, "#thread-search").is_some();
    if !search && active.is_none() && target(&event, "#archive-search").is_none() {
        return;
    }
    let next = match key.key().as_str() {
        "ArrowDown" => active.map_or(0, |i| (i + 1) % options.len()),
        "ArrowUp" => active
            .unwrap_or(0)
            .checked_sub(1)
            .unwrap_or(options.len() - 1),
        "Enter" if search => {
            event.prevent_default();
            options[0].unchecked_ref::<HtmlElement>().click();
            return;
        }
        _ => return,
    };
    event.prevent_default();
    let _ = options[next].unchecked_ref::<HtmlElement>().focus();
}

pub(super) fn mount() -> Ui {
    archives::mount()?;
    for view in [Workspace, Paper] {
        click(view.name("chat-threads", "reader-threads"), move || {
            open(view)
        })?;
        click(view.name("new-chat", "reader-new"), move || {
            new_thread(view)
        })?;
    }
    on("chat-agent-mode", "change", |_| {
        if let Some(current) = Workspace.current() {
            current.borrow_mut().mode = value("chat-agent-mode");
        }
    })?;
    on("thread-dialog", "close", |_| {
        if !dialog().open() {
            reset_list();
        }
    })?;
    on("thread-dialog", "keydown", navigate)?;
    on("thread-dialog", "cancel", |event| {
        if let Some(toggle) = query(
            "#thread-window:not([hidden]) #thread-list [data-action=options][aria-expanded=true]",
        )
        .first()
        {
            event.prevent_default();
            let trigger = toggle.unchecked_ref::<HtmlElement>();
            trigger.click();
            let _ = trigger.focus();
        }
    })?;
    click("thread-close", || dialog().close())?;
    click("thread-create", || {
        if let Some(view) = OPEN.get() {
            new_thread(view);
        }
    })?;
    on("thread-search", "input", |_| {
        if let Some(view) = OPEN.get() {
            draw(view);
        }
    })?;
    on("thread-list", "click", |ev| {
        let Some(view) = OPEN.get() else { return };
        let Some(row) = target(&ev, "[data-thread]") else {
            return;
        };
        let Some(btn) = target(&ev, "[data-action]") else {
            return;
        };
        let Ok(id) = data(&row, "thread").parse() else {
            return;
        };
        let Some(thread) = in_owner(view, |list| list.find(id)).flatten() else {
            return;
        };
        match data(&btn, "action").as_str() {
            "choose" => choose(view, id),
            "options" => {
                let show = btn.get_attribute("aria-expanded").as_deref() != Some("true");
                for other in query("#thread-list [data-action=options]") {
                    let active = show && other == btn;
                    attr(
                        &other,
                        "aria-expanded",
                        if active { "true" } else { "false" },
                    );
                    if let Some(node) = other.next_element_sibling() {
                        flag(&node, "hidden", !active);
                    }
                }
                if show && let Some(node) = btn.next_element_sibling() {
                    node.scroll_into_view_with_bool(false);
                }
            }
            "pin" => {
                let pinned = thread.borrow().pinned;
                thread.borrow_mut().pinned = !pinned;
                refocus(view, id);
            }
            "rename" => rename(view, thread),
            "archive" => archives::save(thread),
            "delete" => request::delete(view, thread),
            _ => {}
        }
    })
}
