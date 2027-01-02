//! Update the active response in place, leaving the question, selections and scroll position intact.
use super::{
    Paper, Surface, Workspace,
    history::{Context, Question, Turn},
    panel, request,
};
use crate::{api, dom::*, markdown, papers, reader};
use web_sys::{Element, HtmlElement};

pub(super) fn close_to_end(surface: Surface) -> bool {
    let list = el(surface.thread());
    list.scroll_height() - list.scroll_top() - list.client_height() < 78
}
pub(super) fn scroll(surface: Surface, follow: bool) {
    if follow {
        let list = el(surface.thread());
        list.set_scroll_top(list.scroll_height());
    }
    panel::latest(surface);
}

pub(super) fn remember(surface: Surface) {
    let list = el(surface.thread());
    if list.client_height() > 0
        && let Some(session) = surface.current()
    {
        let top = list.scroll_top();
        session.borrow_mut().scroll_top =
            (list.scroll_height() - list.client_height() - top > 2).then_some(top);
    }
}

pub(super) fn restore(surface: Surface) {
    let list = el(surface.thread());
    if list.client_height() > 0
        && let Some(session) = surface.current()
    {
        let top = session.borrow().scroll_top;
        let position = top.unwrap_or_else(|| {
            if el(surface.list()).child_element_count() == 0 {
                0
            } else {
                list.scroll_height()
            }
        });
        list.set_scroll_top(position);
        panel::latest(surface);
    }
}
pub(super) fn control(parent: &Element, key: &str, label: &str) -> HtmlElement {
    let btn = child(parent, "button", "context-action", label);
    attr(&btn, "type", "button");
    attr(&btn, "data-chat", key);
    btn
}
fn process_label(phase: &str) -> &'static str {
    match phase {
        "retrieving" => "检索文献",
        "generating" => "生成回答",
        "reviewing" => "复核证据",
        "compacting" => "压缩上下文",
        "receiving" => "接收模型响应",
        "revealing" => "显示回答",
        _ => "核对模型",
    }
}
pub(super) struct Response {
    surface: Surface,
    row: HtmlElement,
    process: HtmlElement,
    title: HtmlElement,
    phases: HtmlElement,
    answer: HtmlElement,
    pub steps: Vec<String>,
}
impl Response {
    pub fn new(surface: Surface, question: &Question) -> Self {
        let row = child(
            &el(surface.list()),
            "article",
            surface.name("chat-turn pending", "reader-turn pending"),
            "",
        );
        let question_node = child(
            &row,
            "div",
            surface.name("message user", "reader-prompt"),
            "",
        );
        child(&question_node, "p", "message-body", &question.text);
        if let Some(page) = question.page {
            child(
                &row,
                "small",
                "",
                &format!(
                    "{} · 第 {page} 页",
                    if question.quote.is_some() {
                        "选文"
                    } else {
                        "本文"
                    }
                ),
            );
        }
        let parent = child(
            &row,
            "div",
            surface.name("message assistant", "reader-response"),
            "",
        );
        let process = child(&parent, "details", "chat-process", "");
        attr(&process, "data-active", "true");
        attr(&process, "open", "");
        let title = child(&process, "summary", "", "正在核对模型…");
        let phases = child(&process, "ol", "", "");
        let answer = child(&parent, "div", "message-body chat-prose", "");
        Self {
            surface,
            row,
            process,
            title,
            phases,
            answer,
            steps: Vec::new(),
        }
    }
    fn add_step(&mut self, key: &str) {
        if self.steps.last().is_some_and(|s| s == key) {
            return;
        }
        let label = process_label(key);
        self.steps.push(key.to_owned());
        self.title.set_text_content(Some(&format!("正在{label}…")));
        child(&self.phases, "li", "", label);
    }
    pub fn event(&mut self, key: &str, value: &str) {
        let follow = close_to_end(self.surface);
        if key == "phase" {
            self.add_step(value);
            panel::live(self.surface, process_label(value));
        } else {
            self.add_step("revealing");
            if markdown::append_delta(&self.answer, value).is_err() {
                self.answer.set_text_content(Some("正在整理回答…"));
            }
        }
        scroll(self.surface, follow);
    }
    pub fn remove(&self) {
        self.row.remove();
    }
    pub fn finish(mut self, index: usize, turn: &Turn, animate: bool) {
        let follow = !animate || close_to_end(self.surface);
        class(&self.row, "pending", false);
        attr(&self.row, "data-turn", &index.to_string());
        if self.steps.is_empty() {
            for phase in &turn.phases {
                self.add_step(phase);
            }
        }
        self.process.set_hidden(self.steps.is_empty());
        let expanded = document()
            .document_element()
            .is_some_and(|e| e.has_attribute("data-expanded"));
        flag(&self.process, "open", expanded);
        attr(&self.process, "data-active", "false");
        self.title
            .set_text_content(Some(&format!("已完成 · {} 个步骤", self.steps.len())));
        if markdown::render(&self.answer, turn.answer(), animate).is_err() {
            self.answer.set_text_content(Some(turn.answer()));
        }
        let response = &turn.response;
        if let Some(sources) = response["sources"].as_array()
            && !sources.is_empty()
        {
            let list = child(&self.row, "details", "chat-references", "");
            child(
                &list,
                "summary",
                "",
                &format!("查看来源 · {}", sources.len()),
            );
            let container = child(&list, "div", "source-list", "");
            for (i, source) in sources.iter().enumerate() {
                let cited = response["citations"].as_array().is_some_and(|numbers| {
                    numbers.iter().any(|n| n.as_u64() == Some((i + 1) as u64))
                });
                papers::source(&container, source, i + 1, cited);
            }
        }
        let bar = child(&self.row, "div", "chat-tools", "");
        control(&bar, "copy", "复制回答");
        control(&bar, "retry", "重新生成");
        let menu = child(&bar, "details", "chat-extra", "");
        child(
            &menu,
            "summary",
            "context-action",
            if turn.starred { "★ 更多" } else { "更多" },
        );
        let extra = child(&menu, "div", "", "");
        control(&extra, "edit", "编辑问题");
        let star = control(
            &extra,
            "star",
            if turn.starred {
                "★ 已收藏"
            } else {
                "☆ 收藏"
            },
        );
        attr(
            &star,
            "aria-pressed",
            if turn.starred { "true" } else { "false" },
        );
        control(&extra, "branch", "从此继续");
        if turn.regenerated {
            child(&extra, "span", "context-note", "已重新生成");
        }
        let usage = turn.usage();
        if !usage.is_empty() {
            child(&extra, "small", "", &usage);
        }
        let model = field(response, "model");
        if !model.is_empty() {
            child(&bar, "small", "", model);
        }
        for info in &turn.checkpoints {
            checkpoint(&self.row, info);
        }
        if animate {
            scroll(self.surface, follow);
        }
    }
}

pub(super) fn checkpoint(parent: &Element, info: &Context) {
    let details = child(parent, "details", "context-checkpoint", "");
    let summary = child(&details, "summary", "", "");
    child(
        &summary,
        "span",
        "",
        &format!("{} · 已压缩 {} 轮", info.method(), info.compacted),
    );
    let block = child(&details, "div", "context-checkpoint-body", "");
    child(&block, "p", "", &info.summary);
    child(
        &block,
        "small",
        "",
        &format!("保留 {} 轮 · 约 {} Token", info.retained, info.used),
    );
    control(&block, "copy-summary", "复制摘要");
}

pub(super) fn redraw(surface: Surface) {
    reset(surface.list());
    if let Some(session) = surface.current() {
        let state = session.borrow();
        for (index, turn) in state.history.log.iter().enumerate() {
            Response::new(surface, &turn.question).finish(index, turn, false);
        }
    }
}

fn replay(surface: Surface, index: usize, edit: bool) {
    let Some(session) = surface.current() else {
        return;
    };
    if surface.busy() {
        return;
    }
    let Some(q) = session
        .borrow()
        .history
        .log
        .get(index)
        .map(|t| t.question.clone())
    else {
        return;
    };
    if edit {
        if let Some(page) = q.page {
            reader::clear_quote();
            if let Some(quote) = &q.quote {
                reader::restore_quote(page, quote);
            } else {
                reader::focus_page(page, "");
            }
            reader::pane("chat");
        }
        session.borrow_mut().editing = Some(index);
        set(surface.editor(), &q.text);
        surface.update_draft();
        panel::update(surface);
        surface.feedback("", false);
        surface.focus();
    } else {
        request::submit(surface, session, q, Some(index), true);
    }
}
fn action(surface: Surface, trigger: Element, index: usize) -> Ui {
    let Some(session) = surface.current() else {
        return Ok(());
    };
    let key = data(&trigger, "chat");
    if matches!(key.as_str(), "retry" | "edit") {
        let draft = value(surface.editor());
        let replaces_quote =
            key == "edit"
                && surface == Paper
                && reader::question_scope().is_some_and(|(_, page, quote)| {
                    quote.is_some()
                        && session.borrow().history.log.get(index).is_some_and(|t| {
                            t.question.page != Some(page) || t.question.quote != quote
                        })
                });
        if key == "edit" && (!draft.trim().is_empty() || replaces_quote) {
            task(async move {
                let message = if replaces_quote {
                    "将恢复原问题并替换当前选文和输入内容。继续吗？"
                } else {
                    "替换当前输入框中的草稿？"
                };
                if crate::confirm("编辑问题", message).await
                    && surface.owns(&session)
                    && value(surface.editor()) == draft
                {
                    replay(surface, index, true);
                }
                Ok(())
            });
        } else {
            replay(surface, index, key == "edit");
        }
        return Ok(());
    }
    if key == "copy-summary" {
        if let Some(content) = trigger
            .closest(".context-checkpoint-body")?
            .and_then(|b| b.query_selector("p").ok().flatten())
            .and_then(|e| e.text_content())
        {
            markdown::copy_text(&trigger, content)?;
        }
        return Ok(());
    }
    let mut state = session.borrow_mut();
    let Some(turn) = state.history.log.get_mut(index) else {
        return Ok(());
    };
    match key.as_str() {
        "copy" => {
            let content = turn.answer().to_owned();
            drop(state);
            markdown::copy_text(&trigger, content)?;
        }
        "star" => {
            turn.starred = !turn.starred;
            attr(
                &trigger,
                "aria-pressed",
                if turn.starred { "true" } else { "false" },
            );
            trigger.set_text_content(Some(if turn.starred {
                "★ 已收藏"
            } else {
                "☆ 收藏"
            }));
            if let Some(summary) = trigger
                .closest(".chat-extra")?
                .and_then(|d| d.query_selector("summary").ok().flatten())
            {
                summary.set_text_content(Some(if turn.starred { "★ 更多" } else { "更多" }));
            }
            drop(state);
            panel::update(surface);
        }
        "branch" if state.active.is_none() => {
            state.history.active = Some(index);
            state.editing = None;
            drop(state);
            surface.controls();
            surface.feedback("", false);
            panel::update(surface);
            surface.focus();
        }
        _ => {}
    }
    Ok(())
}
pub(super) fn listen_actions() -> Ui {
    for view in [Workspace, Paper] {
        on(view.list(), "click", move |ev| {
            let Some(trigger) = target(&ev, "[data-chat]") else {
                return;
            };
            let Some(row) = target(&ev, "[data-turn]") else {
                return;
            };
            let Ok(index) = data(&row, "turn").parse() else {
                return;
            };
            if let Err(err) = action(view, trigger, index) {
                warn(&api::reason(&err));
            }
        })?;
    }
    Ok(())
}
