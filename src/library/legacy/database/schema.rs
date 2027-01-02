//! Match the five tables in the old Python Database.SCHEMA_SQL before
//! counting rows. Unknown objects, names and SQL never enter diagnostics.
use rusqlite::{Connection, Result, config::DbConfig};
use serde_json::{Value, json};
use std::io::Read;

const TABLES: &[(&str, &[&str])] = &[
    (
        "users",
        &["id", "username", "email", "created_at", "updated_at"],
    ),
    ("sessions", &["id", "data", "created_at", "updated_at"]),
    (
        "agents",
        &["id", "name", "state", "created_at", "updated_at"],
    ),
    (
        "plugins",
        &[
            "id",
            "name",
            "version",
            "config",
            "enabled",
            "created_at",
            "updated_at",
        ],
    ),
    ("migrations", &["version", "name", "applied_at"]),
];

fn matches(db: &Connection) -> Result<bool> {
    // Do not prepare a query against a view, external virtual table, or
    // unexpected application database. Internal autoindexes have no SQL.
    let valid: bool = db.query_row(
        "SELECT (SELECT application_id FROM pragma_application_id)=0 AND
            (SELECT count(*) FROM sqlite_schema WHERE type='table')=5 AND
            NOT EXISTS(SELECT 1 FROM sqlite_schema WHERE
                NOT ((type='table' AND rootpage>0) OR (type='index' AND sql IS NULL)))",
        [],
        |r| r.get(0),
    )?;
    if !valid {
        return Ok(false);
    }
    for &(table, expected) in TABLES {
        let mut columns = db.prepare(
            "SELECT name,type,\"notnull\",pk,hidden FROM pragma_table_xinfo(?1) ORDER BY cid",
        )?;
        let mut rows = columns.query([table])?;
        for (index, &name) in expected.iter().enumerate() {
            let Some(row) = rows.next()? else {
                return Ok(false);
            };
            let storage = match (table, name) {
                ("migrations", "version") => "INTEGER",
                (_, "created_at" | "updated_at" | "applied_at") => "TIMESTAMP",
                (_, "enabled") => "BOOLEAN",
                _ => "TEXT",
            };
            let required = matches!(name, "username" | "name" | "data" | "state" | "config");
            if row.get::<_, String>(0)? != name
                || !row.get::<_, String>(1)?.eq_ignore_ascii_case(storage)
                || row.get::<_, bool>(2)? != required
                || row.get::<_, i64>(3)? != i64::from(index == 0)
                || row.get::<_, i64>(4)? != 0
            {
                return Ok(false);
            }
        }
        if rows.next()?.is_some() {
            return Ok(false);
        }
    }
    // A composite or partial key is not the original username constraint.
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_index_list('users') i
         WHERE i.\"unique\"=1 AND i.partial=0 AND i.origin='u'
           AND (SELECT count(*) FROM pragma_index_xinfo(i.name) WHERE key=1)=1
           AND EXISTS(SELECT 1 FROM pragma_index_xinfo(i.name)
                      WHERE key=1 AND name='username' AND coll='BINARY'))",
        [],
        |r| r.get(0),
    )
}

// No SQLite handle ever sees a source path. Disable views, triggers and
// schema trust before opening the read-only snapshot.
pub(super) fn image(stream: impl Read, len: usize) -> Result<Connection> {
    let db = private_image(stream, len, true)?;
    db.execute_batch("PRAGMA query_only=ON;")?;
    Ok(db)
}

// Only the backup sanitizer edits a disposable RAM copy. No source path is
// registered with SQLite, even for a failed or interrupted export.
pub(super) fn backup_image(stream: impl Read, len: usize) -> Result<Connection> {
    let db = private_image(stream, len, false)?;
    db.execute_batch(
        "PRAGMA journal_mode=MEMORY; PRAGMA secure_delete=ON; PRAGMA foreign_keys=ON;",
    )?;
    Ok(db)
}

fn private_image(stream: impl Read, len: usize, read_only: bool) -> Result<Connection> {
    let mut db = Connection::open_in_memory()?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER, false)?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_VIEW, false)?;
    db.deserialize_read_exact("main", stream, len, read_only)?;
    db.execute_batch("PRAGMA temp_store=MEMORY;")?;
    Ok(db)
}

// Only the old Python format is known to retain WAL flags on clean shutdown.
// Normalize its private pager flags after ruling out sidecars. Backups always
// use the unmodified source bytes.
pub(super) fn inspect(bytes: &[u8]) -> Result<Option<Value>> {
    let stream = bytes[..18].chain(&[1, 1][..]).chain(&bytes[20..]);
    let db = image(stream, bytes.len())?;
    if !matches(&db)? {
        return Ok(None);
    }
    let integrity: String = db.query_row("PRAGMA integrity_check(1)", [], |r| r.get(0))?;
    if integrity != "ok" {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let mut counts = json!({});
    for &(table, _) in TABLES {
        let count: i64 = db.query_row(&format!("SELECT count(*) FROM main.{table}"), [], |r| {
            r.get(0)
        })?;
        counts[table] = json!(count);
    }
    Ok(Some(counts))
}
