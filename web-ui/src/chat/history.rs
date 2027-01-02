//! A validated context cursor describes a specific branch, never the entire display log.
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, fmt::Write};

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Context {
    pub cursor: String,
    pub used: usize,
    pub budget: usize,
    pub turns: usize,
    pub retained: usize,
    pub compacted: usize,
    pub method: String,
    pub summary: String,
}
impl Context {
    fn parse(data: &Value) -> Result<Self, &'static str> {
        const BAD: &str = "没有收到完整的上下文状态，请重新发送。";
        let info: Self = serde_json::from_value(data["context"].clone()).map_err(|_| BAD)?;
        if info.cursor.is_empty()
            || info.cursor.len() > 128
            || !(1024..=8192).contains(&info.budget)
            || info.retained.checked_add(info.compacted) != Some(info.turns)
            || !matches!(info.method.as_str(), "none" | "local" | "model")
        {
            return Err(BAD);
        }
        Ok(info)
    }
    pub fn method(&self) -> &'static str {
        match self.method.as_str() {
            "model" => "模型摘要",
            "local" => "本地摘要",
            _ => "未压缩",
        }
    }
}
#[derive(Default, Clone, Debug)]
pub struct Question {
    pub text: String,
    pub page: Option<u32>,
    pub quote: Option<String>,
}
#[derive(Clone)]
pub struct Start {
    pub prior: Option<String>,
    pub compacted: usize,
    root: Option<String>,
}
pub struct Turn {
    pub question: Question,
    pub start: Start,
    pub after: Context,
    pub response: Value,
    pub phases: Vec<String>,
    pub starred: bool,
    pub regenerated: bool,
    pub checkpoints: Vec<Context>,
    pub searchable: String,
    root: String,
}
impl Turn {
    pub fn answer(&self) -> &str {
        self.response["text"].as_str().unwrap_or_default()
    }
    pub fn usage(&self) -> String {
        let usage = &self.response["usage"];
        let input = usage["input_tokens"].as_u64().unwrap_or(0);
        let output = usage["output_tokens"].as_u64().unwrap_or(0);
        if input == 0 && output == 0 {
            String::new()
        } else {
            format!("输入 {input} · 输出 {output}")
        }
    }
    pub fn matches(&self, term: &str, stars: bool) -> bool {
        (!stars || self.starred)
            && (term.is_empty()
                || self.question.text.to_lowercase().contains(term)
                || self.searchable.to_lowercase().contains(term)
                || self
                    .question
                    .quote
                    .as_ref()
                    .is_some_and(|s| s.to_lowercase().contains(term)))
    }
}
pub struct History {
    pub log: Vec<Turn>,
    pub budget: usize,
    pub auto: bool,
    pub active: Option<usize>,
}
impl Default for History {
    fn default() -> Self {
        Self {
            log: vec![],
            budget: 4096,
            auto: true,
            active: None,
        }
    }
}
impl History {
    pub fn current(&self) -> Option<&Turn> {
        self.active.and_then(|index| self.log.get(index))
    }
    pub fn start(&self, retry: Option<usize>) -> Start {
        if let Some(turn) = retry.and_then(|index| self.log.get(index)) {
            return turn.start.clone();
        }
        let turn = self.current();
        Start {
            prior: turn.map(|t| t.after.cursor.clone()),
            compacted: turn.map_or(0, |t| t.after.compacted),
            root: turn.map(|t| t.root.clone()),
        }
    }
    pub fn payload(&self, prior: Option<&str>) -> Value {
        json!({"cursor":prior,"budget":self.budget,"auto":self.auto})
    }

    pub fn record(
        &mut self,
        question: Question,
        start: Start,
        result: Value,
        phases: Vec<String>,
        regenerated: bool,
    ) -> Result<(), &'static str> {
        let info = Context::parse(&result)?;
        if result["status"] != "success"
            || result["text"].as_str().is_none_or(|s| s.trim().is_empty())
        {
            return Err("回答不完整，请重试。");
        }
        let root = start.root.clone().unwrap_or_else(|| info.cursor.clone());
        let checkpoints = if info.compacted > start.compacted {
            vec![info.clone()]
        } else {
            Vec::new()
        };
        self.budget = info.budget;
        self.active = Some(self.log.len());
        let searchable = crate::markdown::plain_text(result["text"].as_str().unwrap_or_default());
        self.log.push(Turn {
            question,
            start,
            after: info,
            response: result,
            phases,
            starred: false,
            regenerated,
            checkpoints,
            root,
            searchable,
        });
        Ok(())
    }
    pub fn compact(&mut self, result: &Value) -> Result<(), &'static str> {
        let info = Context::parse(result)?;
        let turn = self
            .active
            .and_then(|index| self.log.get_mut(index))
            .ok_or("当前没有可压缩的问答。")?;
        if info.turns != turn.after.turns || info.compacted < turn.after.compacted {
            return Err("上下文已更改，请重新检查。");
        }
        self.budget = info.budget;
        turn.checkpoints.push(info.clone());
        turn.after = info;
        Ok(())
    }
    pub fn groups(&self) -> Vec<Vec<String>> {
        let mut roots: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for turn in self.log.iter().rev() {
            roots
                .entry(&turn.root)
                .or_default()
                .push(turn.after.cursor.clone());
        }
        if let Some(turn) = self.current()
            && let Some(list) = roots.get_mut(turn.root.as_str())
        {
            list.retain(|s| s != &turn.after.cursor);
            list.insert(0, turn.after.cursor.clone());
        }
        roots.into_values().collect()
    }
    pub fn export(&self, title: &str) -> String {
        let mut md = format!("# {title}\n\n");
        for (i, turn) in self.log.iter().enumerate() {
            let _ = writeln!(
                md,
                "## 问答 {}{}\n",
                i + 1,
                if turn.starred { " ★" } else { "" }
            );
            if let Some(page) = turn.question.page {
                let _ = writeln!(md, "第 {page} 页\n");
            }
            if let Some(quote) = &turn.question.quote {
                for line in quote.lines() {
                    let _ = writeln!(md, "> {line}");
                }
                md.push('\n');
            }
            let _ = writeln!(md, "{}\n\n{}\n", turn.question.text, turn.answer());
            if let Some(sources) = turn.response["sources"].as_array()
                && !sources.is_empty()
            {
                md.push_str("### 来源\n\n");
                for (n, src) in sources.iter().enumerate() {
                    let name = src["title"].as_str().unwrap_or("文献");
                    let page = src["page"].as_u64().unwrap_or(1);
                    let _ = writeln!(md, "[{}] {name} · 第 {page} 页\n", n + 1);
                    for line in src["text"].as_str().unwrap_or_default().lines() {
                        let _ = writeln!(md, "> {line}");
                    }
                    md.push('\n');
                }
            }
            for mark in &turn.checkpoints {
                let _ = writeln!(
                    md,
                    "### {} · 已压缩 {} 轮\n\n{}\n",
                    mark.method(),
                    mark.compacted,
                    mark.summary
                );
            }
        }
        md
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn result(id: &str) -> Value {
        json!({"status":"success","text":"原文 [1]","context":{"cursor":id,"used":24,"budget":4096,"turns":1,"retained":1,"compacted":0,"method":"none","summary":""},"sources":[{"title":"示例","page":3,"text":"source text"}]})
    }
    #[test]
    fn replay_retains_the_original_branch_and_manages_each_lineage() {
        let mut h = History::default();
        for (i, retry) in [None, None, Some(0), Some(1)].into_iter().enumerate() {
            let start = h.start(retry);
            h.record(
                Question::default(),
                start,
                result(&i.to_string()),
                vec![],
                retry.is_some(),
            )
            .unwrap();
        }
        assert_eq!(h.log[3].start.prior.as_deref(), Some("0"));
        assert_eq!(h.groups(), vec![vec!["3", "1", "0"], vec!["2"]]);
        h.active = Some(0);
        assert_eq!(h.start(None).prior.as_deref(), Some("0"));
        let mut compact = result("manual");
        compact["context"]["retained"] = json!(0);
        compact["context"]["compacted"] = json!(1);
        compact["context"]["method"] = json!("local");
        compact["context"]["summary"] = json!("已核对");
        h.compact(&compact).unwrap();
        assert_eq!(h.groups()[0][0], "manual");
        assert!(h.export("对话").contains("示例 · 第 3 页"));
        assert!(h.export("对话").contains("本地摘要"));
        assert!(!h.export("对话").contains("manual"));
    }
    #[test]
    fn malformed_usage_never_overwrites_a_valid_cursor() {
        let mut h = History::default();
        h.record(
            Question::default(),
            h.start(None),
            result("valid"),
            vec![],
            false,
        )
        .unwrap();
        let mut bad = result("malformed");
        bad["context"]["retained"] = json!(3);
        assert!(h.compact(&bad).is_err());
        assert_eq!(h.current().unwrap().after.cursor, "valid");
        assert!(h.log[0].matches("原文", false));
        assert!(!h.log[0].matches("原文", true));
    }
}
