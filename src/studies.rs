//! Revisioned form sessions. Session IDs are database keys, never file paths.
//! A reviewed archive is a copy. Subsequent edits to regular records cannot
//! change a session's revision history or its original source references.
mod storage;
#[cfg(test)]
mod tests;

use crate::{
    library::{Library, LibraryError as Error},
    records::{self, Document, catalog},
};
use rusqlite::{OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;
type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(alias = "protocol")]
    pub id: String,
    pub title: String,
    pub template: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Version {
    pub version: i64,
    #[serde(flatten)]
    pub config: Config,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Start {
    pub protocol: String,
    pub session_id: Option<String>,
    pub config_version: Option<i64>,
    pub record_id: Option<String>,
    pub record_revision: Option<i64>,
    pub data: Option<Document>,
    #[serde(default)]
    pub paper_ids: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Citation {
    pub id: String,
    pub title: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Origin {
    pub id: String,
    pub revision: i64,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Draft,
    Review,
    Archived,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Snapshot {
    pub phase: Phase,
    pub config: Version,
    pub origin: Option<Origin>,
    pub data: Document,
    pub papers: Vec<Citation>,
    pub archive_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Session {
    pub session_file: String,
    pub revision: i64,
    pub updated_at: String,
    pub action: String,
    #[serde(flatten)]
    pub snapshot: Snapshot,
}
#[derive(Debug, Serialize)]
pub struct Summary {
    pub session_file: String,
    pub title: String,
    pub phase: Phase,
    pub revision: i64,
    pub updated_at: String,
}
#[derive(Debug, Serialize, Default)]
pub struct Page {
    pub configs: Vec<Version>,
    pub sessions: Vec<Summary>,
    pub more: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Changes {
    pub title: Option<String>,
    #[serde(default)]
    pub fields: BTreeMap<String, String>,
    pub paper_ids: Option<Vec<String>>,
    pub reviewer: Option<String>,
    pub review: Option<String>,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Draft,
    Review,
    Return,
    Archive,
}
impl Action {
    pub fn name(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Review => "review",
            Self::Return => "return",
            Self::Archive => "archive",
        }
    }
    pub fn parse(name: &str) -> Result<Self> {
        match name {
            "draft" => Ok(Self::Draft),
            "review" => Ok(Self::Review),
            "return" => Ok(Self::Return),
            "archive" => Ok(Self::Archive),
            _ => Err(Error::InvalidRecord),
        }
    }
}
fn valid_key(key: &str) -> bool {
    (1..=80).contains(&key.len())
        && key.as_bytes()[0].is_ascii_alphanumeric()
        && key
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}
fn required(s: Option<String>) -> Result<String> {
    s.map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
        .ok_or(Error::InvalidRecord)
}
fn references(tx: &Transaction<'_>, ws: &str, ids: Vec<String>) -> Result<Vec<Citation>> {
    if ids.len() > 20 {
        return Err(Error::InvalidRecord);
    }
    let mut unique = BTreeSet::new();
    ids.into_iter()
        .map(|id| {
            if !unique.insert(id.clone())
                || id.len() != 64
                || !id.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err(Error::InvalidRecord);
            }
            tx.query_row(
                "SELECT id,title,updated_at FROM papers WHERE workspace=?1 AND id=?2",
                params![ws, id],
                |r| {
                    Ok(Citation {
                        id: r.get(0)?,
                        title: r.get(1)?,
                        updated_at: r.get(2)?,
                    })
                },
            )
            .optional()?
            .ok_or(Error::PaperNotFound)
        })
        .collect()
}

impl Library {
    /// A configuration is only an alias for an existing record form.
    pub fn study_config(&self, ws: &str, mut item: Config, prior: Option<i64>) -> Result<Version> {
        item.title = item.title.trim().to_owned();
        if !valid_key(&item.id) || catalog().template_name(&item.id).is_some() {
            return Err(Error::InvalidRecord);
        }
        records::validate(&catalog().blank(&item.template, &item.title))?;
        self.transaction(Some(ws), true, |tx| {
            storage::init(tx)?;
            let n = if let Some(version) = prior {
                tx.execute(
                    "UPDATE study_configs SET version=version+1,title=?1,template=?2
                     WHERE workspace=?3 AND id=?4 AND version=?5",
                    params![item.title, item.template, ws, item.id, version],
                )?
            } else {
                tx.execute(
                    "INSERT INTO study_configs(workspace,id,version,title,template)
                     VALUES(?1,?2,1,?3,?4) ON CONFLICT(workspace,id) DO NOTHING",
                    params![ws, item.id, item.title, item.template],
                )?
            };
            if n != 1 {
                return Err(Error::StaleRecord);
            }
            storage::config(tx, ws, &item.id)
        })
    }
    pub fn study_context(&self, ws: &str, protocol: &str) -> Result<Version> {
        self.transaction(Some(ws), false, |tx| storage::config(tx, ws, protocol))
    }
    pub fn study_sessions(&self, ws: &str, offset: u32) -> Result<Page> {
        self.transaction(Some(ws), false, |tx| storage::list(tx, ws, offset))
    }
    pub fn study_session(&self, ws: &str, key: &str, revision: Option<i64>) -> Result<Session> {
        self.transaction(Some(ws), false, |tx| storage::read(tx, ws, key, revision))
    }
    pub fn study_start(&self, ws: &str, input: Start) -> Result<Session> {
        let id = input
            .session_id
            .unwrap_or_else(|| Uuid::new_v4().simple().to_string());
        if !valid_key(&id) {
            return Err(Error::InvalidRecord);
        }
        self.transaction(Some(ws), true, |tx| {
            storage::init(tx)?;
            let config = storage::config(tx, ws, &input.protocol)?;
            if input.config_version.is_some_and(|v| v != config.version) {
                return Err(Error::StaleRecord);
            }
            let (mut data, origin) = match (input.record_id, input.record_revision, input.data) {
                (Some(id), Some(revision), None) => {
                    let source = records::read(tx, ws, &id)?;
                    if source.revision != revision {
                        return Err(Error::StaleRecord);
                    }
                    (source.data, Some(Origin { id, revision }))
                }
                (None, None, data) => (
                    data.unwrap_or_else(|| {
                        catalog().blank(&config.config.template, &config.config.title)
                    }),
                    None,
                ),
                _ => return Err(Error::InvalidRecord),
            };
            if data.template != config.config.template {
                return Err(Error::InvalidRecord);
            }
            data.title = data.title.trim().to_owned();
            let snapshot = Snapshot {
                phase: Phase::Draft,
                config,
                origin,
                data,
                papers: references(tx, ws, input.paper_ids)?,
                archive_id: None,
            };
            storage::append(tx, ws, &id, 1, "start", &snapshot)
        })
    }
    pub fn study_submit(
        &self,
        ws: &str,
        id: &str,
        revision: i64,
        action: Action,
        change: Changes,
    ) -> Result<Session> {
        self.transaction(Some(ws), true, |tx| {
            let last = storage::read(tx, ws, id, None)?;
            if last.revision != revision {
                return Err(Error::StaleRecord);
            }
            let mut s = last.snapshot;
            match (&s.phase, action) {
                (Phase::Draft, Action::Draft | Action::Review) => {
                    if change.reviewer.is_some() || change.review.is_some() {
                        return Err(Error::InvalidRecord);
                    }
                    if let Some(title) = change.title {
                        s.data.title = title.trim().to_owned()
                    }
                    s.data.fields.extend(change.fields);
                    if let Some(ids) = change.paper_ids {
                        s.papers = references(tx, ws, ids)?
                    }
                    if action == Action::Review {
                        if s.data
                            .fields
                            .get("results")
                            .is_none_or(|x| x.trim().is_empty())
                        {
                            return Err(Error::InvalidRecord);
                        }
                        s.phase = Phase::Review;
                    }
                }
                (Phase::Review, Action::Return | Action::Archive) => {
                    if !change.fields.is_empty()
                        || change.title.is_some()
                        || change.paper_ids.is_some()
                    {
                        return Err(Error::InvalidRecord);
                    }
                    s.data
                        .fields
                        .insert("reviewer".into(), required(change.reviewer)?);
                    s.data
                        .fields
                        .insert("review".into(), required(change.review)?);
                    s.phase = if action == Action::Return {
                        Phase::Draft
                    } else {
                        Phase::Archived
                    };
                }
                _ => return Err(Error::InvalidRecord),
            }
            if action == Action::Archive || action == Action::Review {
                let fresh = references(tx, ws, s.papers.iter().map(|p| p.id.clone()).collect())?;
                if fresh
                    .iter()
                    .zip(&s.papers)
                    .any(|(a, b)| a.title != b.title || a.updated_at != b.updated_at)
                {
                    return Err(Error::StalePaper);
                }
            }
            if action == Action::Archive {
                s.archive_id = Some(records::insert(tx, ws, &s.data)?)
            }
            storage::append(
                tx,
                ws,
                id,
                revision.checked_add(1).ok_or(Error::Integrity)?,
                action.name(),
                &s,
            )
        })
    }
}
