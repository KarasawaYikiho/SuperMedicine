//! Workspace tool selection stores only identifiers. All code and examples
//! are compiled into this application. No directory, interpreter or subprocess
//! is part of discovery, validation or execution.
mod catalog;
mod cluster;
mod matrix;
pub(crate) mod moments;
#[cfg(test)]
mod tests;
mod umap;

use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;

use crate::{
    analysis::Analysis,
    app::{Error, Result},
    citation, figure,
    library::Library,
};
use catalog::{TOOLS, Tool, entry, lookup};

const BAD: Error = Error::Invalid("请按工具示例提供参数。不可传入其他动作、脚本或路径。");
const UNKNOWN: Error = Error::Invalid("请选择目录中存在的 Rust 内置工具。");

fn language_filter(language: Option<&str>) -> Result<()> {
    match language {
        None | Some("rust") => Ok(()),
        _ => Err(UNKNOWN),
    }
}

pub fn scan(language: Option<&str>) -> Result<Value> {
    language_filter(language)?;
    let tools: Vec<_> = TOOLS.iter().enumerate().map(entry).collect();
    Ok(json!({"rust":tools}))
}

fn enabled(lib: &Library, ws: &str) -> Result<BTreeSet<String>> {
    Ok(lib.transaction(Some(ws), false, |tx| {
        let mut query = tx.prepare("SELECT tool FROM workspace_tools WHERE workspace=?1")?;
        let rows = query.query_map([ws], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })?)
}

pub fn initialize(lib: &Library, ws: &str) -> Result<Value> {
    // The schema is created alongside the workspace. Initializing again must
    // neither clear existing choices nor implicitly enable tools.
    let current = enabled(lib, ws)?;
    Ok(
        json!({"status":"initialized","workspace":ws,"language":"rust",
        "enabled":TOOLS.iter().filter(|tool| current.contains(tool.id)).count(),
        "available":TOOLS.len()}),
    )
}

pub fn list(lib: &Library, ws: &str, language: Option<&str>) -> Result<Value> {
    language_filter(language)?;
    let current = enabled(lib, ws)?;
    let tools: Vec<_> = TOOLS
        .iter()
        .enumerate()
        .filter(|(_, tool)| current.contains(tool.id))
        .map(entry)
        .collect();
    Ok(json!({"rust":tools}))
}

pub fn enable(lib: &Library, ws: &str, selections: &[String]) -> Result<Value> {
    if selections.is_empty() || selections.len() > 256 {
        return Err(UNKNOWN);
    }
    let ids = selections
        .iter()
        .map(|s| {
            let id = s.strip_prefix("rust/").unwrap_or(s);
            Ok(lookup(id)?.1.id)
        })
        .collect::<Result<BTreeSet<_>>>()?;
    let imported = lib.transaction(Some(ws), true, |tx| {
        let mut statement = tx.prepare(
            "INSERT INTO workspace_tools(workspace, tool) VALUES(?1, ?2)
             ON CONFLICT(workspace,tool) DO NOTHING",
        )?;
        let mut added = Vec::new();
        for &id in &ids {
            if statement.execute([ws, id])? == 1 {
                added.push(id);
            }
        }
        Ok(added)
    })?;
    Ok(json!({"status":"imported","workspace":ws,"language":"rust",
        "imported":imported,"enabled":ids,"added_count":imported.len()}))
}

fn selected(lib: &Library, ws: &str, language: &str, id: &str) -> Result<(usize, &'static Tool)> {
    language_filter(Some(language))?;
    let found = lookup(id)?;
    if !enabled(lib, ws)?.contains(id) {
        return Err(Error::Invalid("请先在当前工作区启用此工具。"));
    }
    Ok(found)
}

pub fn show(lib: &Library, ws: &str, language: &str, id: &str) -> Result<Value> {
    Ok(entry(selected(lib, ws, language, id)?))
}

enum Plan {
    Analysis(Analysis),
    Matrix(matrix::Plan),
    Figure(Value),
    Citation(Value),
}
impl Plan {
    fn parse(id: &str, mut params: Value) -> Result<Self> {
        let object = params.as_object_mut().ok_or(BAD)?;
        if object.contains_key("action") {
            return Err(BAD);
        }
        if id.starts_with("data.") {
            Ok(Self::Matrix(matrix::Plan::parse(id, params)?))
        } else if id.starts_with("figure") {
            figure::validate(id, &params)?;
            Ok(Self::Figure(params))
        } else if id.starts_with("standard.") {
            citation::validate(id, &params)?;
            Ok(Self::Citation(params))
        } else {
            object.insert("action".into(), json!(id));
            let analysis: Analysis = serde_json::from_value(params).map_err(|_| BAD)?;
            analysis.validate()?;
            Ok(Self::Analysis(analysis))
        }
    }

    fn execute(self, id: &str) -> Result<Value> {
        match self {
            Self::Analysis(a) => a.run(),
            Self::Matrix(m) => m.execute(),
            Self::Figure(v) => figure::execute(id, v),
            Self::Citation(v) => citation::execute(id, v),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Preview {
    dry_run: bool,
    parameters: Value,
}

pub fn prepare(lib: &Library, ws: &str, language: &str, id: &str, request: Value) -> Result<Value> {
    let instance = lib.workspace(ws)?.instance_id;
    let scoped = lib.for_workspace(ws, &instance);
    let (_, tool) = selected(&scoped, ws, language, id)?;
    let mut preview: Preview = serde_json::from_value(request).map_err(|_| BAD)?;
    if !preview.dry_run {
        return Err(Error::Invalid("预检要求 dry_run 为 true。"));
    }
    let example = preview.parameters.as_object().ok_or(BAD)?.is_empty();
    if example {
        preview.parameters = tool.example();
    }
    let fields = preview
        .parameters
        .as_object()
        .ok_or(BAD)?
        .keys()
        .cloned()
        .collect::<Vec<_>>();
    // Never execute a plan during preview, even for a built-in example.
    let _checked = Plan::parse(id, preview.parameters)?;
    scoped.workspace(ws)?;
    Ok(
        json!({"status":"prepared","tool_id":id,"language":"rust","dry_run":true,
        "executed":false,"dependency_status":"builtin","dependencies":[],"missing_runtime":[],
        "uses_example":example,"parameters":{"fields":fields},"validation":"input_only",
        "requires_human_review":true}),
    )
}

pub fn run(lib: &Library, ws: &str, language: &str, id: &str, parameters: Value) -> Result<Value> {
    let instance = lib.workspace(ws)?.instance_id;
    let scoped = lib.for_workspace(ws, &instance);
    selected(&scoped, ws, language, id)?;
    let mut result = Plan::parse(id, parameters)?.execute(id)?;
    scoped.workspace(ws)?;
    result["tool_id"] = json!(id);
    result["backend"] = json!("rust");
    result["requires_human_review"] = json!(true);
    Ok(result)
}
