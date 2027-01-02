use super::{Focus, HINTS, PAGES, Screen};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Clear, Paragraph, Wrap},
};
use std::{collections::VecDeque, ops::Range};
use unicode_width::UnicodeWidthStr;

/// Printable in a terminal cell. Each output format handles its own line breaks.
pub fn printable(c: char) -> bool {
    !c.is_control()
        && !matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}
fn clean(s: &str) -> String {
    s.chars().filter(|&c| c == '\n' || printable(c)).collect()
}

// A byte boundary can still be inside a combined glyph. Ratatui filters
// control characters, so count only from the last hard break.
pub(super) fn section_start(text: &str, desired: usize) -> usize {
    let tail = text[..desired]
        .rsplit(char::is_control)
        .next()
        .unwrap_or_default();
    if tail.is_empty() {
        return desired;
    }
    let base = desired - tail.len();
    let (previous, at, _) = caret(&text[base..], tail.len());
    if at > tail.len() {
        base + previous
    } else {
        desired
    }
}

pub(super) fn section_end(text: &str, at: usize, desired: usize) -> usize {
    if desired >= text.len() {
        return text.len();
    }
    let limit = text.floor_char_boundary(desired);
    let tail = text[at..limit]
        .rsplit(char::is_control)
        .next()
        .unwrap_or_default();
    let mut end = limit - tail.len();
    if end == limit {
        return end;
    }
    let span = Span::raw(&text[end..]);
    for glyph in span.styled_graphemes(Style::default()) {
        end += glyph.symbol.len();
        if end >= limit {
            break;
        }
    }
    end
}

// Use the exact same graphemes as Paragraph. Byte offsets remain valid for
// String::replace_range, including after a paste joins two grapheme clusters.
pub(super) fn caret(text: &str, offset: usize) -> (usize, usize, usize) {
    // Ratatui drops controls from styled_graphemes, including LF. A line
    // break is still one editable byte on either side of a logical line.
    let mut start = text[..offset].rfind('\n').map_or(0, |i| i + 1);
    let mut previous = start.saturating_sub(1);
    let span = Span::raw(text[start..].split('\n').next().unwrap_or_default());
    for cluster in span.styled_graphemes(Style::default()) {
        let end = start + cluster.symbol.len();
        if start == offset {
            return (previous, start, end);
        }
        if offset < end {
            return (start, end, end);
        }
        previous = start;
        start = end;
    }
    (previous, start, (start + 1).min(text.len()))
}

// One shared map from wrapped terminal cells to UTF-8 byte offsets. Keep
// empty lines, including a trailing newline, and never split a grapheme.
pub(super) struct EditorRows {
    ranges: Vec<Range<usize>>,
    row: usize,
    col: u16,
}

impl EditorRows {
    pub(super) fn new(text: &str, cursor: usize, width: u16) -> Self {
        let ranges = Self::wrap(text, width, Some(cursor));
        let row = ranges
            .partition_point(|r| r.start <= cursor)
            .saturating_sub(1);
        let col = text[ranges[row].start..cursor].width() as u16;
        Self { ranges, row, col }
    }

    // A read-only line that fills the last cell needs no extra caret row.
    fn wrap(text: &str, width: u16, cursor: Option<usize>) -> Vec<Range<usize>> {
        let mut ranges = Vec::new();
        let mut end = 0;
        let width = usize::from(width);
        for line in text.split('\n') {
            let mut start = end;
            let mut cols = 0;
            let span = Span::raw(line);
            for cluster in span.styled_graphemes(Style::default()) {
                let size = cluster.symbol.width();
                if cols > 0 && cols + size > width {
                    ranges.push(start..end);
                    start = end;
                    cols = 0;
                }
                end += cluster.symbol.len();
                cols += size;
            }
            ranges.push(start..end);
            if cols == width && cursor == Some(end) {
                ranges.push(end..end);
            }
            end += 1;
        }
        ranges
    }

    fn first(&self, height: u16) -> usize {
        let height = usize::from(height);
        self.row
            .saturating_sub(height / 2)
            .min(self.ranges.len().saturating_sub(height))
    }

    fn offset(&self, text: &str, row: usize, column: u16) -> usize {
        let Some(range) = self.ranges.get(row) else {
            return text.len();
        };
        let mut pos = range.start;
        let mut cells = 0;
        let span = Span::raw(&text[range.clone()]);
        for cluster in span.styled_graphemes(Style::default()) {
            cells += cluster.symbol.width() as u16;
            if cells > column {
                break;
            }
            pos += cluster.symbol.len();
        }
        // The end of a soft-wrapped row is the start of the next one.
        if pos == range.end
            && self
                .ranges
                .get(row + 1)
                .is_some_and(|next| next.start == pos)
        {
            return caret(text, pos).0;
        }
        pos
    }

    pub(super) fn click(&self, text: &str, height: u16, row: u16, column: u16) -> usize {
        self.offset(text, self.first(height) + usize::from(row), column)
    }

    pub(super) fn vertical(&self, text: &str, down: bool) -> usize {
        let target = if down {
            self.row + 1
        } else {
            self.row.saturating_sub(1)
        };
        self.offset(text, target, self.col)
    }
}

// Keep table columns and legacy line endings separate without ever passing
// terminal control sequences through to the renderer.
fn paper_chars(text: &str) -> impl Iterator<Item = (usize, char)> + '_ {
    text.char_indices().filter_map(move |(i, c)| {
        let visible = match c {
            '\r' if text.as_bytes().get(i + 1) == Some(&b'\n') => return None,
            '\r' | '\n' | '\u{2028}' | '\u{2029}' => '\n',
            '\t' => ' ',
            _ if printable(c) => c,
            _ => return None,
        };
        Some((i, visible))
    })
}

fn paper_text(text: &str) -> String {
    paper_chars(text).map(|(_, c)| c).collect()
}

// Map visible wrapped rows back to the original section's UTF-8 bytes.
// Only the selected range is trimmed. Internal CRLF, tabs and soft wraps
// must survive the round trip to a source-bound note.
pub(super) fn paper_rows(text: &str, width: u16) -> Vec<Range<usize>> {
    let mut shown = String::with_capacity(text.len());
    let mut offsets = Vec::with_capacity(text.len() + 1);
    for (i, c) in paper_chars(text) {
        shown.push(c);
        offsets.extend(std::iter::repeat_n(i, c.len_utf8()));
    }
    offsets.push(text.len());
    EditorRows::wrap(&shown, width, None)
        .into_iter()
        .map(|r| offsets[r.start]..offsets[r.end])
        .collect()
}

// Keep the same source character in view when the sidebar or terminal changes
// width. Both offsets refer to sanitized UTF-8, never to the terminal's cells.
pub(super) fn paper_scroll(text: &str, from: u16, to: u16, scroll: u16) -> u16 {
    if from == to || from == 0 || to == 0 || matches!(scroll, 0 | u16::MAX) {
        return scroll;
    }
    let text = paper_text(text);
    let Some(at) = EditorRows::wrap(&text, from, None)
        .get(usize::from(scroll))
        .map(|row| row.start)
    else {
        return scroll;
    };
    EditorRows::wrap(&text, to, None)
        .partition_point(|row| row.start <= at)
        .saturating_sub(1)
        .min(usize::from(u16::MAX)) as u16
}

fn draw_paper(frame: &mut Frame, state: &mut Screen, mut area: Rect, previous: Rect) {
    let colors = state.theme.palette();
    if let Some(reader) = &state.reader
        && reader.menu_open()
    {
        // The selected row must remain visible after a resize or a palette overlay.
        state.body = reader.render(area.height);
        state.scroll = 0;
        state.max_scroll = 0;
        frame.render_widget(Paragraph::new(state.body.as_str()).fg(colors.ink), area);
        return;
    }
    let text = paper_text(&state.body);
    let content = if state.reader.is_some()
        && let Some((heading, content)) = text.split_once("\n\n")
    {
        let [bar, body] = Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).areas(area);
        frame.render_widget(Paragraph::new(heading).fg(colors.accent).bold(), bar);
        area = body;
        content
    } else {
        text.as_str()
    };
    state.scroll = paper_scroll(content, previous.width, area.width, state.scroll);
    let rows = EditorRows::wrap(content, area.width, None);
    state.max_scroll = rows
        .len()
        .saturating_sub(usize::from(area.height))
        .min(usize::from(u16::MAX)) as u16;
    state.scroll = state.scroll.min(state.max_scroll);
    let lines = rows
        .into_iter()
        .skip(usize::from(state.scroll))
        .take(usize::from(area.height))
        .map(|range| Line::raw(&content[range]))
        .collect::<Vec<_>>();
    frame.render_widget(Paragraph::new(lines).fg(colors.ink), area);
}

fn visible(text: &str, at: usize, width: u16) -> (&str, u16) {
    let mut tail = VecDeque::new();
    let (mut start, mut offset, mut cells) = (0, 0, 0);
    let span = Span::raw(text);
    let mut reserve = 1;
    for cluster in span.styled_graphemes(Style::default()) {
        let size = cluster.symbol.width() as u16;
        if offset == at {
            reserve = size.max(1);
            break;
        }
        cells += size;
        offset += cluster.symbol.len();
        tail.push_back((offset, size));
        while cells >= width {
            let Some((next, remove)) = tail.pop_front() else {
                break;
            };
            cells -= remove;
            start = next;
        }
    }
    while cells + reserve > width {
        let Some((next, remove)) = tail.pop_front() else {
            break;
        };
        cells -= remove;
        start = next;
    }
    (&text[start..], cells)
}

pub(super) fn hit(text: &str, at: usize, width: u16, column: u16) -> usize {
    let (part, _) = visible(text, at, width);
    let mut offset = text.len() - part.len();
    let span = Span::raw(part);
    let mut cells = 0;
    for cluster in span.styled_graphemes(Style::default()) {
        cells += cluster.symbol.width() as u16;
        if cells > column {
            break;
        }
        offset += cluster.symbol.len();
    }
    offset
}
pub(super) fn render(frame: &mut Frame, state: &mut Screen) {
    let area = frame.area();
    let colors = state.theme.palette();
    frame.render_widget(Block::new().bg(colors.bg).fg(colors.ink), area);
    if area.width < 38 || area.height < 12 {
        state.nav_width = 0;
        state.nav_rows = 0;
        state.editor_width = 0;
        state.editor_y = 0;
        state.editor_height = 0;
        frame.render_widget(
            Paragraph::new("请扩大终端窗口\nCtrl+C 退出").fg(colors.accent),
            area,
        );
        return;
    }
    let chat = state.page == 4 && state.ws.is_some();
    let show_editor = state.focus != Focus::Nav || (state.reader.is_none() && state.editable());
    state.editor_width = area.width.saturating_sub(2);
    let rows = (chat && matches!(state.focus, Focus::Nav | Focus::Editor)).then(|| {
        EditorRows::new(
            state.text(),
            state.cursor.min(state.text().len()),
            state.editor_width,
        )
    });
    let editor_height = rows.as_ref().map_or(1, |lines| {
        (lines.ranges.len() as u16).min(area.height.saturating_sub(11).clamp(1, 5))
    });
    let [top, main, entry, footer] = Layout::vertical([
        Constraint::Length(if chat { 2 } else { 1 }),
        Constraint::Min(4),
        Constraint::Length(if show_editor { editor_height + 2 } else { 0 }),
        Constraint::Length(1),
    ])
    .areas(area);
    state.nav_width = if state.wide || area.width < 74 { 0 } else { 21 };
    state.nav_rows = 0;
    let [nav, doc] =
        Layout::horizontal([Constraint::Length(state.nav_width), Constraint::Min(1)]).areas(main);
    let current = state
        .ws
        .as_ref()
        .map(|w| w.display_name.as_str())
        .unwrap_or("未选择工作区");
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("  SuperMedicine", Style::default().fg(colors.accent).bold()),
            Span::styled(
                format!("  ·  {}", clean(current)),
                Style::default().fg(colors.muted),
            ),
        ]))
        .bg(colors.panel),
        top,
    );
    if nav.width > 0 {
        let count = usize::from(nav.height);
        state.nav_y = nav.y;
        state.nav_first = (state.page + 1).saturating_sub(count);
        state.nav_rows = count.min(PAGES.len() - state.nav_first);
        let mut items = Vec::with_capacity(count);
        for (i, page) in PAGES.iter().enumerate().skip(state.nav_first).take(count) {
            let line = Line::from(format!("  {:02}  {page}", i + 1));
            items.push(if i == state.page {
                line.bold().fg(colors.accent).bg(colors.panel)
            } else {
                line.fg(colors.ink)
            });
        }
        frame.render_widget(Paragraph::new(items), nav);
    }
    if chat {
        let meter = state.context_status(area.width);
        frame.render_widget(
            Paragraph::new(format!("  {meter}"))
                .fg(colors.accent)
                .bg(colors.panel),
            Rect::new(top.x, top.y + 1, top.width, 1),
        );
    }
    let heading = if state.clip.is_some() {
        "摘录笔记"
    } else if state.reader.is_some() {
        "阅读原文"
    } else {
        PAGES[state.page]
    };
    let mut title = Line::from(format!("  {heading}  "));
    state.stage_area = Rect::default();
    if let Some(label) = state.stage_title() {
        let left = doc.x + 1 + title.width() as u16;
        state.stage_area = Rect::new(left, doc.y, label.width() as u16, 1).intersection(doc);
        title.push_span(Span::styled(label, Style::default().fg(colors.accent)));
        title.push_span("  ");
    }
    let block = Block::bordered()
        .title(title)
        .border_style(Style::default().fg(colors.muted));
    let inner = block.inner(doc);
    let previous = state.body_area;
    state.body_area = inner;
    frame.render_widget(block, doc);
    if state.draw_models(frame, inner) {
        state.max_scroll = 0;
        state.scroll = 0;
    } else if state.reader.is_some()
        || (matches!(state.page, 2 | 3) && !state.reader_targets.is_empty())
    {
        draw_paper(frame, state, inner, previous);
    } else {
        let mut text = clean(state.visible_body());
        if let Some(steps) = state.active_steps() {
            text.insert_str(0, &format!("{steps}\n\n"));
        }
        let body = Paragraph::new(text)
            .wrap(Wrap { trim: false })
            .fg(colors.ink);
        state.max_scroll = body
            .line_count(inner.width)
            .saturating_sub(inner.height as usize)
            .min(u16::MAX as usize) as u16;
        state.scroll = state.scroll.min(state.max_scroll);
        frame.render_widget(body.scroll((state.scroll, 0)), inner);
    }

    state.editor_y = entry.y + 1;
    state.editor_height = entry.height.saturating_sub(2);
    if show_editor {
        let browsing = state.picking_model() && state.focus == Focus::Editor;
        let active = !browsing && state.focus != Focus::Nav && state.task.is_none();
        let hint = match state.focus {
            _ if state.clip.is_some() => "批注（可留空） · 仅当前工作区",
            Focus::Palette => "搜索页面",
            Focus::Consent if state.picking_model() => "输入 YES 保存并选用",
            _ if browsing => "原输入 · Esc 返回编辑",
            _ if let Some(form) = &state.provider => form.hint(),
            Focus::Consent if state.page == 1 => "确认永久删除 · 手动输入完整 ID",
            Focus::Consent if state.page == super::SETTINGS => "确认调整日志上限",
            Focus::Consent if let Some(review) = &state.tool_review => review.hint(),
            Focus::Consent if state.removal.is_some() => "确认移除 · 手动输入 YES",
            Focus::Consent if state.archive_save.is_some() => "确认本地存档 · 手动输入 YES",
            Focus::Consent if state.choosing_question() => "输入问答编号 · 仅复制到新草稿",
            Focus::Consent => "确认远程发送",
            _ if state.browsing_archives() => "只读存档 · /history 返回对话",
            Focus::Editor if state.page == super::THEME => "主题设置",
            _ => HINTS[state.page],
        };
        let border =
            if state.focus == Focus::Consent && (state.page == 1 || state.removal.is_some()) {
                colors.danger
            } else if active {
                colors.accent
            } else {
                colors.muted
            };
        let field = Block::bordered()
            .title(format!("  {hint}  "))
            .border_style(Style::default().fg(border));
        let inside = field.inner(entry);
        frame.render_widget(field, entry);
        let (column, row) = if let Some(rows) = rows {
            let first = rows.first(inside.height);
            let lines = rows
                .ranges
                .iter()
                .skip(first)
                .take(usize::from(inside.height))
                .map(|range| Line::raw(&state.text()[range.clone()]))
                .collect::<Vec<_>>();
            frame.render_widget(Paragraph::new(lines).fg(colors.ink), inside);
            (rows.col, (rows.row - first) as u16)
        } else if let Some(number) = state.archive_number() {
            frame.render_widget(Paragraph::new(number).fg(colors.ink), inside);
            (state.cursor as u16, 0)
        } else if state.focus == Focus::Consent || state.masked_input() {
            // Even a rejected confirmation can contain a pasted credential.
            // The masks use the same byte offsets as the editor.
            let mask = "*".repeat(state.text().len());
            let (text, cursor) = visible(&mask, state.cursor.min(mask.len()), inside.width);
            frame.render_widget(Paragraph::new(text).fg(colors.ink), inside);
            (cursor, 0)
        } else {
            let (text, cursor) = visible(
                state.text(),
                state.cursor.min(state.text().len()),
                inside.width,
            );
            frame.render_widget(Paragraph::new(text).fg(colors.ink), inside);
            (cursor, 0)
        };
        if active {
            frame.set_cursor_position((inside.x + column, inside.y + row));
        }
    }
    let message = if state.notice.is_empty() {
        if let Some(reader) = &state.reader
            && state.focus == Focus::Nav
        {
            reader.hint()
        } else if state.revealing() {
            " 引用已校验，仍需人工复核   空格显示全文"
        } else if let Some(hint) = state.submit_hint() {
            hint
        } else if state.picking_model() && state.focus == Focus::Editor {
            " ↑↓ 选择  Enter 核对  Esc 返回"
        } else if state.picking_model() {
            " Enter 确认  Esc 返回原输入"
        } else if state.provider.is_some() {
            " Enter 确认   Esc 取消本次修改"
        } else if chat && state.focus == Focus::Editor {
            " Enter 发送  Ctrl+J 换行  Esc 返回"
        } else if state.focus == Focus::Editor {
            " Enter 提交   F1 帮助   Esc 返回"
        } else if state.focus == Focus::Palette {
            " ↑↓ / Tab 选择  Enter 打开  Esc 返回"
        } else if state.focus != Focus::Nav {
            " Enter 提交   Esc 返回"
        } else if matches!(state.page, 10 | super::THEME) {
            " Esc 返回"
        } else if show_editor {
            " Enter 编辑   ? 帮助   Ctrl+T 主题"
        } else {
            " ↑↓ 页面   ? 帮助   Ctrl+T 主题"
        }
    } else {
        &state.notice
    };
    let color = if state.notice.is_empty() {
        colors.muted
    } else {
        colors.notice
    };
    frame.render_widget(Paragraph::new(clean(message)).fg(color), footer);
    if state.focus == Focus::Palette {
        let matches = state.matching_pages();
        let height = (matches.len().max(1) as u16 + 2).min(main.height);
        let width = area.width.min(40);
        let popup = Rect::new(
            (area.width - width) / 2,
            main.bottom() - height,
            width,
            height,
        );
        let block = Block::bordered().title("  Enter 打开  ");
        state.palette.area = block.inner(popup);
        let mut lines = Vec::new();
        for (index, &page) in matches
            .iter()
            .enumerate()
            .skip(state.palette.first())
            .take(usize::from(state.palette.area.height))
        {
            let label = format!("{:02}  {}", page + 1, PAGES[page]);
            lines.push(if index == state.palette.selected {
                Line::from(format!("▸ {label}")).fg(colors.accent).bold()
            } else {
                Line::from(format!("  {label}"))
            });
        }
        if lines.is_empty() {
            lines.push(Line::from("无匹配页面"));
        }
        frame.render_widget(Clear, popup);
        frame.render_widget(
            Paragraph::new(lines)
                .fg(colors.ink)
                .bg(colors.panel)
                .block(block),
            popup,
        );
    }
}

#[test]
fn unicode_cursor_and_clipping() {
    assert_eq!(
        paper_text("甲\t乙\r\n丙\r丁\u{2028}戊\u{1b}\u{202e}"),
        "甲 乙\n丙\n丁\n戊"
    );
    let s = "a字🙂b";
    let (part, pos) = visible(s, s.len(), 4);
    assert_eq!(part, "🙂b");
    assert_eq!(pos as usize, part.width());
    assert_eq!(clean("a\u{1b}\u{202e}b"), "ab");
    let t = "前👩‍🔬e\u{301}字";
    let end = t.len() - "字".len();
    assert_eq!(visible(t, end, 5), ("👩‍🔬e\u{301}字", 3));
    assert_eq!(hit(t, end, 5, 1), "前".len());
    assert_eq!(hit(t, end, 5, 2), "前👩‍🔬".len());
    assert_eq!(hit(t, end, 5, 4), end);
}
#[test]
fn terminal_cells_do_not_replay_direction_controls_or_escape_characters() {
    use ratatui::{Terminal, backend::TestBackend};
    let mut screen = Screen::new(None);
    screen.body = "甲\u{061c}乙\u{202e}丙".into();
    screen.notice = "A\u{1b}B\u{2066}C".into();
    let mut term = Terminal::new(TestBackend::new(80, 24)).unwrap();
    term.draw(|frame| render(frame, &mut screen)).unwrap();
    let text = term
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|cell| cell.symbol())
        .collect::<String>();
    assert!(text.contains("ABC"));
    assert!(text.chars().all(printable));
    assert!(screen.body.contains('\u{202e}'));
    assert!(screen.notice.contains('\u{2066}'));
}

#[test]
fn narrow_and_wide_frames_preserve_drafts() {
    use ratatui::{Terminal, backend::TestBackend};
    let mut state = Screen::new(None);
    state.focus(Focus::Editor);
    state.insert("核对中文输入");
    for (w, h) in [(38, 12), (80, 24), (120, 38)] {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|frame| render(frame, &mut state)).unwrap();
        assert_eq!(state.text(), "核对中文输入");
    }
}
