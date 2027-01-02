use super::{
    StreamState,
    parse::{self, Op},
    resources, sections,
};
use std::convert::Infallible;

#[test]
fn conversation_search_keeps_image_labels_but_omits_links_and_payloads() {
    let source = "## 结果\n\n![趋势图](data:image/png;base64,iVBORw0KGgo=) [原文](https://example.org)\n\n正文";
    assert_eq!(parse::plain_text(source), "结果 [图片 · 趋势图] 原文 正文");
    let html = r#"<img src="data:image/png;base64,iVBORw0KGgo=" alt="示例"/>"#;
    assert_eq!(parse::plain_text(html), "[图片 · 示例]");
    assert!(!parse::plain_text("data:image/png;base64,ABCDEF").contains("ABCDEF"));
}

#[derive(Default, Debug)]
struct View {
    elements: Vec<String>,
    plain: String,
    code: Vec<(String, String)>,
    urls: Vec<String>,
    images: Vec<(String, String)>,
    align: Vec<String>,
}
fn view(raw: &str) -> View {
    let mut result = View::default();
    let mut depth = 0usize;
    parse::walk(&sections::normalize(raw), |op| {
        match op {
            Op::Open(tag, attrs) => {
                depth += 1;
                result.elements.push(tag.to_string());
                assert!(!matches!(
                    tag,
                    "script" | "svg" | "a" | "iframe" | "form" | "img" | "style"
                ));
                for &(key, value) in attrs {
                    assert!(matches!(
                        key,
                        "class"
                            | "scope"
                            | "tabindex"
                            | "role"
                            | "aria-label"
                            | "aria-level"
                            | "start"
                            | "data-align"
                    ));
                    if key == "data-align" {
                        result.align.push(value.to_string());
                    }
                }
            }
            Op::Close => depth = depth.checked_sub(1).expect("unbalanced tags"),
            Op::Text(s) | Op::Code(s) => result.plain.push_str(s),
            Op::Block(lang, s) => result.code.push((lang.to_string(), s.to_string())),
            Op::Link(_, url) => result.urls.push(url.to_string()),
            Op::Image(src, alt) => result.images.push((src.to_string(), alt.to_string())),
            _ => (),
        }
        Ok::<(), Infallible>(())
    })
    .unwrap();
    assert_eq!(depth, 0);
    result
}

#[test]
fn code_is_literal_and_preserves_blank_lines() {
    let literal = "```\n## 分析\n<script>blocked()</script>\n## 结论\n\tprint('中文')  \n```\n";
    for fence in ["~~~~", "````"] {
        let input = format!(
            "{fence} python title\n{literal}\n{fence}{}\n后续",
            &fence[..1]
        );
        let result = view(&input.replace('\n', "\r\n"));
        assert_eq!(result.code, [("python".to_string(), literal.to_string())]);
        assert_eq!(result.plain, "后续");
        assert!(sections::split(&input).iter().all(|s| s.summary.is_none()));
    }
    assert_eq!(
        view("~~~r\nx <- 1\n~~~ trailing\n```").code[0].1,
        "x <- 1\n~~~ trailing\n```"
    );
    assert_eq!(
        view("```text\nA | B\n---|---\n变 | `x|y`\n```").code[0].1,
        "A | B\n---|---\n变 | `x|y`"
    );
}
#[test]
fn cells_align_without_eating_literal_pipes_or_later_paragraphs() {
    let result = view(
        "| 名称 | 值 | 分组 |\n| :--- | ---: | :---: |\n| 甲\\|乙 | `x|y` | ``a`b|c`` |\n后一段 | 继续\n\n> **引文**和~~勘误~~",
    );
    for expected in [
        "table",
        "thead",
        "tbody",
        "th",
        "td",
        "blockquote",
        "strong",
        "del",
    ] {
        assert!(result.elements.iter().any(|s| s == expected), "{result:?}");
    }
    assert_eq!(
        result.align,
        ["left", "right", "center", "left", "right", "center"]
    );
    assert!(
        result.plain.contains("甲|乙x|ya`b|c后一段 | 继续"),
        "{result:?}"
    );
    let result = view("A|B\n---|---\na|b|extra\n结束");
    assert!(result.plain.contains("a|b|extra"));
    assert!(result.plain.contains("结束"));
    assert_eq!(
        view("路径 | 符号\n---|---\n`\\\\server\\share` | 甲\\|乙").plain,
        "路径符号\\\\server\\share甲|乙"
    );
}
const PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
#[test]
fn only_verified_inline_raster_uris_are_image_sources() {
    for value in [
        format!("![原图]({PNG})"),
        format!("<img src=\"{PNG}\" alt=\"原图\">"),
    ] {
        assert_eq!(view(&value).images, [(PNG.to_string(), "原图".to_string())]);
    }
    for value in [
        format!("<img src=\"{PNG}\" onerror=\"alert(1)\">"),
        format!("`![example]({PNG})`"),
        "![test](https://example.invalid/a.png)".into(),
        "![test](data:image/svg+xml;base64,PHN2Zz4=)".into(),
        "![test](data:image/png;base64,ZmFrZQ==)".into(),
        "![test](file:///C:/a.png)".into(),
        "<script>alert(1)</script><iframe src='data:text/html,hi'>".into(),
    ] {
        let result = view(&value);
        assert!(result.images.is_empty() && result.urls.is_empty());
        assert!(!result.plain.is_empty());
    }
    assert!(!resources::raster(&format!("{PNG}{}", "A".repeat(350_000))));
    assert!(!resources::raster("data:image/jpeg;base64,iVBORw0KGgo="));
}
#[test]
fn links_are_copy_only_and_credentials_or_controls_are_inert() {
    let doi = "https://doi.org/10.0000/abc(2025)1?lang=zh&item=2#图";
    assert_eq!(view(&format!("见[原文]({doi})。")).urls, [doi]);
    for value in [
        "javascript:alert(1)",
        "file:///private",
        "//example.invalid",
        "data:text/html,hi",
        "https://user:pass@example.invalid/",
        "https://example.invalid/\u{202e}exe",
    ] {
        let s = format!("[原文]({value})");
        let result = view(&s);
        assert!(result.urls.is_empty());
        assert_eq!(result.plain, s);
    }
}
#[test]
fn analysis_needs_visible_conclusion_and_never_hides_warnings() {
    for value in [
        "## 分析过程\n资料对照 [1]\n## 结论\n在五月。\n## 局限性\n样本少。",
        "**分析**：资料对照 [1]\n**最终答案**：在五月。",
        "**分析：**资料对照 [1]\n**最终答案：**在五月。",
    ] {
        let parts = sections::split(value);
        assert!(parts[0].summary.is_some());
        assert_eq!(parts[0].text.trim(), "资料对照 [1]");
        assert!(parts[1].text.contains("在五月。"));
    }
    for value in [
        "## 分析\n完整回答",
        "## 分析\n材料\n## 结论",
        "**分析**：风险尚未排除。\n**结论**：需复核。",
        "## 分析\n> 1. **注意事项**：需复核。\n## 结论\n是。",
        "## 分析\n|项目|**风险**|\n|---|---|\n|甲|需复核|\n## 结论\n待核实。",
        "## 结论\n是。\n## 讨论\n待查。\n\n部分引用未在检索来源中找到。",
    ] {
        let parts = sections::split(value);
        assert!(parts.iter().all(|s| s.summary.is_none()), "{value}");
        assert_eq!(parts[0].text, value);
    }
}
#[test]
fn streamed_image_marker_and_base64_can_cross_delta_boundaries() {
    let mut state = StreamState::default();
    assert!(!state.suppress("五月🧪 **回答**\n![图](DaTA:IM"));
    assert!(state.suppress("AGE/png;base64,"));
    let mut state = StreamState::default();
    for _ in 0..3 {
        assert!(!state.suppress(&"a".repeat(50)));
    }
    assert!(state.suppress(&"a".repeat(30)));
    let mut state = StreamState::default();
    assert!(!state.suppress(&"ordinary words ".repeat(500)));
}
