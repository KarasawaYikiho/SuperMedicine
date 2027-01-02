//! Explicit, one-way import. Never follow the stored_path from a portable
//! backup, trust its cached RAG index, or write into the original project.
mod database;
mod entries;
mod source;
#[cfg(test)]
#[path = "tests/legacy.rs"]
mod tests;

use std::{collections::BTreeSet, fs, path::Path};

use rusqlite::params;
use serde::Deserialize;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

use super::{
    Library, LibraryError, MAX_FILE_BYTES, Metadata, Result, Workspace, get_workspace,
    import::{Document, digest},
    insert_workspace, storage, validate_workspace,
};

const MAX_METADATA_BYTES: usize = 8 * 1024 * 1024;

/// Reuse the same bounded, non-link file reader as explicit library migration.
pub(crate) fn read_log_source(path: &Path) -> Result<Vec<u8>> {
    let path = source::absolute(path).map_err(|_| LibraryError::InvalidLog)?;
    source::read(&path, MAX_METADATA_BYTES).map_err(|_| LibraryError::InvalidLog)
}

struct Snapshot {
    filename: String,
    original_digest: String,
    metadata_digest: String,
}

impl Snapshot {
    // The compatibility writer replaces files atomically under stable names.
    // A second directory listing alone cannot detect an edit during parsing.
    fn verify(&self, metadata: &Path, originals: &Path) -> Result<()> {
        let name = format!("{}.json", self.original_digest);
        if digest(&source::read(&metadata.join(name), MAX_METADATA_BYTES)?) != self.metadata_digest
            || digest(&source::read(
                &originals.join(&self.filename),
                MAX_FILE_BYTES,
            )?) != self.original_digest
        {
            return Err(LibraryError::InvalidLegacy);
        }
        Ok(())
    }
}

#[derive(Deserialize)]
struct Header {
    id: String,
    instance_id: Option<String>,
    metadata_version: u32,
    display_name: Option<String>,
    created_at: Option<String>,
}

#[derive(Deserialize)]
struct Record {
    id: String,
    sha256: String,
    format: String,
    imported_at: Option<String>,
    updated_at: Option<String>,
    title: Option<String>,
    authors: Option<Vec<String>>,
    doi: Option<String>,
    pmid: Option<String>,
    tags: Option<Vec<String>>,
    notes: Option<String>,
}

fn names(directory: &Path) -> Result<BTreeSet<String>> {
    fs::read_dir(directory)
        .map_err(|_| LibraryError::InvalidLegacy)?
        .map(|entry| {
            entry
                .map_err(|_| LibraryError::InvalidLegacy)?
                .file_name()
                .into_string()
                .map_err(|_| LibraryError::InvalidLegacy)
        })
        .collect()
}

fn date(value: &str) -> Result<String> {
    let timestamp =
        OffsetDateTime::parse(value, &Rfc3339).map_err(|_| LibraryError::InvalidLegacy)?;
    super::import::format_utc(timestamp).map_err(|_| LibraryError::InvalidLegacy)
}

fn read_document(
    metadata: &Path,
    originals: &Path,
    name: &str,
) -> Result<(Document, Vec<u8>, Snapshot)> {
    let raw = source::read(&metadata.join(name), MAX_METADATA_BYTES)?;
    let record: Record = serde_json::from_slice(&raw).map_err(|_| LibraryError::InvalidLegacy)?;
    if record.id != record.sha256
        || record.id.len() != 64
        || !record
            .id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        || name != format!("{}.json", record.id)
        || !matches!(
            record.format.as_str(),
            ".md" | ".txt" | ".pdf" | ".tex" | ".bib" | ".ris"
        )
    {
        return Err(LibraryError::InvalidLegacy);
    }
    let file = format!("{}{}", record.id, record.format);
    let bytes = source::read(&originals.join(&file), MAX_FILE_BYTES)?;
    if digest(&bytes) != record.id {
        return Err(LibraryError::InvalidLegacy);
    }
    let fields = Metadata {
        title: record.title.filter(|s| !s.trim().is_empty()),
        authors: record.authors,
        doi: record.doi,
        pmid: record.pmid,
        tags: record.tags,
        notes: record.notes,
    };
    let mut document = Document::parse(&file, &bytes, fields)?;
    if let Some(imported) = record.imported_at {
        document.paper.imported_at = date(&imported)?;
    }
    if let Some(updated) = record.updated_at {
        document.paper.updated_at = date(&updated)?;
    }
    Ok((
        document,
        bytes,
        Snapshot {
            filename: file,
            original_digest: record.id,
            metadata_digest: digest(&raw),
        },
    ))
}

impl Library {
    /// Import the paper library, confirmed private notes and dialog summaries.
    /// No provider settings, tools, shared state, checkpoints or cached answers.
    /// Any identity conflict, orphan file or bad archive aborts this import.
    pub fn import_legacy(&self, project_root: &Path, ws: &str) -> Result<Workspace> {
        validate_workspace(ws)?;
        let project_root = source::absolute(project_root)?;
        let mut base = project_root.clone();
        if !source::directory(&base)? {
            return Err(LibraryError::InvalidLegacy);
        }
        for part in ["workspaces", ws] {
            base.push(part);
            storage::directory(&base).map_err(|_| LibraryError::InvalidLegacy)?;
        }
        let header = source::read(&base.join("workspace.yaml"), 64 * 1024)
            .map_err(|_| LibraryError::InvalidLegacy)?;
        let info: Header =
            yaml_serde::from_slice(&header).map_err(|_| LibraryError::InvalidLegacy)?;
        if info.id != ws
            || info.metadata_version != 1
            || info.instance_id.as_ref().is_some_and(|id| {
                id.len() != 32
                    || !id
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            })
        {
            return Err(LibraryError::InvalidLegacy);
        }
        let papers = base.join("papers");
        let originals = papers.join("originals");
        let metadata = papers.join("metadata");
        for directory in [&papers, &originals, &metadata] {
            storage::directory(directory).map_err(|_| LibraryError::InvalidLegacy)?;
        }
        let records = names(&metadata)?;
        let files = names(&originals)?;
        let created = info.created_at.as_deref().map(date).transpose()?;
        let mut entries = entries::Sources::workspace(&base)?;
        self.transaction(None, true, |db| {
            insert_workspace(db, ws, info.display_name.as_deref())?;
            if let Some(created) = &created {
                db.execute(
                    "UPDATE workspaces SET created_at=?2 WHERE id=?1",
                    params![ws, created],
                )?;
            }
            let mut remaining = files.clone();
            let mut snapshots = Vec::new();
            for name in &records {
                if !name.ends_with(".json") {
                    continue;
                }
                let (doc, bytes, snapshot) = read_document(&metadata, &originals, name)
                    .map_err(|_| LibraryError::InvalidLegacy)?;
                if !remaining.remove(&snapshot.filename) || doc.store(db, ws, &bytes)?.duplicate {
                    return Err(LibraryError::InvalidLegacy);
                }
                snapshots.push(snapshot);
            }
            entries.import(db, ws, created.as_deref(), info.instance_id.as_deref())?;
            for directory in [
                &project_root,
                &project_root.join("workspaces"),
                &base,
                &papers,
                &originals,
                &metadata,
            ] {
                storage::directory(directory).map_err(|_| LibraryError::InvalidLegacy)?;
            }
            for snapshot in snapshots {
                snapshot
                    .verify(&metadata, &originals)
                    .map_err(|_| LibraryError::InvalidLegacy)?;
            }
            if !remaining.is_empty()
                || files != names(&originals)?
                || records != names(&metadata)?
                || header != source::read(&base.join("workspace.yaml"), 64 * 1024)?
            {
                return Err(LibraryError::InvalidLegacy);
            }
            entries.verify(&base)?;
            get_workspace(db, ws)
        })
    }
}

#[test]
fn same_name_replacements_during_migration_are_detected() {
    let temp = tempfile::tempdir().unwrap();
    let metadata = temp.path().join("metadata");
    let originals = temp.path().join("originals");
    fs::create_dir(&metadata).unwrap();
    fs::create_dir(&originals).unwrap();
    let id = digest(b"first");
    let name = format!("{id}.json");
    let meta = metadata.join(&name);
    let file = originals.join(format!("{id}.txt"));
    let json = serde_json::json!({"id":id,"sha256":id,"format":".txt","notes":"first"}).to_string();
    fs::write(&meta, &json).unwrap();
    fs::write(&file, "first").unwrap();
    let (_, _, snapshot) = read_document(&metadata, &originals, &name).unwrap();
    snapshot.verify(&metadata, &originals).unwrap();
    fs::write(&meta, json.replace("first", "other")).unwrap();
    assert!(matches!(
        snapshot.verify(&metadata, &originals),
        Err(LibraryError::InvalidLegacy)
    ));
    fs::write(&meta, &json).unwrap();
    fs::write(&file, "other").unwrap();
    assert!(matches!(
        snapshot.verify(&metadata, &originals),
        Err(LibraryError::InvalidLegacy)
    ));
}
