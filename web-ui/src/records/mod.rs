//! Workspace-bound record editor. Templates are read from the same embedded
//! catalogue as the service. Each workspace instance owns its own local draft.
mod model;
mod requests;
mod sessions;
#[cfg(test)]
mod tests;

use model::{Catalog, Document, Draft, State, multiline};
use std::{
    cell::{OnceCell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use web_sys::{
    Element, Event, HtmlElement, HtmlFormElement, HtmlInputElement, HtmlSelectElement,
    HtmlTextAreaElement,
};

thread_local! {static EDITOR:OnceCell<Rc<Editor>>=const {OnceCell::new()};}

struct Editor {
    sessions: sessions::Panel,
    root: Element,
    catalog: Catalog,
    state: RefCell<State>,
}

fn today() -> String {
    let now = js_sys::Date::new_0();
    format!(
        "{:04}-{:02}-{:02}",
        now.get_full_year(),
        now.get_month() + 1,
        now.get_date()
    )
}
fn add(parent: &Element, tag: &str, text: &str) -> HtmlElement {
    let el = parent
        .owner_document()
        .expect("mounted editor")
        .create_element(tag)
        .expect("static HTML tag");
    el.set_text_content(Some(text));
    parent.append_child(&el).expect("valid editor container");
    el.unchecked_into()
}
fn attr(el: &Element, key: &str, value: &str) {
    el.set_attribute(key, value).expect("static attribute name");
}

pub fn mount() -> Result<(), JsValue> {
    if EDITOR.with(|slot| slot.get().is_some()) {
        return Ok(());
    }
    let Some(root) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.get_element_by_id("records"))
    else {
        return Ok(());
    };
    let catalog = Catalog::load().ok_or("模板读取失败，请重新打开实验页。")?;
    let editor = Rc::new(Editor {
        sessions: sessions::Panel::default(),
        root,
        catalog,
        state: RefCell::default(),
    });
    let mut groups = std::collections::BTreeSet::new();
    for t in &editor.catalog.templates {
        if groups.insert(&t.group) {
            attr(
                &add(&editor.el("group"), "option", &t.group),
                "value",
                &t.group,
            );
        }
    }
    attr(&editor.el("state"), "role", "status");
    editor.controls()?;
    editor.session_controls()?;
    editor.bind();
    EDITOR.with(|slot| {
        let _ = slot.set(editor);
    });
    Ok(())
}

pub fn refresh() -> Result<(), JsValue> {
    mount()?;
    EDITOR.with(|slot| {
        if let Some(editor) = slot.get()
            && !editor.bind()
            && editor.state.borrow().saved
        {
            editor.browse(false);
        }
    });
    Ok(())
}

pub fn reset() -> Result<(), JsValue> {
    EDITOR.with(|slot| {
        if let Some(editor) = slot.get() {
            editor.bind();
        }
    });
    Ok(())
}

pub fn can_leave() -> bool {
    EDITOR.with(|slot| {
        slot.get()
            .is_none_or(|editor| !editor.state.borrow().drafts.values().any(Draft::pending))
    })
}

pub fn retire(instance: &str) {
    EDITOR.with(|slot| {
        let Some(editor) = slot.get() else { return };
        let mut state = editor.state.borrow_mut();
        state
            .drafts
            .retain(|key, _| !matches!(key,Some((_,id)) if id==instance));
        if state
            .workspace
            .as_ref()
            .is_some_and(|(_, id)| id == instance)
        {
            state.bind(None, editor.blank());
            drop(state);
            editor.render(false);
            editor.mode(false);
            editor.reset_sessions();
        }
    });
}

impl Editor {
    fn el(&self, id: &str) -> HtmlElement {
        self.root
            .query_selector(&format!("#record-{id}"))
            .expect("static selector")
            .expect("record editor control")
            .unchecked_into()
    }
    fn text(&self, id: &str, text: &str) {
        self.el(id).set_text_content(Some(text))
    }
    fn disable(&self, id: &str, disabled: bool) {
        let el = self.el(id);
        if disabled {
            attr(&el, "disabled", "")
        } else {
            let _ = el.remove_attribute("disabled");
        }
    }
    fn input(&self, id: &str) -> HtmlInputElement {
        self.el(id).unchecked_into()
    }
    fn group(&self) -> HtmlSelectElement {
        self.el("group").unchecked_into()
    }
    fn blank(&self) -> Document {
        self.catalog.blank(&self.catalog.templates[0].id, &today())
    }
    fn bind(self: &Rc<Self>) -> bool {
        let changed = self
            .state
            .borrow_mut()
            .bind(crate::workspace(), self.blank());
        if changed {
            self.render(false);
            self.mode(false);
            self.reset_sessions();
        }
        changed
    }
    fn on(
        self: &Rc<Self>,
        id: &str,
        kind: &str,
        f: impl Fn(&Rc<Self>, Event) + 'static,
    ) -> Result<(), JsValue> {
        let editor = Rc::clone(self);
        let callback = Closure::<dyn FnMut(Event)>::new(move |event| f(&editor, event));
        self.el(id)
            .add_event_listener_with_callback(kind, callback.as_ref().unchecked_ref())?;
        callback.forget();
        Ok(())
    }
    fn controls(self: &Rc<Self>) -> Result<(), JsValue> {
        self.on("catalog", "click", |e, _| e.mode(false))?;
        self.on("saved", "click", |e, _| e.mode(true))?;
        self.on("group", "change", |e, _| e.browse(false))?;
        self.on("query", "input", |e, _| {
            e.state.borrow_mut().offset = 0;
            e.browse(true);
        })?;
        for (id, forward) in [("prev", false), ("next", true)] {
            self.on(id, "click", move |e, _| {
                let mut s = e.state.borrow_mut();
                s.offset = if forward {
                    s.offset.saturating_add(model::PAGE)
                } else {
                    s.offset.saturating_sub(model::PAGE)
                };
                drop(s);
                e.browse(false);
            })?;
        }
        self.on("choices", "click", |e, event| {
            if let Some(key) = event
                .target()
                .and_then(|n| n.dyn_into::<Element>().ok())
                .and_then(|el| el.closest("button[data-key]").ok().flatten())
                .and_then(|b| b.get_attribute("data-key"))
            {
                e.open(Some(key), None);
            }
        })?;
        self.on("editor", "input", |e, event| e.edit(event))?;
        self.on("editor", "submit", |e, event| {
            event.prevent_default();
            e.persist(false);
        })?;
        self.on("delete", "click", |e, _| e.persist(true))?;
        self.on("import", "click", |e, _| e.input("file").click())?;
        self.on("file", "change", |e, _| {
            let input = e.input("file");
            let file = input.files().and_then(|files| files.item(0));
            input.set_value("");
            if file.is_some() {
                e.open(None, file);
            }
        })?;
        self.on("export", "click", |e, _| {
            let Some(doc) = e.document_value() else {
                return;
            };
            let name = format!("{}-record.json", doc.template);
            if let Ok(mut bytes) = serde_json::to_vec_pretty(&doc) {
                bytes.push(b'\n');
                if crate::download(&name, "application/json", &bytes).is_ok() {
                    crate::notify("已开始导出 JSON");
                    return;
                }
            }
            crate::notify("无法导出记录，请检查下载权限。");
        })
    }
    fn edit(&self, event: Event) {
        let Some(target) = event.target() else { return };
        let mut state = self.state.borrow_mut();
        if state.current().writing.is_some() {
            return;
        }
        state.selection += 1;
        let draft = state.current_mut();
        if let Some(input) = target.dyn_ref::<HtmlInputElement>() {
            if input.id() == "record-title" {
                input.set_custom_validity("");
                draft.data.title = input.value();
            } else if !input.name().is_empty() {
                draft.data.fields.insert(input.name(), input.value());
            }
        } else if let Some(area) = target.dyn_ref::<HtmlTextAreaElement>() {
            draft.data.fields.insert(area.name(), area.value());
        } else {
            return;
        }
        draft.dirty = true;
        drop(state);
        self.status();
    }
    fn status(&self) {
        let state = self.state.borrow();
        let draft = state.current();
        let busy = draft.writing.is_some();
        let bound = state.workspace.is_some();
        let msg = if busy {
            "处理中…".into()
        } else if draft.dirty {
            "未保存".into()
        } else if let Some(id) = &draft.prior {
            format!("已保存 · 修订 {}", id.revision)
        } else {
            "新记录".into()
        };
        self.text("state", &msg);
        self.disable("save", !bound || busy);
        self.disable("saved", !bound);
        self.el("delete").set_hidden(draft.prior.is_none());
        for id in ["body", "delete", "import", "export"] {
            self.disable(id, busy);
        }
        self.text(
            "context",
            if bound && crate::access::required() {
                "保存在服务器的工作区"
            } else if bound {
                "保存在本机工作区"
            } else {
                "选择工作区后可保存，也可直接导出文件。"
            },
        );
    }
    fn highlight(&self) {
        let state = self.state.borrow();
        let draft = state.current();
        let selected = if state.saved {
            draft.prior.as_ref().map(|p| p.id.as_str())
        } else {
            Some(draft.data.template.as_str())
        };
        let buttons = self
            .el("choices")
            .query_selector_all("button[data-key]")
            .expect("choice selector");
        for i in 0..buttons.length() {
            if let Some(node) = buttons.item(i) {
                let el = node.unchecked_into::<Element>();
                let active = el.get_attribute("data-key").as_deref() == selected;
                attr(&el, "aria-pressed", if active { "true" } else { "false" });
            }
        }
    }
    fn render(&self, focus: bool) {
        let state = self.state.borrow();
        let doc = &state.current().data;
        let template = self
            .catalog
            .template(&doc.template)
            .expect("validated document");
        self.text("name", &template.name);
        let title = self.input("title");
        title.set_value(&doc.title);
        title.set_custom_validity("");
        self.text("fields", "");
        let panel = self.el("fields");
        let field = |id: &str, label: &str, limit: usize| {
            let multi = multiline(id);
            let row = add(&panel, "div", "");
            row.set_class_name(if multi || id == "detail3" {
                "form-group wide"
            } else {
                "form-group"
            });
            let name = format!("record-{id}");
            attr(&add(&row, "label", label), "for", &name);
            let input = add(&row, if multi { "textarea" } else { "input" }, "");
            input.set_id(&name);
            attr(&input, "name", id);
            attr(&input, "autocomplete", "off");
            attr(&input, "maxlength", &limit.to_string());
            let value = doc.fields.get(id).map(String::as_str).unwrap_or("");
            if multi {
                attr(&input, "rows", if id == "results" { "4" } else { "2" });
                input
                    .unchecked_into::<HtmlTextAreaElement>()
                    .set_value(value);
            } else {
                attr(&input, "type", if id == "date" { "date" } else { "text" });
                input.unchecked_into::<HtmlInputElement>().set_value(value);
            }
        };
        for (i, item) in self.catalog.fields.iter().enumerate() {
            if i == 4 {
                for (j, label) in template.fields.iter().enumerate() {
                    field(&format!("detail{}", j + 1), label, 512);
                }
            }
            field(&item.id, &item.label, item.limit);
        }
        drop(state);
        self.el("editor").set_hidden(false);
        self.status();
        self.highlight();
        if focus {
            let _ = title.focus();
            if self.root.client_width() <= 1060 {
                self.el("editor").scroll_into_view();
            }
        }
    }
    fn document_value(&self) -> Option<Document> {
        let mut doc = self.state.borrow().current().data.clone();
        doc.title = doc.title.trim().into();
        self.input("title")
            .set_custom_validity(if doc.title.is_empty() {
                "请填写记录标题。"
            } else {
                ""
            });
        if !self
            .el("editor")
            .unchecked_into::<HtmlFormElement>()
            .report_validity()
        {
            return None;
        }
        if !self.catalog.valid(&doc) {
            crate::notify("请检查日期、字段类型或内容长度。");
            return None;
        }
        Some(doc)
    }
}
