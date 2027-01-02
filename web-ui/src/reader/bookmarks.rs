//! Explicit bookmarks only. The reader never uploads a selection as part
//! of showing the list, and a bookmark never enters the conversation.
use super::{Job, Target, active, find, read, view};
use crate::{api, dom::*, notes};
use serde::Deserialize;
use serde_json::{Value, json};
use std::ops::Range;
use wasm_bindgen::JsCast;
use web_sys::KeyboardEvent;

#[derive(Default)]
pub(super) struct Panel {
    items: Vec<Item>,
    request: Option<Job>,
    pub(super) highlight: Option<Range<usize>>,
}
#[derive(Deserialize)]
struct Item {
    id: String,
    page: u32,
    start_byte: usize,
    excerpt: Option<String>,
}
#[derive(Deserialize)]
struct List {
    paper_id: String,
    imported_at: String,
    items: Vec<Item>,
}
enum Action {
    Load,
    Save(Value),
    Remove { id: String, index: usize },
}

const SHORT_SCREEN: &str = "(max-height: 520px)";

pub(super) fn locate(text: &str, start: usize, excerpt: &str) -> Option<Range<usize>> {
    let range = start..start.checked_add(excerpt.len())?;
    (!excerpt.is_empty() && text.get(range.clone())? == excerpt).then_some(range)
}

pub(super) fn reset() {
    close(false);
    text("reader-bookmark-list", "");
    text("reader-bookmark-status", "");
    text("reader-save-bookmark", "标记本页");
    flag(&el("reader-selection-info"), "data-selection", false);
    disable("reader-show-bookmarks", true);
    disable("reader-save-bookmark", true);
    hide("reader-note", true);
}
pub(super) fn controls() {
    let Some((ready, busy, selection, bookmark)) = active(|r| {
        (
            r.content.is_some(),
            r.bookmarks.request.is_some(),
            !r.selection.is_empty(),
            r.bookmarks.highlight.is_some() && !r.preview.showing,
        )
    }) else {
        return;
    };
    disable("reader-show-bookmarks", !super::has_pages());
    disable("reader-save-bookmark", !ready || busy);
    let opened = bookmark && view::selection_range().is_none();
    hide("reader-note", !ready || !(selection || opened));
    attr(
        &el("reader-note"),
        "title",
        if selection {
            "用选文新建工作区笔记"
        } else {
            "用高亮摘录新建工作区笔记"
        },
    );
    flag(&el("reader-selection-info"), "data-selection", selection);
    text(
        "reader-save-bookmark",
        if selection {
            "保存选文"
        } else {
            "标记本页"
        },
    );
}
pub(super) fn close(focus: bool) {
    hide("reader-bookmarks", true);
    attr(&el("reader-show-bookmarks"), "aria-expanded", "false");
    if focus {
        let _ = el("reader-show-bookmarks").focus();
    }
}
fn show() {
    hide("reader-bookmarks", false);
    attr(&el("reader-show-bookmarks"), "aria-expanded", "true");
    fit_panels(true);
}

pub(super) fn fit_panels(keep_bookmarks: bool) {
    if el("reader-bookmarks").hidden()
        || el("reader-find").hidden()
        || !window()
            .match_media(SHORT_SCREEN)
            .ok()
            .flatten()
            .is_some_and(|m| m.matches())
    {
        return;
    }
    if keep_bookmarks {
        if el("reader-find").matches(":focus-within").unwrap_or(false) {
            let _ = el("reader-close-bookmarks").focus();
        }
        find::collapse();
    } else {
        close(false);
    }
}

fn focus_row(index: usize, top: i32) {
    // Do not reclaim focus after the reader has moved on during the request.
    if el("reader-bookmarks").hidden()
        || !el("reader-close-bookmarks")
            .matches(":focus")
            .unwrap_or(false)
    {
        return;
    }
    el("reader-bookmark-list").set_scroll_top(top);
    let jumps = query("#reader-bookmark-list .reader-bookmark-jump");
    if let Some(jump) = jumps
        .iter()
        .skip(index)
        .chain(jumps.iter().take(index).rev())
        .find(|b| !b.has_attribute("disabled"))
    {
        let _ = jump.unchecked_ref::<web_sys::HtmlElement>().focus();
    }
}

fn render(items: &[Item], notice: &str) {
    let list = el("reader-bookmark-list");
    list.set_text_content(None);
    for (index, item) in items.iter().enumerate() {
        let row = child(&list, "div", "reader-bookmark-row", "");
        attr(&row, "data-index", &index.to_string());
        let jump = child(&row, "button", "reader-bookmark-jump", "");
        child(&jump, "span", "", &format!("第 {} 页", item.page));
        let label = match item.excerpt.as_deref() {
            Some("") => "整页".to_owned(),
            Some(text) => text.chars().take(120).collect(),
            None => {
                flag(&jump, "disabled", true);
                "原文位置已变化".to_owned()
            }
        };
        child(&jump, "b", "", &label);
        let remove = child(&row, "button", "reader-bookmark-remove", "移除");
        attr(
            &remove,
            "aria-label",
            &format!("移除第 {} 页的书签", item.page),
        );
    }
    text(
        "reader-bookmark-status",
        if items.is_empty() {
            "还没有书签"
        } else {
            notice
        },
    );
}

// A failed refresh cannot undo an acknowledged write. Only a fresh list
// for this import may supply targets for subsequent jumps or removals.
fn refreshed_list(
    response: Result<Value, String>,
    paper: &str,
    imported: &str,
    notice: &str,
) -> Result<List, String> {
    let list = response.and_then(|value| {
        serde_json::from_value::<List>(value)
            .map_err(|_| "无法读取书签列表，请重新打开书签。".to_owned())
    });
    let message = match list {
        Ok(list) if list.paper_id == paper && list.imported_at == imported => return Ok(list),
        Ok(_) => "原论文已变化，请重新打开论文。",
        Err(error) if notice.is_empty() => return Err(error),
        Err(_) => "列表未更新，请重新打开书签。",
    };
    Err(if notice.is_empty() {
        message.into()
    } else {
        format!("书签{notice}。{message}")
    })
}

fn request(action: Action) {
    show();
    // The close button stays mounted while the rows are being replaced.
    let (index, top) = match &action {
        Action::Remove { index, .. } => (*index, el("reader-bookmark-list").scroll_top()),
        _ => (0, 0),
    };
    if !matches!(action, Action::Save(_))
        || document().active_element().is_some_and(|e| {
            e.id() == "reader-save-bookmark" || el("reader-bookmark-list").contains(Some(&e))
        })
    {
        let _ = el("reader-close-bookmarks").focus();
    }
    let Some((key, imported, signal)) = active(|r| {
        if r.bookmarks.request.is_some() || r.position.imported.is_empty() {
            return None;
        }
        Some((
            r.key.clone(),
            r.position.imported.clone(),
            Job::begin(&mut r.bookmarks.request),
        ))
    })
    .flatten() else {
        return;
    };
    let Ok(signal) = signal else {
        text("reader-bookmark-status", "暂时无法读取书签。");
        return;
    };
    controls();
    text("reader-bookmark-status", "正在更新…");
    text("reader-bookmark-list", "");
    task(async move {
        let path = format!("{}/bookmarks", key.path());
        let result: Result<_, wasm_bindgen::JsValue> = async {
            let notice = match action {
                Action::Save(body) => {
                    api::controlled("POST", &path, Some(&body), Some(&signal)).await?;
                    "已保存"
                }
                Action::Remove { id, .. } => {
                    api::controlled(
                        "DELETE",
                        &format!("{path}/{}", encode(&id)),
                        None,
                        Some(&signal),
                    )
                    .await?;
                    "已移除"
                }
                Action::Load => "",
            };
            let response = api::controlled("GET", &path, None, Some(&signal))
                .await
                .map_err(|error| api::reason(&error));
            let list = refreshed_list(response, &key.id, &imported, notice)?;
            Ok((list, notice))
        }
        .await;
        if signal.aborted() || !key.current() {
            return Ok(());
        }
        active(|r| {
            r.bookmarks.request = None;
            r.bookmarks.items.clear();
            match result {
                Ok((list, notice)) => {
                    render(&list.items, notice);
                    r.bookmarks.items = list.items;
                }
                Err(error) => text("reader-bookmark-status", &api::reason(&error)),
            }
        });
        controls();
        focus_row(index, top);
        Ok(())
    });
}

// A DOM range may start in a search highlight and end outside it. Measure
// the prefix of the actual text nodes once on save, not on each pointer move.
fn anchor() -> Option<(usize, String)> {
    let Some(range) = view::selection_range() else {
        return Some((0, String::new()));
    };
    let raw = String::from(range.to_string());
    let excerpt = raw.trim();
    if excerpt.is_empty() || excerpt.chars().take(4001).count() > 4000 {
        return None;
    }
    let prefix = range.clone_range();
    prefix.select_node_contents(&el("reader-text")).ok()?;
    prefix
        .set_end(&range.start_container().ok()?, range.start_offset().ok()?)
        .ok()?;
    let start = String::from(prefix.to_string()).len() + (raw.len() - raw.trim_start().len());
    Some((start, excerpt.to_owned()))
}
fn save() {
    let Some((start, excerpt)) = anchor() else {
        return warn("请选择 1 至 4,000 个字。");
    };
    let body = active(|r| {
        let body = r.content.as_deref()?;
        if r.bookmarks.request.is_some() || (excerpt.is_empty() && !r.selection.is_empty()) {
            return None;
        }
        if !excerpt.is_empty() && locate(body, start, &excerpt).is_none() {
            return None;
        }
        Some(json!({"page":r.position.page,"imported_at":r.position.imported,"start_byte":start,"excerpt":excerpt}))
    }).flatten();
    if let Some(body) = body {
        request(Action::Save(body));
    }
}

fn note() {
    let Some((start, selected)) = anchor() else {
        return warn("请选择 1 至 4,000 个字。");
    };
    let source = active(|r| {
        let body = r.content.as_deref()?;
        if r.preview.showing || selected != r.selection {
            return None;
        }
        let range = if selected.is_empty() {
            r.bookmarks.highlight.clone()?
        } else {
            locate(body, start, &selected)?
        };
        Some(notes::ReaderExcerpt {
            instance_id: r.key.instance.clone(),
            paper_id: r.key.id.clone(),
            imported_at: r.position.imported.clone(),
            updated_at: r.updated_at.clone(),
            title: r.title.clone(),
            page: r.position.page,
            start_byte: range.start,
            excerpt: body.get(range)?.to_owned(),
        })
    })
    .flatten();
    if let Some(source) = source {
        notes::from_reader(source);
    } else {
        warn("选文已变化，请重新选择原文。");
    }
}

pub(super) fn mount() -> Ui {
    if let Some(screen) = window().match_media(SHORT_SCREEN)? {
        listen(&screen, "change", |_| {
            fit_panels(
                el("reader-bookmarks")
                    .matches(":focus-within")
                    .unwrap_or(false),
            );
        })?;
    }
    click("reader-show-bookmarks", || {
        if el("reader-bookmarks").hidden() {
            request(Action::Load);
        } else {
            close(false);
        }
    })?;
    click("reader-close-bookmarks", || close(true))?;
    on("reader-save-bookmark", "pointerdown", |e| {
        e.prevent_default()
    })?;
    click("reader-save-bookmark", save)?;
    on("reader-note", "pointerdown", |e| e.prevent_default())?;
    click("reader-note", note)?;
    on("reader-bookmark-list", "click", |e| {
        let Some(row) = target(&e, "[data-index]") else {
            return;
        };
        let Ok(index) = data(&row, "index").parse::<usize>() else {
            return;
        };
        let Some((key, page, start, excerpt)) = active(|r| {
            r.bookmarks
                .items
                .get(index)
                .map(|b| (b.id.clone(), b.page, b.start_byte, b.excerpt.clone()))
        })
        .flatten() else {
            return;
        };
        if let Some(button) = target(&e, ".reader-bookmark-remove") {
            if button.has_attribute("data-confirm") {
                request(Action::Remove { id: key, index });
            } else {
                flag(&button, "data-confirm", true);
                button.set_text_content(Some("确认移除"));
                attr(&button, "aria-label", "确认移除书签");
            }
        } else if let Some(excerpt) = excerpt
            && target(&e, ".reader-bookmark-jump").is_some()
        {
            close(false);
            read(Target {
                page,
                excerpt,
                start_byte: Some(start),
                ..Default::default()
            });
            let _ = el("reader-scroll").focus();
        }
    })?;
    on("paper-reader", "keydown", |e| {
        let Some(key) = e.dyn_ref::<KeyboardEvent>() else {
            return;
        };
        if !e.default_prevented()
            && !key.is_composing()
            && key.key_code() != 229
            && !key.repeat()
            && !key.alt_key()
            && !key.shift_key()
            && (key.ctrl_key() || key.meta_key())
            && key.key().eq_ignore_ascii_case("d")
            && data(&super::dialog(), "pane") == "read"
            && target(&e, "#reader-conversation,input,textarea").is_none()
        {
            e.prevent_default();
            save();
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_refresh_preserves_the_write_receipt_but_never_exposes_stale_rows() {
        for notice in ["已保存", "已移除"] {
            for response in [Err("请重试。".into()), Ok(json!({"items":[]}))] {
                let Err(message) = refreshed_list(response, "paper", "v1", notice) else {
                    panic!("an unavailable list cannot supply bookmark targets");
                };
                assert!(message.contains(notice) && message.contains("列表未更新"));
                assert!(!message.contains("请重试"));
            }
        }
        let failure = refreshed_list(Err("无法连接。".into()), "paper", "v1", "");
        assert_eq!(failure.err().as_deref(), Some("无法连接。"));
        let list = json!({"paper_id":"paper","imported_at":"v1","items":[]});
        assert!(refreshed_list(Ok(list.clone()), "paper", "v1", "已移除").is_ok());
        for (id, stamp) in [("other", "v1"), ("paper", "v2")] {
            let stale = refreshed_list(Ok(list.clone()), id, stamp, "已移除");
            assert!(stale.is_err_and(|msg| msg.contains("已移除") && msg.contains("论文已变化")));
        }
    }

    #[test]
    fn bookmark_highlight_requires_an_exact_utf8_range() {
        let text = "🧭相同\n相同";
        assert_eq!(locate(text, 11, "相同"), Some(11..17));
        for (start, excerpt) in [(12, "相同"), (0, ""), (0, "相同"), (usize::MAX, "a")] {
            assert!(locate(text, start, excerpt).is_none());
        }
    }
}
