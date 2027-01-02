//! A validated context cursor describes a specific branch, never the entire display log.
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, VecDeque},
    fmt::Write,
};
#[path = "../../../shared/conversation_window.rs"]
mod window;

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
    // A later manual compaction may replace the parent's displayed cursor.
    // Keep the exact input snapshot used by this turn for edits and retries.
    prior: Option<Context>,
    // A stable index in the append-only display log survives manual compaction.
    parent: Option<usize>,
}
impl Start {
    pub fn cursor(&self) -> Option<&str> {
        self.prior.as_ref().map(|c| c.cursor.as_str())
    }
    pub fn parent_number(&self) -> Option<usize> {
        self.parent.map(|n| n + 1)
    }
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
    // Expiration belongs to a snapshot. A different branch can still be used.
    pub(super) expired: BTreeSet<String>,
    // Every accepted answer or manual compaction is one new server snapshot.
    // A thread serializes these requests and only ever revokes them together.
    // Other threads and expiry can evict our snapshots sooner, never later.
    pub(super) cursors: VecDeque<String>,
}
impl Default for History {
    fn default() -> Self {
        Self {
            log: vec![],
            budget: 4096,
            auto: true,
            active: None,
            expired: BTreeSet::new(),
            cursors: VecDeque::new(),
        }
    }
}
impl History {
    pub fn current(&self) -> Option<&Turn> {
        self.active.and_then(|index| self.log.get(index))
    }
    pub fn context_for(&self, editing: Option<usize>) -> Option<&Context> {
        match editing {
            Some(i) => self.log.get(i)?.start.prior.as_ref(),
            None => self.current().map(|t| &t.after),
        }
    }
    pub fn needs_restart(&self, editing: Option<usize>) -> bool {
        if self.expired.is_empty() {
            return false;
        }
        self.context_for(editing)
            .is_some_and(|context| self.expired.contains(&context.cursor))
    }
    pub fn can_compact(&self) -> bool {
        self.current().is_some_and(|turn| {
            let info = &turn.after;
            info.retained > 0 || (info.used >= self.budget && !info.summary.is_empty())
        })
    }
    pub fn start(&self, retry: Option<usize>) -> Start {
        if let Some(turn) = retry.and_then(|index| self.log.get(index)) {
            return turn.start.clone();
        }
        let turn = self.current();
        Start {
            prior: turn.map(|t| t.after.clone()),
            parent: self.active.filter(|&n| n < self.log.len()),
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
        window::publish(&mut self.cursors, info.cursor.clone());
        if let Some(parent) = start.cursor() {
            self.expired.remove(parent);
        }
        let checkpoints = if info.compacted > start.prior.as_ref().map_or(0, |i| i.compacted) {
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
        self.expired.remove(&turn.after.cursor);
        window::publish(&mut self.cursors, info.cursor.clone());
        turn.checkpoints.push(info.clone());
        turn.after = info;
        Ok(())
    }
    pub fn clear(&mut self) {
        self.log.clear();
        self.active = None;
        self.expired.clear();
        self.cursors.clear();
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
    fn expiration_tracks_the_exact_parent_and_an_accepted_retry_restores_it() {
        let mut h = History::default();
        for id in ["root", "tip"] {
            h.record(
                Question::default(),
                h.start(None),
                result(id),
                vec![],
                false,
            )
            .unwrap();
        }
        h.expired.insert("root".into());
        assert!(!h.needs_restart(None));
        assert!(!h.needs_restart(Some(0)));
        assert!(h.needs_restart(Some(1)));
        h.active = Some(0);
        assert!(h.needs_restart(None));
        h.record(
            Question::default(),
            h.start(None),
            result("new"),
            vec![],
            false,
        )
        .unwrap();
        assert!(!h.needs_restart(Some(1)));
    }
    #[test]
    fn reducing_the_budget_can_make_a_summary_eligible_again() {
        let mut h = History::default();
        assert!(!h.can_compact());
        h.record(
            Question::default(),
            h.start(None),
            result("first"),
            vec![],
            false,
        )
        .unwrap();
        assert!(h.can_compact());
        let mut next = result("condensed");
        next["context"]["retained"] = json!(0);
        next["context"]["compacted"] = json!(1);
        next["context"]["used"] = json!(1024);
        next["context"]["summary"] = json!("整理过的内容");
        next["context"]["method"] = json!("model");
        h.compact(&next).unwrap();
        assert!(!h.can_compact());
        h.budget = 1024;
        assert!(h.can_compact());
        next["context"]["budget"] = json!(1024);
        next["context"]["used"] = json!(260);
        next["context"]["method"] = json!("local");
        h.compact(&next).unwrap();
        assert!(!h.can_compact());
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
        assert_eq!(h.log[3].start.cursor(), Some("0"));
        assert_eq!(h.log[3].start.parent_number(), Some(1));
        assert_eq!(h.cursors, ["0", "1", "2", "3"]);
        h.active = Some(0);
        assert_eq!(h.start(None).cursor(), Some("0"));
        let mut compact = result("manual");
        compact["context"]["retained"] = json!(0);
        compact["context"]["compacted"] = json!(1);
        compact["context"]["method"] = json!("local");
        compact["context"]["summary"] = json!("已核对");
        h.compact(&compact).unwrap();
        assert_eq!(h.cursors.back().unwrap(), "manual");
        assert_eq!(h.context_for(None).unwrap().cursor, "manual");
        assert!(h.context_for(Some(0)).is_none());
        assert!(h.context_for(Some(2)).is_none());
        for index in [1, 3] {
            let original = h.context_for(Some(index)).unwrap();
            assert_eq!(original.cursor, "0");
            assert!(original.summary.is_empty());
            assert_eq!(
                h.start(Some(index)).cursor(),
                Some(original.cursor.as_str())
            );
        }
        assert!(h.export("对话").contains("示例 · 第 3 页"));
        assert!(h.export("对话").contains("本地摘要"));
        assert!(!h.export("对话").contains("manual"));
    }
    #[test]
    fn one_clear_includes_recent_roots_and_late_compactions_of_older_branches() {
        let mut h = History::default();
        for n in 0..window::CAPACITY + 4 {
            let start = h.start((n > 0).then_some(0));
            h.record(
                Question::default(),
                start,
                result(&n.to_string()),
                vec![],
                n > 0,
            )
            .unwrap();
        }
        let anchor = window::CAPACITY / 2;
        h.active = Some(anchor);
        let mut manual = result("manual");
        manual["context"]["retained"] = json!(0);
        manual["context"]["compacted"] = json!(1);
        manual["context"]["method"] = json!("local");
        manual["context"]["summary"] = json!("历史摘要");
        h.compact(&manual).unwrap();
        h.record(
            Question::default(),
            h.start(None),
            result("child"),
            vec![],
            false,
        )
        .unwrap();
        assert_eq!(h.cursors.len(), window::CAPACITY);
        assert_eq!(h.cursors.front().unwrap(), "6");
        assert!(h.cursors.contains(&anchor.to_string()));
        assert!(h.cursors.contains(&"manual".to_string()));
        assert_eq!(h.cursors.back().unwrap(), "child");
        assert_eq!(h.current().unwrap().start.cursor(), Some("manual"));
        h.expired.insert("old".into());
        h.auto = false;
        h.budget = 2048;
        h.clear();
        assert!(h.cursors.is_empty() && h.expired.is_empty() && h.log.is_empty());
        assert!(h.active.is_none());
        assert!(!h.auto);
        assert_eq!(h.budget, 2048);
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
        assert_eq!(h.cursors, ["valid"]);
        assert_eq!(h.current().unwrap().after.cursor, "valid");
        assert!(h.log[0].matches("原文", false));
        assert!(!h.log[0].matches("原文", true));
    }
}
