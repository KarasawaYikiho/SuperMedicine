//! Named local evidence. Only the exact coordinates of indexed chunks are
//! persisted. Every disclosure re-reads and verifies the current originals.
#[cfg(test)]
mod tests;
use super::{
    Evidence, Library, LibraryError as E, Result,
    import::{digest, get_paper},
    retrieval::Archives,
};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

const TABLES: &str = "
CREATE TABLE IF NOT EXISTS evidence_collections (
  workspace TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
  id TEXT NOT NULL, key TEXT NOT NULL CHECK (length(key) BETWEEN 1 AND 80),
  segments INTEGER NOT NULL CHECK(segments BETWEEN 1 AND 20),
  papers INTEGER NOT NULL CHECK(papers BETWEEN 1 AND segments),
  created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
  PRIMARY KEY(workspace,id), UNIQUE(workspace,key)
) STRICT;
CREATE TABLE IF NOT EXISTS evidence_positions (
  workspace TEXT NOT NULL, collection TEXT NOT NULL, position INTEGER NOT NULL CHECK(position BETWEEN 0 AND 19),
  chunk INTEGER NOT NULL, paper TEXT NOT NULL, page INTEGER NOT NULL,
  start INTEGER NOT NULL, end_offset INTEGER NOT NULL, revision TEXT NOT NULL,
  page_digest TEXT NOT NULL, passage_digest TEXT NOT NULL,
  PRIMARY KEY(workspace,collection,position), UNIQUE(workspace,collection,chunk),
  FOREIGN KEY(workspace,collection) REFERENCES evidence_collections(workspace,id) ON DELETE CASCADE,
  FOREIGN KEY(workspace,chunk) REFERENCES chunks(workspace,id) ON DELETE CASCADE
) STRICT;
CREATE INDEX IF NOT EXISTS evidence_by_chunk ON evidence_positions(workspace,chunk);";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CollectionInput {
    pub key: String,
    pub data: Vec<Evidence>,
}

#[derive(Serialize)]
struct Summary {
    id: String,
    key: String,
    created_at: String,
    segments: usize,
    papers: usize,
    stale_reason: Option<&'static str>,
}

fn name(key: &str) -> Result<&str> {
    let key = key.trim();
    if key.is_empty()
        || key.chars().count() > 80
        || key.chars().any(char::is_control)
        || crate::research::sensitive_input(key)
    {
        return Err(E::InvalidCollection);
    }
    Ok(key)
}

// A lightweight list never scans original files or returns excerpts. Deleting
// and reimporting the same file cannot resurrect a position lost by cascade.
fn summaries(db: &Connection, ws: &str, key: Option<&str>) -> Result<Vec<Summary>> {
    if !db.table_exists(None, "evidence_collections")? {
        return Ok(Vec::new());
    }
    let mut statement = db.prepare(
        "SELECT e.id,e.key,e.created_at,e.segments,e.papers,COUNT(r.position),
         MAX(CASE WHEN p.updated_at IS NOT r.revision OR p.status IS NOT 'imported'
         OR g.digest IS NOT r.page_digest OR c.paper IS NOT r.paper OR c.page IS NOT r.page
         OR c.start IS NOT r.start OR c.end_offset IS NOT r.end_offset THEN 1 ELSE 0 END)
         FROM evidence_collections e
         LEFT JOIN evidence_positions r ON r.workspace=e.workspace AND r.collection=e.id
         LEFT JOIN chunks c ON c.workspace=r.workspace AND c.id=r.chunk
         LEFT JOIN papers p ON p.workspace=r.workspace AND p.id=r.paper
         LEFT JOIN pages g ON g.workspace=r.workspace AND g.paper=r.paper AND g.number=r.page
         WHERE e.workspace=?1 AND (?2 IS NULL OR e.key=?2)
         GROUP BY e.id ORDER BY e.created_at DESC,e.id",
    )?;
    let rows = statement.query_map(params![ws, key], |row| {
        let segments = row.get::<_, usize>(3)?;
        let remaining = row.get::<_, usize>(5)?;
        let stale_reason = if remaining != segments {
            Some("来源已删除或索引已移除")
        } else if row.get::<_, bool>(6)? {
            Some("文献信息或正文已变化")
        } else {
            None
        };
        Ok(Summary {
            id: row.get(0)?,
            key: row.get(1)?,
            created_at: row.get(2)?,
            segments,
            papers: row.get(4)?,
            stale_reason,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn save_positions(db: &Connection, ws: &str, id: &str, data: &[Evidence]) -> Result<()> {
    let mut pages = BTreeMap::<(&str, u32), Vec<(usize, &Evidence)>>::new();
    for (position, hit) in data.iter().enumerate() {
        if hit.paper_id.len() != 64
            || hit.page == 0
            || hit.text.is_empty()
            || hit.text.chars().count() > 1200
        {
            return Err(E::InvalidCollection);
        }
        pages
            .entry((&hit.paper_id, hit.page))
            .or_default()
            .push((position, hit));
    }
    let mut archives = Archives::default();
    let mut ranges = db.prepare(
        "SELECT id,start,end_offset FROM chunks
         WHERE workspace=?1 AND paper=?2 AND page=?3 ORDER BY start",
    )?;
    let mut insert = db.prepare(
        "INSERT INTO evidence_positions(workspace,collection,position,chunk,paper,page,
         start,end_offset,revision,page_digest,passage_digest)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
    )?;
    for ((paper, page), entries) in pages {
        let source = get_paper(db, ws, paper)?;
        if source.status != "imported"
            || entries.iter().any(|(_, hit)| {
                hit.title != source.title || hit.doi != source.doi || hit.pmid != source.pmid
            })
        {
            return Err(E::StaleCollection);
        }
        let body = archives.read_page(db, ws, paper, page)?;
        let page_digest = digest(body.as_bytes());
        let mut pending = BTreeMap::new();
        for (position, hit) in entries {
            if pending.insert(hit.text.as_str(), position).is_some() {
                return Err(E::InvalidCollection);
            }
        }
        let mut chunks = ranges.query(params![ws, paper, page])?;
        while let Some(row) = chunks.next()? {
            let (chunk, start, end) = (
                row.get::<_, i64>(0)?,
                row.get::<_, usize>(1)?,
                row.get::<_, usize>(2)?,
            );
            let text = body.get(start..end).ok_or(E::Integrity)?;
            if let Some(position) = pending.remove(text) {
                insert.execute(params![
                    ws,
                    id,
                    position,
                    chunk,
                    paper,
                    page,
                    start,
                    end,
                    source.updated_at,
                    page_digest,
                    digest(text.as_bytes())
                ])?;
            }
            if pending.is_empty() {
                break;
            }
        }
        if !pending.is_empty() {
            return Err(E::StaleCollection);
        }
    }
    Ok(())
}

fn passages(db: &Connection, ws: &str, summary: &Summary) -> Result<Vec<Value>> {
    if summary.stale_reason.is_some() || !(1..=20).contains(&summary.segments) {
        return Err(E::StaleCollection);
    }
    let mut statement = db.prepare(
        "SELECT r.position,r.paper,r.page,r.start,r.end_offset,r.passage_digest,
         r.page_digest,p.title,p.doi,p.pmid
         FROM evidence_positions r JOIN papers p ON p.workspace=r.workspace AND p.id=r.paper
         WHERE r.workspace=?1 AND r.collection=?2 ORDER BY r.paper,r.page,r.position",
    )?;
    let mut rows = statement.query(params![ws, summary.id])?;
    let mut data = vec![Value::Null; summary.segments];
    let mut archives = Archives::default();
    let mut current = (String::new(), 0);
    let mut body = String::new();
    while let Some(row) = rows.next()? {
        let position = row.get::<_, usize>(0)?;
        let paper = row.get::<_, String>(1)?;
        let page = row.get::<_, u32>(2)?;
        let start = row.get::<_, usize>(3)?;
        let end = row.get::<_, usize>(4)?;
        if current.0 != paper || current.1 != page {
            body = archives.read_page(db, ws, &paper, page)?;
            current = (paper.clone(), page);
        }
        let text = body.get(start..end).ok_or(E::Integrity)?;
        let expected = row.get::<_, String>(5)?;
        if text.is_empty() || text.chars().count() > 1200 || digest(text.as_bytes()) != expected {
            return Err(E::Integrity);
        }
        let entry = data.get_mut(position).ok_or(E::Integrity)?;
        *entry = json!({
            "paper_id": paper, "page": page, "start_byte": start, "end_byte": end, "text": text,
            "text_sha256": expected, "page_sha256": row.get::<_, String>(6)?,
            "title": row.get::<_, String>(7)?, "doi": row.get::<_, Option<String>>(8)?,
            "pmid": row.get::<_, Option<String>>(9)?
        });
    }
    if data.iter().any(Value::is_null) {
        return Err(E::StaleCollection);
    }
    Ok(data)
}

impl Library {
    pub fn collections(&self, ws: &str) -> Result<Value> {
        self.transaction(Some(ws), false, |db| {
            Ok(json!({"provider":"local","items":summaries(db,ws,None)?}))
        })
    }

    pub fn store_collection(&self, ws: &str, input: &CollectionInput) -> Result<Value> {
        let key = name(&input.key)?;
        if !(1..=20).contains(&input.data.len()) {
            return Err(E::InvalidCollection);
        }
        let papers = input
            .data
            .iter()
            .map(|hit| &hit.paper_id)
            .collect::<BTreeSet<_>>()
            .len();
        self.transaction(Some(ws), true, |db| {
            db.execute_batch(TABLES)?;
            let id = Uuid::new_v4().to_string();
            let inserted = db.execute(
                "INSERT INTO evidence_collections(workspace,id,key,segments,papers)
                 VALUES(?1,?2,?3,?4,?5) ON CONFLICT(workspace,key) DO NOTHING",
                params![ws, id, key, input.data.len(), papers],
            )?;
            if inserted != 1 {
                return Err(E::CollectionExists);
            }
            save_positions(db, ws, &id, &input.data)?;
            Ok(json!({
                "provider": "local", "key": key, "id": id, "stored": true,
                "segments": input.data.len(), "papers": papers
            }))
        })
    }

    /// Retrieval by name preserves the legacy found/data distinction. The
    /// browser also pins the instance of the collection it previously listed.
    pub fn retrieve_collection(
        &self,
        ws: &str,
        key: &str,
        expected: Option<&str>,
    ) -> Result<Value> {
        let key = name(key)?;
        self.transaction(Some(ws), false, |db| {
            let Some(summary) = summaries(db, ws, Some(key))?.pop() else {
                if expected.is_some() {
                    return Err(E::CollectionMissing);
                }
                return Ok(json!({"key":key,"provider":"local","found":false,"data":null}));
            };
            if expected.is_some_and(|id| id != summary.id) {
                return Err(E::StaleCollection);
            }
            let data = passages(db, ws, &summary)?;
            Ok(json!({
                "key": key, "id": summary.id, "provider": "local", "found": true, "data": data,
                "created_at": summary.created_at, "papers": summary.papers, "segments": summary.segments
            }))
        })
    }

    pub fn delete_collection(&self, ws: &str, key: &str, confirm: &str) -> Result<()> {
        let key = name(key)?;
        self.transaction(Some(ws), true, |db| {
            if !db.table_exists(None, "evidence_collections")? {
                return Err(E::CollectionMissing);
            }
            if db.execute(
                "DELETE FROM evidence_collections WHERE workspace=?1 AND key=?2 AND id=?3",
                params![ws, key, confirm],
            )? != 1
            {
                return Err(E::ConfirmationMismatch);
            }
            Ok(())
        })
    }
}
