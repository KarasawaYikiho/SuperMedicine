//! Only explicit, typed summaries can cross this boundary. The old session
//! database, tools, checkpoints, policy roots and model config are not inputs.
use super::{
    Library,
    LibraryError::{ConfirmationMismatch, InvalidLegacy},
    Result, date, digest, source,
};
use rusqlite::{Transaction, params};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;

const NOTES: &str = "confirmed.jsonl";
const DIALOG: &str = "-dialog_history.jsonl";
const MAX_FILES: usize = 1024;
const MAX_BYTES: usize = 64 * 1024 * 1024;
const MAX_LINE: usize = 256 * 1024;
const MAX_ROWS: usize = 10_000;

#[derive(Default)]
struct Budget {
    bytes: usize,
    rows: usize,
}
impl Budget {
    fn read<T: DeserializeOwned>(
        &mut self,
        path: &Path,
        mut process: impl FnMut(T) -> Result<()>,
    ) -> Result<String> {
        let bytes = source::read_allow_empty(path, MAX_BYTES - self.bytes)?;
        self.bytes += bytes.len();
        let text = std::str::from_utf8(&bytes).map_err(|_| InvalidLegacy)?;
        for line in text.lines() {
            self.rows += 1;
            if self.rows > MAX_ROWS || line.len() > MAX_LINE {
                return Err(InvalidLegacy);
            }
            if line.trim().is_empty() {
                continue;
            }
            process(serde_json::from_str(line).map_err(|_| InvalidLegacy)?)?;
        }
        Ok(digest(&bytes))
    }
}

pub(super) struct Sources(BTreeMap<PathBuf, String>);
impl Sources {
    pub(super) fn workspace(base: &Path) -> Result<Self> {
        let state = base.join(".supermedicine");
        let mut files = BTreeMap::new();
        let notes = state.join("rag/local/experience");
        if source::directory(&notes)? && source::exists(&notes.join(NOTES))? {
            files.insert(notes.join(NOTES), String::new());
        }
        let sessions = state.join("sessions");
        if source::directory(&sessions)? {
            for item in fs::read_dir(&sessions).map_err(|_| InvalidLegacy)? {
                let item = item.map_err(|_| InvalidLegacy)?;
                let name = item.file_name().into_string().map_err(|_| InvalidLegacy)?;
                let Some(session) = name.strip_suffix(DIALOG) else {
                    continue;
                };
                if files.len() >= MAX_FILES
                    || session.trim().is_empty()
                    || session.contains("..")
                    || session.contains([':', '/', '\\'])
                    || session.chars().any(char::is_control)
                {
                    return Err(InvalidLegacy);
                }
                files.insert(item.path(), String::new());
            }
        }
        Ok(Self(files))
    }

    pub(super) fn import(
        &mut self,
        tx: &Transaction<'_>,
        ws: &str,
        created: Option<&str>,
        instance: Option<&str>,
    ) -> Result<()> {
        let mut budget = Budget::default();
        let mut history = Vec::new();
        for (path, hash) in &mut self.0 {
            *hash = if path.file_name().is_some_and(|v| v == NOTES) {
                budget.read(path, |note: Note| {
                    note.save(tx, Some(ws), created)?;
                    Ok(())
                })?
            } else {
                budget.read(path, |event: Event| {
                    history.push(event.validate(ws, created, instance)?);
                    Ok(())
                })?
            };
        }
        // History is displayed in descending insertion order. Interleave files
        // by timestamp, retaining writer order when timestamps have equal precision.
        history.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        for item in history {
            if tx.execute(
                "INSERT INTO activity(workspace, run_id, summary, created_at) VALUES(?1,?2,?3,?4)
                 ON CONFLICT(run_id) DO NOTHING",
                params![
                    ws,
                    format!("legacy-dialog:{}", item.id),
                    item.summary,
                    item.created_at
                ],
            )? != 1
            {
                return Err(InvalidLegacy);
            }
        }
        Ok(())
    }

    pub(super) fn verify(self, base: &Path) -> Result<()> {
        if self.0.keys().ne(Self::workspace(base)?.0.keys()) {
            return Err(InvalidLegacy);
        }
        let mut remaining = MAX_BYTES;
        for (path, hash) in self.0 {
            let bytes = source::read_allow_empty(&path, remaining)?;
            remaining -= bytes.len();
            if digest(&bytes) != hash {
                return Err(InvalidLegacy);
            }
        }
        Ok(())
    }
}

// The legacy writer emits UUIDs and UTC timestamps for both record families.
// An old slug alone cannot authorize data predating the current workspace.
fn identity(id: &str, created: &str, owner: Option<&str>) -> Result<String> {
    let uuid = Uuid::parse_str(id).map_err(|_| InvalidLegacy)?;
    let stamp = date(created)?;
    if uuid.is_nil() || uuid.to_string() != id || owner.is_some_and(|since| stamp.as_str() < since)
    {
        return Err(InvalidLegacy);
    }
    Ok(stamp)
}

const RAW: &[&str] = &["conversation", "messages", "transcript"];
const PROJECT: &[&str] = &[
    "workspace_id",
    "project_details",
    "paper_ids",
    "paper_paths",
];
fn field(value: &str, max: usize, extra: &[&str]) -> Result<String> {
    let lower = value.to_ascii_lowercase();
    let text = value.trim();
    if text.is_empty()
        || text.chars().count() > max
        || crate::research::sensitive_input(value)
        || RAW.iter().chain(extra).any(|word| lower.contains(word))
    {
        return Err(InvalidLegacy);
    }
    Ok(text.to_owned())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Note {
    id: String,
    scope: String,
    workspace_id: Option<String>,
    title: String,
    summary: String,
    tags: Vec<String>,
    created_at: String,
    updated_at: String,
    confirmed: bool,
    raw_conversation_stored: bool,
}
impl Note {
    fn save(self, tx: &Transaction<'_>, ws: Option<&str>, since: Option<&str>) -> Result<usize> {
        if !self.confirmed
            || self.raw_conversation_stored
            || self.workspace_id.as_deref() != ws
            || self.scope != if ws.is_some() { "workspace" } else { "general" }
            || self.tags.len() > 32
            || (ws.is_some() && since.is_none())
        {
            return Err(InvalidLegacy);
        }
        let created = identity(&self.id, &self.created_at, since)?;
        let updated = date(&self.updated_at)?;
        if updated < created {
            return Err(InvalidLegacy);
        }
        let extra = if ws.is_none() { PROJECT } else { &[] };
        let title = field(&self.title, 256, extra)?;
        let summary = field(&self.summary, 16_000, extra)?;
        let mut tags = self
            .tags
            .iter()
            .map(|s| field(s, 64, extra))
            .collect::<Result<Vec<_>>>()?;
        tags.sort();
        tags.dedup();
        let tags = serde_json::to_string(&tags).map_err(|_| InvalidLegacy)?;
        let inserted = tx.execute(
            "INSERT INTO notes(id,owner,title,summary,tags,updated_at) VALUES(?1,?2,?3,?4,?5,?6)
             ON CONFLICT(id) DO NOTHING",
            params![self.id, ws, title, summary, tags, updated],
        )?;
        // Repeating an explicit shared import is harmless only for an exact
        // match. Never overwrite edits, promote a private note or remap an ID.
        if inserted == 0
            && (ws.is_some()
                || !tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM notes WHERE id=?1 AND owner IS NULL AND title=?2
              AND summary=?3 AND tags=?4 AND updated_at=?5 AND revision=1)",
                    params![self.id, title, summary, tags, updated],
                    |r| r.get::<_, bool>(0),
                )?)
        {
            return Err(InvalidLegacy);
        }
        Ok(inserted)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Event {
    id: String,
    created_at: String,
    event: String,
    summary: String,
    metadata: BTreeMap<String, Value>,
}
impl Event {
    fn validate(mut self, ws: &str, since: Option<&str>, instance: Option<&str>) -> Result<Self> {
        self.created_at = identity(
            &self.id,
            &self.created_at,
            Some(since.ok_or(InvalidLegacy)?),
        )?;
        let extra = &["prompt", "completion"];
        field(&self.event, 128, extra)?;
        self.summary = field(&self.summary, 4096, extra)?;
        if self
            .metadata
            .iter()
            .any(|(k, v)| !safe_metadata(k, v, ws, instance))
        {
            return Err(InvalidLegacy);
        }
        // No model output, provider data, run handles or arbitrary metadata
        // from this backup is retained or made available to evidence search.
        self.metadata.clear();
        Ok(self)
    }
}

fn safe_metadata(key: &str, value: &Value, ws: &str, instance: Option<&str>) -> bool {
    match key {
        "workspace_id" => return value.as_str() == Some(ws),
        "workspace_instance" | "workspace_instance_id" | "instance_id" => {
            return instance.is_some() && value.as_str() == instance;
        }
        _ => {}
    }
    let forbidden = |s: &str| {
        let text = s.to_ascii_lowercase();
        RAW.iter()
            .chain(&["prompt", "completion"])
            .any(|word| text.contains(word))
    };
    !forbidden(key)
        && match value {
            Value::Object(map) => map.iter().all(|(k, v)| safe_metadata(k, v, ws, instance)),
            Value::Array(items) => items.iter().all(|v| safe_metadata("", v, ws, instance)),
            Value::String(s) => !forbidden(s),
            _ => true,
        }
}

impl Library {
    /// A general note becomes visible to every workspace, so this operation
    /// never discovers files in the OS temp directory or infers confirmation.
    pub fn import_legacy_general(&self, path: &Path, confirm: bool) -> Result<usize> {
        if !confirm {
            return Err(ConfirmationMismatch);
        }
        let path = source::absolute(path)?;
        self.transaction(None, true, |tx| {
            let mut seen = BTreeSet::new();
            let mut count = 0;
            let hash = Budget::default().read(&path, |note: Note| {
                if !seen.insert(note.id.clone()) {
                    return Err(InvalidLegacy);
                }
                count += note.save(tx, None, None)?;
                Ok(())
            })?;
            if digest(&source::read_allow_empty(&path, MAX_BYTES)?) != hash {
                return Err(InvalidLegacy);
            }
            Ok(count)
        })
    }
}
