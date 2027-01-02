use super::*;
use crate::{
    app::Context,
    research::{Answer, Evidence, ProviderEdit},
    terminal::{
        Event, Key, KeyEvent, Mod, Runtime,
        chat::{Reply, tests::render},
    },
};

fn setup() -> (tempfile::TempDir, App, Runtime, Screen, Library) {
    let root = tempfile::tempdir().unwrap();
    let app = App::isolated(root.path()).unwrap();
    let ws = app.library.create_workspace("one", None).unwrap();
    let library = app.library.for_workspace(&ws.id, &ws.instance_id);
    let mut screen = Screen::new(Some(ws));
    screen.select(4, &app);
    screen.focus(Focus::Editor);
    render(&mut screen, 96, 26);
    (root, app, Runtime::new().unwrap(), screen, library)
}

fn command(s: &mut Screen, app: &App, rt: &Runtime, text: &str) {
    assert!(s.text().is_empty());
    s.insert(text);
    assert!(
        !s.event(Event::Key(KeyEvent::new(Key::Enter, Mod::NONE)), app, rt)
            .unwrap()
    );
    assert!(s.task.is_none() && s.pending.is_none());
}

fn answer(text: &str) -> Answer {
    Answer {
        text: text.into(),
        sources: vec![
            Evidence {
                title: "甲".into(),
                page: 4,
                text: "never-first".into(),
                paper_id: "never-paper-id".into(),
            },
            Evidence {
                title: "乙".into(),
                page: 7,
                text: "never-cited".into(),
                paper_id: "never-paper-id".into(),
            },
        ],
        citations: vec![2],
        model: "never-model".into(),
        roles: vec![],
        run_id: "never-run".into(),
        usage: Default::default(),
        requires_human_review: true,
        claim_support_checked: false,
    }
}

fn seed(s: &mut Screen, n: usize, reply: &str) {
    s.insert(&format!("第{n}个问题"));
    s.body = s.commit_chat(
        Context {
            cursor: format!("never-cursor-{n}"),
            turns: n,
            compacted: n.saturating_sub(2),
            retained: n.min(2),
            budget: 4096,
            used: 128,
            method: "local".into(),
            summary: "never-summary".into(),
        },
        Some(Reply::new(answer(reply)).unwrap()),
        vec!["never-step"],
    );
    s.drafts[4].clear();
    s.cursor = 0;
}

#[test]
fn typed_consent_persists_only_public_fields_in_original_order_and_discloses_truncation() {
    let (_root, app, rt, mut s, lib) = setup();
    for n in 1..=10 {
        seed(&mut s, n, &format!("**答复 {n}** [2]"));
    }
    assert!(s.body.contains("[2] 乙") && s.body.contains("never-cited"));
    assert!(!s.body.contains("never-first"));
    command(&mut s, &app, &rt, "/find never-cited");
    assert!(s.body.contains("匹配 8 轮") && s.body.contains("较早 2 轮"));
    command(&mut s, &app, &rt, "/save");
    assert!(s.body.contains("第3个问题") && !s.body.contains("第1个问题"));
    let prompt = render(&mut s, 96, 26);
    assert!(
        prompt.contains("本地存档") && prompt.contains("第3–10轮") && !prompt.contains("远程发送")
    );
    s.event(Event::Paste("YES".into()), &app, &rt).unwrap();
    assert!(s.text().is_empty() && s.submit(&app, &rt).is_err());
    s.event(Event::Key(KeyEvent::new(Key::Esc, Mod::NONE)), &app, &rt)
        .unwrap();
    assert!(s.archive_save.is_none() && s.drafts[4].is_empty());
    assert_eq!(lib.chat_archives("one", "", 0).unwrap().total, 0);
    s.focus(Focus::Editor);
    command(&mut s, &app, &rt, "/save 公开记录");
    command(&mut s, &app, &rt, "YES");
    assert!(s.focus == Focus::Editor && s.text().is_empty() && s.archive_save.is_none());
    assert!(s.notice.contains("已保存 8 轮"));
    let page = lib.chat_archives("one", "", 0).unwrap();
    assert_eq!(page.total, 1);
    let doc = lib.chat_archive("one", &page.items[0].id).unwrap();
    assert!(!serde_json::to_string(&doc).unwrap().contains("never-"));
    assert_eq!(doc.summary.title, "公开记录");
    for (i, turn) in doc.turns.iter().enumerate() {
        assert_eq!(turn.question, format!("第{}个问题", i + 3));
        assert_eq!(turn.answer, format!("**答复 {}** [2]", i + 3));
        assert_eq!(turn.parent, (i > 0).then_some(i));
        assert_eq!(turn.sources.len(), 2);
        assert_eq!(turn.sources[0].title, "甲");
        assert_eq!(turn.sources[1].page, 7);
    }
    command(&mut s, &app, &rt, "/archives 公开");
    command(&mut s, &app, &rt, "/archive #1");
    assert!(s.body.contains("只读存档") && s.body.contains("[2] 乙 · 第 7 页"));
    assert!(!s.body.contains("never-"));
    command(&mut s, &app, &rt, "/history");
    assert!(s.body.contains("never-cited"));
    assert_eq!(s.context().unwrap().cursor, "never-cursor-10");
    assert!(app.library.history("one").unwrap().is_empty());
}

fn insert_archive(app: &App, lib: &Library, title: &str, answer: &str) -> String {
    let snapshot: Snapshot = serde_json::from_value(serde_json::json!({
        "title": title,
        "turns": [{"question":"跨端问题","answer":answer,"page":5,"starred":true,"regenerated":true}]
    })).unwrap();
    app.save_chat_archive(lib, "one", snapshot).unwrap().id
}

#[test]
fn read_only_view_cannot_send_a_question_or_modify_the_underlying_live_chat() {
    let (_root, app, rt, mut s, lib) = setup();
    seed(&mut s, 1, "本轮回答");
    let id = insert_archive(&app, &lib, "跨端记录", "仅存档中可见");
    command(&mut s, &app, &rt, "/archives");
    command(&mut s, &app, &rt, "/archive 1");
    s.event(
        Event::Key(KeyEvent::new(Key::Char('r'), Mod::CONTROL)),
        &app,
        &rt,
    )
    .unwrap();
    assert!(s.text().is_empty() && s.browsing_archives());
    for cmd in [
        "/compact",
        "/clear",
        "/delete",
        "/pin",
        "/rename 新名称",
        "/save",
        "/prev",
        "/next",
    ] {
        s.insert(cmd);
        assert!(s.submit(&app, &rt).is_err());
        assert!(
            s.task.is_none()
                && s.pending.is_none()
                && s.archive_save.is_none()
                && s.removal.is_none()
        );
        assert!(s.body.contains("仅存档中可见") && s.browsing_archives());
        s.drafts[4].clear();
        s.cursor = 0;
    }
    s.insert("这是草稿");
    assert!(s.submit(&app, &rt).is_err());
    assert!(s.task.is_none() && s.pending.is_none());
    s.event(Event::Key(KeyEvent::new(Key::Esc, Mod::NONE)), &app, &rt)
        .unwrap();
    assert!(
        !s.browsing_archives() && s.body.contains("本轮回答") && !s.body.contains("仅存档中可见")
    );
    assert_eq!(s.drafts[4], "这是草稿");
    assert_eq!(s.context().unwrap().cursor, "never-cursor-1");
    assert_eq!(lib.chat_archives("one", "", 0).unwrap().items[0].id, id);
}

#[test]
fn deleted_archive_is_retired_before_paging_without_opening_its_replacement() {
    let (_root, app, rt, mut s, lib) = setup();
    seed(&mut s, 1, "正在进行的对话");
    let answer = format!("原先的第一页{}原先的末页", "文字\n".repeat(5000));
    let id = insert_archive(&app, &lib, "测试记录", &answer);
    command(&mut s, &app, &rt, "/archives");
    command(&mut s, &app, &rt, "/archive 1");
    assert!(s.body.contains("原先的第一页") && !s.body.contains("原先的末页"));
    lib.delete_chat_archive("one", &id, &id).unwrap();
    insert_archive(&app, &lib, "新记录", "新记录的内容");
    s.insert("/next");
    let err = s.submit(&app, &rt).unwrap_err();
    assert_eq!(err.code(), "chat_archive_not_found");
    s.failure(err);
    assert!(s.browsing_archives() && s.text() == "/next");
    assert!(
        !s.body.contains("原先的") && !s.body.contains("新记录") && !s.body.contains("正在进行")
    );
    s.drafts[4].clear();
    s.cursor = 0;
    s.insert("/archive 1");
    assert!(s.submit(&app, &rt).is_err() && !s.body.contains("新记录"));
    s.drafts[4].clear();
    s.cursor = 0;
    command(&mut s, &app, &rt, "/back");
    assert!(s.body.contains("新记录") && !s.body.contains("测试记录"));
}

#[test]
fn archive_pagination_never_splits_a_combined_glyph() {
    let (_root, app, _rt, _s, lib) = setup();
    let id = insert_archive(&app, &lib, "长文", "marker");
    let mut archive = lib.chat_archive("one", &id).unwrap();
    let start = Detail::new(lib.chat_archive("one", &id).unwrap())
        .text
        .find("marker")
        .unwrap();
    let first = "a".repeat(32 * 1024 - start - 4);
    archive.turns[0].answer = format!("{first}👩‍🔬后续内容");
    let mut detail = Detail::new(archive);
    assert_eq!(detail.pages.len(), 2);
    let head = detail.render();
    detail.index = 1;
    assert!(head.contains("👩‍🔬") || detail.render().contains("👩‍🔬"));
}

#[test]
fn filtered_pages_keep_their_query_and_ids_and_long_details_reach_the_last_character() {
    let (_root, app, rt, mut s, lib) = setup();
    seed(&mut s, 1, "未替换的回答");
    let mut ids = Vec::new();
    for n in 0..21 {
        ids.push(insert_archive(&app, &lib, &format!("标题 {n}"), "find_me%"));
    }
    insert_archive(&app, &lib, "无关", "findXme");
    command(&mut s, &app, &rt, "/archives FIND_me%");
    assert!(s.body.contains("第 1/2 页") && s.body.contains("共 21 份"));
    command(&mut s, &app, &rt, "/next");
    assert!(s.body.contains("#21") && s.body.contains("FIND_me%"));
    let selected = s.transcript.archives.as_ref().unwrap().page.items[0]
        .id
        .clone();
    assert!(ids.contains(&selected));
    let original_title = lib.chat_archive("one", &selected).unwrap().summary.title;
    insert_archive(&app, &lib, "新插入", "find_me%");
    command(&mut s, &app, &rt, "/archive 21");
    assert!(s.body.contains(&original_title) && s.body.contains("第 5 页 · 重新生成 ★"));
    command(&mut s, &app, &rt, "/back");
    assert!(s.body.contains("第 2/2 页") && s.body.contains("共 22 份"));
    command(&mut s, &app, &rt, "/prev");
    assert!(s.body.contains("第 1/2 页"));
    let long = format!("start{}end", "界\n".repeat(36000));
    insert_archive(&app, &lib, "长文", &long);
    command(&mut s, &app, &rt, "/archives 长文");
    command(&mut s, &app, &rt, "/archive 1");
    assert!(s.body.contains("start") && !s.body.contains("end"));
    for _ in 0..6 {
        if s.body.contains("end") {
            break;
        }
        command(&mut s, &app, &rt, "/next");
    }
    assert!(s.body.contains("end"));
    command(&mut s, &app, &rt, "/prev");
    assert!(!s.body.contains("end"));
    assert_eq!(s.context().unwrap().turns, 1);
    command(&mut s, &app, &rt, "/history");
    assert!(s.body.contains("未替换的回答"));
}

#[test]
fn private_text_provider_credentials_and_verbatim_excerpts_block_saves_without_echoing_them() {
    let (_root, app, rt, mut s, lib) = setup();
    let secret = "opaque-synthetic-credential";
    let current = "another-synthetic-credential";
    for (provider, key) in [("test", secret), ("other", current)] {
        app.research
            .save_provider(ProviderEdit {
                provider: provider.into(),
                model: "chat".into(),
                api_format: "openai".into(),
                base_url: "https://example.invalid/v1".into(),
                api_key: Some(key.into()),
                ..Default::default()
            })
            .unwrap();
    }
    assert_eq!(app.research.status().provider, "other");
    for (i, (text, code)) in [
        (secret, "sensitive_input"),
        (current, "sensitive_input"),
        ("<think>hidden</think>", "private_chat_archive"),
        ("复制 never-cited", "invalid_input"),
        ("复制 never-first", "invalid_input"),
    ]
    .into_iter()
    .enumerate()
    {
        if i > 0 {
            command(&mut s, &app, &rt, "/new");
        }
        seed(&mut s, 1, "正常回答");
        seed(&mut s, 2, text);
        command(&mut s, &app, &rt, "/save");
        s.insert("YES");
        let err = s.submit(&app, &rt).unwrap_err();
        assert_eq!(err.code(), code);
        assert!(!err.to_string().contains(text) && !s.body.contains(text));
        s.event(Event::Key(KeyEvent::new(Key::Esc, Mod::NONE)), &app, &rt)
            .unwrap();
        s.focus(Focus::Editor);
    }
    assert_eq!(lib.chat_archives("one", "", 0).unwrap().total, 0);
}

#[test]
fn obsolete_consent_and_browser_state_do_not_follow_a_recreated_workspace() {
    let (_root, app, rt, mut s, lib) = setup();
    seed(&mut s, 1, "旧回答");
    command(&mut s, &app, &rt, "/save");
    s.insert("YES");
    app.library.delete_workspace("one", "one").unwrap();
    let replacement = app.library.create_workspace("one", None).unwrap();
    let err = s.submit(&app, &rt).unwrap_err();
    assert_eq!(err.code(), "workspace_changed");
    s.failure(err);
    assert!(s.archive_save.is_none() && s.ws.is_none() && s.body.is_empty());
    assert!(lib.chat_archives("one", "", 0).is_err());
    s.switch_workspace(replacement);
    s.focus(Focus::Editor);
    command(&mut s, &app, &rt, "/archives");
    assert!(s.body.contains("共 0 份") && !s.body.contains("旧回答"));
    let other = app.library.create_workspace("two", None).unwrap();
    s.switch_workspace(other);
    assert!(s.transcript.archives.is_none() && s.body.is_empty());
}

#[test]
fn malformed_commands_empty_sessions_and_changed_sessions_never_save_or_call_a_model() {
    let (_root, app, rt, mut s, lib) = setup();
    for value in ["/save", "/archive 0", "/prev", "/next", "/back"] {
        s.insert(value);
        assert!(s.submit(&app, &rt).is_err());
        assert!(s.task.is_none() && s.archive_save.is_none() && s.pending.is_none());
        s.drafts[4].clear();
        s.cursor = 0;
    }
    seed(&mut s, 1, "回答");
    command(&mut s, &app, &rt, "/save");
    s.chat_book()
        .unwrap()
        .current_mut()
        .context
        .as_mut()
        .unwrap()
        .cursor = "changed".into();
    s.insert("YES");
    assert!(matches!(s.submit(&app, &rt), Err(Error::Forbidden)));
    assert_eq!(lib.chat_archives("one", "", 0).unwrap().total, 0);
    let mut invalid = answer("无效引用");
    invalid.citations = vec![0];
    assert!(Reply::new(invalid).is_err());
}
