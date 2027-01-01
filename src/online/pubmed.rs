use std::time::Duration;

use quick_xml::{Reader, events::Event};
use reqwest::{Client, Url};
use serde_json::Value;
use tokio::{sync::Mutex, time::Instant};

use super::{Error, Record, Result, clean, get, json, markup, valid_doi};

const EUTILS: &str = "https://eutils.ncbi.nlm.nih.gov/entrez/eutils/";

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 12 && id.bytes().all(|b| b.is_ascii_digit())
}

fn endpoint(operation: &str, fields: &[(&str, &str)]) -> Result<Url> {
    let mut url = Url::parse(&format!("{EUTILS}{operation}.fcgi")).map_err(|_| Error::Online)?;
    url.query_pairs_mut()
        .append_pair("db", "pubmed")
        .extend_pairs(fields.iter().copied());
    Ok(url)
}

/// NCBI permits at most three E-utilities calls per second without an API key.
async fn throttle() {
    static NEXT: Mutex<Option<Instant>> = Mutex::const_new(None);
    let mut slot = NEXT.lock().await;
    if let Some(next) = *slot {
        tokio::time::sleep_until(next).await;
    }
    *slot = Some(Instant::now() + Duration::from_millis(350));
}

pub(super) async fn search(client: &Client, q: &str, limit: usize) -> Result<Vec<Record>> {
    let url = endpoint(
        "esearch",
        &[
            ("term", q),
            ("retmode", "json"),
            ("retmax", &limit.to_string()),
        ],
    )?;
    throttle().await;
    let raw = json(client, url).await?;
    let ids = raw["esearchresult"]["idlist"]
        .as_array()
        .ok_or(Error::Online)?
        .iter()
        .take(limit)
        .map(|item| item.as_str().filter(|id| valid_id(id)).ok_or(Error::Online))
        .collect::<Result<Vec<_>>>()?;
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let url = endpoint("esummary", &[("id", &ids.join(",")), ("retmode", "json")])?;
    throttle().await;
    let response = json(client, url).await?;
    let records = response["result"].as_object().ok_or(Error::Online)?;
    ids.into_iter()
        .map(|id| summary(id, records.get(id).ok_or(Error::Online)?))
        .collect()
}

fn base(id: &str) -> Record {
    Record {
        source: "pubmed".into(),
        external_id: id.to_owned(),
        title: String::new(),
        authors: Vec::new(),
        abstract_text: String::new(),
        doi: None,
        pmid: Some(id.to_owned()),
        journal: String::new(),
        published: String::new(),
        url: format!("https://pubmed.ncbi.nlm.nih.gov/{id}/"),
    }
}

fn summary(id: &str, item: &Value) -> Result<Record> {
    let mut record = base(id);
    record.title = markup(&item["title"]);
    if record.title.is_empty() || item["uid"].as_str() != Some(id) {
        return Err(Error::Online);
    }
    record.authors = item["authors"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|a| markup(&a["name"]))
        .filter(|s| !s.is_empty())
        .collect();
    record.doi = item["articleids"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|item| item["idtype"].as_str() == Some("doi"))
        .and_then(|item| item["value"].as_str())
        .map(str::trim)
        .filter(|d| valid_doi(d))
        .map(str::to_owned);
    record.journal = markup(&item["fulljournalname"]);
    if record.journal.is_empty() {
        record.journal = markup(&item["source"]);
    }
    record.published = markup(&item["pubdate"]);
    Ok(record)
}

pub(super) async fn fetch(client: &Client, id: &str) -> Result<Record> {
    if !valid_id(id) {
        return Err(Error::Invalid("PubMed 需要有效的数字 PMID。"));
    }
    let url = endpoint("efetch", &[("id", id), ("retmode", "xml")])?;
    throttle().await;
    article(&get(client, url).await?, id)
}

#[derive(Default)]
struct Frame {
    name: String,
    text: String,
    id_type: String,
}

#[derive(Default)]
struct Author {
    given: String,
    family: String,
    collective: String,
}

fn append(stack: &mut [Frame], value: &str) -> Result<()> {
    if let Some(frame) = stack.last_mut() {
        frame.text.push_str(value);
    } else if !value.trim().is_empty() {
        return Err(Error::Online);
    }
    Ok(())
}

/// Limit nesting and parse text nodes only. A PubMed response may include a
/// public DOCTYPE. No external DTD or custom entity is ever fetched or expanded.
pub(super) fn article(xml: &str, id: &str) -> Result<Record> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().expand_empty_elements = true;
    let mut stack = Vec::<Frame>::new();
    let mut record = base(id);
    let mut author = Author::default();
    let mut paragraphs = Vec::new();
    let mut found = false;
    let mut verified = false;
    let mut citation_seen = false;
    let mut article_seen = false;
    let mut root = false;
    loop {
        match reader.read_event().map_err(|_| Error::Online)? {
            Event::Start(tag) => {
                if stack.len() >= 48 {
                    return Err(Error::Online);
                }
                let name = tag.local_name().as_ref().to_owned();
                if stack.is_empty() {
                    if name != "PubmedArticleSet" || root {
                        return Err(Error::Online);
                    }
                    root = true;
                }
                if name == "PubmedArticle" {
                    if found || stack.len() != 1 {
                        return Err(Error::Online);
                    }
                    found = true;
                }
                if name == "MedlineCitation" && stack.len() == 2 && stack[1].name == "PubmedArticle"
                {
                    if citation_seen {
                        return Err(Error::Online);
                    }
                    citation_seen = true;
                }
                if name == "Article"
                    && stack.len() == 3
                    && stack[1].name == "PubmedArticle"
                    && stack[2].name == "MedlineCitation"
                {
                    if article_seen {
                        return Err(Error::Online);
                    }
                    article_seen = true;
                }
                if name == "Author" {
                    author = Author::default();
                }
                let mut id_type = String::new();
                if name == "ArticleId" {
                    for attr in tag.attributes() {
                        let attr = attr.map_err(|_| Error::Online)?;
                        if attr.key.as_ref() == "IdType" {
                            id_type = attr.value.to_ascii_lowercase();
                        }
                    }
                }
                stack.push(Frame {
                    name,
                    id_type,
                    text: String::new(),
                });
            }
            Event::Text(text) => append(&mut stack, &text.xml10_content())?,
            Event::CData(data) => append(&mut stack, &data.xml10_content())?,
            Event::GeneralRef(reference) => {
                let name = reference.xml10_content();
                let raw = format!("&{name};");
                append(
                    &mut stack,
                    &quick_xml::escape::unescape(&raw).map_err(|_| Error::Online)?,
                )?;
            }
            Event::End(_) => {
                let node = stack.pop().ok_or(Error::Online)?;
                if stack
                    .get(1)
                    .is_some_and(|article| article.name == "PubmedArticle")
                {
                    let depth = stack.len();
                    let parent = stack.last().map(|s| s.name.as_str()).unwrap_or_default();
                    let path = |names: &[&str]| {
                        depth == 2 + names.len()
                            && stack[2..]
                                .iter()
                                .zip(names)
                                .all(|(frame, n)| frame.name == *n)
                    };
                    match (parent, node.name.as_str()) {
                        ("MedlineCitation", "PMID") if depth == 3 => {
                            if verified || node.text.trim() != id {
                                return Err(Error::Online);
                            }
                            verified = true;
                        }
                        ("Article", "ArticleTitle") if path(&["MedlineCitation", "Article"]) => {
                            if !record.title.is_empty() {
                                return Err(Error::Online);
                            }
                            record.title = clean(&node.text);
                        }
                        ("Author", "ForeName") => author.given = clean(&node.text),
                        ("Author", "LastName") => author.family = clean(&node.text),
                        ("Author", "CollectiveName") => author.collective = clean(&node.text),
                        ("AuthorList", "Author")
                            if path(&["MedlineCitation", "Article", "AuthorList"]) =>
                        {
                            let personal = clean(&format!("{} {}", author.given, author.family));
                            let name = if personal.is_empty() {
                                author.collective.clone()
                            } else {
                                personal
                            };
                            if !name.is_empty() {
                                record.authors.push(name);
                            }
                        }
                        ("Abstract", "AbstractText")
                            if path(&["MedlineCitation", "Article", "Abstract"]) =>
                        {
                            let text = clean(&node.text);
                            if !text.is_empty() {
                                paragraphs.push(text);
                            }
                        }
                        ("Journal", "Title")
                            if path(&["MedlineCitation", "Article", "Journal"]) =>
                        {
                            record.journal = clean(&node.text)
                        }
                        ("PubDate", "Year")
                            if path(&[
                                "MedlineCitation",
                                "Article",
                                "Journal",
                                "JournalIssue",
                                "PubDate",
                            ]) =>
                        {
                            record.published = clean(&node.text);
                        }
                        ("ArticleIdList", "ArticleId")
                            if node.id_type == "pubmed"
                                && path(&["PubmedData", "ArticleIdList"])
                                && node.text.trim() != id =>
                        {
                            return Err(Error::Online);
                        }
                        ("ArticleIdList", "ArticleId")
                            if node.id_type == "doi" && path(&["PubmedData", "ArticleIdList"]) =>
                        {
                            let doi = node.text.trim();
                            if !valid_doi(doi)
                                || record
                                    .doi
                                    .as_ref()
                                    .is_some_and(|d| !d.eq_ignore_ascii_case(doi))
                            {
                                return Err(Error::Online);
                            }
                            record.doi = Some(doi.to_owned());
                        }
                        _ => (),
                    }
                }
                // Preserve inline superscripts, italics and mixed text in the
                // title/abstract without concatenating sibling XML records.
                if stack
                    .iter()
                    .any(|frame| matches!(frame.name.as_str(), "ArticleTitle" | "AbstractText"))
                {
                    append(&mut stack, &node.text)?;
                }
            }
            Event::Eof => break,
            _ => (),
        }
    }
    if !stack.is_empty() || !verified || !found || record.title.is_empty() {
        return Err(Error::Online);
    }
    record.abstract_text = paragraphs.join("\n\n");
    Ok(record)
}
