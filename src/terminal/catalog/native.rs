//! Built-in tools are identified by the workspace settings revision. A
//! retained draft must not pick up a new policy on an incidental redraw.
use super::{Error, INVALID_REQUEST, Library, Result, Workspace, field, part, tools};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fmt::Write};

pub(super) const STALE: Error =
    Error::Invalid("内置工具设置已更改。请用 list rust 刷新或用 show rust ID 重新核对。");
const OFF: Error =
    Error::Invalid("内置工具已停用。请用 show rust ID 核对后再用 set rust ID on 启用。");
const NOT_ADDED: Error = Error::Invalid("请先用 +ID 将此内置工具添加到当前工作区。");
const SETTINGS: Error = Error::Invalid("请输入 set rust ID，后跟 on、off、preview 或 normal。");

#[derive(Clone, PartialEq, Eq)]
struct State {
    enabled: bool,
    preview_only: bool,
    revision: String,
}

fn label(enabled: bool, preview_only: bool) -> &'static str {
    match (enabled, preview_only) {
        (true, true) => "已启用 · 仅预检",
        (true, false) => "已启用 · 标准模式",
        (false, true) => "已停用 · 保留仅预检限制",
        (false, false) => "已停用 · 标准模式",
    }
}

impl State {
    fn read(value: &Value) -> Result<Self> {
        let revision = field(value, "revision")?;
        if revision.len() != 64 || !revision.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::Internal);
        }
        Ok(Self {
            enabled: value["enabled"].as_bool().ok_or(Error::Internal)?,
            preview_only: value["preview_only"].as_bool().ok_or(Error::Internal)?,
            revision: revision.into(),
        })
    }

    fn label(&self) -> &'static str {
        label(self.enabled, self.preview_only)
    }
}

fn verify(value: &Value, ws: &str) -> Result<()> {
    if value["workspace_id"] != ws || value["language"] != "rust" {
        return Err(Error::Internal);
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Observed(BTreeMap<String, Option<State>>);

pub(super) fn list(lib: &Library, ws: &str, observed: Option<&mut Observed>) -> Result<String> {
    let saved = tools::states(lib, ws)?;
    verify(&saved, ws)?;
    let mut by_id = BTreeMap::new();
    for item in saved["tools"].as_array().ok_or(Error::Internal)? {
        if item["language"] != "rust"
            || by_id
                .insert(field(item, "id")?, State::read(item)?)
                .is_some()
        {
            return Err(Error::Internal);
        }
    }
    let total = by_id.len();
    let enabled = by_id.values().filter(|v| v.enabled).count();
    let restricted = by_id
        .values()
        .filter(|v| v.enabled && v.preview_only)
        .count();
    let mut body = format!(
        "Rust · 已启用 {enabled} 项（其中仅预检 {restricted} 项） · 已停用 {} 项",
        total - enabled
    );
    let mut available = String::new();
    let mut seen = BTreeMap::new();
    let catalog = tools::scan(Some("rust"))?;
    for item in catalog["rust"].as_array().ok_or(Error::Internal)? {
        let id = field(item, "id")?;
        let name = field(item, "name")?;
        let state = by_id.remove(id);
        if let Some(s) = &state {
            let _ = write!(
                body,
                "\n  {id}   {name} · {} · 修订 {}…",
                s.label(),
                &s.revision[..12]
            );
        } else {
            let _ = write!(available, "\n  {id}   {name}");
        }
        seen.insert(id.to_owned(), state);
    }
    if !by_id.is_empty() {
        return Err(Error::Internal);
    }
    if !available.is_empty() {
        let _ = write!(body, "\n\n可用工具 · 尚未添加{available}");
    }
    if let Some(observed) = observed {
        observed.0 = seen;
    }
    Ok(body)
}

impl Observed {
    fn resolve(
        &mut self,
        lib: &Library,
        ws: &str,
        id: &str,
        refresh: bool,
    ) -> Result<Option<State>> {
        let current = match tools::state(lib, ws, "rust", id) {
            Ok(value) => {
                verify(&value, ws)?;
                if value["id"] != id {
                    return Err(Error::Internal);
                }
                Some(State::read(&value)?)
            }
            Err(Error::Missing) => None,
            Err(error) => return Err(error),
        };
        if !refresh && self.0.get(id).is_some_and(|seen| *seen != current) {
            return Err(STALE);
        }
        self.0.insert(id.into(), current.clone());
        Ok(current)
    }

    pub(super) fn display(
        &mut self,
        lib: &Library,
        ws: &str,
        id: &str,
        raw: &str,
        show: bool,
    ) -> Result<String> {
        if show && !raw.is_empty() {
            return Err(INVALID_REQUEST);
        }
        let current = self.resolve(lib, ws, id, show)?;
        if show {
            let catalog = tools::scan(Some("rust"))?;
            let tool = catalog["rust"]
                .as_array()
                .and_then(|items| items.iter().find(|item| item["id"] == id))
                .ok_or(Error::Internal)?;
            let mut body = format!(
                "{} · Rust {id}\n{}\n版本   {}\n",
                field(tool, "name")?,
                field(tool, "description")?,
                field(tool, "version")?
            );
            if let Some(state) = current {
                let _ = write!(
                    body,
                    "状态   {}\n修订号   {}\n\nset rust {id} on 或 off 切换启用状态。\nset rust {id} preview 或 normal 调整仅预检限制。",
                    state.label(),
                    state.revision
                );
                if state.enabled {
                    let _ = write!(
                        body,
                        "\n输入 rust {id} 预检内置示例，或在 ID 后附加 JSON 参数。"
                    );
                } else {
                    body.push_str("\n已停用，暂不可预检。");
                }
            } else {
                let _ = write!(body, "尚未添加。输入 +{id} 添加到当前工作区。");
            }
            return Ok(body);
        }
        let state = current.ok_or(NOT_ADDED)?;
        if !state.enabled {
            return Err(OFF);
        }
        let params = if raw.is_empty() {
            json!({})
        } else {
            crate::analysis::parameters(id, raw).map_err(|_| INVALID_REQUEST)?
        };
        let example = params.as_object().is_some_and(|p| p.is_empty());
        let report = tools::prepare(
            lib,
            ws,
            "rust",
            id,
            json!({
                "dry_run":true, "parameters":params, "expected_revision":state.revision
            }),
        )?;
        if report["status"] != "prepared"
            || report["tool_id"] != id
            || report["language"] != "rust"
            || report["revision"] != state.revision
            || report["preview_only"] != state.preview_only
            || report["dry_run"] != true
            || report["executed"] != false
            || report["uses_example"] != example
        {
            return Err(STALE);
        }
        let mut text = format!(
            "Rust · {id} · {}\n修订号   {}\n",
            state.label(),
            state.revision
        );
        if example {
            let tool = tools::show(lib, ws, "rust", id)?;
            if State::read(&tool)? != state {
                return Err(STALE);
            }
            let _ = write!(
                text,
                "{}\n{}\n\n内置示例\n",
                field(&tool, "name")?,
                field(&tool, "description")?
            );
            let values = tool["example"].as_object().ok_or(Error::Internal)?;
            if values.is_empty() {
                text.push_str("无需参数\n");
            }
            for (key, value) in values {
                let _ = writeln!(text, "  {key} = {}", parameter(value));
            }
            text.push_str("\n示例");
        }
        text.push_str("参数预检通过，未执行工具。按 Esc 返回清单。");
        Ok(text)
    }

    pub(super) fn review(
        &mut self,
        lib: &Library,
        ws: &Workspace,
        args: &str,
    ) -> Result<(Change, String)> {
        let (language, rest) = part(args);
        let (id, action) = part(rest);
        if language != "rust"
            || id.is_empty()
            || !matches!(action, "on" | "off" | "preview" | "normal")
        {
            return Err(SETTINGS);
        }
        let old = self.resolve(lib, &ws.id, id, false)?.ok_or(NOT_ADDED)?;
        let enabled = match action {
            "on" => true,
            "off" => false,
            _ => old.enabled,
        };
        let preview_only = match action {
            "preview" => true,
            "normal" => false,
            _ => old.preview_only,
        };
        let note = if old.preview_only && !preview_only {
            "将解除仅预检限制。工具启用后，支持执行的入口可运行它。"
        } else if !old.enabled && enabled && !preview_only {
            "启用后，支持执行的入口可运行这项内置工具。"
        } else {
            "启用状态与仅预检限制可分别调整。"
        };
        let body = format!(
            "修改工作区「{}」的 Rust 工具 {id}？\n当前   {}\n改为   {}\n{note}\n修订号   {}\n\n手动输入 YES 保存，Esc 取消。终端不会执行工具。",
            ws.id,
            old.label(),
            label(enabled, preview_only),
            old.revision
        );
        let change = Change {
            workspace: ws.id.clone(),
            instance: ws.instance_id.clone(),
            id: id.into(),
            config: tools::Configuration {
                expected_revision: old.revision,
                enabled,
                preview_only,
            },
        };
        Ok((change, body))
    }
}

pub(in crate::terminal) struct Change {
    workspace: String,
    instance: String,
    id: String,
    config: tools::Configuration,
}

impl Change {
    pub(super) fn save(self, lib: &Library, ws: &Workspace) -> Result<String> {
        if ws.id != self.workspace || ws.instance_id != self.instance {
            return Err(Error::Forbidden);
        }
        let saved = tools::configure(lib, &ws.id, "rust", &self.id, self.config)?;
        verify(&saved, &ws.id)?;
        let label = match field(&saved, "status")? {
            "updated" => "已保存",
            "unchanged" => "设置未变",
            _ => return Err(Error::Internal),
        };
        Ok(format!(
            "{label} · {} · {}",
            self.id,
            State::read(&saved)?.label()
        ))
    }
}

pub(super) fn history(lib: &Library, ws: &str, args: &str) -> Result<String> {
    let (language, id) = part(args);
    if language != "rust" || id.contains(char::is_whitespace) {
        return Err(Error::Invalid("请输入 history rust 或 history rust ID。"));
    }
    let data = tools::history(lib, ws, (!id.is_empty()).then_some(id), 20)?;
    verify(&data, ws)?;
    let rows = data["events"].as_array().ok_or(Error::Internal)?;
    let mut body = "Rust 工具设置 · 最近 20 条变更".to_owned();
    if rows.is_empty() {
        body.push_str("\n暂无变更记录。");
    }
    for row in rows {
        let event = match field(row, "event")? {
            "added" => "添加",
            "enabled" => "启用",
            "disabled" => "停用",
            "configured" => "调整限制",
            _ => return Err(Error::Internal),
        };
        let state = State::read(row)?;
        let _ = write!(
            body,
            "\n\n{}   {event}   {}\n{} · 版本 {} · 修订 {}…",
            field(row, "created_at")?,
            field(row, "id")?,
            state.label(),
            field(row, "version")?,
            &state.revision[..12]
        );
    }
    Ok(body)
}

// Only the built-in example parameters are formatted. User input never
// becomes a command, and a successful preview is not an execution result.
fn parameter(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "缺失".into(),
        Value::Bool(b) => if *b { "是" } else { "否" }.into(),
        Value::Number(n) => n.to_string(),
        Value::Array(a) => format!(
            "[{}]",
            a.iter().map(parameter).collect::<Vec<_>>().join(", ")
        ),
        Value::Object(m) => m
            .iter()
            .map(|(k, v)| format!("{k} = {}", parameter(v)))
            .collect::<Vec<_>>()
            .join("，"),
    }
}
