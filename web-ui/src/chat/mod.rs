//! Workspace chat and the paper reader share the same conversation model.
//! Drafts, branches and pending requests stay in memory, keyed by dataset incarnation.
mod history;
mod panel;
mod render;
mod request;

use crate::{api, dom::*, nav, reader};
use history::{History, Question};
use std::{cell::RefCell, collections::HashMap, rc::Rc};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{AbortController, HtmlTextAreaElement, KeyboardEvent};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Surface {
    Workspace,
    Paper,
}
use Surface::*;

#[derive(Clone, PartialEq, Eq, Hash)]
struct Owner {
    ws: String,
    instance: String,
    paper: Option<String>,
    imported: String,
}
struct Session {
    owner: Owner,
    title: String,
    history: History,
    draft: String,
    active: Option<AbortController>,
    editing: Option<usize>,
}
impl Session {
    fn stop(&mut self) {
        if let Some(job) = self.active.take() {
            job.abort();
        }
    }
}
type Thread = Rc<RefCell<Session>>;
thread_local! {
    static ALL: RefCell<HashMap<Owner,Thread>> = RefCell::default();
    static CURRENT: RefCell<[Option<Thread>;2]> = const {RefCell::new([None,None])};
}
impl Surface {
    fn name(self, work: &'static str, paper: &'static str) -> &'static str {
        if self == Paper { paper } else { work }
    }
    fn editor(self) -> &'static str {
        self.name("chat-input", "reader-question")
    }
    fn thread(self) -> &'static str {
        self.name("messages", "reader-thread")
    }
    fn list(self) -> &'static str {
        self.name("messages", "reader-messages")
    }
    fn context(self) -> &'static str {
        self.name("chat-context", "reader-context")
    }
    fn current(self) -> Option<Thread> {
        CURRENT.with_borrow(|s| s[self as usize].clone())
    }
    fn busy(self) -> bool {
        self.current().is_some_and(|s| s.borrow().active.is_some())
    }
    fn owns(self, session: &Thread) -> bool {
        self.current().is_some_and(|s| Rc::ptr_eq(&s, session))
    }
    fn focus(self) {
        let _ = el(self.editor()).focus();
    }
    fn feedback(self, message: &str, error: bool) {
        let id = self.name("chat-hint", "reader-feedback");
        text(id, message);
        class(&el(id), "error", error);
        if self == Workspace {
            hide(id, message.is_empty());
            if error {
                warn(message);
            }
        } else {
            hide(
                "reader-settings",
                !error || !(message.contains("模型") || message.contains("密钥")),
            );
        }
    }
    fn ready(self) -> bool {
        self.current().is_some() && (self == Workspace || reader::question_scope().is_some())
    }
    fn edit_bar(self, busy: bool) {
        let editing = self.current().and_then(|s| s.borrow().editing);
        hide(
            self.name("chat-editing", "reader-editing"),
            editing.is_none(),
        );
        if let Some(index) = editing {
            let label = self.name("chat-edit-label", "reader-edit-label");
            let hint = format!("正在编辑第 {} 轮，发送将从原问题前继续。", index + 1);
            if el(label).text_content().as_deref() != Some(&hint) {
                text(label, &hint);
            }
            disable(self.name("chat-cancel-edit", "reader-cancel-edit"), busy);
        }
    }
    fn cancel_edit(self) {
        if !self.busy()
            && let Some(session) = self.current()
        {
            session.borrow_mut().editing = None;
            self.feedback("已退出编辑，输入内容已保留。", false);
            self.controls();
            self.focus();
        }
    }
    fn controls(self) {
        let busy = self.busy();
        self.edit_bar(busy);
        let empty = self
            .current()
            .is_none_or(|s| s.borrow().history.log.is_empty());
        let send = self.name("send-btn", "reader-send");
        let stop = self.name("cancel-chat", "reader-stop");
        let field = el(self.editor()).unchecked_into::<HtmlTextAreaElement>();
        field.set_read_only(busy);
        field.set_disabled(self == Paper && (self.current().is_none() || !reader::has_pages()));
        hide(send, busy);
        hide(stop, !busy);
        disable(
            send,
            !self.ready() || busy || field.value().trim().is_empty(),
        );
        hide(self.name("welcome", "reader-start"), !empty || busy);
        disable(self.name("new-chat", "reader-clear"), busy || empty);
        if self == Paper {
            reader::refresh_quote();
            let scope = reader::question_scope().map(|(_, page, quote)| {
                format!(
                    "{} · 第 {page} 页",
                    if quote.is_some() { "选文" } else { "本文" }
                )
            });
            text("reader-scope", scope.as_deref().unwrap_or("暂无可引用正文"));
            for b in query("#reader-start button") {
                flag(&b, "disabled", busy || scope.is_none());
            }
        }
        for b in query(&format!("#{} [data-chat]", self.list())) {
            if matches!(data(&b, "chat").as_str(), "retry" | "edit" | "branch") {
                flag(&b, "disabled", busy);
            }
        }
    }
    fn update_draft(self) {
        if let Some(session) = self.current() {
            // Deleting the old text is a normal part of rewriting a turn.
            // An empty input event must never redirect it to a newer branch.
            session.borrow_mut().draft = value(self.editor());
        }
        self.controls();
    }
    fn switch(self, owner: Option<Owner>, title: &str) {
        let old = CURRENT.with_borrow_mut(|s| s[self as usize].take());
        if let Some(s) = old {
            s.borrow_mut().stop();
        }
        let thread = owner.map(|key| {
            ALL.with_borrow_mut(|all| {
                let session = all
                    .entry(key.clone())
                    .or_insert_with(|| {
                        Rc::new(RefCell::new(Session {
                            owner: key,
                            title: title.to_owned(),
                            history: History::default(),
                            draft: String::new(),
                            active: None,
                            editing: None,
                        }))
                    })
                    .clone();
                session.borrow_mut().title = title.to_owned();
                session
            })
        });
        let draft = thread
            .as_ref()
            .map(|s| s.borrow().draft.clone())
            .unwrap_or_default();
        CURRENT.with_borrow_mut(|s| s[self as usize] = thread);
        set(self.editor(), &draft);
        if self == Workspace {
            input("resume-chat").set_checked(false);
        }
        self.feedback("", false);
        render::redraw(self);
        panel::mount(self);
        self.controls();
    }
    fn cancel(self) {
        if let Some(session) = self.current() {
            session.borrow_mut().stop();
            for row in query(&format!("#{} .pending", self.list())) {
                row.remove();
            }
            self.feedback("已停止接收，问题已保留。", false);
            self.controls();
            panel::update(self);
            self.focus();
        }
    }
    fn compose(self) -> Result<Question, JsValue> {
        let text = value(self.editor()).trim().to_owned();
        if text.is_empty() {
            return Err("请输入问题。".into());
        }
        if self == Paper {
            let (_, page, quote) =
                reader::question_scope().ok_or("请选择有可读文字的页码或一段原文。")?;
            Ok(Question {
                text,
                page: Some(page),
                quote,
            })
        } else {
            Ok(Question {
                text,
                ..Default::default()
            })
        }
    }
    fn submit(self) {
        if self.busy() {
            return;
        }
        let raw = value(self.editor());
        let cmd = raw.trim().to_ascii_lowercase();
        if matches!(
            cmd.as_str(),
            "/" | "/context" | "/find" | "/compact" | "/new" | "/export"
        ) {
            set(self.editor(), "");
            self.update_draft();
            match cmd.as_str() {
                "/compact" => request::manage(self, false),
                "/new" => request::manage(self, true),
                "/export" => panel::export(self),
                _ => panel::open(self, cmd == "/find"),
            }
            return;
        }
        let Some(s) = self.current() else {
            self.feedback("请先选择工作区。", true);
            return;
        };
        let question = match self.compose() {
            Ok(q) => q,
            Err(error) => {
                self.feedback(&api::reason(&error), true);
                return;
            }
        };
        let editing = s.borrow().editing;
        request::submit(self, s, question, editing, false);
    }
}

pub fn select_workspace() {
    let project = crate::projects::current();
    let title = project
        .as_ref()
        .map_or("", |p| p.display_name.as_str())
        .to_owned();
    let key = project.map(|p| Owner {
        ws: p.id,
        instance: p.instance_id,
        paper: None,
        imported: String::new(),
    });
    Workspace.switch(key, &title);
}
pub fn enter_paper(id: &str, title: &str) {
    let Some((ws, instance)) = crate::workspace() else {
        return;
    };
    let Some(imported) = reader::imported_at() else {
        return;
    };
    let key = Owner {
        ws,
        instance,
        paper: Some(id.into()),
        imported,
    };
    ALL.with_borrow_mut(|all| {
        all.retain(|k, _| k.instance != key.instance || k.paper != key.paper || *k == key)
    });
    Paper.switch(Some(key), title);
}
pub fn leave_paper() {
    Paper.switch(None, "");
}
pub fn reader_ready() {
    Paper.controls();
}
pub fn reader_busy() -> bool {
    Paper.busy()
}
pub fn retire_paper(instance: &str, id: &str) {
    ALL.with_borrow_mut(|all| {
        all.retain(|k, v| {
            if k.instance == instance && k.paper.as_deref() == Some(id) {
                v.borrow_mut().stop();
                false
            } else {
                true
            }
        })
    });
}
pub fn retire(instance: &str) {
    ALL.with_borrow_mut(|all| {
        all.retain(|k, v| {
            if k.instance == instance {
                v.borrow_mut().stop();
                false
            } else {
                true
            }
        })
    });
}
pub fn can_leave() -> bool {
    ALL.with_borrow(|all| {
        all.values().all(|thread| {
            let s = thread.borrow();
            s.active.is_none() && s.draft.trim().is_empty()
        })
    }) && value("chat-input").trim().is_empty()
}
pub fn show() {
    Workspace.controls();
    panel::update(Workspace);
    render::scroll(Workspace, true);
}

pub fn mount() -> Ui {
    select_workspace();
    for surface in [Workspace, Paper] {
        let form = surface.name("chat-form", "reader-composer");
        on(form, "submit", move |ev| {
            ev.prevent_default();
            surface.submit();
        })?;
        on(surface.editor(), "input", move |_| surface.update_draft())?;
        on(surface.editor(), "keydown", move |event| {
            if let Some(key) = event.dyn_ref::<KeyboardEvent>()
                && !key.is_composing()
                && key.key_code() != 229
                && key.key() == "Enter"
                && !key.shift_key()
                && !key.alt_key()
            {
                key.prevent_default();
                if !key.repeat() {
                    surface.submit();
                }
            }
        })?;
        on(surface.thread(), "scroll", move |_| panel::latest(surface))?;
        click(surface.name("cancel-chat", "reader-stop"), move || {
            surface.cancel()
        })?;
        click(
            surface.name("chat-cancel-edit", "reader-cancel-edit"),
            move || surface.cancel_edit(),
        )?;
        click(surface.name("new-chat", "reader-clear"), move || {
            request::manage(surface, true)
        })?;
    }
    on("reader-start", "click", |event| {
        if let Some(trigger) = target(&event, "button") {
            set(
                "reader-question",
                &trigger.text_content().unwrap_or_default(),
            );
            Paper.update_draft();
            Paper.focus();
        }
    })?;
    click("reader-settings", || {
        reader::close();
        nav::go("settings", "models");
    })?;
    panel::listen_controls()?;
    render::listen_actions()
}
