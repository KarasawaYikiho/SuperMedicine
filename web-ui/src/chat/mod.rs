//! Workspace chat and the paper reader share the same conversation model.
//! Drafts, branches and pending requests stay in memory, keyed by dataset incarnation.
mod history;
mod panel;
mod render;
mod request;
mod switcher;
mod threads;

use crate::{api, dom::*, nav, reader};
use history::{History, Question};
use std::{cell::RefCell, collections::HashMap, rc::Rc};
use threads::Threads;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{AbortController, HtmlTextAreaElement, KeyboardEvent};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Surface {
    Workspace,
    Paper,
}
use Surface::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Shortcut {
    Context,
    Find,
    Compact,
    New,
    Chats,
    Export,
}

impl Shortcut {
    fn parse(text: &str) -> Option<Self> {
        let text = text.trim().strip_prefix('/')?;
        match text.to_ascii_lowercase().as_str() {
            "" | "context" => Some(Self::Context),
            "find" => Some(Self::Find),
            "compact" => Some(Self::Compact),
            "new" => Some(Self::New),
            "chats" => Some(Self::Chats),
            "export" => Some(Self::Export),
            _ => None,
        }
    }
}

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
    id: u64,
    custom_name: String,
    pinned: bool,
    parked_quote: Option<(u32, String)>,
    // None follows the latest answer. Some(0) deliberately stays at the top.
    scroll_top: Option<i32>,
    mode: String,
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
    static ALL: RefCell<HashMap<Owner,Threads>> = RefCell::default();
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
                crate::access::required()
                    || !error
                    || !(message.contains("模型") || message.contains("密钥")),
            );
        }
    }
    fn ready(self) -> bool {
        self.current().is_some() && (self == Workspace || reader::question_scope().is_some())
    }
    fn edit_bar(self, busy: bool) {
        let bar = self.name("chat-editing", "reader-editing");
        let Some(session) = self.current() else {
            hide(bar, true);
            return;
        };
        let state = session.borrow();
        let editing = state.editing;
        let branch = state
            .history
            .active
            .filter(|&i| i + 1 < state.history.log.len());
        let expired = state.history.needs_restart(editing);
        let hint = if expired {
            "此处的上下文已失效。".to_owned()
        } else if let Some(index) = editing {
            format!("正在编辑第 {} 轮，发送将从原问题前继续。", index + 1)
        } else if let Some(index) = branch {
            format!("将从第 {} 轮继续。", index + 1)
        } else {
            hide(bar, true);
            return;
        };
        hide(bar, false);
        let label = self.name("chat-edit-label", "reader-edit-label");
        if el(label).text_content().as_deref() != Some(&hint) {
            text(label, &hint);
        }
        let restart = self.name("chat-restart", "reader-restart");
        hide(restart, !expired);
        disable(restart, busy);
        if expired {
            text(
                restart,
                if state.draft.trim().is_empty() {
                    "新建对话"
                } else {
                    "带草稿新建"
                },
            );
        }
        let cancel = self.name("chat-cancel-edit", "reader-cancel-edit");
        hide(cancel, editing.is_none() && branch.is_none());
        text(
            cancel,
            if editing.is_some() {
                "取消编辑"
            } else {
                "回到最新"
            },
        );
        disable(cancel, busy);
    }
    fn cancel_edit(self) {
        if !self.busy()
            && let Some(session) = self.current()
        {
            let mut state = session.borrow_mut();
            let editing = state.editing.take().is_some();
            if !editing {
                state.history.active = state.history.log.len().checked_sub(1);
            }
            drop(state);
            self.feedback("", false);
            self.controls();
            panel::update(self);
            if !editing {
                render::scroll(self, true);
            }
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
        let unbound = self.current().is_none();
        field.set_disabled(unbound || (self == Paper && !reader::has_pages()));
        if self == Workspace {
            disable("chat-agent-mode", busy || unbound);
            disable("resume-chat", busy || unbound);
            field.set_placeholder(if unbound {
                "请先选择工作区"
            } else {
                "输入问题…"
            });
        }
        hide(send, busy);
        hide(stop, !busy);
        disable(
            send,
            !self.ready() || busy || field.value().trim().is_empty(),
        );
        hide(self.name("welcome", "reader-start"), !empty || busy);
        switcher::controls(self);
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
        let thread = owner.map(|key| {
            ALL.with_borrow_mut(|all| {
                let list = all
                    .entry(key.clone())
                    .or_insert_with(|| Threads::new(key, title));
                list.retitle(title);
                list.current()
            })
        });
        self.activate(thread);
    }
    fn activate(self, thread: Option<Thread>) {
        switcher::dismiss(self);
        render::remember(self);
        let old = CURRENT.with_borrow_mut(|s| s[self as usize].take());
        if let Some(s) = old {
            s.borrow_mut().stop();
            if self == Paper
                && let Some(next) = &thread
                && !Rc::ptr_eq(&s, next)
            {
                let quote = next.borrow_mut().parked_quote.take();
                s.borrow_mut().parked_quote = reader::swap_quote(quote);
            }
        }
        let (draft, mode) = thread
            .as_ref()
            .map(|s| {
                let state = s.borrow();
                (state.draft.clone(), state.mode.clone())
            })
            .unwrap_or_default();
        CURRENT.with_borrow_mut(|s| s[self as usize] = thread);
        set(self.editor(), &draft);
        if self == Workspace {
            set("chat-agent-mode", &mode);
            input("resume-chat").set_checked(false);
        }
        self.feedback("", false);
        render::redraw(self);
        panel::mount(self);
        self.controls();
        render::restore(self);
    }
    fn interrupt(self, message: &str) {
        if let Some(session) = self.current() {
            session.borrow_mut().stop();
            for row in query(&format!("#{} .pending", self.list())) {
                row.remove();
            }
            self.feedback(message, false);
            self.controls();
            panel::update(self);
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
        if let Some(cmd) = Shortcut::parse(&raw) {
            set(self.editor(), "");
            self.update_draft();
            match cmd {
                Shortcut::Compact => request::manage(self, false),
                Shortcut::New => switcher::new_thread(self),
                Shortcut::Chats => switcher::open(self),
                Shortcut::Export => panel::export(self),
                Shortcut::Context | Shortcut::Find => panel::open(self, cmd == Shortcut::Find),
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
pub fn show_reader() {
    render::restore(Paper);
}
pub fn reader_busy() -> bool {
    Paper.busy()
}
pub fn retire_paper(instance: &str, id: &str) {
    ALL.with_borrow_mut(|all| {
        all.retain(|k, v| {
            if k.instance == instance && k.paper.as_deref() == Some(id) {
                v.stop();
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
                v.stop();
                false
            } else {
                true
            }
        })
    });
}
pub fn can_leave() -> bool {
    ALL.with_borrow(|all| all.values().all(Threads::can_leave))
        && value("chat-input").trim().is_empty()
}
/// Release the editors before prompting for a new login. The old operation no
/// longer owns its signal, so its eventual completion cannot steal focus.
pub(super) fn access_expired() {
    for view in [Workspace, Paper] {
        if view.busy() {
            view.interrupt(crate::access::LOCKED);
        }
    }
}
pub fn show() {
    Workspace.controls();
    panel::update(Workspace);
    render::restore(Workspace);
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
                && !key.default_prevented()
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
        on(surface.thread(), "scroll", move |_| {
            render::remember(surface);
            panel::latest(surface);
        })?;
        click(surface.name("cancel-chat", "reader-stop"), move || {
            surface.interrupt("已停止接收，问题已保留。");
            surface.focus();
        })?;
        click(
            surface.name("chat-cancel-edit", "reader-cancel-edit"),
            move || surface.cancel_edit(),
        )?;
        click(surface.name("chat-restart", "reader-restart"), move || {
            switcher::restart(surface)
        })?;
    }
    switcher::mount()?;
    on("reader-start", "click", |event| {
        if let Some(trigger) = target(&event, "button")
            && let Some(session) = Paper.current()
            && !Paper.busy()
        {
            let prompt = trigger.text_content().unwrap_or_default();
            let draft = value(Paper.editor());
            task(async move {
                if !draft.trim().is_empty()
                    && draft != prompt
                    && !crate::confirm("使用快捷问题", "要用这条问题替换当前草稿吗？").await
                {
                    return Ok(());
                }
                if Paper.owns(&session) && !Paper.busy() && value(Paper.editor()) == draft {
                    set(Paper.editor(), &prompt);
                    Paper.update_draft();
                    Paper.focus();
                }
                Ok(())
            });
        }
    })?;
    if !crate::access::required() {
        click("reader-settings", || {
            reader::close();
            nav::go("settings", "models");
        })?;
    }
    panel::listen_controls()?;
    render::listen_actions()
}
