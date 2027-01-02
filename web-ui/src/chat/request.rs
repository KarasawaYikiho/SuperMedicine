//! Each operation owns a browser abort signal. Only the still-active operation
//! can update the conversation, even after switching away and back.
use super::{Paper, Surface, Thread, Workspace, history::Question, panel, render, switcher};
use crate::{api, dialog::Dialog, dom::*, reader};
use serde_json::{Value, json};
use wasm_bindgen::JsValue;
use web_sys::{AbortController, AbortSignal};

struct Operation {
    view: Surface,
    session: Thread,
    signal: AbortSignal,
    mode: String,
    resume: bool,
}
impl Operation {
    fn begin(view: Surface, session: Thread) -> Result<Self, JsValue> {
        if !view.owns(&session) || view.busy() {
            return Err("已有请求正在处理。".into());
        }
        let controller = AbortController::new()?;
        let signal = controller.signal();
        // Bind these options before the first model lookup or consent dialog.
        let mode = session.borrow().mode.clone();
        let resume = view == Workspace && input("resume-chat").checked();
        session.borrow_mut().active = Some(controller);
        view.feedback("", false);
        view.controls();
        panel::update(view);
        Ok(Self {
            view,
            session,
            signal,
            mode,
            resume,
        })
    }
    fn current(&self) -> bool {
        !self.signal.aborted()
            && self.view.owns(&self.session)
            && self
                .session
                .borrow()
                .active
                .as_ref()
                .is_some_and(|job| job.signal() == self.signal)
    }
    fn note_expiration(&self, error: &JsValue, parent: Option<&str>) {
        if self.current()
            && api::Problem::ContextExpired.matches(error)
            && let Some(parent) = parent
        {
            self.session
                .borrow_mut()
                .history
                .expired
                .insert(parent.to_owned());
        }
    }
    fn finish(&self, result: Ui) {
        if !self.current() {
            return;
        }
        self.session.borrow_mut().active = None;
        self.view.controls();
        panel::update(self.view);
        if let Err(e) = result {
            let state = self.session.borrow();
            if !api::Problem::ContextExpired.matches(&e)
                || !state.history.needs_restart(state.editing)
            {
                self.view.feedback(&api::reason(&e), true);
            }
        }
        self.view.focus();
    }
    async fn grant(&self, compact: bool) -> Result<Option<Value>, JsValue> {
        let status = api::controlled("GET", "/api/v1/status", None, Some(&self.signal)).await?;
        let model = &status["model"];
        if !self.current() {
            return Ok(None);
        }
        if crate::access::required() && (model["key_locked"] == true || model["configured"] != true)
        {
            return Err("模型暂不可用，请在服务器上检查模型设置。".into());
        }
        if model["key_locked"] == true {
            return Err("当前密钥不可用，请在模型设置中重新输入或清除。".into());
        }
        if model["configured"] != true {
            return Err("请先在设置中配置模型。".into());
        }
        let revision = model["revision"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("请重新核对模型配置。")?;
        let local_trim = compact
            && self
                .session
                .borrow()
                .history
                .current()
                .is_some_and(|t| t.after.retained == 0);
        let remote = !local_trim && model["remote"].as_bool().ok_or("无法确认模型服务地址。")?;
        if remote {
            let dialog = Dialog::new(if compact {
                "压缩对话上下文"
            } else {
                "使用远程模型"
            });
            dialog.line(
                "模型",
                &format!("{} · {}", field(model, "provider"), field(model, "model")),
            );
            dialog.line("服务地址", field(model, "base_url"));
            {
                let state = self.session.borrow();
                let content = if compact {
                    "较早的问答及已有摘要"
                } else if self.view == Paper {
                    "问题、本文片段、选文及对话上下文"
                } else {
                    "问题、相关文献片段及对话上下文"
                };
                dialog.line(&format!("将发送「{}」中的内容", state.title), content);
                if compact {
                    dialog.line("费用", "本次摘要可能产生费用。");
                } else if state.history.auto {
                    dialog.line(
                        "自动压缩",
                        "达到历史预算的 80% 时会额外调用该模型生成摘要，可能产生费用。",
                    );
                }
            }
            if !dialog.show("同意并发送", true).await || !self.current() {
                return Ok(None);
            }
        }
        let mut grant = json!({"allow_remote":remote,"expected_revision":revision,"request_id":window().crypto()?.random_uuid()});
        if self.view == Workspace && !self.mode.is_empty() {
            grant["agent_mode"] = json!(self.mode);
        }
        Ok(Some(grant))
    }
    async fn ask(
        &self,
        question: Question,
        replay: Option<usize>,
        regenerated: bool,
        display: &mut Option<render::Response>,
    ) -> Ui {
        let Some(mut body) = self.grant(false).await? else {
            return Ok(());
        };
        let (start, path) = {
            let session = self.session.borrow();
            let start = session.history.start(replay);
            body["conversation"] = session.history.payload(start.cursor());
            body["message"] = json!(question.text);
            let owner = &session.owner;
            let path = if let Some(paper) = &owner.paper {
                body["conversation"]["imported_at"] = json!(owner.imported);
                body["page"] = json!(question.page);
                body["selection"] = json!(question.quote);
                format!("/api/v1/workspaces/{}/papers/{paper}/ask", owner.ws)
            } else {
                body["workspace_id"] = json!(owner.ws);
                body["resume"] = json!(self.resume);
                "/api/v1/chat".to_owned()
            };
            (start, path)
        };
        if !self.current() {
            return Ok(());
        }
        let row = display.insert(render::Response::new(self.view, &question));
        render::scroll(self.view, true);
        let result = api::stream(&path, &body, &self.signal, |kind, value| {
            if self.current() {
                row.event(kind, value);
            }
        })
        .await
        .inspect_err(|e| self.note_expiration(e, start.cursor()))?;
        if !self.current() {
            return Ok(());
        }
        let steps = row.steps.clone();
        {
            let quoted = regenerated
                && self.view == Paper
                && reader::question_scope().is_some_and(|(_, _, quote)| quote.is_some());
            let mut s = self.session.borrow_mut();
            // Regeneration appends a new answer. An existing draft still
            // belongs to the branch it was written against, even if expired.
            let keep_parent =
                regenerated && (quoted || s.editing.is_some() || !s.draft.trim().is_empty());
            let parent = s.history.active;
            s.history
                .record(question, start, result, steps, regenerated)?;
            if keep_parent {
                s.history.active = parent;
            }
            if !regenerated {
                s.draft.clear();
                s.editing = None;
            }
        }
        let row = display.take().expect("response created");
        {
            let state = self.session.borrow();
            if let Some(turn) = state.history.log.last() {
                row.finish(state.history.log.len() - 1, turn, true);
            }
        }
        if !regenerated {
            set(self.view.editor(), "");
            if self.view == Paper {
                reader::clear_quote();
            }
        }
        if self.view == Workspace {
            input("resume-chat").set_checked(false);
        }
        self.view.feedback("", false);
        Ok(())
    }
    async fn revoke(&self, target: &Thread) -> Ui {
        let body = {
            let s = target.borrow();
            if s.owner != self.session.borrow().owner {
                return Err("当前工作区或论文已更换。".into());
            }
            if s.history.cursors.is_empty() || !self.current() {
                return Ok(());
            }
            json!({"workspace_id":s.owner.ws,"paper_id":s.owner.paper,"cursors":s.history.cursors})
        };
        api::controlled(
            "POST",
            "/api/v1/chat/context/clear",
            Some(&body),
            Some(&self.signal),
        )
        .await?;
        Ok(())
    }
    async fn clear(&self) -> Ui {
        self.revoke(&self.session).await?;
        if !self.current() {
            return Ok(());
        }
        {
            let mut s = self.session.borrow_mut();
            s.history.clear();
            s.editing = None;
            s.scroll_top = None;
        }
        if self.view == Paper {
            reader::clear_quote();
        } else {
            input("resume-chat").set_checked(false);
        }
        render::redraw(self.view);
        Ok(())
    }
    async fn compact(&self) -> Ui {
        let Some(mut body) = self.grant(true).await? else {
            return Ok(());
        };
        let index = {
            let s = self.session.borrow();
            let info = s.history.current().ok_or("暂无可压缩的问答。")?;
            body["workspace_id"] = json!(s.owner.ws);
            body["paper_id"] = json!(s.owner.paper);
            body["conversation"] = s.history.payload(Some(&info.after.cursor));
            body["action"] = json!("compact");
            s.history.active.ok_or("暂无可压缩的问答。")?
        };
        let result = api::controlled(
            "POST",
            "/api/v1/chat/context",
            Some(&body),
            Some(&self.signal),
        )
        .await
        .inspect_err(|e| self.note_expiration(e, body["conversation"]["cursor"].as_str()))?;
        if !self.current() {
            return Ok(());
        }
        self.session.borrow_mut().history.compact(&result)?;
        if let Some(row) = el(self.view.list()).query_selector(&format!("[data-turn='{index}']"))? {
            let s = self.session.borrow();
            render::checkpoint(&row, &s.history.log[index].after);
        }
        render::scroll(self.view, true);
        Ok(())
    }
}
pub(super) fn submit(
    view: Surface,
    session: Thread,
    question: Question,
    replay: Option<usize>,
    regenerated: bool,
) {
    let op = match Operation::begin(view, session) {
        Ok(op) => op,
        Err(error) => {
            view.feedback(&api::reason(&error), true);
            return;
        }
    };
    panel::live(view, "核对模型");
    task(async move {
        let mut pending = None;
        let result = op.ask(question, replay, regenerated, &mut pending).await;
        if let Some(row) = pending {
            row.remove();
        }
        op.finish(result);
        Ok(())
    });
}

pub(super) fn delete(view: Surface, target: Thread) {
    let Some(current) = view.current() else {
        return;
    };
    if view.busy() {
        return;
    }
    let message = format!(
        "删除「{}」的问答、草稿和上下文？已保存的历史摘要会保留。",
        target.borrow().name()
    );
    task(async move {
        if !crate::confirm("删除对话", &message).await || !view.owns(&current) {
            return Ok(());
        }
        switcher::dismiss(view);
        let op = Operation::begin(view, current)?;
        panel::live(view, "正在删除");
        let result = op.revoke(&target).await;
        let removed = result.is_ok() && op.current();
        op.finish(result);
        if removed {
            switcher::removed(view, &target);
        }
        Ok(())
    });
}

pub(super) fn manage(view: Surface, clear: bool) {
    let Some(session) = view.current() else {
        return;
    };
    if view.busy() {
        return;
    }
    if !clear && session.borrow().editing.is_some() {
        view.feedback(
            "请先退出编辑再手动压缩。编辑时可增加预算或开启自动压缩。",
            false,
        );
        return;
    }
    if !clear && !session.borrow().history.can_compact() {
        view.feedback("暂无可压缩的问答。", false);
        return;
    }
    panel::close(view, false);
    task(async move {
        if clear
            && !crate::confirm(
                "清空当前对话",
                "清除这条对话的问答和上下文？其他对话、已保存的历史摘要与草稿会保留。",
            )
            .await
        {
            return Ok(());
        }
        let op = Operation::begin(view, session)?;
        panel::live(view, if clear { "清除中" } else { "正在压缩" });
        let result = if clear {
            op.clear().await
        } else {
            op.compact().await
        };
        op.finish(result);
        Ok(())
    });
}
