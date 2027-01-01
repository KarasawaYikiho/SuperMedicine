//! Notebook, minimal history and preferences. All operate on the same
//! instance-bound transaction as the library, including shared-note writes.
use crate::library::{Library, LibraryError as Error};
use regex::Regex;
use rusqlite::{OptionalExtension, Row, Transaction, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::LazyLock;
use uuid::Uuid;
type Result<T> = std::result::Result<T, Error>;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Default, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    #[default]
    Workspace,
    General,
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct NoteEdit {
    pub scope: Scope,
    pub title: Option<String>,
    pub summary: Option<String>,
    pub tags: Option<Vec<String>>,
    pub confirm: bool,
    pub revision: Option<u64>,
}

#[derive(Serialize, Debug)]
pub struct Note {
    pub id: String,
    pub scope: Scope,
    pub title: String,
    pub summary: String,
    pub tags: Vec<String>,
    pub revision: u64,
    pub updated_at: String,
}

fn read_note(row: &Row<'_>) -> rusqlite::Result<Note> {
    let tags: String = row.get(4)?;
    Ok(Note {
        id: row.get(0)?,
        scope: if row.get::<_, bool>(1)? {
            Scope::General
        } else {
            Scope::Workspace
        },
        title: row.get(2)?,
        summary: row.get(3)?,
        tags: serde_json::from_str(&tags).map_err(|_| rusqlite::Error::InvalidQuery)?,
        revision: row.get(5)?,
        updated_at: row.get(6)?,
    })
}

const NOTES: &str = "SELECT id,owner IS NULL,title,summary,tags,revision,updated_at FROM notes";
fn note(tx: &Transaction<'_>, ws: &str, id: &str) -> Result<Note> {
    tx.query_row(
        &format!("{NOTES} WHERE id=?1 AND (owner=?2 OR owner IS NULL)"),
        params![id, ws],
        read_note,
    )
    .optional()?
    .ok_or(Error::NoteNotFound)
}
fn field(raw: &str, limit: usize) -> Result<&str> {
    let s = raw.trim();
    if s.is_empty()
        || s.chars().count() > limit
        || s.chars()
            .any(|c| c.is_control() && !matches!(c, '\t' | '\r' | '\n'))
    {
        return Err(Error::InvalidNote);
    }
    Ok(s)
}

pub fn suggest(summary: &str) -> Result<Value> {
    let text = field(summary, 16000)?.to_lowercase();
    let hints = [
        (
            "分析",
            &["数据", "统计", "分组", "analysis", "statistics"][..],
        ),
        ("文献", &["文献", "检索", "引用", "doi", "citation"]),
        ("写作", &["写作", "审稿", "摘要", "report", "review"]),
        ("图表", &["图表", "绘图", "figure", "plot"]),
    ];
    let tags: Vec<_> = hints
        .iter()
        .filter_map(|(tag, words)| words.iter().any(|w| text.contains(*w)).then_some(*tag))
        .collect();
    Ok(
        json!({"scope":"workspace","tags":tags,"reason":"仅根据本地关键词建议标签，默认保留在当前工作区。","requires_confirmation":true}),
    )
}

impl Library {
    pub fn notes(&self, ws: &str, general: bool) -> Result<Vec<Note>> {
        self.transaction(Some(ws), false, |tx| {
            let mut stmt = tx.prepare(&format!(
                "{NOTES} WHERE owner=?1 OR (?2 AND owner IS NULL) ORDER BY updated_at DESC,id"
            ))?;
            let rows = stmt.query_map(params![ws, general], read_note)?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }
    pub fn note(&self, ws: &str, id: &str) -> Result<Note> {
        self.transaction(Some(ws), false, |tx| note(tx, ws, id))
    }
    pub fn save_note(&self, ws: &str, id: Option<&str>, edit: NoteEdit) -> Result<Note> {
        self.transaction(Some(ws),true,|tx|{
            let old=id.map(|i|note(tx,ws,i)).transpose()?;
            if let Some(n)=&old {
                if n.scope!=edit.scope || Some(n.revision)!=edit.revision { return Err(Error::StaleNote); }
            } else if !edit.confirm { return Err(Error::ConfirmationMismatch); }
            let title=field(edit.title.as_deref().or_else(||old.as_ref().map(|n|n.title.as_str())).unwrap_or_default(),256)?;
            let summary=field(edit.summary.as_deref().or_else(||old.as_ref().map(|n|n.summary.as_str())).unwrap_or_default(),16000)?;
            let mut tags=edit.tags.or_else(||old.as_ref().map(|n|n.tags.clone())).unwrap_or_default();
            if tags.len()>32 {return Err(Error::InvalidNote)}
            for t in &mut tags {*t=field(t,64)?.to_owned();}
            tags.sort();tags.dedup();
            let serialized=serde_json::to_string(&tags).map_err(|_|Error::InvalidNote)?;
            let key=if let Some(n)=&old {
                tx.execute("UPDATE notes SET title=?2,summary=?3,tags=?4,revision=revision+1,updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE id=?1",params![n.id,title,summary,serialized])?;
                n.id.clone()
            }else{
                let id=Uuid::new_v4().to_string();
                tx.execute("INSERT INTO notes(id,owner,title,summary,tags) VALUES(?1,?2,?3,?4,?5)",params![id,(edit.scope==Scope::Workspace).then_some(ws),title,summary,serialized])?;
                id
            };
            note(tx,ws,&key)
        })
    }
    pub fn delete_note(
        &self,
        ws: &str,
        id: &str,
        scope: Scope,
        confirm: &str,
        revision: u64,
    ) -> Result<()> {
        if id != confirm {
            return Err(Error::ConfirmationMismatch);
        }
        self.transaction(Some(ws), true, |tx| {
            let current = note(tx, ws, id)?;
            if current.scope != scope || current.revision != revision {
                return Err(Error::StaleNote);
            }
            tx.execute("DELETE FROM notes WHERE id=?1", [id])?;
            Ok(())
        })
    }

    pub(crate) fn record_answer(
        &self,
        ws: &str,
        run: &str,
        sources: &[crate::library::Evidence],
        summary: &str,
    ) -> Result<()> {
        self.transaction(Some(ws), true, |tx| {
            // Don't publish a late response after a source has been withdrawn.
            crate::library::verify_sources(tx, ws, sources)?;
            tx.execute(
                "INSERT INTO activity(workspace,run_id,summary) VALUES(?,?,?)",
                params![ws, run, summary],
            )?;
            Ok(())
        })
    }
    pub fn history(&self, ws: &str) -> Result<Vec<Value>> {
        self.transaction(Some(ws),false,|tx|{
            let mut stmt=tx.prepare("SELECT run_id,summary,created_at FROM activity WHERE workspace=? ORDER BY id DESC LIMIT 500")?;
            let rows=stmt.query_map([ws],|r|Ok(json!({"run_id":r.get::<_,String>(0)?,"event":"证据问答","summary":r.get::<_,String>(1)?,"created_at":r.get::<_,String>(2)?})))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }
    pub fn multi_agent(&self) -> Result<bool> {
        self.transaction(None, false, |tx| Ok(preference(tx, "multi", 0)? == 1))
    }
    pub fn log_limit(&self) -> Result<i64> {
        self.transaction(None, false, |tx| preference(tx, "log-limit", 1 << 30))
    }
    pub fn set_multi_agent(&self, enabled: bool) -> Result<()> {
        self.transaction(None, true, |tx| put(tx, "multi", i64::from(enabled)))
    }
    pub fn set_log_limit(&self, limit: i64) -> Result<()> {
        if !(1024..=1_i64 << 40).contains(&limit) {
            return Err(Error::InvalidLog);
        }
        self.transaction(None, true, |tx| {
            put(tx, "log-limit", limit)?;
            trim(tx, limit)
        })
    }
    pub fn write_log(&self, message: &str) -> Result<()> {
        let line = redact(field(message, 4096).map_err(|_| Error::InvalidLog)?);
        self.transaction(None, true, |tx| {
            let limit = preference(tx, "log-limit", 1 << 30)?;
            if line.len() as i64 + 26 > limit {
                return Err(Error::InvalidLog);
            }
            tx.execute("INSERT INTO journal(content) VALUES(?)", [line])?;
            trim(tx, limit)
        })
    }
    pub fn logs(&self) -> Result<String> {
        Ok(self
            .log_entries(None)?
            .into_iter()
            .map(|(_, text)| text)
            .collect::<Vec<_>>()
            .join("\n"))
    }
    /// Start on the latest page, then drain in order even if more than 500
    /// entries were added between two polls.
    pub fn log_entries(&self, after: Option<i64>) -> Result<Vec<(i64, String)>> {
        self.transaction(None, false, |tx| {
            let mut stmt = tx.prepare(if after.is_some() {
                "SELECT id,content FROM journal WHERE id>?1 ORDER BY id LIMIT 500"
            } else {
                "SELECT id,content FROM journal WHERE ?1 IS NULL ORDER BY id DESC LIMIT 500"
            })?;
            let rows = stmt.query_map([after], |r| {
                // created_at stays in the database. A manual message cannot
                // choose a severity, inject a second line or forge an event.
                let content: String = r.get(1)?;
                Ok((
                    r.get(0)?,
                    format!("[INFO]LOG_MANUAL_ENTRY: {}", redact(&content)),
                ))
            })?;
            let mut lines = rows.collect::<rusqlite::Result<Vec<_>>>()?;
            if after.is_none() {
                lines.reverse();
            }
            Ok(lines)
        })
    }
}
fn preference(tx: &Transaction<'_>, key: &str, default: i64) -> Result<i64> {
    Ok(tx
        .query_row("SELECT value FROM preferences WHERE key=?", [key], |r| {
            r.get(0)
        })
        .optional()?
        .unwrap_or(default))
}
fn put(tx: &Transaction<'_>, key: &str, value: i64) -> Result<()> {
    tx.execute("INSERT INTO preferences(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",params![key,value])?;
    Ok(())
}
fn trim(tx: &Transaction<'_>, limit: i64) -> Result<()> {
    tx.execute("DELETE FROM journal WHERE id IN (SELECT id FROM (
        SELECT id,SUM(length(CAST(content AS BLOB))+26) OVER (ORDER BY id DESC) AS bytes FROM journal
        ) WHERE bytes>?1)",[limit])?;
    Ok(())
}
fn redact(raw: &str) -> String {
    static SECRET: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)(?:authorization|bearer|password|api[_ -]?key|token|secret|密钥|密码)\b|sk-[a-z0-9_-]{8,}|https?://\S*[?@]"#).expect("constant pattern")
    });
    if SECRET.is_match(raw) || crate::research::sensitive_input(raw) {
        return "已省略可能含凭据的日志内容".into();
    }
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_notes_do_not_survive_reuse_or_become_shared() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::open(dir.path()).unwrap();
        let first = lib.create_workspace("a", None).unwrap();
        lib.create_workspace("b", None).unwrap();
        let bound = lib.for_workspace("a", &first.instance_id);
        let make = |scope| NoteEdit {
            title: Some("校对".into()),
            summary: Some("复核原文".into()),
            confirm: true,
            scope,
            ..Default::default()
        };
        let n = bound.save_note("a", None, make(Scope::Workspace)).unwrap();
        assert!(lib.note("b", &n.id).is_err());
        assert!(
            bound
                .save_note("a", Some(&n.id), make(Scope::General))
                .is_err()
        );
        bound.save_note("a", None, make(Scope::General)).unwrap();
        lib.delete_workspace("a", "a").unwrap();
        lib.create_workspace("a", None).unwrap();
        assert!(bound.notes("a", true).is_err());
        assert!(lib.notes("a", false).unwrap().is_empty());
        assert_eq!(lib.notes("a", true).unwrap().len(), 1);
    }
    #[test]
    fn a_shared_note_cannot_be_removed_after_a_concurrent_edit() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::open(dir.path()).unwrap();
        lib.create_workspace("a", None).unwrap();
        lib.create_workspace("b", None).unwrap();
        let edit = |summary: &str, revision| NoteEdit {
            title: Some("共享笔记".into()),
            summary: Some(summary.into()),
            scope: Scope::General,
            confirm: true,
            revision,
            ..Default::default()
        };
        let original = lib.save_note("a", None, edit("初稿", None)).unwrap();
        let id = &original.id;
        let updated = lib
            .save_note("b", Some(id), edit("修订", Some(original.revision)))
            .unwrap();
        assert!(matches!(
            lib.delete_note("a", id, Scope::General, id, original.revision),
            Err(Error::StaleNote)
        ));
        assert_eq!(lib.note("a", id).unwrap().summary, "修订");
        lib.delete_note("a", id, Scope::General, id, updated.revision)
            .unwrap();
        assert!(matches!(lib.note("b", id), Err(Error::NoteNotFound)));
    }
    #[test]
    fn journal_cursor_survives_a_burst_and_never_replays() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::open(dir.path()).unwrap();
        lib.write_log("first").unwrap();
        let cursor = lib.log_entries(None).unwrap()[0].0;
        lib.transaction(None, true, |tx| {
            for i in 1..=503 {
                tx.execute("INSERT INTO journal(content) VALUES(?1)", [i.to_string()])?;
            }
            Ok(())
        })
        .unwrap();
        let batch = lib.log_entries(Some(cursor)).unwrap();
        assert_eq!(batch.len(), 500);
        let tail = lib.log_entries(Some(batch[499].0)).unwrap();
        assert_eq!(tail.len(), 3);
        assert_eq!(tail[2].1, "[INFO]LOG_MANUAL_ENTRY: 503");
        assert!(lib.log_entries(Some(tail[2].0)).unwrap().is_empty());
    }
    #[test]
    fn log_credentials_and_controls_are_never_kept() {
        assert!(!redact("Authorization: Bearer private").contains("private"));
        assert_eq!(redact("started\nok"), "started ok");
        assert!(field("\u{1b}[2J", 16).is_err());
    }

    #[test]
    fn log_lines_keep_user_text_separate_from_event_and_timestamp() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::open(dir.path()).unwrap();
        lib.write_log("Case Study\n[ERROR]FAKE_EVENT: test")
            .unwrap();
        lib.write_log("Authorization: Bearer private").unwrap();
        assert_eq!(
            lib.logs().unwrap(),
            "[INFO]LOG_MANUAL_ENTRY: Case Study [ERROR]FAKE_EVENT: test\n[INFO]LOG_MANUAL_ENTRY: 已省略可能含凭据的日志内容"
        );
        lib.transaction(None, false, |tx| {
            let (text, created): (String, String) = tx.query_row(
                "SELECT content,created_at FROM journal ORDER BY id LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            assert_eq!(text, "Case Study [ERROR]FAKE_EVENT: test");
            assert!(created.ends_with('Z'));
            Ok(())
        })
        .unwrap();
    }
}
