//! Native tool preferences belong to a workspace, never to the standalone
//! analysis or figure services. Membership in workspace_tools is preserved
//! for older readers. Both the snapshot and its change event commit with it.
use super::{Error, Library, Result, TOOLS, Tool, Value, json, language_filter, lookup};
use crate::{checksum::sha256, library::LibraryError};
use rusqlite::{Transaction, params};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

#[cfg(test)]
mod tests;

type DbResult<T> = std::result::Result<T, LibraryError>;
type States = BTreeMap<String, State>;
const VERSION: &str = env!("CARGO_PKG_VERSION");
pub(super) const STALE: Error = Error::Invalid("工具状态已更改，请刷新工作区工具设置后重试。");
const TABLES: &str = "
CREATE TABLE IF NOT EXISTS workspace_tool_settings (
    workspace TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    tool TEXT NOT NULL, name TEXT NOT NULL, version TEXT NOT NULL,
    enabled INTEGER NOT NULL CHECK(enabled IN (0,1)),
    preview_only INTEGER NOT NULL CHECK(preview_only IN (0,1)),
    revision TEXT NOT NULL CHECK(length(revision)=64),
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    PRIMARY KEY(workspace,tool)
) STRICT;
CREATE TABLE IF NOT EXISTS workspace_tool_events (
    seq INTEGER PRIMARY KEY,
    workspace TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    tool TEXT NOT NULL, version TEXT NOT NULL,
    event TEXT NOT NULL CHECK(event IN ('added','enabled','disabled','configured')),
    enabled INTEGER NOT NULL CHECK(enabled IN (0,1)),
    preview_only INTEGER NOT NULL CHECK(preview_only IN (0,1)),
    revision TEXT NOT NULL CHECK(length(revision)=64),
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
) STRICT;
CREATE INDEX IF NOT EXISTS workspace_tool_events_by_workspace ON workspace_tool_events(workspace,seq);";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Configuration {
    pub expected_revision: String,
    pub enabled: bool,
    pub preview_only: bool,
}

#[derive(PartialEq)]
pub(super) struct State {
    pub enabled: bool,
    pub preview_only: bool,
    pub revision: String,
    recorded_name: Option<String>,
    recorded_version: Option<String>,
    created_at: Option<String>,
    updated_at: Option<String>,
}

impl State {
    fn view(&self, tool: &Tool) -> Value {
        json!({"id":tool.id,"name":tool.name,"language":"rust","version":VERSION,
          "enabled":self.enabled,"preview_only":self.preview_only,"revision":self.revision,
          "recorded_name":self.recorded_name,"recorded_version":self.recorded_version,
          "created_at":self.created_at,"updated_at":self.updated_at})
    }

    pub(super) fn expose(&self, mut entry: Value) -> Value {
        entry["enabled"] = json!(self.enabled);
        entry["preview_only"] = json!(self.preview_only);
        entry["revision"] = json!(self.revision);
        entry
    }

    pub(super) fn recheck(&self, lib: &Library, ws: &str, id: &str) -> Result<()> {
        if current(lib, ws)?.get(id) != Some(self) {
            return Err(STALE);
        }
        Ok(())
    }
}

fn has_schema(tx: &Transaction<'_>) -> DbResult<bool> {
    let tables: i64 = tx.query_row(
        "SELECT count(*) FROM sqlite_schema WHERE type='table' AND name IN ('workspace_tool_settings','workspace_tool_events')",
        [],|row|row.get(0))?;
    match tables {
        0 => Ok(false),
        2 => Ok(true),
        _ => Err(LibraryError::Integrity),
    }
}

fn read(tx: &Transaction<'_>, ws: &str) -> DbResult<States> {
    let instance: String = tx.query_row(
        "SELECT instance_id FROM workspaces WHERE id=?1",
        [ws],
        |row| row.get(0),
    )?;
    let mut query = tx.prepare("SELECT tool FROM workspace_tools WHERE workspace=?1")?;
    let mut enabled = query
        .query_map([ws], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<BTreeSet<_>>>()?;
    let mut states = States::new();
    if has_schema(tx)? {
        // A recorded configuration that disappears must never fall back to
        // the permissive original membership-only format.
        let orphan: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM workspace_tool_events e
               WHERE e.workspace=?1 AND NOT EXISTS (
                 SELECT 1 FROM workspace_tool_settings s
                 WHERE s.workspace=e.workspace AND s.tool=e.tool))",
            [ws],
            |row| row.get(0),
        )?;
        if orphan {
            return Err(LibraryError::Integrity);
        }
        let mut query = tx.prepare(
            "SELECT tool,enabled,preview_only,revision,name,version,created_at,updated_at
            FROM workspace_tool_settings WHERE workspace=?1",
        )?;
        let mut rows = query.query([ws])?;
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            let active: i64 = row.get(1)?;
            let preview: i64 = row.get(2)?;
            let revision: String = row.get(3)?;
            if !matches!(active, 0 | 1)
                || !matches!(preview, 0 | 1)
                || enabled.remove(&id) != (active == 1)
                || revision.len() != 64
                || !revision.bytes().all(|v| v.is_ascii_hexdigit())
            {
                return Err(LibraryError::Integrity);
            }
            states.insert(
                id,
                State {
                    enabled: active == 1,
                    preview_only: preview == 1,
                    revision,
                    recorded_name: Some(row.get(4)?),
                    recorded_version: Some(row.get(5)?),
                    created_at: Some(row.get(6)?),
                    updated_at: Some(row.get(7)?),
                },
            );
        }
    }
    // Original installations have no recorded name, version or timestamp.
    // Do not invent that metadata or mutate the database during a read.
    for id in enabled {
        let revision = sha256(format!("legacy-native:{instance}:{id}").as_bytes());
        states.insert(
            id,
            State {
                enabled: true,
                preview_only: false,
                revision,
                recorded_name: None,
                recorded_version: None,
                created_at: None,
                updated_at: None,
            },
        );
    }
    Ok(states)
}

pub(super) fn current(lib: &Library, ws: &str) -> Result<States> {
    Ok(lib.transaction(Some(ws), false, |tx| read(tx, ws))?)
}

pub fn states(lib: &Library, ws: &str) -> Result<Value> {
    let saved = current(lib, ws)?;
    let tools: Vec<_> = TOOLS
        .iter()
        .filter_map(|t| saved.get(t.id).map(|s| s.view(t)))
        .collect();
    Ok(json!({"workspace_id":ws,"language":"rust","tools":tools}))
}

pub fn state(lib: &Library, ws: &str, language: &str, id: &str) -> Result<Value> {
    language_filter(Some(language))?;
    let (index, tool) = lookup(id)?;
    let mut output = current(lib, ws)?.get(id).ok_or(Error::Missing)?.view(tool);
    // Settings stay readable while execution is disabled.
    let mut catalog = super::entry((index, tool));
    for name in ["description", "category", "example"] {
        output[name] = catalog[name].take();
    }
    output["workspace_id"] = json!(ws);
    Ok(output)
}

// Only catalog metadata and booleans reach SQLite. Neither parameters nor
// file paths, examples, result content or script data enter these tables.
fn save(
    tx: &Transaction<'_>,
    ws: &str,
    tool: &Tool,
    enabled: bool,
    preview: bool,
    event: &str,
) -> DbResult<()> {
    let rev = sha256(uuid::Uuid::new_v4().as_bytes());
    if enabled {
        tx.execute("INSERT INTO workspace_tools(workspace,tool) VALUES(?1,?2) ON CONFLICT(workspace,tool) DO NOTHING",[ws,tool.id])?;
    } else {
        tx.execute(
            "DELETE FROM workspace_tools WHERE workspace=?1 AND tool=?2",
            [ws, tool.id],
        )?;
    }
    tx.execute("INSERT INTO workspace_tool_settings(workspace,tool,name,version,enabled,preview_only,revision)
          VALUES (?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(workspace,tool) DO UPDATE SET
          name=excluded.name,version=excluded.version,enabled=excluded.enabled,preview_only=excluded.preview_only,
          revision=excluded.revision,updated_at=excluded.updated_at",
          params![ws,tool.id,tool.name,VERSION,enabled,preview,rev])?;
    tx.execute("INSERT INTO workspace_tool_events(workspace,tool,version,event,enabled,preview_only,revision)
          VALUES (?1,?2,?3,?4,?5,?6,?7)",params![ws,tool.id,VERSION,event,enabled,preview,rev])?;
    tx.execute("DELETE FROM workspace_tool_events WHERE workspace=?1 AND seq <=
          (SELECT seq FROM workspace_tool_events WHERE workspace=?1 ORDER BY seq DESC LIMIT 1 OFFSET 512)", [ws])?;
    Ok(())
}

pub(super) fn add(lib: &Library, ws: &str, ids: &BTreeSet<&str>) -> Result<Vec<&'static str>> {
    let tools = ids
        .iter()
        .map(|id| lookup(id).map(|(_, t)| t))
        .collect::<Result<Vec<_>>>()?;
    lib.transaction(Some(ws), true, |tx| {
        let saved = read(tx, ws)?;
        // An old add request must never undo an explicit disable, even as
        // part of a batch containing previously unseen actions.
        if tools
            .iter()
            .any(|t| saved.get(t.id).is_some_and(|s| !s.enabled))
        {
            return Ok(None);
        }
        let mut added = Vec::new();
        for tool in tools {
            if !saved.contains_key(tool.id) {
                if added.is_empty() {
                    tx.execute_batch(TABLES)?;
                }
                save(tx, ws, tool, true, false, "added")?;
                added.push(tool.id);
            }
        }
        Ok(Some(added))
    })?
    .ok_or(Error::Invalid(
        "所选工具已被停用，请先查看当前修订号并在工具设置中重新启用。",
    ))
}

pub fn configure(
    lib: &Library,
    ws: &str,
    language: &str,
    id: &str,
    change: Configuration,
) -> Result<Value> {
    language_filter(Some(language))?;
    let (_, tool) = lookup(id)?;
    lib.transaction(Some(ws), true, |tx| {
        let Some(existing) = read(tx, ws)?.remove(id) else {
            return Ok(None);
        };
        if existing.revision != change.expected_revision {
            return Ok(None);
        }
        let event = match (existing.enabled, change.enabled) {
            (true, false) => "disabled",
            (false, true) => "enabled",
            _ if existing.preview_only != change.preview_only => "configured",
            _ => "unchanged",
        };
        let mut out = if event == "unchanged" {
            existing.view(tool)
        } else {
            tx.execute_batch(TABLES)?;
            save(tx, ws, tool, change.enabled, change.preview_only, event)?;
            read(tx, ws)?
                .get(id)
                .ok_or(LibraryError::Integrity)?
                .view(tool)
        };
        out["workspace_id"] = json!(ws);
        out["status"] = json!(if event == "unchanged" {
            "unchanged"
        } else {
            "updated"
        });
        Ok(Some(out))
    })?
    .ok_or(STALE)
}

pub fn history(lib: &Library, ws: &str, id: Option<&str>, limit: usize) -> Result<Value> {
    if let Some(id) = id {
        lookup(id)?;
    }
    if !(1..=512).contains(&limit) {
        return Err(Error::Invalid("历史记录条数须在 1 至 512 之间。"));
    }
    let events = lib.transaction(Some(ws), false, |tx| {
        if !has_schema(tx)? {
            return Ok(vec![]);
        }
        let mut query = tx.prepare(
            "SELECT seq,tool,event,version,enabled,preview_only,revision,created_at
             FROM workspace_tool_events WHERE workspace=?1 AND (?2 IS NULL OR tool=?2)
             ORDER BY seq DESC LIMIT ?3",
        )?;
        let rows = query.query_map(params![ws, id, limit], |r| {
            Ok(json!({
                "seq":r.get::<_,i64>(0)?, "id":r.get::<_,String>(1)?,
                "event":r.get::<_,String>(2)?, "version":r.get::<_,String>(3)?,
                "enabled":r.get::<_,bool>(4)?, "preview_only":r.get::<_,bool>(5)?,
                "revision":r.get::<_,String>(6)?, "created_at":r.get::<_,String>(7)?
            }))
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })?;
    Ok(json!({"workspace_id":ws,"language":"rust","events":events}))
}
