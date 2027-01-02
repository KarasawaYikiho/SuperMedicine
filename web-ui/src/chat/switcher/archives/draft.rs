//! A saved page number does not identify a paper. Ask about the destination
//! that is open now, then verify it again before allocating a conversation.
use super::{DETAIL, Dialog, OPEN, Request, Thread, editing, status};
use crate::{
    access,
    chat::{Paper, Shortcut, Surface, Threads, Workspace, switcher::in_owner, threads},
    dom::*,
    markdown, reader,
};
use serde_json::Value;
use web_sys::Event;

const UNAVAILABLE: &str = "无法核实存档或当前范围。未新建对话，仍可复制问题。";

fn draft_error(view: Surface, question: &str) -> Option<&'static str> {
    // Archives can originate outside this composer. Never turn an imported
    // question into a shortcut the next time the user presses Enter.
    if Shortcut::parse(question).is_some() {
        return Some("问题与快捷命令同名，请复制后补充提问内容。");
    }
    if (view == Paper && question.encode_utf16().count() > 2000)
        || (view == Workspace && question.chars().count() > 4000)
    {
        return Some("问题超过当前输入框的长度限制，请复制问题后自行精简。");
    }
    None
}

#[derive(PartialEq)]
enum Scope {
    Workspace,
    Paper {
        id: String,
        title: String,
        imported: String,
        page: u32,
    },
}

impl Scope {
    fn current(view: Surface, thread: &Thread) -> Option<Self> {
        let state = thread.borrow();
        let owner = &state.owner;
        match (view, &owner.paper) {
            (Workspace, None) => Some(Self::Workspace),
            (Paper, Some(id)) => Some(Self::Paper {
                id: id.clone(),
                title: state.title.clone(),
                imported: owner.imported.clone(),
                page: reader::draft_page(id, &owner.imported)?,
            }),
            _ => None,
        }
    }

    fn matches_paper(&self, data: &Value) -> bool {
        let Self::Paper {
            id,
            title,
            imported,
            page,
        } = self
        else {
            return false;
        };
        data["id"] == *id
            && data["imported_at"] == *imported
            && data["title"].as_str().is_some_and(|s| {
                (if s.trim().is_empty() {
                    "未命名论文"
                } else {
                    s
                }) == title
            })
            && data["pages"]
                .as_u64()
                .is_some_and(|n| n >= u64::from(*page))
    }
}

pub(super) fn handle(event: Event) {
    let Some(trigger) = target(&event, "button[data-question]") else {
        return;
    };
    let Ok(index) = data(&trigger, "question").parse::<usize>() else {
        return;
    };
    let selected = DETAIL.with_borrow(|detail| {
        let detail = detail.as_ref()?;
        let turn = detail.doc.turns.get(index)?;
        Some((
            detail.revision,
            detail.doc.summary.id.clone(),
            turn.question.clone(),
        ))
    });
    let Some((revision, id, question)) = selected else {
        return;
    };
    if access::revision() != revision || access::signing_out() {
        status("登录已更换，请重新打开存档。", true);
        return;
    }
    match data(&trigger, "action").as_str() {
        "copy-question" => {
            if markdown::copy_text(&trigger, question).is_err() {
                status("请选中问题后手动复制。", true);
            }
        }
        "draft-question" => {
            let Some(view) = OPEN.get() else { return };
            if let Some(message) = draft_error(view, &question) {
                status(message, true);
                return;
            }
            let Some(previous) = view.current() else {
                return;
            };
            let (Some(request), Some(scope)) = (Request::begin(), Scope::current(view, &previous))
            else {
                status(UNAVAILABLE, true);
                return;
            };
            let draft = Draft {
                request,
                revision,
                view,
                previous,
                scope,
                id,
            };
            task(async move {
                draft.open(index, question).await;
                Ok(())
            });
        }
        _ => {}
    }
}

struct Draft {
    request: Request,
    revision: u64,
    view: Surface,
    previous: Thread,
    scope: Scope,
    id: String,
}

impl Draft {
    fn current(&self) -> bool {
        self.request.current()
            && access::revision() == self.revision
            && !access::signing_out()
            && OPEN.get() == Some(self.view)
            && self.view.owns(&self.previous)
            && !self.view.busy()
            && Scope::current(self.view, &self.previous).as_ref() == Some(&self.scope)
            && DETAIL.with_borrow(|d| d.as_ref().is_some_and(|d| d.doc.summary.id == self.id))
    }

    async fn verify(&self) -> bool {
        // Both lookups require the same workspace instance header. Compare
        // the complete public snapshot, not text scraped from the page.
        let project = &self.request.project;
        let route = format!("chat-archives/{}", self.id);
        let Ok(saved) = project.request("GET", &route, None).await else {
            return false;
        };
        if !self.current()
            || !DETAIL.with_borrow(|d| {
                d.as_ref()
                    .is_some_and(|d| serde_json::to_value(&d.doc).is_ok_and(|v| v == saved))
            })
        {
            return false;
        }
        match &self.scope {
            Scope::Workspace => true,
            Scope::Paper { id, .. } => project
                .request("GET", &format!("papers/{}", encode(id)), None)
                .await
                .is_ok_and(|data| self.scope.matches_paper(&data)),
        }
    }

    async fn open(self, index: usize, question: String) {
        if !self.current() {
            return;
        }
        let prompt = Dialog::new(self.view.name(
            "将问题复制到当前工作区的新对话？",
            "将问题复制到当前论文的新对话？",
        ));
        prompt.line("当前工作区", &self.request.project.display_name);
        if let Scope::Paper { title, page, .. } = &self.scope {
            prompt.line("当前论文", &format!("{title} · 第 {page} 页"));
        }
        prompt.line(&format!("第 {} 轮问题", index + 1), &question);
        child(
            &prompt.body,
            "p",
            "",
            "仅复制问题，不会自动发送或带入回答、上下文和选文。原对话和草稿会保留。",
        );
        if !prompt.show("新建草稿", false).await || !self.current() {
            return;
        }
        status("正在核对存档和当前范围…", false);
        editing(true);
        let verified = self.verify().await;
        if !self.request.current() {
            return;
        }
        editing(false);
        if !verified || !self.current() {
            status(UNAVAILABLE, true);
            return;
        }
        let Some(next) = in_owner(self.view, Threads::create).flatten() else {
            status(
                &format!(
                    "已达 {} 个对话，请先删除一个。仍可复制问题。",
                    threads::LIMIT
                ),
                true,
            );
            return;
        };
        next.borrow_mut().draft = question;
        self.view.activate(Some(next));
        self.view.feedback("已复制问题，尚未发送。", false);
        self.view.focus();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_complete_shortcuts_are_reserved_and_each_composer_keeps_its_limit() {
        for view in [Paper, Workspace] {
            for question in [
                "/", "/context", "/find", "/compact", " /NEW\n", "/chats", "/Export",
            ] {
                assert!(draft_error(view, question).unwrap().contains("快捷命令"));
            }
            for question in [
                "/export 如何使用？",
                "/newer",
                "Interpret /compact",
                "分子/分母",
            ] {
                assert!(draft_error(view, question).is_none());
            }
        }
        assert!(draft_error(Paper, &"📝".repeat(1000)).is_none());
        assert!(draft_error(Paper, &"📝".repeat(1001)).is_some());
        assert!(draft_error(Workspace, &"📝".repeat(4000)).is_none());
        assert!(draft_error(Workspace, &"📝".repeat(4001)).is_some());
    }

    #[test]
    fn title_and_page_alone_do_not_identify_the_target_paper() {
        let scope = Scope::Paper {
            id: "one".into(),
            title: "同名".into(),
            imported: "v1".into(),
            page: 3,
        };
        let paper = json!({"id":"one","title":"同名","imported_at":"v1","pages":3});
        assert!(scope.matches_paper(&paper));
        for (key, value) in [
            ("id", json!("two")),
            ("title", json!("更名")),
            ("imported_at", json!("v2")),
            ("imported_at", Value::Null),
            ("pages", json!(2)),
        ] {
            let mut stale = paper.clone();
            stale[key] = value;
            assert!(!scope.matches_paper(&stale));
        }
    }
}
