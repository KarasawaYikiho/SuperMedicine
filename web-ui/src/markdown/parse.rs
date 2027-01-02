//! Emit a short allow-list of DOM operations, never an HTML serialization.
use super::{math, resources, tables};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::ops::Range;

pub(super) enum Op<'a> {
    Open(&'static str, &'a [(&'static str, &'a str)]),
    Close,
    Text(&'a str),
    Math(math::Formula<'a>),
    Code(&'a str),
    Block(&'a str, &'a str),
    Link(&'a str, &'a str),
    Image(&'a str, &'a str),
    Break,
    Rule,
    Task(bool),
}
fn plain<'a>(events: &mut impl Iterator<Item = (Event<'a>, Range<usize>)>) -> String {
    let mut depth = 0;
    let mut text = String::new();
    for (event, _) in events {
        match event {
            Event::Start(_) => depth += 1,
            Event::End(_) if depth == 0 => break,
            Event::End(_) => depth -= 1,
            Event::Text(s) | Event::Code(s) | Event::Html(s) | Event::InlineHtml(s) => {
                text.push_str(&s)
            }
            Event::SoftBreak | Event::HardBreak => text.push('\n'),
            _ => (),
        }
    }
    text
}

/// Index readable content, leaving embedded files and link destinations out
/// of the search text. The original Markdown stays intact for copy and export.
pub fn plain_text(source: &str) -> String {
    let mut text = String::new();
    let mut events = Parser::new_ext(
        source,
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH,
    )
    .into_offset_iter();
    while let Some((event, _)) = events.next() {
        match event {
            Event::Start(Tag::Image { .. }) => {
                let alt = plain(&mut events);
                text.push_str(" [图片");
                if !alt.trim().is_empty() {
                    text.push_str(" · ");
                    text.push_str(alt.trim());
                }
                text.push_str("] ");
            }
            Event::Text(s) | Event::Code(s) => text.push_str(&s),
            Event::Html(raw) | Event::InlineHtml(raw) => {
                if let Some((_, alt)) = resources::inline_image(&raw) {
                    text.push_str(" [图片");
                    if !alt.trim().is_empty() {
                        text.push_str(" · ");
                        text.push_str(alt.trim());
                    }
                    text.push_str("] ");
                } else if !raw.contains("base64,") {
                    text.push_str(&raw);
                }
            }
            Event::SoftBreak
            | Event::HardBreak
            | Event::Rule
            | Event::End(
                TagEnd::Paragraph
                | TagEnd::Heading(_)
                | TagEnd::Item
                | TagEnd::TableCell
                | TagEnd::CodeBlock,
            ) => text.push(' '),
            _ => {}
        }
    }
    text.split_whitespace()
        .map(|piece| {
            if piece.contains("base64,") {
                "[图片]"
            } else {
                piece
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}
/// False means a protected expression moved outside a text event (for
/// example, after GFM reinterpreted a row). Discard the detached fragment.
pub(super) fn walk<E>(
    input: &str,
    mut emit: impl FnMut(Op<'_>) -> Result<(), E>,
) -> Result<bool, E> {
    use Op::*;
    let prepared = math::spans::Spans::new(input);
    let source = tables::prepare(&prepared.source);
    let mut formulas = prepared.indexed(&source).peekable();
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut events = Parser::new_ext(&source, options).into_offset_iter();
    let mut columns = Vec::new();
    let mut col = 0;
    let mut head = false;
    while let Some((event, range)) = events.next() {
        match event {
            Event::Start(tag) => match tag {
                Tag::CodeBlock(kind) => {
                    let lang = match &kind {
                        CodeBlockKind::Fenced(s) => s.split_whitespace().next().unwrap_or_default(),
                        CodeBlockKind::Indented => "",
                    };
                    let text = plain(&mut events);
                    emit(Block(lang, text.strip_suffix('\n').unwrap_or(&text)))?;
                }
                Tag::Link { dest_url, .. } => {
                    let label = plain(&mut events);
                    if resources::web_address(&dest_url) {
                        emit(Link(&label, &dest_url))?;
                    } else {
                        emit(Text(&source[range]))?;
                    }
                }
                Tag::Image { dest_url, .. } => {
                    let alt = plain(&mut events);
                    if alt.chars().count() <= 300 && resources::raster(&dest_url) {
                        emit(Image(&dest_url, &alt))?;
                    } else {
                        emit(Text(&source[range]))?;
                    }
                }
                Tag::Heading { level, .. } => {
                    emit(Open("h4", &[("aria-level", &(level as u8).to_string())]))?
                }
                Tag::Paragraph => emit(Open("p", &[]))?,
                Tag::BlockQuote(_) => emit(Open("blockquote", &[]))?,
                Tag::List(Some(n)) => emit(Open("ol", &[("start", &n.to_string())]))?,
                Tag::List(None) => emit(Open("ul", &[]))?,
                Tag::Item => emit(Open("li", &[]))?,
                Tag::Strong => emit(Open("strong", &[]))?,
                Tag::Emphasis => emit(Open("em", &[]))?,
                Tag::Strikethrough => emit(Open("del", &[]))?,
                Tag::Table(align) => {
                    columns = align;
                    emit(Open(
                        "div",
                        &[
                            ("class", "chat-table"),
                            ("tabindex", "0"),
                            ("role", "region"),
                            ("aria-label", "回答表格"),
                        ],
                    ))?;
                    emit(Open("table", &[]))?;
                }
                Tag::TableHead => {
                    head = true;
                    col = 0;
                    emit(Open("thead", &[]))?;
                    emit(Open("tr", &[]))?;
                }
                Tag::TableRow => {
                    col = 0;
                    emit(Open("tr", &[]))?;
                }
                Tag::TableCell => {
                    let align = match columns.get(col) {
                        Some(Alignment::Center) => "center",
                        Some(Alignment::Right) => "right",
                        _ => "left",
                    };
                    col += 1;
                    if head {
                        emit(Open("th", &[("scope", "col"), ("data-align", align)]))?;
                    } else {
                        emit(Open("td", &[("data-align", align)]))?;
                    }
                }
                Tag::HtmlBlock => emit(Open("div", &[("class", "chat-literal")]))?,
                _ => emit(Open("span", &[]))?,
            },
            Event::End(TagEnd::TableHead) => {
                head = false;
                emit(Close)?;
                emit(Close)?;
                emit(Open("tbody", &[]))?;
            }
            Event::End(TagEnd::Table) => {
                emit(Close)?;
                emit(Close)?;
                emit(Close)?;
            }
            Event::End(_) => emit(Close)?,
            Event::Text(s) => math::spans::split(&source, range, &s, &mut formulas, &mut emit)?,
            Event::Code(s) => emit(Code(&s))?,
            Event::SoftBreak | Event::HardBreak => emit(Break)?,
            Event::Rule => emit(Rule)?,
            Event::TaskListMarker(done) => emit(Task(done))?,
            Event::Html(raw) | Event::InlineHtml(raw) => {
                if let Some((src, alt)) = resources::inline_image(&raw) {
                    emit(Image(src, alt))?;
                } else {
                    emit(Text(&raw))?;
                }
            }
            _ => emit(Text(&source[range]))?,
        }
    }
    Ok(formulas.next().is_none())
}
