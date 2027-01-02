//! Local MathML only. Treat the renderer output as untrusted XML, never HTML.
//! Validate the whole expression before creating any live nodes.
pub(super) mod spans;
#[cfg(test)]
mod tests;

use super::{Result, action, child, text};
use math_core::{LatexToMathML, MathCoreConfig, MathDisplay, MaxExpansions, TaggingStrategy};
use roxmltree::{Document as Xml, Node as XmlNode, ParsingOptions};
use std::borrow::Cow;
use web_sys::{Document, Node};

const MATHML: &str = "http://www.w3.org/1998/Math/MathML";
const MAX_BYTES: usize = 1536;
const MAX_NODES: u32 = 768;

#[derive(Debug, Clone, Copy)]
pub(super) struct Formula<'a> {
    pub raw: &'a str,
    body: &'a str,
    pub block: bool,
    quote_depth: usize,
}

fn bounded(body: &str) -> bool {
    // Count prefix operators as well as explicit groups: \sqrt\sqrt... can
    // recurse without a single brace. Forbid comments, which hide the suffix.
    let mut depth = 0usize;
    let mut operators = 0;
    let mut chars = body.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                operators += 1;
                if chars.peek().is_some_and(|x| !x.is_ascii_alphabetic()) {
                    chars.next();
                }
            }
            '{' => depth += 1,
            '}' => {
                let Some(next) = depth.checked_sub(1) else {
                    return false;
                };
                depth = next;
            }
            '^' | '_' | '&' | '[' => operators += 1,
            '%' | '#' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => return false,
            _ if c.is_control() && !matches!(c, '\n' | '\t') => return false,
            _ => {}
        }
        if depth > 12 || operators > 36 {
            return false;
        }
    }
    depth == 0
        && ![
            "\\def",
            "\\gdef",
            "\\edef",
            "\\xdef",
            "\\let",
            "\\newcommand",
            "\\renewcommand",
            "\\providecommand",
            "\\DeclareMathOperator",
            "\\label",
            "\\href",
            "\\url",
            "\\style",
            "\\color",
            "\\textcolor",
            "\\phantom",
            "\\hphantom",
            "\\vphantom",
            "\\class",
        ]
        .iter()
        .any(|s| body.contains(s))
}

fn convert(formula: Formula<'_>) -> Option<String> {
    if formula.body.len() > MAX_BYTES {
        return None;
    }
    // A quoted display can span multiple Markdown lines. Keep the quote
    // markers out of the math without changing the copied answer.
    let body = if formula.block && formula.quote_depth != 0 && formula.body.contains('\n') {
        let mut lines = formula.body.split('\n');
        let mut cleaned = lines.next()?.to_owned();
        for mut line in lines {
            for _ in 0..formula.quote_depth {
                line = line.trim_start().strip_prefix('>')?;
            }
            cleaned.push('\n');
            cleaned.push_str(line);
        }
        Cow::Owned(cleaned)
    } else {
        Cow::Borrowed(formula.body)
    };
    if !bounded(&body) {
        return None;
    }
    let config = MathCoreConfig {
        max_expansions: MaxExpansions(0),
        tags: TaggingStrategy::None,
        ..Default::default()
    };
    let mode = if formula.block {
        MathDisplay::Block
    } else {
        MathDisplay::Inline
    };
    let rendered = LatexToMathML::new(config, vec![])
        .ok()?
        .convert_with_local_state(&body, mode)
        .ok()?;
    if rendered.warnings.has_any() || rendered.mathml.len() > 32768 {
        return None;
    }
    // These two HTML named entities are emitted for operator semantics.
    Some(
        rendered
            .mathml
            .replace("&ApplyFunction;", "\u{2061}")
            .replace("&InvisibleTimes;", "\u{2062}"),
    )
}

fn attr(name: &str, value: &str) -> bool {
    match name {
        "display" => value == "block",
        "mathvariant" => value == "normal",
        "scriptlevel" => matches!(value, "0" | "1" | "2"),
        "accent" | "accentunder" | "stretchy" | "displaystyle" | "symmetric" | "largeop"
        | "movablelimits" => matches!(value, "true" | "false"),
        "width" | "lspace" | "rspace" | "minsize" | "maxsize" | "linethickness" => {
            value == "0"
                || value
                    .strip_suffix("em")
                    .and_then(|n| n.parse::<f32>().ok())
                    .is_some_and(|n| (0.0..=4.0).contains(&n))
        }
        _ => false,
    }
}

// Translate the renderer's fixed cases/aligned table layout to local classes.
// No CSS string, even from this renderer, is ever assigned to the DOM.
fn attribute<'a>(tag: &str, name: &'a str, value: &'a str) -> Option<(&'a str, &'a str)> {
    if tag == "mtd" && name == "style" {
        let class = match value {
            "text-align: right;justify-items: end;padding-right: 0;" => "math-right",
            "text-align: left;justify-items: start;padding-left: 0;" => "math-left",
            "text-align: left;justify-items: start;padding-right: 0;" => "math-case",
            "text-align: left;justify-items: start;padding-right: 0;padding-left:1em;" => {
                "math-condition"
            }
            _ => return None,
        };
        return Some(("class", class));
    }
    attr(name, value).then_some((name, value))
}

fn validated(output: &str) -> Option<Xml<'_>> {
    let xml = Xml::parse_with_options(
        output,
        ParsingOptions {
            nodes_limit: MAX_NODES,
            ..Default::default()
        },
    )
    .ok()?;
    if !xml.root_element().has_tag_name("math") {
        return None;
    }
    let mut visible = false;
    for n in xml.descendants().skip(1) {
        if n.is_text() {
            visible |= !n.text()?.trim().is_empty();
            continue;
        }
        if !n.is_element() || n.namespaces().next().is_some() || n.ancestors().nth(24).is_some() {
            return None;
        }
        if !matches!(
            n.tag_name().name(),
            "math"
                | "mi"
                | "mn"
                | "mo"
                | "mtext"
                | "mrow"
                | "msub"
                | "msup"
                | "msubsup"
                | "munder"
                | "mover"
                | "munderover"
                | "mfrac"
                | "msqrt"
                | "mroot"
                | "mspace"
                | "mtable"
                | "mtr"
                | "mtd"
        ) {
            return None;
        }
        if n.attributes().any(|a| {
            a.namespace().is_some() || attribute(n.tag_name().name(), a.name(), a.value()).is_none()
        }) {
            return None;
        }
    }
    visible.then_some(xml)
}

fn append(doc: &Document, parent: &Node, node: XmlNode<'_, '_>) -> Result<()> {
    if node.is_text() {
        return text(doc, parent, node.text().unwrap_or_default());
    }
    let element = doc.create_element_ns(Some(MATHML), node.tag_name().name())?;
    for a in node.attributes() {
        if let Some((name, value)) = attribute(node.tag_name().name(), a.name(), a.value()) {
            element.set_attribute(name, value)?;
        }
    }
    for n in node.children() {
        append(doc, &element, n)?;
    }
    parent.append_child(&element)?;
    Ok(())
}

pub(super) fn render(
    doc: &Document,
    parent: &Node,
    formula: Formula<'_>,
    budget: &mut usize,
) -> Result<()> {
    let output = convert(formula);
    let Some(xml) = output.as_deref().and_then(validated) else {
        return literal(doc, parent, formula.raw);
    };
    let cost = xml.descendants().count() + 6;
    if cost > *budget {
        return literal(doc, parent, formula.raw);
    }
    *budget -= cost;
    let class = if formula.block {
        "chat-math chat-math-block"
    } else {
        "chat-math"
    };
    let frame = child(doc, parent, "span", &[("class", class)])?;
    let view = child(
        doc,
        &frame,
        "span",
        &[("class", "chat-math-view"), ("dir", "ltr")],
    )?;
    if formula.block || formula.raw.len() > 64 {
        view.set_attribute("tabindex", "0")?;
        view.set_attribute("role", "region")?;
        view.set_attribute("aria-label", "数学公式")?;
    }
    append(doc, &view, xml.root_element())?;
    child(doc, &frame, "span", &[("class", "chat-math-source")])?
        .set_text_content(Some(formula.raw));
    action(doc, &frame, "copy-math", "复制公式")
}

fn literal(doc: &Document, parent: &Node, raw: &str) -> Result<()> {
    child(doc, parent, "span", &[("class", "chat-literal")])?.set_text_content(Some(raw));
    Ok(())
}
