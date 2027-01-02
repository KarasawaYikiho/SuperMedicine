use std::sync::{Arc, Weak};
use std::{io, path::Path};

use rusqlite::{Connection, OptionalExtension, Row, params};
use time::{Duration, OffsetDateTime, UtcOffset, format_description::well_known::Rfc3339};

use super::{ImportResult, Library, LibraryError, Metadata, Paper, Result, retrieval, storage};

#[cfg(test)]
mod cancellation;
mod pdf;

pub const MAX_FILE_BYTES: usize = 64 * 1024 * 1024;
const MAX_TEXT_BYTES: usize = 16 * 1024 * 1024;
pub(crate) const MAX_PAGES: usize = 2000;
const COLUMNS: &str =
    "id,title,format,imported_at,updated_at,pages,status,authors,doi,pmid,notes,tags";

pub(super) fn digest(bytes: &[u8]) -> String {
    crate::checksum::sha256(bytes)
}

fn validate_id(id: &str) -> Result<()> {
    if id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        Ok(())
    } else {
        Err(LibraryError::PaperNotFound)
    }
}

pub(super) fn format_utc(value: OffsetDateTime) -> Result<String> {
    value
        .checked_to_offset(UtcOffset::UTC)
        .ok_or(LibraryError::Integrity)?
        .format(time::macros::format_description!(
            "[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:6]Z"
        ))
        .map_err(|_| LibraryError::Integrity)
}

fn timestamp(previous: Option<&str>) -> Result<String> {
    let mut now = OffsetDateTime::now_utc();
    if let Some(old) = previous {
        let old = OffsetDateTime::parse(old, &Rfc3339).map_err(|_| LibraryError::Integrity)?;
        let next = old
            .checked_add(Duration::microseconds(1))
            .ok_or(LibraryError::Integrity)?;
        now = now.max(next);
    }
    format_utc(now)
}

fn decode_row(row: &Row<'_>) -> rusqlite::Result<Paper> {
    let strings = |i: usize| -> rusqlite::Result<Vec<String>> {
        serde_json::from_str(&row.get::<_, String>(i)?).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(i, rusqlite::types::Type::Text, Box::new(e))
        })
    };
    Ok(Paper {
        id: row.get(0)?,
        title: row.get(1)?,
        format: row.get(2)?,
        imported_at: row.get(3)?,
        updated_at: row.get(4)?,
        pages: row.get(5)?,
        status: row.get(6)?,
        authors: strings(7)?,
        doi: row.get(8)?,
        pmid: row.get(9)?,
        notes: row.get(10)?,
        tags: strings(11)?,
    })
}

pub(super) fn get_paper(db: &Connection, ws: &str, id: &str) -> Result<Paper> {
    validate_id(id)?;
    db.query_row(
        &format!("SELECT {COLUMNS} FROM papers WHERE workspace=?1 AND id=?2"),
        params![ws, id],
        decode_row,
    )
    .optional()?
    .ok_or(LibraryError::PaperNotFound)
}

fn safe_field(text: &str, limit: usize) -> bool {
    text.len() <= limit && !text.chars().any(char::is_control)
}

fn normalize_doi(value: &str) -> Result<Option<String>> {
    let value = value.trim().to_ascii_lowercase();
    if value.is_empty() {
        return Ok(None);
    }
    let doi = ["https://doi.org/", "http://doi.org/", "doi:"]
        .iter()
        .find_map(|&prefix| value.strip_prefix(prefix))
        .unwrap_or(&value)
        .trim();
    let valid = doi
        .strip_prefix("10.")
        .and_then(|s| s.split_once('/'))
        .is_some_and(|(prefix, suffix)| {
            (4..=9).contains(&prefix.len())
                && prefix.bytes().all(|b| b.is_ascii_digit())
                && !suffix.is_empty()
        });
    if !valid || !safe_field(doi, 512) || doi.chars().any(char::is_whitespace) {
        return Err(LibraryError::InvalidMetadata);
    }
    Ok(Some(doi.to_owned()))
}

fn normalize_pmid(value: &str) -> Result<Option<String>> {
    let value = value.trim().to_ascii_lowercase();
    if value.is_empty() {
        return Ok(None);
    }
    // The compatibility importer stores the user's spelling verbatim and
    // accepts spaces on either side of the colon. Keep non-ID text invalid.
    let pmid = value
        .strip_prefix("pmid")
        .and_then(|tail| tail.trim_start().strip_prefix(':'))
        .unwrap_or(&value)
        .trim();
    if pmid.is_empty() || pmid.len() > 12 || !pmid.bytes().all(|b| b.is_ascii_digit()) {
        return Err(LibraryError::InvalidMetadata);
    }
    Ok(Some(pmid.to_owned()))
}

impl Metadata {
    fn apply(self, paper: &mut Paper) -> Result<()> {
        if let Some(value) = self.title {
            paper.title = value.trim().to_owned();
        }
        if let Some(value) = self.doi {
            paper.doi = normalize_doi(&value)?;
        }
        if let Some(value) = self.pmid {
            paper.pmid = normalize_pmid(&value)?;
        }
        if let Some(value) = self.authors {
            paper.authors = value;
        }
        if let Some(value) = self.tags {
            paper.tags = value;
        }
        if let Some(value) = self.notes {
            paper.notes = value;
        }
        if paper.title.is_empty()
            || !safe_field(&paper.title, 4096)
            || paper.authors.len() > 8192
            || paper.tags.len() > 256
            || paper
                .authors
                .iter()
                .chain(&paper.tags)
                .any(|s| !safe_field(s, 512))
            || paper.notes.len() > 256 * 1024
            || paper
                .notes
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t'))
        {
            return Err(LibraryError::InvalidMetadata);
        }
        Ok(())
    }
}

fn encode(values: &[String]) -> Result<String> {
    serde_json::to_string(values).map_err(|_| LibraryError::InvalidMetadata)
}

// Only an HTTP upload has a request owner. Local, terminal and legacy
// imports are durable operations and have no externally cancellable lifetime.
#[derive(Clone, Copy, Default)]
struct ImportRequest<'a>(Option<&'a Weak<()>>);

impl ImportRequest<'_> {
    fn active(self) -> bool {
        self.0.is_none_or(|request| request.strong_count() != 0)
    }

    fn check(self) -> Result<()> {
        self.active()
            .then_some(())
            .ok_or(LibraryError::ImportCancelled)
    }

    // Upgrade once inside the transaction, after waiting for the database
    // and checking the workspace instance. Cancellation cannot split writes.
    fn claim(self) -> Result<Option<Arc<()>>> {
        self.0
            .map(|request| request.upgrade().ok_or(LibraryError::ImportCancelled))
            .transpose()
    }
}

struct TextLimit<'a> {
    bytes: Vec<u8>,
    remaining: &'a std::cell::Cell<usize>,
    request: ImportRequest<'a>,
}

impl io::Write for TextLimit<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if !self.request.active() {
            // write_all retries Interrupted, so cancellation must be terminal.
            return Err(io::Error::other("upload cancelled"));
        }
        let left = self
            .remaining
            .get()
            .checked_sub(bytes.len())
            .ok_or_else(|| io::Error::other("text budget exceeded"))?;
        self.bytes
            .try_reserve(bytes.len())
            .map_err(io::Error::other)?;
        self.bytes.extend_from_slice(bytes);
        self.remaining.set(left);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn extract_pdf(bytes: &[u8], request: ImportRequest<'_>) -> Option<Vec<String>> {
    request.check().ok()?;
    let mut doc = pdf_extract::Document::load_mem(bytes).ok()?;
    request.check().ok()?;
    if doc.is_encrypted() {
        doc.decrypt("").ok()?;
    }
    request.check().ok()?;
    pdf::omit_image_data(&mut doc, request)?;
    let checked = crate::pdf::pages_while(&doc, MAX_PAGES, || request.active())?;
    pdf::extract_pages(&doc, &checked, request, MAX_TEXT_BYTES)
}

pub(super) struct Document {
    pub(super) paper: Paper,
    pages: Vec<String>,
}

// Both editions archive online results in a recognizable Markdown envelope.
// Only its abstract is evidence. In particular the old writer used a literal
// placeholder for absent abstracts. Classify the bytes, not editable tags, so
// renaming or re-importing the same archive cannot promote it to full text.
fn online_abstract(text: &str) -> Option<&str> {
    let (header, abstract_text) = text.split_once("\n\n## 摘要\n\n")?;
    let mut lines = header.lines();
    lines.next()?.strip_prefix("# ")?;
    if !lines.next()?.is_empty() {
        return None;
    }
    let prefix = match lines.next()? {
        "- 来源：pubmed" | "- 来源：crossref" => "- ",
        "来源：pubmed" | "来源：crossref" => "",
        _ => return None,
    };
    for label in [
        "标识：",
        "作者：",
        "期刊：",
        "发表时间：",
        "DOI：",
        "PMID：",
        "链接：",
    ] {
        lines.next()?.strip_prefix(prefix)?.strip_prefix(label)?;
    }
    if lines.next().is_some() {
        return None;
    }
    let body = abstract_text.trim();
    Some(if body == "该数据源未提供摘要。" {
        ""
    } else {
        body
    })
}

// Some("") represents a recognized, metadata-only archive. None means that
// extraction failed. Neither case should produce searchable postings.
pub(super) fn text_page(bytes: &[u8]) -> Option<&str> {
    let text = std::str::from_utf8(bytes)
        .ok()?
        .trim_start_matches('\u{feff}');
    if text.len() > MAX_TEXT_BYTES || text.trim().is_empty() || text.contains('\0') {
        return None;
    }
    Some(online_abstract(text).unwrap_or(text))
}

impl Document {
    pub(super) fn parse(filename: &str, bytes: &[u8], metadata: Metadata) -> Result<Self> {
        Self::parse_requested(filename, bytes, metadata, ImportRequest::default())
    }

    fn parse_requested(
        filename: &str,
        bytes: &[u8],
        metadata: Metadata,
        request: ImportRequest<'_>,
    ) -> Result<Self> {
        if bytes.is_empty() || bytes.len() > MAX_FILE_BYTES {
            return Err(LibraryError::InvalidSize);
        }
        if !safe_field(filename, 1024) || filename.contains(['/', '\\', ':']) {
            return Err(LibraryError::InvalidFormat);
        }
        let (title, extension) = filename
            .rsplit_once('.')
            .ok_or(LibraryError::InvalidFormat)?;
        let format = format!(".{}", extension.to_ascii_lowercase());
        let (status, pages) = match format.as_str() {
            ".pdf" => {
                let extracted = std::panic::catch_unwind(|| extract_pdf(bytes, request))
                    .ok()
                    .flatten();
                // A cancelled parse must not archive the original as a failed index.
                request.check()?;
                match extracted {
                    None => ("imported_with_index_error", Vec::new()),
                    Some(pages) if pages.iter().all(|p| p.trim().is_empty()) => {
                        ("ocr_required", pages)
                    }
                    Some(pages) => ("imported", pages),
                }
            }
            ".txt" | ".md" => match text_page(bytes) {
                Some("") => ("not_indexed", Vec::new()),
                Some(text) => ("imported", vec![text.to_owned()]),
                None => ("imported_with_index_error", Vec::new()),
            },
            ".ris" | ".bib" | ".tex" => ("not_indexed", Vec::new()),
            _ => return Err(LibraryError::InvalidFormat),
        };
        let now = timestamp(None)?;
        let mut paper = Paper {
            id: digest(bytes),
            title: title.trim().to_owned(),
            format,
            imported_at: now.clone(),
            updated_at: now,
            pages: pages.len() as u32,
            status: status.into(),
            authors: Vec::new(),
            doi: None,
            pmid: None,
            notes: String::new(),
            tags: Vec::new(),
        };
        metadata.apply(&mut paper)?;
        Ok(Self { paper, pages })
    }

    fn existing(&self, db: &Connection, ws: &str) -> Result<Option<Paper>> {
        let mut stmt = db.prepare(
            "SELECT id FROM papers WHERE workspace=?1 AND (id=?2 OR doi=?3 OR pmid=?4) LIMIT 2",
        )?;
        let mut matches = stmt.query_map(
            params![ws, self.paper.id, self.paper.doi, self.paper.pmid],
            |row| row.get::<_, String>(0),
        )?;
        let Some(id) = matches.next().transpose()? else {
            return Ok(None);
        };
        if matches.next().transpose()?.is_some() {
            return Err(LibraryError::IdentityConflict);
        }
        let old = get_paper(db, ws, &id)?;
        if matches!((&old.doi,&self.paper.doi), (Some(a),Some(b)) if a != b)
            || matches!((&old.pmid,&self.paper.pmid), (Some(a),Some(b)) if a != b)
        {
            return Err(LibraryError::IdentityConflict);
        }
        Ok(Some(old))
    }

    pub(super) fn store(self, db: &Connection, ws: &str, bytes: &[u8]) -> Result<ImportResult> {
        let mut warnings = Vec::new();
        let existing = self.existing(db, ws)?;
        let duplicate = existing.is_some();
        let mut paper = self.paper;
        if let Some(mut old) = existing {
            let original = original(db, ws, &old.id)?;
            if old.id != paper.id || old.format != paper.format {
                warnings.push("文献标识或内容重复，已保留先前的原件和索引。".into());
                return Ok(ImportResult {
                    paper: old,
                    duplicate,
                    warnings,
                });
            }
            if original != bytes {
                return Err(LibraryError::Integrity);
            }
            // Identical bytes may repair an incomplete index. Preserve edits,
            // and never replace a working index with a failed extraction.
            if matches!(
                paper.status.as_str(),
                "ocr_required" | "imported_with_index_error"
            ) && old.status == "imported"
            {
                warnings.push("重新提取失败，已保留先前索引。".into());
                return Ok(ImportResult {
                    paper: old,
                    duplicate,
                    warnings,
                });
            }
            old.pages = paper.pages;
            old.status = paper.status;
            paper = old;
            db.execute(
                "DELETE FROM pages WHERE workspace=?1 AND paper=?2",
                params![ws, paper.id],
            )?;
            db.execute(
                "UPDATE papers SET pages=?3,status=?4 WHERE workspace=?1 AND id=?2",
                params![ws, paper.id, paper.pages, paper.status],
            )?;
        } else {
            db.execute(
                "INSERT INTO papers(workspace,id,title,format,imported_at,updated_at,pages,status,authors,doi,pmid,notes,tags)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
                params![ws,paper.id,paper.title,paper.format,paper.imported_at,paper.updated_at,
                    paper.pages,paper.status,encode(&paper.authors)?,paper.doi,paper.pmid,paper.notes,encode(&paper.tags)?],
            )?;
            db.execute(
                "INSERT INTO originals(workspace,paper,content) VALUES (?1,?2,?3)",
                params![ws, paper.id, bytes],
            )?;
        }
        let empty_pages = self.pages.iter().filter(|s| s.trim().is_empty()).count();
        match paper.status.as_str() {
            "ocr_required" => warnings.push("PDF 无可提取文字，请识别文字后重新导入。".into()),
            "imported_with_index_error" => {
                warnings.push("已保留原件。文本提取失败或超出限制，未加入检索。".into())
            }
            "not_indexed" => warnings.push("已归档。此记录不参与正文检索。".into()),
            _ if empty_pages > 0 => warnings.push(format!("有 {empty_pages} 页未提取到文字。")),
            _ => (),
        }
        let indexed = retrieval::index(db, ws, &paper.id, &self.pages)?;
        if !indexed && paper.status == "imported" {
            paper.status = "imported_with_index_error".into();
            db.execute(
                "UPDATE papers SET status=?3 WHERE workspace=?1 AND id=?2",
                params![ws, paper.id, paper.status],
            )?;
            warnings.push("正文无可检索词，已保留原件。".into());
        }
        Ok(ImportResult {
            paper,
            duplicate,
            warnings,
        })
    }
}

fn original(db: &Connection, ws: &str, id: &str) -> Result<Vec<u8>> {
    let bytes: Vec<u8> = db
        .query_row(
            "SELECT content FROM originals WHERE workspace=?1 AND paper=?2",
            params![ws, id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(LibraryError::PaperNotFound)?;
    if digest(&bytes) != id {
        return Err(LibraryError::Integrity);
    }
    Ok(bytes)
}

impl Library {
    pub fn papers(&self, ws: &str) -> Result<Vec<Paper>> {
        self.transaction(Some(ws), false, |db| {
            let mut statement = db.prepare(&format!(
                "SELECT {COLUMNS} FROM papers WHERE workspace=?1 ORDER BY imported_at DESC,id"
            ))?;
            let rows = statement.query_map([ws], decode_row)?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    pub fn paper(&self, ws: &str, id: &str) -> Result<Paper> {
        self.transaction(Some(ws), false, |db| get_paper(db, ws, id))
    }

    pub fn import_file(&self, ws: &str, path: &Path) -> Result<ImportResult> {
        self.import_file_with_metadata(ws, path, Metadata::default())
    }

    pub fn import_file_with_metadata(
        &self,
        ws: &str,
        path: &Path,
        metadata: Metadata,
    ) -> Result<ImportResult> {
        let selection = self.workspace(ws)?;
        let filename = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or(LibraryError::InvalidFormat)?;
        let bytes = storage::read(path, MAX_FILE_BYTES)?;
        self.for_workspace(ws, &selection.instance_id)
            .import_bytes_with_metadata(ws, filename, &bytes, metadata)
    }

    pub fn import_bytes(&self, ws: &str, filename: &str, bytes: &[u8]) -> Result<ImportResult> {
        self.import_bytes_with_metadata(ws, filename, bytes, Metadata::default())
    }

    pub fn import_bytes_with_metadata(
        &self,
        ws: &str,
        filename: &str,
        bytes: &[u8],
        metadata: Metadata,
    ) -> Result<ImportResult> {
        self.import_bytes_for_request(ws, filename, bytes, metadata, None)
    }

    pub(crate) fn import_bytes_for_request(
        &self,
        ws: &str,
        filename: &str,
        bytes: &[u8],
        metadata: Metadata,
        owner: Option<&Weak<()>>,
    ) -> Result<ImportResult> {
        let request = ImportRequest(owner);
        request.check()?;
        let selection = self.workspace(ws)?;
        request.check()?;
        let document = Document::parse_requested(filename, bytes, metadata, request)?;
        request.check()?;
        self.for_workspace(ws, &selection.instance_id)
            .transaction(Some(ws), true, |db| {
                let _commit = request.claim()?;
                document.store(db, ws, bytes)
            })
    }

    pub fn update_paper(
        &self,
        ws: &str,
        id: &str,
        expected_updated_at: &str,
        changes: Metadata,
    ) -> Result<Paper> {
        self.transaction(Some(ws), true, |db| {
            let mut paper = get_paper(db, ws, id)?;
            if expected_updated_at != paper.updated_at {
                return Err(LibraryError::StalePaper);
            }
            changes.apply(&mut paper)?;
            paper.updated_at = timestamp(Some(expected_updated_at))?;
            if db.query_row(
                "SELECT EXISTS(SELECT 1 FROM papers WHERE workspace=?1 AND id<>?2 AND (doi=?3 OR pmid=?4))",
                params![ws,id,paper.doi,paper.pmid], |row| row.get::<_, bool>(0),
            )? {
                return Err(LibraryError::IdentityConflict);
            }
            db.execute(
                "UPDATE papers SET title=?3, authors=?4, doi=?5, pmid=?6, notes=?7, tags=?8, updated_at=?9
                 WHERE workspace=?1 AND id=?2",
                params![ws,id,paper.title,encode(&paper.authors)?,paper.doi,paper.pmid,paper.notes,encode(&paper.tags)?,paper.updated_at],
            )?;
            Ok(paper)
        })
    }

    pub fn delete_paper(&self, ws: &str, id: &str, confirm: &str) -> Result<()> {
        validate_id(id)?;
        if confirm != id {
            return Err(LibraryError::ConfirmationMismatch);
        }
        self.transaction(Some(ws), true, |db| {
            if db.execute(
                "DELETE FROM papers WHERE workspace=?1 AND id=?2",
                params![ws, id],
            )? != 1
            {
                return Err(LibraryError::PaperNotFound);
            }
            Ok(())
        })
    }

    pub fn original(&self, ws: &str, id: &str) -> Result<Vec<u8>> {
        validate_id(id)?;
        self.transaction(Some(ws), false, |db| original(db, ws, id))
    }

    /// Do not enqueue a cancelled preview behind a long in-process writer.
    /// Reuse the ordinary workspace check once the connection is available.
    fn preview_read<T>(
        &self,
        ws: &str,
        active: &impl Fn() -> bool,
        action: impl FnOnce(&Connection) -> Result<Option<T>>,
    ) -> Result<Option<T>> {
        use std::sync::TryLockError;
        if self.binding.is_none() {
            return Err(LibraryError::StaleWorkspace);
        }
        while active() {
            match self.connection.try_lock() {
                Ok(mut connection) => {
                    return self.transaction_on(&mut connection, Some(ws), false, |db| {
                        if active() { action(db) } else { Ok(None) }
                    });
                }
                Err(TryLockError::Poisoned(_)) => return Err(LibraryError::Storage),
                Err(TryLockError::WouldBlock) => {
                    std::thread::sleep(std::time::Duration::from_millis(5))
                }
            }
        }
        Ok(None)
    }

    pub(crate) fn preview_paper(
        &self,
        ws: &str,
        id: &str,
        active: impl Fn() -> bool,
    ) -> Result<Option<Paper>> {
        self.preview_read(ws, &active, |db| get_paper(db, ws, id).map(Some))
    }

    /// Take a bound snapshot. Copy only a size-checked BLOB. Release the
    /// transaction before hashing the original or opening any worker pipes.
    pub(crate) fn preview_source(
        &self,
        ws: &str,
        id: &str,
        imported_at: &str,
        page: u32,
        active: impl Fn() -> bool,
    ) -> Result<Option<(u32, Vec<u8>)>> {
        use sha2::{Digest, Sha256};
        let Some((pages, bytes)) = self.preview_read(ws, &active, |db| {
            let paper = get_paper(db, ws, id)?;
            if paper.imported_at != imported_at {
                return Err(LibraryError::StalePaper);
            }
            if paper.format != ".pdf" || !(1..=paper.pages).contains(&page) {
                return Err(LibraryError::PageNotFound);
            }
            if paper.pages as usize > MAX_PAGES {
                return Err(LibraryError::Integrity);
            }
            if !active() {
                return Ok(None);
            }
            let bytes: Vec<u8> = db
                .query_row(
                    "SELECT content FROM originals WHERE workspace=?1 AND paper=?2
                     AND typeof(content)='blob' AND length(content) BETWEEN 1 AND ?3",
                    params![ws, id, MAX_FILE_BYTES],
                    |row| row.get(0),
                )
                .optional()?
                .ok_or(LibraryError::Integrity)?;
            Ok(Some((paper.pages, bytes)))
        })?
        else {
            return Ok(None);
        };
        let mut hash = Sha256::new();
        for chunk in bytes.chunks(256 * 1024) {
            if !active() {
                return Ok(None);
            }
            hash.update(chunk);
        }
        if crate::checksum::hex(&hash.finalize()) != id {
            return Err(LibraryError::Integrity);
        }
        Ok(Some((pages, bytes)))
    }
}
