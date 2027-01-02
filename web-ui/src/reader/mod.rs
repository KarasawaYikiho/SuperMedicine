//! The original paper pane of the shared reader. Only validated page numbers,
//! scroll positions and explicit quotes survive closing it, in memory.
mod bookmarks;
mod find;
mod matches;
mod preview;
mod view;

use crate::{api, chat, dom::*, notes::ReaderExcerpt};
use serde::Deserialize;
use std::{cell::RefCell, collections::HashMap, rc::Rc};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{AbortController, AbortSignal, HtmlDialogElement};

pub use view::{mount, pane, refresh_quote};

#[derive(Clone, Hash, PartialEq, Eq)]
struct Key {
    workspace: String,
    instance: String,
    id: String,
}
impl Key {
    fn current(&self) -> bool {
        crate::workspace().is_some_and(|(ws, token)| ws == self.workspace && token == self.instance)
    }
    fn matches(&self, instance: &str, id: Option<&str>) -> bool {
        self.instance == instance && id.is_none_or(|id| self.id == id)
    }
    fn path(&self) -> String {
        format!(
            "/api/v1/workspaces/{}/papers/{}",
            encode(&self.workspace),
            encode(&self.id)
        )
    }
}

#[derive(Default)]
struct Position {
    imported: String,
    page: u32,
    top: i32,
    layout: preview::Layout,
    quote: Option<(u32, String)>,
}
impl Position {
    fn verified(saved: Option<Self>, imported: String, pages: u32) -> Self {
        let mut pos = saved
            .filter(|old| old.imported == imported)
            .unwrap_or_else(|| Self {
                imported,
                ..Default::default()
            });
        if !(1..=pages).contains(&pos.page) {
            pos.page = 1;
            pos.top = 0;
            pos.layout = preview::Layout::default();
        }
        pos.quote = pos.quote.filter(|(page, _)| (1..=pages).contains(page));
        pos
    }
}

#[derive(Deserialize)]
struct Paper {
    id: String,
    imported_at: String,
    updated_at: String,
    pages: u32,
    #[serde(default)]
    title: String,
    #[serde(default)]
    authors: Vec<String>,
    #[serde(default)]
    format: String,
    #[serde(default)]
    status: String,
    doi: Option<String>,
    pmid: Option<String>,
}
#[derive(Deserialize)]
struct Page {
    paper_id: String,
    page: u32,
    text: String,
}

#[derive(Default)]
struct Target {
    page: u32,
    excerpt: String,
    start_byte: Option<usize>,
    top: i32,
    from_search: bool,
}

/// The server checks the note and materializes its precise page in one
/// transaction. Never substitute another occurrence of the same words.
#[derive(Deserialize)]
pub(super) struct SourcePage {
    source: ReaderExcerpt,
    paper: Paper,
    text: String,
}

impl SourcePage {
    fn matches(&self, key: &Key) -> bool {
        let source = &self.source;
        let paper = &self.paper;
        source.instance_id == key.instance
            && source.paper_id == key.id
            && source.paper_id == paper.id
            && !source.imported_at.trim().is_empty()
            && source.imported_at == paper.imported_at
            && source.updated_at == paper.updated_at
            && source.title == paper.title
            && (1..=paper.pages).contains(&source.page)
            && bookmarks::locate(&self.text, source.start_byte, &source.excerpt).is_some()
    }
}

enum Retry {
    Open(Option<u32>, String),
    Read(Target),
}

// Replacing a job or dropping its reader invalidates the exact signal held
// by the future, even if the same paper and page are immediately reopened.
struct Job(AbortController);
impl Drop for Job {
    fn drop(&mut self) {
        self.0.abort();
    }
}
impl Job {
    fn begin(slot: &mut Option<Self>) -> Result<AbortSignal, JsValue> {
        let controller = AbortController::new()?;
        let signal = controller.signal();
        *slot = Some(Self(controller));
        Ok(signal)
    }
}

struct Reader {
    key: Key,
    title: String,
    updated_at: String,
    position: Position,
    pages: u32,
    displayed: u32,
    format: String,
    content: Option<Rc<str>>,
    selection: String,
    request: Option<Job>,
    preview: preview::Preview,
    retry: Option<Retry>,
    finder: find::Finder,
    bookmarks: bookmarks::Panel,
}

thread_local! {
    static ACTIVE: RefCell<Option<Reader>> = const { RefCell::new(None) };
    static HISTORY: RefCell<HashMap<Key, Position>> = RefCell::default();
}

// Do not hold a borrow over an await, a chat callback, or a focus change.
fn active<T>(f: impl FnOnce(&mut Reader) -> T) -> Option<T> {
    ACTIVE.with_borrow_mut(|state| state.as_mut().filter(|r| r.key.current()).map(f))
}
fn dialog() -> HtmlDialogElement {
    el("paper-reader").unchecked_into()
}

pub fn imported_at() -> Option<String> {
    active(|r| r.position.imported.clone()).filter(|s| !s.is_empty())
}

pub fn has_pages() -> bool {
    active(|r| r.pages > 0).unwrap_or(false)
}

/// A fresh conversation has no quote. Its target is the loaded page even
/// when the previous conversation still has a quote from a different page.
pub fn draft_page(id: &str, imported: &str) -> Option<u32> {
    active(|r| {
        (r.key.id == id
            && !imported.is_empty()
            && r.position.imported == imported
            && r.content.as_ref().is_some_and(|s| !s.trim().is_empty()))
        .then_some(r.position.page)
    })
    .flatten()
}

pub fn question_scope() -> Option<(String, u32, Option<String>)> {
    active(|r| {
        if r.position.imported.is_empty() {
            return None;
        }
        if let Some((page, quote)) = &r.position.quote {
            Some((r.key.id.clone(), *page, Some(quote.clone())))
        } else {
            r.content
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(|_| (r.key.id.clone(), r.position.page, None))
        }
    })
    .flatten()
}

/// Only parked conversations own a separate quote. The active quote stays
/// with the reading position, including when the reader is closed and reopened.
pub fn swap_quote(quote: Option<(u32, String)>) -> Option<(u32, String)> {
    active(|r| {
        let restored = quote.filter(|(page, _)| (1..=r.pages).contains(page));
        std::mem::replace(&mut r.position.quote, restored)
    })
    .flatten()
}

pub fn clear_quote() {
    if active(|r| r.position.quote.take()).flatten().is_some() {
        view::ready();
    }
}

pub fn restore_quote(page: u32, value: &str) {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > 4000 {
        return;
    }
    if active(|r| {
        if !(1..=r.pages).contains(&page) {
            return false;
        }
        r.position.quote = Some((page, value.to_owned()));
        true
    }) == Some(true)
    {
        view::ready();
    }
}

fn remember_top(r: &mut Reader) {
    if r.content.is_some() && el("reader-scroll").client_height() > 0 {
        if r.preview.showing {
            r.preview.remember(&mut r.position.layout);
        } else {
            r.position.top = el("reader-scroll").scroll_top();
        }
    }
}

pub fn close() {
    let Some(mut reader) = ACTIVE.take() else {
        return;
    };
    remember_top(&mut reader);
    if !reader.position.imported.is_empty() {
        HISTORY.with_borrow_mut(|cache| cache.insert(reader.key, reader.position));
    }
    drop(reader.request);
    drop(reader.preview);
    drop(reader.finder);
    chat::leave_paper();
    if dialog().open() {
        dialog().close();
    }
    view::reset();
}

pub fn forget(instance: &str, id: Option<&str>) {
    if ACTIVE.with_borrow(|state| state.as_ref().is_some_and(|r| r.key.matches(instance, id))) {
        close();
    }
    HISTORY.with_borrow_mut(|cache| cache.retain(|k, _| !k.matches(instance, id)));
}

fn current_key(id: &str) -> Result<Key, JsValue> {
    let (workspace, instance) = crate::workspace().ok_or("请先选择工作区。")?;
    if id.trim().is_empty() {
        return Err("请先选择论文。".into());
    }
    Ok(Key {
        workspace,
        instance,
        id: id.to_owned(),
    })
}

fn start_reader(key: &Key, request: Option<Job>) -> Ui {
    close();
    view::reset();
    pane("read");
    text("reader-title", "论文阅读器");
    text("reader-page-status", "正在读取论文…");
    dialog().show_modal()?;
    ACTIVE.set(Some(Reader {
        key: key.clone(),
        title: String::new(),
        updated_at: String::new(),
        position: Position::default(),
        pages: 0,
        displayed: 0,
        format: String::new(),
        content: None,
        selection: String::new(),
        request,
        preview: preview::Preview::default(),
        retry: None,
        finder: find::Finder::default(),
        bookmarks: bookmarks::Panel::default(),
    }));
    view::ready();
    Ok(())
}

pub(super) fn open_source(snapshot: SourcePage) -> Ui {
    let key = current_key(&snapshot.source.paper_id)?;
    if !snapshot.matches(&key) {
        return Err("摘录与当前论文不符，请刷新笔记。".into());
    }
    start_reader(&key, None)?;
    let target = Target {
        page: snapshot.source.page,
        excerpt: snapshot.source.excerpt,
        start_byte: Some(snapshot.source.start_byte),
        ..Default::default()
    };
    if let Some(target) = bind_reader(key, snapshot.paper, Some(target)) {
        active(|r| r.displayed = target.page);
        view::loading(target.page);
        loaded(target, snapshot.text.into());
    }
    Ok(())
}

pub fn open(id: &str, page: Option<u32>, excerpt: &str) -> Ui {
    let key = current_key(id)?;
    let mut request = None;
    let signal = Job::begin(&mut request)?;
    start_reader(&key, request)?;
    let excerpt = excerpt.to_owned();
    task(async move {
        if signal.aborted() || !key.current() {
            return Ok(());
        }
        let result = api::controlled("GET", &key.path(), None, Some(&signal)).await;
        if signal.aborted() || !key.current() {
            return Ok(());
        }
        let result = result.and_then(|value| {
            serde_json::from_value::<Paper>(value)
                .ok()
                .filter(|p| p.id == key.id && !p.imported_at.trim().is_empty())
                .ok_or_else(|| "论文标识不一致，请刷新论文库。".into())
        });
        match result {
            Ok(paper) => {
                let target = page.map(|page| Target {
                    page,
                    excerpt,
                    ..Default::default()
                });
                if let Some(target) = bind_reader(key, paper, target) {
                    read(target);
                }
            }
            Err(error) => failed(error, Retry::Open(page, excerpt)),
        }
        Ok(())
    });
    Ok(())
}

fn bind_reader(key: Key, mut paper: Paper, requested: Option<Target>) -> Option<Target> {
    if paper.title.trim().is_empty() {
        paper.title = "未命名论文".into();
    }
    let saved = HISTORY.with_borrow_mut(|cache| cache.remove(&key));
    let mut pos = Position::verified(saved, paper.imported_at.clone(), paper.pages);
    if requested.is_some() {
        pos.layout.start_page();
    }
    let mut target = requested.unwrap_or_else(|| Target {
        page: pos.page,
        top: pos.top,
        ..Default::default()
    });
    if !(1..=paper.pages).contains(&target.page) {
        target.page = 1;
    }
    active(|r| {
        r.request = None;
        r.position = pos;
        r.title = paper.title.clone();
        r.updated_at = paper.updated_at.clone();
        r.pages = paper.pages;
        r.format = paper.format.trim_start_matches('.').to_uppercase();
    })?;
    view::heading(&key.workspace, &paper);
    chat::enter_paper(&key.id, &paper.title);
    if paper.pages == 0 {
        text(
            "reader-page-status",
            if paper.status == "ocr_required" {
                "请先识别扫描件中的文字。"
            } else {
                "这条记录没有可读正文。请导入含文字的 PDF、TXT 或 Markdown 文件。"
            },
        );
        view::ready();
        None
    } else {
        Some(target)
    }
}

fn failed(error: JsValue, retry: Retry) {
    active(|r| {
        r.retry = Some(retry);
        r.request = None;
    });
    text("reader-page-status", &api::reason(&error));
    hide("reader-retry", false);
    view::ready();
}

fn retry() {
    match active(|r| (r.key.id.clone(), r.retry.take())) {
        Some((id, Some(Retry::Open(page, excerpt)))) => {
            if let Err(e) = open(&id, page, &excerpt) {
                warn(&api::reason(&e));
            }
        }
        Some((_, Some(Retry::Read(target)))) => read(target),
        _ => {}
    }
}

pub fn focus_page(page: u32, excerpt: &str) {
    read(Target {
        page,
        excerpt: excerpt.to_owned(),
        ..Default::default()
    });
}

fn read(target: Target) {
    let page = target.page;
    if active(|r| (1..=r.pages).contains(&page)) != Some(true) {
        return;
    }
    if !target.excerpt.is_empty() || target.start_byte.is_some() {
        find::close(false);
    }
    pane("read");
    find::before_read(target.from_search);
    let Some((key, stamp, request)) = active(|r| {
        remember_top(r);
        r.preview = preview::Preview::default();
        r.displayed = page;
        r.content = None;
        r.selection.clear();
        r.bookmarks.highlight = None;
        r.retry = None;
        (
            r.key.clone(),
            r.position.imported.clone(),
            Job::begin(&mut r.request),
        )
    }) else {
        return;
    };
    view::loading(page);
    let signal = match request {
        Ok(signal) => signal,
        Err(error) => return failed(error, Retry::Read(target)),
    };
    view::ready();
    task(async move {
        if signal.aborted() || !key.current() {
            return Ok(());
        }
        let path = format!("{}/pages/{page}?imported_at={}", key.path(), encode(&stamp));
        let result = api::controlled("GET", &path, None, Some(&signal)).await;
        if signal.aborted() || !key.current() {
            return Ok(());
        }
        let result = result.and_then(|value| {
            serde_json::from_value::<Page>(value)
                .ok()
                .filter(|p| p.paper_id == key.id && p.page == page)
                .ok_or_else(|| "原文与所选论文或页码不一致。".into())
        });
        match result {
            Ok(data) => loaded(target, data.text.into()),
            Err(error) => failed(error, Retry::Read(target)),
        }
        Ok(())
    });
}

fn loaded(target: Target, content: Rc<str>) {
    let page = target.page;
    let Some(format) = active(|r| {
        r.request = None;
        r.content = Some(content.clone());
        if r.position.page != page {
            r.position.layout.start_page();
        }
        r.position.page = page;
        r.position.top = target.top;
        r.format.clone()
    }) else {
        return;
    };
    let prefix = if format.is_empty() {
        String::new()
    } else {
        format!("{format}    /    ")
    };
    text("reader-page-label", &format!("{prefix}第 {page} 页"));
    text(
        "reader-page-status",
        if content.trim().is_empty() {
            "本页没有可读文字。"
        } else {
            ""
        },
    );
    if let Some(start) = target.start_byte {
        let range = bookmarks::locate(&content, start, &target.excerpt);
        if !target.excerpt.is_empty() && range.is_none() {
            text("reader-page-status", "摘录与当前原文不符，请刷新后重试。");
        }
        view::render(range.clone());
        active(|r| r.bookmarks.highlight = range);
    } else if !target.excerpt.is_empty() && el("reader-find").hidden() {
        let range = content
            .find(&target.excerpt)
            .map(|i| i..i + target.excerpt.len());
        view::render(range);
    } else {
        find::page_ready();
        if target.top > 0 {
            el("reader-scroll").set_scroll_top(target.top);
        }
    }
    preview::page_ready(&target);
    view::ready();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_reopens_the_reviewed_import_and_keeps_the_second_occurrence() {
        let key = Key {
            workspace: "lab".into(),
            instance: "current".into(),
            id: "report".into(),
        };
        let paper: Paper = serde_json::from_value(serde_json::json!({
            "id":"report","imported_at":"first","updated_at":"second","title":"示例","pages":3
        }))
        .unwrap();
        let source = ReaderExcerpt {
            instance_id: "current".into(),
            paper_id: "report".into(),
            imported_at: "first".into(),
            updated_at: "second".into(),
            title: "示例".into(),
            page: 3,
            start_byte: "🧭同一句\n".len(),
            excerpt: "同一句".into(),
        };
        let mut snapshot = SourcePage {
            source,
            paper,
            text: "🧭同一句\n同一句".into(),
        };
        assert!(snapshot.matches(&key));
        let mut other = key.clone();
        other.instance = "replacement".into();
        assert!(!snapshot.matches(&other));
        snapshot.paper.pages = 2;
        assert!(!snapshot.matches(&key));
        snapshot.paper.pages = 3;
        snapshot.paper.imported_at = "reimported".into();
        assert!(!snapshot.matches(&key));
        snapshot.paper.imported_at = "first".into();
        snapshot.paper.title = "已更名".into();
        assert!(!snapshot.matches(&key));
        snapshot.paper.title = "示例".into();
        snapshot.paper.updated_at = "third".into();
        assert!(!snapshot.matches(&key));
        snapshot.paper.updated_at = "second".into();
        assert!(snapshot.matches(&key));
        assert_eq!(
            snapshot.source.start_byte,
            snapshot.text.rfind("同一句").unwrap()
        );
        snapshot.text = "同一句".into();
        assert!(!snapshot.matches(&key));
        snapshot.source.start_byte = usize::MAX;
        assert!(!snapshot.matches(&key));
    }

    fn saved() -> Option<Position> {
        Some(Position {
            imported: "v1".into(),
            page: 4,
            top: 60,
            layout: preview::Layout::default(),
            quote: Some((3, "quoted".into())),
        })
    }

    #[test]
    fn position_and_quotes_require_the_same_import_and_valid_pages() {
        let same = Position::verified(saved(), "v1".into(), 4);
        assert_eq!((same.page, same.top), (4, 60));
        assert_eq!(same.quote.unwrap().0, 3);
        for (stamp, pages) in [("v2", 4), ("v1", 0), ("v1", 2)] {
            let pos = Position::verified(saved(), stamp.into(), pages);
            assert_eq!((pos.page, pos.top, pos.quote), (1, 0, None));
        }
    }

    #[test]
    fn forget_is_scoped_to_the_exact_instance_and_optional_paper() {
        let key = Key {
            workspace: "lab".into(),
            instance: "old".into(),
            id: "one".into(),
        };
        assert!(key.matches("old", Some("one")));
        assert!(key.matches("old", None));
        assert!(!key.matches("old", Some("two")));
        assert!(!key.matches("new", Some("one")));
    }
}
