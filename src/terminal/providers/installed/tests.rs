use super::*;
use crate::terminal::{Event, KeyEvent, Mod, view};
use axum::{Json, Router, routing::get};
use ratatui::{Terminal, backend::TestBackend};
use serde_json::{Value, json};
use std::{
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
use tokio::sync::Notify;

struct Fixture {
    app: App,
    screen: Screen,
    rt: Runtime,
    calls: mpsc::Receiver<()>,
    release: Arc<Notify>,
    _dir: tempfile::TempDir,
}

fn edit(name: &str, model: &str, url: &str) -> ProviderEdit {
    ProviderEdit {
        provider: name.into(),
        model: model.into(),
        api_format: "ollama".into(),
        base_url: url.into(),
        ..Default::default()
    }
}

impl Fixture {
    fn new(rows: Value) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let app = App::isolated(dir.path()).unwrap();
        let rt = Runtime::new().unwrap();
        let (tx, calls) = mpsc::channel();
        let release = Arc::new(Notify::new());
        let held = release.clone();
        let server = Router::new().route(
            "/prefix/api/tags",
            get(move || {
                let rows = rows.clone();
                let held = held.clone();
                tx.send(()).unwrap();
                async move {
                    held.notified().await;
                    Json(json!({"models": rows}))
                }
            }),
        );
        let listener = rt
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
            .unwrap();
        let url = format!("http://{}/prefix", listener.local_addr().unwrap());
        rt.spawn(async move { axum::serve(listener, server).await.unwrap() });
        app.research
            .save_provider(edit("desk", "a:1", &url))
            .unwrap();
        let mut other = edit("other", "untouched", &url);
        other.api_format = "openai".into();
        app.research.save_provider(other).unwrap();
        let mut screen = Screen::new(None);
        screen.select(7, &app);
        screen.focus(Focus::Editor);
        let mut f = Self {
            app,
            rt,
            screen,
            calls,
            release,
            _dir: dir,
        };
        f.draw(80, 24);
        f
    }

    fn draw(&mut self, width: u16, height: u16) -> String {
        let mut t = Terminal::new(TestBackend::new(width, height)).unwrap();
        t.draw(|frame| view::render(frame, &mut self.screen))
            .unwrap();
        t.backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>()
            .replace(' ', "")
    }

    fn key(&mut self, code: Key) {
        self.screen
            .event(
                Event::Key(KeyEvent::new(code, Mod::NONE)),
                &self.app,
                &self.rt,
            )
            .unwrap();
    }

    fn enter(&mut self, text: &str) {
        self.screen.insert(text);
        self.key(Key::Enter);
    }

    fn ask(&mut self) {
        self.key(Key::F(3));
        self.calls.recv_timeout(Duration::from_secs(3)).unwrap();
        assert!(self.screen.loading_models());
    }

    fn finish(&mut self) {
        self.release.notify_one();
        let deadline = Instant::now() + Duration::from_secs(4);
        while self.screen.loading_models() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
            self.screen.poll(&self.app);
        }
    }
}

#[test]
fn installed_models_are_requested_only_on_f3_and_selection_requires_typed_consent() {
    let mut f = Fixture::new(
        json!([{"name":"b:2","size":1073741824}, {"name":"a:1"}, {"name":"hidden:cloud"}]),
    );
    f.enter("edit desk");
    f.screen.insert("临时模型");
    f.key(Key::Left);
    let caret = f.screen.cursor;
    assert!(f.draw(90, 24).contains("F3已安装模型"));
    assert!(f.calls.try_recv().is_err());
    f.ask();
    f.key(Key::F(3));
    f.key(Key::Enter);
    f.screen
        .event(Event::Paste("noise".into()), &f.app, &f.rt)
        .unwrap();
    assert!(f.screen.loading_models() && f.screen.text() == "临时模型");
    f.finish();
    let narrow = f.draw(38, 12);
    assert!(narrow.contains("1/2") && narrow.contains("›a:1") && !narrow.contains("hidden"));
    f.key(Key::Down);
    assert!(f.draw(100, 24).contains("›b:2·1.0GiB"));
    f.key(Key::Enter);
    assert!(f.screen.focus == Focus::Consent && f.screen.body.contains("b:2"));
    f.screen
        .event(Event::Paste("YES".into()), &f.app, &f.rt)
        .unwrap();
    assert!(f.screen.query.is_empty() && f.screen.submit(&f.app, &f.rt).is_err());
    f.key(Key::Esc);
    assert_eq!((f.screen.text(), f.screen.cursor), ("临时模型", caret));
    assert_eq!(f.app.research.status().provider, "other");
    assert_eq!(f.app.research.ollama_provider("desk").unwrap().model, "a:1");
    assert!(f.calls.try_recv().is_err());
    f.ask();
    f.finish();
    f.key(Key::End);
    f.key(Key::Enter);
    f.enter("YES");
    let status = f.app.research.status();
    assert_eq!(
        (status.provider.as_str(), status.model.as_str()),
        ("desk", "b:2")
    );
    assert!(status.base_url.ends_with("/prefix") && f.screen.provider.is_none());
    assert!(f.calls.try_recv().is_err());
}

#[test]
fn cancelled_pending_and_empty_inventories_return_to_the_unmodified_editor() {
    let mut f = Fixture::new(json!([]));
    f.enter("edit other");
    f.key(Key::F(3));
    assert!(!f.screen.picking_model());
    f.key(Key::Esc);
    f.screen.focus(Focus::Editor);
    f.enter("+unsaved");
    f.key(Key::F(3));
    assert!(!f.screen.picking_model());
    f.key(Key::Esc);
    f.screen.focus(Focus::Editor);
    f.enter("edit desk");
    f.screen.insert("pending");
    f.ask();
    f.key(Key::Esc);
    assert!(!f.screen.picking_model() && f.screen.text() == "pending");
    f.ask();
    f.release.notify_waiters();
    f.finish();
    assert!(f.screen.notice.contains("没有可选") && f.screen.text() == "pending");
    assert_eq!(f.app.research.status().provider, "other");
}

#[test]
fn a_concurrent_edit_after_preview_cannot_be_overwritten() {
    let mut f = Fixture::new(json!([{"name":"new:1"}]));
    f.enter("edit desk");
    f.screen.insert("keep");
    f.ask();
    f.finish();
    f.key(Key::Enter);
    f.app
        .research
        .save_provider(edit("desk", "concurrent", "http://127.0.0.1:4242"))
        .unwrap();
    f.screen.insert("YES");
    assert!(matches!(
        f.screen.submit(&f.app, &f.rt),
        Err(Error::Research(ResearchError::ModelChanged))
    ));
    assert_eq!(f.screen.text(), "keep");
    assert_eq!(f.app.research.status().model, "concurrent");
    assert!(f.calls.try_recv().is_err());
}

#[test]
fn default_setup_is_create_only_and_never_discovers_models_implicitly() {
    for conflict in [false, true] {
        let mut f = Fixture::new(json!([]));
        f.enter("ollama fresh");
        let form = f.screen.provider.as_mut().unwrap();
        assert!(
            form.can_browse() && form.revision.is_none() && form.edit.base_url == OLLAMA_DEFAULT
        );
        assert!(form.picker.is_none());
        // Supply an already filtered result instead of touching the real default port.
        form.picker = Some(Picker {
            request: None,
            items: vec![OllamaModel {
                name: "local:1".into(),
                size: None,
            }],
            selected: 0,
            caret: 0,
        });
        f.key(Key::Enter);
        assert!(f.screen.focus == Focus::Consent && f.screen.body.contains(OLLAMA_DEFAULT));
        assert!(f.app.research.ollama_provider("fresh").is_err());
        if conflict {
            f.app
                .research
                .save_provider(edit("fresh", "other", "http://127.0.0.1:4242"))
                .unwrap();
        }
        f.screen.insert("YES");
        let result = f.screen.submit(&f.app, &f.rt);
        let stored = f.app.research.ollama_provider("fresh").unwrap();
        if conflict {
            assert!(matches!(
                result,
                Err(Error::Research(ResearchError::ModelChanged))
            ));
            assert_eq!(stored.model, "other");
        } else {
            result.unwrap();
            assert_eq!(stored.model, "local:1");
            assert_eq!(stored.base_url, OLLAMA_DEFAULT);
            assert!(stored.selected && !stored.has_api_key);
        }
    }
}

#[test]
fn removed_or_changed_target_cannot_reach_the_confirmation_screen() {
    let mut f = Fixture::new(json!([{"name":"new:1"}]));
    f.enter("edit desk");
    f.screen.insert("edited draft");
    f.ask();
    f.finish();
    f.app.research.delete_provider("desk").unwrap();
    let enter = Event::Key(KeyEvent::new(Key::Enter, Mod::NONE));
    assert!(matches!(
        f.screen.event(enter, &f.app, &f.rt),
        Err(Error::Research(ResearchError::ModelChanged))
    ));
    assert!(f.screen.focus == Focus::Editor && !f.screen.picking_model());
    assert_eq!(f.screen.text(), "edited draft");
    assert_eq!(f.app.research.status().provider, "other");
    assert!(f.calls.try_recv().is_err());
}
