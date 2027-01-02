//! Exercise a real Windows reader and note editor against a disposable library.
use super::{enter, esc, f4, scenario};
use supermedicine::{journal::NoteEdit, library::ReaderExcerpt};

#[tokio::test]
async fn enter_opens_the_saved_occurrence_and_only_f4_writes_a_numbered_note() {
    scenario(async |mut term, lib| {
        let ws = lib.workspace("lab").unwrap();
        let lab = lib.for_workspace(&ws.id, &ws.instance_id);
        let excerpt = "相同原文🧪QuoteEdge";
        // Separate the two occurrences by more than a viewport. None of the
        // adjacent markers are part of the saved quote or its note.
        let body = format!(
            "{excerpt}FirstAnchor\n{}BeforeAnchor\n{excerpt}SecondAnchor",
            "中文背景\n".repeat(60)
        );
        let paper = lab
            .import_bytes("lab", "sample.txt", body.as_bytes())
            .unwrap()
            .paper;
        let page = lab.page("lab", &paper.id, 1).unwrap();
        let source = ReaderExcerpt {
            instance_id: ws.instance_id,
            paper_id: paper.id,
            imported_at: paper.imported_at,
            updated_at: paper.updated_at,
            title: paper.title,
            page: 1,
            start_byte: page.rfind(excerpt).unwrap(),
            excerpt: excerpt.into(),
        };
        let original = lab
            .save_note(
                "lab",
                None,
                NoteEdit {
                    title: Some("ExcerptFixture".into()),
                    summary: Some("OriginalNoteComment".into()),
                    source: Some(source),
                    confirm: true,
                    ..Default::default()
                },
            )
            .unwrap();

        term.expect("6", "OriginalNoteComment").await;
        // Match across the quote boundary, so jumping past the selection
        // or merely redisplaying the note cannot satisfy the assertion.
        term.expect(
            &format!("{}#1{}", enter(), enter()),
            "QuoteEdgeSecondAnchor",
        )
        .await;
        assert!(!term.seen("FirstAnchor") && !term.seen("BeforeAnchor"));
        term.expect(&esc(), "OriginalNoteComment").await;
        // The last glyph is an output barrier after Enter. ConPTY may deliver
        // the preceding paste as ordinary keys with no bracketed-paste mode.
        term.expect(
            &format!("{}{}尾", term.paste("#1|ManualNote"), enter()),
            "尾",
        )
        .await;
        let before = lab.notes("lab", false).unwrap();
        assert_eq!(before.len(), 1);
        assert_eq!(before[0].id, original.id);
        assert_eq!(before[0].revision, original.revision);
        term.finish(&format!("{}\x03", f4())).await;
        let after = lab.notes("lab", false).unwrap();
        assert_eq!(after.len(), 2);
        let saved = after.iter().find(|n| n.id != original.id).unwrap();
        assert_eq!(saved.title, "#1");
        assert_eq!(saved.summary, "ManualNote尾");
        assert_eq!(
            lab.note("lab", &original.id).unwrap().summary,
            original.summary
        );
    })
    .await;
}
