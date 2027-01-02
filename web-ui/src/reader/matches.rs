//! Keep the wire offsets in UTF-16 units. The only ranges handed to the
//! renderer are validated byte offsets into the freshly retrieved page.
use regex::{Regex, RegexBuilder};
use serde::Deserialize;
use std::ops::Range;

const LIMIT: usize = 10_000;
const INVALID: &str = "查找结果与原文不符，请重新打开论文。";
pub const CHANGED: &str = "原文已变化，请重新查找。";

#[derive(Debug, Clone, Copy, Deserialize, PartialEq)]
pub struct Hit(pub u32, usize, usize);

#[derive(Deserialize)]
pub struct Reply {
    paper_id: String,
    pages: u32,
    hits: Vec<Hit>,
    truncated: bool,
}

pub struct Matches {
    hits: Vec<Hit>,
    truncated: bool,
    index: Option<usize>,
    pattern: Regex,
}

pub fn literal(query: &str) -> Result<Regex, &'static str> {
    if query.is_empty() || query.chars().count() > 160 || query.chars().any(char::is_control) {
        return Err("请输入 1 到 160 个可见字符。");
    }
    RegexBuilder::new(&regex::escape(query))
        .case_insensitive(true)
        .build()
        .map_err(|_| "查找失败，请修改关键词。")
}

impl Matches {
    pub fn local(pattern: Regex, page: u32, text: &str) -> Self {
        let (mut byte, mut offset) = (0, 0);
        let mut hits = vec![];
        let mut truncated = false;
        for found in pattern.find_iter(text) {
            if hits.len() == LIMIT {
                truncated = true;
                break;
            }
            let start = offset + text[byte..found.start()].encode_utf16().count();
            offset = start + found.as_str().encode_utf16().count();
            byte = found.end();
            hits.push(Hit(page, start, offset));
        }
        let index = (!hits.is_empty()).then_some(0);
        Self {
            hits,
            truncated,
            index,
            pattern,
        }
    }

    pub fn remote(
        pattern: Regex,
        id: &str,
        pages: u32,
        data: serde_json::Value,
    ) -> Result<Self, &'static str> {
        let Reply {
            paper_id,
            pages: count,
            hits,
            truncated,
        } = serde_json::from_value(data).map_err(|_| INVALID)?;
        if id != paper_id
            || pages != count
            || hits.len() > LIMIT
            || hits
                .iter()
                .any(|&Hit(p, a, b)| p == 0 || p > pages || a >= b)
            || hits
                .windows(2)
                .any(|pair| (pair[0].0, pair[0].2) > (pair[1].0, pair[1].1))
        {
            return Err(INVALID);
        }
        Ok(Self {
            hits,
            truncated,
            index: None,
            pattern,
        })
    }

    pub fn locate(&mut self, page: u32, reverse: bool) {
        let len = self.hits.len();
        if len == 0 {
            return;
        }
        self.index = Some(if reverse {
            self.hits
                .iter()
                .rposition(|hit| hit.0 <= page)
                .unwrap_or(len - 1)
        } else {
            self.hits.iter().position(|hit| hit.0 >= page).unwrap_or(0)
        });
    }

    pub fn step(&mut self, page: u32, reverse: bool) {
        if let Some(i) = self.index {
            let len = self.hits.len();
            self.index = Some(if reverse {
                (i + len - 1) % len
            } else {
                (i + 1) % len
            });
        } else {
            self.locate(page, reverse);
        }
    }

    pub fn follow(&mut self, page: u32) {
        if self.selected_page() != Some(page) {
            self.index = self.hits.iter().position(|hit| hit.0 == page);
        }
    }

    pub fn selected_page(&self) -> Option<u32> {
        self.index.map(|i| self.hits[i].0)
    }

    pub fn label(&self) -> String {
        let len = self.hits.len();
        let count = format!("{len}{}", if self.truncated { "+" } else { "" });
        match self.index {
            Some(i) => format!("{}/{count}", i + 1),
            None if len == 0 => "无匹配".into(),
            None => format!("共 {count} 处"),
        }
    }

    pub fn range(&self, text: &str) -> Result<Option<Range<usize>>, &'static str> {
        let Some(index) = self.index else {
            return Ok(None);
        };
        let Hit(_, from, to) = self.hits[index];
        let mut units = 0;
        let mut start = None;
        for (byte, ch) in text.char_indices() {
            if units == from {
                start = Some(byte);
            }
            units += ch.len_utf16();
            if units >= to {
                let range = start.ok_or(CHANGED)?..(byte + ch.len_utf8());
                let slice = &text[range.clone()];
                if units != to
                    || !self
                        .pattern
                        .find(slice)
                        .is_some_and(|m| m.as_str() == slice)
                {
                    return Err(CHANGED);
                }
                return Ok(Some(range));
            }
        }
        Err(CHANGED)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn remote(query: &str, hits: serde_json::Value) -> Result<Matches, &'static str> {
        Matches::remote(
            literal(query)?,
            "paper",
            4,
            json!({
                "paper_id":"paper","pages":4,"hits":hits,"truncated":false
            }),
        )
    }

    #[test]
    fn local_query_is_literal_unicode_and_bounded() {
        let text = "🧬中 .* μΜ .+ .*";
        let mut matches = Matches::local(literal(".*").unwrap(), 2, text);
        assert_eq!(matches.hits, [Hit(2, 4, 6), Hit(2, 13, 15)]);
        matches.step(2, true);
        assert_eq!(&text[matches.range(text).unwrap().unwrap()], ".*");
        assert_eq!(
            Matches::local(literal("μ").unwrap(), 2, text).label(),
            "1/2"
        );
        assert_eq!(
            Matches::local(literal("a").unwrap(), 1, &"a".repeat(LIMIT + 1)).label(),
            "1/10000+"
        );
        assert!(literal("").is_err());
        assert!(literal(&"文".repeat(161)).is_err());
    }

    #[test]
    fn locate_wrap_and_manual_navigation_use_current_page() {
        let mut matches = remote("a", json!([[1, 0, 1], [3, 0, 1], [3, 3, 4]])).unwrap();
        matches.locate(2, false);
        assert_eq!(matches.label(), "2/3");
        matches.step(3, false);
        matches.follow(3);
        assert_eq!(matches.label(), "3/3");
        matches.step(3, false);
        assert_eq!(matches.label(), "1/3");
        matches.step(1, true);
        assert_eq!(matches.label(), "3/3");
        matches.follow(2);
        assert_eq!(matches.label(), "共 3 处");
        matches.step(2, true);
        assert_eq!(matches.label(), "1/3");
        matches.locate(4, false);
        assert_eq!(matches.label(), "1/3");
        let mut empty = remote("a", json!([])).unwrap();
        empty.step(1, true);
        assert_eq!(empty.label(), "无匹配");
    }

    #[test]
    fn offsets_never_split_surrogates_or_mark_changed_text() {
        let text = "α🧩XYZ";
        for (query, from, to) in [("🧩", 1, 3), ("xyz", 3, 6)] {
            let mut m = remote(query, json!([[1, from, to]])).unwrap();
            m.locate(1, false);
            assert_eq!(text[m.range(text).unwrap().unwrap()].to_lowercase(), query);
        }
        for (start, end) in [(1, 2), (2, 3), (3, 5), (4, 90), (9, 10)] {
            let mut m = remote("🧩", json!([[1, start, end]])).unwrap();
            m.locate(1, false);
            assert_eq!(m.range(text), Err(CHANGED));
        }
    }

    #[test]
    fn mismatched_or_malformed_results_fail_closed() {
        for hits in [
            json!([[0, 0, 1]]),
            json!([[5, 0, 1]]),
            json!([[1, -1, 0]]),
            json!([[1, 0, 0]]),
            json!([[1, 0, 3], [1, 2, 5]]),
            json!([[2, 0, 1], [1, 0, 1]]),
            json!([[1, 2, 3, 4]]),
            json!(vec![[1, 0, 1]; LIMIT + 1]),
        ] {
            assert!(remote("a", hits).is_err());
        }
        for (id, pages) in [("paper", 3), ("other", 4)] {
            assert!(
                Matches::remote(
                    literal("a").unwrap(),
                    id,
                    pages,
                    json!(
                        {"paper_id":"paper","pages":4,"hits":[],"truncated":false}
                    )
                )
                .is_err()
            );
        }
    }
}
