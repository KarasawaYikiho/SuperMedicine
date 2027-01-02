//! Revision-bound navigation of the same verified pages and whole-page
//! bookmarks used by the web reader. No document text is written here.
use super::{
    BookmarkInput, Library, LibraryError as E, Paper, Result, bookmarks, import,
    retrieval::Archives,
};
use rusqlite::{Connection, params};

#[derive(Clone)]
pub(crate) struct ReaderTarget {
    pub id: String,
    pub imported_at: String,
    pub updated_at: String,
    pub page: u32,
    pub start: usize,
    pub page_digest: Option<String>,
}

impl From<Paper> for ReaderTarget {
    fn from(paper: Paper) -> Self {
        Self {
            id: paper.id,
            imported_at: paper.imported_at,
            updated_at: paper.updated_at,
            page: 1,
            start: 0,
            page_digest: None,
        }
    }
}

impl ReaderTarget {
    fn current(&self, db: &Connection, ws: &str) -> Result<Paper> {
        let paper = import::get_paper(db, ws, &self.id)?;
        if paper.imported_at != self.imported_at || paper.updated_at != self.updated_at {
            return Err(E::StalePaper);
        }
        // An identical reimport can repair the index without changing either
        // metadata timestamp. Never reuse offsets across such a page change.
        if let Some(digest) = &self.page_digest
            && !db.query_row(
                "SELECT EXISTS(SELECT 1 FROM pages WHERE workspace=?1 AND paper=?2 AND number=?3 AND digest=?4)",
                params![ws, self.id, self.page, digest],
                |r| r.get::<_,bool>(0),
            )? {
            return Err(E::StalePaper);
        }
        Ok(paper)
    }
}

pub(crate) enum PageAction<'a> {
    Read,
    Save,
    Remove(&'a str),
}

pub(crate) struct ReaderPage {
    pub title: String,
    pub pages: u32,
    pub text: String,
    pub marks: Vec<(u32, String)>,
    pub digest: String,
}

impl Library {
    pub(crate) fn check_reader_targets(&self, ws: &str, targets: &[ReaderTarget]) -> Result<()> {
        self.transaction(Some(ws), false, |db| {
            for target in targets {
                target.current(db, ws)?;
            }
            Ok(())
        })
    }

    pub(crate) fn reader_page(
        &self,
        ws: &str,
        target: &ReaderTarget,
        action: PageAction<'_>,
    ) -> Result<ReaderPage> {
        self.transaction(Some(ws), !matches!(action, PageAction::Read), |db| {
            let paper = target.current(db, ws)?;
            let page = target.page;
            let id = &target.id;
            let (text, page_digest) =
                Archives::default().read_page_with_digest(db, ws, id, page)?;
            if !text.is_char_boundary(target.start) {
                return Err(E::Integrity);
            }
            let digest = import::digest(b"");
            match action {
                PageAction::Read => (),
                PageAction::Save => {
                    let input = BookmarkInput {
                        imported_at: paper.imported_at,
                        page,
                        start_byte: 0,
                        excerpt: String::new(),
                    };
                    Self::save_verified_bookmark(db, ws, id, input, &text)?;
                }
                PageAction::Remove(key) => {
                    // Another client may have removed and re-added this page.
                    // A stale key must not delete its replacement or a selection.
                    if db.execute(
                        "DELETE FROM paper_bookmarks WHERE workspace=?1 AND paper=?2 AND id=?3
                         AND page=?4 AND start_byte=0 AND end_byte=0 AND digest=?5",
                        params![ws, id, key, page, digest],
                    )? != 1
                    {
                        return Err(E::BookmarkNotFound);
                    }
                }
            }
            let mut stmt = db.prepare(
                "SELECT page,id FROM paper_bookmarks WHERE workspace=?1 AND paper=?2
                 AND start_byte=0 AND end_byte=0 AND digest=?3 AND page BETWEEN 1 AND ?4
                 ORDER BY page LIMIT ?5",
            )?;
            let marks = stmt
                .query_map(
                    params![ws, id, digest, paper.pages, bookmarks::LIMIT + 1],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            if marks.len() > bookmarks::LIMIT {
                return Err(E::Integrity);
            }
            Ok(ReaderPage {
                digest: page_digest,
                title: paper.title,
                pages: paper.pages,
                text,
                marks,
            })
        })
    }
}
