//! A session copies a form. Editing or archiving it never replaces the user's
//! open record, or mutates the draft that belongs to another workspace.
mod review;

use super::{Editor, model::Workspace};
use crate::{
    api,
    dialog::Dialog,
    dom::{Ui, attr, child, data, target},
};
use serde_json::{Value, json};
use std::{cell::Cell, rc::Rc};
use wasm_bindgen::JsValue;
use wasm_bindgen_futures::spawn_local;

#[derive(Default)]
pub(super) struct Panel {
    epoch: Cell<u64>,
    offset: Cell<u32>,
    busy: Cell<bool>,
}
pub(super) struct Selection {
    epoch: u64,
    owner: Workspace,
    ws: String,
    action: String,
    id: String,
    revision: i64,
}

fn phase(v: &Value) -> &'static str {
    match v.as_str() {
        Some("draft") => "草稿",
        Some("review") => "待复核",
        Some("archived") => "已归档",
        _ => "未知状态",
    }
}
fn value<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}
fn actions(v: &Value) -> &'static [(&'static str, &'static str)] {
    match v.as_str() {
        Some("draft") => &[("draft", "编辑与关联文献"), ("review", "送审")],
        Some("review") => &[("return", "退回"), ("archive", "复核归档")],
        _ => &[],
    }
}

impl Editor {
    pub(super) fn session_controls(self: &Rc<Self>) -> Ui {
        self.on("sessions", "toggle", |e, _| {
            if e.el("sessions").has_attribute("open") {
                e.study_action("list".into(), String::new(), 0)
            }
        })?;
        self.on("sessions", "click", |e, event| {
            let Some(node) = target(&event, "button[data-study]") else {
                return;
            };
            e.study_action(
                data(&node, "study"),
                data(&node, "session"),
                data(&node, "version").parse().unwrap_or(0),
            );
        })
    }
    pub(super) fn reset_sessions(self: &Rc<Self>) {
        self.sessions.epoch.set(self.sessions.epoch.get() + 1);
        self.sessions.offset.set(0);
        self.sessions.busy.set(false);
        self.text("session-list", "");
        self.el("session-next").set_hidden(true);
        self.el("session-prev").set_hidden(true);
        let bound = self.state.borrow().workspace.is_some();
        self.disable("session-controls", !bound);
        self.text("session-status", if bound { "" } else { "请选择工作区。" });
        if bound && self.el("sessions").has_attribute("open") {
            self.study_action("list".into(), String::new(), 0)
        }
    }
    fn study_action(self: &Rc<Self>, action: String, id: String, revision: i64) {
        let owner = self.state.borrow().workspace.clone();
        let Some((ws, _)) = owner.clone() else { return };
        if owner != crate::workspace() || self.sessions.busy.replace(true) {
            return;
        }
        self.disable("session-controls", true);
        self.text("session-status", "处理中…");
        let epoch = self.sessions.epoch.get() + 1;
        self.sessions.epoch.set(epoch);
        let request = Selection {
            epoch,
            owner,
            ws,
            action,
            id,
            revision,
        };
        let editor = self.clone();
        spawn_local(async move {
            let result = editor.study_request(&request).await;
            if !editor.current_session(&request) {
                return;
            }
            editor.sessions.busy.set(false);
            editor.disable("session-controls", false);
            match result {
                Err(e) => editor.text("session-status", &api::reason(&e)),
                Ok(()) => editor.text("session-status", ""),
            }
        })
    }
    fn current_session(&self, s: &Selection) -> bool {
        self.sessions.epoch.get() == s.epoch
            && self.state.borrow().workspace == s.owner
            && crate::workspace() == s.owner
    }
    async fn send_session(
        &self,
        s: &Selection,
        url: &str,
        body: Option<Value>,
    ) -> Result<Value, JsValue> {
        if !self.current_session(s) {
            return Err("工作区已变更。".into());
        }
        let result = api::request(
            if body.is_some() { "POST" } else { "GET" },
            url,
            body.as_ref(),
        )
        .await?;
        if !self.current_session(s) {
            return Err("工作区已变更。".into());
        }
        Ok(result)
    }
    async fn study_request(self: &Rc<Self>, s: &Selection) -> Ui {
        let url = format!("/api/v1/experiments?workspace_id={}", s.ws);
        let mut offset = self.sessions.offset.get();
        match s.action.as_str() {
            "prev" => offset = offset.saturating_sub(40),
            "next" => offset = offset.saturating_add(40),
            "list" => (),
            "start" | "config" | "use" => {
                let Some((path, request)) = self.start_dialog(s, &url).await? else {
                    return Ok(());
                };
                self.send_session(s, &path, Some(request)).await?;
                offset = 0;
                crate::notify(if s.action == "config" {
                    "已保存表单配置"
                } else {
                    "已创建独立会话草稿"
                });
            }
            "show" | "export" | "history" | "draft" | "review" | "return" | "archive" => {
                if !self.review_session(s, &url).await? {
                    return Ok(());
                }
                if s.action == "archive" && self.state.borrow().saved {
                    self.browse(false)
                }
                offset = 0;
            }
            _ => return Ok(()),
        }
        let page = self
            .send_session(s, &format!("{url}&offset={offset}"), None)
            .await?;
        self.sessions.offset.set(offset);
        self.draw_sessions(&page, offset)
    }
    async fn start_dialog(
        &self,
        s: &Selection,
        url: &str,
    ) -> Result<Option<(String, Value)>, JsValue> {
        let template = self.state.borrow().current().data.template.clone();
        let name = self
            .catalog
            .template(&template)
            .ok_or("请重新选择模板。")?
            .name
            .as_str();
        if s.action == "config" {
            let dlg = Dialog::new("保存命名表单");
            dlg.line("所用模板", name);
            let id = dlg.field(
                "配置编号 · 字母、数字、短横线或下划线，首位须为字母或数字",
                "",
                1,
            );
            let title = dlg.field("配置名称", name, 1);
            if !dlg.show("保存配置", false).await {
                return Ok(None);
            }
            return Ok(Some((
                format!("/api/v1/experiments/configs?workspace_id={}", s.ws),
                json!({"config":{"id":id.value().trim(),"title":title.value().trim(),"template":template}}),
            )));
        }
        let dlg = Dialog::new("新建会话草稿");
        let request = if s.action == "use" {
            let path = format!(
                "/api/v1/experiments/context?workspace_id={}&protocol={}",
                s.ws, s.id
            );
            let config = self.send_session(s, &path, None).await?;
            if config["version"] != s.revision {
                return Err("配置已变化，请刷新后重试。".into());
            }
            dlg.line("命名表单", value(&config, "title"));
            dlg.line("模板", value(&config, "template"));
            json!({"protocol":s.id,"config_version":s.revision})
        } else {
            let Some(doc) = self.document_value() else {
                return Ok(None);
            };
            let state = self.state.borrow();
            let d = state.current();
            if d.writing.is_some() {
                return Err("请等待当前记录保存完成。".into());
            }
            dlg.line("记录标题", &doc.title);
            dlg.line("模板", name);
            if let Some(prior) = d.prior.as_ref().filter(|_| !d.dirty) {
                dlg.line("来源", &format!("已保存记录 · 修订 {}", prior.revision));
                json!({"protocol":template,"record_id":prior.id,"record_revision":prior.revision})
            } else {
                dlg.line("来源", "当前表单的副本，不会覆盖原记录。");
                json!({"protocol":template,"data":doc})
            }
        };
        Ok(dlg
            .show("创建草稿", false)
            .await
            .then(|| (url.into(), request)))
    }
    fn draw_sessions(&self, page: &Value, offset: u32) -> Ui {
        let rows = page["sessions"].as_array().ok_or("会话列表读取失败。")?;
        let configs = page["configs"].as_array().ok_or("配置列表读取失败。")?;
        let list = self.el("session-list");
        list.set_text_content(None);
        if rows.is_empty() && configs.is_empty() {
            child(
                &list,
                "p",
                "text-muted",
                "暂无会话，可用下方的表单创建第一份草稿。",
            );
        }
        for item in rows.iter().chain(configs) {
            let row = child(&list, "div", "record-heading", "");
            let label = child(&row, "div", "record-entry", value(item, "title"));
            let session = item["session_file"].is_string();
            let (key, version, detail) = if session {
                (
                    value(item, "session_file"),
                    &item["revision"],
                    format!(
                        "{} · 修订 {} · {}",
                        phase(&item["phase"]),
                        item["revision"],
                        value(item, "updated_at")
                    ),
                )
            } else {
                (
                    value(item, "id"),
                    &item["version"],
                    format!("命名表单 · {} · v{}", value(item, "id"), item["version"]),
                )
            };
            child(&label, "small", "", &detail);
            let button = |action: &str, text: &str| {
                let b = child(&row, "button", "btn btn-sm", text);
                attr(&b, "type", "button");
                attr(&b, "data-study", action);
                attr(&b, "data-session", key);
                attr(&b, "data-version", &version.to_string());
            };
            if session {
                button("show", "查看");
                for (action, name) in actions(&item["phase"]) {
                    button(action, name)
                }
                if version.as_i64().unwrap_or_default() > 1 {
                    button("history", "历史版本")
                }
                button("export", "导出");
            } else {
                button("use", "用此配置创建")
            }
        }
        self.el("session-next").set_hidden(page["more"] != true);
        self.el("session-prev").set_hidden(offset == 0);
        Ok(())
    }
}

#[test]
fn session_rows_offer_only_the_current_review_actions() {
    assert_eq!(actions(&json!("draft"))[1].0, "review");
    assert_eq!(actions(&json!("review"))[1].0, "archive");
    assert!(actions(&json!("archived")).is_empty());
    assert!(actions(&Value::Null).is_empty());
}
