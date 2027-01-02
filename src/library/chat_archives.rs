//! User-supplied, read-only copies of public Q&A. They are not receipts,
//! research evidence, activity logs or inputs to a model. Only explicit saves
//! create storage. Even a valid copy does not attest who wrote its contents.
#[cfg(test)]
mod tests;

use super::{Library, LibraryError as E, Result};
use crate::research::{MAX_ANSWER_BYTES, contains_private_reasoning, sensitive_input};
use regex::Regex;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Deserialize;
use std::sync::LazyLock;
use uuid::Uuid;

#[path = "../../shared/chat_archive.rs"]
mod wire;
pub(crate) use wire::MAX_BYTES;
pub use wire::{Archive, Page, Source, Summary, Turn};
use wire::{MAX_ARCHIVES, MAX_TURNS, PAGE_SIZE};

const QUOTA: usize = 32 * 1024 * 1024;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS chat_archives (
    id TEXT PRIMARY KEY NOT NULL CHECK(length(id)=32),
    workspace_instance TEXT NOT NULL REFERENCES workspaces(instance_id) ON DELETE CASCADE,
    title TEXT NOT NULL CHECK(length(title) BETWEEN 1 AND 80),
    turn_count INTEGER NOT NULL CHECK(turn_count BETWEEN 1 AND 128),
    turns TEXT NOT NULL CHECK(json_valid(turns) AND json_array_length(turns)=turn_count),
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
) STRICT;
CREATE INDEX IF NOT EXISTS chat_archives_by_workspace
    ON chat_archives(workspace_instance,created_at DESC,id);";

pub(super) fn health(db: &Connection) -> Result<()> {
    if !db.table_exists(None, "chat_archives")? {
        return Ok(());
    }
    db.prepare(
        "SELECT id,workspace_instance,title,turn_count,turns,created_at
         FROM chat_archives INDEXED BY chat_archives_by_workspace LIMIT 0",
    )
    .map_err(|_| E::Integrity)?;
    let cascades: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_foreign_key_list('chat_archives')
         WHERE [table]='workspaces' AND [from]='workspace_instance'
           AND [to]='instance_id' AND on_delete='CASCADE')",
        [],
        |row| row.get(0),
    )?;
    if !cascades {
        return Err(E::Integrity);
    }
    Ok(())
}

// No generic JSON or transcript field. A source identifies the original
// citation as displayed, without a file path, excerpt, permission or paper ID.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Snapshot {
    title: String,
    turns: Vec<Turn>,
}

// Reject pasted transport envelopes and recognizable local paths too. Plain
// literature URLs, DOIs and ordinary Markdown remain valid public text.
static PRIVATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?ix)
        (?:^|[^a-z])[a-z]:[\\/]|file:[\\/]|\\\\[^\s\\/]+[\\/]
        |(?:^|[\s"'\x60=:：、(（])(?:(?:~|\.\.?)[\\/]|/[^\s/]+/|/[\w.-]+\.(?:sqlite3?|db|txt|pdf|json|yaml)\b)
        |(?:密钥|密码|口令|令牌|api\x20key)["']?\s*[:=：]\s*\S
        |github_pat_[a-z0-9_-]{8,}|eyj[a-z0-9_-]{6,}\.[a-z0-9_-]+\.[a-z0-9_-]+
        |["'](?:cursor|request_id|run_id|(?:raw_)?(?:request|response)(?:_body)?|
            reasoning(?:_content)?|analysis|thinking|choices|messages|headers|paper_paths|data_dir|data_path)["']\s*:
    "#).expect("archive privacy pattern")
});

fn public_field(text: &str) -> Result<()> {
    if text.trim().is_empty() || text.len() > MAX_ANSWER_BYTES {
        return Err(E::InvalidChatArchive);
    }
    if contains_private_reasoning(text) || sensitive_input(text) || PRIVATE.is_match(text) {
        return Err(E::PrivateChatArchive);
    }
    Ok(())
}

fn check_space(count: usize, used: usize, size: usize) -> Result<()> {
    if size > MAX_BYTES {
        return Err(E::InvalidChatArchive);
    }
    if count >= MAX_ARCHIVES || used > QUOTA - size {
        return Err(E::ChatArchiveLimit);
    }
    Ok(())
}

fn title(value: &str) -> Result<()> {
    if value.chars().count() > 80 || value.chars().any(char::is_control) {
        return Err(E::InvalidChatArchive);
    }
    public_field(value)
}

fn validate(turns: &[Turn]) -> Result<()> {
    if !(1..=MAX_TURNS).contains(&turns.len()) {
        return Err(E::InvalidChatArchive);
    }
    for (index, turn) in turns.iter().enumerate() {
        if turn.question.chars().count() > 4000 || !turn.valid_at(index) {
            return Err(E::InvalidChatArchive);
        }
        public_field(&turn.question)?;
        public_field(&turn.answer)?;
        for source in &turn.sources {
            if source.title.len() > 4096 || source.title.chars().any(char::is_control) {
                return Err(E::InvalidChatArchive);
            }
            public_field(&source.title)?;
        }
    }
    Ok(())
}

impl Snapshot {
    pub(crate) fn new(title: String, turns: Vec<Turn>) -> Self {
        Self { title, turns }
    }

    pub(crate) fn fields(&self) -> impl Iterator<Item = &str> + Clone {
        std::iter::once(self.title.as_str()).chain(self.turns.iter().flat_map(|turn| {
            [turn.question.as_str(), turn.answer.as_str()]
                .into_iter()
                .chain(turn.sources.iter().map(|source| source.title.as_str()))
        }))
    }
}

fn summary(row: &Row<'_>) -> rusqlite::Result<Summary> {
    Ok(Summary {
        id: row.get(0)?,
        title: row.get(1)?,
        created_at: row.get(2)?,
        turn_count: row.get(3)?,
        verified: false,
    })
}

impl Summary {
    fn checked(self) -> Result<Self> {
        if self.id.len() != 32
            || !self.id.bytes().all(|b| b.is_ascii_hexdigit())
            || !(1..=MAX_TURNS).contains(&self.turn_count)
            || title(&self.title).is_err()
            || self.created_at.len() != 24
            || time::OffsetDateTime::parse(
                &self.created_at,
                &time::format_description::well_known::Rfc3339,
            )
            .is_err()
        {
            return Err(E::Integrity);
        }
        Ok(self)
    }
}

impl Library {
    // Require an observed instance even for reads. transaction() rechecks it
    // inside the same SQLite snapshot as the operation below.
    fn archive_owner(&self, ws: &str) -> Result<&str> {
        self.binding
            .as_ref()
            .filter(|(id, _)| id == ws)
            .map(|(_, instance)| instance.as_str())
            .ok_or(E::StaleWorkspace)
    }

    pub(crate) fn save_chat_archive(&self, ws: &str, input: Snapshot) -> Result<Summary> {
        let owner = self.archive_owner(ws)?;
        let name = input.title.trim();
        title(name)?;
        validate(&input.turns)?;
        let body = serde_json::to_string(&input.turns).map_err(|_| E::InvalidChatArchive)?;
        let size = name.len() + body.len();
        self.transaction(Some(ws), true, |db| {
            db.execute_batch(SCHEMA)?;
            let (count, used): (usize, usize) = db.query_row(
                "SELECT count(*), coalesce(sum(octet_length(turns)+octet_length(title)),0)
                 FROM chat_archives WHERE workspace_instance=?1",
                [owner],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            check_space(count, used, size)?;
            let id = Uuid::new_v4().simple().to_string();
            db.query_row(
                "INSERT INTO chat_archives(id,workspace_instance,title,turn_count,turns)
                 VALUES(?1,?2,?3,?4,?5) RETURNING id,title,created_at,turn_count",
                params![id, owner, name, input.turns.len(), body],
                summary,
            )?
            .checked()
        })
    }

    pub fn chat_archives(&self, ws: &str, query: &str, offset: u32) -> Result<Page> {
        let owner = self.archive_owner(ws)?;
        if query.chars().count() > 160 || query.chars().any(char::is_control) {
            return Err(E::InvalidQuery);
        }
        self.transaction(Some(ws), false, |db| {
            let mut page = Page {
                items: Vec::new(),
                total: 0,
                offset: offset as usize,
                limit: PAGE_SIZE,
            };
            if !db.table_exists(None, "chat_archives")? {
                return Ok(page);
            }
            // instr is literal, including % and _. Search decoded values only:
            // neither JSON field names nor escape sequences count as matches.
            let mut stmt = db.prepare(
                "SELECT id,title,created_at,turn_count FROM chat_archives a
                 WHERE workspace_instance=?1 AND (
                    ?2='' OR instr(lower(title),?2)>0 OR EXISTS(
                        SELECT 1 FROM json_each(a.turns) t
                        WHERE instr(lower(t.value->>'question'),?2)>0
                           OR instr(lower(t.value->>'answer'),?2)>0))
                 ORDER BY created_at DESC,id LIMIT ?3",
            )?;
            let mut rows = stmt.query(params![
                owner,
                query.trim().to_ascii_lowercase(),
                MAX_ARCHIVES + 1
            ])?;
            while let Some(row) = rows.next()? {
                if page.total >= MAX_ARCHIVES {
                    return Err(E::Integrity);
                }
                if page.total >= offset as usize && page.items.len() < PAGE_SIZE {
                    page.items.push(summary(row)?.checked()?);
                }
                page.total += 1;
            }
            Ok(page)
        })
    }

    pub fn chat_archive(&self, ws: &str, id: &str) -> Result<Archive> {
        let owner = self.archive_owner(ws)?;
        self.transaction(Some(ws), false, |db| {
            if !db.table_exists(None, "chat_archives")? {
                return Err(E::ChatArchiveMissing);
            }
            let (summary, body): (Summary, Option<String>) = db
                .query_row(
                    "SELECT id,title,created_at,turn_count,
                    CASE WHEN octet_length(turns)+octet_length(title)<=?3 THEN turns END
                 FROM chat_archives WHERE workspace_instance=?1 AND id=?2",
                    params![owner, id, MAX_BYTES],
                    |row| Ok((summary(row)?, row.get(4)?)),
                )
                .optional()?
                .ok_or(E::ChatArchiveMissing)?;
            let summary = summary.checked()?;
            let turns: Vec<Turn> =
                serde_json::from_str(&body.ok_or(E::Integrity)?).map_err(|_| E::Integrity)?;
            if turns.len() != summary.turn_count || validate(&turns).is_err() {
                return Err(E::Integrity);
            }
            Ok(Archive { summary, turns })
        })
    }

    pub fn delete_chat_archive(&self, ws: &str, id: &str, confirm: &str) -> Result<()> {
        let owner = self.archive_owner(ws)?;
        if confirm != id {
            return Err(E::ConfirmationMismatch);
        }
        self.transaction(Some(ws), true, |db| {
            if !db.table_exists(None, "chat_archives")?
                || db.execute(
                    "DELETE FROM chat_archives WHERE workspace_instance=?1 AND id=?2",
                    params![owner, id],
                )? != 1
            {
                return Err(E::ChatArchiveMissing);
            }
            Ok(())
        })
    }
}
