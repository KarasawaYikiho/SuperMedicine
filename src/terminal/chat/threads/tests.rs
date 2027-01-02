use super::*;
use crate::{app::Context, terminal::chat::tests::render};
use crossterm::event::{Event, KeyCode as Key, KeyEvent, KeyModifiers as Mod};
use std::time::{Duration, Instant};
use tokio::runtime::Runtime;

fn setup() -> (tempfile::TempDir, App, Runtime, Screen) {
    let root = tempfile::tempdir().unwrap();
    let app = App::isolated(root.path()).unwrap();
    let ws = app.library.create_workspace("one", None).unwrap();
    let mut screen = Screen::new(Some(ws));
    screen.select(4, &app);
    screen.focus(Focus::Editor);
    render(&mut screen, 90, 25);
    (root, app, Runtime::new().unwrap(), screen)
}

fn key(s: &mut Screen, app: &App, rt: &Runtime, key: Key, modifiers: Mod) {
    assert!(
        !s.event(Event::Key(KeyEvent::new(key, modifiers)), app, rt)
            .unwrap()
    );
}

fn command(s: &mut Screen, app: &App, rt: &Runtime, text: &str) {
    assert!(s.text().is_empty());
    s.insert(text);
    key(s, app, rt, Key::Enter, Mod::NONE);
    assert!(s.task.is_none() && s.pending.is_none());
}

fn seed(s: &mut Screen, question: &str, answer: &str) {
    s.insert(question);
    s.body = s.commit_chat(
        Context {
            cursor: "private-cursor".into(),
            used: 256,
            budget: 4096,
            turns: 1,
            retained: 1,
            compacted: 0,
            method: "none".into(),
            summary: String::new(),
        },
        Some(answer.into()),
        vec!["复核证据"],
    );
    s.drafts[4].clear();
    s.cursor = 0;
}

#[test]
fn recall_uses_the_current_history_filter_and_never_a_hidden_question() {
    let (_root, app, rt, mut s) = setup();
    let question = "较早的提问👩‍🔬\n待核对的第二行";
    seed(&mut s, question, "needle");
    seed(&mut s, "最新一轮不匹配", "other");
    command(&mut s, &app, &rt, "/find NEEDLE");
    assert!(s.body.contains("匹配 1 轮"));
    key(&mut s, &app, &rt, Key::Char('r'), Mod::CONTROL);
    assert_eq!(s.text(), question);
    key(&mut s, &app, &rt, Key::Left, Mod::NONE);
    let caret = s.cursor;
    key(&mut s, &app, &rt, Key::Char('r'), Mod::CONTROL);
    assert_eq!((s.text(), s.cursor), (question, caret));
    s.drafts[4].clear();
    s.cursor = 0;
    command(&mut s, &app, &rt, "/find absent");
    key(&mut s, &app, &rt, Key::Char('r'), Mod::CONTROL);
    assert!(s.text().is_empty() && !s.notice.is_empty());
    command(&mut s, &app, &rt, "/find");
    key(&mut s, &app, &rt, Key::Char('r'), Mod::CONTROL);
    assert!(s.text().is_empty());
    command(&mut s, &app, &rt, "/chats");
    key(&mut s, &app, &rt, Key::Char('r'), Mod::CONTROL);
    assert!(s.text().is_empty());
    command(&mut s, &app, &rt, "/history");
    key(&mut s, &app, &rt, Key::Char('r'), Mod::CONTROL);
    assert_eq!(s.text(), "最新一轮不匹配");
}

#[test]
fn stable_numbers_search_and_history_survive_new_pin_and_switch() {
    let (_root, app, rt, mut s) = setup();
    command(&mut s, &app, &rt, "/new");
    assert_eq!(s.chat().unwrap().id, 1);
    seed(&mut s, "first\nquestion", "Distinctive answer");
    command(&mut s, &app, &rt, "/pin");
    command(&mut s, &app, &rt, "/new");
    assert_eq!(s.chat().unwrap().id, 2);
    assert!(s.context().is_none() && !s.body.contains("Distinctive"));
    command(&mut s, &app, &rt, "/rename 研究\n 2");
    command(&mut s, &app, &rt, "/chats");
    let list = render(&mut s, 100, 28);
    assert!(list.contains("#1firstquestion") && list.contains("当前#2研究2"));
    assert!(list.contains("置顶") && !list.contains("private-cursor"));
    assert!(s.body.find("#1").unwrap() < s.body.find("#2").unwrap());
    command(&mut s, &app, &rt, "/chats DISTINCTIVE");
    assert!(s.body.contains("#1") && !s.body.contains("#2"));
    command(&mut s, &app, &rt, "/switch #1");
    assert!(render(&mut s, 38, 12).contains("Distinctiveanswer"));
    assert_eq!(s.context().unwrap().cursor, "private-cursor");
    command(&mut s, &app, &rt, "/find DISTINCTIVE");
    key(&mut s, &app, &rt, Key::F(2), Mod::NONE);
    assert!(s.body.contains("匹配 1 轮") && s.body.contains("复核证据"));
    command(&mut s, &app, &rt, "/history");
    key(&mut s, &app, &rt, Key::Char('r'), Mod::CONTROL);
    assert_eq!(s.text(), "first\nquestion");
}

#[test]
fn keyboard_switches_restore_unicode_drafts_and_carets_only_in_their_original_generation() {
    let (_root, app, rt, mut s) = setup();
    let first = s.ws.clone().unwrap();
    let other = app.library.create_workspace("two", None).unwrap();
    let draft = "首行👩‍🔬\n秘密草稿";
    s.insert(draft);
    key(&mut s, &app, &rt, Key::Left, Mod::NONE);
    let caret = s.cursor;
    key(&mut s, &app, &rt, Key::Char('n'), Mod::CONTROL);
    command(&mut s, &app, &rt, "/chats 秘密");
    assert!(s.body.contains("#1") && s.body.contains("草稿") && !s.body.contains("秘密"));
    s.insert("第二段未发内容");
    key(&mut s, &app, &rt, Key::F(3), Mod::NONE);
    assert_eq!(s.text(), "第二段未发内容");
    assert!(!s.transcript.listing);
    key(&mut s, &app, &rt, Key::F(3), Mod::NONE);
    assert!(s.transcript.listing && s.body.contains("F3 返回"));
    key(&mut s, &app, &rt, Key::Left, Mod::ALT);
    assert_eq!((s.text(), s.cursor), (draft, caret));
    key(&mut s, &app, &rt, Key::Right, Mod::ALT);
    s.switch_workspace(other);
    s.focus(Focus::Editor);
    command(&mut s, &app, &rt, "/chats");
    assert!(s.body.contains("1/32") && !s.body.contains(" · 草稿"));
    s.insert("unrelated");
    s.switch_workspace(first);
    s.focus(Focus::Editor);
    assert_eq!(s.text(), "第二段未发内容");
    key(&mut s, &app, &rt, Key::Right, Mod::ALT);
    assert_eq!((s.text(), s.cursor), (draft, caret));
    app.library.delete_workspace("one", "one").unwrap();
    s.switch_workspace(app.library.create_workspace("one", None).unwrap());
    s.focus(Focus::Editor);
    assert!(s.text().is_empty());
    command(&mut s, &app, &rt, "/chats");
    assert!(s.body.contains("1/32") && !s.body.contains("#2"));
}

#[test]
fn clear_and_delete_require_typed_consent_and_preserve_the_surviving_draft() {
    let (_root, app, rt, mut s) = setup();
    seed(&mut s, "first private question", "answer");
    command(&mut s, &app, &rt, "/clear");
    let prompt = render(&mut s, 96, 24);
    assert!(prompt.contains("手动输入YES") && !prompt.contains("远程发送"));
    s.event(Event::Paste("YES".into()), &app, &rt).unwrap();
    assert!(s.text().is_empty() && s.submit(&app, &rt).is_err());
    key(&mut s, &app, &rt, Key::Esc, Mod::NONE);
    assert!(s.removal.is_none() && s.context().is_some() && s.drafts[4].is_empty());
    s.focus(Focus::Editor);
    command(&mut s, &app, &rt, "/clear");
    command(&mut s, &app, &rt, "YES");
    assert!(s.context().is_none() && !s.body.contains("answer"));
    command(&mut s, &app, &rt, "/chats");
    assert!(!s.body.contains("private question"));
    s.insert("retained draft");
    key(&mut s, &app, &rt, Key::Char('n'), Mod::CONTROL);
    command(&mut s, &app, &rt, "/delete");
    key(&mut s, &app, &rt, Key::Left, Mod::ALT);
    key(&mut s, &app, &rt, Key::Char('n'), Mod::CONTROL);
    assert_eq!(s.chat().unwrap().id, 2);
    command(&mut s, &app, &rt, "YES");
    assert_eq!(s.text(), "retained draft");
    key(&mut s, &app, &rt, Key::Char('n'), Mod::CONTROL);
    command(&mut s, &app, &rt, "/delete 1");
    assert!(s.body.contains("草稿") && !s.body.contains("retained draft"));
    command(&mut s, &app, &rt, "YES");
    assert_eq!(s.chat().unwrap().id, 3);
    command(&mut s, &app, &rt, "/delete 3");
    command(&mut s, &app, &rt, "YES");
    assert!(s.chat_book().unwrap().empty());
    assert_eq!(s.chat().unwrap().id, 4);
}

#[test]
fn invalid_commands_stay_local_and_expired_context_never_retries_as_a_new_chat() {
    let (_root, app, rt, mut s) = setup();
    seed(&mut s, "existing", "retained");
    for invalid in [
        "/new 1",
        "/switch 99",
        "/switch 0",
        "/switch 1 2",
        "/delete 1 YES",
        "/clear YES",
        "/compact other",
        "/pin 99",
        "/rename",
        "/unknown",
        "/history extra",
    ] {
        s.insert(invalid);
        assert!(s.submit(&app, &rt).is_err());
        assert!(s.task.is_none() && s.removal.is_none() && s.pending.is_none());
        assert_eq!(s.text(), invalid);
        s.drafts[4].clear();
        s.cursor = 0;
    }
    s.insert("keep my question");
    s.submit(&app, &rt).unwrap();
    assert!(s.task.is_some());
    key(&mut s, &app, &rt, Key::Char('n'), Mod::CONTROL);
    key(&mut s, &app, &rt, Key::Right, Mod::ALT);
    key(&mut s, &app, &rt, Key::F(3), Mod::NONE);
    let deadline = Instant::now() + Duration::from_secs(5);
    while s.task.is_some() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
        s.poll(&app);
    }
    assert!(s.notice.contains("失效"));
    assert_eq!(s.text(), "keep my question");
    assert_eq!(s.context().unwrap().cursor, "private-cursor");
    assert_eq!(s.chat().unwrap().id, 1);
    key(&mut s, &app, &rt, Key::Char('n'), Mod::CONTROL);
    assert!(s.context().is_none() && s.text().is_empty());
    assert!(
        app.research
            .runs(&s.ws.as_ref().unwrap().instance_id, 10)
            .unwrap()
            .is_empty()
    );
    command(&mut s, &app, &rt, "/switch 1");
    assert_eq!(s.text(), "keep my question");
    assert!(s.body.contains("retained"));
}

#[test]
fn full_books_and_workspace_limits_never_evict_or_overwrite_drafts() {
    let (_root, app, rt, mut s) = setup();
    let first = s.ws.clone().unwrap();
    for i in 1..=LIMIT {
        s.insert(&format!("draft {i}"));
        if i < LIMIT {
            key(&mut s, &app, &rt, Key::Char('n'), Mod::CONTROL);
        }
    }
    assert!(s.change_chat(None, true).is_err());
    assert_eq!(s.text(), "draft 32");
    key(&mut s, &app, &rt, Key::Right, Mod::ALT);
    assert_eq!(s.text(), "draft 1");
    for i in 1..WORKSPACES {
        s.switch_workspace(
            app.library
                .create_workspace(&format!("ws{i}"), None)
                .unwrap(),
        );
        s.focus(Focus::Editor);
        s.insert("pending");
    }
    let overflow = app.library.create_workspace("overflow", None).unwrap();
    s.switch_workspace(overflow.clone());
    s.focus(Focus::Editor);
    s.insert("cannot park");
    assert!(s.text().is_empty() && s.notice.contains("16 个工作区"));
    s.switch_workspace(first);
    s.focus(Focus::Editor);
    assert_eq!(s.text(), "draft 1");
    key(&mut s, &app, &rt, Key::Left, Mod::ALT);
    assert_eq!(s.text(), "draft 32");
    s.switch_workspace(app.library.workspace("ws1").unwrap());
    s.focus(Focus::Editor);
    assert_eq!(s.text(), "pending");
    s.drafts[4].clear();
    s.switch_workspace(overflow);
    s.focus(Focus::Editor);
    s.insert("now available");
    assert_eq!(s.text(), "now available");
}
