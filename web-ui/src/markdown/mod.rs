//! Safe Markdown rendering for the workspace and paper reader.
//! Pass only reviewed public text. The application delegates clicks to
//! [handle_click] and retains ownership of the original Markdown for export.
mod actions;
mod math;
mod parse;
mod resources;
mod sections;
mod tables;
#[cfg(test)]
mod tests;

pub use actions::{copy_text, handle_click};
use parse::Op;
pub use parse::plain_text;
use unicode_segmentation::UnicodeSegmentation;
use wasm_bindgen::JsValue;
use web_sys::{Document, Element, Node};

type Result<T> = std::result::Result<T, JsValue>;
fn document(target: &Element) -> Result<Document> {
    target
        .owner_document()
        .ok_or_else(|| JsValue::from_str("找不到当前文档。"))
}
fn child(doc: &Document, parent: &Node, tag: &str, attrs: &[(&str, &str)]) -> Result<Element> {
    let el = doc.create_element(tag)?;
    for &(key, value) in attrs {
        el.set_attribute(key, value)?;
    }
    parent.append_child(&el)?;
    Ok(el)
}
fn text(doc: &Document, parent: &Node, value: &str) -> Result<()> {
    parent.append_child(&doc.create_text_node(value))?;
    Ok(())
}
fn action(doc: &Document, parent: &Node, kind: &str, label: &str) -> Result<()> {
    let button = child(
        doc,
        parent,
        "button",
        &[
            ("type", "button"),
            ("class", "context-action"),
            ("data-sm-md-action", kind),
        ],
    )?;
    if kind == "copy-math" {
        button.set_attribute("title", "复制公式原文")?;
    }
    if kind == "wrap" {
        button.set_attribute("aria-pressed", "false")?;
    } else {
        button.set_attribute("aria-live", "polite")?;
    }
    button.set_text_content(Some(label));
    Ok(())
}
fn code_block(doc: &Document, parent: &Node, language: &str, body: &str) -> Result<()> {
    let frame = child(doc, parent, "div", &[("class", "chat-code")])?;
    let head = child(doc, &frame, "div", &[("class", "chat-code-head")])?;
    let language = if language.is_empty() {
        "纯文本".to_owned()
    } else {
        language.chars().take(36).collect()
    };
    child(doc, &head, "bdi", &[])?.set_text_content(Some(&language));
    action(doc, &head, "copy-code", "复制代码")?;
    action(doc, &head, "wrap", "自动换行")?;
    let pre = child(
        doc,
        &frame,
        "pre",
        &[
            ("tabindex", "0"),
            ("role", "region"),
            ("aria-label", &format!("{language} 代码")),
        ],
    )?;
    child(doc, &pre, "code", &[])?.set_text_content(Some(body));
    Ok(())
}
fn web_link(doc: &Document, parent: &Node, label: &str, url: &str) -> Result<()> {
    if web_sys::Url::new(url).is_err() {
        return text(doc, parent, &format!("[{label}]({url})"));
    }
    let link = child(doc, parent, "span", &[("class", "chat-link")])?;
    if label != url && !label.is_empty() {
        text(doc, &link, label)?;
        text(doc, &link, " ")?;
    }
    child(doc, &link, "bdi", &[("dir", "ltr")])?.set_text_content(Some(url));
    text(doc, &link, " ")?;
    action(doc, &link, "copy-url", "复制链接")
}

// Split a bounded prefix into whole graphemes; a long message never allocates
// an animation or a callback per character.
struct Reveal {
    count: usize,
    batch: usize,
}
impl Reveal {
    fn phrase(&mut self, doc: &Document, parent: &Node, mut body: &str) -> Result<()> {
        while self.count < 36 && !body.is_empty() {
            let end = body
                .grapheme_indices(true)
                .nth(self.batch)
                .map_or(body.len(), |(i, _)| i);
            let delay = format!("animation-delay:{}ms", self.count * 12);
            child(
                doc,
                parent,
                "span",
                &[("class", "chat-phrase"), ("style", &delay)],
            )?
            .set_text_content(Some(&body[..end]));
            body = &body[end..];
            self.count += 1;
        }
        if !body.is_empty() {
            text(doc, parent, body)?;
        }
        Ok(())
    }
}
fn body(
    doc: &Document,
    parent: &Node,
    source: &str,
    mut reveal: Option<&mut Reveal>,
    budget: &mut usize,
) -> Result<()> {
    let mut stack = vec![parent.clone()];
    let mut table = false;
    let complete = parse::walk(source, |op| {
        if *budget == 0 || stack.len() > 128 {
            *budget = 0;
            return Err(JsValue::UNDEFINED);
        }
        *budget -= 1;
        let target = stack
            .last()
            .ok_or_else(|| JsValue::from_str("无法显示此段文字。"))?;
        match op {
            Op::Open(tag, attrs) => {
                if tag == "table" {
                    table = true;
                }
                let element = child(doc, target, tag, attrs)?;
                stack.push(element.into());
            }
            Op::Close => {
                if table && target.node_name() == "TABLE" {
                    table = false;
                }
                stack.pop();
            }
            Op::Text(value) => {
                if !table
                    && !value.trim().is_empty()
                    && let Some(animation) = reveal.as_deref_mut()
                {
                    animation.phrase(doc, target, value)?;
                } else {
                    text(doc, target, value)?;
                }
            }
            Op::Math(formula) => math::render(doc, target, formula, budget)?,
            Op::Code(value) => child(doc, target, "code", &[])?.set_text_content(Some(value)),
            Op::Block(language, code) => code_block(doc, target, language, code)?,
            Op::Link(label, url) => web_link(doc, target, label, url)?,
            Op::Image(src, alt) => {
                let alt = if alt.is_empty() {
                    "回答中的图片"
                } else {
                    alt
                };
                child(
                    doc,
                    target,
                    "img",
                    &[
                        ("class", "chat-image"),
                        ("loading", "lazy"),
                        ("decoding", "async"),
                        ("referrerpolicy", "no-referrer"),
                        ("alt", alt),
                        ("src", src),
                    ],
                )?;
            }
            Op::Break => {
                child(doc, target, "br", &[])?;
            }
            Op::Rule => {
                child(doc, target, "hr", &[])?;
            }
            Op::Task(checked) => {
                let (mark, label) = if checked {
                    ("☑ ", "已完成")
                } else {
                    ("☐ ", "未完成")
                };
                child(
                    doc,
                    target,
                    "span",
                    &[
                        ("role", "img"),
                        ("aria-label", label),
                        ("class", "chat-task"),
                    ],
                )?
                .set_text_content(Some(mark));
            }
        }
        Ok(())
    })?;
    if !complete {
        *budget = 0;
        return Err(JsValue::UNDEFINED);
    }
    Ok(())
}

pub fn render(target: &Element, text: &str, animate: bool) -> std::result::Result<(), JsValue> {
    let doc = document(target)?;
    let root = doc.document_element();
    let animate = animate
        && !root
            .as_ref()
            .is_some_and(|el| el.has_attribute("data-still"));
    let expanded = root
        .as_ref()
        .is_some_and(|el| el.has_attribute("data-expanded"));
    let content = sections::normalize(text);
    let sections = sections::split(&content);
    let mut reveal = animate.then(|| Reveal {
        count: 0,
        batch: content.chars().take(1200).count().div_ceil(36).max(3),
    });
    let fragment = doc.create_document_fragment();
    // Guard against a pathological number of elements, without truncating or
    // exporting a modified answer. Very long plain text is still selectable.
    let mut budget = 80_000;
    for section in &sections {
        let part: Node = if let Some(label) = section.summary {
            let details = child(&doc, &fragment, "details", &[("class", "chat-analysis")])?;
            if expanded {
                details.set_attribute("open", "")?;
            }
            child(&doc, &details, "summary", &[])?.set_text_content(Some(label));
            child(&doc, &details, "div", &[("class", "chat-part chat-prose")])?.into()
        } else if sections.len() > 1 {
            child(&doc, &fragment, "div", &[("class", "chat-part chat-prose")])?.into()
        } else {
            fragment.clone().into()
        };
        let animation = if section.summary.is_some() {
            None
        } else {
            reveal.as_mut()
        };
        if let Err(e) = body(&doc, &part, section.text, animation, &mut budget) {
            if budget != 0 {
                return Err(e);
            }
            fragment.set_text_content(None);
            child(&doc, &fragment, "div", &[("class", "chat-literal")])?
                .set_text_content(Some(text));
            break;
        }
    }
    target.class_list().add_1("chat-prose")?;
    for key in ["data-sm-image-pending", "data-sm-prefix", "data-sm-run"] {
        target.remove_attribute(key)?;
    }
    if animate {
        target.set_attribute("data-sm-animate", "")?;
    } else {
        target.remove_attribute("data-sm-animate")?;
    }
    target.replace_children_with_node_1(&fragment);
    Ok(())
}

#[derive(Default)]
struct StreamState {
    prefix: usize,
    run: usize,
}
impl StreamState {
    fn suppress(&mut self, text: &str) -> bool {
        let needle = b"data:image/";
        for byte in text.bytes() {
            self.prefix = if needle.get(self.prefix) == Some(&byte.to_ascii_lowercase()) {
                self.prefix + 1
            } else {
                usize::from(byte.eq_ignore_ascii_case(&b'd'))
            };
            self.run = if byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/') {
                self.run.saturating_add(1)
            } else {
                0
            };
            if self.run >= 180 || self.prefix == needle.len() {
                return true;
            }
        }
        false
    }
}

/// Stream only visible, reviewed text. Never parse incomplete Markdown,
/// URLs, HTML attributes or partial binary images as resources.
pub fn append_delta(target: &Element, text: &str) -> std::result::Result<(), JsValue> {
    if text.is_empty() || target.has_attribute("data-sm-image-pending") {
        return Ok(());
    }
    let state = |name| {
        target
            .get_attribute(name)
            .and_then(|s| s.parse().ok())
            .unwrap_or_default()
    };
    let mut stream = StreamState {
        prefix: state("data-sm-prefix"),
        run: state("data-sm-run"),
    };
    if stream.suppress(text) {
        return target.set_attribute("data-sm-image-pending", "");
    }
    target.set_attribute("data-sm-prefix", &stream.prefix.to_string())?;
    target.set_attribute("data-sm-run", &stream.run.to_string())?;
    if target.child_element_count() > 160 {
        target.set_text_content(target.text_content().as_deref());
    }
    child(
        &document(target)?,
        target,
        "span",
        &[("class", "chat-delta")],
    )?
    .set_text_content(Some(text));
    Ok(())
}
