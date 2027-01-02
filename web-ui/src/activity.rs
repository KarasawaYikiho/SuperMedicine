//! History shows recorded summaries. Run diagnostics are fetched only on demand.
use crate::{dialog::Dialog, dom::*, nav, projects};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};

thread_local! {
    static REVISION: Cell<u64> = const {Cell::new(0)};
    static ITEMS: RefCell<Vec<Value>> = const {RefCell::new(Vec::new())};
}

fn matches(item: &Value, query: &str) -> bool {
    query.is_empty()
        || ["summary", "event", "run_id", "created_at"]
            .iter()
            .any(|key| field(item, key).to_lowercase().contains(query))
}

fn visible<T>(render: impl FnOnce(Vec<&Value>) -> T) -> T {
    let query = value("dialog-filter").trim().to_lowercase();
    ITEMS.with_borrow(|items| render(items.iter().filter(|v| matches(v, &query)).collect()))
}
fn render() {
    let table = reset("dialog-tbody");
    visible(|items| {
        disable("btn-export-dialog", items.is_empty());
        if items.is_empty() {
            let message = if projects::current().is_none() {
                "选择工作区以查看对话历史"
            } else if !value("dialog-filter").trim().is_empty() {
                "没有匹配的摘要"
            } else {
                "暂无对话历史"
            };
            empty(&table, 3, message);
        }
        for item in items {
            let tr = row(
                &table,
                &[
                    field(item, "event"),
                    field(item, "summary"),
                    &short_time(field(item, "created_at")),
                ],
            );
            if let Some(run) = item["run_id"].as_str() {
                attr(&tr, "title", &format!("运行编号 {run}"));
            }
        }
    });
}
pub fn clear() {
    REVISION.set(REVISION.get() + 1);
    ITEMS.with_borrow_mut(Vec::clear);
    set("dialog-filter", "");
    render();
}
pub async fn refresh() -> Ui {
    let Some(project) = projects::current() else {
        clear();
        return Ok(());
    };
    let revision = REVISION.get() + 1;
    REVISION.set(revision);
    let result = project.request("GET", "dialog-history", None).await;
    if !project.is_current() || revision != REVISION.get() {
        return Ok(());
    }
    let Value::Array(list) = result? else {
        return Err("无法读取历史记录。".into());
    };
    ITEMS.set(list);
    render();
    Ok(())
}
fn status(raw: &str) -> &str {
    match raw {
        "completed" => "已完成",
        "running" => "进行中",
        "cancelled" => "已取消",
        "failed" => "失败",
        "authorized_local" => "本地模型授权",
        "authorized_remote" => "远程模型授权",
        "permission_denied" => "权限不足",
        "remote_confirmation_required" => "需要远程授权",
        "model_changed" => "模型已变更",
        "evidence_changed" => "文献已变更",
        "sensitive_input" => "输入含敏感信息",
        _ => raw,
    }
}
fn count(row: &Value, key: &str) -> u64 {
    row[key].as_u64().unwrap_or_default()
}
fn role_names(run: &Value) -> String {
    run["roles"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|role| match role {
            "single" => "Single",
            "delta" => "Delta",
            "alpha" => "Alpha",
            "beta" => "Beta",
            "gamma" => "Gamma",
            other => other,
        })
        .collect::<Vec<_>>()
        .join("、")
}
async fn monitor() -> Ui {
    let project = projects::active()?;
    let report = project.request("GET", "monitor", None).await?;
    let runs = project.request("GET", "runs", None).await?;
    if !project.is_current() || nav::page() != "dialog" {
        return Ok(());
    }
    let dialog = Dialog::new("运行与授权记录");
    let stats = &report["checkpoints"];
    let audit = &report["permission_audit"];
    dialog.line(
        &project.display_name,
        &format!(
            "共 {} 个任务 · 尝试 {} 次 · {} 个运行中",
            count(stats, "runs"),
            count(stats, "attempts"),
            count(stats, "running")
        ),
    );
    dialog.line(
        "模型授权",
        &format!(
            "允许 {} 次 · 拒绝 {} 次",
            count(audit, "allowed"),
            count(audit, "denied")
        ),
    );
    for (key, mode) in [("single", "单角色"), ("multi", "四角色复核")] {
        let row = &report["performance"][key];
        if row.is_null() {
            continue;
        }
        dialog.line(
            mode,
            &format!(
                "完成 {} · 失败 {} · 已取消 {} · 平均 {:.0} 毫秒",
                count(row, "success"),
                count(row, "failed"),
                count(row, "cancelled"),
                row["avg_duration_ms"].as_f64().unwrap_or_default()
            ),
        );
    }
    if let Some(entries) = audit["entries"].as_array().filter(|a| !a.is_empty()) {
        let details = child(&dialog.body, "details", "activity-detail", "");
        child(&details, "summary", "", "授权明细");
        for entry in entries {
            child(
                &details,
                "p",
                "",
                &format!(
                    "{} · {} 次",
                    status(field(entry, "code")),
                    count(entry, "count")
                ),
            );
        }
    }
    if let Some(rows) = runs.as_array().filter(|rows| !rows.is_empty()) {
        child(
            &dialog.body,
            "h4",
            "",
            &format!("最近 {} 个任务", rows.len()),
        );
        for run in rows {
            let details = child(&dialog.body, "details", "activity-detail", "");
            let updated = unix_time(run["updated"].as_i64().unwrap_or_default());
            let title = format!(
                "{updated} · {} · {} 毫秒",
                status(field(run, "state")),
                count(run, "duration_ms")
            );
            child(&details, "summary", "", &title);
            child(
                &details,
                "p",
                "",
                &format!("{} · 尝试 {} 次", field(run, "id"), count(run, "attempts")),
            );
            let roles = role_names(run);
            if !roles.is_empty() {
                child(&details, "p", "", &roles);
            }
            let usage = &run["usage"];
            let (input, output) = (count(usage, "input_tokens"), count(usage, "output_tokens"));
            if input + output > 0 {
                child(
                    &details,
                    "p",
                    "",
                    &format!("输入 {input} · 输出 {output} Token"),
                );
            }
            let code = field(run, "status");
            if code != field(run, "state") {
                child(&details, "code", "", status(code));
            }
        }
    }
    if dialog.show("导出记录", false).await && project.is_current() {
        download_json(
            &format!("{}-activity.json", project.id),
            &json!({"monitor":report,"runs":runs}),
        )?;
    }
    Ok(())
}
async fn export() -> Ui {
    let project = projects::active()?;
    visible(|items| download_json(&format!("{}-history.json", project.id), &items))
}
pub fn mount() -> Ui {
    action("btn-refresh-dialog", refresh)?;
    action("btn-run-monitor", monitor)?;
    action("btn-export-dialog", export)?;
    on("dialog-filter", "input", |_| render())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn role_labels_preserve_order_custom_spelling_and_export_values() {
        let run = json!({"roles":["delta","alpha","beta","gamma","single","eLab 甲组"]});
        assert_eq!(
            role_names(&run),
            "Delta、Alpha、Beta、Gamma、Single、eLab 甲组"
        );
        assert_eq!(run["roles"][0], "delta");
        assert_eq!(role_names(&json!({})), "");
    }
    #[test]
    fn legacy_summaries_are_searchable_without_fabricating_a_run() {
        let item = json!({"kind":"legacy_dialog","event":"旧版对话摘要","summary":"复核 Sample"});
        assert!(matches(&item, "sample") && matches(&item, "旧版"));
        assert!(!matches(&item, "证据问答") && !matches(&item, "null"));
    }
}
