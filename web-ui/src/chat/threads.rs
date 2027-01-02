//! The first conversation is active. Switching changes recency, never identity.
//! A new conversation inherits preferences but no messages, evidence or cursors.
use super::{History, Owner, Session, Thread};
use std::{cell::RefCell, rc::Rc};

pub(super) const LIMIT: usize = 32;

fn label(text: &str, limit: usize) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .take(limit)
        .collect::<String>()
        .trim()
        .to_owned()
}

impl Session {
    fn create(owner: Owner, title: String, id: u64, history: History) -> Thread {
        Rc::new(RefCell::new(Self {
            owner,
            title,
            id,
            history,
            custom_name: String::new(),
            pinned: false,
            draft: String::new(),
            editing: None,
            active: None,
            parked_quote: None,
            scroll_top: None,
            mode: String::new(),
        }))
    }
    pub(super) fn rename(&mut self, name: &str) {
        self.custom_name = label(name, 64);
    }
    pub(super) fn name(&self) -> String {
        if !self.custom_name.is_empty() {
            return self.custom_name.clone();
        }
        if let Some(first) = self.history.log.first() {
            let text = label(&first.question.text, 48);
            if !text.is_empty() {
                return text;
            }
        }
        format!("新对话 {}", self.id)
    }
    pub(super) fn fresh(&self) -> bool {
        self.history.log.is_empty()
            && self.draft.is_empty()
            && self.custom_name.is_empty()
            && self.editing.is_none()
            && !self.pinned
            && self.parked_quote.is_none()
    }
}

pub(super) struct Threads {
    next: u64,
    recent: Vec<Thread>,
}
impl Threads {
    pub(super) fn new(owner: Owner, title: &str) -> Self {
        Self {
            next: 2,
            recent: vec![Session::create(owner, title.into(), 1, History::default())],
        }
    }
    pub(super) fn current(&self) -> Thread {
        self.recent[0].clone()
    }
    pub(super) fn retitle(&self, title: &str) {
        for thread in &self.recent {
            thread.borrow_mut().title = title.to_owned();
        }
    }
    pub(super) fn create(&mut self) -> Option<Thread> {
        if self.recent.len() >= LIMIT {
            return None;
        }
        let thread = {
            let old = self.recent[0].borrow();
            let prefs = History {
                budget: old.history.budget,
                auto: old.history.auto,
                ..History::default()
            };
            Session::create(old.owner.clone(), old.title.clone(), self.next, prefs)
        };
        self.next = self.next.checked_add(1)?;
        self.recent.insert(0, thread.clone());
        Some(thread)
    }
    pub(super) fn find(&self, id: u64) -> Option<Thread> {
        self.recent.iter().find(|s| s.borrow().id == id).cloned()
    }
    pub(super) fn select(&mut self, id: u64) -> Option<Thread> {
        let index = self.recent.iter().position(|s| s.borrow().id == id)?;
        let thread = self.recent.remove(index);
        self.recent.insert(0, thread.clone());
        Some(thread)
    }
    pub(super) fn remove(&mut self, thread: &Thread) -> Option<Thread> {
        let index = self.recent.iter().position(|s| Rc::ptr_eq(s, thread))?;
        // Preserve the empty-state surface when its final conversation is deleted.
        if self.recent.len() == 1 {
            self.create()?;
            self.recent.pop();
        } else {
            self.recent.remove(index);
        }
        Some(self.current())
    }
    pub(super) fn visible(&self, query: &str, active_quote: Option<&str>) -> Vec<Thread> {
        let query = query.trim().to_lowercase();
        let mut list: Vec<_> = self
            .recent
            .iter()
            .filter(|thread| {
                let state = thread.borrow();
                // The reader owns the active quote. Switching parks it with
                // the old draft, independently of any previously sent quote.
                let quote = if Rc::ptr_eq(thread, &self.recent[0]) {
                    active_quote
                } else {
                    state.parked_quote.as_ref().map(|(_, text)| text.as_str())
                };
                query.is_empty()
                    || state.name().to_lowercase().contains(&query)
                    || state.draft.to_lowercase().contains(&query)
                    || quote.is_some_and(|text| text.to_lowercase().contains(&query))
                    || state
                        .history
                        .log
                        .iter()
                        .any(|turn| turn.matches(&query, false))
            })
            .cloned()
            .collect();
        list.sort_by_key(|s| !s.borrow().pinned);
        list
    }
    pub(super) fn stop(&self) {
        for session in &self.recent {
            session.borrow_mut().stop();
        }
    }
    pub(super) fn can_leave(&self) -> bool {
        self.recent.iter().all(|thread| {
            let s = thread.borrow();
            s.active.is_none() && s.draft.trim().is_empty()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::Question;
    use serde_json::json;

    fn list(instance: &str) -> Threads {
        Threads::new(
            Owner {
                ws: "sample".into(),
                instance: instance.into(),
                paper: Some("one".into()),
                imported: "original".into(),
            },
            "样本论文",
        )
    }

    #[test]
    fn new_conversations_only_inherit_budget_and_compaction_preference() {
        let mut book = list("first");
        let original = book.current();
        {
            let mut old = original.borrow_mut();
            let start = old.history.start(None);
            old.history
                .record(
                    Question {
                        text: "  记录\n 核对  ".into(),
                        page: Some(3),
                        quote: Some("选文".into()),
                    },
                    start,
                    json!({"status":"success","text":"Example 回答","context":{
                        "cursor":"accepted","used":24,"budget":2048,"turns":1,
                        "retained":1,"compacted":0,"method":"none","summary":""
                    }}),
                    Vec::new(),
                    false,
                )
                .unwrap();
            assert_eq!(old.name(), "记录 核对");
            old.history.auto = false;
            old.draft = "草稿".into();
            old.editing = Some(0);
            old.parked_quote = Some((3, "未发送的引用".into()));
            old.pinned = true;
            old.mode = "multi".into();
        }
        let other = book.create().unwrap();
        assert!(!book.can_leave());
        {
            let next = other.borrow();
            assert!(next.fresh());
            assert_eq!(next.history.budget, 2048);
            assert!(!next.history.auto);
            assert!(next.history.start(None).cursor().is_none());
            assert!(next.mode.is_empty());
            assert_eq!(next.id, 2);
        }
        for query in [
            "Example",
            "example",
            "选文",
            "未发送的引用",
            "记录",
            " 草稿 ",
        ] {
            assert!(Rc::ptr_eq(&book.visible(query, None)[0], &original));
        }
        assert!(book.visible("accepted", None).is_empty());
        assert!(Rc::ptr_eq(&book.visible("", None)[0], &original));
        assert!(Rc::ptr_eq(&book.current(), &other));
        assert!(Rc::ptr_eq(&book.select(1).unwrap(), &original));
        assert_eq!(
            original.borrow().history.start(None).cursor(),
            Some("accepted")
        );
        assert_eq!(original.borrow().editing, Some(0));
        assert!(Rc::ptr_eq(&book.remove(&other).unwrap(), &original));
    }

    #[test]
    fn unsent_quotes_match_only_their_own_conversation_even_when_pinned() {
        let mut book = list("first");
        let old = book.current();
        old.borrow_mut().pinned = true;
        let current = book.create().unwrap();
        old.borrow_mut().parked_quote = Some((3, "旧摘录 Beta".into()));
        let active = Some("新摘录 Alpha");
        for (query, expected) in [(" alpha ", &current), ("BETA", &old)] {
            let found = book.visible(query, active);
            assert_eq!(found.len(), 1);
            assert!(Rc::ptr_eq(&found[0], expected));
        }
        let both = book.visible("摘录", active);
        assert_eq!(both.len(), 2);
        assert!(Rc::ptr_eq(&both[0], &old));
        assert!(book.visible("alpha", None).is_empty());
        assert!(Rc::ptr_eq(&book.current(), &current));
    }

    #[test]
    fn deletion_is_by_identity_and_never_reuses_stale_handles() {
        let mut book = list("first");
        let old = book.current();
        old.borrow_mut().draft = "保留".into();
        let other = list("recreated").current();
        assert!(book.remove(&other).is_none());
        assert!(book.select(99).is_none());
        assert_eq!(book.current().borrow().draft, "保留");
        let next = book.remove(&old).unwrap();
        assert!(book.remove(&old).is_none());
        assert!(book.find(1).is_none());
        assert!(next.borrow().fresh());
        assert!(book.can_leave());
        assert_eq!(next.borrow().id, 2);
    }

    #[test]
    fn reaching_the_limit_does_not_evict_unsent_drafts() {
        let mut book = list("current");
        let oldest = book.current();
        oldest.borrow_mut().draft = "未发送".into();
        for _ in 1..LIMIT {
            book.create().unwrap();
        }
        assert!(book.create().is_none());
        assert!(Rc::ptr_eq(&book.select(1).unwrap(), &oldest));
        assert_eq!(oldest.borrow().draft, "未发送");
        oldest.borrow_mut().rename("A\u{202e} \t B");
        assert_eq!(oldest.borrow().name(), "A B");
        oldest.borrow_mut().rename(&"🟢".repeat(80));
        assert_eq!(oldest.borrow().name().chars().count(), 64);
        book.retitle("已更新");
        assert!(
            book.visible("", None)
                .iter()
                .all(|s| s.borrow().title == "已更新")
        );
    }
}
