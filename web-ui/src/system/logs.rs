use crate::{api, dom::*};
use serde_json::json;
use std::cell::Cell;

const LOGS: &str = "/api/v1/logs";
const JOURNAL: &str = "research.log";
thread_local! {
    static READ:Cell<u64>=const{Cell::new(0)};
    static FOLLOW:Cell<u64>=const{Cell::new(0)};
    static LIVE:Cell<bool>=const{Cell::new(false)};
}

fn active() -> bool {
    el("tab-logs").class_list().contains("active")
}
fn cancel_read() -> u64 {
    let next = READ.get() + 1;
    READ.set(next);
    next
}
fn stop() {
    cancel_read();
    LIVE.set(false);
    FOLLOW.set(FOLLOW.get() + 1);
    text("btn-follow-logs", "跟随");
    attr(&el("btn-follow-logs"), "aria-pressed", "false");
}
pub(super) fn invalidate() {
    cancel_read();
    text("log-content", "");
    if active() {
        task(refresh())
    }
}
fn start() {
    stop();
    LIVE.set(true);
    text("btn-follow-logs", "暂停跟随");
    attr(&el("btn-follow-logs"), "aria-pressed", "true");
    tick(FOLLOW.get());
}
fn tick(token: u64) {
    if token != FOLLOW.get() {
        return;
    }
    if !active() {
        stop();
        return;
    }
    task(async move {
        let result = read(false).await;
        if token == FOLLOW.get() {
            if result.is_err() {
                stop()
            } else {
                delay(1000, move || tick(token));
            }
        }
        result
    });
}
fn choice() -> String {
    let file = value("log-select");
    if file.is_empty() {
        JOURNAL.to_owned()
    } else {
        file
    }
}
fn query() -> String {
    let mut url = format!("{LOGS}/{}?limit=100", encode(&choice()));
    for (key, input) in [
        ("level", "log-level"),
        ("source", "log-source"),
        ("event", "log-event"),
    ] {
        let field = value(input);
        if !field.trim().is_empty() {
            url.push_str(&format!("&{key}={}", encode(field.trim())))
        }
    }
    url
}
fn matches(rev: u64, url: &str) -> bool {
    rev == READ.get() && active() && url == query()
}
async fn read(list: bool) -> Ui {
    let rev = cancel_read();
    let url = query();
    if list {
        let reports = api::get(LOGS).await;
        if !matches(rev, &url) {
            return Ok(());
        }
        let reports = reports?;
        let items = reports.as_array().ok_or("无法读取会话列表。")?;
        let selected = choice();
        let menu = reset("log-select");
        attr(&child(&menu, "option", "", "全部会话"), "value", JOURNAL);
        let mut found = selected == JOURNAL;
        for file in items
            .iter()
            .filter_map(|v| v.as_str())
            .filter(|s| *s != JOURNAL)
        {
            let label = file
                .strip_prefix("session-")
                .and_then(|s| s.strip_suffix(".json"))
                .ok_or("报告名无效。")?;
            attr(&child(&menu, "option", "", label), "value", file);
            found |= selected == file;
        }
        // Do not silently widen a scope if a report was pruned meanwhile.
        if !found {
            attr(
                &child(&menu, "option", "", "原会话（当前无条目）"),
                "value",
                &selected,
            );
        }
        set("log-select", &selected);
    }
    let data = api::get(&url).await;
    if !matches(rev, &url) {
        return Ok(());
    }
    let data = data.inspect_err(|_| text("log-content", "暂时无法读取日志。"))?;
    let content = data["content"]
        .as_str()
        .filter(|_| data["file"] == choice())
        .ok_or("日志内容暂不可用。")?;
    let output = if content.is_empty() {
        "暂无匹配的日志。"
    } else {
        content
    };
    let view = el("log-viewer");
    if el("log-content").text_content().as_deref() != Some(output) {
        text("log-content", output);
        if LIVE.get() {
            view.set_scroll_top(view.scroll_height());
        }
    }
    Ok(())
}
pub(super) async fn refresh() -> Ui {
    read(true).await
}

async fn write() -> Ui {
    let message = value("log-message");
    if message.trim().is_empty() || message.trim().chars().count() > 4096 {
        return Err("日志消息须为 1 至 4096 个字符。".into());
    }
    let scope = value("log-session");
    let severity = value("log-write-level");
    let session = (!scope.trim().is_empty()).then_some(scope.trim());
    let url = query();
    let body = json!({"message":message,"session_id":session,"level":severity});
    api::request("POST", LOGS, Some(&body)).await?;
    if value("log-message") == message
        && value("log-session") == scope
        && value("log-write-level") == severity
    {
        set("log-message", "");
        panel("log-write-form", false);
    }
    notify("手工日志已写入。");
    if active() && query() == url {
        // Never render the submitted text. Even the initial read must use
        // only the server's sanitised representation.
        if let Some(session) = session {
            let file = format!("session-{session}.json");
            set("log-select", &file);
            if choice() != file {
                attr(
                    &child(&el("log-select"), "option", "", session),
                    "value",
                    &file,
                );
                set("log-select", &file);
            }
            text("log-content", "");
        }
        if refresh().await.is_err() {
            warn("日志已保存，但列表刷新失败。请点击刷新。");
        }
    }
    Ok(())
}
pub(super) fn mount() -> Ui {
    attr(&el("log-viewer"), "tabindex", "0");
    attr(&el("log-viewer"), "aria-label", "日志内容");
    for id in ["log-select", "log-level"] {
        on(id, "change", |_| {
            text("log-content", "");
            task(read(false))
        })?;
    }
    for id in ["log-source", "log-event"] {
        on(id, "input", |_| {
            let rev = cancel_read();
            text("log-content", "");
            delay(220, move || {
                if rev == READ.get() && active() {
                    task(read(false))
                }
            });
        })?;
    }
    action("btn-refresh-logs", refresh)?;
    click(
        "btn-follow-logs",
        || if LIVE.get() { stop() } else { start() },
    )?;
    click("btn-write-log", || {
        let open = el("log-write-form").class_list().contains("hidden");
        panel("log-write-form", open);
        if open {
            if value("log-message").is_empty() {
                let file = choice();
                set(
                    "log-session",
                    file.strip_prefix("session-")
                        .and_then(|s| s.strip_suffix(".json"))
                        .unwrap_or(""),
                );
            }
            let _ = el("log-message").focus();
        }
    })?;
    click("btn-cancel-log", || {
        panel("log-write-form", false);
        set("log-message", "");
        set("log-session", "");
    })?;
    action("btn-save-log", write)
}
