//! Reserve complete expressions before GFM can split their pipes or emphasis.
//! Only start in CommonMark text, never in code, link destinations or HTML.
//! Use one inert text marker per span, keyed by its actual source offset. A
//! character reference in the answer must never select another expression.
use super::Formula;
use pulldown_cmark::{Event, Parser, Tag, TagEnd};
use std::{borrow::Cow, ops::Range};

const MARK: char = '\u{fffc}';
const MAX_SPANS: usize = 128;
const MAX_ATTEMPTS: usize = 1024;

fn escaped(s: &str, index: usize) -> bool {
    s.as_bytes()[..index]
        .iter()
        .rev()
        .take_while(|&&b| b == b'\\')
        .count()
        % 2
        == 1
}

fn candidate(s: &str, quote_depth: usize) -> Option<Formula<'_>> {
    let (open, close, block) = if s.starts_with("$$") {
        ("$$", "$$", true)
    } else if s.starts_with('$') {
        ("$", "$", false)
    } else if s.starts_with(r"\(") {
        (r"\(", r"\)", false)
    } else if s.starts_with(r"\[") {
        (r"\[", r"\]", true)
    } else {
        return None;
    };
    let rest = &s[open.len()..];
    if block && rest.starts_with('$') {
        return None;
    }
    if open == "$" && rest.starts_with(char::is_whitespace) {
        return None;
    }
    // Bound lookahead even for repeated unmatched openers.
    let window = &rest[..rest.floor_char_boundary(4096.min(rest.len()))];
    let (end, _) = window
        .match_indices(close)
        .find(|(i, _)| !escaped(rest, *i))?;
    let body = &rest[..end];
    let after = &rest[end + close.len()..];
    if body.trim().is_empty()
        || body.contains("\n\n")
        || body.contains('`')
        || (!block && body.contains('\n'))
    {
        return None;
    }
    if open == "$" {
        if body.ends_with(char::is_whitespace)
            || after.starts_with(|c: char| c.is_ascii_digit())
            || after == "$"
        {
            return None;
        }
        // "$5，$x$", "$10–$20" and "$5 and $10" are not paired delimiters.
        if body.starts_with(|c: char| c.is_ascii_digit())
            && (body.contains(|c: char| c.is_whitespace() || !c.is_ascii())
                || body.ends_with([',', '.', ':', ';', '!', '?']))
            && !body.contains(['+', '=', '^', '_', '*', '/', '\\', '<', '>'])
        {
            return None;
        }
    }
    Some(Formula {
        raw: &s[..open.len() + end + close.len()],
        body,
        block,
        quote_depth,
    })
}

pub(in crate::markdown) struct Spans<'a> {
    pub(in crate::markdown) source: Cow<'a, str>,
    formulas: Vec<Formula<'a>>,
}

impl<'a> Spans<'a> {
    pub(in crate::markdown) fn new(input: &'a str) -> Self {
        let mut masked = String::new();
        let mut formulas = Vec::new();
        let mut last = 0;
        if !input.contains(MARK)
            && (input.contains('$') || input.contains(r"\(") || input.contains(r"\["))
        {
            let mut events = Parser::new(input).into_offset_iter();
            let mut attempts = 0;
            let mut quote_depth = 0;
            let mut container_end = input.len();
            while let Some((event, range)) = events.next() {
                match event {
                    Event::Start(Tag::BlockQuote(_)) => quote_depth += 1,
                    Event::End(TagEnd::BlockQuote(_)) => quote_depth -= 1,
                    Event::Start(Tag::Paragraph | Tag::Item | Tag::Heading { .. }) => {
                        container_end = range.end
                    }
                    Event::Start(
                        tag @ (Tag::Link { .. } | Tag::Image { .. } | Tag::CodeBlock(_)),
                    ) => {
                        let end = tag.to_end();
                        events.find(|(e, _)| *e == Event::End(end));
                    }
                    Event::Text(_) => {
                        // CommonMark omits an escaping backslash from text offsets.
                        let start = if range.start > 0 && input.as_bytes()[range.start - 1] == b'\\'
                        {
                            range.start - 1
                        } else {
                            range.start
                        };
                        for (offset, _) in input[start..range.end].match_indices(['$', '\\']) {
                            let i = start + offset;
                            if i < last
                                || (i > last
                                    && input.as_bytes()[i] == b'$'
                                    && input.as_bytes()[i - 1] == b'$'
                                    && !escaped(input, i - 1))
                                || (input.as_bytes()[i] == b'\\'
                                    && !matches!(input.as_bytes().get(i + 1), Some(b'(' | b'[')))
                                || escaped(input, i)
                            {
                                continue;
                            }
                            attempts += 1;
                            if attempts > MAX_ATTEMPTS {
                                break;
                            }
                            let end = container_end.max(range.end);
                            let Some(formula) = candidate(&input[i..end], quote_depth) else {
                                continue;
                            };
                            masked.push_str(&input[last..i]);
                            masked.push(MARK);
                            last = i + formula.raw.len();
                            formulas.push(formula);
                            if formulas.len() >= MAX_SPANS {
                                break;
                            }
                        }
                    }
                    _ => {}
                }
                if formulas.len() >= MAX_SPANS || attempts > MAX_ATTEMPTS {
                    break;
                }
            }
        }
        let source = if formulas.is_empty() {
            Cow::Borrowed(input)
        } else {
            masked.push_str(&input[last..]);
            Cow::Owned(masked)
        };
        Self { source, formulas }
    }

    pub(in crate::markdown) fn indexed<'s>(
        &'s self,
        source: &'s str,
    ) -> impl Iterator<Item = (usize, Formula<'a>)> + 's {
        source
            .match_indices(MARK)
            .map(|(i, _)| i)
            .zip(self.formulas.iter().copied())
    }
}

pub(in crate::markdown) fn split<'a, E>(
    source: &str,
    range: Range<usize>,
    value: &str,
    spans: &mut std::iter::Peekable<impl Iterator<Item = (usize, Formula<'a>)>>,
    mut emit: impl FnMut(super::super::Op<'_>) -> Result<(), E>,
) -> Result<(), E> {
    use super::super::Op;
    if !value.contains(MARK) || &source[range.clone()] != value {
        return emit(Op::Text(value));
    }
    let mut last = range.start;
    while let Some(&(i, formula)) = spans.peek() {
        if i < range.start || i >= range.end {
            break;
        }
        if last < i {
            emit(Op::Text(&source[last..i]))?;
        }
        emit(Op::Math(formula))?;
        spans.next();
        last = i + MARK.len_utf8();
    }
    if last < range.end {
        emit(Op::Text(&source[last..range.end]))?;
    }
    Ok(())
}
