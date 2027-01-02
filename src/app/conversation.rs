//! Short-lived, immutable conversation snapshots. Retrying a turn can branch
//! from its original cursor without committing a cancelled or partial response.
use super::{Answer, App, AskOptions, Error, ResearchError, Result};
use crate::library::Evidence;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use uuid::Uuid;

#[path = "../../shared/conversation_window.rs"]
mod window;
use window::CAPACITY;
const LIFETIME: Duration = Duration::from_secs(2 * 60 * 60);

#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Conversation {
    pub cursor: Option<String>,
    /// Reader clients also bind a first turn or root retry to the import
    /// they actually opened. A file's content identifier survives reimport.
    pub imported_at: Option<String>,
    pub budget: usize,
    pub auto: bool,
}

impl Default for Conversation {
    fn default() -> Self {
        Self {
            cursor: None,
            imported_at: None,
            budget: 4096,
            auto: true,
        }
    }
}

#[derive(Clone, Serialize)]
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

// The same estimate is used on every surface. Count ASCII runs in groups of
// four, and other Unicode scalars individually. Never split a scalar on trim.
fn costs(text: &str) -> impl Iterator<Item = (usize, usize)> + '_ {
    let mut run = 0;
    text.char_indices().map(move |(index, ch)| {
        let cost = usize::from(!ch.is_ascii() || run == 0);
        run = if ch.is_ascii() { (run + 1) % 4 } else { 0 };
        (index, cost)
    })
}

fn estimate(text: &str) -> usize {
    costs(text).map(|(_, cost)| cost).sum()
}

fn clip(text: &str, limit: usize) -> String {
    if limit == 0 {
        return String::new();
    }
    let mut used = 0;
    let mut cut = 0;
    for (index, cost) in costs(text) {
        used += cost;
        if used == limit && cost == 1 {
            cut = index;
        }
        if used > limit {
            return format!("{}…", text[..cut].trim_end());
        }
    }
    text.into()
}

#[derive(Clone, Serialize)]
struct Turn {
    user: String,
    assistant: String,
}
impl Turn {
    fn cost(&self) -> usize {
        8 + estimate(&self.user) + estimate(&self.assistant)
    }
}

#[derive(Clone)]
struct Snapshot {
    workspace: String,
    instance: String,
    paper: Option<String>,
    revision: String,
    lineage: Uuid,
    // Keep only import and edit stamps, not previous document passages.
    origins: BTreeMap<String, (String, String)>,
    topic: String,
    topic_papers: BTreeSet<String>,
    recent: Vec<Turn>,
    compacted: usize,
    summary: String,
    method: &'static str,
}

impl Snapshot {
    fn matches(&self, ws: &str, instance: &str, paper: Option<&str>) -> bool {
        self.workspace == ws && self.instance == instance && self.paper.as_deref() == paper
    }

    fn used(&self) -> usize {
        self.recent.iter().map(Turn::cost).sum::<usize>()
            + if self.summary.is_empty() {
                0
            } else {
                4 + estimate(&self.summary)
            }
    }

    fn payload(&self, count: usize) -> Value {
        json!({"summary":self.summary, "turns":self.recent[..count]})
    }

    fn cut(&self, budget: usize) -> usize {
        let mut remaining = budget / 2;
        let mut count = self.recent.len();
        for turn in self.recent.iter().skip(1).rev().take(2) {
            let Some(left) = remaining.checked_sub(turn.cost()) else {
                break;
            };
            remaining = left;
            count -= 1;
        }
        count
    }

    fn extract(&self, count: usize, limit: usize) -> String {
        if count == 0 {
            return clip(&self.summary, limit);
        }
        let mut parts = Vec::new();
        let mut remaining = limit;
        if !self.summary.is_empty() {
            let prior = clip(&self.summary, limit / 3);
            remaining -= estimate(&prior) + 1;
            parts.push(prior);
        }
        // Keep the original goal and the latest accepted exchanges when
        // provider output is absent or unsafe to include.
        let room = remaining / count.min(4) - 6;
        for (i, turn) in self.recent[..count].iter().enumerate() {
            if i != 0 && i + 3 < count {
                continue;
            }
            let question = clip(&turn.user, room / 2);
            let answer = clip(&turn.assistant, room - estimate(&question));
            parts.push(format!("问：{question}\n答：{answer}"));
        }
        clip(&parts.join("\n"), limit)
    }
}

struct Entry {
    cursor: String,
    snapshot: Snapshot,
    created: Instant,
}

#[derive(Clone, Default)]
pub(super) struct Store(Arc<Mutex<VecDeque<Entry>>>);

impl Store {
    fn entries(&self) -> Result<MutexGuard<'_, VecDeque<Entry>>> {
        let mut queue = self.0.lock().map_err(|_| Error::Internal)?;
        while queue
            .front()
            .is_some_and(|e| e.created.elapsed() >= LIFETIME)
        {
            queue.pop_front();
        }
        Ok(queue)
    }

    pub(super) fn open(
        &self,
        app: &App,
        ws: &str,
        instance: &str,
        paper: Option<&str>,
        request: Conversation,
    ) -> Result<Session> {
        if !(1024..=8192).contains(&request.budget) {
            return Err(Error::Invalid("历史预算须为 1024 至 8192 个 Token。"));
        }
        app.library.for_workspace(ws, instance).workspace(ws)?;
        let revision = app.research.status().revision;
        let state = if let Some(cursor) = &request.cursor {
            self.entries()?
                .iter()
                .find(|e| {
                    e.cursor == *cursor
                        && e.snapshot.matches(ws, instance, paper)
                        && e.snapshot.revision == revision
                })
                .ok_or(Error::ContextExpired)?
                .snapshot
                .clone()
        } else {
            Snapshot {
                workspace: ws.into(),
                instance: instance.into(),
                paper: paper.map(str::to_owned),
                revision,
                lineage: Uuid::new_v4(),
                origins: BTreeMap::new(),
                topic: String::new(),
                topic_papers: BTreeSet::new(),
                recent: Vec::new(),
                compacted: 0,
                summary: String::new(),
                method: "none",
            }
        };
        let mut session = Session { request, state };
        if let Some(stamp) = session.request.imported_at.take() {
            let id = paper.ok_or(Error::Invalid("仅论文问答可指定导入时间。"))?;
            session.pin_origin(app, id)?;
            if session
                .state
                .origins
                .get(id)
                .is_none_or(|(imported, _)| *imported != stamp)
            {
                return Err(crate::library::LibraryError::StalePaper.into());
            }
        }
        if !session.current(app) {
            return Err(Error::ContextExpired);
        }
        Ok(session)
    }
}

pub(super) struct Session {
    request: Conversation,
    state: Snapshot,
}

impl Session {
    pub(super) fn pin_origin(&mut self, app: &App, id: &str) -> Result<()> {
        let s = &mut self.state;
        if !s.origins.contains_key(id) {
            if s.origins.len() >= 512 {
                return Err(Error::Invalid("会话已关联 512 篇文献，请开启新对话。"));
            }
            let paper = app
                .library
                .for_workspace(&s.workspace, &s.instance)
                .paper(&s.workspace, id)?;
            s.origins
                .insert(paper.id, (paper.imported_at, paper.updated_at));
        }
        Ok(())
    }

    // Legacy reader turns need the same immutable scope as cursor-based turns.
    // Serialize only the binding, never a live cursor or any conversation text.
    pub(super) fn reader_scope(&self) -> impl Serialize + '_ {
        let s = &self.state;
        (&s.instance, &s.paper, &s.revision, &s.origins)
    }

    fn parent_present(&self, entries: &VecDeque<Entry>) -> bool {
        self.request.cursor.as_ref().is_none_or(|cursor| {
            entries
                .iter()
                .any(|e| e.cursor == *cursor && e.snapshot.lineage == self.state.lineage)
        })
    }

    pub(super) fn current(&self, app: &App) -> bool {
        let s = &self.state;
        let scoped = app.library.for_workspace(&s.workspace, &s.instance);
        scoped
            .transaction(Some(&s.workspace), false, |db| {
                let mut check = db.prepare(
                    "SELECT 1 FROM papers WHERE workspace=?1 AND id=?2 AND imported_at=?3
                    AND updated_at=?4 AND status='imported'",
                )?;
                for (id, (imported, updated)) in &s.origins {
                    if check
                        .query_row(params![s.workspace, id, imported, updated], |_| Ok(()))
                        .optional()?
                        .is_none()
                    {
                        return Ok(false);
                    }
                }
                Ok(true)
            })
            .unwrap_or(false)
            && app
                .conversations
                .entries()
                .is_ok_and(|queue| self.parent_present(&queue))
    }

    pub(super) fn check_revision(&self, options: &AskOptions) -> Result<()> {
        if options.expected_revision.as_deref() != Some(self.state.revision.as_str()) {
            return Err(ResearchError::ModelChanged.into());
        }
        Ok(())
    }

    pub(super) fn prior(&self) -> Option<Value> {
        let s = &self.state;
        if s.used() >= self.request.budget {
            // A smaller budget or a previously disabled automatic mode can
            // make a saved cursor too large. Bound this one prompt locally,
            // then summarize the original turns once the new reply succeeds.
            let cut = s.cut(self.request.budget);
            let summary = s.extract(cut, (self.request.budget / 4).min(1024));
            return Some(json!({"summary":summary, "turns":s.recent[cut..]}));
        }
        (!s.recent.is_empty() || !s.summary.is_empty()).then(|| s.payload(s.recent.len()))
    }

    async fn compact(&mut self, app: &App, options: &AskOptions) -> Result<()> {
        self.check_revision(options)?;
        let s = &self.state;
        let limit = (self.request.budget / 4).min(1024);
        if s.recent.is_empty() {
            // A summary saved at a higher budget can fill a smaller one by
            // itself. Shorten it locally once, without counting a new turn.
            if s.summary.is_empty() || s.used() < self.request.budget {
                return Err(Error::ContextEmpty);
            }
            self.state.summary = clip(&s.summary, limit);
            self.state.method = "local";
            return Ok(());
        }
        let count = s.cut(self.request.budget);
        let summary = app
            .research
            .summarize_conversation(&s.instance, &s.payload(count), limit, options, &|| {
                self.current(app)
            })
            .await?;
        let (summary, method) = match summary {
            Some(text) => (clip(&text, limit), "model"),
            None => (s.extract(count, limit), "local"),
        };
        self.state.recent.drain(..count);
        self.state.compacted += count;
        self.state.method = method;
        self.state.summary = summary;
        Ok(())
    }

    pub(super) fn ensure_current(&self, app: &App) -> Result<()> {
        if !self.current(app) || self.state.revision != app.research.status().revision {
            return Err(Error::ContextExpired);
        }
        Ok(())
    }

    fn publish(self, app: &App, answer: Option<(&Answer, &[Evidence])>) -> Result<Context> {
        self.ensure_current(app)?;
        let s = &self.state;
        let context = Context {
            cursor: Uuid::new_v4().to_string(),
            budget: self.request.budget,
            used: s.used(),
            turns: s.compacted + s.recent.len(),
            retained: s.recent.len(),
            compacted: s.compacted,
            method: s.method.into(),
            summary: s.summary.clone(),
        };
        let mut queue = app.conversations.entries()?;
        // Check and publish under one lock. Clearing a branch also fences
        // in-flight requests which captured a copy before it was cleared.
        if !self.parent_present(&queue) {
            return Err(Error::ContextExpired);
        }
        // A cancelled or superseded summary must not leave a successful
        // activity entry. A failed journal write must not publish a cursor.
        if let Some((answer, sources)) = answer {
            let scoped = app.library.for_workspace(&s.workspace, &s.instance);
            App::record_answer(&scoped, &s.workspace, sources, answer)?;
        }
        window::publish(
            &mut queue,
            Entry {
                cursor: context.cursor.clone(),
                snapshot: self.state,
                created: Instant::now(),
            },
        );
        Ok(context)
    }

    pub(super) async fn answer(
        mut self,
        app: &App,
        question: &str,
        options: AskOptions,
        sources: &[Evidence],
    ) -> Result<(Answer, Context)> {
        self.check_revision(&options)?;
        for item in sources {
            self.pin_origin(app, &item.paper_id)?;
        }
        let budget = self.request.budget;
        if !self.request.auto && self.state.used() >= budget {
            return Err(Error::ContextFull);
        }
        let answer = app
            .answer_from_sources(
                &self.state.workspace,
                &self.state.instance,
                question,
                options.clone(),
                sources,
                Some(&self),
            )
            .await?;
        self.state.recent.push(Turn {
            user: question.into(),
            assistant: clip(&answer.text, 8192),
        });
        if self.request.auto && self.state.used() * 5 >= budget * 4 {
            self.compact(app, &options).await?;
        }
        let context = self.publish(app, Some((&answer, sources)))?;
        Ok((answer, context))
    }
}

// Only a complete, explicitly anaphoric question may trigger a new search
// using the previous topic. A new subject never inherits old search hits.
fn follow_up(question: &str) -> bool {
    let text = question
        .trim_end_matches(['?', '？', '。', '.', '!', '！'])
        .trim();
    matches!(
        text.to_ascii_lowercase().as_str(),
        "为什么"
            | "为什么呢"
            | "为何"
            | "继续"
            | "请继续"
            | "展开说说"
            | "请展开"
            | "具体呢"
            | "这是什么意思"
            | "这说明什么"
            | "有什么局限"
            | "局限呢"
            | "结论呢"
            | "why"
            | "why is that"
            | "tell me more"
            | "please elaborate"
            | "continue"
            | "what does that mean"
            | "what are its limitations"
    )
}

impl App {
    pub async fn ask_conversation(
        &self,
        ws: &str,
        instance: &str,
        question: &str,
        options: AskOptions,
        conversation: Conversation,
    ) -> Result<(Answer, Context)> {
        let mut session = self
            .conversations
            .open(self, ws, instance, None, conversation)?;
        let question = question.trim();
        // A literal match for "why" in another paper must not change the subject.
        let topic = (!session.state.topic.is_empty() && follow_up(question))
            .then_some((session.state.topic.as_str(), &session.state.topic_papers));
        let sources = self
            .workspace_sources(ws, instance, question, topic)
            .await?;
        if topic.is_none() && !sources.is_empty() {
            session.state.topic = question.into();
            session.state.topic_papers = sources.iter().map(|s| s.paper_id.clone()).collect();
        }
        session.answer(self, question, options, &sources).await
    }

    pub async fn compact_conversation(
        &self,
        ws: &str,
        instance: &str,
        paper_id: Option<&str>,
        options: AskOptions,
        conversation: Conversation,
    ) -> Result<Context> {
        let mut session = self
            .conversations
            .open(self, ws, instance, paper_id, conversation)?;
        session.compact(self, &options).await?;
        session.publish(self, None)
    }

    /// Revoke all branches displayed in a single tab, including regenerated
    /// first turns. Old/evicted cursors are harmless and cannot name another scope.
    pub fn clear_branches(
        &self,
        ws: &str,
        instance: &str,
        paper_id: Option<&str>,
        cursors: &[String],
    ) -> Result<()> {
        self.library.for_workspace(ws, instance).workspace(ws)?;
        if cursors.is_empty()
            || cursors.len() > CAPACITY
            || cursors.iter().any(|v| v.len() > 128 || v.is_empty())
        {
            return Err(Error::Invalid("请核对要清空的会话。"));
        }
        let cursors = cursors.iter().map(String::as_str).collect::<BTreeSet<_>>();
        let mut queue = self.conversations.entries()?;
        let lineages = queue
            .iter()
            .filter(|e| {
                cursors.contains(e.cursor.as_str()) && e.snapshot.matches(ws, instance, paper_id)
            })
            .map(|e| e.snapshot.lineage)
            .collect::<BTreeSet<_>>();
        queue.retain(|e| !lineages.contains(&e.snapshot.lineage));
        Ok(())
    }

    pub fn clear_conversation(
        &self,
        ws: &str,
        instance: &str,
        paper_id: Option<&str>,
        cursor: &str,
    ) -> Result<()> {
        self.library.for_workspace(ws, instance).workspace(ws)?;
        let mut queue = self.conversations.entries()?;
        let lineage = queue
            .iter()
            .find(|e| e.cursor == cursor && e.snapshot.matches(ws, instance, paper_id))
            .ok_or(Error::ContextExpired)?
            .snapshot
            .lineage;
        queue.retain(|e| e.snapshot.lineage != lineage);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budget_counts_ascii_runs_and_preserves_unicode_when_shortening() {
        for (text, cost) in [("", 0), ("abcd", 1), ("abcde", 2), ("中🙂xy文12345", 6)] {
            assert_eq!(estimate(text), cost);
            assert_eq!(clip(text, cost), text);
            for limit in 0..cost {
                assert!(estimate(&clip(text, limit)) <= limit);
            }
        }
        assert_eq!(clip("中🙂xy文12345", 4), "中🙂xy…");
        assert!(!follow_up("为什么另一个项目没有文献？"));
    }

    #[test]
    fn expired_or_evicted_snapshot_cannot_be_published_again() {
        let root = tempfile::tempdir().unwrap();
        let app = App::isolated(root.path()).unwrap();
        let ws = app.library.create_workspace("a", None).unwrap();
        let open = |cursor| {
            app.conversations.open(
                &app,
                "a",
                &ws.instance_id,
                None,
                Conversation {
                    cursor,
                    ..Default::default()
                },
            )
        };
        let first = open(None).unwrap().publish(&app, None).unwrap();
        let pending = open(Some(first.cursor.clone())).unwrap();
        app.conversations.entries().unwrap()[0].created = Instant::now() - LIFETIME;
        assert!(matches!(
            pending.publish(&app, None),
            Err(Error::ContextExpired)
        ));
        let snapshot = open(None).unwrap().state;
        let mut queue = app.conversations.entries().unwrap();
        assert!(queue.is_empty());
        for i in 0..CAPACITY {
            queue.push_back(Entry {
                cursor: i.to_string(),
                snapshot: snapshot.clone(),
                created: Instant::now(),
            });
        }
        drop(queue);
        open(None).unwrap().publish(&app, None).unwrap();
        assert!(matches!(open(Some("0".into())), Err(Error::ContextExpired)));
        assert_eq!(app.conversations.entries().unwrap().len(), CAPACITY);
    }

    #[test]
    fn clearing_the_published_window_revokes_surviving_children_but_not_another_thread() {
        let root = tempfile::tempdir().unwrap();
        let app = App::isolated(root.path()).unwrap();
        let instance = app.library.create_workspace("a", None).unwrap().instance_id;
        let open = |cursor: Option<String>| {
            app.conversations.open(
                &app,
                "a",
                &instance,
                None,
                Conversation {
                    cursor,
                    ..Default::default()
                },
            )
        };
        let publish = |parent| open(parent).unwrap().publish(&app, None).unwrap().cursor;
        let mut owned = VecDeque::new();
        let first = publish(None);
        window::publish(&mut owned, first.clone());
        for _ in 0..CAPACITY - 3 {
            window::publish(&mut owned, publish(None));
        }
        let child = publish(Some(first.clone()));
        window::publish(&mut owned, child.clone());
        let sibling = publish(Some(first.clone()));
        window::publish(&mut owned, sibling.clone());
        let other = publish(None);
        for _ in 0..3 {
            window::publish(&mut owned, publish(None));
        }
        assert!(matches!(open(Some(first)), Err(Error::ContextExpired)));
        let pending = open(Some(child.clone())).unwrap();
        assert!(open(Some(sibling.clone())).is_ok());
        assert_eq!(owned.len(), CAPACITY);
        app.clear_branches("a", &instance, None, owned.make_contiguous())
            .unwrap();
        for key in [child, sibling] {
            assert!(matches!(open(Some(key)), Err(Error::ContextExpired)));
        }
        assert!(matches!(
            pending.publish(&app, None),
            Err(Error::ContextExpired)
        ));
        assert_eq!(app.conversations.entries().unwrap().len(), 1);
        assert!(open(Some(other)).is_ok());
    }

    #[tokio::test]
    async fn local_summary_reduction_includes_exact_capacity_and_never_needs_remote_consent() {
        let root = tempfile::tempdir().unwrap();
        let app = App::isolated(root.path()).unwrap();
        let instance = app.library.create_workspace("a", None).unwrap().instance_id;
        app.research
            .save_provider(crate::research::ProviderEdit {
                provider: "test".into(),
                model: "reader".into(),
                api_format: "openai".into(),
                base_url: "https://example.invalid/v1".into(),
                api_key: Some("synthetic-test-provider-key".into()),
                ..Default::default()
            })
            .unwrap();
        let profile = app.research.status();
        assert!(profile.remote);
        let options = AskOptions {
            expected_revision: Some(profile.revision),
            ..Default::default()
        };
        for used in [1023, 1024, 1025] {
            let mut saved = app
                .conversations
                .open(&app, "a", &instance, None, Conversation::default())
                .unwrap();
            saved.state.summary = "字".repeat(used - 4);
            saved.state.compacted = 1;
            saved.state.method = "model";
            let context = saved.publish(&app, None).unwrap();
            let action = Conversation {
                cursor: Some(context.cursor.clone()),
                budget: 1024,
                auto: false,
                ..Default::default()
            };
            let result = app
                .compact_conversation("a", &instance, None, options.clone(), action.clone())
                .await;
            if used < 1024 {
                assert!(matches!(result, Err(Error::ContextEmpty)));
            } else {
                let reduced = result.unwrap();
                assert_eq!(reduced.method, "local");
                assert_eq!(reduced.used, 260);
                let parent = app
                    .conversations
                    .open(&app, "a", &instance, None, action)
                    .unwrap();
                assert_eq!(parent.state.used(), used);
                assert_eq!(parent.state.method, "model");
            }
        }
        assert!(app.research.runs(&instance, 10).unwrap().is_empty());
    }
}
