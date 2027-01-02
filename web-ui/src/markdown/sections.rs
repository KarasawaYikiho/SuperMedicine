//! Split public, reviewed text only. The model's private fields never enter this module.
use std::borrow::Cow;

const FINAL: &[&str] = &[
    "结论",
    "最终结论",
    "主要结论",
    "核心结论",
    "答案",
    "最终答案",
    "简答",
    "回答",
    "总结",
    "结论与建议",
    "conclusion",
    "conclusions",
    "final answer",
    "answer",
    "summary",
];
const SUPPORT: &[&str] = &[
    "分析",
    "分析过程",
    "思考过程",
    "思路",
    "推导过程",
    "推理过程",
    "背景",
    "方法",
    "研究背景",
    "分析方法",
    "详细分析",
    "补充说明",
    "证据分析",
    "讨论",
    "依据",
    "analysis",
    "reasoning",
    "background",
    "method",
    "methods",
    "discussion",
    "approach",
    "rationale",
];

fn caution(line: &str) -> bool {
    line.split('|').any(|cell| {
        let s = cell.trim_start_matches(|c: char| {
            c.is_whitespace() || c.is_ascii_digit() || "-*#>_~`.)、".contains(c)
        });
        [
            "风险",
            "警告",
            "注意事项",
            "局限",
            "限制",
            "禁忌",
            "部分引用",
            "引用待核实",
            "缺少引用",
            "部分检索",
            "未检索到",
            "warning",
            "risk",
            "limitation",
        ]
        .iter()
        .any(|word| {
            s.get(..word.len())
                .is_some_and(|p| p.eq_ignore_ascii_case(word))
        })
    })
}

#[derive(Default)]
pub(super) struct Fence<'a>(Option<&'a str>);
impl<'a> Fence<'a> {
    pub(super) fn contains(&mut self, line: &'a str) -> bool {
        let text = line.trim();
        if let Some(marker) = self.0 {
            if text.starts_with(marker) && text.bytes().all(|b| b == marker.as_bytes()[0]) {
                self.0 = None;
            }
            return true;
        }
        if text.starts_with("```") || text.starts_with("~~~") {
            let n = text
                .bytes()
                .take_while(|b| *b == text.as_bytes()[0])
                .count();
            self.0 = Some(&text[..n]);
            return true;
        }
        false
    }
}

pub(super) struct Section<'a> {
    pub summary: Option<&'a str>,
    pub text: &'a str,
}
struct Heading<'a> {
    name: &'a str,
    start: usize,
    body: usize,
    support: bool,
    conclusion: bool,
}
fn heading(line: &str, start: usize) -> Option<Heading<'_>> {
    let raw = line.trim_start();
    if line.len() - raw.len() > 3 || line.starts_with('\t') {
        return None;
    }
    let rest = raw.trim_start_matches('#');
    let level = raw.len() - rest.len();
    let heading = (1..=6).contains(&level) && rest.starts_with(char::is_whitespace);
    let value = if heading { rest.trim_start() } else { raw };
    let (name, tail) = value.split_once([':', '：']).unwrap_or((value, ""));
    let name = name.trim().trim_matches('*').trim();
    let support = SUPPORT.iter().any(|n| n.eq_ignore_ascii_case(name));
    let conclusion = FINAL.iter().any(|n| n.eq_ignore_ascii_case(name));
    if !(heading
        || support
        || conclusion
        || (value.starts_with("**") && value.trim_end().ends_with("**")))
    {
        return None;
    }
    let tail = if value.starts_with("**")
        && tail.starts_with("**")
        && !value
            .split_once([':', '：'])
            .is_some_and(|(before, _)| before.ends_with("**"))
    {
        &tail[2..]
    } else {
        tail
    };
    Some(Heading {
        name,
        start,
        body: start + line.len() - tail.trim_start().len(),
        support,
        conclusion,
    })
}

pub(super) fn split(text: &str) -> Vec<Section<'_>> {
    let mut headings = Vec::new();
    let mut offset = 0;
    let mut fence = Fence::default();
    for line in text.split_inclusive('\n') {
        if !fence.contains(line)
            && let Some(h) = heading(line, offset)
        {
            headings.push(h);
        }
        offset += line.len();
    }
    let mut result = Vec::new();
    let mut conclusion = false;
    let mut previous = 0;
    for (i, h) in headings.iter().enumerate() {
        let end = headings.get(i + 1).map_or(text.len(), |next| next.start);
        let body = &text[h.body..end];
        if body.trim().is_empty() {
            continue;
        }
        conclusion |= h.conclusion;
        if !h.support || body.lines().any(caution) {
            continue;
        }
        if !text[previous..h.start].trim().is_empty() {
            result.push(Section {
                summary: None,
                text: &text[previous..h.start],
            });
        }
        result.push(Section {
            summary: Some(h.name),
            text: body,
        });
        previous = end;
    }
    if !conclusion || result.is_empty() {
        return vec![Section {
            summary: None,
            text,
        }];
    }
    if !text[previous..].trim().is_empty() {
        result.push(Section {
            summary: None,
            text: &text[previous..],
        });
    }
    result
}

pub(super) fn normalize(text: &str) -> Cow<'_, str> {
    if text.contains('\r') {
        Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Cow::Borrowed(text)
    }
}
