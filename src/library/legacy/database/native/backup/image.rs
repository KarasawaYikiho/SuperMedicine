//! Sanitize a private SQLite image before allowing any bytes to reach disk.
use super::super::{MAX_IMAGE, Reader, hex, schema, verify};
use super::{
    CHANGE, Checked, Entry, FAILED, INVALID, Output, PRIVATE, RESEARCH, Result, Store, sha256,
};
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::io::Seek;

// Invalid as either a sealed or a plaintext key, including on older clients.
// An explicitly keyless profile must remain distinguishable from a locked one.
const OMITTED: &str = "SuperMedicine backup key omitted";

fn snapshot(data: &mut Checked, writable: bool) -> Result<Connection> {
    data.file.rewind().map_err(|_| CHANGE)?;
    let mut stream = Reader {
        file: &mut data.file,
        hash: Sha256::new(),
    };
    let db = if writable {
        schema::backup_image(&mut stream, data.len as usize)
    } else {
        schema::image(&mut stream, data.len as usize)
    }
    .map_err(|_| INVALID)?;
    if hex(&stream.hash.finalize()) != data.digest {
        return Err(CHANGE);
    }
    Ok(db)
}

// Older libraries have none of these tables. Partial or renamed extensions
// cannot be treated as an empty sandbox. Reject custom analytical indexes
// and statistics that might retain old samples of credentials or grants.
fn permissions(db: &Connection, store: &Store) -> rusqlite::Result<bool> {
    let extra: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM main.sqlite_schema
          WHERE name GLOB 'sqlite_stat*' OR
          (type='index' AND sql IS NOT NULL AND tbl_name COLLATE NOCASE
             IN ('providers','path_grants','path_tickets','path_policy')))",
        [],
        |r| r.get(0),
    )?;
    if extra {
        return Err(rusqlite::Error::InvalidQuery);
    }
    if store.application == RESEARCH.application {
        let unknown: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM main.sqlite_schema WHERE type='table'
             AND name NOT IN ('providers','selection','research_runs','research_events'))",
            [],
            |r| r.get(0),
        )?;
        return if unknown {
            Err(rusqlite::Error::InvalidQuery)
        } else {
            Ok(false)
        };
    }
    let n: i64 = db.query_row(
        "SELECT count(*) FROM main.sqlite_schema WHERE name COLLATE NOCASE
         IN ('path_grants','path_tickets','path_policy')",
        [],
        |r| r.get(0),
    )?;
    if n == 0 {
        return Ok(false);
    }
    if n != 3 {
        return Err(rusqlite::Error::InvalidQuery);
    }
    for (table, columns) in [
        ("path_policy", "id,mode,confirmed"),
        ("path_grants", "path,identity"),
        ("path_tickets", "path,identity,digest,expires"),
    ] {
        let compatible: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_list WHERE schema='main' AND name=?1
               AND type='table' AND strict=1 AND
               (SELECT group_concat(name,',' ORDER BY cid) FROM pragma_table_xinfo(?1))=?2)",
            [table, columns],
            |r| r.get(0),
        )?;
        if !compatible {
            return Err(rusqlite::Error::InvalidQuery);
        }
    }
    Ok(true)
}

fn clean(db: &Connection, store: &Store, paths: bool) -> rusqlite::Result<bool> {
    let free: i64 = db.pragma_query_value(None, "freelist_count", |r| r.get(0))?;
    if free != 0 {
        return Ok(false);
    }
    if store.application == RESEARCH.application {
        db.query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM main.providers WHERE key NOT IN ('',?1))",
            [OMITTED],
            |r| r.get(0),
        )
    } else if paths {
        db.query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM main.path_grants)
              AND NOT EXISTS(SELECT 1 FROM main.path_tickets)
              AND (SELECT count(*) FROM main.path_policy)=1
              AND EXISTS(SELECT 1 FROM main.path_policy WHERE id=1 AND mode='sandbox' COLLATE BINARY AND confirmed=0)",
             [],|r|r.get(0))
    } else {
        Ok(true)
    }
}

pub(super) fn export(store: &'static Store, data: &mut Checked, out: &mut Output) -> Result<Entry> {
    let mut db = snapshot(data, true)?;
    let paths = permissions(&db, store).map_err(|_| PRIVATE)?;
    if store.application == RESEARCH.application {
        db.execute("UPDATE main.providers SET key=?1 WHERE key<>''", [OMITTED])
            .map_err(|_| PRIVATE)?;
    } else if paths {
        db.execute_batch(
            "DELETE FROM main.path_grants; DELETE FROM main.path_tickets;
             DELETE FROM main.path_policy;
             INSERT INTO main.path_policy(id,mode,confirmed) VALUES(1,'sandbox',0);",
        )
        .map_err(|_| PRIVATE)?;
    }
    // Rebuild in RAM, including if the source had previously freed pages.
    db.execute_batch("VACUUM;").map_err(|_| PRIVATE)?;
    if !clean(&db, store, paths).map_err(|_| PRIVATE)?
        || verify(&db, store).map_err(|_| FAILED)?.as_ref() != Some(&data.counts)
    {
        return Err(PRIVATE);
    }
    let bytes = db.serialize("main").map_err(|_| FAILED)?;
    if bytes.len() as u64 > MAX_IMAGE {
        return Err(FAILED);
    }
    out.write(store.file, &bytes)?;
    Ok(Entry::new(store, bytes.len() as u64, sha256(&bytes)))
}

pub(super) fn validate(store: &'static Store, data: &mut Checked) -> Result<Entry> {
    let mut db = snapshot(data, false)?;
    let paths = permissions(&db, store).map_err(|_| PRIVATE)?;
    if !clean(&db, store, paths).map_err(|_| PRIVATE)? {
        return Err(PRIVATE);
    }
    if store.application == RESEARCH.application || paths {
        cleared_space(&mut db)?;
    }
    Ok(Entry::new(store, data.len, data.digest.clone()))
}

// A zero freelist is insufficient: an in-place update with secure_delete
// disabled may leave a former key on a live page. Ask bundled SQLite for
// the relevant leaf and overflow pages. Do not compare a second VACUUM's
// bytes: index layouts can differ across SQLite versions. Interior rowid
// pages contain routing keys only. An empty grants/tickets index is itself
// a leaf, and must not retain an authorized path either.
fn cleared_space(db: &mut Connection) -> Result<()> {
    let pages = {
        let mut stmt = db
            .prepare(
                "SELECT pageno,pagetype='overflow',ncell,unused
             FROM dbstat('main') WHERE pagetype IN ('leaf','overflow') AND name IN (
               SELECT name FROM main.sqlite_schema
               WHERE (type='table' AND name IN ('providers','path_policy'))
                  OR tbl_name IN ('path_grants','path_tickets'))",
            )
            .map_err(|_| PRIVATE)?;
        stmt.query_map([], |r| {
            Ok((
                r.get::<_, usize>(0)?,
                r.get::<_, bool>(1)?,
                r.get::<_, usize>(2)?,
                r.get::<_, usize>(3)?,
            ))
        })
        .map_err(|_| PRIVATE)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|_| PRIVATE)?
    };
    let size: usize = db
        .pragma_query_value(None, "page_size", |r| r.get(0))
        .map_err(|_| PRIVATE)?;
    let image = db.serialize("main").map_err(|_| PRIVATE)?;
    if !(512..=65536).contains(&size)
        || !size.is_power_of_two()
        || pages.is_empty()
        || image.get(20) != Some(&0)
    {
        return Err(PRIVATE);
    }
    for (number, overflow, cells, unused) in pages {
        let end = number.checked_mul(size).ok_or(PRIVATE)?;
        let page = image
            .get(end.checked_sub(size).ok_or(PRIVATE)?..end)
            .ok_or(PRIVATE)?;
        let space = if overflow {
            page.get(size.checked_sub(unused).ok_or(PRIVATE)?..)
        } else {
            // SQLite leaf header (8 bytes), then 2 bytes per cell pointer.
            // Freshly rebuilt rowid leaves have no freeblocks or fragments.
            if !matches!(page[0], 10 | 13)
                || page[1..3] != [0, 0]
                || page[7] != 0
                || cells > size / 2
                || unused > size
            {
                return Err(PRIVATE);
            }
            let start = 8 + cells * 2;
            page.get(start..start + unused)
        }
        .ok_or(PRIVATE)?;
        if space.iter().any(|&b| b != 0) {
            return Err(PRIVATE);
        }
    }
    Ok(())
}
