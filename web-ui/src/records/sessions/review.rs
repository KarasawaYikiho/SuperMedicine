use super::{Dialog, Editor, Selection, Value, attr, child, json, phase, value};
use crate::records::model::Document;
use std::collections::BTreeMap;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::HtmlInputElement;

fn revision(input: &str, latest: i64) -> Option<i64> {
    input
        .trim()
        .parse()
        .ok()
        .filter(|r| (1..=latest).contains(r))
}
fn detail(dlg: &Dialog, entry: &Value) {
    dlg.line("会话", value(entry, "session_file"));
    dlg.line(
        "修订",
        &format!(
            "{} · {} · {}",
            entry["revision"],
            phase(&entry["phase"]),
            value(entry, "updated_at")
        ),
    );
    dlg.line(
        "配置",
        &format!(
            "{} · v{}",
            value(&entry["config"], "id"),
            entry["config"]["version"]
        ),
    );
    dlg.line("记录标题", value(&entry["data"], "title"));
    if let Some(id) = entry["origin"]["id"].as_str() {
        dlg.line(
            "原记录",
            &format!("{id} · 修订 {}", entry["origin"]["revision"]),
        );
    }
    if let Some(items) = entry["papers"].as_array() {
        for paper in items {
            dlg.line("关联文献", value(paper, "title"))
        }
    }
    dlg.line("归档记录", value(entry, "archive_id"));
}

impl Editor {
    async fn changes_dialog(
        &self,
        s: &Selection,
        entry: &Value,
        doc: Document,
    ) -> Result<Option<Value>, JsValue> {
        let dlg = Dialog::new("编辑会话草稿");
        let source = format!("/api/v1/workspaces/{}/papers", s.ws);
        let works = self.send_session(s, &source, None).await?;
        let papers = works.as_array().ok_or("文献列表读取失败。")?;
        let links = entry["papers"].as_array().ok_or("关联文献读取失败。")?;
        let title = dlg.field("记录标题", &doc.title, 1);
        title.set_max_length(160);
        let mut fields = Vec::new();
        let mut add = |id: &str, label: &str, limit: usize| {
            let field = dlg.field(
                label,
                doc.fields.get(id).map(String::as_str).unwrap_or(""),
                if id == "results" { 4 } else { 1 },
            );
            field.set_max_length(limit as i32);
            fields.push((id.to_owned(), field));
        };
        for f in &self.catalog.fields {
            if !matches!(f.id.as_str(), "reviewer" | "review") {
                add(&f.id, &f.label, f.limit)
            }
        }
        let spec = self
            .catalog
            .template(&doc.template)
            .ok_or("模板已变更，请刷新。")?;
        for (index, label) in spec.fields.iter().enumerate() {
            add(&format!("detail{}", index + 1), label, 512)
        }
        let mut choices = Vec::new();
        dlg.line(
            "关联文献",
            "可选，最多 20 篇。保存草稿会按当前文献库更新关联，已删除的文献将解除关联。",
        );
        let area = child(&dlg.body, "div", "record-papers", "");
        for paper in papers {
            let id = value(paper, "id");
            let row = child(&area, "label", "", "");
            let check = child(&row, "input", "", "").unchecked_into::<HtmlInputElement>();
            attr(&check, "type", "checkbox");
            check.set_checked(links.iter().any(|p| value(p, "id") == id));
            child(&row, "span", "", value(paper, "title"));
            choices.push((id, check));
        }
        if papers.is_empty() {
            child(&area, "p", "text-muted", "当前工作区还没有文献。");
        }
        if !dlg.show("保存草稿", false).await {
            return Ok(None);
        }
        let ids = choices
            .iter()
            .filter(|(_, c)| c.checked())
            .map(|(id, _)| *id)
            .collect::<Vec<_>>();
        if ids.len() > 20 {
            return Err("每份会话最多关联 20 篇文献。".into());
        }
        let data = Document {
            title: title.value().trim().into(),
            fields: fields
                .into_iter()
                .map(|(id, f)| (id, f.value()))
                .collect::<BTreeMap<_, _>>(),
            ..doc
        };
        if !self.catalog.valid(&data) {
            return Err("草稿未保存，请核对标题、日期和字段长度。".into());
        }
        Ok(Some(
            json!({"title":data.title,"fields":data.fields,"paper_ids":ids}),
        ))
    }

    async fn decision(
        &self,
        action: &str,
        entry: &Value,
        doc: &Document,
    ) -> Result<Option<Value>, JsValue> {
        let (heading, confirm) = match action {
            "review" => ("送交复核", "确认送审"),
            "return" => ("退回草稿", "确认退回"),
            "archive" => ("复核归档", "归档并生成记录"),
            "history" => ("历史版本", "导出此版本"),
            _ => ("会话详情", ""),
        };
        let dlg = Dialog::new(heading);
        detail(&dlg, entry);
        for f in &self.catalog.fields {
            if let Some(text) = doc.fields.get(&f.id) {
                dlg.line(&f.label, text)
            }
        }
        if let Some(t) = self.catalog.template(&doc.template) {
            for (i, label) in t.fields.iter().enumerate() {
                if let Some(text) = doc.fields.get(&format!("detail{}", i + 1)) {
                    dlg.line(label, text)
                }
            }
        }
        if matches!(action, "archive" | "return") {
            if action == "archive" {
                dlg.line("归档后", "会话只读，另存一份记录到工作区。")
            }
            let reviewer = dlg.field("复核人", "", 1);
            let review = dlg.field("复核意见", "", 3);
            reviewer.set_max_length(120);
            review.set_max_length(2000);
            if !dlg.show(confirm, false).await {
                return Ok(None);
            }
            if reviewer.value().trim().is_empty() || review.value().trim().is_empty() {
                return Err("未提交，请填写复核人和复核意见。".into());
            }
            return Ok(Some(
                json!({"reviewer":reviewer.value(),"review":review.value()}),
            ));
        }
        if !dlg.show(confirm, false).await {
            return Ok(None);
        }
        Ok(Some(json!({})))
    }

    pub(super) async fn review_session(&self, s: &Selection, url: &str) -> Result<bool, JsValue> {
        let history = s.action == "history";
        let rev = if history {
            let dlg = Dialog::new("回看历史版本");
            let input = dlg.field(
                &format!("修订号 · 1 至 {}", s.revision),
                &(s.revision - 1).to_string(),
                1,
            );
            if !dlg.show("查看版本", false).await {
                return Ok(false);
            }
            revision(&input.value(), s.revision).ok_or("请输入有效的修订号。")?
        } else {
            s.revision
        };
        let path = format!("{url}&session_file={}&revision={rev}", s.id);
        let entry = self.send_session(s, &path, None).await?;
        let doc: Document =
            serde_json::from_value(entry["data"].clone()).map_err(|_| "会话格式无效。")?;
        if entry["session_file"] != s.id || entry["revision"] != rev || !self.catalog.valid(&doc) {
            return Err("会话已变更，请刷新列表。".into());
        }
        let input = match s.action.as_str() {
            "draft" => self.changes_dialog(s, &entry, doc).await?,
            "export" => Some(Value::Null),
            "review"
                if doc
                    .fields
                    .get("results")
                    .is_none_or(|v| v.trim().is_empty()) =>
            {
                return Err("请先在草稿中填写结果摘要。".into());
            }
            _ => self.decision(&s.action, &entry, &doc).await?,
        };
        let Some(input) = input else { return Ok(false) };
        if !self.current_session(s) {
            return Ok(false);
        }
        if history || s.action == "export" {
            let bytes = serde_json::to_vec_pretty(&entry).map_err(|_| "无法导出此版本。")?;
            crate::download(
                &format!("session-{}-r{rev}.json", s.id),
                "application/json",
                &bytes,
            )?;
            return Ok(false);
        }
        let path = format!("/api/v1/experiments/{}/submit?workspace_id={}", s.id, s.ws);
        self.send_session(
            s,
            &path,
            Some(json!({"step_id":s.action,"revision":rev,"input_json":input})),
        )
        .await?;
        crate::notify(match s.action.as_str() {
            "review" => "已送审",
            "archive" => "已归档，可在「已保存」中查看",
            "return" => "已退回草稿",
            _ => "已保存会话草稿",
        });
        Ok(true)
    }
}

#[test]
fn historical_exports_reject_future_or_malformed_revisions() {
    assert_eq!(revision(" 1 ", 3), Some(1));
    for invalid in ["0", "4", "../1", "-1", "1.5"] {
        assert_eq!(revision(invalid, 3), None)
    }
}
