use super::*;
use crate::terminal::{Event, Key, KeyEvent, Mod, view};
use ratatui::{Terminal, backend::TestBackend};

const ID: &str = "stats.descriptive";

struct Fixture {
    _dir: tempfile::TempDir,
    app: App,
    ws: Workspace,
    screen: Screen,
    rt: Runtime,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let app = App::isolated(dir.path()).unwrap();
        let ws = app.library.create_workspace("one", None).unwrap();
        let mut screen = Screen::new(Some(ws.clone()));
        screen.select(TOOLS, &app);
        screen.focus(Focus::Editor);
        let mut f = Self {
            _dir: dir,
            app,
            ws,
            screen,
            rt: Runtime::new().unwrap(),
        };
        f.draw();
        f
    }

    fn draw(&mut self) -> String {
        let mut term = Terminal::new(TestBackend::new(105, 30)).unwrap();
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

    fn event(&mut self, event: Event) -> Result<()> {
        assert!(!self.screen.event(event, &self.app, &self.rt)?);
        assert!(self.screen.task.is_none() && self.screen.catalog.pending.is_none());
        Ok(())
    }

    fn key(&mut self, key: Key) -> Result<()> {
        self.event(Event::Key(KeyEvent::new(key, Mod::NONE)))
    }

    fn command(&mut self, text: &str) -> Result<()> {
        assert!(self.screen.text().is_empty() && self.screen.focus == Focus::Editor);
        self.event(Event::Paste(text.into()))?;
        self.key(Key::Enter)
    }

    fn reject(&mut self, text: &str) -> String {
        let err = self.command(text).unwrap_err().to_string();
        assert!(self.screen.tool_review.is_none() && self.screen.focus == Focus::Editor);
        self.screen.drafts[TOOLS].clear();
        self.screen.cursor = 0;
        err
    }

    fn confirm(&mut self) -> Result<()> {
        assert!(self.screen.focus == Focus::Consent && self.screen.text().is_empty());
        for c in "YES".chars() {
            self.key(Key::Char(c))?;
        }
        self.key(Key::Enter)
    }

    fn state(&self) -> Value {
        tools::state(&self.app.library, "one", "rust", ID).unwrap()
    }

    fn history(&self) -> Vec<Value> {
        tools::history(&self.app.library, "one", Some(ID), 512).unwrap()["events"]
            .as_array()
            .unwrap()
            .clone()
    }

    fn change_elsewhere(&self, enabled: bool, preview_only: bool) {
        let old = self.state();
        tools::configure(
            &self.app.library,
            "one",
            "rust",
            ID,
            tools::Configuration {
                enabled,
                preview_only,
                expected_revision: field(&old, "revision").unwrap().into(),
            },
        )
        .unwrap();
    }
}

#[test]
fn states_and_history_preserve_independent_enable_and_preview_settings() {
    let mut f = Fixture::new();
    f.command("show rust stats.descriptive").unwrap();
    assert!(f.screen.body.contains("尚未添加"));
    assert!(
        f.reject("set rust stats.descriptive on")
            .contains("先用 +ID")
    );
    assert!(f.history().is_empty());
    f.command("+stats.descriptive").unwrap();
    assert!(f.draw().contains("已启用1项"));
    f.command("set rust stats.descriptive preview").unwrap();
    let prompt = f.draw();
    assert!(
        prompt.contains("确认工具设置")
            && prompt.contains("仅预检")
            && !prompt.contains("确认本机导入")
    );
    f.event(Event::Paste("YES".into())).unwrap();
    assert!(f.screen.text().is_empty() && f.key(Key::Enter).is_err());
    assert_eq!(f.state()["preview_only"], false);
    f.confirm().unwrap();
    assert_eq!(f.state()["preview_only"], true);
    assert!(f.screen.body.contains("已启用 · 仅预检") && f.screen.notice.contains("已保存"));
    f.command("check:rust/stats.descriptive").unwrap();
    assert!(f.screen.body.contains("data = [1, 3, 6, 7]") && f.screen.body.contains("仅预检"));
    let state = f.state();
    assert!(f.screen.body.contains(field(&state, "revision").unwrap()));
    f.command(r#"rust stats.descriptive {"data":[12345678,2]}"#)
        .unwrap();
    assert!(f.screen.body.contains("预检通过，未执行工具") && !f.screen.body.contains("12345678"));
    f.command("set rust stats.descriptive off").unwrap();
    f.confirm().unwrap();
    assert_eq!(f.state()["enabled"], false);
    assert_eq!(f.state()["preview_only"], true);
    let (installed, available) = f.screen.body.split_once("可用工具 · 尚未添加").unwrap();
    assert!(installed.contains("已停用 · 保留仅预检限制") && !available.contains(ID));
    f.command("show rust stats.descriptive").unwrap();
    assert!(f.screen.body.contains("已停用") && !f.screen.body.contains("预检通过"));
    for command in [
        "+stats.descriptive",
        "rust stats.descriptive",
        r#"stats.descriptive {"data":[1,3]}"#,
    ] {
        assert!(f.reject(command).contains("停用"));
    }
    f.command("set rust stats.descriptive on").unwrap();
    f.confirm().unwrap();
    assert_eq!(f.state()["preview_only"], true);
    f.command("set rust stats.descriptive normal").unwrap();
    assert!(f.screen.body.contains("解除仅预检限制"));
    f.confirm().unwrap();
    assert_eq!(f.state()["preview_only"], false);
    f.command("set rust stats.descriptive normal").unwrap();
    f.confirm().unwrap();
    assert!(f.screen.notice.contains("设置未变"));
    f.command("history rust stats.descriptive").unwrap();
    assert!(f.screen.body.contains("调整限制") && !f.screen.body.contains("12345678"));
    assert_eq!(f.history().len(), 5);
    assert!(!json!(f.history()).to_string().contains("12345678"));
}

#[test]
fn a_parked_draft_rejects_changes_and_even_a_round_trip_to_the_same_flags() {
    let mut f = Fixture::new();
    f.command("+stats.descriptive").unwrap();
    let old = f.state();
    let draft = r#"rust stats.descriptive {"data":[12,13]}"#;
    f.event(Event::Paste(draft.into())).unwrap();
    let other = f.app.library.create_workspace("two", None).unwrap();
    f.screen.switch_workspace(other);
    f.screen.select(TOOLS, &f.app);
    f.screen.focus(Focus::Editor);
    f.command("+stats.descriptive").unwrap();
    f.change_elsewhere(true, true);
    f.change_elsewhere(true, false);
    assert_ne!(old["revision"], f.state()["revision"]);
    f.screen.switch_workspace(f.ws.clone());
    f.screen.select(TOOLS, &f.app);
    f.screen.focus(Focus::Editor);
    assert_eq!(f.screen.text(), draft);
    let err = f.key(Key::Enter).unwrap_err();
    assert!(err.to_string().contains("已更改") && !f.screen.body.contains("预检通过"));
    assert_eq!(f.screen.text(), draft);
    f.screen.drafts[TOOLS].clear();
    f.screen.cursor = 0;
    assert!(f.reject("rust stats.descriptive").contains("已更改"));
    assert!(
        f.reject("set rust stats.descriptive preview")
            .contains("已更改")
    );
    f.command("show rust stats.descriptive").unwrap();
    f.command(draft).unwrap();
    assert!(
        f.screen.body.contains("预检通过")
            && f.screen
                .body
                .contains(field(&f.state(), "revision").unwrap())
    );
}

#[test]
fn cancel_stale_consent_and_workspace_recreation_never_commit_a_native_change() {
    let mut f = Fixture::new();
    f.command("+stats.descriptive").unwrap();
    f.command("set rust stats.descriptive off").unwrap();
    f.key(Key::Esc).unwrap();
    assert!(f.screen.tool_review.is_none() && f.history().len() == 1);
    f.screen.focus(Focus::Editor);
    f.key(Key::Enter).unwrap();
    f.change_elsewhere(true, true);
    let before = f.state();
    let error = f.confirm().unwrap_err();
    assert!(error.to_string().contains("已更改"));
    assert!(f.screen.tool_review.is_none() && f.screen.focus == Focus::Editor);
    assert_eq!(f.state(), before);
    assert_eq!(f.history().len(), 2);
    assert!(f.key(Key::Enter).is_err() && f.screen.tool_review.is_none());
    f.screen.drafts[TOOLS].clear();
    f.screen.cursor = 0;
    f.command("list rust").unwrap();
    f.command("set rust stats.descriptive off").unwrap();
    f.app.library.delete_workspace("one", "one").unwrap();
    f.app.library.create_workspace("one", None).unwrap();
    tools::enable(&f.app.library, "one", &[ID.to_owned()]).unwrap();
    let err = f.confirm().unwrap_err();
    assert_eq!(err.code(), "workspace_changed");
    f.screen.failure(err);
    assert!(f.screen.tool_review.is_none() && f.screen.ws.is_none());
    assert_eq!(f.state()["enabled"], true);
    assert_eq!(f.history().len(), 1);
}

#[test]
fn a_partial_catalog_refresh_cannot_rebind_an_unseen_settings_change() {
    let mut f = Fixture::new();
    f.command("+stats.descriptive").unwrap();
    f.change_elsewhere(true, true);
    // Break only the external section of this disposable database.
    f.app
        .library
        .transaction(Some("one"), true, |db| {
            db.execute_batch("CREATE TABLE external_tools(enabled INTEGER)")?;
            Ok(())
        })
        .unwrap();
    f.reject("list all");
    assert!(f.reject("rust stats.descriptive").contains("已更改"));
    f.command("list rust").unwrap();
    f.command("rust stats.descriptive").unwrap();
    assert!(f.screen.body.contains("仅预检"));
}

#[test]
fn native_commands_do_not_accept_script_controls_raw_policies_or_unsafe_numbers() {
    let mut f = Fixture::new();
    f.command("+stats.descriptive").unwrap();
    for bad in [
        "set python chart on",
        "set rust stats.descriptive off YES",
        "set rust stats.descriptive test",
        "history python chart",
        "history rust bad id",
        r#"show rust stats.descriptive {"data":[1,2]}"#,
        r#"rust stats.descriptive {"data":[1],"expected_revision":"injected"}"#,
        r#"rust stats.descriptive {"data":[1],"dry_run":false}"#,
        r#"rust stats.descriptive {"data":[1],"script":"bad"}"#,
        r#"rust stats.descriptive {"data":[1],"approval":"bad"}"#,
        r#"rust stats.descriptive {"data":[9.007199254740993e15]}"#,
    ] {
        f.reject(bad);
    }
    assert_eq!(f.history().len(), 1);
    assert_eq!(f.state()["preview_only"], false);
}
