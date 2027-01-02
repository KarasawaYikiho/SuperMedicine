//! Local CLI and terminal review for user-supplied Python and R tools.
//! Never expose discovery, inspect, import or execution as Web routes.
//! An imported script is **not sandboxed**: it runs as the current OS user.
mod discovery;
mod invocation;
mod lifecycle;
mod manifest;
mod process;
#[cfg(test)]
mod tests;

use crate::{
    app::{App, Error, Result},
    checksum::sha256,
    library::{Library, LibraryError},
};
pub use discovery::discover;
pub use invocation::Invocation;
pub use lifecycle::{Expected, import, list, remove, replace, set_enabled, show};
use lifecycle::{State, load};
#[cfg(test)]
use manifest::{MANIFEST_BYTES, SCRIPT_BYTES};
use manifest::{Snapshot, valid_id};
use serde_json::{Value, json};
use std::path::Path;

const BAD: Error =
    Error::Invalid("请检查工具清单、入口文件、语言和编号。仅支持独立的 Python 或 R 脚本。");
const CHANGED: Error = Error::Invalid("工具、工作区、运行环境或参数已更改，请重新预检并确认。");
const NOTICE: &str = "脚本以当前用户权限运行，可访问文件和网络。请先审阅脚本并自行安装所需依赖。";

/// Inspect a standalone tool directory without starting an interpreter.
pub fn inspect(folder: &Path) -> Result<Value> {
    let tool = Snapshot::inspect(folder)?;
    Ok(json!({"status":"ready","manifest":tool.manifest,"digest":tool.digest,"warning":NOTICE}))
}

struct Plan {
    bound: Library,
    tool: Snapshot,
    state: State,
    runtime: Option<std::path::PathBuf>,
    args: Vec<String>,
    approval: String,
    timeout_seconds: u64,
}

impl Plan {
    fn event(&self, ws: &str, event: &str) -> Result<()> {
        // Admission is atomic with the start event. Once admitted, execution
        // owns its reviewed bytes. Later edits cannot change the running job,
        // and its completion stays attached to the original revision.
        let recorded = self.bound.transaction(Some(ws), true, |tx| {
            if matches!(event, "prepared" | "started") && !self.state.current(tx, ws)? {
                return Ok(false);
            }
            self.state.record(tx, ws, event)?;
            Ok(true)
        })?;
        if !recorded {
            return Err(CHANGED);
        }
        Ok(())
    }

    fn build(
        app: &App,
        ws: &str,
        language: &str,
        id: &str,
        request: &Invocation,
        selected: Option<Expected<'_>>,
    ) -> Result<Self> {
        let workspace = app.library.workspace(ws)?;
        let bound = app.library.for_workspace(ws, &workspace.instance_id);
        let (tool, state) = load(&bound, ws, language, id)?;
        if !state.enabled {
            return Err(Error::Invalid("工具已停用，请先在本机命令行启用后再预检。"));
        }
        // load() verified both files and the installation state in one snapshot.
        // Compare with the user's selection before interpreting any arguments.
        // event() checks this same state again in the audit write transaction.
        if selected.is_some_and(|pin| pin.digest != tool.digest || pin.revision != state.revision) {
            return Err(CHANGED);
        }
        let args = request.arguments(&tool.manifest)?;
        let scope = format!(
            "workspaces/{ws}/tools/{language}/{id}/{}",
            tool.manifest.entrypoint
        );
        if let Err(err) = app.research.authorize_tool(&scope) {
            bound.transaction(Some(ws), true, |tx| {
                state.record(tx, ws, "denied")?;
                Ok(())
            })?;
            return Err(err.into());
        }
        let runtime = process::runtime(language);
        let identity = runtime.as_deref().map(process::identity).transpose()?;
        // Only the Python UMAP computation pays the cold-start cost of Numba.
        let timeout_seconds = match (language, id, request.check_dependencies) {
            ("python", "umap", false) => 180,
            _ => 30,
        };
        let approval = sha256(
            &serde_json::to_vec(&(
                "external-v3",
                ws,
                &workspace.instance_id,
                &tool.digest,
                &state.revision,
                request,
                &args,
                identity,
                timeout_seconds,
            ))
            .map_err(|_| Error::Internal)?,
        );
        Ok(Self {
            bound,
            tool,
            state,
            runtime,
            args,
            approval,
            timeout_seconds,
        })
    }
}

/// No command is run during preflight, including dependency probes.
pub fn prepare(
    app: &App,
    ws: &str,
    language: &str,
    id: &str,
    request: &Invocation,
) -> Result<Value> {
    preview(ws, Plan::build(app, ws, language, id, request, None)?)
}

/// Interactive clients must identify the installation shown to the user.
/// These fields do not become tool arguments or local execution credentials.
pub(crate) fn prepare_selected(
    app: &App,
    ws: &str,
    language: &str,
    id: &str,
    request: &Invocation,
    selected: Expected<'_>,
) -> Result<Value> {
    preview(
        ws,
        Plan::build(app, ws, language, id, request, Some(selected))?,
    )
}

fn preview(ws: &str, plan: Plan) -> Result<Value> {
    plan.event(ws, "prepared")?;
    let found = plan.runtime.is_some();
    let language = plan.tool.manifest.language.as_str();
    let id = plan.tool.manifest.id.as_str();
    let dependencies = &plan.tool.manifest.dependencies;
    Ok(
        json!({"status":"prepared","dry_run":true,"workspace_id":ws,"language":language,
        "tool_id":id,"digest":plan.tool.digest,"revision":plan.state.revision,"enabled":true,"dependencies":dependencies,"timeout_seconds":plan.timeout_seconds,
        "dependency_status":if !found {"missing_runtime"} else if dependencies.is_empty() {"none_declared"} else {"unchecked"},
        "missing_runtime":(!found).then_some(if language=="python" {"python"} else {"Rscript"}),
        "arguments":plan.args,"approval":found.then_some(plan.approval),"warning":NOTICE}),
    )
}

/// For explicit local CLI use only. The caller must require the user's
/// --allow-user-code in addition to the exact preflight approval.
pub async fn run(
    app: &App,
    ws: &str,
    language: &str,
    id: &str,
    request: &Invocation,
    approval: &str,
) -> Result<Value> {
    let plan = Plan::build(app, ws, language, id, request, None)?;
    if approval != plan.approval {
        plan.event(ws, "denied")?;
        return Err(CHANGED);
    }
    let runtime = plan
        .runtime
        .as_deref()
        .ok_or(Error::Invalid("未找到所需的本机运行环境。"))?;
    plan.event(ws, "started")?;
    let result = process::execute(
        runtime,
        &plan.tool,
        request,
        &plan.args,
        std::time::Duration::from_secs(plan.timeout_seconds),
    )
    .await;
    plan.event(
        ws,
        match &result {
            Ok(value) if value["status"] == "completed" => "completed",
            _ => "failed",
        },
    )?;
    let mut result = result?;
    result["revision"] = Value::String(plan.state.revision);
    Ok(result)
}
