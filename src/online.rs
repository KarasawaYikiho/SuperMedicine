//! Crossref and PubMed discovery. Callers own the network permission prompt.
//! Provider URLs are constructed here, never followed from response metadata.
mod pubmed;
#[cfg(test)]
mod tests;

use std::{sync::LazyLock, time::Duration};

use regex::Regex;
use reqwest::{Client, Url, redirect::Policy};
use serde::Serialize;
use serde_json::Value;

use crate::{
    app::{Error, Result},
    library::{ImportResult, Library, Metadata, Paper},
};

const CROSSREF: &str = "https://api.crossref.org/works";
const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Record {
    pub source: String,
    pub external_id: String,
    pub title: String,
    pub authors: Vec<String>,
    #[serde(rename = "abstract")]
    pub abstract_text: String,
    pub doi: Option<String>,
    pub pmid: Option<String>,
    pub journal: String,
    pub published: String,
    pub url: String,
}

fn client() -> Result<Client> {
    Client::builder()
        .user_agent(concat!(
            "SuperMedicine/",
            env!("CARGO_PKG_VERSION"),
            " literature-search"
        ))
        .redirect(Policy::none())
        .https_only(true)
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|_| Error::Online)
}

async fn get(client: &Client, url: Url) -> Result<String> {
    let mut response = client
        .get(url)
        .header("Accept", "application/json, application/xml;q=0.9")
        .send()
        .await
        .map_err(|_| Error::Online)?;
    if !response.status().is_success()
        || response
            .content_length()
            .is_some_and(|n| n > MAX_RESPONSE_BYTES as u64)
    {
        return Err(Error::Online);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| Error::Online)? {
        if chunk.len() > MAX_RESPONSE_BYTES - bytes.len() {
            return Err(Error::Online);
        }
        bytes.extend_from_slice(&chunk);
    }
    String::from_utf8(bytes).map_err(|_| Error::Online)
}

async fn json(client: &Client, url: Url) -> Result<Value> {
    serde_json::from_str(&get(client, url).await?).map_err(|_| Error::Online)
}

fn clean(value: &str) -> String {
    value
        .split_whitespace()
        .map(|part| {
            part.chars()
                .filter(|c| {
                    !c.is_control() && !matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                })
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn markup(value: &Value) -> String {
    static TAG: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"</?[a-zA-Z][^<>]*>").expect("fixed tag grammar"));
    let text = TAG.replace_all(value.as_str().unwrap_or_default(), " ");
    let unescaped = quick_xml::escape::unescape(&text).unwrap_or_else(|_| text.as_ref().into());
    clean(&unescaped)
}

fn valid_doi(value: &str) -> bool {
    static DOI: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^10\.[0-9]{4,9}/[^\s\p{Cc}]+$").expect("fixed DOI grammar"));
    value.len() <= 256 && DOI.is_match(value)
}

fn crossref(value: &Value) -> Result<Record> {
    let doi = value["DOI"]
        .as_str()
        .map(str::trim)
        .filter(|d| valid_doi(d))
        .ok_or(Error::Online)?;
    let mut title = markup(&value["title"][0]);
    if title.is_empty() {
        title = markup(&value["title"]);
    }
    if title.is_empty() {
        return Err(Error::Online);
    }
    let authors = value["author"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let name = format!("{} {}", markup(&item["given"]), markup(&item["family"]));
            let name = if name.trim().is_empty() {
                markup(&item["name"])
            } else {
                name.trim().to_owned()
            };
            (!name.is_empty()).then_some(name)
        })
        .collect();
    let published = ["published-print", "published-online", "published"]
        .iter()
        .find_map(|&field| {
            let date = value[field]["date-parts"][0].as_array()?;
            let parts = date
                .iter()
                .take(3)
                .filter_map(Value::as_u64)
                .map(|n| n.to_string())
                .collect::<Vec<_>>();
            (!parts.is_empty()).then(|| parts.join("-"))
        })
        .unwrap_or_default();
    let mut url = Url::parse("https://doi.org/").map_err(|_| Error::Online)?;
    url.set_path(doi);
    Ok(Record {
        source: "crossref".into(),
        external_id: doi.into(),
        title,
        authors,
        abstract_text: markup(&value["abstract"]),
        doi: Some(doi.into()),
        pmid: None,
        journal: markup(&value["container-title"][0]),
        published,
        url: url.to_string(),
    })
}

fn crossref_lookup(identifier: &str) -> Result<Url> {
    if !valid_doi(identifier) {
        return Err(Error::Invalid("Crossref 需要有效 DOI。"));
    }
    let mut url = Url::parse(CROSSREF).map_err(|_| Error::Online)?;
    url.path_segments_mut()
        .map_err(|_| Error::Online)?
        .push(identifier);
    Ok(url)
}

fn checked_crossref(value: &Value, id: &str) -> Result<Record> {
    let record = crossref(&value["message"])?;
    if !record.external_id.eq_ignore_ascii_case(id) {
        return Err(Error::Online);
    }
    Ok(record)
}

/// Only the typed search term and result count are sent to the selected source.
pub async fn search(source: &str, q: &str, limit: usize) -> Result<Vec<Record>> {
    let q = q.trim();
    if q.is_empty()
        || q.chars().count() > 500
        || q.chars().any(char::is_control)
        || !(1..=50).contains(&limit)
    {
        return Err(Error::Invalid(
            "检索词须为 1 到 500 字，返回数量须为 1 到 50。",
        ));
    }
    match source {
        "crossref" => {
            let mut url = Url::parse(CROSSREF).map_err(|_| Error::Online)?;
            url.query_pairs_mut()
                .append_pair("query.bibliographic", q)
                .append_pair("rows", &limit.to_string());
            let parsed = json(&client()?, url).await?;
            let items = parsed["message"]["items"].as_array().ok_or(Error::Online)?;
            items.iter().take(limit).map(crossref).collect()
        }
        "pubmed" => pubmed::search(&client()?, q, limit).await,
        _ => Err(Error::Invalid("请选择 PubMed 或 Crossref。")),
    }
}

async fn fetch(source: &str, external_id: &str) -> Result<Record> {
    let id = external_id.trim();
    match source {
        "crossref" => {
            let url = crossref_lookup(id)?;
            checked_crossref(&json(&client()?, url).await?, id)
        }
        "pubmed" => pubmed::fetch(&client()?, id).await,
        _ => Err(Error::Invalid("请选择 PubMed 或 Crossref。")),
    }
}

// Bibliographic metadata must not become answer evidence just because a
// query matches the title. The library archives RIS without indexing it.
fn bibliography(record: &Record) -> String {
    let mut ris = String::from("TY  - GEN\r\n");
    let mut field = |tag: &str, text: &str| {
        let text = clean(text);
        if !text.is_empty() {
            ris.push_str(&format!("{tag}  - {text}\r\n"));
        }
    };
    field("TI", &record.title);
    for name in &record.authors {
        field("AU", name);
    }
    field("T2", &record.journal);
    field("DA", &record.published);
    field("DB", &record.source);
    field("AN", &record.external_id);
    if let Some(doi) = &record.doi {
        field("DO", doi);
    }
    field("UR", &record.url);
    ris.push_str("ER  - \r\n");
    ris
}

fn archive(library: &Library, ws: &str, record: Record) -> Result<ImportResult> {
    let no_abstract = record.abstract_text.trim().is_empty();
    let (filename, text) = if no_abstract {
        ("record.ris", bibliography(&record))
    } else {
        let text = format!(
            "# {}\n\n来源：{}\n标识：{}\n作者：{}\n期刊：{}\n发表时间：{}\nDOI：{}\nPMID：{}\n链接：{}\n\n## 摘要\n\n{}\n",
            record.title,
            record.source,
            record.external_id,
            record.authors.join(", "),
            record.journal,
            record.published,
            record.doi.as_deref().unwrap_or_default(),
            record.pmid.as_deref().unwrap_or_default(),
            record.url,
            record.abstract_text,
        );
        ("record.md", text)
    };
    let metadata = Metadata {
        title: Some(record.title),
        authors: Some(record.authors),
        doi: record.doi,
        pmid: record.pmid,
        notes: Some(format!(
            "从 {} 导入的文献记录，原始链接 {}",
            record.source, record.url
        )),
        tags: Some(vec!["online-import".into(), record.source]),
    };
    let mut result = library.import_bytes_with_metadata(ws, filename, text.as_bytes(), metadata)?;
    if !result.duplicate {
        result.warnings.push(if no_abstract {
            "来源未提供摘要，仅保存 RIS 题录，不作为问答证据。".into()
        } else {
            "已保存题录和摘要，未下载论文全文。".into()
        });
    }
    Ok(result)
}

pub async fn import(
    library: &Library,
    ws: &str,
    source: &str,
    external_id: &str,
) -> Result<ImportResult> {
    let selection = library.workspace(ws)?;
    let bound = library.for_workspace(ws, &selection.instance_id);
    let record = fetch(source, external_id).await?;
    tokio::task::spawn_blocking(move || archive(&bound, &selection.id, record))
        .await
        .map_err(|_| Error::Internal)?
}

/// Only an existing identifier goes online. Keep human annotations and
/// curated title/authors, and fail closed on conflicting returned identifiers.
pub async fn enrich(
    library: &Library,
    ws: &str,
    id: &str,
    expected_updated_at: &str,
) -> Result<Paper> {
    let selection = library.workspace(ws)?;
    let bound = library.for_workspace(ws, &selection.instance_id);
    let current = bound.paper(ws, id)?;
    if current.updated_at != expected_updated_at {
        return Err(crate::library::LibraryError::StalePaper.into());
    }
    let record = if let Some(pmid) = &current.pmid {
        fetch("pubmed", pmid).await?
    } else if let Some(doi) = &current.doi {
        fetch("crossref", doi).await?
    } else {
        return Err(Error::Invalid("请先填写文献的 DOI 或 PMID。"));
    };
    if matches!((&current.doi,&record.doi),(Some(a),Some(b)) if !a.eq_ignore_ascii_case(b))
        || matches!((&current.pmid,&record.pmid),(Some(a),Some(b)) if a!=b)
    {
        return Err(Error::Online);
    }
    let fields = Metadata {
        title: (current.title == current.id).then_some(record.title),
        authors: current.authors.is_empty().then_some(record.authors),
        doi: current.doi.is_none().then_some(record.doi).flatten(),
        pmid: current.pmid.is_none().then_some(record.pmid).flatten(),
        ..Metadata::default()
    };
    Ok(bound.update_paper(ws, id, expected_updated_at, fields)?)
}
