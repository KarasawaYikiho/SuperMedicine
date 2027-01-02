use super::*;
use crate::library::{Metadata, Paper};
use tempfile::TempDir;

struct Fixture {
    root: TempDir,
    lib: Library,
    first: Paper,
}

fn sample() -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let lib = Library::open(root.path()).unwrap();
    for ws in ["one", "two"] {
        lib.create_workspace(ws, None).unwrap();
    }
    let first = lib
        .import_bytes(
            "one",
            "article.txt",
            "随访 观察终点 quartzmarker follow-up.".as_bytes(),
        )
        .unwrap()
        .paper;
    lib.import_bytes("one", "comparison.txt", b"follow-up trial comparison")
        .unwrap();
    lib.import_bytes(
        "two",
        "different.txt",
        b"quartzmarker quartzmarker quartzmarker",
    )
    .unwrap();
    Fixture { root, lib, first }
}

fn draft(lib: &Library) -> CollectionInput {
    CollectionInput {
        key: "随访记录".into(),
        data: lib.search("one", "quartzmarker follow-up", 5).unwrap(),
    }
}

#[test]
fn duplicate_import_preserves_saved_positions_and_repairs_postings() {
    let f = sample();
    let input = draft(&f.lib);
    let saved = f.lib.store_collection("one", &input).unwrap();
    let bytes = f.lib.original("one", &f.first.id).unwrap();
    let id = saved["id"].as_str();
    let before = f.lib.retrieve_collection("one", &input.key, id).unwrap();
    let other = f.lib.search("two", "quartzmarker", 5).unwrap();
    let positions = || {
        f.lib
            .transaction(Some("one"), false, |db| {
                Ok(db.query_row(
                    "SELECT count(*) FROM evidence_positions WHERE workspace='one' AND paper=?1",
                    [&f.first.id],
                    |r| r.get::<_, usize>(0),
                )?)
            })
            .unwrap()
    };
    assert_eq!(positions(), 1);
    for damaged in [false, true] {
        if damaged {
            f.lib
                .transaction(Some("one"), true, |db| {
                    db.execute(
                        "DELETE FROM postings WHERE workspace='one' AND term='quartzmarker'",
                        [],
                    )?;
                    db.execute(
                        "UPDATE chunks SET words=999 WHERE workspace='one' AND paper=?1",
                        [&f.first.id],
                    )?;
                    db.execute(
                        "INSERT INTO chunks(workspace,paper,page,start,end_offset,words)
                         VALUES ('one',?1,1,1,2,1)",
                        [&f.first.id],
                    )?;
                    db.execute(
                        "INSERT INTO pages(workspace,paper,number,body,digest)
                         VALUES ('one',?1,2,'obsolete',?2)",
                        params![f.first.id, digest(b"obsolete")],
                    )?;
                    Ok(())
                })
                .unwrap();
            assert!(f.lib.search("one", "quartzmarker", 5).unwrap().is_empty());
        }
        let result = f.lib.import_bytes("one", "renamed.txt", &bytes).unwrap();
        assert!(result.duplicate);
        assert_eq!(result.paper, f.first);
        assert_eq!(
            positions(),
            1,
            "a duplicate import discarded a saved position"
        );
        let (pages, chunks): (usize, usize) = f
            .lib
            .transaction(Some("one"), false, |db| {
                Ok(db.query_row(
                    "SELECT (SELECT count(*) FROM pages WHERE workspace='one' AND paper=?1),
                        (SELECT count(*) FROM chunks WHERE workspace='one' AND paper=?1)",
                    [&f.first.id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?)
            })
            .unwrap();
        assert_eq!((pages, chunks), (1, 1));
        assert_eq!(draft(&f.lib).data, input.data);
        assert_eq!(f.lib.search("two", "quartzmarker", 5).unwrap(), other);
        assert_eq!(
            f.lib.retrieve_collection("one", &input.key, id).unwrap(),
            before
        );
    }
    let reopened = Library::open(f.root.path()).unwrap();
    assert_eq!(
        reopened.retrieve_collection("one", &input.key, id).unwrap(),
        before
    );
}

#[test]
fn reindex_never_rewrites_the_saved_text_or_coordinates_to_match_new_output() {
    let f = sample();
    let input = draft(&f.lib);
    let saved = f.lib.store_collection("one", &input).unwrap();
    let id = saved["id"].as_str();
    let before = f.lib.retrieve_collection("one", &input.key, id).unwrap();
    // Simulate a changed extraction with identical offsets and word count.
    let changed = "异文 观察终点 quartzmarker follow-up.";
    assert_eq!(changed.len(), input.data[0].text.len());
    f.lib
        .transaction(Some("one"), true, |db| {
            crate::library::retrieval::index(db, "one", &f.first.id, &[changed.into()], true)?;
            Ok(())
        })
        .unwrap();
    assert!(matches!(
        f.lib.retrieve_collection("one", &input.key, id),
        Err(E::StaleCollection)
    ));
    let pinned: String = f.lib.transaction(Some("one"), false, |db| {
        Ok(db.query_row(
            "SELECT passage_digest FROM evidence_positions WHERE workspace='one' AND collection=?1 AND position=0",
            [id], |r| r.get(0),
        )?)
    }).unwrap();
    assert_eq!(before["data"][0]["text_sha256"], pinned);
}

#[test]
fn aborted_duplicate_index_repair_preserves_the_previous_search_and_collection() {
    let f = sample();
    let input = draft(&f.lib);
    let saved = f.lib.store_collection("one", &input).unwrap();
    let before = f
        .lib
        .retrieve_collection("one", &input.key, saved["id"].as_str())
        .unwrap();
    let bytes = f.lib.original("one", &f.first.id).unwrap();
    f.lib
        .transaction(Some("one"), true, |db| {
            db.execute_batch(
                "CREATE TEMP TRIGGER fail_posting BEFORE INSERT ON postings
                 WHEN NEW.term='quartzmarker' BEGIN SELECT RAISE(ABORT,'simulated failure'); END;",
            )?;
            Ok(())
        })
        .unwrap();
    assert!(f.lib.import_bytes("one", "article.txt", &bytes).is_err());
    assert_eq!(draft(&f.lib).data, input.data);
    assert_eq!(
        f.lib.retrieve_collection("one", &input.key, None).unwrap(),
        before
    );
}

#[test]
fn local_ranking_reused_with_original_text_and_legacy_found_semantics() {
    let Fixture { root, lib, first } = sample();
    let input = draft(&lib);
    assert_eq!(input.data.len(), 2);
    assert_eq!(input.data[0].paper_id, first.id);
    assert_eq!(
        lib.search("one", "观察终点", 5).unwrap()[0].paper_id,
        first.id
    );
    assert!(lib.search("one", "missingmarker", 5).unwrap().is_empty());
    let missing = lib.retrieve_collection("one", &input.key, None).unwrap();
    assert_eq!(missing["found"], false);
    assert!(missing["data"].is_null());
    let saved = lib.store_collection("one", &input).unwrap();
    assert_eq!(saved["stored"], true);
    assert_eq!(saved["papers"], 2);
    assert_eq!(saved["provider"], "local");
    assert!(matches!(
        lib.store_collection("one", &input),
        Err(E::CollectionExists)
    ));
    let lib = Library::open(root.path()).unwrap();
    lib.health().unwrap();
    let view = lib
        .retrieve_collection("one", &input.key, saved["id"].as_str())
        .unwrap();
    for (entry, source) in view["data"].as_array().unwrap().iter().zip(input.data) {
        let text = lib.page("one", &source.paper_id, source.page).unwrap();
        let start = entry["start_byte"].as_u64().unwrap() as usize;
        let end = entry["end_byte"].as_u64().unwrap() as usize;
        assert_eq!(entry["text"], &text[start..end]);
        assert_eq!(entry["text_sha256"], digest(source.text.as_bytes()));
        assert_eq!(entry["paper_id"], source.paper_id);
    }
    assert_eq!(lib.collections("two").unwrap()["items"], json!([]));
    assert_eq!(
        lib.retrieve_collection("two", &input.key, None).unwrap()["found"],
        false
    );
    assert!(lib.delete_collection("one", &input.key, "wrong").is_err());
    lib.delete_collection("one", &input.key, saved["id"].as_str().unwrap())
        .unwrap();
    assert!(lib.paper("one", &first.id).is_ok());
    assert_eq!(lib.collections("one").unwrap()["items"], json!([]));
}

#[test]
fn selected_chunks_preserve_rank_order_across_unicode_byte_offsets() {
    let f = sample();
    let body = format!(
        "{} needle {} needle {} needle",
        "首".repeat(50),
        "中".repeat(1200),
        "末".repeat(1200)
    );
    f.lib
        .import_bytes("one", "long.txt", body.as_bytes())
        .unwrap();
    let mut hits = f.lib.search("one", "needle", 8).unwrap();
    assert!(hits.len() >= 2);
    hits.reverse();
    let input = CollectionInput {
        key: "分段".into(),
        data: hits,
    };
    let saved = f.lib.store_collection("one", &input).unwrap();
    assert_eq!(saved["papers"], 1);
    let view = f.lib.retrieve_collection("one", &input.key, None).unwrap();
    f.lib
        .import_bytes("one", "long.txt", body.as_bytes())
        .unwrap();
    assert_eq!(
        f.lib
            .retrieve_collection("one", &input.key, saved["id"].as_str())
            .unwrap(),
        view
    );
    for (i, hit) in input.data.iter().enumerate() {
        let entry = &view["data"][i];
        let start = entry["start_byte"].as_u64().unwrap() as usize;
        let end = entry["end_byte"].as_u64().unwrap() as usize;
        assert_eq!(&body[start..end], hit.text);
    }
}

#[test]
fn forged_positions_partial_text_and_duplicates_are_rejected_atomically() {
    let f = sample();
    for k in 0..7 {
        let mut input = draft(&f.lib);
        match k {
            0 => input.data[1].text = "follow-up".into(),
            1 => input.data[0].title = "forged".into(),
            2 => input.data[1].page = 10,
            3 => input.data.push(input.data[0].clone()),
            4 => input.key = "  ".into(),
            5 => input.data = f.lib.search("two", "quartzmarker", 1).unwrap(),
            _ => input.data.clear(),
        }
        assert!(f.lib.store_collection("one", &input).is_err());
        assert_eq!(f.lib.collections("one").unwrap()["items"], json!([]));
    }
}

#[test]
fn changed_or_deleted_evidence_disables_the_entire_collection_until_replaced() {
    let f = sample();
    let input = draft(&f.lib);
    let saved = f.lib.store_collection("one", &input).unwrap();
    let id = saved["id"].as_str().unwrap();
    f.lib
        .update_paper(
            "one",
            &f.first.id,
            &f.first.updated_at,
            Metadata {
                title: Some("更正标题".into()),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(matches!(
        f.lib.retrieve_collection("one", &input.key, None),
        Err(E::StaleCollection)
    ));
    assert!(f.lib.collections("one").unwrap()["items"][0]["stale_reason"].is_string());
    let bytes = f.lib.original("one", &f.first.id).unwrap();
    f.lib.import_bytes("one", "article.txt", &bytes).unwrap();
    assert!(matches!(
        f.lib.retrieve_collection("one", &input.key, Some(id)),
        Err(E::StaleCollection)
    ));
    f.lib.delete_paper("one", &f.first.id, &f.first.id).unwrap();
    let replacement = f
        .lib
        .import_bytes(
            "one",
            "article.txt",
            "随访 观察终点 quartzmarker follow-up.".as_bytes(),
        )
        .unwrap();
    assert_eq!(replacement.paper.id, f.first.id);
    assert!(f.lib.retrieve_collection("one", &input.key, None).is_err());
    f.lib.delete_collection("one", &input.key, id).unwrap();
    f.lib.store_collection("one", &draft(&f.lib)).unwrap();
    assert!(
        f.lib
            .retrieve_collection("one", &input.key, Some(id))
            .is_err()
    );
    assert!(f.lib.delete_collection("one", &input.key, id).is_err());
}

#[test]
fn same_slug_cannot_recover_old_entries_or_rebind_stale_handles() {
    let f = sample();
    let workspace = f.lib.workspace("one").unwrap();
    let bound = f.lib.for_workspace("one", &workspace.instance_id);
    let input = draft(&bound);
    bound.store_collection("one", &input).unwrap();
    let bytes = bound.original("one", &f.first.id).unwrap();
    assert!(bound.collections("two").is_err());
    f.lib.delete_workspace("one", "one").unwrap();
    f.lib.create_workspace("one", None).unwrap();
    f.lib.import_bytes("one", "article.txt", &bytes).unwrap();
    assert!(matches!(
        bound.import_bytes("one", "article.txt", &bytes),
        Err(E::StaleWorkspace)
    ));
    assert!(bound.collections("one").is_err());
    assert!(bound.store_collection("one", &input).is_err());
    assert_eq!(f.lib.collections("one").unwrap()["items"], json!([]));
}

#[test]
fn corrupted_archives_and_digests_fail_closed_before_disclosure() {
    for sql in [
        "UPDATE originals SET content=x'4142' WHERE workspace='one'",
        "UPDATE pages SET body='tampered' WHERE workspace='one'",
        "UPDATE evidence_positions SET passage_digest='tampered' WHERE workspace='one'",
        "UPDATE chunks SET start=1 WHERE workspace='one'",
    ] {
        let f = sample();
        let input = draft(&f.lib);
        f.lib.store_collection("one", &input).unwrap();
        f.lib
            .transaction(Some("one"), true, |db| {
                db.execute(sql, [])?;
                Ok(())
            })
            .unwrap();
        assert!(f.lib.retrieve_collection("one", &input.key, None).is_err());
    }
}
