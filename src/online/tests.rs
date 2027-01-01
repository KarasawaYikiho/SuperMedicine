use super::*;
use serde_json::json;

const SAMPLE: &str = r#"<?xml version="1.0"?>
<!DOCTYPE PubmedArticleSet PUBLIC "-//NLM//DTD PubMedArticle//EN" "pubmed.dtd">
<PubmedArticleSet>
  <PubmedArticle>
    <MedlineCitation>
      <PMID>123</PMID>
      <Article>
        <Journal><JournalIssue><PubDate><Year>2024</Year></PubDate></JournalIssue>
        <Title>Journal</Title></Journal>
        <ArticleTitle>First <i>and</i> last</ArticleTitle>
        <Abstract>
          <AbstractText>Short &amp; <i>structured</i>.</AbstractText>
          <AbstractText>2 &#x3c; 3</AbstractText>
        </Abstract>
        <AuthorList>
          <Author><LastName>Lee</LastName><ForeName>Ann</ForeName></Author>
          <Author><CollectiveName>Review Group</CollectiveName></Author>
        </AuthorList>
      </Article>
    </MedlineCitation>
    <PubmedData>
      <ArticleIdList><ArticleId IdType="doi">10.1234/SAMPLE</ArticleId></ArticleIdList>
      <ReferenceList><Reference><ArticleIdList><ArticleId IdType="doi">10.1234/not-this</ArticleId></ArticleIdList></Reference></ReferenceList>
    </PubmedData>
  </PubmedArticle>
</PubmedArticleSet>"#;

#[test]
fn xml_preserves_inline_text_and_ignores_reference_identifiers() {
    let record = pubmed::article(SAMPLE, "123").unwrap();
    assert_eq!(record.title, "First and last");
    assert_eq!(record.authors, ["Ann Lee", "Review Group"]);
    assert_eq!(record.abstract_text, "Short & structured.\n\n2 < 3");
    assert_eq!(record.doi.as_deref(), Some("10.1234/SAMPLE"));
    assert_eq!(record.published, "2024");
    assert_eq!(
        serde_json::to_value(record).unwrap()["abstract"],
        "Short & structured.\n\n2 < 3"
    );
}

#[test]
fn missing_identity_truncation_and_custom_entities_fail_closed() {
    assert!(pubmed::article(SAMPLE, "125").is_err());
    assert!(pubmed::article(&SAMPLE.replace("<PMID>123</PMID>", ""), "123").is_err());
    assert!(pubmed::article(SAMPLE.trim_end_matches("</PubmedArticleSet>"), "123").is_err());
    assert!(pubmed::article(&SAMPLE.replace("&amp;", "&local;"), "123").is_err());
}

#[test]
fn conflicting_pubmed_ids_or_duplicate_citations_do_not_splice_two_articles() {
    let mismatch = SAMPLE.replace(
        "<PubmedData>",
        r#"<PubmedData><ArticleIdList><ArticleId IdType="pubmed">999</ArticleId></ArticleIdList>"#,
    );
    assert!(pubmed::article(&mismatch, "123").is_err());
    let duplicate = SAMPLE.replace(
        "</MedlineCitation>",
        "</MedlineCitation><MedlineCitation><Article><ArticleTitle>Another paper</ArticleTitle></Article></MedlineCitation>",
    );
    assert!(pubmed::article(&duplicate, "123").is_err());
    let nested = SAMPLE.replace(
        "<Reference>",
        "<Reference><MedlineCitation><Article><ArticleTitle>Other paper</ArticleTitle><Abstract><AbstractText>Foreign</AbstractText></Abstract></Article></MedlineCitation>",
    );
    assert_eq!(
        pubmed::article(&nested, "123").unwrap(),
        pubmed::article(SAMPLE, "123").unwrap()
    );
}

#[test]
fn crossref_detail_must_match_request_and_identifier_stays_in_one_segment() {
    let json = json!({"message":{
        "DOI":"10.1234/paper","title":["Title"],
        "abstract":"<jats:p>Example &amp; summary.</jats:p>",
        "author":[{"given":"First","family":"Last"}],
        "published-print":{"date-parts":[[2021,4,9]]},"URL":"file:///secret"
    }});
    let record = checked_crossref(&json, "10.1234/PAPER").unwrap();
    assert_eq!(record.authors, ["First Last"]);
    assert_eq!(record.abstract_text, "Example & summary.");
    assert_eq!(record.published, "2021-4-9");
    assert_eq!(record.url, "https://doi.org/10.1234/paper");
    assert!(checked_crossref(&json, "10.1234/unrelated").is_err());
    assert!(crossref_lookup("file:///secret").is_err());
    let url = crossref_lookup("10.1234/a?b#c").unwrap();
    assert_eq!(url.host_str(), Some("api.crossref.org"));
    assert_eq!(url.path_segments().unwrap().count(), 2);
    assert!(url.query().is_none() && url.fragment().is_none());
}

#[test]
fn imported_abstract_is_searchable_without_a_shared_download_cache() {
    let dir = tempfile::tempdir().unwrap();
    let library = Library::open(dir.path()).unwrap();
    library.create_workspace("a", None).unwrap();
    let record = pubmed::article(SAMPLE, "123").unwrap();
    let stored = archive(&library, "a", record.clone()).unwrap();
    assert_eq!(stored.paper.pmid.as_deref(), Some("123"));
    let hits = library.search("a", "structured", 3).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].text, record.abstract_text);
    assert!(library.search("a", "Journal", 3).unwrap().is_empty());
    assert!(library.search("a", "First", 3).unwrap().is_empty());
    let raw = String::from_utf8(library.original("a", &stored.paper.id).unwrap()).unwrap();
    assert!(raw.contains("期刊：Journal"));
    assert!(raw.contains("## 摘要"));
    assert!(archive(&library, "a", record).unwrap().duplicate);
    assert_eq!(library.workspace("a").unwrap().paper_count, 1);
}

#[test]
fn metadata_only_imports_are_archived_but_never_retrieved_as_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let library = Library::open(dir.path()).unwrap();
    library.create_workspace("a", None).unwrap();
    let mut record = pubmed::article(SAMPLE, "123").unwrap();
    record.abstract_text.clear();
    let stored = archive(&library, "a", record.clone()).unwrap();
    assert_eq!(stored.paper.status, "not_indexed");
    assert_eq!(stored.paper.format, ".ris");
    assert_eq!(stored.paper.pages, 0);
    assert_eq!(stored.paper.title, "First and last");
    let bytes = library.original("a", &stored.paper.id).unwrap();
    let ris = String::from_utf8(bytes).unwrap();
    assert!(ris.starts_with("TY  - GEN\r\nTI  - First and last\r\n"));
    assert!(ris.contains("AN  - 123\r\n"));
    assert!(ris.ends_with("ER  - \r\n"));
    assert!(library.search("a", "First", 3).unwrap().is_empty());
    assert!(archive(&library, "a", record).unwrap().duplicate);
}

#[tokio::test]
async fn reject_unknown_sources_and_invalid_ids_before_network() {
    assert!(search("arbitrary", "title", 1).await.is_err());
    assert!(search("pubmed", " ", 1).await.is_err());
    assert!(search("crossref", "title", 51).await.is_err());
    assert!(fetch("pubmed", "123&db=other").await.is_err());
    assert!(fetch("crossref", "10.abc/x").await.is_err());
}
