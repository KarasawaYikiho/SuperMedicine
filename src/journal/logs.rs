//! Session reports are logical views over the same size-limited local journal.
//! The immutable source and event are selected by the application. Manual text
//! never controls either field and a report name is never passed to the OS.
mod legacy;
#[cfg(test)]
mod tests;

use super::{Error, Library, Result, Transaction, field, params, preference, put, redact};
use rusqlite::Row;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

pub const JOURNAL: &str = "research.log";
const MANUAL: &str = "LOG_MANUAL_ENTRY";
const OLD: &str = "legacy-native";
const HIGH_WATER: &str = "journal-high-water";
static SESSION: LazyLock<String> =
    LazyLock::new(|| format!("launch-{}", uuid::Uuid::new_v4().simple()));

// Existing journal rows retain their IDs, timestamps and content. Rows without
// this extension are read as legacy-native. Older clients may still append them.
pub(crate) fn install(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS journal_details (
        id INTEGER PRIMARY KEY REFERENCES journal(id) ON DELETE CASCADE,
        session TEXT NOT NULL, level TEXT NOT NULL,
        event TEXT NOT NULL, source TEXT NOT NULL, origin TEXT NOT NULL, module TEXT,
        import_key TEXT UNIQUE, bytes INTEGER NOT NULL CHECK(bytes>0)
    ) STRICT;
    CREATE INDEX IF NOT EXISTS journal_by_session ON journal_details(session,id);",
    )?;
    tx.prepare(
        "SELECT id,session,level,event,source,origin,module,import_key,bytes
        FROM journal_details INDEXED BY journal_by_session LIMIT 0",
    )
    .map_err(|_| Error::Integrity)?;
    Ok(())
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    Cli,
    Web,
    Tui,
    Native,
    Legacy,
}
impl Origin {
    pub fn name(self) -> &'static str {
        match self {
            Self::Cli => "cli",
            Self::Web => "web",
            Self::Tui => "tui",
            Self::Native => "native",
            Self::Legacy => "legacy",
        }
    }
}

fn level(raw: &str) -> Result<&'static str> {
    match raw.to_ascii_uppercase().as_str() {
        "DEBUG" | "TRACE" => Ok("DEBUG"),
        "INFO" | "INFORMATION" => Ok("INFO"),
        "WARNING" | "WARN" => Ok("WARN"),
        "ERROR" => Ok("ERROR"),
        "CRITICAL" => Ok("CRITICAL"),
        "SUCCESS" | "OK" => Ok("SUCCESS"),
        _ => Err(Error::InvalidLog),
    }
}
fn identifier(text: &str) -> Result<&str> {
    if text.is_empty()
        || text.len() > 128
        || text.starts_with('.')
        || text.contains("..")
        || !text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
        || redact(text) != text
    {
        return Err(Error::InvalidLog);
    }
    Ok(text)
}
fn event(text: &str) -> Result<&str> {
    if text.len() > 96
        || !text.starts_with(|c: char| c.is_ascii_uppercase())
        || !text
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        || crate::research::sensitive_input(text)
    {
        return Err(Error::InvalidLog);
    }
    Ok(text)
}
pub fn name(session: &str) -> String {
    format!("session-{session}.json")
}

#[derive(Default, Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Filter {
    pub session_id: Option<String>,
    pub level: Option<String>,
    pub source: Option<String>,
    pub event: Option<String>,
}
impl Filter {
    pub fn file(&self) -> String {
        self.session_id
            .as_deref()
            .map(name)
            .unwrap_or_else(|| JOURNAL.to_owned())
    }
    pub fn select_file(&mut self, file: &str) -> Result<()> {
        if file == JOURNAL {
            return Ok(());
        }
        if self.session_id.is_some() {
            return Err(Error::InvalidLog);
        }
        let session = file
            .strip_prefix("session-")
            .and_then(|s| s.strip_suffix(".json"))
            .ok_or(Error::InvalidLog)?;
        self.session_id = Some(identifier(session)?.to_owned());
        Ok(())
    }
    pub fn normalized(&self) -> Result<Self> {
        Ok(Self {
            session_id: self
                .session_id
                .as_deref()
                .map(identifier)
                .transpose()?
                .map(str::to_owned),
            level: self
                .level
                .as_deref()
                .map(level)
                .transpose()?
                .map(str::to_owned),
            source: self
                .source
                .as_deref()
                .map(identifier)
                .transpose()?
                .map(str::to_owned),
            event: self
                .event
                .as_deref()
                .map(event)
                .transpose()?
                .map(str::to_owned),
        })
    }
}

#[derive(Debug, Serialize, Clone)]
pub struct Entry {
    pub id: i64,
    pub created_at: String,
    pub session_id: String,
    pub level: String,
    pub event: String,
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub module: Option<String>,
    pub origin: Origin,
    pub message: String,
}
impl Entry {
    pub fn line(&self) -> String {
        format!("[{}]{}: {}", self.level, self.event, self.message)
    }
    pub fn display(&self) -> String {
        let source = if self.origin == Origin::Legacy {
            let module = self
                .module
                .as_deref()
                .filter(|m| *m != self.source)
                .map(|m| format!("/{m}"))
                .unwrap_or_default();
            format!("旧版未核验/{}{module}", self.source)
        } else {
            self.source.clone()
        };
        format!(
            "{}  ·  {}  ·  {}  ·  {}",
            self.line(),
            self.created_at,
            self.session_id,
            source
        )
    }
    fn bytes(&self) -> usize {
        self.created_at.len()
            + self.session_id.len()
            + self.level.len()
            + self.event.len()
            + self.source.len()
            + self.module.as_ref().map_or(0, String::len)
            + self.origin.name().len()
            + self.message.len()
            + 32
    }
    fn validate(&self) -> Result<()> {
        identifier(&self.session_id)?;
        identifier(&self.source)?;
        self.module.as_deref().map(identifier).transpose()?;
        event(&self.event)?;
        if self.level != level(&self.level)?
            || self.message.is_empty()
            || self.message.chars().count() > 10_000
            || !legacy::valid_time(&self.created_at)
            || (self.origin != Origin::Legacy && self.event != MANUAL)
        {
            return Err(Error::InvalidLog);
        }
        Ok(())
    }
    fn read(row: &Row<'_>) -> Result<Self> {
        let origin = match row.get::<_, String>(6)?.as_str() {
            "cli" => Origin::Cli,
            "web" => Origin::Web,
            "tui" => Origin::Tui,
            "native" => Origin::Native,
            "legacy" => Origin::Legacy,
            _ => return Err(Error::Integrity),
        };
        let entry = Self {
            id: row.get(0)?,
            created_at: row.get(1)?,
            session_id: row.get(2)?,
            level: row.get(3)?,
            event: row.get(4)?,
            source: row.get(5)?,
            module: row.get(8)?,
            origin,
            message: redact(&row.get::<_, String>(7)?),
        };
        entry.validate().map_err(|_| Error::Integrity)?;
        Ok(entry)
    }
}

#[derive(Debug, Serialize)]
pub struct Page {
    pub entries: Vec<Entry>,
    pub cursor: i64,
    pub more: bool,
}
impl Page {
    pub fn text(&self) -> String {
        self.entries
            .iter()
            .map(Entry::display)
            .collect::<Vec<_>>()
            .join("\n")
    }
}
#[derive(Debug, Serialize)]
pub struct Report {
    pub file: String,
    pub session_id: String,
    pub entry_count: i64,
    pub created_at: String,
    pub updated_at: String,
}

fn maximum(tx: &Transaction<'_>) -> Result<i64> {
    let last: i64 = tx.query_row("SELECT coalesce(max(id),0) FROM journal", [], |r| r.get(0))?;
    Ok(last.max(preference(tx, HIGH_WATER, 0)?))
}
pub(super) fn trim(tx: &Transaction<'_>, limit: i64) -> Result<()> {
    put(tx, HIGH_WATER, maximum(tx)?)?;
    tx.execute(
        "DELETE FROM journal WHERE id IN (SELECT id FROM (
      SELECT j.id,SUM(coalesce(d.bytes,length(CAST(j.content AS BLOB))+26))
      OVER (ORDER BY j.id DESC) AS total FROM journal j LEFT JOIN journal_details d ON d.id=j.id
      ) WHERE total>?1)",
        [limit],
    )?;
    Ok(())
}
fn insert(tx: &Transaction<'_>, row: &mut Entry, id: i64, key: Option<&str>) -> Result<()> {
    row.validate()?;
    tx.execute(
        "INSERT INTO journal(id,created_at,content) VALUES (?1,?2,?3)",
        params![id, row.created_at, row.message],
    )?;
    tx.execute(
        "INSERT INTO journal_details(id,session,level,event,source,origin,import_key,bytes,module)
        VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        params![
            id,
            row.session_id,
            row.level,
            row.event,
            row.source,
            row.origin.name(),
            key,
            row.bytes(),
            row.module
        ],
    )?;
    row.id = id;
    Ok(())
}

const READ: &str = "FROM journal j LEFT JOIN journal_details d ON d.id=j.id
    WHERE (?1 IS NULL OR coalesce(d.session,'legacy-native')=?1)
      AND (?2 IS NULL OR coalesce(d.level,'INFO')=?2)
      AND (?3 IS NULL OR coalesce(d.source,'manual')=?3)
      AND (?4 IS NULL OR coalesce(d.event,'LOG_MANUAL_ENTRY')=?4)";

impl Library {
    pub fn append_log(
        &self,
        message: &str,
        session_id: Option<&str>,
        severity: &str,
        origin: Origin,
    ) -> Result<Entry> {
        if origin == Origin::Legacy {
            return Err(Error::InvalidLog);
        }
        let mut row = Entry {
            id: 0,
            created_at: OffsetDateTime::now_utc()
                .format(&Rfc3339)
                .map_err(|_| Error::Storage)?,
            session_id: identifier(session_id.unwrap_or(&SESSION))?.to_owned(),
            level: level(severity)?.to_owned(),
            event: MANUAL.to_owned(),
            source: origin.name().to_owned(),
            module: None,
            origin,
            message: redact(field(message, 4096).map_err(|_| Error::InvalidLog)?),
        };
        self.transaction(None, true, |tx| {
            let limit = preference(tx, "log-limit", 1 << 30)?;
            if row.bytes() as i64 > limit {
                return Err(Error::InvalidLog);
            }
            let id = maximum(tx)?.checked_add(1).ok_or(Error::Storage)?;
            insert(tx, &mut row, id, None)?;
            trim(tx, limit)?;
            Ok(row)
        })
    }
    pub fn read_logs(&self, filter: &Filter, after: Option<i64>, limit: usize) -> Result<Page> {
        let filter = filter.normalized()?;
        if !(1..=500).contains(&limit) || after.is_some_and(|n| n < 0) {
            return Err(Error::InvalidLog);
        }
        self.transaction(None, false, |tx| {
            let sort = if after.is_some() { "ASC" } else { "DESC" };
            let sql = format!(
                "SELECT j.id,j.created_at,coalesce(d.session,'{OLD}'),coalesce(d.level,'INFO'),
                coalesce(d.event,'{MANUAL}'),coalesce(d.source,'manual'),coalesce(d.origin,'native'),j.content,d.module
                {READ} AND j.id>?5 ORDER BY j.id {sort} LIMIT ?6"
            );
            let mut stmt = tx.prepare(&sql)?;
            let mut rows = stmt.query(params![
                filter.session_id, filter.level, filter.source, filter.event,
                after.unwrap_or(0), limit + 1
            ])?;
            let mut entries = Vec::new();
            while let Some(r) = rows.next()? {
                entries.push(Entry::read(r)?);
            }
            let more = after.is_some() && entries.len() > limit;
            entries.truncate(limit);
            if after.is_none() {
                entries.reverse();
            }
            // Once this snapshot is exhausted, skip non-matching records too.
            // A busy session must not starve matches in the next cursor page.
            let cursor = if more {
                entries.last().ok_or(Error::Integrity)?.id
            } else {
                maximum(tx)?.max(after.unwrap_or_default())
            };
            Ok(Page { entries, cursor, more })
        })
    }
    pub fn log_reports(&self, filter: &Filter) -> Result<Vec<Report>> {
        let filter = filter.normalized()?;
        self.transaction(None, false, |tx| {
            let query = format!(
                "WITH matched AS (SELECT j.id,coalesce(d.session,'{OLD}') AS session {READ}),
                reports AS (SELECT session,min(id) AS first,max(id) AS last,count(*) AS count FROM matched GROUP BY session ORDER BY last DESC LIMIT 500)
                SELECT session,count,a.created_at,b.created_at FROM reports
                JOIN journal a ON reports.first=a.id JOIN journal b ON reports.last=b.id ORDER BY reports.last DESC"
            );
            let mut stmt = tx.prepare(&query)?;
            let mut rows = stmt.query(params![
                filter.session_id,filter.level,filter.source,filter.event
            ])?;
            let mut reports = Vec::new();
            while let Some(r) = rows.next()? {
                let session_id: String = r.get(0)?;
                let file = name(identifier(&session_id)?);
                let item = Report {
                    file, session_id, entry_count:r.get(1)?, created_at:r.get(2)?, updated_at:r.get(3)?
                };
                if !legacy::valid_time(&item.created_at) || !legacy::valid_time(&item.updated_at) {
                    return Err(Error::Integrity)
                }
                reports.push(item);
            }
            Ok(reports)
        })
    }
}
