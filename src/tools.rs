//! Workspace selections and preview restrictions reference built-in identifiers.
//! All code and examples are compiled into this application. Discovery,
//! validation and execution never accept a directory, interpreter or script.
mod catalog;
mod cluster;
mod lifecycle;
pub use lifecycle::{Configuration, configure, history, state, states};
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

pub fn initialize(lib: &Library, ws: &str) -> Result<Value> {
    // The schema is created alongside the workspace. Initializing again must
    // neither clear existing choices nor implicitly enable tools.
    let current = lifecycle::current(lib, ws)?;
    Ok(
        json!({"status":"initialized","workspace":ws,"language":"rust",
        "enabled":TOOLS.iter().filter(|tool| current.get(tool.id).is_some_and(|s|s.enabled)).count(),
        "available":TOOLS.len()}),
    )
}

pub fn list(lib: &Library, ws: &str, language: Option<&str>) -> Result<Value> {
    language_filter(language)?;
    let current = lifecycle::current(lib, ws)?;
    let tools: Vec<_> = TOOLS
        .iter()
        .enumerate()
        .filter_map(|(i, tool)| {
            current
                .get(tool.id)
                .filter(|s| s.enabled)
                .map(|s| s.expose(entry((i, tool))))
        })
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
    let imported = lifecycle::add(lib, ws, &ids)?;
    Ok(json!({"status":"imported","workspace":ws,"language":"rust",
        "imported":imported,"enabled":ids,"added_count":imported.len()}))
}

fn selected(
    lib: &Library,
    ws: &str,
    language: &str,
    id: &str,
) -> Result<(usize, &'static Tool, lifecycle::State)> {
    language_filter(Some(language))?;
    let (index, tool) = lookup(id)?;
    let state = lifecycle::current(lib, ws)?
        .remove(id)
        .filter(|s| s.enabled)
        .ok_or(Error::Invalid("请先在当前工作区启用此工具。"))?;
    Ok((index, tool, state))
}

pub fn show(lib: &Library, ws: &str, language: &str, id: &str) -> Result<Value> {
    let (index, tool, state) = selected(lib, ws, language, id)?;
    Ok(state.expose(entry((index, tool))))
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
    expected_revision: Option<String>,
}

pub fn prepare(lib: &Library, ws: &str, language: &str, id: &str, request: Value) -> Result<Value> {
    let instance = lib.workspace(ws)?.instance_id;
    let scoped = lib.for_workspace(ws, &instance);
    let (_, tool, state) = selected(&scoped, ws, language, id)?;
    let mut preview: Preview = serde_json::from_value(request).map_err(|_| BAD)?;
    if preview
        .expected_revision
        .as_ref()
        .is_some_and(|r| r != &state.revision)
    {
        return Err(lifecycle::STALE);
    }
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
    state.recheck(&scoped, ws, id)?;
    Ok(
        json!({"preview_only":state.preview_only,"revision":state.revision,"status":"prepared","tool_id":id,"language":"rust","dry_run":true,
        "executed":false,"dependency_status":"builtin","dependencies":[],"missing_runtime":[],
        "uses_example":example,"parameters":{"fields":fields},"validation":"input_only",
        "requires_human_review":true}),
    )
}

pub fn run(lib: &Library, ws: &str, language: &str, id: &str, parameters: Value) -> Result<Value> {
    run_checked(lib, ws, language, id, parameters, None)
}

pub(crate) fn run_checked(
    lib: &Library,
    ws: &str,
    language: &str,
    id: &str,
    parameters: Value,
    expected_revision: Option<&str>,
) -> Result<Value> {
    let instance = lib.workspace(ws)?.instance_id;
    let scoped = lib.for_workspace(ws, &instance);
    let (_, _, state) = selected(&scoped, ws, language, id)?;
    if expected_revision.is_some_and(|revision| revision != state.revision) {
        return Err(lifecycle::STALE);
    }
    if state.preview_only {
        return Err(Error::Invalid("当前工作区将此工具设为仅预检，不可执行。"));
    }
    let plan = Plan::parse(id, parameters)?;
    // A concurrent change during validation must not admit the old plan.
    // Do not keep the workspace database locked while calculating.
    state.recheck(&scoped, ws, id)?;
    let mut result = plan.execute(id)?;
    state.recheck(&scoped, ws, id)?;
    result["revision"] = json!(state.revision);
    result["tool_id"] = json!(id);
    result["backend"] = json!("rust");
    result["requires_human_review"] = json!(true);
    Ok(result)
}
