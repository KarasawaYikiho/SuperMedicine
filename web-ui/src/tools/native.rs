//! The native tool list includes disabled entries. Edits always use the
//! revision the user saw, including when a second window changes the mode.
use super::{Tool, editor, refresh};
use crate::{dialog::Dialog, dom::*};
use serde_json::{Value, json};
use wasm_bindgen::JsCast;
use web_sys::HtmlSelectElement;

pub(super) fn revision_valid(revision: &str) -> bool {
    revision.len() == 64 && revision.bytes().all(|b| b.is_ascii_hexdigit())
}

fn mode(state: &Value) -> Option<&'static str> {
    match (
        state["enabled"].as_bool()?,
        state["preview_only"].as_bool()?,
    ) {
        (false, _) => Some("disabled"),
        (true, true) => Some("preview"),
        (true, false) => Some("enabled"),
    }
}

pub(super) fn label(state: &Value) -> &'static str {
    match mode(state) {
        Some("enabled") => "已启用",
        Some("preview") => "仅预检",
        Some("disabled") => "已停用",
        _ => "状态未知",
    }
}

fn change(state: &Value, next: &str) -> Option<Value> {
    let revision = field(state, "revision");
    if !revision_valid(revision) || mode(state)? == next {
        return None;
    }
    let (enabled, preview) = match next {
        "enabled" => (true, false),
        "preview" => (true, true),
        "disabled" => (false, state["preview_only"].as_bool()?),
        _ => return None,
    };
    Some(json!({"expected_revision":revision, "enabled":enabled, "preview_only":preview}))
}

fn history(dialog: &Dialog, id: &str, report: &Value) {
    let Some(events) = report["events"].as_array().filter(|v| !v.is_empty()) else {
        return;
    };
    let disclosure = child(&dialog.body, "details", "tool-history", "");
    child(&disclosure, "summary", "", "最近变更");
    let list = child(&disclosure, "ol", "", "");
    for event in events.iter().filter(|entry| entry["id"] == id).take(8) {
        let action = match field(event, "event") {
            "added" => "添加",
            "enabled" => "启用",
            "disabled" => "停用",
            "configured" => "更改设置",
            _ => continue,
        };
        let line = child(&list, "li", "", &format!("{action} · {}", label(event)));
        child(
            &line,
            "small",
            "text-muted",
            &format!(
                "{} · {}",
                short_time(field(event, "created_at")),
                field(event, "version")
            ),
        );
    }
}

pub(super) async fn settings(tool: &Tool) -> Ui {
    let endpoint = format!("{}/state", tool.route);
    let state = tool.project.request("GET", &endpoint, None).await?;
    if !tool.current() {
        return Ok(());
    }
    if state["id"] != tool.id
        || state["language"] != "rust"
        || state["workspace_id"] != tool.project.id
        || state["revision"] != tool.revision()
    {
        refresh();
        return Err("工具状态已更改，请重新选择。".into());
    }
    let current = mode(&state).ok_or("工具状态不完整，请刷新后重试。")?;
    let dialog = Dialog::new(field(&state, "name"));
    let row = child(&dialog.body, "label", "form-group", "在此工作区");
    let select = child(&row, "select", "", "").unchecked_into::<HtmlSelectElement>();
    select.set_id("native-tool-mode");
    for (value, caption) in [
        ("enabled", "启用并允许计算"),
        ("preview", "仅预检参数"),
        ("disabled", "停用"),
    ] {
        attr(&child(&select, "option", "", caption), "value", value);
    }
    select.set_value(current);
    dialog.line("工作区", &tool.project.display_name);
    dialog.line("用途", field(&state, "description"));
    dialog.line("分类", field(&state, "category"));
    dialog.line("操作方法", editor::guide(&tool.id));
    dialog.line("示例参数", &editor::pretty(&state["example"]));
    dialog.line("工具编号", &tool.id);
    dialog.line("运行环境", "Rust");
    dialog.line("版本", field(&state, "version"));
    let history_path = format!("tools/history?id={}&limit=8", encode(&tool.id));
    let events = tool.project.request("GET", &history_path, None).await;
    if !tool.current() {
        return Ok(());
    }
    match events {
        Ok(events) if events["workspace_id"] == tool.project.id && events["language"] == "rust" => {
            history(&dialog, &tool.id, &events);
        }
        _ => dialog.line("最近变更", "暂时无法读取。"),
    }
    if !dialog.show("保存设置", false).await || !tool.current() {
        return Ok(());
    }
    let Some(body) = change(&state, &select.value()) else {
        return Ok(());
    };
    let saved = tool.project.request("POST", &endpoint, Some(&body)).await;
    if !tool.current() {
        return Ok(());
    }
    refresh();
    let saved = saved?;
    if saved["workspace_id"] != tool.project.id
        || saved["language"] != "rust"
        || saved["id"] != tool.id
        || mode(&saved) != Some(select.value().as_str())
        || !revision_valid(field(&saved, "revision"))
        || saved["revision"] == tool.revision()
    {
        return Err("请刷新清单，重新核对工具状态。".into());
    }
    notify(&format!("{} · {}", field(&saved, "name"), label(&saved)));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_modes_preserves_the_revision_and_disabled_preview_setting() {
        let mut state = json!({"enabled": true, "preview_only":true, "revision":"a".repeat(64)});
        assert_eq!(label(&state), "仅预检");
        assert!(change(&state, "preview").is_none());
        assert!(change(&state, "script").is_none());
        let disabled = change(&state, "disabled").unwrap();
        assert_eq!(
            disabled,
            json!({"enabled":false, "preview_only":true, "expected_revision":"a".repeat(64)})
        );
        assert_eq!(change(&state, "enabled").unwrap()["preview_only"], false);
        state["revision"] = json!("unknown");
        assert!(change(&state, "enabled").is_none());
    }
}
