#[path = "../../shared/config_sources.rs"]
mod presentation;

use serde_json::Value;

pub(super) fn append(lines: &mut Vec<String>, config: &Value, expanded: bool) {
    let Some(report) = presentation::report(config) else {
        return;
    };
    lines.push(report.current.to_owned());
    let action = if expanded { "收起" } else { "展开" };
    lines.push(format!("\nF2 {action}{}    Enter 重新检查", report.title));
    if expanded {
        for (heading, rows) in report.groups {
            lines.push(format!("\n{heading}"));
            for (label, source) in rows {
                lines.push(format!("{label}    {source}"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{App, DIAGNOSTICS, Event, Focus, Key, KeyEvent, Mod, Runtime, Screen, view};
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn sources_only_expand_in_diagnostics_and_fit_the_smallest_supported_view() {
        let root = tempfile::tempdir().unwrap();
        let app = App::isolated(root.path()).unwrap();
        let runtime = Runtime::new().unwrap();
        let mut state = Screen::new(None);
        let mut term = Terminal::new(TestBackend::new(38, 12)).unwrap();
        let mut draw = |screen: &mut Screen| {
            term.draw(|frame| view::render(frame, screen)).unwrap();
        };
        let key = |screen: &mut Screen, k| {
            screen
                .event(Event::Key(KeyEvent::new(k, Mod::NONE)), &app, &runtime)
                .unwrap();
        };
        state.select(DIAGNOSTICS, &app);
        draw(&mut state);
        assert!(state.body.contains("F2 展开配置来源") && !state.body.contains("检索条数"));
        assert!(state.body.contains("尚未选择模型服务"));
        key(&mut state, Key::F(2));
        draw(&mut state);
        assert!(state.body.contains("F2 收起配置来源"));
        assert!(state.body.contains("检索条数    程序默认"));
        assert!(state.max_scroll > 0);
        key(&mut state, Key::End);
        assert_eq!(state.scroll, state.max_scroll);
        key(&mut state, Key::Enter);
        assert!(state.body.contains("密钥来源"));
        key(&mut state, Key::F(2));
        assert_eq!(state.scroll, 0);
        assert!(!state.body.contains("密钥来源"));
        state.focus(Focus::Palette);
        key(&mut state, Key::F(2));
        assert!(!state.diagnostic_details);
        key(&mut state, Key::Esc);
        key(&mut state, Key::F(2));
        assert!(state.diagnostic_details);
        key(&mut state, Key::Esc);
        assert!(!state.diagnostic_details);
        key(&mut state, Key::F(2));
        state.select(0, &app);
        state.select(DIAGNOSTICS, &app);
        assert!(!state.body.contains("密钥来源") && state.task.is_none());
    }
}
