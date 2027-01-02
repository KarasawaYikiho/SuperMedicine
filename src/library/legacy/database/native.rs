//! Read both native files before any normal startup code can initialize them.
//! SQLite sees one bounded private snapshot at a time. Only schema checks,
//! aggregate counts and fixed status labels leave this module.
use super::{
    Library, SIDECARS, State, absolute, check_neighbors, hex, layout, open, schema, source,
    unchanged,
};
use rusqlite::Connection;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, Read, Seek},
    path::Path,
};

mod backup;
#[cfg(test)]
mod tests;

const MAX_IMAGE: u64 = 256 * 1024 * 1024;

struct Store {
    file: &'static str,
    application: [u8; 4],
    version: u32,
    ddl: &'static str,
    tables: &'static [&'static str],
}

const LIBRARY: Store = Store {
    file: "library.sqlite3",
    application: *b"SMLB",
    version: 2,
    ddl: concat!(
        include_str!("../../schema.sql"),
        "\n",
        include_str!("../../records.sql")
    ),
    tables: &["workspaces", "papers", "notes", "study_records", "journal"],
};
const RESEARCH: Store = Store {
    file: "research.sqlite3",
    application: *b"SMRS",
    version: 1,
    ddl: include_str!("../../../research/schema.sql"),
    tables: &["providers", "research_runs", "research_events"],
};

#[derive(Clone, Copy)]
enum Issue {
    Missing,
    Unavailable,
    Sidecars,
    Wal,
    Oversize,
    Changed,
    Schema,
    Old,
    Damaged,
    Truncated,
    Unchecked,
}
use Issue::*;
type Check<T> = std::result::Result<T, Issue>;

impl Issue {
    fn report(self) -> Value {
        let (state, message) = match self {
            Missing => ("missing", "未找到数据库文件。"),
            Unavailable => (
                "unavailable",
                "文件不可读、正在使用或路径包含不安全的链接。",
            ),
            Sidecars => (
                "sidecars",
                "检测到 WAL、SHM 或回滚日志。正常关闭程序后核对整个目录，保留所有旁路文件。",
            ),
            Wal => (
                "wal_mode",
                "数据库使用 WAL 模式，无法单凭主文件确认副本完整。请核对完整备份。",
            ),
            Oversize => ("too_large", "文件超过 256 MiB，未执行内存检查。"),
            Changed => (
                "changed",
                "检查期间文件发生变化或读取不完整，请关闭程序后重试。",
            ),
            Schema => (
                "unsupported_schema",
                "数据库标识、版本或结构不匹配，请核对来源和程序版本。",
            ),
            Old => (
                "older_schema",
                "检测到旧版资料库，尚未升级。请先备份完整目录。",
            ),
            Damaged => ("damaged", "SQLite 结构或完整性检查失败，请核对备份。"),
            Truncated => ("truncated", "文件为空或长度不完整，请核对原件。"),
            Unchecked => (
                "unchecked",
                "无法完成只读检查，请关闭程序并检查可用内存与读取权限。",
            ),
        };
        json!({"inspection":state,"message":message,"counts":null})
    }
}

fn access_error(reason: &str) -> Issue {
    if reason == SIDECARS {
        Sidecars
    } else {
        Unavailable
    }
}

struct Reader<'a> {
    file: &'a mut File,
    hash: Sha256,
}

impl Read for Reader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.file.read(buf)?;
        self.hash.update(&buf[..n]);
        Ok(n)
    }
}

struct Checked {
    file: File,
    len: u64,
    digest: String,
    counts: Value,
}

fn inspect(root: &Path, store: &Store) -> Check<Checked> {
    let path = root.join(store.file);
    check_neighbors(&path).map_err(access_error)?;
    if !source::exists(&path).map_err(|_| Unavailable)? {
        return Err(Missing);
    }
    let mut file = open(&path).map_err(access_error)?;
    let len = file.metadata().map_err(|_| Unavailable)?.len();
    if len < 100 {
        return Err(Truncated);
    }
    let mut header = [0; 100];
    file.read_exact(&mut header).map_err(|_| Changed)?;
    if &header[..16] != b"SQLite format 3\0" || header[68..72] != store.application {
        return Err(Schema);
    }
    if header[18..20] == [2, 2] {
        return Err(Wal);
    }
    if len > MAX_IMAGE {
        return Err(Oversize);
    }
    match layout(&header, len, MAX_IMAGE) {
        State::Checked => (),
        State::Truncated => return Err(Truncated),
        State::TooLarge => return Err(Oversize),
        _ => return Err(Damaged),
    }
    let version = u32::from_be_bytes(header[60..64].try_into().unwrap());
    if version != store.version {
        return Err(if version == 1 && store.version == 2 {
            Old
        } else {
            Schema
        });
    }
    file.rewind().map_err(|_| Changed)?;
    let mut reader = Reader {
        file: &mut file,
        hash: Sha256::new(),
    };
    let db = schema::image(&mut reader, len as usize).map_err(|_| Unchecked)?;
    let digest = hex(&reader.hash.finalize());
    let counts = verify(&db, store)
        .map_err(|error| {
            use rusqlite::{Error, ErrorCode};
            match error {
                Error::InvalidQuery => Damaged,
                Error::SqliteFailure(error, _)
                    if matches!(
                        error.code,
                        ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase
                    ) =>
                {
                    Damaged
                }
                _ => Unchecked,
            }
        })?
        .ok_or(Schema)?;
    Ok(Checked {
        file,
        len,
        digest,
        counts,
    })
}

// Compare the shipped core DDL against metadata inside SQLite. Never prepare
// SQL copied from the input. Optional native extensions may add real tables
// and indexes, but views, triggers and virtual tables are not native storage.
fn verify(db: &Connection, store: &Store) -> rusqlite::Result<Option<Value>> {
    let app: u32 = db.pragma_query_value(None, "application_id", |row| row.get(0))?;
    let version: u32 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
    let mut foreign_objects = db.prepare(
        "SELECT 1 FROM main.sqlite_schema WHERE type NOT IN ('table','index') OR rootpage<=0",
    )?;
    if app.to_be_bytes() != store.application
        || version != store.version
        || foreign_objects.exists([])?
    {
        return Ok(None);
    }
    let expected = Connection::open_in_memory()?;
    expected.execute_batch(store.ddl)?;
    let mut definitions = expected.prepare(
        "SELECT type,name,tbl_name,replace(sql,char(13),'') FROM sqlite_schema WHERE sql IS NOT NULL",
    )?;
    let mut matches = db.prepare(
        "SELECT 1 FROM main.sqlite_schema WHERE type=?1 AND name=?2 AND tbl_name=?3
            AND replace(sql,char(13),'')=?4",
    )?;
    let mut rows = definitions.query([])?;
    while let Some(row) = rows.next()? {
        if !matches.exists([
            row.get_ref(0)?,
            row.get_ref(1)?,
            row.get_ref(2)?,
            row.get_ref(3)?,
        ])? {
            return Ok(None);
        }
    }
    // Bookmarks were introduced after the v2 core. Check optional extensions
    // when present without installing them into an earlier v2 snapshot.
    if store.application == LIBRARY.application {
        let healthy = if db.table_exists(None, "paper_bookmarks")? {
            crate::library::storage::health(db)
        } else {
            crate::library::chat_archives::health(db)
                .and_then(|()| crate::library::note_sources::health(db))
        };
        if healthy.is_err() {
            return Ok(None);
        }
    }
    let ok = db.query_row("PRAGMA quick_check(1)", [], |row| {
        Ok(matches!(row.get_ref(0)?.as_str(), Ok("ok")))
    })?;
    if !ok || db.prepare("PRAGMA foreign_key_check")?.exists([])? {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let mut counts = json!({});
    for &table in store.tables {
        let n: i64 = db.query_row(&format!("SELECT count(*) FROM main.{table}"), [], |row| {
            row.get(0)
        })?;
        counts[table] = json!(n);
    }
    Ok(Some(counts))
}

fn finish(root: &Path, store: &Store, result: Check<Checked>) -> Value {
    match result {
        Err(issue) => issue.report(),
        Ok(snapshot) => {
            let path = root.join(store.file);
            if let Err(reason) = unchanged(&path, &snapshot.file, snapshot.len, &snapshot.digest) {
                return if reason == SIDECARS {
                    Sidecars
                } else {
                    Changed
                }
                .report();
            }
            let no_counted_rows = store
                .tables
                .iter()
                .all(|&table| snapshot.counts[table] == 0);
            let mut result = json!({"inspection":"checked","schema_version":store.version,
                "counts":snapshot.counts,"no_counted_rows":no_counted_rows});
            if no_counted_rows {
                result["message"] =
                    json!("本库统计项均为零。换机时请核对原设备，确认此库是否由首次启动时新建。");
            }
            result
        }
    }
}

impl Library {
    /// Diagnose only the supplied directory. No config, repair, migrations,
    /// default data directory or persistent database connection is involved.
    pub fn inspect_native_data(root: &Path) -> Value {
        let root = match absolute(root).and_then(|path| {
            source::directory(&path)
                .map(|exists| (path, exists))
                .map_err(|_| super::INVALID)
        }) {
            Ok((path, true)) => path,
            Ok((_, false)) => {
                return json!({"status":"error","inspection":"missing_directory","message":"未找到指定的数据目录。","library":null,"research":null});
            }
            Err(_) => {
                return json!({"status":"error","inspection":"unsafe_directory","message":"请指定可读的本机数据目录，不可使用链接或父目录跳转。","library":null,"research":null});
            }
        };
        // Keep both source handles through inspection, then recheck names,
        // file identities, sidecars and content before publishing counts.
        let library = inspect(&root, &LIBRARY);
        let research = inspect(&root, &RESEARCH);
        let library = finish(&root, &LIBRARY, library);
        let research = finish(&root, &RESEARCH, research);
        let (inspection, message) = match (
            library["inspection"].as_str(),
            research["inspection"].as_str(),
        ) {
            (Some("checked"), Some("checked")) => (
                "checked",
                "两个数据库均通过只读检查。请与原设备的记录数量核对。",
            ),
            (Some("missing"), Some("missing")) => {
                ("missing_both", "未找到两个原生数据库，请核对数据目录。")
            }
            (Some("missing"), _) => (
                "missing_library",
                "缺少 library.sqlite3。请在启动前核对原设备的完整数据目录。",
            ),
            (_, Some("missing")) => (
                "missing_research",
                "缺少 research.sqlite3。请在启动前核对原设备的完整数据目录。",
            ),
            _ => (
                "unverified",
                "未能完整核验两个数据库，请查看各库的检查结果。",
            ),
        };
        json!({"status":if inspection=="checked"{"ok"}else{"error"},"inspection":inspection,"message":message,"library":library,"research":research})
    }
}
