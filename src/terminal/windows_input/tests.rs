use super::*;
use crate::terminal::{App, KeyEvent, Runtime, SETTINGS, STUDIES, THEME, TOOLS};

struct Terminal {
    _root: tempfile::TempDir,
    app: App,
    rt: Runtime,
    screen: Screen,
    input: Input,
}

impl Terminal {
    fn new(page: usize, focus: Focus) -> Self {
        let root = tempfile::tempdir().unwrap();
        let app = App::isolated(root.path()).unwrap();
        let ws = app.library.create_workspace("lab", None).unwrap();
        let mut screen = Screen::new(Some(ws));
        screen.select(page, &app);
        screen.focus(focus);
        screen.editor_width = 76;
        Self {
            _root: root,
            app,
            rt: Runtime::new().unwrap(),
            screen,
            input: Input::default(),
        }
    }

    fn edge(&mut self, key: Key, modifiers: Mod, kind: KeyEventKind) {
        let event = Event::Key(KeyEvent::new_with_kind(key, modifiers, kind));
        if let Some(event) = self.input.normalize(event, &mut self.screen) {
            assert!(!self.screen.event(event, &self.app, &self.rt).unwrap());
        }
    }

    fn key(&mut self, key: Key, modifiers: Mod) {
        self.edge(key, modifiers, KeyEventKind::Press);
        self.edge(key, modifiers, KeyEventKind::Release);
    }

    fn conpty_text(&mut self, text: &str) {
        for ch in text.chars() {
            match ch {
                '\r' => self.key(Key::Enter, Mod::NONE),
                '\n' => self.key(Key::Enter, Mod::CONTROL),
                _ => self.key(Key::Char(ch), Mod::NONE),
            }
        }
    }
}

#[test]
fn model_name_and_address_must_never_receive_a_second_pasted_line() {
    let mut t = Terminal::new(7, Focus::Editor);
    for first in ["+sample", "model", "openai", "https://example.invalid/v1"] {
        t.conpty_text(first);
        t.conpty_text("\r\nPRIVATE_SUFFIX\r");
        assert!(t.screen.text().is_empty() && t.screen.focus == Focus::Editor);
        assert!(!t.screen.body.contains("PRIVATE_SUFFIX"));
        t.key(Key::F(4), Mod::NONE);
        assert!(t.screen.notice.contains("重新输入"));
        t.conpty_text(first);
        t.key(Key::F(4), Mod::NONE);
    }
    t.conpty_text("set");
    t.key(Key::F(4), Mod::NONE);
    assert!(t.screen.masked_input());
    t.conpty_text("INVALID KEY");
    assert!(t.screen.text().is_empty());
    t.key(Key::F(4), Mod::NONE);
    assert!(t.screen.masked_input() && t.screen.focus == Focus::Editor);
    assert!(t.app.research.providers().unwrap().is_empty());
}

#[test]
fn a_split_key_never_advances_to_confirmation_or_saves_a_partial_value() {
    let mut t = Terminal::new(7, Focus::Editor);
    for field in [
        "+test",
        "model",
        "openai",
        "https://example.invalid/v1",
        "set",
    ] {
        t.conpty_text(field);
        t.key(Key::F(4), Mod::NONE);
    }
    assert!(t.screen.masked_input());
    t.conpty_text("HEADPROBE\r\nTAILPROBE\rYES\r");
    assert!(t.screen.masked_input() && t.screen.focus == Focus::Editor);
    assert!(t.screen.text().is_empty() && t.screen.query.is_empty());
    assert!(t.app.research.providers().unwrap().is_empty());
    t.key(Key::F(4), Mod::NONE);
    assert!(t.screen.masked_input() && t.screen.text().is_empty());
    t.conpty_text("RETRYPROBE\r\n");
    assert_eq!(t.screen.text(), "RETRYPROBE");
    t.key(Key::F(4), Mod::NONE);
    assert!(t.screen.focus == Focus::Consent);
    t.conpty_text("YES\r");
    assert!(t.app.research.providers().unwrap().is_empty());
    t.key(Key::Esc, Mod::NONE);
    assert!(t.screen.provider.is_none() && t.screen.query.is_empty());
    let logs = t.app.library.logs().unwrap();
    for private in ["HEADPROBE", "TAILPROBE", "RETRYPROBE"] {
        assert!(!logs.contains(private) && !t.screen.body.contains(private));
    }
}

#[test]
fn closing_a_bookmark_menu_with_a_pasted_newline_cannot_change_a_bookmark() {
    let mut t = Terminal::new(2, Focus::Editor);
    let ws = t.screen.ws.as_ref().unwrap();
    let lib = t.app.library.for_workspace(&ws.id, &ws.instance_id);
    let paper = lib
        .import_bytes("lab", "sample.txt", b"body")
        .unwrap()
        .paper;
    t.screen.select(2, &t.app);
    t.screen.focus(Focus::Editor);
    t.conpty_text("#1\r");
    assert!(t.screen.reader.is_some());
    t.conpty_text("b");
    assert!(lib.bookmarks("lab", &paper.id).unwrap().items.is_empty());
    t.key(Key::F(4), Mod::NONE);
    let original = lib.bookmarks("lab", &paper.id).unwrap().items[0].id.clone();
    t.conpty_text("m\rb\r");
    t.key(Key::F(4), Mod::NONE);
    t.conpty_text("b");
    t.key(Key::Esc, Mod::NONE);
    t.key(Key::F(4), Mod::NONE);
    assert!(t.screen.reader.is_some());
    assert_eq!(
        lib.bookmarks("lab", &paper.id).unwrap().items[0].id,
        original
    );
    t.conpty_text("B");
    t.key(Key::F(4), Mod::NONE);
    assert!(lib.bookmarks("lab", &paper.id).unwrap().items.is_empty());
}

#[test]
fn conpty_lines_never_send_or_execute_a_pasted_command() {
    let mut t = Terminal::new(4, Focus::Editor);
    t.conpty_text("/clear\r\nYES\n正文\r");
    t.key(Key::Char('j'), Mod::CONTROL);
    t.key(Key::Enter, Mod::SHIFT);
    t.key(Key::Char('s'), Mod::CONTROL);
    assert_eq!(t.screen.text(), "/clear\nYES\n正文\n\n\n");
    assert!(t.screen.removal.is_none() && t.screen.task.is_none());
    assert!(t.screen.focus == Focus::Editor);
    t.screen.drafts[4].clear();
    t.screen.cursor = 0;
    t.conpty_text("/clear");
    t.edge(Key::F(4), Mod::NONE, KeyEventKind::Press);
    assert!(t.screen.focus == Focus::Consent);
    t.conpty_text("YES\r\n");
    // A held submit key may produce another Press instead of a Repeat.
    t.edge(Key::F(4), Mod::NONE, KeyEventKind::Press);
    t.edge(Key::F(4), Mod::NONE, KeyEventKind::Release);
    assert!(t.screen.removal.is_some() && t.screen.text() == "YES");
    t.key(Key::F(4), Mod::NONE);
    assert!(t.screen.removal.is_none() && t.screen.notice.contains("已清空"));
}

#[test]
fn confirmation_needs_a_separate_unmodified_function_key() {
    let mut t = Terminal::new(1, Focus::Nav);
    t.key(Key::Delete, Mod::NONE);
    t.conpty_text("lab\r\n");
    t.key(Key::F(4), Mod::ALT);
    t.key(Key::Char('s'), Mod::CONTROL);
    assert!(t.screen.focus == Focus::Consent && t.screen.notice.contains("F4"));
    assert_eq!(t.app.library.workspaces().unwrap().len(), 1);
    t.key(Key::F(4), Mod::NONE);
    assert!(t.app.library.workspaces().unwrap().is_empty());
}

#[test]
fn windows_release_only_marks_are_inserted_once_and_edit_as_one_grapheme() {
    let mut t = Terminal::new(4, Focus::Editor);
    t.conpty_text("汉字");
    t.edge(Key::Char('👩'), Mod::NONE, KeyEventKind::Press);
    t.edge(Key::Char('\u{200d}'), Mod::NONE, KeyEventKind::Release);
    t.edge(Key::Char('🔬'), Mod::NONE, KeyEventKind::Press);
    t.conpty_text("e");
    t.edge(Key::Char('\u{301}'), Mod::NONE, KeyEventKind::Release);
    t.conpty_text("e\u{301}");
    assert_eq!(t.screen.text(), "汉字👩‍🔬e\u{301}e\u{301}");
    for _ in 0..3 {
        t.key(Key::Backspace, Mod::NONE);
    }
    assert_eq!(t.screen.text(), "汉字");
}

#[test]
fn windows_writes_require_submit_but_reading_and_navigation_keep_enter() {
    let mut t = Terminal::new(1, Focus::Editor);
    for (page, value) in [
        (1, "+new"),
        (2, "data.txt"),
        (5, "题|文"),
        (5, "#1 | 文"),
        (7, "provider"),
        (8, "line"),
        (TOOLS, "+stats.descriptive"),
        (THEME, "reset"),
        (SETTINGS, "multi:on"),
        (STUDIES, "archive s 1 R | done"),
    ] {
        t.screen.page = page;
        t.screen.drafts[page] = value.to_string();
        t.key(Key::Enter, Mod::NONE);
        assert_eq!(t.screen.text(), value);
        assert!(t.screen.notice.contains("F4"));
    }
    for (page, value) in [(1, "lab"), (2, "#1 3"), (3, "needle"), (5, "#1")] {
        t.screen.page = page;
        t.screen.drafts[page] = value.into();
        assert!(t.screen.submit_hint().is_none());
    }
    for focus in [Focus::Nav, Focus::Palette] {
        t.screen.focus(focus);
        assert!(t.screen.submit_hint().is_none());
    }
}
