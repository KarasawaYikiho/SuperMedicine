use std::fs;

use super::*;
use tempfile::TempDir;

fn library() -> (TempDir, Library) {
    let root = tempfile::tempdir().unwrap();
    let lib = Library::open(root.path()).unwrap();
    lib.create_workspace("a", Some("甲组")).unwrap();
    lib.create_workspace("b", None).unwrap();
    (root, lib)
}

#[test]
fn identities_confirmations_and_process_reopen() {
    let (root, lib) = library();
    for slug in ["", "../x", "foo/bar", "X", "a_", "-abc", "study-"] {
        assert!(lib.create_workspace(slug, None).is_err());
    }
    assert!(lib.create_workspace("a", None).is_err());
    let ws = lib.workspace("a").unwrap();
    let old = lib.for_workspace("a", &ws.instance_id);
    assert!(old.workspace("b").is_err());
    assert!(lib.delete_workspace("a", "b").is_err());
    let second = Library::open(root.path()).unwrap();
    assert_eq!(ws, second.workspace("a").unwrap());
    second.delete_workspace("a", "a").unwrap();
    let next = second.create_workspace("a", None).unwrap();
    assert_ne!(ws.instance_id, next.instance_id);
    assert!(matches!(
        old.import_bytes("a", "old.txt", b"stale"),
        Err(LibraryError::StaleWorkspace)
    ));
    assert!(old.delete_workspace("a", "a").is_err());
    assert!(
        old.for_workspace("a", &next.instance_id)
            .workspace("a")
            .is_err()
    );
    assert_eq!(lib.workspace("a").unwrap().paper_count, 0);
}

#[test]
fn imported_files_are_independent_of_the_source_and_reindex_is_atomic() {
    let (root, lib) = library();
    let path = root.path().join("全文.MD");
    fs::write(&path, "文本测试 omega").unwrap();
    let first = lib.import_file("a", &path).unwrap();
    assert_eq!(first.paper.title, "全文");
    assert_eq!(first.paper.status, "imported");
    assert!(!first.duplicate);
    fs::write(&path, "replacement").unwrap();
    assert_eq!(
        lib.original("a", &first.paper.id).unwrap(),
        "文本测试 omega".as_bytes()
    );
    assert!(lib.original("b", &first.paper.id).is_err());
    let edit = Metadata {
        title: Some("新标题".into()),
        ..Metadata::default()
    };
    lib.update_paper("a", &first.paper.id, &first.paper.updated_at, edit.clone())
        .unwrap();
    assert!(matches!(
        lib.update_paper("a", &first.paper.id, &first.paper.updated_at, edit),
        Err(LibraryError::StalePaper)
    ));
    lib.transaction(Some("a"), true, |tx| {
        tx.execute("DELETE FROM pages WHERE workspace='a'", [])?;
        Ok(())
    })
    .unwrap();
    let repaired = lib
        .import_bytes("a", "changed.md", "文本测试 omega".as_bytes())
        .unwrap();
    assert!(repaired.duplicate);
    assert_eq!(repaired.paper.title, "新标题");
    assert_eq!(lib.search("a", "文本测试", 2).unwrap()[0].title, "新标题");
    let id = &first.paper.id;
    assert!(lib.delete_paper("a", id, "other").is_err());
    lib.delete_paper("a", id, id).unwrap();
    assert!(lib.search("a", "文本测试", 2).unwrap().is_empty());
    assert!(lib.original("a", id).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"replacement");
}

#[test]
fn duplicate_identifiers_never_attach_different_text_to_a_paper() {
    let (_root, lib) = library();
    let fields = Metadata {
        doi: Some("https://doi.org/10.1234/aBC".into()),
        pmid: Some("PMID: 123".into()),
        ..Metadata::default()
    };
    let first = lib
        .import_bytes_with_metadata("a", "a.md", b"quasar", fields)
        .unwrap();
    let duplicate = lib
        .import_bytes_with_metadata(
            "a",
            "b.txt",
            b"unrelated",
            Metadata {
                doi: Some("doi:10.1234/abc".into()),
                ..Metadata::default()
            },
        )
        .unwrap();
    assert!(duplicate.duplicate);
    assert_eq!(duplicate.paper, first.paper);
    assert!(lib.search("a", "unrelated", 4).unwrap().is_empty());
    assert_eq!(
        lib.search("a", "quasar", 4).unwrap()[0].pmid.as_deref(),
        Some("123")
    );
    assert!(matches!(
        lib.import_bytes_with_metadata(
            "a",
            "c.txt",
            b"another",
            Metadata {
                pmid: Some("123".into()),
                doi: Some("10.1234/other".into()),
                ..Metadata::default()
            }
        ),
        Err(LibraryError::IdentityConflict)
    ));
    assert_eq!(lib.workspace("a").unwrap().paper_count, 1);
}

#[test]
fn ranking_uses_local_document_frequency_and_ignores_scope_instructions() {
    let (_root, lib) = library();
    for text in ["same. term", "same term", "term term term", "other"] {
        lib.import_bytes("a", "note.md", text.as_bytes()).unwrap();
    }
    let hits = lib.search("a", "same same term", 5).unwrap();
    assert_eq!(hits.len(), 3);
    assert_eq!(hits[0].score, hits[1].score);
    assert!((hits[0].score - (2f64.ln() + (1.5_f64 / 3.5).ln_1p())).abs() < 1e-12);
    lib.import_bytes("b", "note.md", b"same same").unwrap();
    assert_eq!(hits, lib.search("a", "same term", 5).unwrap());
    lib.import_bytes("a", "paper.txt", "工作区证据 workspace evidence".as_bytes())
        .unwrap();
    for q in [
        "Use only workspace evidence about quasar",
        "仅依据当前工作区证据，是否有 quasar？",
    ] {
        assert!(lib.search("a", q, 5).unwrap().is_empty());
    }
}

#[test]
fn search_diagnostics_are_local_and_count_candidates_before_truncation() {
    let (_root, lib) = library();
    for text in ["first alpha", "second alpha", "third beta"] {
        lib.import_bytes("a", "note.md", text.as_bytes()).unwrap();
    }
    lib.import_bytes("b", "other.md", b"alpha privatekeyword")
        .unwrap();
    let report = lib
        .search_report("a", "alpha alpha privatekeyword", 1)
        .unwrap();
    assert_eq!(report.hits, lib.search("a", "alpha", 1).unwrap());
    assert_eq!(
        report.diagnostics,
        SearchDiagnostics {
            algorithm: "BM25",
            indexed_passages: 3,
            query_terms: 2,
            matched_terms: 1,
            matched_passages: 2,
            returned_passages: 1,
            limit: 1,
            truncated: true,
        }
    );
    assert!(
        !serde_json::to_string(&report)
            .unwrap()
            .contains("privatekeyword")
    );
    let miss = lib.search_report("a", "privatekeyword", 20).unwrap();
    assert!(miss.hits.is_empty() && !miss.diagnostics.truncated);
    assert_eq!(miss.diagnostics.matched_terms, 0);
    assert_eq!(miss.diagnostics.indexed_passages, 3);
    assert!(lib.search_report("a", "alpha", 0).is_err());
}

#[test]
fn unicode_offsets_recover_verbatim_text_and_corruption_blocks_search() {
    let (_root, lib) = library();
    let text = format!("{} 维度检索 {}", "甲".repeat(1196), "乙".repeat(1400));
    let paper = lib
        .import_bytes("a", "paper.md", text.as_bytes())
        .unwrap()
        .paper;
    let hits = lib.search("a", "维度检索", 4).unwrap();
    assert_eq!(hits.len(), 2);
    for hit in hits {
        let page = lib.page("a", &paper.id, hit.page).unwrap();
        assert_eq!(page, text);
        assert!(page.contains(&hit.text));
        assert!(hit.text.chars().count() <= 1200);
    }
    lib.transaction(Some("a"), true, |tx| {
        tx.execute("UPDATE pages SET body='tampered' WHERE workspace='a'", [])?;
        Ok(())
    })
    .unwrap();
    assert!(matches!(
        lib.search("a", "维度", 1),
        Err(LibraryError::Integrity)
    ));
    assert!(matches!(
        lib.page("a", &paper.id, 1),
        Err(LibraryError::Integrity)
    ));
}

#[test]
fn malformed_and_non_indexable_files_are_never_evidence() {
    let (_root, lib) = library();
    for (name, bytes, status) in [
        (
            "a.pdf",
            &b"%PDF-1.4\ncorrupt"[..],
            "imported_with_index_error",
        ),
        ("a.md", &b"\xffcorrupt"[..], "imported_with_index_error"),
        ("a.bib", &b"corrupt"[..], "not_indexed"),
    ] {
        let saved = lib.import_bytes("a", name, bytes).unwrap();
        assert_eq!(saved.paper.status, status);
        assert!(!saved.warnings.is_empty());
        assert_eq!(lib.original("a", &saved.paper.id).unwrap(), bytes);
    }
    assert!(lib.search("a", "corrupt", 4).unwrap().is_empty());
    assert!(lib.import_bytes("a", "../a.md", b"x").is_err());
    assert!(lib.import_bytes("a", "fake.exe", b"x").is_err());
    assert!(lib.import_bytes("a", "empty.txt", b"").is_err());
}

// A text-bearing, three-page PDF. The empty middle page must not renumber
// page three or cause the extractor to skip the final page.
pub(crate) fn sample_pdf() -> Vec<u8> {
    let mut pdf = "%PDF-1.4\n".to_owned();
    let mut positions = Vec::new();
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Count 3 /Kids [4 0 R 6 0 R 8 0 R] >>".to_string(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
            .to_string(),
    ];
    for (n, text) in [(5, "alpha"), (7, ""), (9, "omega")] {
        objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Resources << /Font << /F1 3 0 R >> >> /Contents {n} 0 R >>"));
        let stream = format!("BT /F1 12 Tf 40 700 Td ({text}) Tj ET\n");
        objects.push(format!(
            "<< /Length {} >>\nstream\n{stream}endstream",
            stream.len()
        ));
    }
    for (idx, object) in objects.iter().enumerate() {
        positions.push(pdf.len());
        pdf.push_str(&format!("{} 0 obj\n{object}\nendobj\n", idx + 1));
    }
    let xref = pdf.len();
    pdf.push_str("xref\n0 10\n0000000000 65535 f \n");
    for offset in positions {
        pdf.push_str(&format!("{offset:010} 00000 n \n"));
    }
    pdf.push_str(&format!(
        "trailer\n<< /Root 1 0 R /Size 10 >>\nstartxref\n{xref}\n%%EOF\n"
    ));
    pdf.into_bytes()
}

#[test]
fn pdf_source_numbers_include_blank_pages() {
    let (_root, lib) = library();
    let result = lib.import_bytes("a", "study.pdf", &sample_pdf()).unwrap();
    assert_eq!(result.paper.pages, 3);
    assert_eq!(result.paper.status, "imported");
    assert_eq!(result.warnings.len(), 1);
    assert_eq!(lib.search("a", "omega", 3).unwrap()[0].page, 3);
    let found = lib.find_in_paper("a", &result.paper.id, "OMEGA").unwrap();
    assert_eq!(found.pages, 3);
    assert_eq!(found.hits.len(), 1);
    assert_eq!(found.hits[0].0, 3);
    assert_eq!(found.hits[0].2 - found.hits[0].1, 5);
    assert!(
        lib.page("a", &result.paper.id, 2)
            .unwrap()
            .trim()
            .is_empty()
    );
    assert!(lib.page("a", &result.paper.id, 4).is_err());
}

#[test]
fn reader_find_only_reports_truncation_after_an_additional_match() {
    let (_root, lib) = library();
    for count in [10_000, 10_001] {
        let text = "🤝".repeat(count);
        let paper = lib
            .import_bytes("a", "many.txt", text.as_bytes())
            .unwrap()
            .paper;
        let found = lib.find_in_paper("a", &paper.id, "🤝").unwrap();
        assert_eq!(found.hits.len(), 10_000);
        assert_eq!(found.truncated, count > 10_000);
        assert_eq!(found.hits[9_999], (1, 19_998, 20_000));
    }
}

#[test]
fn reader_pins_the_open_page_and_ranks_only_the_selected_paper() {
    let (_root, lib) = library();
    let paper = lib
        .import_bytes("a", "source.pdf", &sample_pdf())
        .unwrap()
        .paper;
    let read = |page, selection| lib.reader_sources("a", &paper.id, page, selection, "omega");
    let expected = read(1, "").unwrap();
    assert_eq!(expected.len(), 2);
    assert_eq!(expected[0].page, 1);
    assert_eq!(expected[0].text, "alpha");
    assert_eq!(expected[1].page, 3);
    assert_eq!(expected[1].text.trim(), "omega");
    for i in 0..15 {
        lib.import_bytes(
            "a",
            "decoy.txt",
            format!("omega omega omega {i}").as_bytes(),
        )
        .unwrap();
    }
    assert_eq!(read(1, "").unwrap(), expected);
    assert_eq!(read(1, "alpha").unwrap(), &expected[..1]);
    assert!(matches!(
        read(1, "omega"),
        Err(LibraryError::InvalidSelection)
    ));
    for page in [0, 2, 4] {
        assert!(matches!(read(page, ""), Err(LibraryError::PageNotFound)));
    }
    assert!(lib.sources_current("a", &expected));
    lib.delete_paper("a", &paper.id, &paper.id).unwrap();
    assert!(!lib.sources_current("a", &expected));
    assert!(matches!(read(1, ""), Err(LibraryError::PaperNotFound)));
}

#[test]
fn reader_keeps_verified_line_endings_and_can_find_a_long_document_tail() {
    let (_root, lib) = library();
    let text = format!(
        "intro\r\n{}\r\nfirst\r\nsecond quartzprobe\nLimitations and conclusions",
        "一二三".repeat(3000)
    );
    let id = lib
        .import_bytes("a", "long.md", text.as_bytes())
        .unwrap()
        .paper
        .id;
    let selected = lib
        .reader_sources("a", &id, 1, "first\nsecond", "解释这句话")
        .unwrap();
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].text, "first\r\nsecond");
    let ranked = lib.reader_sources("a", &id, 1, "", "quartzprobe").unwrap();
    assert!(ranked.len() <= 6);
    assert!(ranked[0].text.chars().count() <= 4800);
    assert!(
        ranked
            .iter()
            .skip(1)
            .any(|hit| hit.text.contains("quartzprobe"))
    );
    assert!(lib.sources_current("a", &ranked));
    assert!(lib.sources_current("a", &selected));
    for question in ["概括研究问题和主要发现", "文中提到了哪些局限？"] {
        let scope = lib.reader_sources("a", &id, 1, "", question).unwrap();
        assert!(scope[0].text.starts_with("intro"));
        assert!(scope.iter().any(|hit| hit.text.contains("Limitations")));
        assert_eq!(
            lib.reader_sources("a", &id, 1, "first", question)
                .unwrap()
                .len(),
            1
        );
    }
}

#[test]
fn migration_uses_only_verified_local_copies_and_rolls_back_as_one_unit() {
    let (root, lib) = library();
    let base = root.path().join("workspaces/old");
    fs::create_dir_all(base.join("papers/originals")).unwrap();
    fs::create_dir_all(base.join("papers/metadata")).unwrap();
    fs::write(
        base.join("workspace.yaml"),
        "metadata_version: 1\nid: old\ndisplay_name: 已有项目\n",
    )
    .unwrap();
    let bytes = b"copy only";
    let id = import::digest(bytes);
    let copy = base.join(format!("papers/originals/{id}.txt"));
    fs::write(&copy, bytes).unwrap();
    fs::write(
        base.join(format!("papers/metadata/{id}.json")),
        serde_json::json!({
            "id":id,"sha256":id,"format":".txt","stored_path":"../../private.txt",
            "title":"校订稿","authors":["A"],"tags":["owner"]
        })
        .to_string(),
    )
    .unwrap();
    let broken = base.join("papers/metadata/zzz.json");
    fs::write(&broken, "{}").unwrap();
    assert!(lib.import_legacy(root.path(), "old").is_err());
    assert!(lib.workspace("old").is_err());
    fs::remove_file(broken).unwrap();
    let ws = lib.import_legacy(root.path(), "old").unwrap();
    assert_eq!(ws.display_name, "已有项目");
    assert_eq!(lib.paper("old", &id).unwrap().title, "校订稿");
    assert_eq!(lib.search("old", "copy", 1).unwrap().len(), 1);
    assert!(lib.import_legacy(root.path(), "old").is_err());
    lib.delete_workspace("old", "old").unwrap();
    assert_eq!(fs::read(&copy).unwrap(), bytes);
    fs::write(&copy, "changed").unwrap();
    assert!(lib.import_legacy(root.path(), "old").is_err());
}

#[test]
fn compatibility_writer_envelopes_keep_originals_and_index_only_abstracts() {
    let (root, lib) = library();
    let base = root.path().join("workspaces/legacy");
    fs::create_dir_all(base.join("papers/originals")).unwrap();
    fs::create_dir_all(base.join("papers/metadata")).unwrap();
    fs::write(
        base.join("workspace.yaml"),
        "id: legacy\nmetadata_version: 1\ncreated_at: '2027-01-01T10:19:37+00:00'\nupdated_at: '2027-01-01T10:19:37+00:00'\ndisplay_name: 测试文献库\n",
    ).unwrap();
    // These fields and line breaks match the compatibility edition's
    // WorkspaceManager, PaperImporter and PaperRAGService.import_online.
    let save = |text: &str, ext: &str, title: &str, pmid: &str| {
        let id = import::digest(text.as_bytes());
        fs::write(base.join(format!("papers/originals/{id}{ext}")), text).unwrap();
        let record = serde_json::json!({
            "id":id, "sha256":id, "format":ext, "title":title, "pmid":pmid, "doi":null,
            "authors":[], "tags":[], "notes":"逐页核对", "stored_path":"Z:/old/project",
            "imported_at":"2027-01-01T10:19:37+00:00", "updated_at":"2027-01-01T10:19:37.123456+00:00"
        });
        fs::write(
            base.join(format!("papers/metadata/{id}.json")),
            record.to_string(),
        )
        .unwrap();
        id
    };
    let plain = save("\u{feff}text sample", ".txt", "", "PMID : 0041");
    let mut copies = Vec::new();
    for (title, id, body) in [
        ("CatalogOnly", "42", "该数据源未提供摘要。"),
        ("RemoteTitle", "43", "Precisely selected passage."),
    ] {
        let text = format!(
            "# {title}\n\n- 来源：pubmed\n- 标识：{id}\n- 作者：Review Group\n- 期刊：Journal\n- 发表时间：2024\n- DOI：\n- PMID：{id}\n- 链接：https://pubmed.ncbi.nlm.nih.gov/{id}/\n\n## 摘要\n\n{body}\n"
        );
        copies.push((save(&text, ".md", title, id), text));
    }
    let ws = lib.import_legacy(root.path(), "legacy").unwrap();
    assert_eq!(ws.paper_count, 3);
    assert_eq!(ws.created_at, "2027-01-01T10:19:37.000000Z");
    let item = lib.paper("legacy", &plain).unwrap();
    assert_eq!(item.updated_at, "2027-01-01T10:19:37.123456Z");
    assert_eq!(item.pmid.as_deref(), Some("0041"));
    assert_eq!(item.notes, "逐页核对");
    assert_eq!(lib.page("legacy", &plain, 1).unwrap(), "text sample");
    for (id, text) in &copies {
        assert_eq!(lib.original("legacy", id).unwrap(), text.as_bytes());
        assert!(
            lib.import_bytes("legacy", "again.md", text.as_bytes())
                .unwrap()
                .duplicate
        );
    }
    assert_eq!(
        lib.paper("legacy", &copies[0].0).unwrap().status,
        "not_indexed"
    );
    for q in ["CatalogOnly", "RemoteTitle", "未提供摘要", "Journal"] {
        assert!(lib.search("legacy", q, 3).unwrap().is_empty(), "{q}");
    }
    let hits = lib.search("legacy", "selected", 3).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].text, "Precisely selected passage.");
}

#[test]
fn withdrawn_identifiers_and_replaced_originals_invalidate_existing_hits() {
    let (_root, lib) = library();
    let item = lib
        .import_bytes("a", "note.txt", b"review original")
        .unwrap()
        .paper;
    let hits = lib.search("a", "review", 1).unwrap();
    assert!(lib.sources_current("a", &hits));
    lib.update_paper(
        "a",
        &item.id,
        &item.updated_at,
        Metadata {
            doi: Some("10.1234/article".into()),
            ..Metadata::default()
        },
    )
    .unwrap();
    assert!(!lib.sources_current("a", &hits));
    let new_hits = lib.search("a", "review", 1).unwrap();
    assert!(lib.sources_current("a", &new_hits));
    lib.transaction(Some("a"), true, |tx| {
        tx.execute(
            "UPDATE originals SET content=?1 WHERE workspace='a'",
            [b"replacement".as_slice()],
        )?;
        Ok(())
    })
    .unwrap();
    assert!(!lib.sources_current("a", &new_hits));
    assert!(matches!(
        lib.page("a", &item.id, 1),
        Err(LibraryError::Integrity)
    ));
    assert!(matches!(
        lib.search("a", "review", 1),
        Err(LibraryError::Integrity)
    ));
    lib.transaction(Some("a"), true, |tx| {
        tx.execute("DELETE FROM originals WHERE workspace='a'", [])?;
        Ok(())
    })
    .unwrap();
    assert!(matches!(
        lib.search("a", "review", 1),
        Err(LibraryError::Integrity)
    ));
}

#[test]
fn changing_text_and_its_page_checksum_cannot_detach_it_from_the_archive() {
    let (_root, lib) = library();
    let item = lib
        .import_bytes("a", "note.txt", b"review original")
        .unwrap()
        .paper;
    lib.transaction(Some("a"), true, |tx| {
        tx.execute(
            "UPDATE pages SET body=?1,digest=?2 WHERE workspace='a'",
            params!["review adjusted", import::digest(b"review adjusted")],
        )?;
        Ok(())
    })
    .unwrap();
    assert!(matches!(
        lib.page("a", &item.id, 1),
        Err(LibraryError::Integrity)
    ));
    assert!(matches!(
        lib.search("a", "review", 1),
        Err(LibraryError::Integrity)
    ));
}

#[test]
fn database_identity_conflicts_never_initialize_an_unrelated_store() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("library.sqlite3");
    let db = Connection::open(&path).unwrap();
    db.execute("CREATE TABLE unrelated(id INTEGER)", [])
        .unwrap();
    assert!(matches!(
        Library::open(dir.path()),
        Err(LibraryError::Incompatible)
    ));
    let count: u32 = db
        .query_row("SELECT count(*) FROM sqlite_schema", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 1);
}

#[test]
fn diagnosis_detects_missing_index_before_serving_searches() {
    let (root, lib) = library();
    lib.health().unwrap();
    lib.transaction(None, true, |db| {
        db.execute("DROP INDEX postings_by_chunk", [])?;
        Ok(())
    })
    .unwrap();
    assert!(matches!(lib.health(), Err(LibraryError::Integrity)));
    assert!(matches!(
        Library::open(root.path()),
        Err(LibraryError::Integrity)
    ));
}

#[cfg(unix)]
#[test]
fn linked_databases_and_paper_sources_are_rejected() {
    use std::os::unix::fs::symlink;
    let (root, lib) = library();
    let target = root.path().join("target.md");
    fs::write(&target, "user data").unwrap();
    let source = root.path().join("source.md");
    symlink(&target, &source).unwrap();
    assert!(lib.import_file("a", &source).is_err());
    let other = tempfile::tempdir().unwrap();
    symlink(&target, other.path().join("library.sqlite3")).unwrap();
    assert!(Library::open(other.path()).is_err());
    assert_eq!(fs::read_to_string(target).unwrap(), "user data");
}
