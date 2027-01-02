//! Opt-in workspace storage for the two conversation pickers. Only a selected
//! question can be copied into a separate, unsent draft.
mod draft;
mod record;

use super::{OPEN, Thread, dialog};
use crate::{
    api,
    dialog::Dialog,
    dom::*,
    markdown,
    projects::{self, Project},
};
use record::{Archive, INVALID, Page, Summary};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::HtmlElement;

// Every change of owner, dialog, tab or request retires the previous callback.
thread_local! {
    static GENERATION: Cell<u64> = const { Cell::new(0) };
    static DETAIL: RefCell<Option<Detail>> = const { RefCell::new(None) };
    static LIST: RefCell<Option<Page>> = const { RefCell::new(None) };
}

struct Detail {
    doc: Archive,
    revision: u64,
}

struct Request {
    project: Project,
    generation: u64,
}

impl Request {
    fn begin() -> Option<Self> {
        let project = projects::current()?;
        let thread = OPEN.get()?.current()?;
        let owner = &thread.borrow().owner;
        if !dialog().open() || project.instance_id != owner.instance || project.id != owner.ws {
            return None;
        }
        let generation = GENERATION.get().wrapping_add(1);
        GENERATION.set(generation);
        Some(Self {
            project,
            generation,
        })
    }

    fn current(&self) -> bool {
        self.generation == GENERATION.get() && dialog().open() && self.project.is_current()
    }

    async fn fetch<T: DeserializeOwned>(
        &self,
        method: &str,
        suffix: &str,
        body: Option<&Value>,
    ) -> Option<T> {
        if !self.current() {
            return None;
        }
        let route = format!("chat-archives{suffix}");
        let result = self.project.request(method, &route, body).await;
        if !self.current() {
            return None;
        }
        editing(false);
        match result.and_then(|v| serde_json::from_value(v).map_err(|_| JsValue::from_str(INVALID)))
        {
            Ok(value) => Some(value),
            Err(e) => {
                status(&api::reason(&e), true);
                None
            }
        }
    }
}

fn status(message: &str, error: bool) {
    let id = if el("archive-panel").hidden() {
        "thread-status"
    } else {
        "archive-status"
    };
    text(id, message);
    class(&el(id), "error", error);
}

fn editing(active: bool) {
    for id in ["thread-live", "thread-archives"] {
        disable(id, active);
    }
    for id in ["thread-window", "archive-panel"] {
        flag(&el(id), "inert", active);
    }
}

fn tab(saved: bool) {
    for (id, pressed) in [("thread-live", !saved), ("thread-archives", saved)] {
        attr(
            &el(id),
            "aria-pressed",
            if pressed { "true" } else { "false" },
        );
    }
    hide("thread-window", saved);
    hide("archive-panel", !saved);
}

fn detail_mode(active: bool) {
    hide("archive-find", active);
    hide("archive-list", active);
    hide("archive-tools", !active);
    hide("archive-detail", !active);
    if active {
        hide("archive-pages", true);
    } else {
        DETAIL.set(None);
        reset("archive-detail");
    }
}

pub(super) fn clear() {
    GENERATION.set(GENERATION.get().wrapping_add(1));
    LIST.set(None);
    tab(false);
    editing(false);
    detail_mode(false);
    class(&el("thread-status"), "error", false);
    reset("archive-list");
    reset("archive-status");
    set("archive-search", "");
    hide("archive-pages", true);
}

pub(super) fn save(thread: Thread) {
    let Some(request) = Request::begin() else {
        return;
    };
    let state = thread.borrow();
    let count = state.history.log.len();
    if count == 0 || state.active.is_some() || state.owner.instance != request.project.instance_id {
        return;
    }
    let prompt = Dialog::new("保存到工作区存档");
    let field = prompt.single_line("存档标题", &state.name());
    attr(&field, "maxlength", "80");
    attr(&field, "required", "");
    prompt.line(
        &request.project.display_name,
        &format!("保存 {count} 轮问答、分支、星标和来源。不附带草稿、选文或上下文摘要。"),
    );
    drop(state);
    task(async move {
        if !prompt.show("保存存档", false).await || !request.current() {
            return Ok(());
        }
        let body = match record::snapshot(&thread.borrow().history, &field.value()) {
            Ok(body) => body,
            Err(message) => {
                status(message, true);
                return Ok(());
            }
        };
        status("正在保存存档…", false);
        editing(true);
        if let Some(saved) = request.fetch::<Summary>("POST", "", Some(&body)).await {
            if saved.valid() && saved.turn_count == count {
                browse("已保存到工作区。");
            } else {
                status(INVALID, true);
            }
        }
        Ok(())
    });
}

fn browse(message: &'static str) {
    let Some(project) = projects::current() else {
        return;
    };
    tab(true);
    text(
        "thread-heading",
        &format!("对话存档 · {}", project.display_name),
    );
    set("archive-search", "");
    let _ = el("archive-search").focus();
    load(0, message);
}

fn load(offset: usize, message: &'static str) {
    let Some(request) = Request::begin() else {
        return;
    };
    let query = value("archive-search").trim().to_owned();
    LIST.set(None);
    detail_mode(false);
    reset("archive-list");
    hide("archive-pages", true);
    status("正在查找存档…", false);
    task(async move {
        let page: Option<Page> = if offset == 0 && query.is_empty() {
            request.fetch("GET", "", None).await
        } else {
            request
                .fetch("POST", "/search", Some(&json!({"q":query,"offset":offset})))
                .await
        };
        if let Some(page) = page {
            if !page.valid(offset) {
                status(INVALID, true);
            } else if page.items.is_empty() && offset > 0 {
                load(offset.saturating_sub(page.limit), message);
            } else {
                draw(page, query.is_empty(), message);
            }
        }
        Ok(())
    });
}

fn draw(page: Page, all: bool, message: &str) {
    let list = reset("archive-list");
    for item in &page.items {
        let row = child(&list, "div", "thread-row", "");
        attr(&row, "role", "listitem");
        let open = button(&row, "inspect", "");
        open.set_class_name("thread-select");
        attr(&open, "data-archive", &item.id);
        child(&open, "strong", "", &item.title);
        child(
            &open,
            "small",
            "",
            &format!("{} · {} 轮", short_time(&item.created_at), item.turn_count),
        );
        let remove = button(&row, "remove", "删除");
        attr(&remove, "data-archive", &item.id);
        attr(
            &remove,
            "aria-label",
            &format!("删除存档「{}」", item.title),
        );
        remove.set_class_name("text-button");
    }
    if page.items.is_empty() {
        child(
            &list,
            "p",
            "context-note",
            if all {
                "还没有存档。在「本窗口」点对话旁的「···」，选择「保存到存档」。"
            } else {
                "没有匹配的存档。试试其他标题或问答内容。"
            },
        );
    }
    let end = page.offset + page.items.len();
    hide("archive-pages", page.total <= page.limit);
    text(
        "archive-range",
        &format!("{}–{} / {}", page.offset + 1, end, page.total),
    );
    disable("archive-prev", page.offset == 0);
    disable("archive-next", end >= page.total);
    status(&format!("{message}共 {} 份", page.total), false);
    LIST.set(Some(page));
}

fn show(id: String) {
    let Some(request) = Request::begin() else {
        return;
    };
    status("正在打开存档…", false);
    task(async move {
        if let Some(doc) = request
            .fetch::<Archive>("GET", &format!("/{id}"), None)
            .await
        {
            if !doc.valid(&id) {
                status(INVALID, true);
                return Ok(());
            }
            detail_mode(true);
            let root = reset("archive-detail");
            child(&root, "h4", "", &doc.summary.title);
            child(
                &root,
                "small",
                "",
                &format!(
                    "{} · {} 轮",
                    short_time(&doc.summary.created_at),
                    doc.turns.len()
                ),
            );
            for (i, turn) in doc.turns.iter().enumerate() {
                let section = child(&root, "section", "", "");
                let bar = child(&section, "div", "archive-turn", "");
                child(&bar, "small", "", &turn.heading(i));
                for (action, label) in [
                    ("copy-question", "复制问题"),
                    ("draft-question", "用此问题新建对话"),
                ] {
                    let trigger = button(&bar, action, label);
                    trigger.set_class_name("text-button");
                    attr(&trigger, "data-question", &i.to_string());
                    attr(&trigger, "aria-label", &format!("{label}，第 {} 轮", i + 1));
                }
                child(&section, "p", "archive-question", &turn.question);
                let answer = child(&section, "div", "chat-prose", "");
                if markdown::render(&answer, &turn.answer, false).is_err() {
                    answer.set_text_content(Some(&turn.answer));
                }
                for (index, source) in turn.sources.iter().enumerate() {
                    child(
                        &section,
                        "small",
                        "archive-source",
                        &format!("[{}] {} · 第 {} 页", index + 1, source.title, source.page),
                    );
                }
            }
            DETAIL.set(Some(Detail {
                doc,
                revision: crate::access::revision(),
            }));
            status("工作区只读存档", false);
            root.set_scroll_top(0);
            let _ = root.focus();
        }
        Ok(())
    });
}

fn remove(id: String, title: String) {
    let Some(request) = Request::begin() else {
        return;
    };
    task(async move {
        let message = format!(
            "将从「{}」永久删除存档「{title}」。本窗口的对话不受影响。",
            request.project.display_name
        );
        if !crate::confirm("删除这份存档？", &message).await || !request.current() {
            return Ok(());
        }
        status("正在删除存档…", false);
        editing(true);
        let body = json!({"confirm":id});
        if let Some(result) = request
            .fetch::<Value>("DELETE", &format!("/{id}"), Some(&body))
            .await
        {
            if result["ok"] == true {
                let offset = LIST.with_borrow(|page| page.as_ref().map_or(0, |p| p.offset));
                load(offset, "已删除存档。");
                let _ = el("archive-search").focus();
            } else {
                status(INVALID, true);
            }
        }
        Ok(())
    });
}

pub(super) fn mount() -> Ui {
    click("thread-live", || {
        clear();
        if let Some(view) = OPEN.get()
            && let Some(thread) = view.current()
        {
            text(
                "thread-heading",
                &format!("切换对话 · {}", thread.borrow().title),
            );
            super::draw(view);
            let _ = el("thread-search").focus();
        }
    })?;
    click("thread-archives", || browse(""))?;
    on("archive-find", "submit", |ev| {
        ev.prevent_default();
        load(0, "");
    })?;
    on("archive-search", "input", |_| {
        // The browser's native clear button and Escape both emit input.
        // No partial term is submitted until the user explicitly searches.
        if value("archive-search").is_empty() {
            load(0, "");
        } else {
            GENERATION.set(GENERATION.get().wrapping_add(1));
            LIST.set(None);
            reset("archive-list");
            hide("archive-pages", true);
            status("按回车或点「查找」搜索存档。", false);
        }
    })?;
    for id in ["archive-prev", "archive-next"] {
        click(id, move || {
            let offset = LIST.with_borrow(|page| {
                page.as_ref().map(|p| {
                    if id == "archive-prev" {
                        p.offset.saturating_sub(p.limit)
                    } else {
                        p.offset + p.limit
                    }
                })
            });
            if let Some(n) = offset {
                load(n, "");
                let _ = el("archive-search").focus();
            }
        })?;
    }
    on("archive-list", "click", |ev| {
        let Some(btn) = target(&ev, "[data-archive]") else {
            return;
        };
        let id = data(&btn, "archive");
        // Resolve the display name and identity from one validated response.
        let title = LIST.with_borrow(|page| {
            page.as_ref()?
                .items
                .iter()
                .find(|item| item.id == id)
                .map(|item| item.title.clone())
        });
        if let Some(title) = title {
            match data(&btn, "action").as_str() {
                "inspect" => show(id),
                "remove" => remove(id, title),
                _ => {}
            }
        }
    })?;
    on("archive-detail", "click", draft::handle)?;
    click("archive-back", || {
        let id = DETAIL.with_borrow(|doc| doc.as_ref().map(|d| d.doc.summary.id.clone()));
        detail_mode(false);
        LIST.with_borrow(|page| {
            if let Some(page) = page {
                hide("archive-pages", page.total <= page.limit);
                status(&format!("共 {} 份", page.total), false);
            }
        });
        if let Some(id) = id
            && let Some(button) = query(&format!("#archive-list [data-archive='{id}']")).first()
        {
            let _ = button.unchecked_ref::<HtmlElement>().focus();
        }
    })?;
    click("archive-download", || {
        DETAIL.with_borrow(|doc| {
            if let Some(Detail { doc, .. }) = doc {
                let name = format!("chat-archive-{}.md", doc.summary.id);
                if let Err(error) = download(
                    &name,
                    "text/markdown;charset=utf-8",
                    doc.markdown().as_bytes(),
                ) {
                    status(&api::reason(&error), true);
                }
            }
        })
    })?;
    click("archive-delete", || {
        DETAIL.with_borrow(|doc| {
            if let Some(Detail { doc, .. }) = doc {
                remove(doc.summary.id.clone(), doc.summary.title.clone());
            }
        })
    })
}
