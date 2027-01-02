//! The journal is shared across workspaces. A session filter also selects the
//! destination of a manual message. Commands themselves are never recorded.
use super::{Error, Library, Result};
use crate::journal::logs::{Filter, Origin};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Viewer {
    filter: Filter,
    next: Option<Instant>,
    help: bool,
}

impl Viewer {
    pub(super) fn due(&self) -> bool {
        self.next.is_some_and(|when| Instant::now() >= when)
    }

    pub(super) fn render(&mut self, lib: &Library) -> Result<String> {
        let live = self.next.is_some();
        if live {
            self.next = Some(Instant::now() + Duration::from_secs(1));
        }
        let mut lines = vec![format!(
            "{}  ·  会话 {}  ·  级别 {}  ·  来源 {}  ·  事件 {}",
            if live {
                "跟随中 /stop"
            } else {
                "最近 60 条 /follow"
            },
            self.filter.session_id.as_deref().unwrap_or("全部"),
            self.filter.level.as_deref().unwrap_or("全部"),
            self.filter.source.as_deref().unwrap_or("全部"),
            self.filter.event.as_deref().unwrap_or("全部"),
        )];
        if self.help {
            lines.push(concat!(
                "/session ID 选择会话，/level WARN 指定级别，/source cli 指定来源，/event 名称 指定事件。\n",
                "不带参数可清除单个筛选，/all 清除全部。/follow 每秒刷新，/stop 暂停。\n",
                "直接输入消息写入 INFO，或 /write WARN 消息。写入选中会话，未选择时写入本次启动会话。"
            ).into());
        }
        let entries = lib.read_logs(&self.filter, None, 60)?.entries;
        if entries.is_empty() {
            lines.push("暂无匹配的日志。".into())
        }
        lines.extend(entries.iter().rev().map(|item| item.display()));
        Ok(lines.join("\n\n"))
    }

    pub(super) fn submit(&mut self, lib: &Library, value: &str) -> Result<bool> {
        let (cmd, args) = value.split_once(char::is_whitespace).unwrap_or((value, ""));
        let arg = (!args.trim().is_empty()).then(|| args.trim().to_owned());
        let mut filter = self.filter.clone();
        match cmd {
            "/all" if arg.is_none() => filter = Filter::default(),
            "/session" => filter.session_id = arg,
            "/source" => filter.source = arg,
            "/level" => filter.level = arg,
            "/event" => filter.event = arg,
            "/follow" if arg.is_none() => self.next = Some(Instant::now()),
            "/stop" if arg.is_none() => self.next = None,
            "/help" if arg.is_none() => {}
            _ => {
                let (level, text) = match cmd {
                    "/write" => args
                        .trim()
                        .split_once(char::is_whitespace)
                        .ok_or(Error::Invalid("请输入 /write 级别 消息。"))?,
                    _ if cmd.starts_with('/') => {
                        return Err(Error::Invalid("请用 /help 查看日志命令。"));
                    }
                    _ => ("INFO", value),
                };
                lib.append_log(text, filter.session_id.as_deref(), level, Origin::Tui)?;
                self.help = false;
                return Ok(true);
            }
        }
        self.filter = filter.normalized()?;
        self.help = cmd == "/help";
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn journal_commands_never_become_manual_events() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::open(dir.path()).unwrap();
        let mut view = Viewer::default();
        lib.append_log("other", Some("B"), "WARN", Origin::Cli)
            .unwrap();
        for cmd in [
            "/session A",
            "/level warning",
            "/source tui",
            "/event LOG_MANUAL_ENTRY",
            "/follow",
        ] {
            assert!(!view.submit(&lib, cmd).unwrap());
        }
        assert!(view.due());
        assert!(view.submit(&lib, "/write WARN saved").unwrap());
        let body = view.render(&lib).unwrap();
        assert!(body.contains("[WARN]LOG_MANUAL_ENTRY: saved"));
        assert!(!body.contains("other"));
        assert!(view.submit(&lib, "/session ../x").is_err());
        assert!(view.submit(&lib, "/bad").is_err());
        assert!(view.render(&lib).unwrap().contains("saved"));
        view.submit(&lib, "/stop").unwrap();
        assert!(!view.due());
        view.submit(&lib, "/all").unwrap();
        assert!(view.render(&lib).unwrap().contains("other"));
        assert_eq!(
            lib.read_logs(&Filter::default(), None, 20)
                .unwrap()
                .entries
                .len(),
            2
        );
    }
}
