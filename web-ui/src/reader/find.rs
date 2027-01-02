//! Local search reads only the current page. Full-text search fetches offsets
//! once, then uses the ordinary page loader to cross page boundaries.
use super::{
    Job, Target, active,
    matches::{self, Matches},
    read, view,
};
use crate::{api, dom::*};
use serde_json::json;
use wasm_bindgen::JsCast;
use web_sys::{InputEvent, KeyboardEvent};

#[derive(Default)]
pub(super) struct Finder {
    whole: bool,
    waiting: bool,
    request: Option<Job>,
    results: Option<Matches>,
}

fn reset() {
    active(|r| {
        r.finder.request = None;
        r.finder.waiting = false;
        r.finder.results = None;
    });
    text("reader-count", "");
    text("reader-find-error", "");
    hide("reader-find-error", true);
}

fn mode(whole: bool) {
    let full = active(|r| {
        r.finder.whole = whole && r.pages > 1;
        r.finder.whole
    })
    .unwrap_or_default();
    attr(
        &el("reader-find-all"),
        "aria-pressed",
        if full { "true" } else { "false" },
    );
    let hint = if full {
        "查找全文"
    } else {
        "查找本页文字"
    };
    input("reader-query").set_placeholder(hint);
    attr(&el("reader-query"), "aria-label", hint);
}

pub(super) fn open(full: bool) {
    if active(|r| r.pages > 0) != Some(true) {
        return;
    }
    super::pane("read");
    super::preview::show_text();
    let resume = el("reader-find").hidden() && !value("reader-query").trim().is_empty();
    hide("reader-find", false);
    super::bookmarks::fit_panels(false);
    attr(&el("reader-search"), "aria-expanded", "true");
    let switch_mode = full && active(|r| !r.finder.whole) == Some(true);
    if switch_mode {
        mode(true);
    }
    if switch_mode || resume {
        search(false, false);
    }
    let field = input("reader-query");
    let _ = field.focus();
    field.select();
}

// Folding the toolbar on short screens must not replace the selected text
// while it is being bookmarked. Reopening resumes the query on that page.
pub(super) fn collapse() {
    reset();
    hide("reader-find", true);
    attr(&el("reader-search"), "aria-expanded", "false");
}

pub(super) fn close(restore_focus: bool) {
    collapse();
    set("reader-query", "");
    mode(false);
    view::render(None);
    if restore_focus {
        let _ = el("reader-search").focus();
    }
}

fn failure(reason: &str) {
    reset();
    view::render(None);
    text("reader-find-error", reason);
    hide("reader-find-error", false);
}

fn show() {
    let Some(Some((label, target))) = active(|r| {
        let matches = r.finder.results.as_ref()?;
        let page = matches.selected_page();
        let target = if let Some(page) = page
            && (page != r.position.page || r.content.is_none())
        {
            Err(page)
        } else {
            Ok(matches.range(r.content.as_deref().unwrap_or_default()))
        };
        Some((matches.label(), target))
    }) else {
        return;
    };
    text("reader-count", &label);
    match target {
        Err(page) => read(Target {
            page,
            from_search: true,
            ..Default::default()
        }),
        Ok(Err(reason)) => failure(reason),
        Ok(Ok(range)) => view::render(range),
    }
}

fn search(delay_input: bool, reverse: bool) {
    reset();
    view::render(None);
    let query = value("reader-query").trim().to_owned();
    if query.is_empty() {
        return;
    }
    let Some(Some((key, pages, page, content, whole))) = active(|r| {
        Some((
            r.key.clone(),
            r.pages,
            r.position.page,
            r.content.clone()?,
            r.finder.whole,
        ))
    }) else {
        return;
    };
    let pattern = match matches::literal(&query) {
        Ok(pattern) => pattern,
        Err(reason) => return failure(reason),
    };
    if !whole {
        let matches = Matches::local(pattern, page, &content);
        active(|r| r.finder.results = Some(matches));
        return show();
    }
    let Some(request) = active(|r| {
        r.finder.waiting = delay_input;
        Job::begin(&mut r.finder.request)
    }) else {
        return;
    };
    let signal = match request {
        Ok(signal) => signal,
        Err(_) => return failure("查找失败，请重试或改用本页查找。"),
    };
    // The same signal invalidates both the debounce callback and the response.
    // A one-shot timer always runs to completion so its Rust closure is released.
    let across = move || {
        if signal.aborted() || !key.current() {
            return;
        }
        active(|r| r.finder.waiting = false);
        text("reader-count", "查找中…");
        task(async move {
            if signal.aborted() || !key.current() {
                return Ok(());
            }
            let path = format!("{}/find", key.path());
            let result =
                api::controlled("POST", &path, Some(&json!({"query":query})), Some(&signal)).await;
            if signal.aborted() || !key.current() {
                return Ok(());
            }
            active(|r| r.finder.request = None);
            match result {
                Err(error) => failure(&api::reason(&error)),
                Ok(data) => match Matches::remote(pattern, &key.id, pages, data) {
                    Err(reason) => failure(reason),
                    Ok(mut matches) => {
                        matches.locate(page, reverse);
                        active(|r| r.finder.results = Some(matches));
                        show();
                    }
                },
            }
            Ok(())
        });
    };
    if delay_input {
        delay(400, across);
    } else {
        across();
    }
}

fn step(reverse: bool) {
    if !el("reader-find-error").hidden() || active(|r| r.finder.waiting) == Some(true) {
        return search(false, reverse);
    }
    if active(|r| {
        if let Some(m) = r.finder.results.as_mut() {
            m.step(r.position.page, reverse);
            return true;
        }
        false
    }) == Some(true)
    {
        show();
    }
}

pub(super) fn before_read(from_search: bool) {
    if from_search {
        return;
    }
    if active(|r| {
        if r.finder.whole
            && let Some(m) = r.finder.results.as_mut()
        {
            m.follow(0);
            return true;
        }
        false
    }) != Some(true)
    {
        reset();
    }
}

pub(super) fn page_ready() {
    if el("reader-find").hidden() {
        return view::render(None);
    }
    if active(|r| {
        if r.finder.whole
            && let Some(m) = r.finder.results.as_mut()
        {
            m.follow(r.position.page);
            return true;
        }
        false
    }) == Some(true)
    {
        show();
    } else {
        search(false, false);
    }
}

pub(super) fn mount() -> Ui {
    click("reader-search", || {
        if el("reader-find").hidden() {
            open(false);
        } else {
            close(true);
        }
    })?;
    click("reader-find-close", || close(true))?;
    click("reader-find-all", || {
        mode(active(|r| !r.finder.whole).unwrap_or_default());
        search(false, false);
        let _ = el("reader-query").focus();
    })?;
    on("reader-query", "input", |e| {
        if e.dyn_ref::<InputEvent>()
            .is_some_and(|input| input.is_composing())
        {
            reset();
            view::render(None);
        } else {
            search(true, false);
        }
    })?;
    // Chromium can send the final input with isComposing still set and
    // no subsequent input. Commit the finished text, never a candidate.
    on("reader-query", "compositionend", |_| {
        if !el("reader-find").hidden() {
            search(true, false);
        }
    })?;
    on("reader-query", "keydown", |e| {
        let Some(key) = e.dyn_ref::<KeyboardEvent>() else {
            return;
        };
        if key.is_composing() || key.key_code() == 229 {
            return;
        }
        match key.key().as_str() {
            "Escape" => {
                e.prevent_default();
                close(true);
            }
            "Enter" => {
                e.prevent_default();
                step(key.shift_key());
            }
            _ => {}
        }
    })?;
    on("reader-find", "submit", |e| {
        e.prevent_default();
        step(false);
    })?;
    click("reader-find-prev", || step(true))
}
