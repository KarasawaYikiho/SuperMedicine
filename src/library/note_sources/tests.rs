use super::*;
use crate::{
    app::App,
    journal::{Note, NoteEdit, Scope},
    library::{Library, PageAction, ReaderTarget, sample_pdf},
};

fn clip(db: &Library, filename: &str, data: &[u8], page: u32, excerpt: &str) -> Note {
    let paper = db.import_bytes("one", filename, data).unwrap().paper;
    let text = db.page("one", &paper.id, page).unwrap();
    let source = ReaderExcerpt {
        instance_id: db.workspace("one").unwrap().instance_id,
        paper_id: paper.id,
        imported_at: paper.imported_at,
        updated_at: paper.updated_at,
        title: paper.title,
        page,
        start_byte: text.rfind(excerpt).unwrap(),
        excerpt: excerpt.into(),
    };
    db.save_note(
        "one",
        None,
        NoteEdit {
            title: Some("读书笔记".into()),
            source: Some(source),
            confirm: true,
            ..Default::default()
        },
    )
    .unwrap()
}

#[test]
fn a_resumed_note_checks_both_the_source_and_the_page_currently_on_screen() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Library::open(tmp.path()).unwrap();
    db.create_workspace("one", None).unwrap();
    db.create_workspace("other", None).unwrap();
    let note = clip(&db, "paper.pdf", &sample_pdf(), 3, "omega");
    let open = |ws, revision, prior: Option<&ReaderTarget>| {
        db.note_reader_page(ws, &note.id, revision, prior)
    };
    let (first, excerpt) = open("one", 1, None).unwrap();
    assert_eq!(first.page, 3);
    assert!(excerpt.text[first.start..].starts_with("omega"));
    assert_eq!(first.page_digest.as_ref(), Some(&excerpt.digest));
    assert!(matches!(
        open("other", 1, Some(&first)),
        Err(E::NoteNotFound)
    ));
    assert!(matches!(open("one", 2, Some(&first)), Err(E::StaleNote)));
    let mut prior = ReaderTarget {
        page: 1,
        start: 0,
        page_digest: None,
        ..first
    };
    let page = db.reader_page("one", &prior, PageAction::Save).unwrap();
    prior.page_digest = Some(page.digest);
    let (target, resumed) = open("one", 1, Some(&prior)).unwrap();
    assert_eq!(target.page, 1);
    assert!(resumed.text.contains("alpha"));
    assert_eq!(resumed.marks, page.marks);
    assert_eq!(resumed.marks.len(), 1);

    let reindex = |number, content: &str| {
        db.transaction(None, true, |tx| {
            tx.execute(
                "UPDATE pages SET body=?1,digest=?2 WHERE workspace='one' AND number=?3",
                params![content, import::digest(content.as_bytes()), number],
            )?;
            Ok(())
        })
        .unwrap();
    };
    reindex(1, "updated alpha");
    assert!(matches!(open("one", 1, Some(&prior)), Err(E::StalePaper)));
    assert!(open("one", 1, None).is_ok());
    reindex(1, &page.text);
    reindex(3, "omega revised");
    assert!(matches!(open("one", 1, Some(&prior)), Err(E::StalePaper)));
    reindex(3, &excerpt.text);
    assert!(open("one", 1, Some(&prior)).is_ok());
    db.transaction(None, true, |tx| {
        tx.execute(
            "UPDATE originals SET content=X'01' WHERE workspace='one'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    assert!(matches!(open("one", 1, Some(&prior)), Err(E::Integrity)));
}

#[test]
fn a_second_occurrence_cannot_move_or_rebind_even_to_an_identical_pdf_page() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Library::open(tmp.path()).unwrap();
    db.create_workspace("one", None).unwrap();
    let mut pdf = sample_pdf();
    let i = pdf.windows(5).position(|part| part == b"omega").unwrap();
    pdf[i..i + 5].copy_from_slice(b"alpha");
    let note = clip(&db, "fixture.pdf", &pdf, 3, "alpha");
    let resolve = || db.note_source("one", &note.id, 1);
    let source = resolve().unwrap();
    assert_eq!(source.page, 3);
    assert_eq!(
        db.page("one", &source.paper_id, 1).unwrap(),
        db.page("one", &source.paper_id, 3).unwrap()
    );
    db.transaction(None, true, |tx| {
        tx.execute("UPDATE note_sources SET page=1", [])?;
        Ok(())
    })
    .unwrap();
    assert!(matches!(resolve(), Err(E::StalePaper)));
    db.transaction(None, true, |tx| {
        tx.execute("UPDATE note_sources SET page=3", [])?;
        let changed = "alpha extra";
        tx.execute(
            "UPDATE pages SET body=?1,digest=?2 WHERE number=3",
            params![changed, import::digest(changed.as_bytes())],
        )?;
        Ok(())
    })
    .unwrap();
    assert!(matches!(resolve(), Err(E::StalePaper)));
    assert_eq!(db.note("one", &note.id).unwrap().summary, note.summary);
}

#[test]
fn locations_are_lazy_and_never_disclose_a_different_occurrence_or_read_blobs_on_list() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Library::open(tmp.path()).unwrap();
    db.create_workspace("one", None).unwrap();
    let ordinary = db
        .save_note(
            "one",
            None,
            NoteEdit {
                scope: Scope::General,
                title: Some("普通".into()),
                summary: Some("普通文本".into()),
                confirm: true,
                ..Default::default()
            },
        )
        .unwrap();
    assert!(!ordinary.has_source);
    assert!(
        !db.transaction(None, false, |tx| Ok(tx.table_exists(None, "note_sources")?))
            .unwrap()
    );
    let note = clip(&db, "sample.txt", "同一句\n同一句".as_bytes(), 1, "同一句");
    let resolve = || db.note_source("one", &note.id, 1);
    let source = resolve().unwrap();
    assert_eq!(source.start_byte, "同一句\n".len());
    db.transaction(None, true, |tx| {
        tx.execute(
            "UPDATE note_sources SET start_byte=0,end_byte=?1",
            [source.excerpt.len()],
        )?;
        Ok(())
    })
    .unwrap();
    assert!(matches!(resolve(), Err(E::StalePaper)));
    db.transaction(None, true, |tx| {
        tx.execute(
            "UPDATE note_sources SET start_byte=?1,end_byte=?2",
            params![source.start_byte, source.start_byte + source.excerpt.len()],
        )?;
        tx.execute("UPDATE originals SET content=X'01'", [])?;
        Ok(())
    })
    .unwrap();
    assert_eq!(db.notes("one", true).unwrap().len(), 2);
    assert_eq!(db.note("one", &note.id).unwrap().summary, note.summary);
    assert!(matches!(resolve(), Err(E::Integrity)));
    db.delete_note("one", &note.id, Scope::Workspace, &note.id, 1)
        .unwrap();
    assert_eq!(
        db.transaction(None, false, |tx| Ok(tx.query_row(
            "SELECT count(*) FROM note_sources",
            [],
            |r| r.get::<_, i64>(0)
        )?))
        .unwrap(),
        0
    );
    assert_eq!(db.notes("one", true).unwrap().len(), 1);
}

#[test]
fn backups_restore_links_without_requiring_the_extension_in_older_stores() {
    for linked in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("source");
        let archive = tmp.path().join("archive");
        let destination = tmp.path().join("fresh");
        let app = App::isolated(&root).unwrap();
        let ws = app.library.create_workspace("one", None).unwrap();
        let note = linked.then(|| {
            clip(
                &app.library,
                "sample.txt",
                "原文\n原文".as_bytes(),
                1,
                "原文",
            )
        });
        drop(app);
        if !linked {
            Connection::open(root.join("library.sqlite3"))
                .unwrap()
                .execute_batch("DROP TABLE paper_bookmarks")
                .unwrap();
        }
        let receipt = Library::backup_native_data(&root, &archive, true).unwrap();
        let digest = receipt["manifest_sha256"].as_str().unwrap();
        Library::verify_native_backup(&archive, Some(digest)).unwrap();
        Library::restore_native_backup(&archive, &destination, digest, true).unwrap();
        let restored = App::isolated(&destination).unwrap();
        let db = &restored.library;
        assert_eq!(
            db.transaction(None, false, |tx| Ok(tx.table_exists(None, "note_sources")?))
                .unwrap(),
            linked
        );
        if let Some(note) = note {
            let source = db.note_source("one", &note.id, 1).unwrap();
            assert_eq!(source.instance_id, ws.instance_id);
            assert_eq!(source.start_byte, "原文\n".len());
            assert_eq!(source.excerpt, "原文");
            db.delete_workspace("one", "one").unwrap();
            db.create_workspace("one", None).unwrap();
            assert!(db.note_source("one", &note.id, 1).is_err());
            assert!(db.notes("one", true).unwrap().is_empty());
        }
    }
}

#[test]
fn a_colliding_source_table_fails_offline_and_live_checks_with_or_without_bookmarks() {
    for bookmarks in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("source");
        drop(App::isolated(&root).unwrap());
        let db = Connection::open(root.join("library.sqlite3")).unwrap();
        if !bookmarks {
            db.execute_batch("DROP TABLE paper_bookmarks").unwrap();
        }
        db.execute_batch(&TABLE.replace("ON DELETE CASCADE", "ON DELETE RESTRICT"))
            .unwrap();
        db.execute_batch(INDEX).unwrap();
        drop(db);
        assert_eq!(
            Library::inspect_native_data(&root)["library"]["inspection"],
            "unsupported_schema"
        );
        assert!(Library::backup_native_data(&root, &tmp.path().join("bad"), true).is_err());
        assert!(matches!(Library::open(&root), Err(E::Integrity)));
    }
}
