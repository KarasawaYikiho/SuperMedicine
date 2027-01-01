//! The application owns retrieval and binds the user's consent to a model and
//! workspace snapshot. UI clients never supply evidence or storage locations.
mod conversation;
mod reader;
use crate::{
    library::{Library, LibraryError},
    research::{Answer, AskOptions, Evidence, Research, ResearchError},
};
pub use conversation::{Context, Conversation};
pub(crate) use reader::{PaperQuestion, ReaderTurn};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;
use thiserror::Error;
use tokio::sync::Semaphore;

#[derive(Debug, Error)]
pub enum Error {
    #[error(transparent)]
    Library(#[from] LibraryError),
    #[error(transparent)]
    Research(#[from] ResearchError),
    #[error("{0}")]
    Invalid(&'static str),
    #[error("本篇对话上下文已失效，请清空对话后重试。")]
    ReaderHistoryExpired,
    #[error("对话上下文已过期或所属工作区、文献、模型已更改，请开启新对话。")]
    ContextExpired,
    #[error("对话上下文已满，请压缩历史、增加预算或开启新对话。")]
    ContextFull,
    #[error("尚无可压缩的问答。")]
    ContextEmpty,
    #[error("该资源不存在，请刷新后重试。")]
    Missing,
    #[error("在线文献服务不可用或返回记录异常，请核对来源后重试。")]
    Online,
    #[error("请求与当前页面或工作区不匹配，请刷新后重试。")]
    Forbidden,
    #[error("当前有其他任务正在处理，请稍后重试。")]
    Busy,
    #[error("服务未能完成请求，请重新打开工作台并检查数据目录。")]
    Internal,
}
impl Error {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Library(e) => e.code(),
            Self::Research(e) => e.code(),
            Self::Invalid(_) => "invalid_input",
            Self::ReaderHistoryExpired => "reader_history_expired",
            Self::ContextExpired => "context_expired",
            Self::ContextFull => "context_full",
            Self::ContextEmpty => "context_empty",
            Self::Missing => "not_found",
            Self::Online => "literature_unavailable",
            Self::Forbidden => "forbidden",
            Self::Busy => "busy",
            Self::Internal => "internal_error",
        }
    }
}
pub type Result<T> = std::result::Result<T, Error>;

pub fn permission_status() -> Value {
    json!({"mode":"sandbox","status":"用户通过界面提交文献，模型不能读写文件或执行命令。","authorized_external_roots":[]})
}

/// A portable binary has no Cargo test harness. Exercise the installed code
/// in an empty directory without reading user settings or launching commands.
pub fn self_test() -> Result<Value> {
    let root = tempfile::tempdir().map_err(|_| Error::Internal)?;
    let lib = Library::open(root.path())?;
    let research = Research::isolated(root.path())?;
    let ws = lib.create_workspace("self-test", None)?;
    let scoped = lib.for_workspace(&ws.id, &ws.instance_id);
    let item = scoped.import_bytes_with_metadata(
        &ws.id,
        "test.txt",
        b"quartzprobe",
        Default::default(),
    )?;
    let hits = scoped.search(&ws.id, "quartzprobe", 2)?;
    if hits.len() != 1 || hits[0].paper_id != item.paper.id || hits[0].text != "quartzprobe" {
        return Err(Error::Internal);
    }
    let id = "stats.descriptive";
    crate::tools::enable(&scoped, &ws.id, &[id.into()])?;
    let sample = crate::tools::run(&scoped, &ws.id, "rust", id, json!({"data":[1,3,5]}))?;
    if sample["output"]["mean"] != 3. || sample["output"]["std"] != 2. {
        return Err(Error::Internal);
    }
    scoped.delete_workspace(&ws.id, &ws.id)?;
    lib.health()?;
    research.health()?;
    drop(scoped);
    drop(lib);
    root.close().map_err(|_| Error::Internal)?;
    Ok(json!({
        "status":"ok","runtime":"rust","isolated":true,
        "checks":["workspace","import","retrieval","stats.descriptive","rag","harness"],
        "maintainer_suite":{"status":"unavailable","reason":"source_tests_not_installed",
        "message":"独立程序不包含源码测试套件。维护者可在获准构建的源码副本中运行 cargo test --locked。"}
    }))
}

#[test]
fn self_test_exercises_installed_code_in_a_disposable_store() {
    let result = self_test().unwrap();
    assert_eq!(result["isolated"], true);
    assert_eq!(result["maintainer_suite"]["status"], "unavailable");
}

#[derive(Clone)]
pub struct App {
    pub library: Library,
    pub research: Research,
    jobs: Arc<Semaphore>,
    reader_history: reader::History,
    conversations: conversation::Store,
}

impl App {
    pub fn open(root: &Path) -> Result<Self> {
        Self::open_with(root, Research::from_env)
    }

    #[cfg(test)]
    pub(crate) fn isolated(root: &Path) -> Result<Self> {
        Self::open_with(root, Research::isolated)
    }

    fn open_with(
        root: &Path,
        open_research: fn(&Path) -> std::result::Result<Research, ResearchError>,
    ) -> Result<Self> {
        let library = Library::open(root)?;
        let research = open_research(root)?;
        Ok(Self {
            library,
            research,
            jobs: Arc::new(Semaphore::new(4)),
            reader_history: reader::History::default(),
            conversations: conversation::Store::default(),
        })
    }
    /// Share one limit across parsing, numerical work, rendering and retrieval.
    /// A cancelled HTTP request cannot free the slot while its worker is running.
    pub(crate) async fn blocking<T: Send + 'static>(
        &self,
        job: impl FnOnce() -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let permit = self
            .jobs
            .clone()
            .try_acquire_owned()
            .map_err(|_| Error::Busy)?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            job()
        })
        .await
        .map_err(|_| Error::Internal)?
    }
    pub fn settings(&self) -> Result<Value> {
        Ok(
            json!({"application_log":{"max_total_bytes":self.library.log_limit()?},
        "agents":{"mode":if self.library.multi_agent()?{"multi"}else{"single"}},
        "permission":permission_status(),"rag":{"provider":"local"},"experiment_guide":{"enabled":false},
        "study_records":{"templates":crate::records::catalog().len()}}),
        )
    }
    pub fn status(&self) -> Result<Value> {
        let model = self.research.status();
        let workspaces = self.library.workspaces()?;
        Ok(json!({
            "version":env!("CARGO_PKG_VERSION"), "runtime":"rust",
            "credential_storage":if cfg!(windows) {"windows_dpapi_user"} else {"local_plaintext"},
            "capabilities":["library","reader","chat","history","experiences","models","diagnostics","online","logs","statistics","tools","figure","standards","self-evolution","monitor"],
            "workspace_count":workspaces.len(),"paper_count":workspaces.iter().map(|w|w.paper_count).sum::<u64>(),
            "config_initialized":model.configured,"llm_provider":model.provider,"model":model,
            "multi_agent":self.library.multi_agent()?,"required":["harness","rag"],
            "required_runtime":{"harness":{"healthy":self.research.health().is_ok()},"rag":{"healthy":self.library.health().is_ok()}}
        }))
    }
    pub fn diagnostics(&self) -> Result<Value> {
        self.library.health()?;
        self.research.health()?;
        let model = self.research.status();
        let now = time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)
            .map_err(|_| Error::Internal)?;
        let providers = self.research.providers()?;
        let workspaces = self.library.workspaces()?;
        let logs = self.library.log_limit()?;
        let config = json!({"ok":true,"exists":true,"checked_at":now,"providers":providers.len(),"log_limit":logs});
        let llm = json!({"ok":model.configured,"provider":model.provider,"model":model.model,
            "checked_at":now,"network_tested":false,"missing":if model.configured {vec![]} else {vec!["服务配置或密钥"]}});
        let install = json!({"ok":true,"mode":"Rust","checked_at":now,"checks":{
            "library":{"ok":true,"label":"本地文献库","detail":format!("{} 个工作区",workspaces.len())},
            "runtime":{"ok":true,"label":"运行记录","detail":"可读取本地配置"}
        }});
        Ok(
            json!({"ok":model.configured,"config":config,"llm":llm,"install":install,
            "required_runtime":{"harness":{"healthy":true},"rag":{"healthy":true}}}),
        )
    }

    pub async fn ask(
        &self,
        ws: &str,
        instance: &str,
        question: &str,
        options: AskOptions,
    ) -> Result<Answer> {
        let sources = self.workspace_sources(ws, instance, question, None).await?;
        self.answer_from_sources(ws, instance, question.trim(), options, &sources, None)
            .await
    }

    async fn workspace_sources(
        &self,
        ws: &str,
        instance: &str,
        question: &str,
        topic: Option<(&str, &BTreeSet<String>)>,
    ) -> Result<Vec<crate::library::Evidence>> {
        let library = self.library.for_workspace(ws, instance);
        let key = ws.to_owned();
        let question = question.trim();
        if question.is_empty() || question.chars().count() > 4000 {
            return Err(Error::Invalid("请填写 1 到 4000 字的问题。"));
        }
        let query = topic.map_or(question, |(q, _)| q).to_owned();
        let papers = topic.map(|(_, ids)| ids.clone());
        self.blocking(move || Ok(library.search_within(&key, &query, 6, papers.as_ref())?))
            .await
    }

    async fn answer_from_sources(
        &self,
        ws: &str,
        instance: &str,
        question: &str,
        options: AskOptions,
        sources: &[crate::library::Evidence],
        conversation: Option<&conversation::Session>,
    ) -> Result<Answer> {
        let evidence: Vec<_> = sources
            .iter()
            .map(|s| Evidence {
                paper_id: s.paper_id.clone(),
                title: s.title.clone(),
                page: s.page,
                text: s.text.clone(),
            })
            .collect();
        let scoped = self.library.for_workspace(ws, instance);
        let current = || {
            scoped.sources_current(ws, sources)
                && conversation.is_none_or(|session| session.current(self))
        };
        let prior = conversation.and_then(conversation::Session::prior);
        let prompt = crate::research::Prompt {
            question,
            prior: prior.as_ref(),
        };
        let answer = self
            .research
            .ask_contextual(instance, prompt, &evidence, options, &current)
            .await?;
        if conversation.is_none() {
            Self::record_answer(&scoped, ws, sources, &answer)?;
        }
        Ok(answer)
    }

    fn record_answer(
        scoped: &Library,
        ws: &str,
        sources: &[crate::library::Evidence],
        answer: &Answer,
    ) -> Result<()> {
        // Record the outcome, not the question, excerpts, answer or credentials.
        let summary = format!(
            "{} 条引用 · {} 个步骤 · 需人工复核",
            answer.citations.len(),
            answer.roles.len()
        );
        scoped.record_answer(ws, &answer.run_id, sources, &summary)?;
        Ok(())
    }
}

pub fn source_options(
    research: &Research,
    multi_agent: bool,
    resume: bool,
    allow_remote: bool,
) -> AskOptions {
    AskOptions {
        multi_agent,
        resume,
        allow_remote,
        expected_revision: Some(research.status().revision),
    }
}

#[test]
fn withdrawn_evidence_cannot_be_used_for_a_later_role_or_history() {
    let dir = tempfile::tempdir().unwrap();
    let library = Library::open(dir.path()).unwrap();
    let w = library.create_workspace("sample", None).unwrap();
    let scoped = library.for_workspace(&w.id, &w.instance_id);
    let source = dir.path().join("example.md");
    std::fs::write(&source, "A synthetic source for review.").unwrap();
    let item = scoped.import_file("sample", &source).unwrap();
    let hits = scoped.search("sample", "synthetic", 6).unwrap();
    assert_eq!(hits.len(), 1);
    assert!(scoped.sources_current("sample", &hits));
    let id = &item.paper.id;
    scoped.delete_paper("sample", id, id).unwrap();
    assert!(!scoped.sources_current("sample", &hits));
    assert!(
        scoped
            .record_answer("sample", "run", &hits, "summary")
            .is_err()
    );
    assert!(scoped.history("sample").unwrap().is_empty());
}
