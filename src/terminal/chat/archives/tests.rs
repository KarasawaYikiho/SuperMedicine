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
    assert!(s.text().is_empty() && s.browsing_archives() && s.choosing_question());
    s.event(Event::Key(KeyEvent::new(Key::Esc, Mod::NONE)), &app, &rt)
        .unwrap();
    assert!(s.browsing_archives() && s.focus == Focus::Editor);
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

fn key(s: &mut Screen, app: &App, rt: &Runtime, key: Key, modifiers: Mod) {
    assert!(
        !s.event(Event::Key(KeyEvent::new(key, modifiers)), app, rt)
            .unwrap()
    );
}

fn open_copy(s: &mut Screen, app: &App, rt: &Runtime) {
    command(s, app, rt, "/archives");
    command(s, app, rt, "/archive 1");
    key(s, app, rt, Key::Char('r'), Mod::CONTROL);
    assert!(s.choosing_question() && s.pending.is_none());
}

#[test]
fn only_the_selected_question_becomes_a_new_draft_and_old_chats_keep_their_carets() {
    let (_root, app, rt, mut s, lib) = setup();
    let question = format!("开头👩‍🔬\n{}末尾", "文".repeat(3992));
    assert_eq!(question.chars().count(), 4000);
    let snapshot: Snapshot = serde_json::from_value(serde_json::json!({
        "title":"跨端存档",
        "turns":[
            {"question":"别的问题","answer":"甲".repeat(12000)},
            {"question":question,"answer":"旧回答","page":4,"parent":1,"starred":true,
             "regenerated":true,"sources":[{"title":"旧文献","page":3}]}
        ]
    }))
    .unwrap();
    let id = app.save_chat_archive(&lib, "one", snapshot).unwrap().id;
    let original = serde_json::to_value(lib.chat_archive("one", &id).unwrap()).unwrap();
    seed(&mut s, 1, "当前回答");
    command(&mut s, &app, &rt, "/pin");
    command(&mut s, &app, &rt, "/archives");
    key(&mut s, &app, &rt, Key::Char('r'), Mod::CONTROL);
    assert!(s.focus == Focus::Editor && s.notice.contains("/archive"));
    command(&mut s, &app, &rt, "/archive 1");
    command(&mut s, &app, &rt, "/next");
    assert!(s.body.contains("Ctrl+R") && s.body.contains("旧回答"));
    let draft = "原有草稿👩‍🔬";
    s.insert(draft);
    key(&mut s, &app, &rt, Key::Left, Mod::NONE);
    let caret = s.cursor;
    s.scroll = 3;
    key(&mut s, &app, &rt, Key::Char('r'), Mod::CONTROL);
    s.event(Event::Paste("2".into()), &app, &rt).unwrap();
    assert!(s.query.is_empty() && s.choosing_question());
    s.insert("2");
    let prompt = render(&mut s, 92, 24);
    assert!(prompt.contains("输入问答编号") && !prompt.contains("远程发送"));
    s.scroll = 0;
    render(&mut s, 34, 10);
    key(&mut s, &app, &rt, Key::Esc, Mod::NONE);
    assert!(s.browsing_archives() && s.body.contains("旧回答"));
    assert_eq!((s.text(), s.cursor, s.scroll), (draft, caret, 3));
    render(&mut s, 92, 24);
    key(&mut s, &app, &rt, Key::Char('r'), Mod::CONTROL);
    s.pending = Some(crate::research::AskOptions {
        allow_remote: true,
        ..Default::default()
    });
    command(&mut s, &app, &rt, "2");
    assert_eq!(s.text(), question);
    assert_eq!(s.cursor, question.len());
    assert!(!s.browsing_archives() && s.notice.contains("尚未发送"));
    assert!(s.focus == Focus::Editor && s.pending.is_none() && s.task.is_none());
    let new = s.chat().unwrap();
    assert_eq!(new.id, 2);
    assert!(!new.pinned && new.title.is_empty() && new.context.is_none() && new.recent.is_empty());
    assert!(!s.body.contains("旧") && !s.body.contains("当前回答"));
    s.insert("长");
    assert!(s.notice.contains("4000") && s.text() == question);
    key(&mut s, &app, &rt, Key::Left, Mod::ALT);
    assert_eq!((s.text(), s.cursor), (draft, caret));
    assert!(s.chat().unwrap().pinned && s.body.contains("当前回答"));
    assert_eq!(s.context().unwrap().cursor, "never-cursor-1");
    key(&mut s, &app, &rt, Key::Right, Mod::ALT);
    assert_eq!(s.text(), question);
    assert_eq!(
        serde_json::to_value(lib.chat_archive("one", &id).unwrap()).unwrap(),
        original
    );
    assert!(app.library.history("one").unwrap().is_empty());
    app.research
        .save_provider(ProviderEdit {
            provider: "remote".into(),
            model: "chat".into(),
            api_format: "openai".into(),
            base_url: "https://example.invalid/v1".into(),
            api_key: Some("test-key".into()),
            ..Default::default()
        })
        .unwrap();
    s.submit(&app, &rt).unwrap();
    assert!(s.focus == Focus::Consent && s.pending.is_some() && s.task.is_none());
    assert!(!s.choosing_question() && s.body.contains("核实数据授权"));
    key(&mut s, &app, &rt, Key::Esc, Mod::NONE);
    assert!(s.pending.is_none() && s.drafts[4] == question);
}

#[test]
fn copied_commands_are_literal_until_the_draft_is_cleared_even_after_a_switch() {
    let (_root, app, rt, mut s, lib) = setup();
    let snapshot: Snapshot = serde_json::from_value(serde_json::json!({
        "title":"文本",
        "turns":[{"question":"  /theme light","answer":"不执行"},
                 {"question":"开头\u{200f}隐藏","answer":"拒绝不可见控制字符"}]
    }))
    .unwrap();
    app.save_chat_archive(&lib, "one", snapshot).unwrap();
    open_copy(&mut s, &app, &rt);
    for invalid in [
        "",
        "0",
        "3",
        "-1",
        "+1",
        "2",
        "0001",
        "18446744073709551616",
    ] {
        s.query.clear();
        s.cursor = 0;
        s.insert(invalid);
        assert!(s.submit(&app, &rt).is_err());
        assert!(s.choosing_question() && s.drafts[4].is_empty() && s.task.is_none());
        assert_eq!(s.chat().unwrap().id, 1);
    }
    s.query.clear();
    s.cursor = 0;
    command(&mut s, &app, &rt, "1");
    assert_eq!(s.chat().unwrap().id, 2);
    assert_eq!(s.text(), "  /theme light");
    assert!(s.notice.contains("未发送"));
    key(&mut s, &app, &rt, Key::Left, Mod::ALT);
    assert!(s.text().is_empty());
    key(&mut s, &app, &rt, Key::Right, Mod::ALT);
    let previous = s.theme.label();
    assert!(
        s.submit(&app, &rt)
            .unwrap_err()
            .to_string()
            .contains("未执行命令")
    );
    assert_eq!(s.theme.label(), previous);
    while !s.text().is_empty() {
        s.edit(Key::Backspace);
    }
    command(&mut s, &app, &rt, "/history");
    assert!(!s.recalled_draft() && s.task.is_none() && s.pending.is_none());
}

#[test]
fn changed_archives_and_recreated_workspaces_never_supply_queued_questions() {
    let (_root, app, rt, mut s, lib) = setup();
    let id = insert_archive(&app, &lib, "原记录", "原存档答案");
    open_copy(&mut s, &app, &rt);
    s.insert("1");
    // A valid replacement under the same ID still isn't the question on screen.
    lib.transaction(Some("one"), true, |tx| {
        tx.execute(
            "UPDATE chat_archives SET turns=json_set(turns,'$[0].question','替代问题') WHERE id=?1",
            [&id],
        )?;
        Ok(())
    })
    .unwrap();
    let err = s.submit(&app, &rt).unwrap_err();
    assert_eq!(err.code(), "library_integrity");
    s.failure(err);
    assert!(!s.body.contains("替代问题") && s.drafts[4].is_empty());
    open_copy(&mut s, &app, &rt);
    s.insert("1");
    lib.delete_chat_archive("one", &id, &id).unwrap();
    insert_archive(&app, &lib, "替代记录", "不应出现的答案");
    let err = s.submit(&app, &rt).unwrap_err();
    assert_eq!(err.code(), "chat_archive_not_found");
    s.failure(err);
    assert!(s.text().is_empty() && s.focus == Focus::Editor && s.body.contains("失效"));
    assert!(!s.body.contains("答案") && s.chat().unwrap().id == 1);
    open_copy(&mut s, &app, &rt);
    s.insert("1");
    app.library.delete_workspace("one", "one").unwrap();
    let replacement = app.library.create_workspace("one", None).unwrap();
    let err = s.submit(&app, &rt).unwrap_err();
    assert_eq!(err.code(), "workspace_changed");
    s.failure(err);
    assert!(s.ws.is_none() && s.body.is_empty() && s.query.is_empty());
    s.switch_workspace(replacement);
    assert!(s.drafts[4].is_empty() && s.chat().is_none() && !s.browsing_archives());
}

#[test]
fn a_full_book_never_evicts_a_chat_even_when_the_current_one_is_empty() {
    let (_root, app, rt, mut s, lib) = setup();
    insert_archive(&app, &lib, "跨端", "已保存");
    for n in 1..32 {
        s.insert(&format!("保留 {n}"));
        s.change_chat(None, true).unwrap();
    }
    open_copy(&mut s, &app, &rt);
    s.insert("1");
    assert!(s.submit(&app, &rt).unwrap_err().to_string().contains("32"));
    assert!(s.choosing_question() && s.chat().unwrap().id == 32 && s.drafts[4].is_empty());
    key(&mut s, &app, &rt, Key::Esc, Mod::NONE);
    key(&mut s, &app, &rt, Key::Right, Mod::ALT);
    assert_eq!(s.text(), "保留 1");
}
