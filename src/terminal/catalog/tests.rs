use super::*;
use crate::terminal::{Focus, TOOLS};
use std::{
    fs,
    time::{Duration, Instant},
};

#[test]
fn filtered_tool_preflight_is_workspace_bound_and_emits_no_execution_receipt() {
    let root = tempfile::tempdir().unwrap();
    let app = App::isolated(root.path()).unwrap();
    let rt = Runtime::new().unwrap();
    let ws = app.library.create_workspace("one", None).unwrap();
    for (language, id, ext) in [("python", "diagram", "py"), ("r", "plot", "R")] {
        let source = root.path().join(id);
        fs::create_dir(&source).unwrap();
        fs::write(source.join("tool.yaml"),format!("id: {id}\nname: {id}\nlanguage: {language}\ndescription: A local chart\nentrypoint: chart.{ext}\nversion: '1.0'\ndependencies: []\ninputs:\n  - name: width\n    type: integer\n    required: true\noutputs: []\n")).unwrap();
        fs::write(source.join(format!("chart.{ext}")), "# private script body").unwrap();
        let meta = external::inspect(&source).unwrap();
        external::import(
            &app.library,
            "one",
            &source,
            meta["digest"].as_str().unwrap(),
        )
        .unwrap();
    }
    let mut screen = Screen::new(Some(ws.clone()));
    screen.select(TOOLS, &app);
    screen.focus(Focus::Editor);
    assert!(screen.body.contains("python diagram") && screen.body.contains("r plot"));
    for (lang, id, excluded) in [
        ("python", "diagram", "r plot"),
        ("r", "plot", "python diagram"),
    ] {
        screen.insert(&if lang == "python" {
            lang.to_owned()
        } else {
            format!("list {lang}")
        });
        screen.submit(&app, &rt).unwrap();
        assert!(
            screen.body.contains(id)
                && !screen.body.contains(excluded)
                && !screen.body.contains("stats.descriptive")
        );
        screen.insert(&format!("show {id}"));
        screen.submit(&app, &rt).unwrap();
        assert!(
            screen.body.contains("width")
                && screen.body.contains("必填")
                && !screen.body.contains("private script body")
        );
        let raw = format!(r#"check:{lang}/{id} {{"parameters":{{"width":12}}}}"#);
        screen.insert(&raw);
        screen.submit(&app, &rt).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while screen.task.is_some() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
            screen.poll(&app);
        }
        assert!(screen.body.contains("未执行脚本") && !screen.body.contains("approval"));
        assert!(!screen.body.contains("private script body") && !screen.body.contains("width"));
        assert!(screen.text().is_empty());
    }
    let events = app
        .library
        .transaction(Some("one"), false, |tx| {
            Ok(tx.query_row(
                "SELECT count(*) FROM external_tool_events WHERE event='prepared'",
                [],
                |r| r.get::<_, usize>(0),
            )?)
        })
        .unwrap();
    assert_eq!(events, 2);
    for command in [
        r#"python diagram {"approval":"x"}"#,
        r#"r plot {"dry_run":false}"#,
        "list unknown",
        "add:python/diagram",
        "check:cpp/id",
    ] {
        assert!(screen.submit_tool(&app, &rt, command).is_err());
        assert!(screen.task.is_none());
    }
    screen.submit_tool(&app, &rt, "list rust").unwrap();
    assert!(screen.body.contains("stats.descriptive") && !screen.body.contains("r plot"));
    screen.submit_tool(&app, &rt, "+stats.descriptive").unwrap();
    screen.submit_tool(&app, &rt, "init").unwrap();
    assert!(screen.body.contains("已启用 1 项"));
    screen
        .submit_tool(&app, &rt, "check:rust/stats.descriptive")
        .unwrap();
    assert!(screen.body.contains("未执行工具"));
    screen
        .submit_tool(&app, &rt, r#"rust stats.descriptive {"data":[1,3,5]}"#)
        .unwrap();
    assert!(screen.body.contains("未执行工具"));
    assert!(
        screen
            .submit_tool(
                &app,
                &rt,
                r#"rust stats.descriptive {"data":[9.007199254740993e15]}"#
            )
            .is_err()
    );
    app.library.delete_workspace("one", "one").unwrap();
    app.library.create_workspace("one", None).unwrap();
    assert!(screen.submit_tool(&app, &rt, "list all").is_err());
    assert!(screen.submit_tool(&app, &rt, "python diagram").is_err());
    assert!(screen.task.is_none());
}

#[test]
fn local_inspection_needs_typed_consent_and_pins_the_exact_snapshot_and_workspace() {
    use crate::terminal::{Event, Key, KeyEvent, Mod, view};
    use ratatui::{Terminal, backend::TestBackend};
    let root = tempfile::tempdir().unwrap();
    let app = App::isolated(root.path()).unwrap();
    let rt = Runtime::new().unwrap();
    let ws = app.library.create_workspace("one", None).unwrap();
    let other = app.library.create_workspace("two", None).unwrap();
    let source = root.path().join("local chart");
    fs::create_dir(&source).unwrap();
    fs::write(source.join("tool.yaml"), "id: chart\nname: Chart\nlanguage: python\ndescription: Local\nentrypoint: runner.py\nversion: '1.0'\ndependencies: [sample-package]\ninputs: []\noutputs: []\n").unwrap();
    let script = source.join("runner.py");
    fs::write(&script, "raise Exception('do not run')").unwrap();
    let command = format!("inspect \"{}\"", source.display());
    let mut screen = Screen::new(Some(ws.clone()));
    screen.select(TOOLS, &app);
    let mut term = Terminal::new(TestBackend::new(115, 35)).unwrap();
    term.draw(|f| view::render(f, &mut screen)).unwrap();
    let key = |code| Event::Key(KeyEvent::new(code, Mod::NONE));
    let review = |s: &mut Screen| {
        s.focus(Focus::Editor);
        if s.text().is_empty() {
            s.event(Event::Paste(command.clone()), &app, &rt).unwrap();
        }
        s.event(key(Key::Enter), &app, &rt).unwrap();
        assert!(s.focus == Focus::Consent && s.text().is_empty());
        assert!(s.body.contains("sample-package") && s.body.contains("python chart"));
        assert!(
            s.body.contains(
                external::inspect(&source).unwrap()["digest"]
                    .as_str()
                    .unwrap()
            )
        );
        assert!(!s.body.contains("do not run") && s.task.is_none());
    };
    let consent = |s: &mut Screen| {
        for c in "YES".chars() {
            s.event(key(Key::Char(c)), &app, &rt).unwrap();
        }
        s.event(key(Key::Enter), &app, &rt)
    };
    let empty = |ws| {
        assert_eq!(
            external::list(&app.library, ws).unwrap()["tools"],
            json!([])
        )
    };
    review(&mut screen);
    term.draw(|f| view::render(f, &mut screen)).unwrap();
    screen.event(Event::Paste("YES".into()), &app, &rt).unwrap();
    assert!(screen.text().is_empty() && screen.event(key(Key::Enter), &app, &rt).is_err());
    screen.event(key(Key::Esc), &app, &rt).unwrap();
    assert!(screen.tool_review.is_none());
    empty("one");
    review(&mut screen);
    fs::write(&script, "# changed").unwrap();
    assert!(consent(&mut screen).is_err());
    assert!(screen.tool_review.is_none());
    empty("one");
    review(&mut screen);
    screen.switch_workspace(other);
    assert!(screen.tool_review.is_none() && screen.text().is_empty());
    empty("two");
    screen.switch_workspace(ws);
    review(&mut screen);
    app.library.delete_workspace("one", "one").unwrap();
    let fresh = app.library.create_workspace("one", None).unwrap();
    assert!(consent(&mut screen).is_err());
    empty("one");
    screen.switch_workspace(fresh);
    review(&mut screen);
    consent(&mut screen).unwrap();
    assert!(screen.text().is_empty() && screen.tool_review.is_none() && screen.task.is_none());
    assert!(screen.body.contains("python chart") && screen.notice.contains("未执行脚本"));
    let shown = external::show(&app.library, "one", "python", "chart").unwrap();
    assert_eq!(
        shown["digest"],
        external::inspect(&source).unwrap()["digest"]
    );
    empty("two");
    let events = app
        .library
        .transaction(Some("one"), false, |tx| {
            Ok(tx.query_row(
                "SELECT group_concat(event) FROM external_tool_events",
                [],
                |r| r.get::<_, String>(0),
            )?)
        })
        .unwrap();
    assert_eq!(events, "imported");
}
