//! A deliberately narrow transfer format. Never serialize a session, context,
//! complete provider response, citation excerpt, or the ordinary chat export.
use crate::chat::history::History;
use serde_json::{Value, json};

#[path = "../../../../../shared/chat_archive.rs"]
mod wire;
pub(super) use wire::{Archive, Page, Summary};
use wire::{MAX_ARCHIVES, MAX_BYTES, MAX_TURNS, PAGE_SIZE, Source, Turn};

pub(super) const INVALID: &str = "存档数据不完整，请刷新列表后重试。";

impl Summary {
    pub fn valid(&self) -> bool {
        !self.verified
            && self.id.len() == 32
            && self.id.bytes().all(|b| b.is_ascii_hexdigit())
            && (1..=MAX_TURNS).contains(&self.turn_count)
            && !self.title.trim().is_empty()
            && self.title.chars().count() <= 80
    }
}

impl Page {
    pub fn valid(&self, requested: usize) -> bool {
        self.offset == requested
            && self.total <= MAX_ARCHIVES
            && self.limit == PAGE_SIZE
            && self.items.len() == self.total.saturating_sub(self.offset).min(self.limit)
            && self.items.iter().all(Summary::valid)
    }
}

pub(super) fn snapshot(history: &History, title: &str) -> Result<Value, &'static str> {
    let title = title.trim();
    if title.is_empty() || title.chars().count() > 80 {
        return Err("请输入 1 到 80 字的存档标题。");
    }
    if !(1..=MAX_TURNS).contains(&history.log.len()) {
        return Err("每份存档可保存 1 到 128 轮完整问答。");
    }
    const TOO_LARGE: &str = "这段对话超过 2 MiB，无法保存为存档。";
    let mut bytes = title.len();
    let mut turns = Vec::with_capacity(history.log.len());
    for turn in &history.log {
        let question = turn.question.text.as_str();
        let answer = turn.answer();
        if question.trim().is_empty() || answer.trim().is_empty() {
            return Err("这段对话含有不完整的问答，无法保存。");
        }
        bytes += question.len() + answer.len();
        if bytes > MAX_BYTES {
            return Err(TOO_LARGE);
        }
        let mut sources = vec![];
        for source in turn.response["sources"].as_array().into_iter().flatten() {
            let title = source["title"].as_str().ok_or(INVALID)?;
            bytes += title.len();
            if bytes > MAX_BYTES {
                return Err(TOO_LARGE);
            }
            let page = source["page"]
                .as_u64()
                .and_then(|n| n.try_into().ok())
                .ok_or(INVALID)?;
            sources.push(Source {
                title: title.into(),
                page,
            });
        }
        turns.push(Turn {
            question: question.into(),
            answer: answer.into(),
            page: turn.question.page,
            parent: turn.start.parent_number(),
            starred: turn.starred,
            regenerated: turn.regenerated,
            sources,
        });
    }
    // Check the entire public record, including later replies quoting an
    // earlier selection. Do not change either the answer or the live thread.
    for quote in history
        .log
        .iter()
        .filter_map(|t| t.question.quote.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if title.contains(quote)
            || turns.iter().any(|t| {
                t.question.contains(quote)
                    || t.answer.contains(quote)
                    || t.sources.iter().any(|s| s.title.contains(quote))
            })
        {
            return Err("标题或问答中包含完整选文，未保存存档。");
        }
    }
    let body = json!({"title":title,"turns":turns});
    if body.to_string().len() > MAX_BYTES {
        return Err(TOO_LARGE);
    }
    Ok(body)
}

impl Archive {
    pub fn valid(&self, id: &str) -> bool {
        self.summary.valid()
            && self.summary.id == id
            && self.turns.len() == self.summary.turn_count
            && self.turns.iter().enumerate().all(|(i, t)| t.valid_at(i))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::Question;

    fn fixture() -> History {
        let mut history = History::default();
        let answer = json!({
            "status":"success","text":"**结果** $x^2$ [1]","analysis":"never-analysis",
            "context":{"cursor":"never-cursor","used":24,"budget":4096,"turns":1,
                "retained":0,"compacted":1,"method":"model","summary":"never-summary"},
            "sources":[{"title":"示例论文","page":6,"text":"never-excerpt","paper_id":"never-id"}]
        });
        history
            .record(
                Question {
                    text: "结论是什么？".into(),
                    page: Some(6),
                    quote: Some("never-quote".into()),
                },
                history.start(None),
                answer,
                vec!["never-phase".into()],
                false,
            )
            .unwrap();
        history
    }
    #[test]
    fn only_finished_public_fields_reach_storage_and_download() {
        let history = fixture();
        let mut body = snapshot(&history, "  摘记 🧪 ").unwrap();
        assert_eq!(
            body,
            json!({"title":"摘记 🧪","turns":[{
            "question":"结论是什么？","page":6,"answer":"**结果** $x^2$ [1]",
            "sources":[{"title":"示例论文","page":6}]}]})
        );
        let id = "0".repeat(32);
        body["id"] = json!(id);
        body["verified"] = json!(false);
        body["created_at"] = json!("2026-10-05T01:00:00.000Z");
        body["turn_count"] = json!(1);
        let mut doc: Archive = serde_json::from_value(body).unwrap();
        assert!(doc.valid(&id));
        assert!(!doc.valid(&"1".repeat(32)));
        let text = doc.markdown();
        for item in [
            "工作区对话存档",
            "结论是什么？",
            "**结果** $x^2$ [1]",
            "示例论文 · 第 6 页",
        ] {
            assert!(text.contains(item));
        }
        assert!(!text.contains("never-"));
        doc.summary.verified = true;
        assert!(!doc.valid(&id));
    }

    #[test]
    fn drafts_empty_titles_and_verbatim_selections_cannot_be_saved() {
        assert!(snapshot(&History::default(), "草稿").is_err());
        let mut history = fixture();
        assert!(snapshot(&history, "  ").is_err());
        assert!(snapshot(&history, &"名".repeat(81)).is_err());
        assert!(snapshot(&history, "never-quote").is_err());
        history.log[0].response["text"] = json!("引用原文 never-quote。");
        assert!(snapshot(&history, "测试").is_err());
        history.log[0].response["text"] = json!("允许的内容");
        history.log[0].response["sources"][0]["title"] = json!("never-quote");
        assert!(snapshot(&history, "测试").is_err());
    }

    #[test]
    fn a_page_belongs_to_the_request_and_must_be_complete() {
        let mut page: Page = serde_json::from_value(json!({
            "items":[{"title":"第一篇","id":"1".repeat(32),"verified":false,"turn_count":4,"created_at":"2026-10-05T01:00:00.000Z"}],
            "total":21, "offset":20, "limit":20
        })).unwrap();
        assert!(page.valid(20));
        assert!(!page.valid(0));
        page.items.clear();
        assert!(!page.valid(20));
        page.total = 20;
        assert!(page.valid(20));
        page.limit = 0;
        assert!(!page.valid(20));
    }
}
