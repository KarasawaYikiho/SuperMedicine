use std::{
    fs::{self, File},
    io::Read,
    path::Path,
    time::Duration,
};

use rusqlite::{Connection, OpenFlags, TransactionBehavior};

use super::{LibraryError, Result};

const APPLICATION_ID: i64 = 0x534d4c42; // SMLB
const VERSION: i64 = 2;

fn linked(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const REPARSE_POINT: u32 = 0x400;
        meta.file_attributes() & REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

pub(super) fn directory(path: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(path).map_err(|_| LibraryError::SourceUnavailable)?;
    if linked(&metadata) || !metadata.is_dir() {
        return Err(LibraryError::SourceUnavailable);
    }
    Ok(())
}

pub(super) fn read(path: &Path, max: usize) -> Result<Vec<u8>> {
    let unavailable = |_| LibraryError::SourceUnavailable;
    let metadata = fs::symlink_metadata(path).map_err(unavailable)?;
    if linked(&metadata) || !metadata.is_file() {
        return Err(LibraryError::SourceUnavailable);
    }
    if metadata.len() > max as u64 {
        return Err(LibraryError::InvalidSize);
    }
    let file = File::open(path).map_err(unavailable)?;
    if !file.metadata().map_err(unavailable)?.is_file() {
        return Err(LibraryError::SourceUnavailable);
    }
    let mut bytes = Vec::new();
    file.take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(unavailable)?;
    if bytes.is_empty() || bytes.len() > max {
        return Err(LibraryError::InvalidSize);
    }
    Ok(bytes)
}

/// Prepare all required projections, including covering indexes, without
/// scanning blobs or traversing the entire local corpus during diagnostics.
pub(super) fn health(db: &Connection) -> Result<()> {
    let app: i64 = db.query_row("PRAGMA application_id", [], |r| r.get(0))?;
    let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if (app, version) != (APPLICATION_ID, VERSION) {
        return Err(LibraryError::Incompatible);
    }
    let fk: bool = db.query_row("PRAGMA foreign_keys", [], |r| r.get(0))?;
    let unusual: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type IN ('view','trigger'))",
        [],
        |row| row.get(0),
    )?;
    if !fk || unusual {
        return Err(LibraryError::Integrity);
    }
    db.prepare(
        "SELECT w.id,w.instance_id,w.display_name,w.created_at,
         p.workspace,p.id,p.title,p.format,p.imported_at,p.updated_at,p.pages,p.status,
         p.authors,p.doi,p.pmid,p.notes,p.tags,o.workspace,o.paper,o.content,
         pg.workspace,pg.paper,pg.number,pg.body,pg.digest,c.id,c.workspace,c.paper,
         c.page,c.start,c.end_offset,c.words,t.workspace,t.term,t.chunk,t.frequency,
         n.id,n.owner,n.title,n.summary,n.tags,n.revision,n.updated_at,
         a.id,a.workspace,a.run_id,a.summary,a.created_at,pref.key,pref.value,
         j.id,j.content,j.created_at,wt.workspace,wt.tool,
         r.key,r.workspace,r.kind,r.instruction,r.bundle,r.digest,r.revision,r.created_at,r.confirmed_at
         FROM workspaces w,papers p,originals o,pages pg,chunks c INDEXED BY chunk_lengths,
         postings t INDEXED BY postings_by_chunk,notes n,activity a,preferences pref,
         journal j,workspace_tools wt,recommendations r INDEXED BY recommendations_by_request LIMIT 0",
    )
    .map_err(|_| LibraryError::Integrity)?;
    db.prepare(
        "SELECT id,workspace,template,title,fields,revision,updated_at
                FROM study_records INDEXED BY records_by_workspace LIMIT 0",
    )
    .map_err(|_| LibraryError::Integrity)?;
    super::bookmarks::health(db)?;
    super::chat_archives::health(db)?;
    super::note_sources::health(db)?;
    Ok(())
}

pub(super) fn open(root: &Path) -> Result<Connection> {
    if root.as_os_str().is_empty() {
        return Err(LibraryError::Storage);
    }
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .recursive(true)
        .create(root)
        .map_err(|_| LibraryError::Storage)?;
    directory(root).map_err(|_| LibraryError::Storage)?;
    let root = root.canonicalize().map_err(|_| LibraryError::Storage)?;
    for suffix in ["", "-journal", "-wal", "-shm"] {
        match fs::symlink_metadata(root.join(format!("library.sqlite3{suffix}"))) {
            Ok(meta) if linked(&meta) || !meta.is_file() => return Err(LibraryError::Storage),
            Ok(_) => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(_) => return Err(LibraryError::Storage),
        }
    }
    let file = root.join("library.sqlite3");
    let flags = OpenFlags::SQLITE_OPEN_CREATE
        | OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let mut db = Connection::open_with_flags(file, flags)?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.execute_batch(
        "PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL;
         PRAGMA trusted_schema=OFF; PRAGMA secure_delete=ON; PRAGMA temp_store=MEMORY;",
    )?;
    {
        // Do not initialize or migrate a colliding database on filename alone.
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let app: i64 = tx.query_row("PRAGMA application_id", [], |r| r.get(0))?;
        let version: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        match (app, version) {
            (0, 0) => {
                let count: i64 =
                    tx.query_row("SELECT count(*) FROM sqlite_schema", [], |r| r.get(0))?;
                if count != 0 {
                    return Err(LibraryError::Incompatible);
                }
                tx.execute_batch(include_str!("schema.sql"))?;
                tx.pragma_update(None, "application_id", APPLICATION_ID)?;
            }
            (APPLICATION_ID, 1) => (),
            (APPLICATION_ID, VERSION) => (),
            _ => return Err(LibraryError::Incompatible),
        }
        // Keep the original schema as the v1 baseline. A colliding table or a
        // failed health check rolls back the schema and version together.
        if version < 2 {
            tx.execute_batch(include_str!("records.sql"))?;
            tx.pragma_update(None, "user_version", VERSION)?;
        }
        super::bookmarks::install(&tx)?;
        health(&tx)?;
        crate::journal::logs::install(&tx)?;
        tx.commit()?;
    }
    Ok(db)
}
