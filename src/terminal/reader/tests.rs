use super::*;
use crate::{
    journal::{Note, NoteEdit, Scope},
    library::{BookmarkInput, Metadata, Paper, ReaderExcerpt, sample_pdf},
    terminal::{Event, view},
};
use crossterm::event::{MouseEvent, MouseEventKind};
use ratatui::{Terminal, backend::TestBackend};
use std::time::{Duration, Instant};

mod excerpts;

struct Fixture {
    _dir: tempfile::TempDir,
    app: App,
    rt: Runtime,
    screen: Screen,
    library: Library,
    paper: Paper,
}

impl Fixture {
    fn new(name: &str, bytes: &[u8], page: usize) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let app = App::isolated(dir.path()).unwrap();
        let ws = app.library.create_workspace("one", None).unwrap();
        let library = app.library.for_workspace(&ws.id, &ws.instance_id);
        let paper = library.import_bytes("one", name, bytes).unwrap().paper;
        let mut screen = Screen::new(Some(ws));
        screen.select(page, &app);
        screen.focus(Focus::Editor);
        let mut f = Self {
            _dir: dir,
            app,
            rt: Runtime::new().unwrap(),
            screen,
            library,
            paper,
        };
        f.draw();
        f
    }

    fn draw(&mut self) -> String {
        self.draw_at(68, 18)
    }

    fn draw_at(&mut self, width: u16, height: u16) -> String {
        let mut term = Terminal::new(TestBackend::new(width, height)).unwrap();
        term.draw(|frame| view::render(frame, &mut self.screen))
            .unwrap();
        term.backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect::<String>()
            .replace(' ', "")
    }

    fn wheel(&mut self, kind: MouseEventKind) {
        let area = self.screen.body_area;
        let wheel = Event::Mouse(MouseEvent {
            kind,
            column: area.x,
            row: area.y,
            modifiers: Mod::NONE,
        });
        assert!(!self.screen.event(wheel, &self.app, &self.rt).unwrap());
    }

    fn press(&mut self, key: Key) -> Result<()> {
        assert!(!self.screen.event(
            Event::Key(KeyEvent::new(key, Mod::NONE)),
            &self.app,
            &self.rt
        )?);
        Ok(())
    }

    fn input(&mut self, value: &str) -> Result<()> {
        self.screen
            .event(Event::Paste(value.into()), &self.app, &self.rt)?;
        self.press(Key::Enter)?;
        let deadline = Instant::now() + Duration::from_secs(8);
        while self.screen.task.is_some() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
            self.screen.poll(&self.app);
        }
        self.draw();
        Ok(())
    }

    fn marks(&self) -> Vec<crate::library::Bookmark> {
        self.library.bookmarks("one", &self.paper.id).unwrap().items
    }

    fn excerpt_note(&self, page: u32, excerpt: &str) -> Note {
        let text = self.library.page("one", &self.paper.id, page).unwrap();
        let source = ReaderExcerpt {
            instance_id: self.screen.ws.as_ref().unwrap().instance_id.clone(),
            paper_id: self.paper.id.clone(),
            imported_at: self.paper.imported_at.clone(),
            updated_at: self.paper.updated_at.clone(),
            title: self.paper.title.clone(),
            page,
            start_byte: text.rfind(excerpt).unwrap(),
            excerpt: excerpt.into(),
        };
        self.library
            .save_note(
                "one",
                None,
                NoteEdit {
                    title: Some("相同标题".into()),
                    summary: Some("只在笔记列表显示的批注".into()),
                    source: Some(source),
                    confirm: true,
                    ..Default::default()
                },
            )
            .unwrap()
    }

    fn show_notes(&mut self) {
        self.screen.select(5, &self.app);
        self.screen.focus(Focus::Editor);
        self.draw();
    }

    fn web_mark(&self, page: u32, excerpt: &str) -> String {
        let text = self.library.page("one", &self.paper.id, page).unwrap();
        self.library
            .add_bookmark(
                "one",
                &self.paper.id,
                BookmarkInput {
                    imported_at: self.paper.imported_at.clone(),
                    page,
                    start_byte: text.find(excerpt).unwrap(),
                    excerpt: excerpt.into(),
                },
            )
            .unwrap()
            .id
    }
}

#[test]
fn saved_notes_open_the_observed_utf8_occurrence_and_return_to_a_fresh_list() {
    let text = format!("同一句🙂第一次\n{}同一句🙂第二次", "换行🧪\n".repeat(4500));
    let mut f = Fixture::new("资料.txt", text.as_bytes(), 5);
    let note = f.excerpt_note(1, "同一句🙂");
    for scope in [Scope::Workspace, Scope::General] {
        f.library
            .save_note(
                "one",
                None,
                NoteEdit {
                    scope,
                    title: Some(note.title.clone()),
                    summary: Some(note.summary.clone()),
                    confirm: true,
                    ..Default::default()
                },
            )
            .unwrap();
    }
    f.show_notes();
    assert_eq!(f.screen.note_targets.len(), 1);
    assert!(f.screen.body.contains("原文 #1") && f.screen.body.contains("通用"));
    assert!(f.input("#2").is_err());
    f.show_notes();
    // The second save must not rebind the number already on screen.
    f.excerpt_note(1, "第一次");
    f.input("#1").unwrap();
    let active = f.screen.reader.as_ref().unwrap();
    assert_eq!(active.target.start, text.rfind("同一句🙂").unwrap());
    assert!(
        f.screen
            .body
            .split_once("\n\n")
            .unwrap()
            .1
            .starts_with("同一句🙂第二次")
    );
    assert!(f.draw_at(38, 12).contains("同一句🙂第二次"));
    assert!(!f.screen.body.contains("批注"));
    f.press(Key::F(1)).unwrap();
    f.press(Key::Esc).unwrap();
    assert!(f.screen.reader.is_some() && f.screen.body.contains("第二次"));
    f.press(Key::Esc).unwrap();
    assert_eq!(f.screen.note_targets.len(), 2);
    assert!(f.screen.body.contains("原文 #2") && f.screen.text().is_empty());
    f.input("#1 | 这是普通笔记").unwrap();
    assert_eq!(f.library.notes("one", true).unwrap().len(), 5);
    assert_eq!(f.screen.note_targets.len(), 2);
}

#[test]
fn a_partial_glyph_offset_is_preserved_and_a_removed_paper_leaves_the_saved_text() {
    let text = format!("{}\t👩‍🔬第二次", "前文".repeat(120));
    let mut f = Fixture::new("note.txt", text.as_bytes(), 5);
    let note = f.excerpt_note(1, "🔬第二次");
    f.show_notes();
    f.input("#1").unwrap();
    let target = &f.screen.reader.as_ref().unwrap().target;
    assert_eq!(
        target.start,
        f.library
            .note_source("one", &note.id, note.revision)
            .unwrap()
            .start_byte
    );
    assert!(
        f.screen
            .body
            .split_once("\n\n")
            .unwrap()
            .1
            .starts_with("👩‍🔬第二次")
    );
    f.library
        .delete_paper("one", &f.paper.id, &f.paper.id)
        .unwrap();
    f.press(Key::Esc).unwrap();
    assert!(f.screen.reader.is_none() && f.screen.note_targets.is_empty());
    assert!(f.screen.body.contains(&note.summary) && !f.screen.body.contains("原文 #"));
}

#[test]
fn a_changed_note_or_retired_workspace_cannot_rebind_a_numbered_source() {
    let mut f = Fixture::new("three.pdf", &sample_pdf(), 5);
    let note = f.excerpt_note(3, "omega");
    f.show_notes();
    f.library
        .save_note(
            "one",
            Some(&note.id),
            NoteEdit {
                title: Some("新标题".into()),
                revision: Some(note.revision),
                ..Default::default()
            },
        )
        .unwrap();
    let error = f.input("#1").unwrap_err();
    assert_eq!(error.code(), "note_changed");
    f.screen.failure(error);
    assert!(f.screen.note_targets.is_empty() && f.screen.text().is_empty());
    assert!(f.screen.reader.is_none() && f.screen.body.is_empty());
    f.show_notes();
    f.input("#1").unwrap();
    assert!(f.draw().contains("第3/3页") && f.screen.body.contains("omega"));
    f.press(Key::F(1)).unwrap();
    f.library
        .delete_note(
            "one",
            &note.id,
            Scope::Workspace,
            &note.id,
            note.revision + 1,
        )
        .unwrap();
    f.press(Key::Esc).unwrap();
    assert!(f.screen.reader.is_none() && f.screen.body.is_empty());
    assert!(f.screen.note_targets.is_empty());
    f.excerpt_note(1, "alpha");
    f.show_notes();
    f.app.library.delete_workspace("one", "one").unwrap();
    f.app.library.create_workspace("one", None).unwrap();
    let error = f.input("#1").unwrap_err();
    assert_eq!(error.code(), "workspace_changed");
    f.screen.failure(error);
    assert!(f.screen.ws.is_none() && f.screen.body.is_empty());
    assert!(f.screen.note_targets.is_empty() && f.screen.text().is_empty());
}

#[test]
fn numbered_note_requests_expire_on_navigation_but_plain_drafts_survive() {
    let mut f = Fixture::new("words.txt", b"saved text", 5);
    f.excerpt_note(1, "text");
    f.show_notes();
    f.screen.insert("#1");
    f.screen.select(2, &f.app);
    assert!(f.screen.note_targets.is_empty());
    f.show_notes();
    assert!(f.screen.text().is_empty());
    f.screen.insert("#1 | 正在编辑的笔记");
    f.screen.select(2, &f.app);
    f.show_notes();
    assert_eq!(f.screen.text(), "#1 | 正在编辑的笔记");
    f.screen.drafts[5].clear();
    f.screen.cursor = 0;
    f.library
        .delete_paper("one", &f.paper.id, &f.paper.id)
        .unwrap();
    f.library
        .import_bytes("one", "again.txt", b"saved text")
        .unwrap();
    let error = f.input("#1").unwrap_err();
    assert_eq!(error.code(), "paper_not_found");
    f.screen.failure(error);
    assert!(f.screen.reader.is_none() && f.screen.note_targets.is_empty());
    f.show_notes();
    assert!(f.screen.body.contains("text") && f.screen.body.contains("只在笔记列表显示的批注"));
    assert!(!f.screen.body.contains("原文 #"));
}

#[test]
fn help_and_theme_return_to_the_same_page_and_ranked_result() {
    let text = format!("{}needle\n{}", "资料\n".repeat(80), "原文\n".repeat(140));
    let mut f = Fixture::new("long.txt", text.as_bytes(), 3);
    f.input("needle").unwrap();
    f.press(Key::PageDown).unwrap();
    let origin = (f.screen.body.clone(), f.screen.scroll);
    f.input("#1").unwrap();
    f.press(Key::PageDown).unwrap();
    let scroll = f.screen.scroll;
    let body = f.screen.body.clone();
    for event in [
        KeyEvent::new(Key::F(1), Mod::NONE),
        KeyEvent::new(Key::Char('?'), Mod::NONE),
        KeyEvent::new(Key::Char('t'), Mod::CONTROL),
    ] {
        f.screen.event(Event::Key(event), &f.app, &f.rt).unwrap();
        f.draw();
        assert!(matches!(f.screen.page, 10 | super::super::THEME));
        f.press(Key::Esc).unwrap();
        f.draw();
        assert!(f.screen.reader.is_some() && f.screen.focus == Focus::Nav);
        assert_eq!((&f.screen.body, f.screen.scroll), (&body, scroll));
    }
    f.press(Key::Esc).unwrap();
    assert_eq!((f.screen.body, f.screen.scroll), origin);
}

#[test]
fn help_preserves_a_ranked_list_and_its_caret_but_retires_invalid_row_numbers() {
    let text = format!("{}关键词{}", "资料\n".repeat(80), "原文\n".repeat(140));
    let mut f = Fixture::new("long.txt", text.as_bytes(), 3);
    f.input("关键词").unwrap();
    f.press(Key::PageDown).unwrap();
    let origin = (f.screen.body.clone(), f.screen.scroll);
    assert!(origin.1 > 0);
    for draft in ["新👩‍🔬检索", "#1"] {
        f.screen.insert(draft);
        f.press(Key::Left).unwrap();
        let cursor = f.screen.cursor;
        f.press(Key::F(1)).unwrap();
        f.draw();
        f.press(Key::Esc).unwrap();
        f.draw();
        assert_eq!((&f.screen.body, f.screen.scroll), (&origin.0, origin.1));
        assert!(f.screen.focus == Focus::Editor && !f.screen.reader_targets.is_empty());
        assert_eq!((f.screen.text(), f.screen.cursor), (draft, cursor));
        f.screen.drafts[3].clear();
        f.screen.cursor = 0;
    }
    f.screen.insert("#1");
    f.press(Key::F(1)).unwrap();
    f.library
        .delete_paper("one", &f.paper.id, &f.paper.id)
        .unwrap();
    f.press(Key::Esc).unwrap();
    assert!(f.screen.text().is_empty() && f.screen.reader_targets.is_empty());
    assert!(f.screen.body.is_empty() && f.screen.paused_reader.is_none());
}

#[test]
fn help_return_rejects_a_retired_hit_or_recreated_workspace() {
    for replace_workspace in [false, true] {
        let mut f = Fixture::new("words.txt", b"private excerpt", 3);
        f.input("private").unwrap();
        f.input("#1").unwrap();
        f.press(Key::F(1)).unwrap();
        f.draw();
        assert!(f.screen.reader.is_none() && f.screen.paused_reader.is_some());
        if replace_workspace {
            f.app.library.delete_workspace("one", "one").unwrap();
            f.app.library.create_workspace("one", None).unwrap();
        } else {
            f.library
                .delete_paper("one", &f.paper.id, &f.paper.id)
                .unwrap();
        }
        f.press(Key::Esc).unwrap();
        assert!(f.screen.reader.is_none() && f.screen.paused_reader.is_none());
        assert!(f.screen.body.is_empty() && f.screen.reader_targets.is_empty());
        assert_eq!(f.screen.ws.is_none(), replace_workspace);
        assert!(!f.screen.notice.is_empty());
    }
}

#[test]
fn returning_from_help_rechecks_changed_bookmarks_and_reflows_the_original_text() {
    let text = format!("{}定位{}", "前".repeat(198), "后".repeat(500));
    let mut f = Fixture::new("资料.txt", text.as_bytes(), 2);
    let mark = f.web_mark(1, "");
    f.input("#1").unwrap();
    f.screen.scroll = 6;
    assert!(f.draw().contains("定位"));
    f.press(Key::Char('m')).unwrap();
    f.press(Key::F(1)).unwrap();
    f.draw_at(38, 12);
    f.library
        .remove_bookmark("one", &f.paper.id, &mark)
        .unwrap();
    f.press(Key::Esc).unwrap();
    assert!(f.draw_at(38, 12).contains("定位"));
    assert_eq!(f.screen.scroll, 11);
    assert!(!f.screen.reader.as_ref().unwrap().menu_open());
    assert!(f.screen.notice.contains("书签已变更"));
    f.press(Key::F(1)).unwrap();
    f.screen.select(4, &f.app);
    f.screen.select(2, &f.app);
    assert!(f.screen.reader.is_none() && f.screen.paused_reader.is_none());
    assert!(!f.screen.body.contains("定位"));
}

#[test]
fn direct_open_pages_include_blanks_and_share_whole_page_marks_without_removing_selections() {
    let mut f = Fixture::new("three.pdf", &sample_pdf(), 2);
    let selection = f.web_mark(1, "alpha");
    let other = f.web_mark(3, "");
    let list = f.screen.body.clone();
    f.input("#1 1").unwrap();
    let frame = f.draw();
    assert!(frame.contains("第1/3页") && frame.contains("alpha") && frame.contains("B书签"));
    f.screen
        .event(
            Event::Key(KeyEvent::new(Key::Char('k'), Mod::CONTROL)),
            &f.app,
            &f.rt,
        )
        .unwrap();
    assert!(f.screen.focus == Focus::Palette && f.draw().contains("搜索页面"));
    f.press(Key::Esc).unwrap();
    assert!(f.screen.reader.is_some() && f.screen.focus == Focus::Nav);
    assert!(f.press(Key::Left).is_err());
    f.press(Key::Char('b')).unwrap();
    assert!(f.draw().contains('★'));
    assert_eq!(f.marks().len(), 3);
    f.press(Key::Right).unwrap();
    assert!(f.draw().contains("第2/3页") && f.screen.body.contains("未提取到文字"));
    f.press(Key::Right).unwrap();
    assert!(f.draw().contains("第3/3页★") && f.screen.body.contains("omega"));
    assert!(f.press(Key::Right).is_err());
    f.press(Key::Char('m')).unwrap();
    assert!(f.draw().contains("整页书签") && f.screen.body.contains("第 1 页"));
    f.press(Key::Up).unwrap();
    f.press(Key::Enter).unwrap();
    assert!(f.screen.body.contains("alpha"));
    f.press(Key::Char('b')).unwrap();
    assert_eq!(
        f.marks().iter().map(|b| b.id.as_str()).collect::<Vec<_>>(),
        [selection.as_str(), other.as_str()]
    );
    f.press(Key::Esc).unwrap();
    assert_eq!(f.screen.body, list);
    assert!(f.screen.focus == Focus::Editor && f.screen.text().is_empty());
    f.input("#1").unwrap();
    assert!(f.screen.body.contains("alpha"));
}

#[test]
fn search_opens_the_ranked_byte_offset_and_restores_the_exact_result_and_scroll() {
    let content = format!(
        "{} needle tail {}",
        "start alpha\n".repeat(400),
        "data text\n".repeat(100)
    );
    let mut f = Fixture::new("words.txt", content.as_bytes(), 3);
    f.input("needle").unwrap();
    assert!(f.screen.body.contains("needle") && f.screen.max_scroll > 0);
    f.press(Key::PageDown).unwrap();
    let scroll = f.screen.scroll;
    let list = f.screen.body.clone();
    let start = f.screen.reader_targets[0].start;
    assert!(scroll > 0 && start > 0);
    f.input("#1").unwrap();
    assert!(
        f.screen
            .body
            .split_once("\n\n")
            .unwrap()
            .1
            .starts_with(&content[start..start + 20])
    );
    assert!(f.screen.body.contains("needle"));
    f.press(Key::PageUp).unwrap();
    f.draw();
    assert!(f.screen.body.contains("页内 1/"));
    f.press(Key::End).unwrap();
    f.draw();
    f.press(Key::Esc).unwrap();
    assert_eq!(
        (f.screen.body.as_str(), f.screen.scroll),
        (list.as_str(), scroll)
    );
    f.input("#1").unwrap();
    f.press(Key::Esc).unwrap();
    f.input("no-matches-expected").unwrap();
    assert!(f.screen.reader_targets.is_empty() && f.input("#1").is_err());
    assert!(f.app.library.history("one").unwrap().is_empty());
}

#[test]
fn a_retired_search_result_does_not_reveal_excerpts_or_clear_the_query() {
    let mut f = Fixture::new("words.txt", b"private excerpt", 3);
    let (_, targets) = f.library.reader_search("one", "private", 12).unwrap();
    f.screen.insert("private");
    f.screen.start_task(&f.rt, None, async move {
        Ok(Completion::Search {
            body: "private excerpt".into(),
            targets,
        })
    });
    f.library
        .delete_paper("one", &f.paper.id, &f.paper.id)
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while f.screen.task.is_some() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
        f.screen.poll(&f.app);
    }
    assert!(f.screen.reader_targets.is_empty() && f.screen.body.is_empty());
    assert_eq!(f.screen.text(), "private");
}

#[test]
fn stale_list_reimport_or_workspace_cannot_rebind_read_or_write_requests() {
    let mut f = Fixture::new("words.txt", b"alpha", 2);
    f.library
        .update_paper(
            "one",
            &f.paper.id,
            &f.paper.updated_at,
            Metadata {
                title: Some("replacement".into()),
                ..Default::default()
            },
        )
        .unwrap();
    let err = f.input("#1").unwrap_err();
    assert_eq!(err.code(), "paper_changed");
    f.screen.failure(err);
    assert!(f.screen.body.is_empty() && f.screen.reader_targets.is_empty());
    assert!(f.screen.text().is_empty() && f.screen.cursor == 0);
    f.screen.select(3, &f.app);
    f.screen.focus(Focus::Editor);
    f.input("alpha").unwrap();
    f.input("#1").unwrap();
    f.library
        .delete_paper("one", &f.paper.id, &f.paper.id)
        .unwrap();
    let replacement = f
        .library
        .import_bytes("one", "again.txt", b"alpha")
        .unwrap()
        .paper;
    assert_eq!(replacement.id, f.paper.id);
    let err = f.press(Key::Char('b')).unwrap_err();
    assert_eq!(err.code(), "paper_changed");
    f.screen.failure(err);
    assert!(f.screen.reader.is_none() && f.screen.body.is_empty() && f.marks().is_empty());
    f.screen.select(2, &f.app);
    f.screen.focus(Focus::Editor);
    f.input("#1 1").unwrap();
    f.app.library.delete_workspace("one", "one").unwrap();
    let ws = f.app.library.create_workspace("one", None).unwrap();
    let lib = f.app.library.for_workspace("one", &ws.instance_id);
    lib.import_bytes("one", "again.txt", b"alpha").unwrap();
    let err = f.press(Key::Char('b')).unwrap_err();
    assert_eq!(err.code(), "workspace_changed");
    f.screen.failure(err);
    assert!(f.screen.ws.is_none() && f.screen.body.is_empty() && f.screen.reader.is_none());
    assert!(lib.bookmarks("one", &f.paper.id).unwrap().items.is_empty());
}

#[test]
fn returning_to_a_search_rejects_reindexed_excerpts_even_when_timestamps_match() {
    let mut f = Fixture::new("three.pdf", &sample_pdf(), 3);
    f.input("omega").unwrap();
    f.input("#1").unwrap();
    assert!(f.draw().contains("第3/3页"));
    f.press(Key::Left).unwrap();
    f.library
        .transaction(Some("one"), true, |db| {
            db.execute(
                "UPDATE pages SET digest=?1 WHERE workspace='one' AND number=3",
                ["0".repeat(64)],
            )?;
            Ok(())
        })
        .unwrap();
    let err = f.press(Key::Esc).unwrap_err();
    assert_eq!(err.code(), "paper_changed");
    f.screen.failure(err);
    assert!(f.screen.body.is_empty() && f.screen.reader_targets.is_empty());
}

#[test]
fn a_replaced_web_bookmark_is_not_removed_by_an_old_terminal_or_a_repeated_key() {
    let mut f = Fixture::new("words.txt", b"mark me", 2);
    let first = f.web_mark(1, "");
    f.input("#1").unwrap();
    f.library
        .remove_bookmark("one", &f.paper.id, &first)
        .unwrap();
    let replacement = f.web_mark(1, "");
    let err = f.press(Key::Char('b')).unwrap_err();
    assert_eq!(err.code(), "bookmark_not_found");
    f.press(Key::Char('m')).unwrap();
    f.press(Key::Esc).unwrap();
    let repeat = KeyEvent::new_with_kind(Key::Char('b'), Mod::NONE, KeyEventKind::Repeat);
    f.screen.event(Event::Key(repeat), &f.app, &f.rt).unwrap();
    f.screen
        .event(Event::Paste("b".into()), &f.app, &f.rt)
        .unwrap();
    assert_eq!(f.marks()[0].id, replacement);
    f.press(Key::Char('b')).unwrap();
    assert!(f.marks().is_empty());
}

#[test]
fn long_utf8_pages_stay_bounded_and_return_the_final_line() {
    let text = format!("first\n{}last", "文本🙂\n".repeat(8000));
    let mut f = Fixture::new("long.txt", text.as_bytes(), 2);
    f.input("#1").unwrap();
    assert!(f.screen.body.contains("first") && !f.screen.body.contains("last"));
    f.press(Key::End).unwrap();
    assert!(f.draw().contains("last"));
    f.press(Key::Home).unwrap();
    assert!(f.draw().contains("first"));
    f.screen.scroll = f.screen.max_scroll;
    f.wheel(MouseEventKind::ScrollDown);
    assert!(f.draw().contains("页内2/"));
    f.wheel(MouseEventKind::ScrollUp);
    assert!(f.draw().contains("页内1/"));
    assert_eq!(f.screen.scroll, f.screen.max_scroll);
}

#[test]
fn search_reveals_the_literal_and_returns_to_the_same_chinese_passage_after_resize() {
    let text = format!(
        "{}返回标记{}实际命中{}",
        "文".repeat(198),
        "字".repeat(570),
        "尾".repeat(130)
    );
    let mut f = Fixture::new("资料.txt", text.as_bytes(), 3);
    f.input("实际命中").unwrap();
    let original = f.screen.body.clone();
    // Prompt, blank separator and title precede six 33-character rows.
    f.screen.scroll = 9;
    assert!(f.draw().contains("返回标记"));
    f.input("#1").unwrap();
    assert!(f.draw_at(38, 12).contains("实际命中"));
    f.press(Key::Esc).unwrap();
    let frame = f.draw_at(38, 12);
    assert!(frame.contains("返回标记"));
    assert_eq!(f.screen.body, original);
    assert!(f.screen.scroll > 9 && f.screen.focus == Focus::Editor);
    f.input("#1").unwrap();
    assert!(f.draw().contains("实际命中"));
}

#[test]
fn narrow_reader_pins_the_page_and_keeps_chinese_and_combined_glyphs_intact() {
    let title = format!("{}.txt", "长标题".repeat(18));
    let text = format!(
        "{}a两字👩‍🔬e\u{301}\n{}末行",
        "甲".repeat(17),
        "换行\n".repeat(16)
    );
    let mut f = Fixture::new(&title, text.as_bytes(), 2);
    f.input("#1").unwrap();
    let frame = f.draw_at(38, 12);
    assert!(frame.contains(&format!("{}a", "甲".repeat(17))));
    assert!(frame.contains("两字👩‍🔬e\u{301}"));
    f.press(Key::End).unwrap();
    let frame = f.draw_at(38, 12);
    assert!(frame.contains("第1/1页") && frame.contains("末行"));
    for glyph in ["👩‍🔬", "e\u{301}", "🇨🇳"] {
        let raw = format!("开头\r\n甲\t中{glyph}尾");
        let start = raw.find(glyph).unwrap();
        for inside in 1..glyph.len() {
            let end = view::section_end(&raw, 0, start + inside);
            assert!(end == start || end == start + glyph.len());
        }
    }
}

#[test]
fn bookmark_menu_reflows_without_losing_the_selected_row_or_reading_position() {
    let text = format!("{}定位{}", "前".repeat(198), "后".repeat(500));
    let mut f = Fixture::new("资料.txt", text.as_bytes(), 2);
    f.web_mark(1, "");
    f.input("#1").unwrap();
    f.screen.scroll = 6;
    assert!(f.draw().contains("定位"));
    f.press(Key::Char('m')).unwrap();
    // Simulate a full list in a rendering-only fixture. Never open a synthetic row.
    let reader = f.screen.reader.as_mut().unwrap();
    reader.page.marks = (1..=100).map(|page| (page, page.to_string())).collect();
    f.press(Key::End).unwrap();
    assert!(f.draw().contains("▶第100页"));
    assert!(f.draw_at(38, 12).contains("▶第100页"));
    f.wheel(MouseEventKind::ScrollUp);
    assert!(f.draw_at(38, 12).contains("▶第99页"));
    f.press(Key::Esc).unwrap();
    assert!(f.draw_at(38, 12).contains("定位"));
    assert_eq!(f.screen.scroll, 11);
}

#[test]
fn refreshing_a_numbered_list_retires_old_row_commands_but_preserves_search_text() {
    let mut f = Fixture::new("first.txt", b"alpha", 2);
    f.screen.insert("#1 1");
    f.library
        .import_bytes("one", "second.txt", b"beta")
        .unwrap();
    f.press(Key::Esc).unwrap();
    assert!(f.screen.text().is_empty() && f.screen.reader_targets.len() == 2);
    f.screen.select(3, &f.app);
    f.screen.focus(Focus::Editor);
    f.screen.insert("#中文词");
    f.press(Key::Esc).unwrap();
    assert_eq!(f.screen.text(), "#中文词");
}
