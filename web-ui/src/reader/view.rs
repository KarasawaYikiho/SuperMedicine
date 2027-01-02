use super::{
    Paper, active, bookmarks, clear_quote, dialog, find, focus_page, preview, remember_top,
    restore_quote,
};
use crate::{api, chat, dom::*};
use std::{cell::Cell, ops::Range};
use wasm_bindgen::JsCast;
use web_sys::{KeyboardEvent, PointerEvent, ScrollIntoViewOptions, ScrollLogicalPosition};

pub(super) const SELECT: &str = "选中原文后可引用提问";

thread_local! {
    static MOUNTED: Cell<bool> = const { Cell::new(false) };
    static SIZE: Cell<i32> = const { Cell::new(18) };
    static SPLIT: Cell<i32> = const { Cell::new(60) };
}

pub fn pane(name: &str) {
    let chat = name == "chat";
    if chat {
        active(remember_top);
    }
    mark_pane(chat);
    if chat {
        chat::show_reader();
    }
}

fn mark_pane(chat: bool) {
    attr(&dialog(), "data-pane", if chat { "chat" } else { "read" });
    for (tab, pressed) in [("reader-chat-tab", chat), ("reader-read-tab", !chat)] {
        attr(
            &el(tab),
            "aria-pressed",
            if pressed { "true" } else { "false" },
        );
    }
}

pub(super) fn reset() {
    preview::reset();
    find::close(false);
    bookmarks::reset();
    for id in [
        "reader-title",
        "reader-subtitle",
        "reader-paper-title",
        "reader-byline",
        "reader-total",
        "reader-page-label",
        "reader-page-status",
        "reader-excerpt",
        "reader-text",
    ] {
        text(id, "");
    }
    set("reader-page", "");
    text("reader-selection-info", SELECT);
    for id in ["reader-quoted", "reader-retry", "reader-find-all"] {
        hide(id, true);
    }
    for id in [
        "reader-prev",
        "reader-next",
        "reader-search",
        "reader-page",
        "reader-quote",
    ] {
        disable(id, true);
    }
    el("reader-scroll").set_scroll_top(0);
    for toast in query("#paper-reader .reader-toasts") {
        toast.remove();
    }
}

pub(super) fn heading(ws: &str, paper: &Paper) {
    let authors = paper.authors.join(", ");
    let doi = paper.doi.as_deref().unwrap_or_default();
    let pmid = paper.pmid.as_deref().unwrap_or_default();
    let subtitle = [ws, &authors, doi]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    let mut byline = vec![];
    if !authors.is_empty() {
        byline.push(authors);
    }
    if !doi.is_empty() {
        byline.push(format!("DOI {doi}"));
    }
    if !pmid.is_empty() {
        byline.push(format!("PMID {pmid}"));
    }
    text("reader-title", &paper.title);
    text("reader-paper-title", &paper.title);
    text("reader-subtitle", &subtitle);
    text("reader-byline", &byline.join("   ·   "));
    text("reader-total", &format!("/ {}", paper.pages));
}

pub(super) fn loading(page: u32) {
    // The pager is disabled during a load. Give its focus to the document
    // before the browser falls back to <body> outside the modal reader.
    if document()
        .active_element()
        .is_some_and(|node| el("reader-pager").contains(Some(&node)))
    {
        let _ = el("reader-scroll").focus();
    }
    preview::loading();
    text("reader-text", "");
    text("reader-selection-info", SELECT);
    el("reader-scroll").set_scroll_top(0);
    hide("reader-retry", true);
    text("reader-page-status", "正在读取原文…");
    text("reader-page-label", "");
    set("reader-page", &page.to_string());
}

pub(super) fn ready() {
    let Some((page, pages, loading)) = active(|r| (r.displayed, r.pages, r.request.is_some()))
    else {
        return;
    };
    let disabled = pages == 0 || loading;
    disable("reader-page", disabled);
    disable("reader-prev", disabled || page <= 1);
    disable("reader-next", disabled || page >= pages);
    disable("reader-search", pages == 0);
    bookmarks::controls();
    hide("reader-find-all", pages <= 1);
    refresh_quote();
    chat::reader_ready();
}

pub fn refresh_quote() {
    let Some((quote, selected)) = active(|r| (r.position.quote.clone(), !r.selection.is_empty()))
    else {
        return;
    };
    let busy = chat::reader_busy();
    hide("reader-quoted", quote.is_none());
    let value = quote.as_ref().map(|(_, s)| s.as_str()).unwrap_or_default();
    if el("reader-excerpt").text_content().as_deref() != Some(value) {
        text("reader-excerpt", value);
    }
    disable("reader-unquote", busy);
    disable("reader-quote", busy || !selected);
}

// Use only text nodes. Selection and search offsets refer to the unmodified
// text, even when a paper contains markup or the excerpt spans multiple lines.
pub(super) fn render(range: Option<Range<usize>>) {
    let Some(Some(content)) = active(|r| r.content.clone()) else {
        return;
    };
    let node = el("reader-text");
    if let Some(range) = range {
        node.set_text_content(Some(&content[..range.start]));
        let mark = child(&node, "mark", "active", &content[range.clone()]);
        let tail = document().create_text_node(&content[range.end..]);
        let _ = node.append_child(&tail);
        let options = ScrollIntoViewOptions::new();
        options.set_block(ScrollLogicalPosition::Center);
        mark.scroll_into_view_with_scroll_into_view_options(&options);
    } else {
        node.set_text_content(Some(&content));
    }
    active(|r| {
        r.selection.clear();
        r.bookmarks.highlight = None;
    });
    text("reader-selection-info", SELECT);
    bookmarks::controls();
    disable("reader-quote", true);
}

pub(super) fn selection_range() -> Option<web_sys::Range> {
    if el("reader-sheet").hidden() {
        return None;
    }
    let selection = document().get_selection().ok()??;
    let article = el("reader-text");
    if selection.is_collapsed()
        || selection.range_count() != 1
        || !article.contains(selection.anchor_node().as_ref())
        || !article.contains(selection.focus_node().as_ref())
    {
        return None;
    }
    selection.get_range_at(0).ok()
}

fn update_selection() {
    if active(|r| r.content.is_some() && !r.preview.showing) != Some(true) {
        return;
    }
    let mut value = selection_range()
        .map(|range| String::from(range.to_string()).trim().to_owned())
        .unwrap_or_default();
    let count = value.chars().take(4001).count();
    let label = match count {
        0 => SELECT.into(),
        1..=4000 => format!("已选 {count} 字"),
        _ => {
            value.clear();
            "选文最多 4,000 字".into()
        }
    };
    text("reader-selection-info", &label);
    disable("reader-quote", value.is_empty() || chat::reader_busy());
    active(|r| r.selection = value);
    bookmarks::controls();
}

fn quote() {
    if chat::reader_busy() {
        return;
    }
    let Some((page, selection)) = active(|r| (r.position.page, std::mem::take(&mut r.selection)))
    else {
        return;
    };
    if selection.is_empty() {
        return;
    }
    restore_quote(page, &selection);
    if let Ok(Some(selection)) = document().get_selection() {
        let _ = selection.remove_all_ranges();
    }
    pane("chat");
    let _ = el("reader-question").focus();
}

fn scale(delta: i32) {
    let size = (SIZE.get() + delta).clamp(14, 30);
    SIZE.set(size);
    let _ = dialog()
        .style()
        .set_property("--reader-size", &format!("{size}px"));
    disable("reader-smaller", size <= 14);
    disable("reader-larger", size >= 30);
}
fn split(value: i32) {
    let ratio = value.clamp(40, 70);
    SPLIT.set(ratio);
    let _ = dialog()
        .style()
        .set_property("--reader-split", &format!("{ratio}%"));
    attr(&el("reader-grip"), "aria-valuenow", &ratio.to_string());
}
fn mount_grip() -> Ui {
    on("reader-grip", "pointerdown", |e| {
        let Some(pointer) = e.dyn_ref::<PointerEvent>() else {
            return;
        };
        let grip = el("reader-grip");
        if grip.set_pointer_capture(pointer.pointer_id()).is_ok() {
            class(&grip, "dragging", true);
        }
    })?;
    on("reader-grip", "pointermove", |e| {
        let Some(pointer) = e.dyn_ref::<PointerEvent>() else {
            return;
        };
        if el("reader-grip").has_pointer_capture(pointer.pointer_id()) {
            let width = dialog().client_width().max(1);
            split((100.0 * f64::from(pointer.client_x()) / f64::from(width)).round() as i32);
        }
    })?;
    on("reader-grip", "lostpointercapture", |_| {
        class(&el("reader-grip"), "dragging", false)
    })?;
    on("reader-grip", "keydown", |e| {
        let Some(key) = e.dyn_ref::<KeyboardEvent>() else {
            return;
        };
        let delta = match key.key().as_str() {
            "ArrowLeft" => -3,
            "ArrowRight" => 3,
            _ => return,
        };
        e.prevent_default();
        split(SPLIT.get() + delta);
    })?;
    on("reader-grip", "dblclick", |_| split(60))
}

fn turn(delta: i32) {
    if let Some(page) = active(|r| r.displayed.saturating_add_signed(delta)) {
        focus_page(page, "");
    }
}

pub fn mount() -> Ui {
    if MOUNTED.replace(true) {
        return Ok(());
    }
    find::mount()?;
    preview::mount()?;
    bookmarks::mount()?;
    mount_grip()?;
    // A narrow layout hides one pane immediately. Remember the focused side
    // while both are visible without re-rendering the conversation or draft.
    on("paper-reader", "focusin", |event| {
        if let Some(side) = target(&event, "#reader-conversation, #reader-document") {
            mark_pane(side.id() == "reader-conversation");
        }
    })?;
    on_layout_change("(max-width: 800px)", |narrow, active| {
        let Some(active) = active else { return };
        let chat = match (narrow, active.id().as_str()) {
            (true, "reader-grip") => data(&dialog(), "pane") == "chat",
            (false, "reader-chat-tab") => true,
            (false, "reader-read-tab") => false,
            _ => return,
        };
        let next = if !chat {
            "reader-scroll"
        } else if el("reader-question").has_attribute("disabled") {
            "reader-close"
        } else {
            "reader-question"
        };
        let _ = el(next).focus();
    })?;
    click("reader-close", super::close)?;
    click("reader-theme", || {
        if let Err(error) = crate::appearance::toggle() {
            warn(&api::reason(&error));
        }
    })?;
    click("reader-read-tab", || pane("read"))?;
    click("reader-chat-tab", || pane("chat"))?;
    click("reader-smaller", || scale(-2))?;
    click("reader-larger", || scale(2))?;
    click("reader-retry", super::retry)?;
    click("reader-prev", || turn(-1))?;
    click("reader-next", || turn(1))?;
    on("reader-pager", "submit", |e| {
        e.prevent_default();
        let Some((current, pages)) = active(|r| (r.displayed, r.pages)) else {
            return;
        };
        let page = value("reader-page").parse::<u32>().unwrap_or_default();
        if (1..=pages).contains(&page) {
            focus_page(page, "");
        } else {
            set("reader-page", &current.to_string());
            input("reader-page").select();
        }
    })?;
    on("paper-reader", "cancel", |e| {
        e.prevent_default();
        let reading = el("reader-document").client_width() > 0;
        if reading && !el("reader-bookmarks").hidden() {
            bookmarks::close(true);
        } else if reading && !el("reader-find").hidden() {
            find::close(true);
        } else {
            super::close();
        }
    })?;
    on("paper-reader", "close", |_| {
        // A delayed native close event can arrive after a different paper opens.
        if !dialog().open() {
            super::close();
            // The library may have reflowed below the viewport while reading.
            if let Some(link) = document().active_element()
                && link.class_list().contains("reader-link")
            {
                let opts = ScrollIntoViewOptions::new();
                opts.set_block(ScrollLogicalPosition::Nearest);
                link.scroll_into_view_with_scroll_into_view_options(&opts);
            }
        }
    })?;
    on("paper-reader", "keydown", |e| {
        let Some(key) = e.dyn_ref::<KeyboardEvent>() else {
            return;
        };
        if e.default_prevented()
            || key.is_composing()
            || key.key_code() == 229
            || !(key.ctrl_key() || key.meta_key())
            || !key.key().eq_ignore_ascii_case("f")
        {
            return;
        }
        if !key.shift_key() && target(&e, "#reader-conversation").is_some() {
            return;
        }
        e.prevent_default();
        find::open(key.shift_key());
    })?;
    listen(&document(), "selectionchange", |_| update_selection())?;
    on("reader-quote", "pointerdown", |e| e.prevent_default())?;
    click("reader-quote", quote)?;
    click("reader-unquote", clear_quote)
}
