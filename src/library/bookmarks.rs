//! Bookmarks point to verified offsets, never to a second copy of paper text.
use super::{Library, LibraryError as E, Result, import, retrieval::Archives};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[path = "../../shared/reader_excerpt.rs"]
mod reader_excerpt;
pub use reader_excerpt::ReaderExcerpt;

pub(super) const LIMIT: usize = 128;
const MAX_CHARS: usize = 4000;

// Reindexing replaces the page rows, even when a file is unchanged. Bind
// marks to the archived paper and revalidate their actual text on every read.
pub(super) fn install(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS paper_bookmarks (
            id TEXT PRIMARY KEY NOT NULL CHECK(length(id)=32),
            workspace TEXT NOT NULL,
            paper TEXT NOT NULL,
            page INTEGER NOT NULL CHECK(page>=1),
            start_byte INTEGER NOT NULL CHECK(start_byte>=0),
            end_byte INTEGER NOT NULL CHECK(
                (start_byte=0 AND end_byte=0) OR end_byte>start_byte),
            digest TEXT NOT NULL CHECK(length(digest)=64),
            FOREIGN KEY(workspace,paper) REFERENCES papers(workspace,id)
                ON DELETE CASCADE
        ) STRICT;
        CREATE UNIQUE INDEX IF NOT EXISTS bookmarks_by_position
            ON paper_bookmarks(workspace,paper,page,start_byte,end_byte);",
    )?;
    Ok(())
}

pub(super) fn health(db: &Connection) -> Result<()> {
    db.prepare(
        "SELECT id,workspace,paper,page,start_byte,end_byte,digest
         FROM paper_bookmarks INDEXED BY bookmarks_by_position LIMIT 0",
    )
    .map_err(|_| E::Integrity)?;
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BookmarkInput {
    pub imported_at: String,
    pub page: u32,
    #[serde(default)]
    pub start_byte: usize,
    #[serde(default)]
    pub excerpt: String,
}

#[derive(Debug, Serialize, Eq, PartialEq)]
pub struct Bookmark {
    pub id: String,
    pub page: u32,
    pub start_byte: usize,
    /// None keeps an obsolete position removable without disclosing other
    /// text. An empty string is a deliberate whole-page bookmark.
    pub excerpt: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Bookmarks {
    pub paper_id: String,
    pub imported_at: String,
    pub items: Vec<Bookmark>,
}

pub(super) fn fragment(body: &str, from: usize, to: usize) -> Option<&str> {
    let part = body.get(from..to)?;
    if part.is_empty() {
        return (from == 0).then_some(part);
    }
    (part.len() <= MAX_CHARS * 4 && part.trim() == part && part.chars().count() <= MAX_CHARS)
        .then_some(part)
}

impl ReaderExcerpt {
    /// Check the selected occurrence against the archive in the note's write
    /// transaction. Never search for a replacement if the position is stale.
    pub(super) fn verify(&self, db: &Connection, ws: &str) -> Result<String> {
        if super::get_workspace(db, ws)?.instance_id != self.instance_id {
            return Err(E::StaleWorkspace);
        }
        let paper = import::get_paper(db, ws, &self.paper_id)?;
        if paper.imported_at != self.imported_at
            || paper.updated_at != self.updated_at
            || paper.title != self.title
        {
            return Err(E::StalePaper);
        }
        let end = self
            .start_byte
            .checked_add(self.excerpt.len())
            .ok_or(E::InvalidSelection)?;
        let (body, digest) =
            Archives::default().read_page_with_digest(db, ws, &self.paper_id, self.page)?;
        if self.excerpt.is_empty() || fragment(&body, self.start_byte, end) != Some(&self.excerpt) {
            return Err(E::InvalidSelection);
        }
        Ok(digest)
    }
}

impl Library {
    pub fn bookmarks(&self, ws: &str, id: &str) -> Result<Bookmarks> {
        self.transaction(Some(ws), false, |db| {
            let paper = import::get_paper(db, ws, id)?;
            let mut stmt = db.prepare(
                "SELECT id,page,start_byte,end_byte,digest FROM paper_bookmarks
                 WHERE workspace=?1 AND paper=?2 ORDER BY page,start_byte,end_byte LIMIT ?3",
            )?;
            let mut rows = stmt.query(params![ws, id, LIMIT + 1])?;
            let mut items = Vec::new();
            let mut archives = Archives::default();
            let (mut last, mut body) = (None, String::new());
            while let Some(row) = rows.next()? {
                let page: u32 = row.get(1)?;
                if items.len() == LIMIT {
                    return Err(E::Integrity);
                }
                if page <= paper.pages && last != Some(page) {
                    body = archives.read_page(db, ws, id, page)?;
                    last = Some(page);
                }
                let start_byte = row.get(2)?;
                let end = row.get(3)?;
                let digest: String = row.get(4)?;
                let excerpt = (last == Some(page))
                    .then(|| fragment(&body, start_byte, end))
                    .flatten()
                    .filter(|part| import::digest(part.as_bytes()) == digest)
                    .map(str::to_owned);
                items.push(Bookmark {
                    id: row.get(0)?,
                    page,
                    start_byte,
                    excerpt,
                });
            }
            Ok(Bookmarks {
                paper_id: paper.id,
                imported_at: paper.imported_at,
                items,
            })
        })
    }

    pub fn add_bookmark(&self, ws: &str, id: &str, input: BookmarkInput) -> Result<Bookmark> {
        self.transaction(Some(ws), true, |db| {
            if import::get_paper(db, ws, id)?.imported_at != input.imported_at {
                return Err(E::StalePaper);
            }
            let body = Archives::default().read_page(db, ws, id, input.page)?;
            Self::save_verified_bookmark(db, ws, id, input, &body)
        })
    }

    pub(super) fn save_verified_bookmark(
        db: &Connection,
        ws: &str,
        id: &str,
        input: BookmarkInput,
        body: &str,
    ) -> Result<Bookmark> {
        let BookmarkInput {
            page,
            start_byte,
            excerpt,
            ..
        } = input;
        let end = start_byte
            .checked_add(excerpt.len())
            .ok_or(E::InvalidSelection)?;
        if fragment(body, start_byte, end) != Some(&excerpt) {
            return Err(E::InvalidSelection);
        }
        let digest = import::digest(excerpt.as_bytes());
        let existing: Option<(String, String)> = db
            .query_row(
                "SELECT id,digest FROM paper_bookmarks WHERE workspace=?1 AND paper=?2
                 AND page=?3 AND start_byte=?4 AND end_byte=?5",
                params![ws, id, page, start_byte, end],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let key = if let Some((key, stored)) = existing {
            if stored != digest {
                return Err(E::StalePaper);
            }
            key
        } else {
            let count: usize = db.query_row(
                "SELECT count(*) FROM paper_bookmarks WHERE workspace=?1 AND paper=?2",
                params![ws, id],
                |r| r.get(0),
            )?;
            if count >= LIMIT {
                return Err(E::BookmarkLimit);
            }
            let key = Uuid::new_v4().simple().to_string();
            db.execute(
                "INSERT INTO paper_bookmarks(id,workspace,paper,page,start_byte,end_byte,digest)
                     VALUES (?1,?2,?3,?4,?5,?6,?7)",
                params![key, ws, id, page, start_byte, end, digest],
            )?;
            key
        };
        Ok(Bookmark {
            id: key,
            page,
            start_byte,
            excerpt: Some(excerpt),
        })
    }

    pub fn remove_bookmark(&self, ws: &str, id: &str, key: &str) -> Result<()> {
        self.transaction(Some(ws), true, |db| {
            if db.execute(
                "DELETE FROM paper_bookmarks WHERE workspace=?1 AND paper=?2 AND id=?3",
                params![ws, id, key],
            )? != 1
            {
                return Err(E::BookmarkNotFound);
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Paper;

    fn pick(paper: &Paper, start_byte: usize, excerpt: &str) -> BookmarkInput {
        BookmarkInput {
            imported_at: paper.imported_at.clone(),
            page: 1,
            start_byte,
            excerpt: excerpt.into(),
        }
    }

    #[test]
    fn bookmarks_preserve_the_exact_occurrence_across_restarts_and_cascade_on_delete() {
        let dir = tempfile::tempdir().unwrap();
        let content = "开头🧭同一句\n同一句";
        let quote = "同一句";
        let first = content.find(quote).unwrap();
        let second = content.rfind(quote).unwrap();
        let db = Library::open(dir.path()).unwrap();
        for ws in ["one", "two"] {
            db.create_workspace(ws, None).unwrap();
            db.import_bytes(ws, "x.md", content.as_bytes()).unwrap();
        }
        let paper = db.papers("one").unwrap().pop().unwrap();
        let id = &paper.id;
        let add = |at, text| db.add_bookmark("one", id, pick(&paper, at, text)).unwrap();
        let b = add(second, quote);
        assert_eq!(b, add(second, quote));
        let a = add(first, quote);
        let page = add(0, "");
        assert!(db.bookmarks("two", id).unwrap().items.is_empty());
        assert!(matches!(
            db.remove_bookmark("two", id, &a.id),
            Err(E::BookmarkNotFound)
        ));
        let key = a.id.clone();
        let again = db
            .import_bytes("one", "copy.md", content.as_bytes())
            .unwrap();
        assert!(again.duplicate);
        assert_eq!(db.bookmarks("one", id).unwrap().items.len(), 3);
        drop(db);
        let db = Library::open(dir.path()).unwrap();
        assert_eq!(db.bookmarks("one", id).unwrap().items, [page, a, b]);
        db.remove_bookmark("one", id, &key).unwrap();
        assert!(matches!(
            db.remove_bookmark("one", id, &key),
            Err(E::BookmarkNotFound)
        ));
        db.delete_paper("one", id, id).unwrap();
        db.import_bytes("one", "x.md", content.as_bytes()).unwrap();
        assert!(db.bookmarks("one", id).unwrap().items.is_empty());
        assert!(matches!(
            db.add_bookmark("one", id, pick(&paper, first, quote)),
            Err(E::StalePaper)
        ));
    }

    #[test]
    fn bookmarks_reject_unverified_spans_and_do_not_return_corrupt_text() {
        let dir = tempfile::tempdir().unwrap();
        let db = Library::open(dir.path()).unwrap();
        db.create_workspace("lab", None).unwrap();
        let long = "x".repeat(MAX_CHARS + 1);
        let paper = db
            .import_bytes("lab", "a.txt", format!("🔖 文本 {long}").as_bytes())
            .unwrap()
            .paper;
        let id = &paper.id;
        for (start, quote) in [
            (1, "🔖"),
            (4, " 文本"),
            (2, ""),
            (usize::MAX, "x"),
            (12, &long),
            (5, "伪造"),
        ] {
            assert!(matches!(
                db.add_bookmark("lab", id, pick(&paper, start, quote)),
                Err(E::InvalidSelection)
            ));
        }
        db.add_bookmark("lab", id, pick(&paper, 5, "文本")).unwrap();
        db.transaction(None, true, |tx| {
            tx.execute("UPDATE paper_bookmarks SET end_byte=7", [])?;
            Ok(())
        })
        .unwrap();
        let page = db.add_bookmark("lab", id, pick(&paper, 0, "")).unwrap();
        let marks = db.bookmarks("lab", id).unwrap().items;
        assert_eq!(marks.len(), 2);
        assert_eq!(marks[0], page);
        assert!(marks[1].excerpt.is_none());
        db.remove_bookmark("lab", id, &marks[1].id).unwrap();
        assert_eq!(db.bookmarks("lab", id).unwrap().items, [page]);
    }

    #[test]
    fn at_the_bookmark_limit_repeated_saves_still_succeed() {
        let dir = tempfile::tempdir().unwrap();
        let db = Library::open(dir.path()).unwrap();
        db.create_workspace("lab", None).unwrap();
        let paper = db
            .import_bytes("lab", "a.txt", &[b'a'; LIMIT + 1])
            .unwrap()
            .paper;
        let add = |at| db.add_bookmark("lab", &paper.id, pick(&paper, at, "a"));
        for i in 0..LIMIT {
            add(i).unwrap();
        }
        assert!(matches!(add(LIMIT), Err(E::BookmarkLimit)));
        assert!(add(0).is_ok());
        assert_eq!(db.bookmarks("lab", &paper.id).unwrap().items.len(), LIMIT);
    }
}
