//! A read-only document view over an observed library row or ranked passage.
//! Keep the exact result list and its scroll position while reading.
use super::{
    App, Completion, Error, Focus, Key, KeyEvent, KeyEventKind, Library, Mod, ReaderTarget, Result,
    Runtime, Screen, view,
};
use crate::library::{PageAction, ReaderPage};
use std::{fmt::Write, mem, ops::Range};

mod clip;
mod notes;
pub(super) use clip::Clip;
pub(super) use notes::NoteTarget;

#[cfg(test)]
mod tests;

pub(super) struct Reader {
    origin: String,
    origin_scroll: u16,
    origin_width: u16,
    target: ReaderTarget,
    note: Option<NoteTarget>,
    page: ReaderPage,
    parts: Vec<Range<usize>>,
    part: usize,
    menu: Option<(usize, u16, u16)>,
}

// Help and theme settings temporarily occupy the whole screen. Keep the
// reader only for a direct return to its original workspace generation.
pub(super) struct Paused {
    view: PausedView,
    targets: Vec<ReaderTarget>,
    instance: String,
    scroll: u16,
    width: u16,
}

enum PausedView {
    Paper(Box<Reader>),
    Results {
        body: String,
        selection: Option<String>,
        focus: Focus,
        cursor: usize,
    },
}

impl Reader {
    pub(super) fn menu_open(&self) -> bool {
        self.menu.is_some()
    }

    pub(super) fn hint(&self) -> &'static str {
        if self.menu.is_some() {
            " ↑↓ 选择  Enter 打开  Esc 返回原文"
        } else if cfg!(windows) {
            " N摘录 ←→翻页 B书签→F4 M列表 Esc返回"
        } else {
            " N摘录 ←→翻页 B书签 M列表 Esc返回"
        }
    }

    #[cfg(windows)]
    pub(super) fn confirm_bookmark(&self) -> &'static str {
        if self.mark().is_some() {
            "F4 删除本页书签，Esc 取消。"
        } else {
            "F4 添加本页书签，Esc 取消。"
        }
    }

    fn set_parts(&mut self) {
        // A single text file can exceed Ratatui's u16 scroll range. Anchor
        // a section at the verified byte offset, including repeated passages.
        const PART: usize = 32 * 1024;
        let text = &self.page.text;
        // A valid UTF-8 selection can start inside a combined glyph. Keep the
        // exact target, but show the entire glyph at the top of the viewport.
        let anchor = view::section_start(text, self.target.start);
        self.parts.clear();
        self.part = 0;
        let mut at = 0;
        while at < text.len() {
            if at <= anchor {
                self.part = self.parts.len();
            }
            let mut end = at + PART;
            if at < anchor {
                end = end.min(anchor);
            }
            let end = view::section_end(text, at, end);
            self.parts.push(at..end);
            at = end;
        }
        if self.parts.is_empty() {
            self.parts.push(0..0);
        }
    }

    fn mark(&self) -> Option<&str> {
        self.page
            .marks
            .iter()
            .find(|(n, _)| *n == self.target.page)
            .map(|(_, id)| id.as_str())
    }

    pub(super) fn render(&self, height: u16) -> String {
        if let Some((selected, ..)) = self.menu {
            let count = self.page.marks.len();
            let visible = usize::from(height.saturating_sub(1).max(1));
            let first = (selected + 1).saturating_sub(visible);
            let mut text = format!("整页书签 · {}/{}\n", selected + 1, count);
            for (i, (page, _)) in self.page.marks.iter().enumerate().skip(first).take(visible) {
                let marker = if i == selected { "▶" } else { " " };
                let _ = writeln!(text, "{marker}  第 {page} 页");
            }
            return text;
        }
        let badge = if self.mark().is_some() { " ★" } else { "" };
        let mut head = format!("第 {}/{} 页{badge}", self.target.page, self.page.pages);
        if self.parts.len() > 1 {
            let _ = write!(
                head,
                " · 页内 {}/{} · PgUp/PgDn",
                self.part + 1,
                self.parts.len()
            );
        }
        let text = &self.page.text[self.parts[self.part].clone()];
        let text = if self.page.text.trim().is_empty() {
            "本页未提取到文字。"
        } else {
            text
        };
        format!("{head} · {}\n\n{text}", self.page.title)
    }

    fn turn(&mut self, library: &Library, ws: &str, page: u32) -> Result<()> {
        if page == 0 || page > self.page.pages {
            return Err(Error::Invalid("已到文献边界。"));
        }
        let mut next = ReaderTarget {
            page,
            start: 0,
            page_digest: None,
            ..self.target.clone()
        };
        let data = library.reader_page(ws, &next, PageAction::Read)?;
        next.page_digest = Some(data.digest.clone());
        self.target = next;
        self.page = data;
        self.menu = None;
        self.set_parts();
        Ok(())
    }

    fn bookmark(&mut self, library: &Library, ws: &str) -> Result<&'static str> {
        let (action, message) = match self.mark() {
            Some(key) => (PageAction::Remove(key), "已删除本页书签。"),
            None => (PageAction::Save, "已添加本页书签。"),
        };
        self.page = library.reader_page(ws, &self.target, action)?;
        Ok(message)
    }
}

impl Screen {
    pub(super) fn pause_reader(&mut self) -> Option<Paused> {
        let instance = self.ws.as_ref()?.instance_id.clone();
        let view = if let Some(reader) = self.reader.take() {
            PausedView::Paper(Box::new(reader))
        } else if self.page == 3 && !self.reader_targets.is_empty() {
            let (focus, cursor) = if self.focus == Focus::Palette {
                self.palette.origin.unwrap_or((Focus::Nav, 0))
            } else {
                (self.focus, self.cursor)
            };
            // A numbered command belongs to these results only. Normal search
            // text stays in its workspace draft even if this view is retired.
            PausedView::Results {
                body: mem::take(&mut self.body),
                selection: self
                    .reader_request()
                    .then(|| mem::take(&mut self.drafts[3])),
                focus,
                cursor,
            }
        } else {
            return None;
        };
        Some(Paused {
            view,
            targets: mem::take(&mut self.reader_targets),
            instance,
            scroll: self.scroll,
            width: self.body_area.width,
        })
    }

    pub(super) fn resume_reader(&mut self, app: &App, paused: Paused) -> Result<()> {
        let (lib, ws) = self.scoped(app)?;
        if ws.instance_id != paused.instance {
            return Err(crate::library::LibraryError::StaleWorkspace.into());
        }
        if self.page == 3 {
            lib.check_reader_targets(&ws.id, &paused.targets)?;
        }
        let mut reader = match paused.view {
            PausedView::Paper(reader) => *reader,
            PausedView::Results {
                body,
                selection,
                focus,
                cursor,
            } => {
                self.scroll =
                    view::paper_scroll(&body, paused.width, self.body_area.width, paused.scroll);
                self.body = body;
                self.reader_targets = paused.targets;
                if let Some(command) = selection {
                    self.drafts[3] = command;
                }
                self.focus(focus);
                self.cursor = cursor;
                return Ok(());
            }
        };
        let page = if let Some(note) = &reader.note {
            note.open(&lib, &ws.id, Some(&reader.target))?.1
        } else {
            lib.reader_page(&ws.id, &reader.target, PageAction::Read)?
        };
        let (mut scroll, mut width) = (paused.scroll, paused.width);
        if page.marks != reader.page.marks
            && let Some((_, old_scroll, old_width)) = reader.menu.take()
        {
            (scroll, width) = (old_scroll, old_width);
            self.notice = "书签已变更，请按 M 重新查看。".into();
        }
        reader.page = page;
        self.body = reader.render(self.body_area.height);
        self.scroll = view::paper_scroll(
            self.body.split_once("\n\n").map_or("", |(_, text)| text),
            width,
            self.body_area.width,
            scroll,
        );
        self.reader_targets = paused.targets;
        self.reader = Some(reader);
        Ok(())
    }

    pub(super) fn search_reader(
        &mut self,
        app: &App,
        rt: &Runtime,
        library: Library,
        ws: String,
        query: String,
    ) {
        self.reader_targets.clear();
        let worker = app.clone();
        self.start_task(rt, None, async move {
            let literal = query.trim().to_ascii_lowercase();
            let (hits, mut targets) = worker
                .blocking(move || Ok(library.reader_search(&ws, &query, 12)?))
                .await?;
            let mut body = if hits.is_empty() {
                "未找到匹配证据，请尝试缩短检索词。".to_owned()
            } else {
                "输入 #编号 打开原文，Esc 返回检索位置。".to_owned()
            };
            for (i, (hit, target)) in hits.iter().zip(&mut targets).enumerate() {
                // Search chunks can span many screens. Prefer the literal match
                // in this verified chunk and fall back to its ranked start for
                // multi-term searches. ASCII case folding preserves byte offsets.
                if let Some(offset) = hit.text.to_ascii_lowercase().find(&literal) {
                    target.start += offset;
                }
                let _ = write!(
                    body,
                    "\n\n[{}] {}   ·   第 {} 页\n{}",
                    i + 1,
                    hit.title,
                    hit.page,
                    hit.text
                );
            }
            Ok(Completion::Search { body, targets })
        });
    }

    pub(super) fn reader_request(&self) -> bool {
        matches!(self.page, 2 | 3 | 5)
            && self.drafts[self.page]
                .trim()
                .strip_prefix('#')
                .is_some_and(|s| {
                    self.page == 2 || (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
                })
    }

    pub(super) fn open_reader(&mut self, app: &App) -> Result<()> {
        if self.page == 5 {
            return self.open_note_source(app);
        }
        let mut parts = self.text().trim()[1..].split_whitespace();
        let mut target = parts
            .next()
            .and_then(|n| n.parse::<usize>().ok())
            .and_then(|n| n.checked_sub(1))
            .and_then(|i| self.reader_targets.get(i))
            .cloned()
            .ok_or(Error::Invalid("编号不可用，请先刷新论文列表或重新检索。"))?;
        if let Some(page) = parts.next() {
            target.page = page
                .parse()
                .ok()
                .filter(|&n| n > 0 && parts.next().is_none())
                .ok_or(Error::Invalid("请输入 #编号 页码，页码应为正整数。"))?;
        }
        let (lib, ws) = self.scoped(app)?;
        let page = lib.reader_page(&ws.id, &target, PageAction::Read)?;
        self.show_reader(target, page, None);
        Ok(())
    }

    fn show_reader(
        &mut self,
        mut target: ReaderTarget,
        page: ReaderPage,
        note: Option<NoteTarget>,
    ) {
        target.page_digest = Some(page.digest.clone());
        let mut reader = Reader {
            origin: mem::take(&mut self.body),
            origin_scroll: self.scroll,
            origin_width: self.body_area.width,
            target,
            note,
            page,
            parts: vec![],
            part: 0,
            menu: None,
        };
        reader.set_parts();
        self.body = reader.render(self.body_area.height);
        self.reader = Some(reader);
        self.drafts[self.page].clear();
        self.scroll = 0;
        self.focus(Focus::Nav);
    }

    pub(super) fn discard_reader(&mut self) {
        // A stale row number must not be resubmitted against a refreshed list.
        if self.focus == Focus::Editor && self.reader_request() {
            self.drafts[self.page].clear();
            self.cursor = 0;
        }
        self.reader = None;
        self.reader_targets.clear();
        self.note_targets.clear();
        self.body.clear();
        self.scroll = 0;
        if self.clip.is_some() {
            self.body = "原文已变更，无法保存摘录。批注仍在编辑框。".into();
        }
    }

    fn close_reader(&mut self, app: &App) -> Result<()> {
        let (lib, ws) = self.scoped(app)?;
        let reader = self.reader.as_ref().ok_or(Error::Missing)?;
        if reader.note.is_none() {
            // No old excerpt is restored if another client replaced its source.
            let targets = if self.page == 3 {
                &self.reader_targets[..]
            } else {
                std::slice::from_ref(&reader.target)
            };
            lib.check_reader_targets(&ws.id, targets)?;
        }
        let reader = self.reader.take().ok_or(Error::Missing)?;
        self.body = if reader.note.is_some() {
            // Refresh notes even when the paper was removed. The saved text
            // remains, and its old location must no longer be selectable.
            self.body.clear();
            self.summary(app)?
        } else {
            reader.origin
        };
        self.scroll = view::paper_scroll(
            &self.body,
            reader.origin_width,
            self.body_area.width,
            reader.origin_scroll,
        );
        self.focus(Focus::Editor);
        Ok(())
    }

    pub(super) fn reader_key(&mut self, key: KeyEvent, app: &App) -> Result<()> {
        self.notice.clear();
        let k = key.code;
        let reader = self.reader.as_mut().ok_or(Error::Missing)?;
        if k == Key::Esc && reader.menu.is_none() {
            return self.close_reader(app);
        }
        if self.editor_width == 0 && k != Key::Esc {
            return Ok(());
        }
        if k == Key::Char('f') && key.modifiers == Mod::CONTROL {
            self.wide = !self.wide;
            return Ok(());
        }
        if key.modifiers.intersects(Mod::CONTROL | Mod::ALT) {
            return Ok(());
        }
        let pressed = key.kind == KeyEventKind::Press;
        let ws = self.ws.as_ref().ok_or(Error::Missing)?;
        let lib = app.library.for_workspace(&ws.id, &ws.instance_id);
        let step = self.body_area.height.saturating_sub(1).max(1);
        if let Some((at, scroll, width)) = reader.menu {
            let last = reader.page.marks.len() - 1;
            let next = match k {
                Key::Esc | Key::Char('m' | 'M') if pressed => {
                    reader.menu = None;
                    self.body = reader.render(self.body_area.height);
                    self.scroll = view::paper_scroll(
                        self.body.split_once("\n\n").map_or("", |(_, text)| text),
                        width,
                        self.body_area.width,
                        scroll,
                    );
                    return Ok(());
                }
                Key::Enter => {
                    reader.turn(&lib, &ws.id, reader.page.marks[at].0)?;
                    self.body = reader.render(self.body_area.height);
                    self.scroll = 0;
                    return Ok(());
                }
                Key::Up => at.saturating_sub(1),
                Key::Down => (at + 1).min(last),
                Key::PageUp => at.saturating_sub(usize::from(step)),
                Key::PageDown => (at + usize::from(step)).min(last),
                Key::Home => 0,
                Key::End => last,
                _ => return Ok(()),
            };
            reader.menu = Some((next, scroll, width));
            self.scroll = 0;
        } else {
            let step = step.saturating_sub(1).max(1);
            match k {
                Key::Char('n' | 'N') if pressed => return self.begin_clip(app),
                Key::Left | Key::Right => {
                    let page = if k == Key::Left {
                        reader.target.page.saturating_sub(1)
                    } else {
                        reader.target.page + 1
                    };
                    reader.turn(&lib, &ws.id, page)?;
                    self.scroll = 0;
                }
                Key::Char('b' | 'B') if pressed => {
                    self.notice = reader.bookmark(&lib, &ws.id)?.into()
                }
                Key::Char('m' | 'M') if pressed => {
                    reader.page = lib.reader_page(&ws.id, &reader.target, PageAction::Read)?;
                    if reader.page.marks.is_empty() {
                        self.notice = "暂无整页书签。按 B 添加本页书签。".into();
                    } else {
                        let at = reader
                            .page
                            .marks
                            .iter()
                            .position(|(p, _)| *p == reader.target.page)
                            .unwrap_or(0);
                        reader.menu = Some((at, self.scroll, self.body_area.width));
                        self.scroll = 0;
                    }
                }
                Key::Home => {
                    reader.part = 0;
                    self.scroll = 0;
                }
                Key::End => {
                    reader.part = reader.parts.len() - 1;
                    self.scroll = u16::MAX;
                }
                Key::Up | Key::PageUp => {
                    if self.scroll == 0 && reader.part > 0 {
                        reader.part -= 1;
                        self.scroll = u16::MAX;
                    } else {
                        self.scroll =
                            self.scroll
                                .saturating_sub(if k == Key::Up { 1 } else { step });
                        return Ok(());
                    }
                }
                Key::Down | Key::PageDown => {
                    if self.scroll >= self.max_scroll && reader.part + 1 < reader.parts.len() {
                        reader.part += 1;
                        self.scroll = 0;
                    } else {
                        self.scroll = self
                            .scroll
                            .saturating_add(if k == Key::Down { 1 } else { step })
                            .min(self.max_scroll);
                        return Ok(());
                    }
                }
                _ => return Ok(()),
            }
        }
        self.body = reader.render(self.body_area.height);
        Ok(())
    }
}
