use super::{Focus, HINTS, PAGES, Screen};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Clear, Paragraph, Wrap},
};
use std::collections::VecDeque;
use unicode_width::UnicodeWidthStr;
const INK: Color = Color::Rgb(226, 239, 237);
const MUTED: Color = Color::Rgb(146, 173, 172);
const ACCENT: Color = Color::Rgb(114, 224, 195);
const PANEL: Color = Color::Rgb(22, 40, 42);
const BG: Color = Color::Rgb(15, 27, 30);

pub(super) fn printable(c: char) -> bool {
    !c.is_control()
        && !matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}
fn clean(s: &str) -> String {
    s.chars().filter(|&c| c == '\n' || printable(c)).collect()
}

// Use the exact same graphemes as Paragraph. Byte offsets remain valid for
// String::replace_range, including after a paste joins two grapheme clusters.
pub(super) fn caret(text: &str, offset: usize) -> (usize, usize, usize) {
    let span = Span::raw(text);
    let (mut previous, mut start) = (0, 0);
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
    (previous, start, start)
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
    frame.render_widget(Block::new().bg(BG).fg(INK), area);
    if area.width < 38 || area.height < 12 {
        state.nav_width = 0;
        state.nav_rows = 0;
        state.editor_width = 0;
        state.editor_y = 0;
        frame.render_widget(
            Paragraph::new("请扩大终端窗口\nCtrl+C 退出").fg(ACCENT),
            area,
        );
        return;
    }
    let [top, main, entry, footer] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(4),
        Constraint::Length(3),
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
            Span::styled("  ▟ SuperMedicine  ", Style::default().fg(ACCENT).bold()),
            Span::styled(
                format!("  /  {}", clean(current)),
                Style::default().fg(MUTED),
            ),
        ]))
        .bg(PANEL),
        top,
    );
    if nav.width > 0 {
        let count = nav.height.saturating_sub(2) as usize;
        state.nav_first = (state.page + 1).saturating_sub(count);
        state.nav_rows = count.min(PAGES.len() - state.nav_first);
        let mut items = vec![Line::from("  导航").fg(MUTED)];
        for (i, page) in PAGES.iter().enumerate().skip(state.nav_first).take(count) {
            let line = Line::from(format!("  {:02}  {page}", i + 1));
            items.push(if i == state.page {
                line.bold().fg(ACCENT).bg(PANEL)
            } else {
                line.fg(INK)
            });
        }
        frame.render_widget(Paragraph::new(items), nav);
    }
    let block = Block::bordered()
        .title(format!("  {}  ", PAGES[state.page]))
        .border_style(Style::default().fg(MUTED));
    let inner = block.inner(doc);
    frame.render_widget(block, doc);
    let body = Paragraph::new(clean(&state.body))
        .wrap(Wrap { trim: false })
        .fg(INK);
    state.max_scroll = body
        .line_count(inner.width)
        .saturating_sub(inner.height as usize)
        .min(u16::MAX as usize) as u16;
    state.scroll = state.scroll.min(state.max_scroll);
    frame.render_widget(body.scroll((state.scroll, 0)), inner);

    let active = state.focus != Focus::Nav && state.task.is_none();
    let hint = match state.focus {
        Focus::Palette => "搜索页面",
        Focus::Consent if state.page == 1 => "确认永久删除 · 手动输入完整 ID",
        Focus::Consent => "确认远程发送",
        _ => HINTS[state.page],
    };
    let border = if state.focus == Focus::Consent && state.page == 1 {
        Color::LightRed
    } else if active {
        ACCENT
    } else {
        MUTED
    };
    let field = Block::bordered()
        .title(format!("  {hint}  "))
        .border_style(Style::default().fg(border));
    let inside = field.inner(entry);
    state.editor_y = inside.y;
    state.editor_width = inside.width;
    frame.render_widget(field, entry);
    let (text, cursor) = visible(
        state.text(),
        state.cursor.min(state.text().len()),
        inside.width,
    );
    frame.render_widget(Paragraph::new(text).fg(INK), inside);
    if active {
        frame.set_cursor_position((inside.x + cursor, inside.y));
    }
    let message = if state.notice.is_empty() {
        if state.focus == Focus::Nav {
            " ↑↓ 页面   Tab 编辑   Ctrl+K 搜索   ? 帮助   Q 退出"
        } else {
            " Enter 提交   Esc 返回   PgUp/PgDn 滚动   Ctrl+F 展开"
        }
    } else {
        &state.notice
    };
    let color = if state.notice.is_empty() {
        MUTED
    } else {
        Color::LightYellow
    };
    frame.render_widget(Paragraph::new(message).fg(color), footer);
    if state.focus == Focus::Palette {
        let mut lines: Vec<Line<'_>> = PAGES
            .iter()
            .filter(|s| s.contains(&state.query))
            .map(|s| Line::from(*s))
            .collect();
        if let Some(first) = lines.first_mut() {
            *first = first.clone().fg(ACCENT).bold();
        } else {
            lines.push(Line::from("无匹配页面"));
        }
        let height = (lines.len() as u16 + 2).min(main.height);
        let width = area.width.min(40);
        let popup = Rect::new(
            (area.width - width) / 2,
            main.bottom() - height,
            width,
            height,
        );
        frame.render_widget(Clear, popup);
        frame.render_widget(
            Paragraph::new(lines)
                .fg(INK)
                .bg(PANEL)
                .block(Block::bordered().title("  Enter 打开  ")),
            popup,
        );
    }
}

#[test]
fn unicode_cursor_and_clipping() {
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
