use super::*;
use crate::markdown::{Op, parse};
use std::convert::Infallible;

fn collect(input: &str) -> (String, Vec<(String, bool)>) {
    let mut literal = String::new();
    let mut math = Vec::new();
    let complete = parse::walk(input, |event| {
        match event {
            Op::Text(t) | Op::Code(t) | Op::Block(_, t) => literal.push_str(t),
            Op::Math(formula) => math.push((formula.raw.to_owned(), formula.block)),
            _ => {}
        }
        Ok::<_, Infallible>(())
    })
    .unwrap();
    assert!(complete, "{input}");
    (literal, math)
}

#[test]
fn formulas_keep_their_delimiters_and_copy_source() {
    let input = r"中文$x_1^2$，\(p<0.05\)，\[z=\sqrt{2}\]与$$\frac{a}{b}$$。";
    let (text, math) = collect(input);
    assert_eq!(text, "中文，，与。");
    assert_eq!(
        math,
        [
            (r"$x_1^2$".into(), false),
            (r"\(p<0.05\)".into(), false),
            (r"\[z=\sqrt{2}\]".into(), true),
            (r"$$\frac{a}{b}$$".into(), true)
        ]
    );
}

#[test]
fn ordinary_prose_dollars_code_and_links_stay_literal() {
    let input = r"价格 $20 与 $30，$x$。另有$5-$10、\$50、\$\alpha\$，代码：`$\pi$`。";
    let (text, math) = collect(input);
    assert_eq!(math, [("$x$".into(), false)]);
    assert_eq!(collect("USD $29.95,$x$").1, [("$x$".into(), false)]);
    assert!(text.contains(r"$20 与 $30，。另有$5-$10、$50、$\alpha$"));
    for literal in [
        "    $x$",
        "~~~tex\n$y$\n~~~",
        r"\\(a+b\\)",
        r"[$x$](https://example.org/$a$)",
        r"![图 $x$](bad)",
        r"$$ 未写完",
        r"没有$闭合",
        r"$$x$",
        r"$x$$",
    ] {
        assert!(collect(literal).1.is_empty(), "{literal}");
    }
}

#[test]
fn mathml_is_checked_before_dom_use() {
    for body in [
        r"x_1^2",
        r"p<0.05",
        r"\frac{\bar x-\mu}{s/\sqrt{n}}",
        r"\sum_{i=1}^n x_i",
        r"\text{样本量：} n=10",
        r"\int_0^1 \sin x \,dx",
        r"\begin{pmatrix}1&2\\3&4\end{pmatrix}",
    ] {
        let output = convert(Formula {
            raw: body,
            body,
            quote_depth: 0,
            block: true,
        })
        .unwrap();
        assert!(validated(&output).is_some(), "{output}");
    }
    for body in [
        r"\doesNotExist{z}",
        r"\href{https://example.org}{x}",
        r"\def\a{12}\a",
        r"\frac{x}",
        r"x^",
        r"1%隐藏",
        r"\color{red}x",
        r"\text{\url{file:///c:/}}",
    ] {
        let output = convert(Formula {
            raw: body,
            body,
            quote_depth: 0,
            block: false,
        });
        assert!(
            output.as_deref().and_then(validated).is_none(),
            "{body} {output:?}"
        );
    }
}

#[test]
fn table_pipes_quoted_displays_and_adjacent_expressions_stay_in_place() {
    let source = "列名|公式\n---|---\n绝对值|$|x_i|$\n\n> $$\n> y=x^2\n> $$\n\n**$a$**$b$";
    let mut nodes = Vec::new();
    let mut math = Vec::new();
    assert!(
        parse::walk(source, |op| {
            match op {
                Op::Open(name, _) => nodes.push(name),
                Op::Math(value) => {
                    let output = convert(value).unwrap();
                    assert!(validated(&output).is_some());
                    assert!(!output.contains("&gt;"));
                    math.push(value.raw.to_owned());
                }
                _ => {}
            }
            Ok::<_, Infallible>(())
        })
        .unwrap()
    );
    assert!(nodes.contains(&"table") && nodes.contains(&"blockquote") && nodes.contains(&"strong"));
    assert_eq!(math, ["$|x_i|$", "$$\n> y=x^2\n> $$", "$a$", "$b$"]);
}

#[test]
fn bounded_lookahead_and_reserved_characters_never_replace_answer_text() {
    let literal = "\u{fffc} 价格 $3 与 $6";
    assert_eq!(collect(literal), (literal.to_owned(), vec![]));
    let (text, math) = collect("&#xfffc; $x$ &#65532; $y$");
    assert_eq!(text, "\u{fffc}  \u{fffc} ");
    assert_eq!(math, [("$x$".into(), false), ("$y$".into(), false)]);
    let (text, math) = collect(&"$x$ ".repeat(400));
    assert_eq!(math.len(), 128);
    assert_eq!(text.matches("$x$").count(), 272);
    for literal in [
        "$$\n~~~latex\nx\n~~~\n$$",
        "$$\n\n### 标题\n$$",
        "$a\nb$",
        "$a $",
        "$ x$",
    ] {
        assert!(collect(literal).1.is_empty(), "{literal}");
    }
}

#[test]
fn renderer_limits_and_xml_allow_list_fail_closed() {
    for body in [
        "x".repeat(MAX_BYTES + 1),
        format!("{}x{}", "{".repeat(13), "}".repeat(13)),
        format!("{}x", r"\sqrt".repeat(37)),
        format!("x{}", "^x".repeat(99)),
    ] {
        assert!(
            convert(Formula {
                raw: &body,
                body: &body,
                block: false,
                quote_depth: 0
            })
            .is_none()
        );
    }
    for xml in [
        "<math/>",
        "<math><merror>bad</merror></math>",
        "<math><annotation-xml><script>x</script></annotation-xml></math>",
        "<math><mi onload='bad()'>x</mi></math>",
        "<math><mo href='https://example.invalid'>x</mo></math>",
        "<math><mi xmlns='other'>x</mi></math>",
        "<math><mi style='color:red'>x</mi></math>",
        "<math><mtd style='text-align: left;justify-items: start;padding-left: 0;background:url(x)'>x</mtd></math>",
        "<math><mspace width='5000em'/><mi>x</mi></math>",
        "<!DOCTYPE math [<!ENTITY a SYSTEM 'file:///secret'>]><math><mi>&a;</mi></math>",
    ] {
        assert!(validated(xml).is_none(), "{xml}");
    }
    assert!(
        validated(&format!(
            "<math>{}<mi>x</mi>{}</math>",
            "<mrow>".repeat(26),
            "</mrow>".repeat(26)
        ))
        .is_none()
    );
    assert!(validated(&format!("<math>{}</math>", "<mi>x</mi>".repeat(500))).is_none());
    for body in [
        r"\begin{aligned}y&=a\\z&=b\end{aligned}",
        r"\begin{cases}1&x>0\\0&x\le 0\end{cases}",
    ] {
        let output = convert(Formula {
            raw: body,
            body,
            block: true,
            quote_depth: 0,
        })
        .unwrap();
        let xml = validated(&output).unwrap();
        for n in xml.descendants().filter(|n| n.is_element()) {
            for a in n.attributes() {
                assert_ne!(
                    attribute(n.tag_name().name(), a.name(), a.value())
                        .unwrap()
                        .0,
                    "style"
                );
            }
        }
    }
}
