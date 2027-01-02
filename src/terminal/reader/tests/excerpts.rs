use super::*;

fn modified(f: &mut Fixture, code: Key, modifiers: Mod) -> Result<()> {
    assert!(
        !f.screen
            .event(Event::Key(KeyEvent::new(code, modifiers)), &f.app, &f.rt)?
    );
    Ok(())
}

#[test]
fn exact_rows_survive_crlf_soft_wrap_unicode_resize_and_the_round_trip_back_to_source() {
    let line = format!("{}👩‍🔬e\u{301}\t末尾", "甲".repeat(17));
    let selection = format!("{line}\r\n\r\n相同🙂");
    let text = format!("{selection}\r\n前一处\r\n{selection}\r\n后一处");
    let mut f = Fixture::new("paper.txt", text.as_bytes(), 2);
    f.screen.drafts[5] = "未保存的普通笔记".into();
    f.input("#1").unwrap();
    let old = f.screen.body.clone();
    f.draw_at(38, 12);
    f.press(Key::Char('n')).unwrap();
    assert!(f.screen.clip.is_some() && f.screen.focus == Focus::Editor);
    for _ in 0..4 {
        f.press(Key::Down).unwrap();
    }
    let preview = f.screen.body.clone();
    assert!(preview.contains("👩‍🔬") && !preview.contains("末尾"));
    modified(&mut f, Key::Down, Mod::SHIFT).unwrap();
    modified(&mut f, Key::Down, Mod::SHIFT).unwrap();
    assert_eq!(f.screen.body.split_once("\n\n").unwrap().1, selection);
    f.draw_at(110, 32);
    f.screen.insert("工作区内批注");
    f.press(Key::Enter).unwrap();
    assert_eq!(f.screen.body, old);
    assert!(f.screen.reader.is_some() && f.screen.clip.is_none() && f.screen.focus == Focus::Nav);
    assert_eq!(f.screen.drafts[5], "未保存的普通笔记");
    assert!(f.screen.query.is_empty());
    let notes = f.library.notes("one", false).unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].scope, Scope::Workspace);
    let source = f
        .library
        .note_source("one", &notes[0].id, notes[0].revision)
        .unwrap();
    assert_eq!(source.start_byte, text.rfind(&selection).unwrap());
    assert_eq!(source.excerpt, selection);
    assert_eq!(notes[0].summary, source.summary("工作区内批注"));
    f.app.library.create_workspace("other", None).unwrap();
    assert!(f.app.library.notes("other", true).unwrap().is_empty());
    f.screen.drafts[5].clear();
    f.show_notes();
    f.input("#1").unwrap();
    assert_eq!(
        f.screen.reader.as_ref().unwrap().target.start,
        source.start_byte
    );
    assert!(!f.screen.body.contains("前一处") && f.screen.body.contains("后一处"));
}

#[test]
fn clipping_starts_at_the_visible_row_and_protects_the_comment_and_underlying_view() {
    let text = format!(
        "{}可见第一行\n接下来\n{}",
        "上文\n".repeat(60),
        "下文\n".repeat(80)
    );
    let mut f = Fixture::new("words.txt", text.as_bytes(), 2);
    f.input("#1").unwrap();
    f.screen.scroll = 60;
    f.draw_at(108, 23);
    let before = (f.screen.body.clone(), f.screen.scroll);
    f.press(Key::Char('N')).unwrap();
    assert_eq!(f.screen.body.split_once("\n\n").unwrap().1, "可见第一行");
    f.screen.insert("批注👩‍🔬");
    f.press(Key::Esc).unwrap();
    assert!(f.screen.notice.contains("再按") && f.screen.clip.is_some());
    f.press(Key::Char('!')).unwrap();
    for (key, mods) in [
        (Key::Tab, Mod::NONE),
        (Key::F(1), Mod::NONE),
        (Key::Char('k'), Mod::CONTROL),
        (Key::Char('t'), Mod::CONTROL),
    ] {
        modified(&mut f, key, mods).unwrap();
    }
    f.screen
        .event(
            Event::Mouse(MouseEvent {
                kind: MouseEventKind::Down(crossterm::event::MouseButton::Left),
                column: 1,
                row: f.screen.nav_y,
                modifiers: Mod::NONE,
            }),
            &f.app,
            &f.rt,
        )
        .unwrap();
    assert_eq!(f.screen.text(), "批注👩‍🔬!");
    f.press(Key::Esc).unwrap();
    assert!(f.screen.clip.is_some());
    f.press(Key::Esc).unwrap();
    assert!(f.screen.reader.is_some() && f.screen.clip.is_none() && f.screen.query.is_empty());
    assert_eq!((f.screen.body.clone(), f.screen.scroll), before);
    assert!(f.library.notes("one", true).unwrap().is_empty());
}

#[test]
fn stale_paper_never_saves_a_replacement_and_stale_workspace_drops_its_private_input() {
    for replace_workspace in [false, true] {
        let mut f = Fixture::new("words.txt", b"private excerpt", 2);
        f.input("#1").unwrap();
        f.press(Key::Char('n')).unwrap();
        f.screen.insert("private comment");
        if replace_workspace {
            f.app.library.delete_workspace("one", "one").unwrap();
            f.app.library.create_workspace("one", None).unwrap();
        } else {
            f.library
                .delete_paper("one", &f.paper.id, &f.paper.id)
                .unwrap();
        }
        f.app
            .library
            .import_bytes("one", "words.txt", b"private excerpt")
            .unwrap();
        let error = f.press(Key::Enter).unwrap_err();
        assert_eq!(
            error.code(),
            if replace_workspace {
                "workspace_changed"
            } else {
                "paper_changed"
            }
        );
        f.screen.failure(error);
        assert!(!f.screen.body.contains("private excerpt") && f.screen.reader.is_none());
        if replace_workspace {
            assert!(f.screen.clip.is_none() && f.screen.query.is_empty() && f.screen.ws.is_none());
        } else {
            assert_eq!(f.screen.text(), "private comment");
            assert!(f.press(Key::Enter).is_err());
            f.press(Key::Esc).unwrap();
            f.press(Key::Esc).unwrap();
            assert!(f.screen.clip.is_none() && f.screen.query.is_empty());
        }
        assert!(f.app.library.notes("one", true).unwrap().is_empty());
    }
}

#[test]
fn selection_limits_never_silently_shorten_or_change_the_preview() {
    let exact = "a".repeat(4000);
    let text = format!("{exact}\nX");
    let mut f = Fixture::new("limit.txt", text.as_bytes(), 2);
    f.input("#1").unwrap();
    f.press(Key::Char('n')).unwrap();
    for _ in 0..100 {
        if let Err(error) = modified(&mut f, Key::Down, Mod::SHIFT) {
            assert!(error.to_string().contains("4000"));
            break;
        }
    }
    assert_eq!(f.screen.body.split_once("\n\n").unwrap().1, exact);
    f.press(Key::Enter).unwrap();
    let note = f.library.notes("one", false).unwrap().pop().unwrap();
    let source = f
        .library
        .note_source("one", &note.id, note.revision)
        .unwrap();
    assert_eq!(source.excerpt, exact);

    let mut f = Fixture::new("hidden.txt", "same\nsame\nbad\u{202e}text".as_bytes(), 2);
    f.input("#1").unwrap();
    f.press(Key::Char('n')).unwrap();
    let first = f.screen.body.clone();
    f.press(Key::Down).unwrap();
    let second = f.screen.body.clone();
    assert_ne!(first, second);
    assert_eq!(
        first.split_once("\n\n").unwrap().1,
        second.split_once("\n\n").unwrap().1
    );
    assert!(f.press(Key::Down).is_err());
    assert_eq!(f.screen.body, second);
    f.press(Key::Enter).unwrap();
    let note = f.library.notes("one", false).unwrap().pop().unwrap();
    let source = f
        .library
        .note_source("one", &note.id, note.revision)
        .unwrap();
    assert_eq!(source.start_byte, "same\n".len());
}

#[test]
fn a_stale_page_cannot_be_restored_by_cancel_or_by_a_held_shortcut() {
    let mut f = Fixture::new("paper.txt", b"private text", 2);
    f.input("#1").unwrap();
    f.press(Key::Char('n')).unwrap();
    let repeat = KeyEvent::new_with_kind(Key::Char('n'), Mod::NONE, KeyEventKind::Repeat);
    f.screen.event(Event::Key(repeat), &f.app, &f.rt).unwrap();
    assert!(f.screen.text().is_empty());
    f.library
        .delete_paper("one", &f.paper.id, &f.paper.id)
        .unwrap();
    let error = f.press(Key::Esc).unwrap_err();
    assert_eq!(error.code(), "paper_not_found");
    f.screen.failure(error);
    assert!(!f.screen.body.contains("private text"));
    f.press(Key::Esc).unwrap();
    assert!(f.screen.clip.is_none() && f.screen.reader.is_none() && f.screen.focus == Focus::Nav);
}

#[test]
fn search_anchor_and_empty_pdf_page_never_fall_back_to_a_different_passage() {
    let mut f = Fixture::new("three.pdf", &sample_pdf(), 3);
    f.input("omega").unwrap();
    let results = f.screen.body.clone();
    f.input("#1").unwrap();
    f.press(Key::Left).unwrap();
    assert!(f.press(Key::Char('n')).is_err() && f.screen.clip.is_none());
    f.press(Key::Right).unwrap();
    f.press(Key::Char('n')).unwrap();
    f.press(Key::Enter).unwrap();
    let note = f.library.notes("one", false).unwrap().pop().unwrap();
    let source = f
        .library
        .note_source("one", &note.id, note.revision)
        .unwrap();
    assert_eq!(source.page, 3);
    assert!(source.excerpt.contains("omega") && !note.summary.contains("批注"));
    f.press(Key::Esc).unwrap();
    assert_eq!(f.screen.body, results);
}
