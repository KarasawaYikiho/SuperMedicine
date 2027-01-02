use super::*;
use crate::terminal::{Event, Key, KeyEvent, Mod, Runtime, view};
use ratatui::{Terminal, backend::TestBackend};

fn draw(screen: &mut Screen, width: u16) -> String {
    let mut t = Terminal::new(TestBackend::new(width, 24)).unwrap();
    t.draw(|frame| view::render(frame, screen)).unwrap();
    t.backend()
        .buffer()
        .content
        .iter()
        .map(|c| c.symbol())
        .collect()
}
fn submit(screen: &mut Screen, app: &App, rt: &Runtime, value: &str) -> Result<()> {
    screen.insert(value);
    screen.submit(app, rt)
}

#[test]
fn unavailable_storage_does_not_prompt_for_a_secret_or_block_keyless_models() {
    let root = tempfile::tempdir().unwrap();
    let app = App::isolated(root.path()).unwrap();
    let mut form = Form::start(&app, "sample", true).unwrap();
    form.can_save_key = false;
    for value in ["model", "openai", "http://127.0.0.1:9999/v1"] {
        form.input = value.into();
        form.advance().unwrap();
    }
    assert!(form.describe().contains("SM_MODEL_KEY_FILE"));
    form.input = "set".into();
    assert!(form.advance().is_err());
    assert!(form.step == Step::KeyAction && form.edit.api_key.is_none());
    form.input.clear();
    form.advance().unwrap();
    assert!(form.step == Step::Confirm && form.edit.api_key.is_none());
}

#[test]
fn switch_previews_the_destination_and_rejects_an_updated_revision() {
    let root = tempfile::tempdir().unwrap();
    let app = App::isolated(root.path()).unwrap();
    let rt = Runtime::new().unwrap();
    let mut screen = Screen::new(None);
    let add = |id: &str, model: &str, url: &str| {
        app.research
            .save_provider(ProviderEdit {
                provider: id.into(),
                model: model.into(),
                base_url: url.into(),
                api_format: "openai".into(),
                ..Default::default()
            })
            .unwrap();
    };
    add("remote", "old-model", "https://example.invalid/v1");
    add("local", "local-model", "http://127.0.0.1:9011/v1");
    screen.select(7, &app);
    screen.focus(Focus::Editor);
    submit(&mut screen, &app, &rt, "REMOTE").unwrap();
    assert!(screen.focus == Focus::Consent && screen.body.contains("远程模型"));
    assert!(
        screen.body.contains("old-model") && screen.body.contains("https://example.invalid/v1")
    );
    assert_eq!(app.research.status().provider, "local");
    draw(&mut screen, 80);
    for ch in "锚误贴".chars() {
        screen
            .event(
                Event::Key(KeyEvent::new(Key::Char(ch), Mod::NONE)),
                &app,
                &rt,
            )
            .unwrap();
        let frame = draw(&mut screen, 80);
        assert!(frame.contains('*') && !frame.contains('锚'));
    }
    screen
        .event(Event::Key(KeyEvent::new(Key::Esc, Mod::NONE)), &app, &rt)
        .unwrap();
    assert!(screen.provider.is_none() && screen.query.is_empty());
    assert_eq!(app.research.status().provider, "local");
    screen.focus(Focus::Editor);
    submit(&mut screen, &app, &rt, "remote").unwrap();
    add("remote", "replacement", "https://other.invalid/v1");
    app.research.select_provider("local").unwrap();
    assert!(matches!(
        submit(&mut screen, &app, &rt, "YES"),
        Err(Error::Research(ResearchError::ModelChanged))
    ));
    assert_eq!(app.research.status().provider, "local");
    assert!(screen.provider.is_none() && screen.query.is_empty());
    submit(&mut screen, &app, &rt, "remote").unwrap();
    assert!(
        screen.body.contains("replacement") && screen.body.contains("https://other.invalid/v1")
    );
    submit(&mut screen, &app, &rt, "YES").unwrap();
    assert_eq!(app.research.status().provider, "remote");
    assert!(!app.library.logs().unwrap().contains("锚误贴"));
}

#[test]
fn native_ollama_canonicalizes_loopback_and_skips_the_secret_prompt() {
    let root = tempfile::tempdir().unwrap();
    let app = App::isolated(root.path()).unwrap();
    let rt = Runtime::new().unwrap();
    let mut screen = Screen::new(None);
    screen.select(7, &app);
    screen.focus(Focus::Editor);
    for value in ["+native", "sample:latest", "Ollama"] {
        submit(&mut screen, &app, &rt, value).unwrap();
    }
    assert!(submit(&mut screen, &app, &rt, "https://example.invalid").is_err());
    assert!(screen.focus == Focus::Editor);
    for _ in 0..screen.text().chars().count() {
        screen.edit(Key::Backspace);
    }
    assert!(screen.text().is_empty());
    submit(
        &mut screen,
        &app,
        &rt,
        "http://localhost:11434/proxy/api/chat",
    )
    .unwrap();
    assert!(screen.focus == Focus::Consent);
    assert!(screen.body.contains("Ollama") && screen.body.contains("127.0.0.1:11434/proxy"));
    assert!(app.research.providers().unwrap().is_empty());
    submit(&mut screen, &app, &rt, "YES").unwrap();
    let p = &app.research.providers().unwrap()[0];
    assert_eq!(p.api_format, "ollama");
    assert_eq!(p.base_url, "http://127.0.0.1:11434/proxy");
    assert!(p.selected && !p.remote && !p.has_api_key);
}

#[test]
fn switching_to_ollama_must_not_copy_or_silently_erase_a_saved_key() {
    let root = tempfile::tempdir().unwrap();
    let app = App::isolated(root.path()).unwrap();
    let rt = Runtime::new().unwrap();
    let mut screen = Screen::new(None);
    screen.select(7, &app);
    screen.focus(Focus::Editor);
    for value in [
        "+sample",
        "local",
        "openai",
        "http://127.0.0.1:11434/v1",
        "set",
        "sample-credential",
        "YES",
        "edit sample",
        "",
        "ollama",
        "http://localhost:11434",
    ] {
        submit(&mut screen, &app, &rt, value).unwrap();
    }
    assert!(submit(&mut screen, &app, &rt, "").is_err());
    screen.insert("set");
    assert!(screen.text().is_empty() && !screen.masked_input());
    submit(&mut screen, &app, &rt, "clear").unwrap();
    assert!(screen.focus == Focus::Consent);
    assert!(app.research.providers().unwrap()[0].has_api_key);
    assert!(!draw(&mut screen, 90).contains("sample-credential"));
    submit(&mut screen, &app, &rt, "YES").unwrap();
    let p = &app.research.providers().unwrap()[0];
    assert_eq!(p.api_format, "ollama");
    assert!(!p.has_api_key && p.selected);
}

#[test]
fn provider_form_masks_paste_and_only_saves_after_manual_confirmation() {
    let root = tempfile::tempdir().unwrap();
    let app = App::isolated(root.path()).unwrap();
    let rt = Runtime::new().unwrap();
    let mut screen = Screen::new(None);
    screen.select(7, &app);
    screen.focus(Focus::Editor);
    let secret = concat!("sk-", "test-private-00000001");
    draw(&mut screen, 80);
    screen
        .event(Event::Paste(secret.into()), &app, &rt)
        .unwrap();
    assert!(screen.text().is_empty());
    for value in [
        "+sample",
        "model-1",
        "responses",
        "https://example.invalid/v1",
        "set",
    ] {
        submit(&mut screen, &app, &rt, value).unwrap();
    }
    screen
        .event(Event::Paste("invalid\nkey".into()), &app, &rt)
        .unwrap();
    assert!(screen.text().is_empty());
    screen
        .event(Event::Paste(secret.into()), &app, &rt)
        .unwrap();
    assert!(screen.masked_input());
    for width in [38, 100] {
        let frame = draw(&mut screen, width);
        assert!(frame.contains("*********") && !frame.contains(secret));
        assert!(!screen.body.contains(secret) && !screen.notice.contains(secret));
        assert!(screen.drafts.iter().all(String::is_empty));
    }
    for key in [Key::Char('t'), Key::Char('k')] {
        screen
            .event(Event::Key(KeyEvent::new(key, Mod::CONTROL)), &app, &rt)
            .unwrap();
        assert!(screen.masked_input());
    }
    screen.submit(&app, &rt).unwrap();
    assert!(screen.focus == Focus::Consent && !screen.masked_input());
    assert!(!draw(&mut screen, 100).contains(secret));
    screen.event(Event::Paste("YES".into()), &app, &rt).unwrap();
    assert!(screen.submit(&app, &rt).is_err() && app.research.providers().unwrap().is_empty());
    submit(&mut screen, &app, &rt, "YES").unwrap();
    assert!(
        screen.provider.is_none()
            && screen.text().is_empty()
            && !draw(&mut screen, 100).contains(secret)
    );
    let info = &app.research.providers().unwrap()[0];
    assert!(info.has_api_key && info.selected && info.remote);
    assert_eq!(info.api_format, "responses");
    for value in ["edit sample", "model-2", "", "", "", "YES"] {
        submit(&mut screen, &app, &rt, value).unwrap();
    }
    let info = &app.research.providers().unwrap()[0];
    assert_eq!(info.model, "model-2");
    assert!(info.has_api_key);
    for value in ["edit sample", "", "", "https://other.invalid/v1", ""] {
        submit(&mut screen, &app, &rt, value).unwrap();
    }
    assert!(matches!(
        submit(&mut screen, &app, &rt, "YES"),
        Err(Error::Research(crate::research::ResearchError::KeyChange))
    ));
    assert_eq!(app.research.status().base_url, "https://example.invalid/v1");
    for value in ["edit sample", "", "", "", "clear", "YES"] {
        submit(&mut screen, &app, &rt, value).unwrap();
    }
    assert!(!app.research.providers().unwrap()[0].has_api_key);
    assert!(!app.library.logs().unwrap().contains(secret));
}

#[test]
fn provider_cancel_and_stale_forms_do_not_disclose_or_overwrite_credentials() {
    let root = tempfile::tempdir().unwrap();
    let app = App::isolated(root.path()).unwrap();
    let rt = Runtime::new().unwrap();
    let mut screen = Screen::new(None);
    screen.select(7, &app);
    screen.focus(Focus::Editor);
    draw(&mut screen, 80);
    for value in [
        "+sample",
        "model",
        "",
        "http://127.0.0.1:11434/v1",
        "set",
        "never-visible",
    ] {
        submit(&mut screen, &app, &rt, value).unwrap();
    }
    screen
        .event(Event::Key(KeyEvent::new(Key::Esc, Mod::NONE)), &app, &rt)
        .unwrap();
    assert!(screen.provider.is_none() && screen.text().is_empty());
    assert!(!draw(&mut screen, 80).contains("never-visible"));
    assert!(app.research.providers().unwrap().is_empty());
    screen.focus(Focus::Editor);
    for command in ["+sample", "edit sample"] {
        for value in [command, "stale", "", "http://127.0.0.1:11434/v1", ""] {
            submit(&mut screen, &app, &rt, value).unwrap();
        }
        app.research
            .save_provider(ProviderEdit {
                provider: "sample".into(),
                model: "current".into(),
                base_url: "http://127.0.0.1:11434/v1".into(),
                api_format: "openai".into(),
                ..Default::default()
            })
            .unwrap();
        assert!(matches!(
            submit(&mut screen, &app, &rt, "YES"),
            Err(Error::Research(
                crate::research::ResearchError::ModelChanged
            ))
        ));
        assert_eq!(app.research.status().model, "current");
        assert!(screen.provider.is_none());
    }
}
