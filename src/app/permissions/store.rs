//! Global to one native data directory. A read of a pre-migration database
//! has no side effects. Never consult legacy config, credentials or role files.
use super::{App, Error, Mode, Policy, Result, path};
use crate::{checksum::sha256, library::LibraryError};
use rusqlite::{Transaction, params};
use serde_json::{Value, json};
use std::path::Path;
use uuid::Uuid;

const INIT: &str = "
CREATE TABLE IF NOT EXISTS path_policy(
  id INTEGER PRIMARY KEY CHECK(id=1),
  mode TEXT NOT NULL CHECK(mode IN ('sandbox','conservative','full')),
  confirmed INTEGER NOT NULL CHECK(confirmed=(mode='full'))
) STRICT;
INSERT OR IGNORE INTO path_policy VALUES(1,'sandbox',0);
CREATE TABLE IF NOT EXISTS path_grants(
  path TEXT PRIMARY KEY NOT NULL, identity TEXT NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS path_tickets(
  path TEXT PRIMARY KEY NOT NULL, identity TEXT NOT NULL,
  digest TEXT NOT NULL, expires INTEGER NOT NULL
) STRICT;";
const MAX: usize = 64;
const LIMIT: Error = Error::Invalid("目录或待确认请求已达上限，请先撤销不再使用的授权。");
const INVALID: Error = Error::Invalid("目录与确认码不匹配，或确认码已失效。请重新在本机生成。");

fn snapshot(tx: &Transaction<'_>) -> DbResult<Policy> {
    if !tx.table_exists(None, "path_policy")? {
        if tx.table_exists(None, "path_grants")? || tx.table_exists(None, "path_tickets")? {
            return Err(LibraryError::Integrity);
        }
        return Ok(Policy {
            mode: Mode::Sandbox,
            roots: vec![],
        });
    }
    let (name, explicit): (String, i64) = tx.query_row(
        "SELECT mode,confirmed FROM path_policy WHERE id=1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let mode = Mode::parse(&name).map_err(|_| LibraryError::Integrity)?;
    if mode.name() != name || explicit != i64::from(mode == Mode::Full) {
        return Err(LibraryError::Integrity);
    }
    let mut stmt = tx.prepare("SELECT path,identity FROM path_grants ORDER BY path LIMIT 65")?;
    let mut rows = stmt.query([])?;
    let mut roots = Vec::new();
    while let Some(row) = rows.next()? {
        let text: String = row.get(0)?;
        let identity: String = row.get(1)?;
        let root = path::parse(&text, None).map_err(|_| LibraryError::Integrity)?;
        if roots.len() >= MAX
            || root.parent().is_none()
            || root.to_str() != Some(&text)
            || !identity
                .split_once(':')
                .is_some_and(|(a, b)| a.parse::<u64>().is_ok() && b.parse::<u64>().is_ok())
        {
            return Err(LibraryError::Integrity);
        }
        roots.push((root, identity));
    }
    Ok(Policy { mode, roots })
}

type DbResult<T> = std::result::Result<T, LibraryError>;

fn grant(tx: &Transaction<'_>, name: &str, identity: &str) -> DbResult<bool> {
    let changed = tx.execute(
        "INSERT INTO path_grants(path,identity) SELECT ?1,?2
        WHERE (SELECT count(*) FROM path_grants)<64 OR EXISTS(SELECT 1 FROM path_grants WHERE path=?1)
        ON CONFLICT(path) DO UPDATE SET identity=excluded.identity",
        params![name, identity],
    )?;
    if changed == 1 {
        tx.execute("DELETE FROM path_tickets WHERE path=?1", [name])?;
    }
    Ok(changed == 1)
}

impl App {
    pub(super) fn policy(&self) -> Result<Policy> {
        let policy = self.library.transaction(None, false, snapshot)?;
        if policy
            .roots
            .iter()
            .any(|(path, _)| path.starts_with(&self.data_root) || self.data_root.starts_with(path))
        {
            return Err(LibraryError::Integrity.into());
        }
        Ok(policy)
    }
    pub(super) fn save_mode(&self, mode: Mode) -> Result<Value> {
        Ok(self.library.transaction(None, true, |tx| {
            tx.execute_batch(INIT)?;
            tx.execute(
                "UPDATE path_policy SET mode=?1,confirmed=?2 WHERE id=1",
                params![mode.name(), mode == Mode::Full],
            )?;
            Ok(snapshot(tx)?.summary())
        })?)
    }
    pub(super) fn save_root(&self, root: &Path, identity: &str, prepare: bool) -> Result<Value> {
        let name = root.to_str().ok_or(path::BAD)?;
        self.library.transaction(None, true, |tx| {
            tx.execute_batch(INIT)?;
            tx.execute("DELETE FROM path_tickets WHERE expires<=unixepoch()", [])?;
            if !prepare {
                return if grant(tx, name, identity)? {
                    Ok(Some(snapshot(tx)?.summary()))
                } else {
                    Ok(None)
                };
            }
            let code = Uuid::new_v4().simple().to_string();
            let changed = tx.execute(
                "INSERT INTO path_tickets(path,identity,digest,expires)
                SELECT ?1,?2,?3,unixepoch()+300
                WHERE (SELECT count(*) FROM path_tickets)<64 OR EXISTS(SELECT 1 FROM path_tickets WHERE path=?1)
                ON CONFLICT(path) DO UPDATE SET identity=excluded.identity,digest=excluded.digest,expires=excluded.expires",
                params![name, identity, sha256(code.as_bytes())],
            )?;
            Ok((changed == 1).then(|| json!({
                "status":"pending", "code":code, "expires_in_seconds":300,
                "message":"请在同一数据目录的工作台输入原目录和一次性确认码。请勿转发确认码。"
            })))
        })?.ok_or(LIMIT)
    }
    pub(super) fn redeem(&self, root: &Path, code: &str) -> Result<Value> {
        use rusqlite::OptionalExtension;
        if code.len() != 32 || !code.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err(INVALID);
        }
        let name = root.to_str().ok_or(path::BAD)?;
        self.library.transaction(None, true, |tx| {
            if !tx.table_exists(None, "path_tickets")? {
                return Ok(Err(INVALID));
            }
            let found: Option<String> = tx
                .query_row(
                    "SELECT identity FROM path_tickets WHERE path=?1 AND digest=?2
                AND expires>unixepoch() AND expires<=unixepoch()+300",
                    params![name, sha256(code.as_bytes())],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(id) = found else {
                return Ok(Err(INVALID));
            };
            Ok(if grant(tx, name, &id)? {
                Ok(snapshot(tx)?.summary())
            } else {
                Err(LIMIT)
            })
        })?
    }
    pub(super) fn remove_root(&self, root: &Path) -> Result<Value> {
        let name = root.to_str().ok_or(path::BAD)?;
        Ok(self.library.transaction(None, true, |tx| {
            tx.execute_batch(INIT)?;
            let a = tx.execute("DELETE FROM path_grants WHERE path=?1", [name])?;
            let b = tx.execute("DELETE FROM path_tickets WHERE path=?1", [name])?;
            let mut value = snapshot(tx)?.summary();
            value["changed"] = json!(a + b > 0);
            Ok(value)
        })?)
    }
}
