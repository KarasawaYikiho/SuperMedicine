//! Exercise a real Windows reader and note editor against a disposable library.
use super::{enter, esc, f4, key, scenario, support};
use supermedicine::{journal::NoteEdit, library::ReaderExcerpt};

#[tokio::test]
async fn reader_selection_and_comment_round_trip_through_the_real_cli() {
    scenario(async |mut term, lib| {
        let ws = lib.workspace("lab").unwrap();
        let lab = lib.for_workspace(&ws.id, &ws.instance_id);
        let text = "SameQuote\r\nFirstTail\r\nSameQuote\r\nSecondTail\r\nEndMarker";
        let paper = lab
            .import_bytes("lab", "read.txt", text.as_bytes())
            .unwrap()
            .paper;
        term.expect(&format!("3{}#1{}", enter(), enter()), "EndMarker")
            .await;
        term.expect("n", "摘录笔记").await;
        term.expect(&key(40, 80, 0, 256), "FirstTail").await;
        term.expect(&key(40, 80, 0, 256), "SameQuote").await;
        term.expect(&key(40, 80, 0, 272), "SecondTail").await;
        term.expect(&format!("{}{}尾", term.paste("Review"), enter()), "尾")
            .await;
        term.expect(&esc(), "批注未保存").await;
        assert!(lab.notes("lab", true).unwrap().is_empty());
        term.expect(&format!("!{}", f4()), "已保存到当前工作区")
            .await;
        let root = term.root.clone();
        term.finish("\x03").await;
        let notes = lab.notes("lab", false).unwrap();
        assert_eq!(notes.len(), 1);
        let note = &notes[0];
        let lookup = support::cli(
            &root,
            &[
                "-w",
                "lab",
                "experience",
                "source",
                &note.id,
                "--revision",
                &note.revision.to_string(),
            ],
        )
        .output()
        .unwrap();
        assert!(lookup.status.success() && lookup.stderr.is_empty());
        let found: ReaderExcerpt = serde_json::from_slice(&lookup.stdout).unwrap();
        assert_eq!(found.instance_id, ws.instance_id);
        assert_eq!(found.paper_id, paper.id);
        assert_eq!(found.start_byte, text.rfind("SameQuote").unwrap());
        assert_eq!(found.excerpt, "SameQuote\r\nSecondTail");
        assert_eq!(note.summary, found.summary("Review尾!"));
    })
    .await;
}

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
