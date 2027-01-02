//! Read-only previews and version-bound review actions.
use crate::{
    api,
    dialog::Dialog,
    dom::*,
    nav,
    projects::{self, Project},
};
use serde_json::{Value, json};
use std::cell::Cell;

thread_local! {
    static GENERATION: Cell<u64> = const { Cell::new(0) };
    static EDIT: Cell<u64> = const { Cell::new(0) };
}

// Edits belong to a workspace instance. A later edit can have exactly
// the same text and type as the request that is still in flight.
#[derive(Default, PartialEq)]
pub(super) struct Draft {
    instruction: String,
    kind: String,
    open: bool,
    revision: u64,
}

impl Draft {
    pub(super) fn capture() -> Self {
        Self {
            instruction: value("se-instruction"),
            kind: value("se-artifact-type"),
            open: !el("self-evolution-form").class_list().contains("hidden"),
            revision: EDIT.get(),
        }
    }

    pub(super) fn restore(&self) {
        EDIT.set(self.revision);
        set("se-instruction", &self.instruction);
        set(
            "se-artifact-type",
            if self.kind.is_empty() {
                "markdown"
            } else {
                &self.kind
            },
        );
        panel("self-evolution-form", self.open);
    }

    pub(super) fn pending(&self) -> bool {
        !self.instruction.trim().is_empty()
    }

    pub(super) fn acknowledge(&mut self, submitted: &Self) -> bool {
        if self != submitted {
            return false;
        }
        self.instruction.clear();
        self.open = false;
        self.revision = self.revision.wrapping_add(1);
        true
    }

    fn saved(&self, workspace: &str, result: &Value) -> bool {
        result["workspace_id"] == workspace
            && result["type"] == self.kind
            && result["instruction"] == self.instruction.trim()
            && result["id"].as_str().is_some_and(|s| !s.is_empty())
            && matches!(result["status"].as_str(), Some("pending" | "success"))
    }
}

fn url(project: &Project, id: &str, confirm: bool) -> String {
    let item = if id.is_empty() {
        String::new()
    } else {
        format!("/{}", encode(id))
    };
    let action = if confirm { "/confirm" } else { "" };
    format!(
        "/api/v1/self-evolution{item}{action}?workspace_id={}",
        encode(&project.id)
    )
}
fn label(kind: &str) -> &'static str {
    match kind {
        "markdown" => "Markdown 说明",
        "python_tool" => "Python 注释模板",
        "r_tool" => "R 注释模板",
        _ => "其他模板",
    }
}
fn file_name(kind: &str, index: usize) -> Option<&'static str> {
    match (kind, index) {
        ("markdown", 0) | ("python_tool" | "r_tool", 1) => Some("review.md"),
        ("python_tool", 0) => Some("template.py.txt"),
        ("r_tool", 0) => Some("template.R.txt"),
        _ => None,
    }
}
pub fn clear() {
    GENERATION.set(GENERATION.get() + 1);
    empty(&reset("self-evolution-tbody"), 5, "选择工作区以查看模板");
}
pub async fn refresh() -> Ui {
    let Some(project) = projects::current() else {
        clear();
        return Ok(());
    };
    let generation = GENERATION.get() + 1;
    GENERATION.set(generation);
    let result =
        api::for_instance("GET", &url(&project, "", false), None, &project.instance_id).await;
    if !project.is_current() || GENERATION.get() != generation {
        return Ok(());
    }
    let Value::Array(items) = result? else {
        return Err("无法读取模板列表。".into());
    };
    let body = reset("self-evolution-tbody");
    if items.is_empty() {
        empty(&body, 5, "暂无模板");
    }
    for (i, item) in items.iter().enumerate() {
        let approved = item["status"] == "success";
        let kind = field(item, "type");
        let tr = row(
            &body,
            &[
                &format!("#{}", i + 1),
                label(kind),
                field(item, "instruction"),
                if approved { "已复核" } else { "待复核" },
                "",
            ],
        );
        let actions = tr.last_element_child().expect("actions");
        attr(&actions, "data-ticket", field(item, "id"));
        if !approved {
            button(&actions, "confirm-artifact", "复核").set_class_name("btn btn-sm btn-primary");
        }
        button(&actions, "view-artifact", "查看");
        if approved {
            for index in 0..2 {
                if let Some(name) = file_name(kind, index) {
                    let title = if name == "review.md" {
                        "下载说明"
                    } else {
                        "下载模板"
                    };
                    let btn = button(&actions, "download-artifact", title);
                    attr(&btn, "data-file", name);
                }
            }
        }
        button(&actions, "delete-artifact", "删除").set_class_name("btn btn-sm btn-danger");
    }
    Ok(())
}
async fn generate() -> Ui {
    let project = projects::active()?;
    let submitted = Draft::capture();
    if !submitted.pending() || submitted.instruction.trim().chars().count() > 4000 {
        return Err("请填写 1 至 4000 字的工作说明。".into());
    }
    let body = json!({"instruction":submitted.instruction,"type":submitted.kind,"workspace_id":project.id});
    // Keep the request bound to its original instance even while the user
    // edits another workspace. A confirmed write can retire a parked draft.
    let response = api::request_scoped(
        "POST",
        "/api/v1/self-evolution/generate",
        Some(&body),
        &project.instance_id,
    )
    .await;
    if !project.is_current() {
        if response
            .as_ref()
            .is_ok_and(|r| submitted.saved(&project.id, r))
        {
            projects::template_saved(&project.instance_id, &submitted);
        }
        return Ok(());
    }
    let result = response?;
    if !submitted.saved(&project.id, &result) {
        return Err("无法核实提交结果，请刷新模板列表。".into());
    }
    let mut current = Draft::capture();
    if current.acknowledge(&submitted) {
        current.restore();
    }
    let notice = if result["status"] == "success" {
        "该模板已复核。"
    } else {
        "已加入待复核列表。"
    };
    refresh_after_write(&project, "模板已保存", notice).await
}

// Only the read failed. Retrying the write could act on an older revision.
async fn refresh_after_write(project: &Project, committed: &str, notice: &str) -> Ui {
    let revision = crate::access::revision();
    let refreshed = refresh().await;
    if !project.is_current() || revision != crate::access::revision() {
        return Ok(());
    }
    if refreshed.is_err() {
        return Err(format!("{committed}，列表未更新，请刷新列表。").into());
    }
    notify(notice);
    Ok(())
}
fn files(record: &Value) -> Result<&Vec<Value>, &'static str> {
    let list = record["result"]["artifacts"]
        .as_array()
        .ok_or("无法读取模板内容。")?;
    let kind = field(record, "type");
    if list.is_empty()
        || file_name(kind, list.len()).is_some()
        || list.iter().enumerate().any(|(index, entry)| {
            file_name(kind, index).is_none_or(|n| n != field(entry, "download_name"))
                || field(entry, "content").is_empty()
        })
    {
        return Err("模板内容不完整，请刷新列表。");
    }
    Ok(list)
}
async fn interact(action: String, id: String, name: String) -> Ui {
    let project = projects::active()?;
    let path = url(&project, &id, false);
    let item = api::for_instance("GET", &path, None, &project.instance_id).await?;
    if nav::page() != "self-evolution" {
        return Ok(());
    }
    if item["id"] != id || item["workspace_id"] != project.id {
        refresh().await?;
        return Err("模板已更新，请核对最新版本。".into());
    }
    let approved = item["status"] == "success" && item["result"]["download_ready"] == true;
    match action.as_str() {
        "delete-artifact" => {
            if !crate::confirm(
                "删除模板",
                &format!(
                    "删除「{}」？",
                    field(&item, "instruction")
                        .chars()
                        .take(96)
                        .collect::<String>()
                ),
            )
            .await
            {
                return Ok(());
            }
            api::for_instance(
                "DELETE",
                &path,
                Some(&json!({"confirm":id})),
                &project.instance_id,
            )
            .await?;
            refresh_after_write(&project, "模板已删除", "模板已删除。").await
        }
        "download-artifact" if approved => {
            let file = files(&item)?
                .iter()
                .find(|f| f["download_name"] == name)
                .ok_or("无法读取模板文件。")?;
            download(
                &name,
                "text/plain;charset=utf-8",
                field(file, "content").as_bytes(),
            )
        }
        "view-artifact" | "confirm-artifact" => {
            let review = action == "confirm-artifact" && !approved;
            let dialog = Dialog::new(if review {
                "复核模板"
            } else {
                "模板详情"
            });
            dialog.line(
                label(field(&item, "type")),
                &short_time(field(&item, "created_at")),
            );
            for file in files(&item)? {
                child(&dialog.body, "h4", "", field(file, "download_name"));
                child(
                    &dialog.body,
                    "pre",
                    "review-preview",
                    field(file, "content"),
                );
            }
            if dialog
                .show(if review { "确认复核" } else { "" }, false)
                .await
                && review
            {
                let next = api::for_instance(
                    "POST",
                    &url(&project, &id, true),
                    None,
                    &project.instance_id,
                )
                .await?;
                if next["status"] != "success"
                    || next["sha256"] != item["sha256"]
                    || next["result"]["artifacts"] != item["result"]["artifacts"]
                {
                    return Err("复核结果有变，请刷新列表。".into());
                }
                refresh_after_write(&project, "复核已完成", "复核完成，可下载模板。").await?;
            }
            Ok(())
        }
        _ => Err("请先复核模板。".into()),
    }
}
pub fn mount() -> Ui {
    for (id, event) in [("se-instruction", "input"), ("se-artifact-type", "change")] {
        on(id, event, |_| EDIT.set(EDIT.get().wrapping_add(1)))?;
    }
    action("btn-refresh-self-evolution", refresh)?;
    action("btn-save-artifact", generate)?;
    click("btn-generate-artifacts", || {
        if projects::current().is_none() {
            warn("请先选择工作区。");
            let _ = el("se-ws-select").focus();
            return;
        }
        panel("self-evolution-form", true);
        let _ = el("se-instruction").focus();
    })?;
    click("btn-cancel-artifact", || {
        let Some(p) = projects::current() else {
            return;
        };
        let old = Draft::capture();
        task(async move {
            if old.pending() && !crate::confirm("取消新建", "放弃尚未保存的工作说明？").await
            {
                return Ok(());
            }
            let mut current = Draft::capture();
            if p.is_current() && current.acknowledge(&old) {
                current.restore();
                let _ = el("btn-generate-artifacts").focus();
            }
            Ok(())
        });
    })?;
    on("self-evolution-tbody", "click", |event| {
        let (Some(btn), Some(row)) = (
            target(&event, "[data-action]"),
            target(&event, "[data-ticket]"),
        ) else {
            return;
        };
        if btn.has_attribute("disabled") {
            return;
        }
        flag(&btn, "disabled", true);
        task(async move {
            let result = interact(
                data(&btn, "action"),
                data(&row, "ticket"),
                data(&btn, "file"),
            )
            .await;
            flag(&btn, "disabled", false);
            result
        });
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_submitted_edit_and_its_receipt_can_retire_a_draft() {
        let draft = || Draft {
            instruction: "  第一行\n第二行  ".into(),
            kind: "r_tool".into(),
            open: true,
            revision: 7,
        };
        let submitted = draft();
        let receipt = json!({"workspace_id":"demo","type":"r_tool","instruction":"第一行\n第二行","id":"one","status":"pending"});
        assert!(submitted.saved("demo", &receipt));
        assert!(!submitted.saved("other", &receipt));
        for key in ["type", "instruction", "id", "status"] {
            let mut incomplete = receipt.clone();
            incomplete[key] = Value::Null;
            assert!(!submitted.saved("demo", &incomplete));
        }
        let mut later = draft();
        later.revision += 1;
        assert!(!later.acknowledge(&submitted));
        assert!(later.open && later.pending());
        let mut parked = draft();
        assert!(parked.acknowledge(&submitted));
        assert!(!parked.open && !parked.pending());
        assert!(!parked.acknowledge(&submitted));
    }
    #[test]
    fn only_expected_filenames_and_complete_bundles_are_offered() {
        let mut value = json!({"type":"markdown","result":{"artifacts":[{"download_name":"review.md","content":"one"}]}});
        assert!(files(&value).is_ok());
        value["type"] = json!("r_tool");
        assert!(files(&value).is_err());
        value["result"]["artifacts"] = json!([{"download_name":"template.R.txt","content":"# R"},{"download_name":"review.md","content":"ok"}]);
        assert!(files(&value).is_ok());
        value["result"]["artifacts"][0]["download_name"] = json!("../script.R");
        assert!(files(&value).is_err());
        value["type"] = json!("unknown");
        assert!(files(&value).is_err());
    }
}
