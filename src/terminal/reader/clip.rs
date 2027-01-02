//! Keyboard selection always refers to the displayed source, not to a search
//! for a matching string. Reflowing the preview never changes the selection.
use super::{
    App, Error, Focus, Key, KeyEvent, KeyEventKind, Mod, Range, Reader, Result, Screen, view,
};
use crate::{journal::NoteEdit, library::ReaderExcerpt};
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};

const DISCARD: &str = "批注未保存。再按 Esc 放弃，其他键继续编辑。";
const STALE: &str = "原文已变更，不能保存。按 Esc 返回。";

pub(in crate::terminal) struct Clip {
    rows: Vec<Range<usize>>,
    anchor: usize,
    active: usize,
    scroll: u16,
    width: u16,
}

impl Clip {
    fn new(reader: &Reader, scroll: u16, area: ratatui::layout::Rect) -> Result<Self> {
        let part = &reader.parts[reader.part];
        let body = &reader.page.text[part.clone()];
        let width = area.width;
        let visible =
            usize::from(scroll)..usize::from(scroll) + usize::from(area.height.saturating_sub(1));
        let mut rows = Vec::new();
        let mut active = None;
        for (i, range) in view::paper_rows(body, width).into_iter().enumerate() {
            if body[range.clone()].trim().is_empty() {
                continue;
            }
            if visible.contains(&i) && active.is_none() {
                active = Some(rows.len());
            }
            rows.push(part.start + range.start..part.start + range.end);
        }
        let active = active.ok_or(Error::Invalid("这里没有可摘录的文字。"))?;
        Ok(Self {
            rows,
            anchor: active,
            active,
            scroll,
            width,
        })
    }

    fn selection(&self, text: &str) -> Range<usize> {
        let start = self.rows[self.anchor.min(self.active)].start;
        let end = self.rows[self.anchor.max(self.active)].end;
        let original = &text[start..end];
        let trimmed = original.trim_start();
        let start = start + original.len() - trimmed.len();
        start..start + trimmed.trim_end().len()
    }

    fn preview(&self, reader: &Reader) -> Result<String> {
        let text = &reader.page.text;
        let excerpt = &text[self.selection(text)];
        let count = excerpt.chars().count();
        if count > 4000 {
            return Err(Error::Invalid("摘录最多 4000 字，已保留原选择。"));
        }
        if excerpt.chars().any(|c| {
            !view::printable(c) && !matches!(c, '\r' | '\n' | '\t' | '\u{2028}' | '\u{2029}')
        }) {
            return Err(Error::Invalid("所选文字含不可见控制字符，请另选一行。"));
        }
        let rows = if self.anchor == self.active {
            (self.anchor + 1).to_string()
        } else {
            format!(
                "{}–{}",
                self.anchor.min(self.active) + 1,
                self.anchor.max(self.active) + 1
            )
        };
        Ok(format!(
            "第 {} 页 · 行 {rows}/{} · {count} 字 · {}\n\n{excerpt}",
            reader.target.page,
            self.rows.len(),
            reader.page.title
        ))
    }
}

impl Screen {
    pub(super) fn begin_clip(&mut self, app: &App) -> Result<()> {
        let reader = self.reader.as_ref().ok_or(Error::Missing)?;
        let (lib, ws) = self.scoped(app)?;
        lib.check_reader_targets(&ws.id, std::slice::from_ref(&reader.target))?;
        let clip = Clip::new(reader, self.scroll, self.body_area)?;
        self.body = clip.preview(reader)?;
        self.clip = Some(clip);
        self.scroll = 0;
        self.focus(Focus::Editor);
        Ok(())
    }

    fn close_clip(&mut self, app: &App) -> Result<()> {
        let clip = self.clip.take().ok_or(Error::Missing)?;
        self.focus(Focus::Nav);
        self.notice.clear();
        if let Some(reader) = &self.reader {
            self.body = reader.render(self.body_area.height);
            self.scroll = view::paper_scroll(
                self.body.split_once("\n\n").map_or("", |(_, text)| text),
                clip.width,
                self.body_area.width,
                clip.scroll,
            );
        } else {
            self.refresh_page(app, false);
        }
        Ok(())
    }

    fn save_clip(&mut self, app: &App) -> Result<()> {
        let reader = self.reader.as_ref().ok_or(Error::Invalid(STALE))?;
        let clip = self.clip.as_ref().ok_or(Error::Missing)?;
        let (lib, ws) = self.scoped(app)?;
        let target = &reader.target;
        lib.check_reader_targets(&ws.id, std::slice::from_ref(target))?;
        let range = clip.selection(&reader.page.text);
        let source = ReaderExcerpt {
            instance_id: ws.instance_id,
            paper_id: target.id.clone(),
            imported_at: target.imported_at.clone(),
            updated_at: target.updated_at.clone(),
            title: reader.page.title.clone(),
            page: target.page,
            start_byte: range.start,
            excerpt: reader.page.text[range].into(),
        };
        let title = format!(
            "{} · 第 {} 页",
            source.title.chars().take(230).collect::<String>(),
            source.page
        );
        // save_note rechecks the workspace, import, metadata and exact source
        // bytes in its write transaction before publishing either row.
        lib.save_note(
            &ws.id,
            None,
            NoteEdit {
                title: Some(title),
                source: Some(source),
                summary: Some(self.query.clone()),
                confirm: true,
                ..Default::default()
            },
        )?;
        self.close_clip(app)?;
        self.notice = "已保存到当前工作区的研究笔记。".into();
        Ok(())
    }

    pub(in crate::terminal) fn clip_key(&mut self, key: KeyEvent, app: &App) -> Result<()> {
        if self.editor_width == 0
            || (key.kind == KeyEventKind::Repeat
                && (key.code == Key::Esc
                    || (self.query.is_empty() && matches!(key.code, Key::Char('n' | 'N')))))
        {
            return Ok(());
        }
        let discard = self.notice == DISCARD;
        self.notice.clear();
        let ctrl = key.modifiers.intersects(Mod::CONTROL | Mod::ALT);
        match key.code {
            Key::Esc if key.kind == KeyEventKind::Press => {
                if !self.query.is_empty() && !discard {
                    self.notice = DISCARD.into();
                    return Ok(());
                }
                if let Some(reader) = &self.reader {
                    let (lib, ws) = self.scoped(app)?;
                    lib.check_reader_targets(&ws.id, std::slice::from_ref(&reader.target))?;
                }
                return self.close_clip(app);
            }
            Key::Enter if key.modifiers == Mod::NONE => return self.save_clip(app),
            Key::Up | Key::Down if !ctrl => {
                let reader = self.reader.as_ref().ok_or(Error::Invalid(STALE))?;
                let clip = self.clip.as_mut().ok_or(Error::Missing)?;
                let down = key.code == Key::Down;
                let next = if down {
                    (clip.active + 1).min(clip.rows.len() - 1)
                } else {
                    clip.active.saturating_sub(1)
                };
                let old = (clip.anchor, clip.active);
                clip.active = next;
                if !key.modifiers.contains(Mod::SHIFT) {
                    clip.anchor = next;
                }
                match clip.preview(reader) {
                    Ok(body) => self.body = body,
                    Err(error) => {
                        (clip.anchor, clip.active) = old;
                        return Err(error);
                    }
                }
                self.scroll = if clip.active > clip.anchor {
                    u16::MAX
                } else {
                    0
                };
            }
            Key::PageUp => {
                self.scroll = self
                    .scroll
                    .saturating_sub(self.body_area.height.saturating_sub(2).max(1))
            }
            Key::PageDown => {
                self.scroll = self
                    .scroll
                    .saturating_add(self.body_area.height.saturating_sub(2).max(1))
                    .min(self.max_scroll)
            }
            Key::Home => self.cursor = 0,
            Key::End => self.cursor = self.text().len(),
            Key::Left | Key::Right | Key::Delete | Key::Backspace => self.edit(key.code),
            Key::Char(c) if !ctrl => self.insert(&c.to_string()),
            _ => (),
        }
        Ok(())
    }

    pub(in crate::terminal) fn clip_mouse(&mut self, event: MouseEvent) {
        if self.notice == DISCARD && !matches!(event.kind, MouseEventKind::Moved) {
            self.notice.clear();
        }
        if event.kind == MouseEventKind::Down(MouseButton::Left)
            && event.row == self.editor_y
            && (1..=self.editor_width).contains(&event.column)
        {
            self.cursor = view::hit(
                self.text(),
                self.cursor,
                self.editor_width,
                event.column - 1,
            );
        } else if self.body_area.contains((event.column, event.row).into()) {
            match event.kind {
                MouseEventKind::ScrollUp => self.scroll = self.scroll.saturating_sub(3),
                MouseEventKind::ScrollDown => {
                    self.scroll = self.scroll.saturating_add(3).min(self.max_scroll)
                }
                _ => (),
            }
        }
    }
}
