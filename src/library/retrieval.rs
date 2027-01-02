//! BM25 with persistent, workspace-local postings. SQLite's global FTS rank
//! would let papers in another workspace change the ordering of these results.
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::LazyLock,
};

use regex::Regex;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::{
    Library, LibraryError, ReaderTarget, Result,
    import::{MAX_FILE_BYTES, digest, get_paper, text_page},
};

const CHUNK_CHARS: usize = 1200;
const OVERLAP: usize = 150;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Evidence {
    pub paper_id: String,
    pub title: String,
    pub page: u32,
    pub text: String,
    pub score: f64,
    pub doi: Option<String>,
    pub pmid: Option<String>,
}

/// Counts from the same ranking pass as the returned, source-checked hits.
/// They never contain query text or names of non-matching documents.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct SearchDiagnostics {
    pub algorithm: &'static str,
    pub indexed_passages: usize,
    pub query_terms: usize,
    pub matched_terms: usize,
    pub matched_passages: usize,
    pub returned_passages: usize,
    pub limit: usize,
    pub truncated: bool,
}

#[derive(Debug, Serialize)]
pub struct SearchReport {
    pub hits: Vec<Evidence>,
    pub diagnostics: SearchDiagnostics,
}

struct Ranking {
    scores: Vec<(i64, f64)>,
    diagnostics: SearchDiagnostics,
}

/// Offsets are UTF-16 code units in the exact text returned by the reader.
/// Positions keep the result bounded without copying private passages.
#[derive(Debug, Serialize)]
pub struct PaperMatches {
    pub paper_id: String,
    pub pages: u32,
    pub hits: Vec<(u32, usize, usize)>,
    pub truncated: bool,
}

fn tokens(input: &str) -> Vec<String> {
    static WORD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"[\p{Han}]+|[a-z0-9α-ω][a-z0-9α-ω._-]*").expect("fixed token grammar")
    });
    let mut words = Vec::new();
    let lower = input.to_lowercase();
    for found in WORD.find_iter(&lower) {
        let value = found.as_str().trim_end_matches('.');
        let mut chars = value.chars();
        let Some(mut prev) = chars.next() else {
            continue;
        };
        if prev.is_ascii() || ('α'..='ω').contains(&prev) || chars.as_str().is_empty() {
            words.push(value.to_owned());
        } else {
            for current in chars {
                words.push(format!("{prev}{current}"));
                prev = current;
            }
        }
    }
    words
}

/// Scope instructions are not topical evidence. Keep them out of the
/// lexical query but never edit the original question passed to the model.
fn query_terms(query: &str) -> BTreeSet<String> {
    static SCOPE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
        r"(?i)(?:仅限|只限|仅|只)(?:可|能|允许)?(?:使用|用|依据|参考|根据|基于|查阅|从|于)?",
        r"(?:当前|所选|这个|该|本|我的)?(?:工作区|本地|已导入|已上传)(?:内|中|里|的|现有|已有|已导入|已上传|提供)*",
        r"(?:证据|论文|文献|资料|知识库|来源|文件|文档|材料|数据|检索结果|内容)?",
        r"|\b(?:(?:use|using|rely on|based on|from|cite) (?:only|solely|exclusively) ",
        r"|(?:only|solely|exclusively) (?:use|cite|rely on|based on|from) ",
        r"|(?:based|rely) (?:solely|only|exclusively) on )",
        r"(?:(?:the|my|this|current|selected|your) )*",
        r"(?:(?:evidence|papers|documents|sources|files|literature) (?:from|in) (?:the |this |my |current )*)?",
        r"(?:workspace|local|imported)(?: (?:evidence|papers|documents|sources|files|literature))?\b"
    )).expect("fixed scope grammar")
    });
    static FILLER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?i)\b(?:about|the|on|from|in|of|a|an|please|summarize|summarise|what|is|are)\b|请问|是否有|请总结|请检索|请回答|关于|总结|检索|回答"
    ).expect("fixed question grammar")
    });
    let normalized = query.split_whitespace().collect::<Vec<_>>().join(" ");
    let topic = SCOPE.replace_all(&normalized, " ");
    let words = if topic != normalized {
        tokens(&FILLER.replace_all(&topic, " "))
    } else {
        tokens(&topic)
    };
    words.into_iter().collect()
}

/// The reader's short prompts and the paper can be in different languages.
/// Expand only retrieval terms, never the question or cited passage text.
fn reader_terms(question: &str) -> BTreeSet<String> {
    let mut terms = query_terms(question);
    let lower = question.to_lowercase();
    for (intents, headings) in [
        (
            &[
                "概括",
                "总结",
                "摘要",
                "发现",
                "结论",
                "summar",
                "finding",
                "conclusion",
            ][..],
            "abstract results findings conclusion conclusions 摘要 结果 结论",
        ),
        (
            &["局限", "不足", "限制", "limitation", "weakness"][..],
            "limitations limitation discussion 局限 不足 讨论",
        ),
    ] {
        if intents.iter().any(|&word| lower.contains(word)) {
            terms.extend(tokens(headings));
        }
    }
    terms
}

/// Yield character-sized chunks while retaining exact offsets in the page.
/// char_indices avoids collecting every byte position of a large text file.
fn chunks(text: &str) -> impl Iterator<Item = (usize, usize)> + '_ {
    let mut start = 0;
    std::iter::from_fn(move || {
        if start == text.len() {
            return None;
        }
        let left = start;
        let mut chars = text[start..].char_indices();
        match chars.nth(CHUNK_CHARS) {
            Some((length, _)) => {
                let end = start + length;
                let overlap = text[start..end].char_indices().rev().nth(OVERLAP - 1)?.0;
                start += overlap;
                Some((left, end))
            }
            None => {
                start = text.len();
                Some((left, start))
            }
        }
    })
}

pub(super) fn index(
    db: &Connection,
    ws: &str,
    paper: &str,
    pages: &[String],
    duplicate: bool,
) -> Result<bool> {
    // A verified duplicate may repair the index. Deleting all pages would
    // cascade through chunks to saved evidence, even for an unchanged file.
    // Keep each surviving chunk ID and rebuild its postings in this transaction.
    // Collection revisions, offsets and digests are never rewritten here.
    let mut obsolete = BTreeSet::new();
    if duplicate {
        db.execute(
            "DELETE FROM pages WHERE workspace=?1 AND paper=?2 AND number>?3",
            params![ws, paper, pages.len()],
        )?;
        let mut old = db.prepare("SELECT id FROM chunks WHERE workspace=?1 AND paper=?2")?;
        obsolete = old
            .query_map(params![ws, paper], |row| row.get::<_, i64>(0))?
            .collect::<rusqlite::Result<_>>()?;
        db.execute(
            "DELETE FROM postings WHERE workspace=?1 AND chunk IN
             (SELECT id FROM chunks WHERE workspace=?1 AND paper=?2)",
            params![ws, paper],
        )?;
    }
    let mut upsert_page = db.prepare(
        "INSERT INTO pages(workspace,paper,number,body,digest) VALUES (?1,?2,?3,?4,?5)
         ON CONFLICT(workspace,paper,number) DO UPDATE SET body=excluded.body,digest=excluded.digest",
    )?;
    let mut upsert_chunk = db.prepare(
        "INSERT INTO chunks(workspace,paper,page,start,end_offset,words) VALUES (?1,?2,?3,?4,?5,?6)
         ON CONFLICT(workspace,paper,page,start) DO UPDATE SET end_offset=excluded.end_offset,words=excluded.words
         RETURNING id",
    )?;
    let mut insert_word =
        db.prepare("INSERT INTO postings(workspace,term,chunk,frequency) VALUES (?1,?2,?3,?4)")?;
    let mut indexed = false;
    for (offset, body) in pages.iter().enumerate() {
        let page = offset + 1;
        upsert_page.execute(params![ws, paper, page, body, digest(body.as_bytes())])?;
        for (start, end) in chunks(body) {
            let words = tokens(&body[start..end]);
            if words.is_empty() {
                continue;
            }
            indexed = true;
            let chunk = upsert_chunk
                .query_row(params![ws, paper, page, start, end, words.len()], |row| {
                    row.get::<_, i64>(0)
                })?;
            obsolete.remove(&chunk);
            let mut frequencies = BTreeMap::<String, usize>::new();
            for word in words {
                *frequencies.entry(word).or_default() += 1;
            }
            for (term, count) in frequencies {
                insert_word.execute(params![ws, term, chunk, count])?;
            }
        }
    }
    if !obsolete.is_empty() {
        let mut delete =
            db.prepare("DELETE FROM chunks WHERE workspace=?1 AND paper=?2 AND id=?3")?;
        for chunk in obsolete {
            delete.execute(params![ws, paper, chunk])?;
        }
    }
    Ok(indexed)
}

fn rank(
    db: &Connection,
    ws: &str,
    papers: Option<&str>,
    terms: &BTreeSet<String>,
    limit: usize,
) -> Result<Ranking> {
    let (indexed_passages, average): (usize, f64) = db.query_row(
        "SELECT count(*),COALESCE(avg(words),1.0) FROM chunks
         WHERE workspace=?1 AND (?2 IS NULL OR paper IN (SELECT value FROM json_each(?2)))",
        params![ws, papers],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let mut count = db.prepare(
        "SELECT count(*) FROM postings p WHERE p.workspace=?1 AND p.term=?2
         AND (?3 IS NULL OR EXISTS (SELECT 1 FROM chunks c
          WHERE c.workspace=p.workspace AND c.id=p.chunk
          AND c.paper IN (SELECT value FROM json_each(?3))))",
    )?;
    let mut postings = db.prepare(
        "SELECT p.chunk,p.frequency,c.words FROM postings p
         JOIN chunks c ON c.workspace=p.workspace AND c.id=p.chunk
         WHERE p.workspace=?1 AND p.term=?2
         AND (?3 IS NULL OR c.paper IN (SELECT value FROM json_each(?3)))",
    )?;
    let total = indexed_passages as f64;
    let mut scores = HashMap::<i64, f64>::new();
    let mut matched_terms = 0;
    for term in terms {
        let df: f64 = count.query_row(params![ws, term, papers], |row| row.get(0))?;
        if df == 0.0 {
            continue;
        }
        if df > total || average < 1.0 {
            return Err(LibraryError::Integrity);
        }
        matched_terms += 1;
        let weight = ((total - df + 0.5) / (df + 0.5)).ln_1p();
        let mut rows = postings.query(params![ws, term, papers])?;
        let mut seen = 0;
        while let Some(row) = rows.next()? {
            let id = row.get(0)?;
            let frequency: f64 = row.get(1)?;
            let length: f64 = row.get(2)?;
            if frequency < 1.0 || frequency > length {
                return Err(LibraryError::Integrity);
            }
            let norm = 1.5 * (0.25 + 0.75 * length / average);
            *scores.entry(id).or_default() += weight * (2.5 * frequency) / (frequency + norm);
            seen += 1;
        }
        if f64::from(seen) != df {
            return Err(LibraryError::Integrity);
        }
    }
    let matched_passages = scores.len();
    let mut ranked: Vec<_> = scores.into_iter().collect();
    let compare = |a: &(i64, f64), b: &(i64, f64)| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0));
    if ranked.len() > limit {
        ranked.select_nth_unstable_by(limit, compare);
        ranked.truncate(limit);
    }
    ranked.sort_unstable_by(compare);
    Ok(Ranking {
        diagnostics: SearchDiagnostics {
            algorithm: "BM25",
            indexed_passages,
            query_terms: terms.len(),
            matched_terms,
            matched_passages,
            returned_passages: ranked.len(),
            limit,
            truncated: matched_passages > limit,
        },
        scores: ranked,
    })
}

// Per-read-transaction cache only. A subsequent role, search or page request
// must see a changed or missing original, including edits by another process.
#[derive(Default)]
pub(super) struct Archives(BTreeMap<String, (u32, Option<String>)>);

impl Archives {
    fn verify(&mut self, db: &Connection, ws: &str, id: &str) -> Result<()> {
        if self.0.contains_key(id) {
            return Ok(());
        }
        let mut stmt = db.prepare(
            "SELECT p.format,p.pages,o.content FROM papers p
             LEFT JOIN originals o ON p.workspace=o.workspace AND p.id=o.paper
             WHERE p.workspace=?1 AND p.id=?2",
        )?;
        let mut rows = stmt.query(params![ws, id])?;
        let row = rows.next()?.ok_or(LibraryError::PageNotFound)?;
        let format: String = row.get(0)?;
        let pages: u32 = row.get(1)?;
        let rusqlite::types::ValueRef::Blob(bytes) = row.get_ref(2)? else {
            return Err(LibraryError::Integrity);
        };
        if bytes.is_empty() || bytes.len() > MAX_FILE_BYTES || digest(bytes) != id {
            return Err(LibraryError::Integrity);
        }
        let expected = match format.as_str() {
            _ if pages == 0 => None,
            ".pdf" => None,
            ".md" | ".txt" if pages == 1 => {
                let text = text_page(bytes)
                    .filter(|s| !s.is_empty())
                    .ok_or(LibraryError::Integrity)?;
                Some(digest(text.as_bytes()))
            }
            _ => return Err(LibraryError::Integrity),
        };
        self.0.insert(id.to_owned(), (pages, expected));
        Ok(())
    }

    pub(super) fn read_page(
        &mut self,
        db: &Connection,
        ws: &str,
        id: &str,
        page: u32,
    ) -> Result<String> {
        Ok(self.read_page_with_digest(db, ws, id, page)?.0)
    }

    pub(super) fn read_page_with_digest(
        &mut self,
        db: &Connection,
        ws: &str,
        id: &str,
        page: u32,
    ) -> Result<(String, String)> {
        self.verify(db, ws, id)?;
        let (count, expected) = self.0.get(id).ok_or(LibraryError::Integrity)?;
        if page == 0 || page > *count {
            return Err(LibraryError::PageNotFound);
        }
        let (body, hash): (String, String) = db
            .query_row(
                "SELECT body,digest FROM pages WHERE workspace=?1 AND paper=?2 AND number=?3",
                params![ws, id, page],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or(LibraryError::Integrity)?;
        if digest(body.as_bytes()) != hash || expected.as_ref().is_some_and(|value| value != &hash)
        {
            return Err(LibraryError::Integrity);
        }
        Ok((body, hash))
    }
}

/// Re-check every disclosed field against the same instance and a single
/// read snapshot. Never hold the SQLite transaction across a model request.
pub(crate) fn verify_sources(db: &Connection, ws: &str, evidence: &[Evidence]) -> Result<()> {
    let mut archives = Archives::default();
    let mut origin = db.prepare(
        "SELECT EXISTS(SELECT 1 FROM papers WHERE workspace=?1 AND id=?2 AND title=?3
         AND doi IS ?4 AND pmid IS ?5 AND status='imported')",
    )?;
    for item in evidence {
        let exists: bool = origin.query_row(
            params![ws, item.paper_id, item.title, item.doi, item.pmid],
            |row| row.get(0),
        )?;
        if !exists
            || item.text.is_empty()
            || !archives
                .read_page(db, ws, &item.paper_id, item.page)?
                .contains(item.text.as_str())
        {
            return Err(LibraryError::StalePaper);
        }
    }
    Ok(())
}

impl Library {
    pub(crate) fn sources_current(&self, ws: &str, evidence: &[Evidence]) -> bool {
        self.transaction(Some(ws), false, |db| verify_sources(db, ws, evidence))
            .is_ok()
    }
    pub fn page(&self, ws: &str, id: &str, page: u32) -> Result<String> {
        self.page_at_import(ws, id, page, None)
    }
    pub(crate) fn page_at_import(
        &self,
        ws: &str,
        id: &str,
        page: u32,
        imported_at: Option<&str>,
    ) -> Result<String> {
        self.transaction(Some(ws), false, |db| {
            if let Some(stamp) = imported_at
                && stamp != get_paper(db, ws, id)?.imported_at
            {
                return Err(LibraryError::StalePaper);
            }
            Archives::default().read_page(db, ws, id, page)
        })
    }

    pub fn find_in_paper(&self, ws: &str, id: &str, query: &str) -> Result<PaperMatches> {
        const LIMIT: usize = 10_000;
        let query = query.trim();
        if query.is_empty() || query.chars().count() > 160 || query.chars().any(char::is_control) {
            return Err(LibraryError::InvalidQuery);
        }
        let pattern = regex::RegexBuilder::new(&regex::escape(query))
            .case_insensitive(true)
            .build()
            .map_err(|_| LibraryError::InvalidQuery)?;
        self.transaction(Some(ws), false, |db| {
            let pages = get_paper(db, ws, id)?.pages;
            let mut result = PaperMatches {
                paper_id: id.to_owned(),
                pages,
                hits: Vec::new(),
                truncated: false,
            };
            let mut archive = Archives::default();
            for page in 1..=pages {
                let text = archive.read_page(db, ws, id, page)?;
                let (mut byte, mut offset) = (0, 0);
                for found in pattern.find_iter(&text) {
                    if result.hits.len() == LIMIT {
                        result.truncated = true;
                        return Ok(result);
                    }
                    // Advance from the previous match, never rescan a page prefix.
                    let start = offset + text[byte..found.start()].encode_utf16().count();
                    offset = start + found.as_str().encode_utf16().count();
                    byte = found.end();
                    result.hits.push((page, start, offset));
                }
            }
            Ok(result)
        })
    }

    pub fn search(&self, ws: &str, query: &str, limit: usize) -> Result<Vec<Evidence>> {
        self.search_within(ws, query, limit, None)
    }

    pub fn search_report(&self, ws: &str, query: &str, limit: usize) -> Result<SearchReport> {
        self.search_report_within(ws, query, limit, None, None)
    }

    // Keep the source coordinates private. The public search payload remains
    // unchanged and no second lookup can rebind an old hit to a new import.
    pub(crate) fn reader_search(
        &self,
        ws: &str,
        query: &str,
        limit: usize,
    ) -> Result<(Vec<Evidence>, Vec<ReaderTarget>)> {
        let mut targets = Vec::new();
        let report = self.search_report_within(ws, query, limit, None, Some(&mut targets))?;
        Ok((report.hits, targets))
    }

    /// Restrict score statistics and top-K selection together. Filtering a
    /// workspace-wide top K afterwards can lose the original topic entirely.
    pub(crate) fn search_within(
        &self,
        ws: &str,
        query: &str,
        limit: usize,
        papers: Option<&BTreeSet<String>>,
    ) -> Result<Vec<Evidence>> {
        Ok(self
            .search_report_within(ws, query, limit, papers, None)?
            .hits)
    }

    fn search_report_within(
        &self,
        ws: &str,
        query: &str,
        limit: usize,
        papers: Option<&BTreeSet<String>>,
        targets: Option<&mut Vec<ReaderTarget>>,
    ) -> Result<SearchReport> {
        if !(1..=100).contains(&limit) || query.trim().is_empty() || query.len() > 64 * 1024 {
            return Err(LibraryError::InvalidQuery);
        }
        let terms = query_terms(query);
        let papers = papers
            .map(serde_json::to_string)
            .transpose()
            .map_err(|_| LibraryError::InvalidQuery)?;
        self.transaction(Some(ws), false, |db| {
            Archives::default().retrieve(db, ws, papers.as_deref(), &terms, limit, targets)
        })
    }

    /// Resolve the visible page and ranked passages in one library snapshot.
    /// A highlighted passage narrows disclosure to the verified substring.
    pub(crate) fn reader_sources(
        &self,
        ws: &str,
        id: &str,
        page: u32,
        selection: &str,
        question: &str,
    ) -> Result<Vec<Evidence>> {
        self.transaction(Some(ws), false, |db| {
            let paper = get_paper(db, ws, id)?;
            let mut archives = Archives::default();
            let body = archives.read_page(db, ws, id, page)?;
            if paper.status != "imported" || body.trim().is_empty() {
                return Err(LibraryError::PageNotFound);
            }
            let text = if selection.is_empty() {
                body.trim().chars().take(4 * CHUNK_CHARS).collect()
            } else {
                // Web selections use LF even when the source file uses CRLF.
                let original = if body.contains(selection) {
                    selection.to_owned()
                } else {
                    selection.replace("\r\n", "\n").replace('\n', "\r\n")
                };
                if original.trim().is_empty() || !body.contains(&original) {
                    return Err(LibraryError::InvalidSelection);
                }
                original
            };
            let mut sources = vec![Evidence {
                paper_id: paper.id,
                title: paper.title,
                page,
                text,
                score: 0.0,
                doi: paper.doi,
                pmid: paper.pmid,
            }];
            if selection.is_empty() && (paper.pages > 1 || body.trim() != sources[0].text) {
                let terms = reader_terms(question);
                // Restrict ranking itself, so unrelated high scores cannot
                // crowd the selected paper out of a workspace-wide top K.
                let papers =
                    serde_json::to_string(&[id]).map_err(|_| LibraryError::InvalidQuery)?;
                let report = archives.retrieve(db, ws, Some(&papers), &terms, 10, None)?;
                for hit in report.hits {
                    if hit.page != page || !sources[0].text.contains(&hit.text) {
                        sources.push(hit);
                        if sources.len() == 6 {
                            break;
                        }
                    }
                }
            }
            Ok(sources)
        })
    }
}

impl Archives {
    fn retrieve(
        &mut self,
        db: &Connection,
        ws: &str,
        papers: Option<&str>,
        terms: &BTreeSet<String>,
        limit: usize,
        mut targets: Option<&mut Vec<ReaderTarget>>,
    ) -> Result<SearchReport> {
        let Ranking {
            scores,
            diagnostics,
        } = rank(db, ws, papers, terms, limit)?;
        let mut source = db.prepare(
            "SELECT p.id,p.title,c.page,p.doi,p.pmid,c.start,c.end_offset,p.imported_at,p.updated_at FROM chunks c
                 JOIN papers p ON c.workspace=p.workspace AND c.paper=p.id
                 WHERE c.workspace=?1 AND c.id=?2 AND p.status='imported'
                       AND (?3 IS NULL OR c.paper IN (SELECT value FROM json_each(?3)))",
        )?;
        let mut hits = Vec::with_capacity(scores.len());
        // Read each selected page just once, even if several overlapping
        // chunks from a long UTF-8 note hit. Restore rank order afterwards.
        let mut pages = BTreeMap::<(String, u32), Vec<(usize, usize, usize)>>::new();
        for (chunk, score) in scores {
            let (hit, start, end) = source.query_row(params![ws, chunk, papers], |row| {
                if let Some(ref mut targets) = targets {
                    targets.push(ReaderTarget {
                        id: row.get(0)?,
                        page: row.get(2)?,
                        start: row.get(5)?,
                        page_digest: None,
                        imported_at: row.get(7)?,
                        updated_at: row.get(8)?,
                    });
                }
                Ok((
                    Evidence {
                        paper_id: row.get(0)?,
                        title: row.get(1)?,
                        page: row.get(2)?,
                        doi: row.get(3)?,
                        pmid: row.get(4)?,
                        text: String::new(),
                        score,
                    },
                    row.get(5)?,
                    row.get(6)?,
                ))
            })?;
            pages
                .entry((hit.paper_id.clone(), hit.page))
                .or_default()
                .push((hits.len(), start, end));
            hits.push(hit);
        }
        for ((paper_id, page), ranges) in pages {
            let (body, checksum) = self.read_page_with_digest(db, ws, &paper_id, page)?;
            if let Some(ref mut targets) = targets {
                for &(index, _, _) in &ranges {
                    targets[index].page_digest = Some(checksum.clone());
                }
            }
            for (index, start, end) in ranges {
                let slice = body.get(start..end).ok_or(LibraryError::Integrity)?;
                if slice.chars().count() > CHUNK_CHARS
                    || !tokens(slice).iter().any(|term| terms.contains(term))
                {
                    return Err(LibraryError::Integrity);
                }
                hits[index].text = slice.to_owned();
            }
        }
        Ok(SearchReport { hits, diagnostics })
    }
}
