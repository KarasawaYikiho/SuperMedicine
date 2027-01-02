//! Local CLI and terminal review for user-supplied Python and R tools.
//! Never expose discovery, inspect, import or execution as Web routes.
//! An imported script is **not sandboxed**: it runs as the current OS user.
mod discovery;
mod invocation;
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
use manifest::{MANIFEST_BYTES, SCRIPT_BYTES, Snapshot, valid_id};
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};
use std::path::Path;

const BAD: Error =
    Error::Invalid("请检查工具清单、入口文件、语言和编号。仅支持独立的 Python 或 R 脚本。");
const CHANGED: Error = Error::Invalid("工具、工作区、运行环境或参数已更改，请重新预检并确认。");
const NOTICE: &str = "脚本以当前用户权限运行，可访问文件和网络。请先审阅脚本并自行安装所需依赖。";

// Optional storage is created atomically only on an explicit import. Existing
// databases and the Rust-only workspace_tools catalog remain untouched on read.
const TABLES: &str = "
CREATE TABLE IF NOT EXISTS external_tools (
  workspace TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
  language TEXT NOT NULL CHECK(language IN ('python','r')),
  tool TEXT NOT NULL, digest TEXT NOT NULL CHECK(length(digest)=64),
  manifest BLOB NOT NULL CHECK(length(manifest) BETWEEN 1 AND 262144),
  script BLOB NOT NULL CHECK(length(script) BETWEEN 1 AND 2097152),
  PRIMARY KEY(workspace,language,tool)
) STRICT;
CREATE TABLE IF NOT EXISTS external_tool_events (
  seq INTEGER PRIMARY KEY, workspace TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
  language TEXT NOT NULL, tool TEXT NOT NULL, digest TEXT NOT NULL,
  event TEXT NOT NULL, created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
) STRICT;";

/// Inspect a standalone tool directory without starting an interpreter.
pub fn inspect(folder: &Path) -> Result<Value> {
    let tool = Snapshot::inspect(folder)?;
    Ok(json!({"status":"ready","manifest":tool.manifest,"digest":tool.digest,"warning":NOTICE}))
}

fn record(
    tx: &rusqlite::Transaction<'_>,
    ws: &str,
    tool: &Snapshot,
    event: &str,
) -> rusqlite::Result<()> {
    tx.execute("INSERT INTO external_tool_events(workspace,language,tool,digest,event) VALUES (?1,?2,?3,?4,?5)",
        params![ws, tool.manifest.language, tool.manifest.id, tool.digest, event])?;
    tx.execute(
        "DELETE FROM external_tool_events WHERE workspace=?1 AND seq <= (
        SELECT seq FROM external_tool_events WHERE workspace=?1 ORDER BY seq DESC LIMIT 1 OFFSET 512
    )",
        [ws],
    )?;
    Ok(())
}

pub fn import(lib: &Library, ws: &str, folder: &Path, expected_digest: &str) -> Result<Value> {
    let workspace = lib.workspace(ws)?;
    let bound = lib.for_workspace(ws, &workspace.instance_id);
    let tool = Snapshot::inspect(folder)?;
    if tool.digest != expected_digest {
        return Err(CHANGED);
    }
    let m = &tool.manifest;
    let added = bound.transaction(Some(ws), true, |tx| {
        tx.execute_batch(TABLES)?;
        let count = tx.execute("INSERT INTO external_tools(workspace,language,tool,digest,manifest,script)
            VALUES (?1,?2,?3,?4,?5,?6) ON CONFLICT(workspace,language,tool) DO NOTHING",
            params![ws, m.language, m.id, tool.digest, tool.yaml, tool.script])?;
        if count == 0 {
            let same: bool = tx.query_row("SELECT digest=?4 FROM external_tools WHERE workspace=?1 AND language=?2 AND tool=?3",
                params![ws, m.language, m.id, tool.digest], |r| r.get(0))?;
            if !same { return Ok(None); }
        }
        record(tx, ws, &tool, if count == 1 { "imported" } else { "exists" })?;
        Ok(Some(count == 1))
    })?.ok_or(Error::Invalid("该编号已导入其他版本，请使用新的工具编号。"))?;
    Ok(
        json!({"workspace_id":ws, "language":m.language, "tool_id":m.id, "digest":tool.digest,
        "status":if added { "imported" } else { "exists" }, "warning":NOTICE}),
    )
}

pub fn list(lib: &Library, ws: &str) -> Result<Value> {
    Ok(lib.transaction(Some(ws), false, |tx| {
        let mut data = Vec::new();
        if tx.table_exists(None, "external_tools")? {
            let mut stmt = tx.prepare("SELECT language,tool,digest FROM external_tools WHERE workspace=?1 ORDER BY language,tool")?;
            let mut rows = stmt.query([ws])?;
            while let Some(row) = rows.next()? {
                let (lang, id, digest): (String, String, String) = (row.get(0)?, row.get(1)?, row.get(2)?);
                if !valid_id(&id, &lang) || digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(LibraryError::Integrity);
                }
                data.push(json!({"language":lang,"id":id,"digest":digest}));
            }
        }
        Ok(json!({"workspace_id":ws,"tools":data,"warning":NOTICE}))
    })?)
}

fn load(lib: &Library, ws: &str, language: &str, id: &str) -> Result<Snapshot> {
    if !valid_id(id, language) {
        return Err(BAD);
    }
    let (yaml, script, digest): (Vec<u8>, Vec<u8>, String) = lib.transaction(Some(ws), false, |tx| {
        if !tx.table_exists(None, "external_tools")? { return Ok(None); }
        Ok(tx.query_row("SELECT manifest,script,digest FROM external_tools
            WHERE workspace=?1 AND language=?2 AND tool=?3 AND length(manifest)<=?4 AND length(script)<=?5",
            params![ws, language, id, MANIFEST_BYTES, SCRIPT_BYTES], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?)
    })?.ok_or(Error::Missing)?;
    let tool = Snapshot::load(yaml, script)?;
    if tool.digest != digest || tool.manifest.language != language || tool.manifest.id != id {
        return Err(LibraryError::Integrity.into());
    }
    Ok(tool)
}

pub fn show(lib: &Library, ws: &str, language: &str, id: &str) -> Result<Value> {
    let tool = load(lib, ws, language, id)?;
    Ok(json!({"workspace_id":ws,"manifest":tool.manifest,"digest":tool.digest,"warning":NOTICE}))
}

pub fn remove(lib: &Library, ws: &str, language: &str, id: &str, digest: &str) -> Result<Value> {
    let workspace = lib.workspace(ws)?;
    let bound = lib.for_workspace(ws, &workspace.instance_id);
    let tool = load(&bound, ws, language, id)?;
    if tool.digest != digest {
        return Err(CHANGED);
    }
    bound.transaction(Some(ws),true, |tx| {
        let changed = tx.execute("DELETE FROM external_tools WHERE workspace=?1 AND language=?2 AND tool=?3 AND digest=?4",
            params![ws, language, id, digest])?;
        if changed != 1 { return Err(LibraryError::ConfirmationMismatch); }
        record(tx,ws,&tool,"removed")?;
        Ok(())
    })?;
    Ok(json!({"status":"removed","workspace_id":ws,"language":language,"tool_id":id}))
}

struct Plan {
    bound: Library,
    tool: Snapshot,
    runtime: Option<std::path::PathBuf>,
    args: Vec<String>,
    approval: String,
    timeout_seconds: u64,
}

impl Plan {
    fn event(&self, ws: &str, event: &str) -> Result<()> {
        Ok(self.bound.transaction(Some(ws), true, |tx| {
            record(tx, ws, &self.tool, event)?;
            Ok(())
        })?)
    }

    fn build(app: &App, ws: &str, language: &str, id: &str, request: &Invocation) -> Result<Self> {
        let workspace = app.library.workspace(ws)?;
        let bound = app.library.for_workspace(ws, &workspace.instance_id);
        let tool = load(&bound, ws, language, id)?;
        let args = request.arguments(&tool.manifest)?;
        let scope = format!(
            "workspaces/{ws}/tools/{language}/{id}/{}",
            tool.manifest.entrypoint
        );
        if let Err(err) = app.research.authorize_tool(&scope) {
            bound.transaction(Some(ws), true, |tx| {
                record(tx, ws, &tool, "denied")?;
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
                "external-v2",
                ws,
                &workspace.instance_id,
                &tool.digest,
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
    let plan = Plan::build(app, ws, language, id, request)?;
    plan.event(ws, "prepared")?;
    let found = plan.runtime.is_some();
    let dependencies = &plan.tool.manifest.dependencies;
    Ok(
        json!({"status":"prepared","dry_run":true,"workspace_id":ws,"language":language,
        "tool_id":id,"digest":plan.tool.digest,"dependencies":dependencies,"timeout_seconds":plan.timeout_seconds,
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
    let plan = Plan::build(app, ws, language, id, request)?;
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
    result
}
