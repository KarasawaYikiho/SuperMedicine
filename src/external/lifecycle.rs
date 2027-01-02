//! Optional, workspace-owned snapshots. A read of an old database is read-only.
//! The first successful write upgrades the original tables in its transaction.
use super::manifest::{MANIFEST_BYTES, SCRIPT_BYTES};
use super::{BAD, Error, Library, LibraryError, NOTICE, Result, Snapshot, sha256, valid_id};
use rusqlite::{Transaction, params};
use serde::Serialize;
use serde_json::{Value, json};
use std::path::Path;

type DbResult<T> = std::result::Result<T, LibraryError>;
const STALE: Error = Error::Invalid("工具已更改，请重新查看当前摘要和修订号后再试。");

pub(super) const TABLES: &str = "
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

fn modern(tx: &Transaction<'_>) -> DbResult<bool> {
    // Partial schemas cannot safely default a tool to enabled.
    let columns: i64 = tx.query_row(
        "SELECT (SELECT count(*) FROM pragma_table_info('external_tools') WHERE name IN ('enabled','revision'))
              + (SELECT count(*) FROM pragma_table_info('external_tool_events') WHERE name='revision')",
        [], |row| row.get(0))?;
    match columns {
        0 => Ok(false),
        3 => Ok(true),
        _ => Err(LibraryError::Integrity),
    }
}

fn upgrade(tx: &Transaction<'_>) -> DbResult<()> {
    if !modern(tx)? {
        tx.execute_batch(
            "ALTER TABLE external_tools ADD COLUMN enabled INTEGER NOT NULL DEFAULT 1 CHECK(enabled IN (0,1));
             ALTER TABLE external_tools ADD COLUMN revision TEXT NOT NULL DEFAULT ''
               CHECK(length(revision)=64 OR (enabled=1 AND revision=''));
             ALTER TABLE external_tool_events ADD COLUMN revision TEXT CHECK(length(revision)=64);"
        )?;
    }
    Ok(())
}

/// A reviewed snapshot and its installation lifetime are separate pins.
#[derive(Clone, Copy)]
pub struct Expected<'a> {
    pub digest: &'a str,
    pub revision: &'a str,
}

#[derive(Serialize, PartialEq)]
pub(super) struct State {
    language: String,
    id: String,
    digest: String,
    pub enabled: bool,
    pub revision: String,
}

fn fresh_revision() -> String {
    sha256(uuid::Uuid::new_v4().as_bytes())
}

fn valid_hash(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn states(tx: &Transaction<'_>, ws: &str, key: Option<(&str, &str)>) -> DbResult<Vec<State>> {
    if !tx.table_exists(None, "external_tools")? {
        return Ok(vec![]);
    }
    let fields = if modern(tx)? {
        "t.enabled,t.revision"
    } else {
        "1,''"
    };
    let selector = if key.is_some() {
        " AND language=?2 AND tool=?3"
    } else {
        " ORDER BY language,tool"
    };
    let mut stmt = tx.prepare(&format!(
        "SELECT language,tool,digest,w.instance_id,{fields} FROM external_tools t
         JOIN workspaces w ON w.id=t.workspace WHERE workspace=?1{selector}"
    ))?;
    let mut rows = match key {
        Some((lang, id)) => stmt.query([ws, lang, id])?,
        None => stmt.query([ws])?,
    };
    let mut data = vec![];
    while let Some(row) = rows.next()? {
        let language: String = row.get(0)?;
        let id: String = row.get(1)?;
        let digest: String = row.get(2)?;
        let enabled: i64 = row.get(4)?;
        let mut revision: String = row.get(5)?;
        if !valid_id(&id, &language) || !valid_hash(&digest) || !matches!(enabled, 0 | 1) {
            return Err(LibraryError::Integrity);
        }
        // Give legacy rows the same receipt before and after any other row's
        // migration. Every new installation, even of identical bytes, gets a nonce.
        if revision.is_empty() && enabled == 1 {
            let instance: String = row.get(3)?;
            revision = sha256(format!("legacy:{instance}:{language}:{id}:{digest}").as_bytes());
        } else if !valid_hash(&revision) {
            return Err(LibraryError::Integrity);
        }
        data.push(State {
            language,
            id,
            digest,
            enabled: enabled == 1,
            revision,
        });
    }
    Ok(data)
}

impl State {
    pub(super) fn current(&self, tx: &Transaction<'_>, ws: &str) -> DbResult<bool> {
        Ok(states(tx, ws, Some((&self.language, &self.id)))?.first() == Some(self))
    }

    pub(super) fn record(&self, tx: &Transaction<'_>, ws: &str, event: &str) -> DbResult<()> {
        upgrade(tx)?;
        tx.execute(
            "INSERT INTO external_tool_events(workspace,language,tool,digest,revision,event)
                    VALUES (?1,?2,?3,?4,?5,?6)",
            params![
                ws,
                self.language,
                self.id,
                self.digest,
                self.revision,
                event
            ],
        )?;
        tx.execute(
            "DELETE FROM external_tool_events WHERE workspace=?1 AND seq <= (
                SELECT seq FROM external_tool_events WHERE workspace=?1 ORDER BY seq DESC LIMIT 1 OFFSET 512
            )", [ws])?;
        Ok(())
    }

    fn receipt(&self, ws: &str, status: &str) -> Value {
        json!({"workspace_id":ws, "language":self.language, "tool_id":self.id,
               "digest":self.digest, "enabled":self.enabled, "revision":self.revision, "status":status, "warning":NOTICE})
    }
}

pub fn list(lib: &Library, ws: &str) -> Result<Value> {
    let data = lib.transaction(Some(ws), false, |tx| states(tx, ws, None))?;
    Ok(json!({"workspace_id":ws,"tools":data,"warning":NOTICE}))
}

pub(super) fn load(lib: &Library, ws: &str, language: &str, id: &str) -> Result<(Snapshot, State)> {
    if !valid_id(id, language) {
        return Err(BAD);
    }
    let (yaml, script, state) = lib
        .transaction(Some(ws), false, |tx| {
            let Some(state) = states(tx, ws, Some((language, id)))?.pop() else {
                return Ok(None);
            };
            let (yaml, script) = tx.query_row(
                "SELECT manifest,script FROM external_tools
                 WHERE workspace=?1 AND language=?2 AND tool=?3
                 AND length(manifest)<=?4 AND length(script)<=?5",
                params![ws, language, id, MANIFEST_BYTES, SCRIPT_BYTES],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            Ok(Some((yaml, script, state)))
        })?
        .ok_or(Error::Missing)?;
    let tool = Snapshot::load(yaml, script)?;
    if tool.digest != state.digest || tool.manifest.language != language || tool.manifest.id != id {
        return Err(LibraryError::Integrity.into());
    }
    Ok((tool, state))
}

pub fn show(lib: &Library, ws: &str, language: &str, id: &str) -> Result<Value> {
    let (tool, state) = load(lib, ws, language, id)?;
    Ok(
        json!({"workspace_id":ws,"manifest":tool.manifest,"digest":tool.digest,
              "enabled":state.enabled,"revision":state.revision,"warning":NOTICE}),
    )
}

pub fn import(lib: &Library, ws: &str, folder: &Path, expected_digest: &str) -> Result<Value> {
    let bound = lib.for_workspace(ws, &lib.workspace(ws)?.instance_id);
    let tool = Snapshot::inspect(folder)?;
    if tool.digest != expected_digest {
        return Err(super::CHANGED);
    }
    let m = &tool.manifest;
    let receipt = bound.transaction(Some(ws), true, |tx| {
        tx.execute_batch(TABLES)?;
        let existing = states(tx, ws, Some((&m.language, &m.id)))?.pop();
        let (state, event) = if let Some(state) = existing {
            if state.digest != tool.digest {
                return Ok(None);
            }
            let same: bool = tx.query_row(
                "SELECT manifest=?4 AND script=?5 FROM external_tools
                 WHERE workspace=?1 AND language=?2 AND tool=?3",
                params![ws, m.language, m.id, tool.yaml, tool.script],
                |row| row.get(0),
            )?;
            if !same {
                return Err(LibraryError::Integrity);
            }
            (state, "exists")
        } else {
            upgrade(tx)?;
            let revision = fresh_revision();
            tx.execute(
                "INSERT INTO external_tools
                 (workspace,language,tool,digest,manifest,script,revision)
                 VALUES (?1,?2,?3,?4,?5,?6,?7)",
                params![
                    ws,
                    m.language,
                    m.id,
                    tool.digest,
                    tool.yaml,
                    tool.script,
                    revision
                ],
            )?;
            let state = State {
                language: m.language.clone(),
                id: m.id.clone(),
                digest: tool.digest.clone(),
                enabled: true,
                revision,
            };
            (state, "imported")
        };
        state.record(tx, ws, event)?;
        Ok(Some(state.receipt(ws, event)))
    })?;
    receipt.ok_or(Error::Invalid(
        "该编号已导入其他版本，请核对后使用 external replace 替换。",
    ))
}

enum Change<'a> {
    SetEnabled(bool),
    Replace(&'a Path, &'a str),
    Remove,
}

fn change(
    lib: &Library,
    ws: &str,
    language: &str,
    id: &str,
    expected: Expected<'_>,
    change: Change<'_>,
) -> Result<Value> {
    let bound = lib.for_workspace(ws, &lib.workspace(ws)?.instance_id);
    let (mut tool, mut state) = load(&bound, ws, language, id)?;
    if state.digest != expected.digest || state.revision != expected.revision {
        return Err(STALE);
    }
    let event = match change {
        Change::SetEnabled(enabled) if enabled == state.enabled => "unchanged",
        Change::SetEnabled(true) => "enabled",
        Change::SetEnabled(false) => "disabled",
        Change::Replace(folder, new_digest) => {
            tool = Snapshot::inspect(folder)?;
            if tool.manifest.language != language || tool.manifest.id != id {
                return Err(Error::Invalid("新清单的语言和编号必须与已导入工具一致。"));
            }
            if tool.digest != new_digest {
                return Err(Error::Invalid(
                    "新清单或脚本已更改，请重新执行 external inspect 核对摘要。",
                ));
            }
            if tool.digest == expected.digest {
                "unchanged"
            } else {
                "replaced"
            }
        }
        Change::Remove => "removed",
    };
    bound
        .transaction(Some(ws), true, |tx| {
            // BEGIN IMMEDIATE serializes the compare, mutation and audit across
            // connections, including a racing import, preflight or run admission.
            if !state.current(tx, ws)? {
                return Ok(None);
            }
            if event == "unchanged" {
                return Ok(Some(state.receipt(ws, event)));
            }
            upgrade(tx)?;
            let changed = match change {
                Change::Remove => tx.execute(
                    "DELETE FROM external_tools WHERE workspace=?1 AND language=?2 AND tool=?3",
                    [ws, language, id],
                )?,
                Change::SetEnabled(enabled) => {
                    state.enabled = enabled;
                    state.revision = fresh_revision();
                    tx.execute(
                        "UPDATE external_tools SET enabled=?4,revision=?5
                            WHERE workspace=?1 AND language=?2 AND tool=?3",
                        params![ws, language, id, enabled, state.revision],
                    )?
                }
                Change::Replace(..) => {
                    state.digest = tool.digest;
                    state.revision = fresh_revision();
                    tx.execute(
                        "UPDATE external_tools SET digest=?4,manifest=?5,script=?6,revision=?7
                            WHERE workspace=?1 AND language=?2 AND tool=?3",
                        params![
                            ws,
                            language,
                            id,
                            state.digest,
                            tool.yaml,
                            tool.script,
                            state.revision
                        ],
                    )?
                }
            };
            if changed != 1 {
                return Err(LibraryError::Integrity);
            }
            state.record(tx, ws, event)?;
            Ok(Some(state.receipt(ws, event)))
        })?
        .ok_or(STALE)
}

pub fn set_enabled(
    lib: &Library,
    ws: &str,
    language: &str,
    id: &str,
    expected: Expected<'_>,
    enabled: bool,
) -> Result<Value> {
    change(lib, ws, language, id, expected, Change::SetEnabled(enabled))
}

pub fn replace(
    lib: &Library,
    ws: &str,
    language: &str,
    id: &str,
    expected: Expected<'_>,
    folder: &Path,
    digest: &str,
) -> Result<Value> {
    change(
        lib,
        ws,
        language,
        id,
        expected,
        Change::Replace(folder, digest),
    )
}

pub fn remove(
    lib: &Library,
    ws: &str,
    language: &str,
    id: &str,
    expected: Expected<'_>,
) -> Result<Value> {
    change(lib, ws, language, id, expected, Change::Remove)?;
    Ok(json!({"status":"removed","workspace_id":ws,"language":language,"tool_id":id}))
}
