//! A cursor is accepted only after the task has finished in the original
//! workspace. The local display history is independent of the model's budget.
mod archives;
mod reveal;
mod threads;
use super::{App, AskOptions, Error, Focus, Result, Runtime, Screen};
use crate::app::{Context, Conversation};
use crate::library::chat_archives::Source;
use crate::research::Answer;
use crate::research::progress::{self, Phase};
pub(super) use archives::Save;
use ratatui::{style::Style, text::Span};
pub(super) use reveal::INTERVAL as REVEAL_MS;
use std::{
    collections::VecDeque,
    io::{self, IsTerminal},
    time::{Duration, Instant},
};
pub(super) use threads::{ChatBook, Removal};
use tokio::sync::mpsc::Receiver;
use unicode_width::UnicodeWidthStr;

const SPINNER: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];

fn motion_allowed(interactive: bool, term: &str, reduce: &str) -> bool {
    interactive
        && !term.eq_ignore_ascii_case("dumb")
        && matches!(
            reduce.trim().to_ascii_lowercase().as_str(),
            "" | "0" | "no" | "off" | "false"
        )
}

fn animate() -> bool {
    motion_allowed(
        io::stdout().is_terminal(),
        &std::env::var("TERM").unwrap_or_default(),
        &std::env::var("REDUCE_MOTION").unwrap_or_default(),
    )
}

pub(super) struct Activity {
    events: Receiver<Phase>,
    steps: Vec<&'static str>,
    started: Instant,
    animate: bool,
    manual: bool,
}

impl Activity {
    fn new(events: Receiver<Phase>, manual: bool) -> Self {
        Self {
            events,
            steps: Vec::new(),
            started: Instant::now(),
            animate: animate(),
            manual,
        }
    }

    fn drain(&mut self) {
        while let Ok(phase) = self.events.try_recv() {
            let label = match phase {
                Phase::Idle => continue,
                Phase::Retrieving if self.manual => continue,
                Phase::Retrieving => "检索文献",
                Phase::Reviewing => "复核证据",
                Phase::Generating => "生成回答",
                Phase::Receiving => "接收模型响应",
                Phase::Compacting => "压缩上下文",
            };
            if self.steps.last() != Some(&label) {
                self.steps.push(label);
            }
        }
    }

    fn label(&self, elapsed: Duration) -> String {
        let stage = self.steps.last().copied().unwrap_or("处理");
        let status = format!("正在{stage}…  Esc 取消");
        if !self.animate {
            return status;
        }
        let frame = (elapsed.as_millis() / 160 % SPINNER.len() as u128) as usize;
        format!("{} {status}", SPINNER[frame])
    }

    pub(super) fn status(&mut self) -> String {
        self.drain();
        self.label(self.started.elapsed())
    }

    pub(super) fn finish(mut self) -> Vec<&'static str> {
        // A fast model can finish multiple stages between two UI frames.
        self.drain();
        self.steps
    }
}

pub(super) enum Completion {
    Page(String),
    Search {
        body: String,
        targets: Vec<crate::library::ReaderTarget>,
    },
    Chat {
        context: Context,
        turn: Option<Reply>,
    },
}

#[derive(Default)]
struct ChatSession {
    id: u64,
    title: String,
    named: bool,
    pinned: bool,
    // History and archive text remains a question through edits and switches.
    recalled_draft: bool,
    draft: String,
    caret: usize,
    context: Option<Context>,
    recent: VecDeque<Turn>,
}

struct Turn {
    number: usize,
    question: String,
    answer: Reply,
    steps: Vec<&'static str>,
}

// Citation numbers refer to the original source order. Keep excerpts out of
// the public answer even when the terminal renders them immediately after it.
pub(super) struct Reply {
    text: String,
    sources: Vec<(Source, String)>,
    citations: Vec<usize>,
}

impl Reply {
    fn new(answer: Answer) -> Result<Self> {
        if answer
            .citations
            .iter()
            .any(|n| !(1..=answer.sources.len()).contains(n))
        {
            return Err(Error::Internal);
        }
        Ok(Self {
            text: answer.text,
            sources: answer
                .sources
                .into_iter()
                .map(|s| {
                    (
                        Source {
                            title: s.title,
                            page: s.page,
                        },
                        s.text,
                    )
                })
                .collect(),
            citations: answer.citations,
        })
    }

    fn references(&self) -> String {
        let mut text = String::new();
        for &n in &self.citations {
            let (source, excerpt) = &self.sources[n - 1];
            text.push_str(&format!(
                "\n\n[{n}] {}   ·   第 {} 页\n{excerpt}",
                source.title, source.page
            ));
        }
        text
    }
}

#[cfg(test)]
impl From<&str> for Reply {
    fn from(text: &str) -> Self {
        Self {
            text: text.into(),
            sources: vec![],
            citations: vec![],
        }
    }
}

impl Turn {
    fn matches(&self, keyword: &str) -> bool {
        self.question.to_lowercase().contains(keyword)
            || self.answer.text.to_lowercase().contains(keyword)
            || self.answer.references().to_lowercase().contains(keyword)
    }

    fn long_question(&self) -> bool {
        self.question.contains('\n') || self.question.width() > 72
    }

    fn append(&self, body: &mut String, expanded: bool) {
        body.push_str(&format!("第 {} 轮 · ", self.number));
        if expanded || !self.long_question() {
            body.push_str(&self.question);
        } else {
            // Keep the answer visible at the minimum terminal width. Never cut
            // a combining sequence or move the public steps into the question.
            let first = Span::raw(self.question.lines().next().unwrap_or_default());
            let mut cells = 0;
            for grapheme in first.styled_graphemes(Style::default()) {
                cells += grapheme.symbol.width();
                if cells > 20 {
                    break;
                }
                body.push_str(grapheme.symbol);
            }
            body.push('…');
        }
        if expanded && !self.steps.is_empty() {
            body.push('\n');
            body.push_str(&self.steps.join(" → "));
        }
        body.push_str("\n\n");
        body.push_str(&self.answer.text);
        body.push_str(&self.answer.references());
    }
}

#[derive(Default)]
pub(super) struct Transcript {
    archives: Option<archives::Browser>,
    reveal: Option<reveal::Reveal>,
    filter: Option<String>,
    listing: bool,
    expanded: bool,
    has_steps: bool,
    has_long_question: bool,
}

fn method(context: &Context) -> &'static str {
    match context.method.as_str() {
        "model" => "模型摘要",
        "local" => "本地摘要",
        _ => "未压缩",
    }
}

impl Screen {
    pub(super) fn browsing_archives(&self) -> bool {
        self.page == 4 && self.transcript.archives.is_some()
    }

    fn chat(&self) -> Option<&ChatSession> {
        Some(self.chats.get(&self.ws.as_ref()?.instance_id)?.current())
    }

    fn context(&self) -> Option<&Context> {
        self.chat()?.context.as_ref()
    }

    pub(super) fn context_status(&self, width: u16) -> String {
        let context = self.context();
        let used = context.map_or(0, |c| c.used);
        let budget = context.map_or_else(|| Conversation::default().budget, |c| c.budget);
        let percent = (used * 100 / budget.max(1)).min(100);
        let ring = match percent {
            0 => "○",
            1..=37 => "◔",
            38..=62 => "◑",
            63..=89 => "◕",
            _ => "●",
        };
        let id = self.chat().map_or(1, |c| c.id);
        let label = format!("#{id}  {ring} 上下文 {percent}%  ≈{used}/{budget} Token");
        if width < 55 {
            return label;
        }
        let extra = context.map_or(String::new(), |c| {
            if c.compacted == 0 {
                format!("{} 轮", c.turns)
            } else {
                format!("{} · 已压缩 {} 轮", method(c), c.compacted)
            }
        });
        format!("{label}  {extra}")
    }

    fn context_detail(&self) -> String {
        let mut text = format!(
            "{}\n\n按历史文本估算，不含本次检索、系统指令和回复预留。\n使用量达到 80% 时自动压缩。也可输入 /compact 立即压缩，/new 开始新对话。",
            self.context_status(u16::MAX)
        );
        if let Some(c) = self.context() {
            text.push_str(&format!(
                "\n\n共 {} 轮  ·  保留原文 {} 轮  ·  已压缩 {} 轮",
                c.turns, c.retained, c.compacted
            ));
            if !c.summary.is_empty() {
                text.push_str(&format!("\n\n{}\n{}", method(c), c.summary));
            }
        }
        text
    }

    pub(super) fn recalled_draft(&self) -> bool {
        self.chat().is_some_and(|chat| chat.recalled_draft)
    }

    pub(super) fn begin_chat_input(&mut self, recalled: bool) -> Result<()> {
        self.chat_book()?.current_mut().recalled_draft = recalled;
        Ok(())
    }

    pub(super) fn recall_question(&mut self) {
        if self.browsing_archives() {
            return self.choose_archive_question();
        }
        if !self.text().is_empty() {
            self.notice = "已保留当前草稿。请清空后再调回问题。".into();
            return;
        }
        if self.transcript.listing {
            self.notice = "请先用 /history 返回当前对话，再调回问题。".into();
            return;
        }
        let filter = self.transcript.filter.as_deref();
        if let Some(question) = self
            .chat()
            .and_then(|c| {
                c.recent
                    .iter()
                    .find(|turn| filter.is_none_or(|key| !key.is_empty() && turn.matches(key)))
            })
            .map(|turn| turn.question.clone())
            .filter(|q| !q.is_empty())
        {
            self.insert_text(&question, true);
        } else {
            self.notice = "暂无可调回的问题。".into();
        }
    }

    fn show_turns(&mut self, filter: Option<String>, expanded: bool) -> String {
        if filter.as_deref() == Some("") {
            self.transcript = Transcript {
                filter,
                ..Transcript::default()
            };
            return "输入 /find 关键词，在最近八轮问答中查找。".into();
        }
        let matches = self
            .chat()
            .into_iter()
            .flat_map(|chat| &chat.recent)
            .filter(|turn| filter.as_ref().is_none_or(|keyword| turn.matches(keyword)))
            .collect::<Vec<_>>();
        let mut body = if filter.is_some() {
            format!("匹配 {} 轮  ·  /history 返回最近问答\n\n", matches.len())
        } else if matches.is_empty() {
            "向当前工作区的文献提问。".to_owned()
        } else {
            String::new()
        };
        let has_steps = matches.iter().any(|turn| !turn.steps.is_empty());
        let has_long_question = matches.iter().any(|turn| turn.long_question());
        for (i, turn) in matches.into_iter().enumerate() {
            if i > 0 {
                body.push_str("\n\n────────────────\n\n");
            }
            turn.append(&mut body, expanded);
        }
        if let Some(scope) = self.chat().and_then(ChatSession::truncation) {
            body.push_str("\n\n");
            body.push_str(&scope);
        }
        self.transcript = Transcript {
            archives: None,
            reveal: None,
            filter,
            listing: false,
            expanded,
            has_steps,
            has_long_question,
        };
        body
    }

    pub(super) fn chat_body(&mut self) -> String {
        self.show_turns(None, false)
    }

    pub(super) fn stage_title(&self) -> Option<&'static str> {
        if self.page != 4 || self.ws.is_none() || !matches!(self.focus, Focus::Editor | Focus::Nav)
        {
            return None;
        }
        if self.task.is_none() && self.transcript.has_long_question {
            return Some(
                match (self.transcript.expanded, self.transcript.has_steps) {
                    (true, true) => "▾ 收起问题和步骤  F2",
                    (false, true) => "▸ 展开问题和步骤  F2",
                    (true, false) => "▾ 收起完整问题  F2",
                    (false, false) => "▸ 展开完整问题  F2",
                },
            );
        }
        let visible = self.task.as_ref().map_or(self.transcript.has_steps, |t| {
            t.progress.as_ref().is_some_and(|a| !a.steps.is_empty())
        });
        visible.then_some(if self.transcript.expanded {
            "▾ 收起处理步骤  F2"
        } else {
            "▸ 展开处理步骤  F2"
        })
    }

    pub(super) fn toggle_steps(&mut self) {
        self.transcript.expanded = !self.transcript.expanded;
        self.scroll = 0;
        if self.task.is_none() {
            let filter = self.transcript.filter.take();
            self.body = self.show_turns(filter, self.transcript.expanded);
        }
    }

    pub(super) fn active_steps(&self) -> Option<String> {
        let activity = self.task.as_ref()?.progress.as_ref()?;
        (self.transcript.expanded && self.stage_title().is_some())
            .then(|| activity.steps.join(" → "))
    }

    pub(super) fn commit_chat(
        &mut self,
        context: Context,
        turn: Option<Reply>,
        steps: Vec<&'static str>,
    ) -> String {
        let Some(workspace) = &self.ws else {
            return String::new();
        };
        // A slot is reserved before a model request can start.
        let chat = self
            .chats
            .entry(workspace.instance_id.clone())
            .or_default()
            .current_mut();
        let number = context.turns;
        chat.context = Some(context);
        if let Some(answer) = turn {
            let answer_bytes = answer.text.len() + answer.references().len();
            let question = self.drafts[self.page].trim().to_owned();
            chat.recalled_draft = false;
            chat.name_from_first(&question);
            chat.recent.push_front(Turn {
                number,
                question,
                answer,
                steps,
            });
            chat.recent.truncate(8);
            let body = self.chat_body();
            self.transcript.reveal = reveal::Reveal::new(&body, answer_bytes, animate());
            body
        } else {
            self.transcript = Transcript::default();
            self.context_detail()
        }
    }

    pub(super) fn submit_chat(
        &mut self,
        app: &App,
        rt: &Runtime,
        ws: &str,
        instance: &str,
        value: String,
    ) -> Result<()> {
        if self.task.is_some() {
            return Err(Error::Invalid("请先等待问答完成，或按 Esc 取消。"));
        }
        self.chat_book()?;
        if self.focus == Focus::Consent && self.removal.is_some() {
            return self.confirm_removal(app, ws, instance);
        }
        if self.focus == Focus::Consent && self.archive_save.is_some() {
            return self.confirm_archive(app, ws, instance);
        }
        let compact = value == "/compact";
        if self.browsing_archives() && (!value.starts_with('/') || compact) {
            return Err(Error::Invalid("存档只读。按 Esc 返回当前对话，保留输入。"));
        }
        if value.starts_with('/') && (!compact || self.context().is_none_or(|c| c.retained == 0)) {
            return self.local_chat(app, &value);
        }
        let cursor = self.context().map(|c| c.cursor.clone());
        let options = if self.focus == Focus::Consent {
            if self.query != "YES" {
                return Err(Error::Invalid("请输入 YES 确认本次发送，或按 Esc 取消。"));
            }
            self.pending.take().ok_or(Error::Forbidden)?
        } else {
            let model = app.research.status();
            if model.key_locked {
                return Err(Error::Invalid("密钥不可用，请在模型配置中重新输入或清除。"));
            }
            let options = AskOptions {
                allow_remote: model.remote,
                multi_agent: app.library.multi_agent()?,
                resume: false,
                expected_revision: Some(model.revision),
            };
            if model.remote {
                self.transcript = Transcript::default();
                let purpose = if compact {
                    "将当前会话的较早对话发送给模型生成摘要。"
                } else {
                    "将发送问题、当前文献片段和对话上下文。达到预算时会额外调用模型生成摘要。"
                };
                self.body = format!(
                    "{purpose}\n\n{}  ·  {}\n{}\n\n请核实数据授权，输入 YES 同意，Esc 取消。",
                    model.provider, model.model, model.base_url
                );
                self.pending = Some(options);
                self.focus(Focus::Consent);
                return Ok(());
            }
            options
        };
        self.focus(Focus::Editor);
        self.body = self.chat_body();
        let (app, ws, instance) = (app.clone(), ws.to_owned(), instance.to_owned());
        let conversation = Conversation {
            cursor,
            ..Default::default()
        };
        let id = uuid::Uuid::new_v4().to_string();
        let (work, events) = progress::observe(async move {
            let work = async {
                if compact {
                    let context = app
                        .compact_conversation(&ws, &instance, None, options, conversation)
                        .await?;
                    return Ok(Completion::Chat {
                        context,
                        turn: None,
                    });
                }
                let (answer, context) = app
                    .ask_conversation(&ws, &instance, &value, options, conversation)
                    .await?;
                Ok(Completion::Chat {
                    context,
                    turn: Some(Reply::new(answer)?),
                })
            };
            app.research
                .progress
                .track(Some(&id), &ws, &instance, None, work)
                .await
        });
        self.start_task(rt, Some(Activity::new(events, compact)), work);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
    use ratatui::{Terminal, backend::TestBackend};

    pub(super) fn render(screen: &mut Screen, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| super::super::view::render(frame, screen))
            .unwrap();
        terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>()
            .replace(' ', "")
    }

    fn f2(screen: &mut Screen, app: &App, rt: &Runtime) {
        let key = Event::Key(KeyEvent::new(KeyCode::F(2), KeyModifiers::NONE));
        assert!(!screen.event(key, app, rt).unwrap());
    }

    #[test]
    fn reduced_motion_and_inactive_terminals_keep_static_status_and_capture_fast_steps() {
        assert!(motion_allowed(true, "xterm", ""));
        assert!(motion_allowed(true, "xterm", "0"));
        assert!(!motion_allowed(true, "xterm", "1"));
        assert!(!motion_allowed(true, "xterm", "TRUE"));
        assert!(!motion_allowed(true, "dumb", ""));
        assert!(!motion_allowed(false, "xterm", "0"));
        let (sender, events) = tokio::sync::mpsc::channel(8);
        let mut activity = Activity::new(events, false);
        activity.animate = false;
        for phase in [
            Phase::Retrieving,
            Phase::Reviewing,
            Phase::Reviewing,
            Phase::Generating,
        ] {
            sender.try_send(phase).unwrap();
        }
        assert_eq!(activity.status(), "正在生成回答…  Esc 取消");
        let tick = Duration::from_millis(160);
        assert_eq!(activity.label(Duration::ZERO), activity.label(tick));
        activity.animate = true;
        assert_ne!(activity.label(Duration::ZERO), activity.label(tick));
        sender.try_send(Phase::Receiving).unwrap();
        activity.animate = false;
        assert_eq!(activity.status(), "正在接收模型响应…  Esc 取消");
        sender.try_send(Phase::Compacting).unwrap();
        assert_eq!(
            activity.finish(),
            [
                "检索文献",
                "复核证据",
                "生成回答",
                "接收模型响应",
                "压缩上下文"
            ]
        );
    }

    #[test]
    fn offscreen_chat_renders_live_stages_and_toggles_filtered_history_without_losing_drafts() {
        use axum::{Json, Router, routing::post};
        use serde_json::json;
        use std::sync::{Arc, mpsc};
        let dir = tempfile::tempdir().unwrap();
        let app = App::isolated(dir.path()).unwrap();
        let rt = Runtime::new().unwrap();
        let ws = app.library.create_workspace("paper", None).unwrap();
        app.library
            .import_bytes_with_metadata(
                "paper",
                "trial.txt",
                b"quartzprobe. verified excerpt.",
                Default::default(),
            )
            .unwrap();
        let (tx, calls) = mpsc::channel();
        let held = Arc::new(tokio::sync::Notify::new());
        let release = held.clone();
        let model = Router::new().route("/v1/chat/completions", post(move || {
            let release = release.clone();
            tx.send(()).unwrap();
            async move {
                release.notified().await;
                Json(json!({"choices":[{"finish_reason":"stop","message":{"content":"Full answer [1]"}}]}))
            }
        }));
        let listener = rt
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
            .unwrap();
        let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
        let worker = rt.spawn(async move { axum::serve(listener, model).await.unwrap() });
        app.research
            .save_provider(crate::research::ProviderEdit {
                provider: "proxy".into(),
                model: "demo".into(),
                base_url: endpoint,
                api_format: "openai".into(),
                ..Default::default()
            })
            .unwrap();
        let mut screen = Screen::new(Some(ws));
        screen.select(4, &app);
        screen.focus(Focus::Editor);
        screen.insert("quartzprobe");
        screen.submit(&app, &rt).unwrap();
        calls.recv_timeout(Duration::from_secs(5)).unwrap();
        screen.poll(&app);
        let pending = render(&mut screen, 100, 28);
        assert!(pending.contains("正在生成回答") && !pending.contains("Fullanswer"));
        f2(&mut screen, &app, &rt);
        let timeline = "检索文献→生成回答";
        assert!(render(&mut screen, 38, 12).contains(timeline));
        assert_eq!(screen.text(), "quartzprobe");
        held.notify_one();
        let deadline = Instant::now() + Duration::from_secs(5);
        while screen.task.is_some() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
            screen.poll(&app);
        }
        let result = render(&mut screen, 100, 28);
        assert!(result.contains("展开处理步骤") && !result.contains(timeline));
        assert!(result.contains("Fullanswer[1]") && result.contains("verifiedexcerpt."));
        screen.insert("next draft");
        f2(&mut screen, &app, &rt);
        assert!(render(&mut screen, 100, 28).contains(timeline));
        assert_eq!(screen.text(), "next draft");
        f2(&mut screen, &app, &rt);
        assert_eq!(screen.cursor, "next draft".len());
        let context = screen.context().unwrap().clone();
        screen.commit_chat(
            context,
            Some("other question\n\nother answer".into()),
            vec!["检索文献"],
        );
        screen.drafts[4].clear();
        screen.cursor = 0;
        screen.insert("/find FULL");
        screen.submit(&app, &rt).unwrap();
        f2(&mut screen, &app, &rt);
        let filtered = render(&mut screen, 100, 28);
        assert!(filtered.contains(timeline) && !filtered.contains("otheranswer"));
        assert!(filtered.contains("Fullanswer[1]") && filtered.contains("verifiedexcerpt."));
        screen.insert("/history");
        screen.submit(&app, &rt).unwrap();
        let history = render(&mut screen, 100, 28);
        assert!(history.contains(timeline) && history.contains("otheranswer"));
        screen.focus(Focus::Consent);
        screen.query = "YES".into();
        let before = screen.body.clone();
        f2(&mut screen, &app, &rt);
        assert_eq!(screen.body, before);
        assert_eq!(screen.text(), "YES");
        assert!(screen.stage_title().is_none());
        assert!(calls.try_recv().is_err());

        // The same mock server sees the old cursor resume, then a separate first
        // turn. Deleting the old chat must revoke only its own lineage.
        screen.focus(Focus::Editor);
        screen.drafts[4].clear();
        screen.cursor = 0;
        for (commands, turns) in [(&["/new", "/switch 1"][..], 2), (&["/switch 2"][..], 1)] {
            for &command in commands {
                screen.insert(command);
                screen.submit(&app, &rt).unwrap();
                assert!(screen.task.is_none());
            }
            screen.insert("quartzprobe");
            screen.submit(&app, &rt).unwrap();
            calls.recv_timeout(Duration::from_secs(5)).unwrap();
            held.notify_one();
            let deadline = Instant::now() + Duration::from_secs(5);
            while screen.task.is_some() {
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(5));
                screen.poll(&app);
            }
            assert_eq!(screen.context().unwrap().turns, turns);
        }
        let instance = screen.workspace().unwrap().instance_id.clone();
        let surviving_cursor = screen.context().unwrap().cursor.clone();
        screen.insert("/switch 1");
        screen.submit(&app, &rt).unwrap();
        let removed = screen.context().unwrap().cursor.clone();
        screen.insert("/switch 2");
        screen.submit(&app, &rt).unwrap();
        screen.insert("/delete 1");
        screen.submit(&app, &rt).unwrap();
        screen.insert("YES");
        screen.submit(&app, &rt).unwrap();
        assert!(matches!(
            app.clear_conversation("paper", &instance, None, &removed),
            Err(Error::ContextExpired)
        ));
        app.clear_conversation("paper", &instance, None, &surviving_cursor)
            .unwrap();
        assert!(calls.try_recv().is_err());
        worker.abort();
    }

    #[test]
    fn folded_questions_retain_full_text_for_recall_search_and_step_order() {
        use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
        let dir = tempfile::tempdir().unwrap();
        let app = App::isolated(dir.path()).unwrap();
        let rt = Runtime::new().unwrap();
        let ws = app.library.create_workspace("fold", None).unwrap();
        let mut screen = Screen::new(Some(ws));
        screen.select(4, &app);
        screen.focus(Focus::Editor);
        render(&mut screen, 38, 12);
        let question = format!("首行👩‍🔬\n\n{}\n可定位的末行", "长段落".repeat(300));
        screen
            .event(Event::Paste(question.clone()), &app, &rt)
            .unwrap();
        screen.body = screen.commit_chat(
            Context {
                cursor: "private-cursor".into(),
                used: 256,
                budget: 4096,
                turns: 1,
                retained: 1,
                compacted: 0,
                method: "none".into(),
                summary: String::new(),
            },
            Some("答复首行\n\n[1] 来源".into()),
            vec!["检索文献", "复核证据"],
        );
        screen.drafts[4].clear();
        screen.cursor = 0;
        let compact = render(&mut screen, 38, 12);
        assert!(compact.contains("答复首行") && compact.contains("展开问题"));
        assert!(!screen.body.contains("可定位") && !screen.body.contains("private-cursor"));
        let click = Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: screen.stage_area.x,
            row: screen.stage_area.y,
            modifiers: KeyModifiers::NONE,
        });
        screen.event(click, &app, &rt).unwrap();
        assert!(
            screen
                .body
                .contains("可定位的末行\n检索文献 → 复核证据\n\n答复首行")
        );
        assert!(screen.body.ends_with("[1] 来源"));
        render(&mut screen, 38, 12);
        screen.scroll = screen.max_scroll;
        f2(&mut screen, &app, &rt);
        assert_eq!(screen.scroll, 0);
        assert!(render(&mut screen, 38, 12).contains("答复首行"));
        screen
            .event(Event::Paste("/find\n可定位".into()), &app, &rt)
            .unwrap();
        screen
            .event(
                Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
                &app,
                &rt,
            )
            .unwrap();
        assert!(screen.body.contains("匹配 1 轮") && screen.task.is_none());
        screen
            .event(
                Event::Key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL)),
                &app,
                &rt,
            )
            .unwrap();
        assert_eq!(screen.text(), question);
        screen.start(&rt, std::future::pending());
        screen
            .event(
                Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
                &app,
                &rt,
            )
            .unwrap();
        assert!(screen.focus == Focus::Editor && screen.task.is_none());
        assert_eq!(screen.text(), question);
    }

    #[test]
    fn context_commands_are_scoped_to_the_workspace_generation() {
        let dir = tempfile::tempdir().unwrap();
        let app = App::isolated(dir.path()).unwrap();
        let rt = Runtime::new().unwrap();
        let a = app.library.create_workspace("one", None).unwrap();
        let b = app.library.create_workspace("two", None).unwrap();
        let mut screen = Screen::new(Some(a.clone()));
        screen.select(4, &app);
        screen.focus(Focus::Editor);
        screen.insert("/compact");
        screen.submit(&app, &rt).unwrap();
        assert!(screen.task.is_none() && screen.body.contains("没有可压缩"));
        screen.insert("first question");
        screen.commit_chat(
            Context {
                cursor: "private-cursor".into(),
                used: 1024,
                budget: 4096,
                turns: 4,
                compacted: 3,
                retained: 1,
                summary: "earlier topic".into(),
                method: "local".into(),
            },
            Some("latest reply".into()),
            vec![],
        );
        assert!(screen.context_status(38).contains("25%"));
        screen.drafts[4].clear();
        screen.cursor = 0;
        screen.insert("/find LATEST");
        screen.submit(&app, &rt).unwrap();
        assert!(screen.body.contains("匹配 1 轮") && screen.body.contains("latest reply"));
        assert!(screen.task.is_none());
        screen.recall_question();
        screen.recall_question();
        assert_eq!(screen.text(), "first question");
        screen.drafts[4].clear();
        screen.cursor = 0;
        screen.insert("/context");
        screen.submit(&app, &rt).unwrap();
        assert!(screen.body.contains("earlier topic") && screen.body.contains("本地摘要"));
        assert!(!screen.body.contains("private-cursor"));
        screen.switch_workspace(b);
        assert!(screen.context().is_none());
        assert!(!screen.chat_body().contains("latest reply"));
        screen.switch_workspace(a);
        assert!(screen.chat_body().contains("latest reply"));
        app.library.delete_workspace("one", "one").unwrap();
        screen.switch_workspace(app.library.create_workspace("one", None).unwrap());
        screen.insert("/new");
        screen.submit(&app, &rt).unwrap();
        assert!(screen.context().is_none() && !screen.body.contains("earlier topic"));
    }
}
