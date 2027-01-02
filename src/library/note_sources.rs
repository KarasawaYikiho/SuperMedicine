//! Optional, private locations for saved excerpts. Only the note owns a copy
//! of the excerpt. Removing either parent removes the location, never its peer.
use super::{
    Library, LibraryError as E, Paper, ReaderExcerpt, Result, bookmarks, get_workspace, import,
    retrieval::Archives,
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
#[cfg(test)]
mod tests;

const TABLE: &str = "CREATE TABLE note_sources (
    note_id TEXT PRIMARY KEY NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
    workspace TEXT NOT NULL,
    paper TEXT NOT NULL,
    imported_at TEXT NOT NULL,
    page INTEGER NOT NULL CHECK(page>=1),
    start_byte INTEGER NOT NULL CHECK(start_byte>=0),
    end_byte INTEGER NOT NULL CHECK(end_byte>start_byte),
    prefix_bytes INTEGER NOT NULL CHECK(prefix_bytes>0),
    digest TEXT NOT NULL CHECK(length(digest)=64),
    FOREIGN KEY(workspace,paper) REFERENCES papers(workspace,id) ON DELETE CASCADE
) STRICT";
const INDEX: &str = "CREATE INDEX note_sources_by_paper ON note_sources(workspace,paper)";

pub(super) fn health(db: &Connection) -> Result<()> {
    if !db.table_exists(None, "note_sources")? {
        return Ok(());
    }
    // Also require both cascade paths, including in offline backup inspection.
    for (name, expected) in [("note_sources", TABLE), ("note_sources_by_paper", INDEX)] {
        let valid: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name=?1
             AND replace(sql,char(13),'')=replace(?2,char(13),''))",
            params![name, expected],
            |r| r.get(0),
        )?;
        if !valid {
            return Err(E::Integrity);
        }
    }
    Ok(())
}

const FIELDS: &str = "n.id,n.owner IS NULL,n.title,n.summary,n.tags,n.revision,n.updated_at";
const LINK: &str = "JOIN note_sources s ON s.note_id=n.id AND s.workspace=n.owner";

pub(crate) fn projection(db: &Connection) -> Result<String> {
    if db.table_exists(None, "note_sources")? {
        Ok(format!(
            "SELECT {FIELDS},s.note_id IS NOT NULL FROM notes n LEFT {LINK}"
        ))
    } else {
        Ok(format!("SELECT {FIELDS},0 FROM notes n"))
    }
}

pub(crate) fn linked_projection(db: &Connection) -> Result<Option<String>> {
    Ok(db.table_exists(None, "note_sources")?.then(|| {
        format!("SELECT {FIELDS},1 FROM notes n {LINK} WHERE s.workspace=?1 ORDER BY n.updated_at DESC,n.id")
    }))
}

// Preserve the source block when an editor canonicalizes textarea line breaks.
fn normalized(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn block(summary: &str, bytes: usize) -> Option<&str> {
    let (prefix, suffix) = summary.split_at_checked(bytes)?;
    (suffix.is_empty() || suffix.starts_with('\n')).then_some(prefix)
}

impl ReaderExcerpt {
    // The coordinates are part of the checksum. Identical sentences at two
    // offsets or on two pages must never be interchangeable. Bibliographic
    // changes do not change the original import or the text of this page.
    fn location_digest(&self, id: &str, prefix: &str, page_digest: &str) -> Result<String> {
        let bytes = serde_json::to_vec(&(
            id,
            &self.instance_id,
            &self.paper_id,
            &self.imported_at,
            self.page,
            self.start_byte,
            self.excerpt.len(),
            page_digest,
            prefix,
        ))
        .map_err(|_| E::Integrity)?;
        Ok(import::digest(&bytes))
    }

    pub(crate) fn attach(&self, db: &Connection, ws: &str, id: &str) -> Result<()> {
        let page_digest = self.verify(db, ws)?;
        let prefix = normalized(&self.summary(""));
        let digest = self.location_digest(id, &prefix, &page_digest)?;
        if !db.table_exists(None, "note_sources")? {
            db.execute_batch(TABLE)?;
            db.execute_batch(INDEX)?;
        }
        db.execute(
            "INSERT INTO note_sources(note_id,workspace,paper,imported_at,page,start_byte,end_byte,prefix_bytes,digest)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![id, ws, self.paper_id, self.imported_at, self.page, self.start_byte,
                self.start_byte + self.excerpt.len(), prefix.len(), digest],
        )?;
        Ok(())
    }
}

pub(crate) fn edited(db: &Connection, ws: &str, id: &str, old: &str, new: &str) -> Result<()> {
    let bytes: usize = db.query_row(
        "SELECT prefix_bytes FROM note_sources WHERE note_id=?1 AND workspace=?2",
        params![id, ws],
        |r| r.get(0),
    )?;
    let before = normalized(old);
    let original = block(&before, bytes);
    if original.is_none() || original != block(&normalized(new), bytes) {
        db.execute(
            "DELETE FROM note_sources WHERE note_id=?1 AND workspace=?2",
            params![id, ws],
        )?;
    }
    Ok(())
}

/// Only materialize this snapshot on an explicit jump. The text and metadata
/// share the same read transaction as the checked note and its coordinates.
pub(crate) struct Snapshot {
    pub source: ReaderExcerpt,
    pub paper: Paper,
    pub text: String,
    pub(super) page_digest: String,
}

impl Library {
    /// Resolve only the private location, without exposing the surrounding page.
    pub fn note_source(&self, ws: &str, id: &str, revision: u64) -> Result<ReaderExcerpt> {
        Ok(self.note_snapshot(ws, id, revision)?.source)
    }

    pub(crate) fn note_snapshot(&self, ws: &str, id: &str, revision: u64) -> Result<Snapshot> {
        self.transaction(Some(ws), false, |db| {
            resolve(db, ws, id, revision, &mut Archives::default())
        })
    }
}

pub(super) fn resolve(
    db: &Transaction<'_>,
    ws: &str,
    id: &str,
    revision: u64,
    originals: &mut Archives,
) -> Result<Snapshot> {
    let summary = crate::journal::reviewed_excerpt(db, ws, id, revision)?;
    let (paper_id, imported_at, page, start, end, bytes, digest) = db
        .query_row(
            "SELECT paper,imported_at,page,start_byte,end_byte,prefix_bytes,digest
         FROM note_sources WHERE note_id=?1 AND workspace=?2",
            params![id, ws],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get::<_, String>(6)?,
                ))
            },
        )
        .optional()?
        .ok_or(E::PaperNotFound)?;
    let paper = import::get_paper(db, ws, &paper_id)?;
    if paper.imported_at != imported_at {
        return Err(E::StalePaper);
    }
    let (body, page_digest) = originals.read_page_with_digest(db, ws, &paper_id, page)?;
    let excerpt = bookmarks::fragment(&body, start, end)
        .filter(|s| !s.is_empty())
        .ok_or(E::StalePaper)?;
    let source = ReaderExcerpt {
        instance_id: get_workspace(db, ws)?.instance_id,
        paper_id,
        imported_at,
        updated_at: paper.updated_at.clone(),
        title: paper.title.clone(),
        page,
        start_byte: start,
        excerpt: excerpt.into(),
    };
    let summary = normalized(&summary);
    let prefix = block(&summary, bytes).ok_or(E::StalePaper)?;
    if source.location_digest(id, prefix, &page_digest)? != digest {
        return Err(E::StalePaper);
    }
    Ok(Snapshot {
        source,
        paper,
        text: body,
        page_digest,
    })
}
