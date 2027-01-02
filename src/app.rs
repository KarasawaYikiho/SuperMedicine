//! The application owns retrieval and binds the user's consent to a model and
//! workspace snapshot. UI clients never supply evidence or storage locations.
mod config_key;
mod conversation;
mod pdf_preview;
mod permissions;
mod reader;
use crate::{
    library::{
        Library, LibraryError,
        chat_archives::{Snapshot, Summary},
    },
    research::{Answer, AskOptions, Evidence, Research, ResearchError},
};
pub use config_key::ConfigKey;
pub use conversation::{Context, Conversation};
pub use pdf_preview::PdfPreview;
#[doc(hidden)]
pub use pdf_preview::worker_entry as pdf_preview_worker;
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
    #[error("当前路径策略不允许核对该文件，或文件不可用。请先检查路径和目录授权。")]
    FileAccessDenied,
    #[error("当前有其他任务正在处理，请稍后重试。")]
    Busy,
    #[error("此页无法生成原版面预览，仍可查看已提取的文字或下载原件。")]
    PdfPreview,
    #[error("生成原版面预览超时，请重试或下载原件。")]
    PdfPreviewTimeout,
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
            Self::FileAccessDenied => "permission_denied",
            Self::Busy => "busy",
            Self::PdfPreview => "pdf_preview_unavailable",
            Self::PdfPreviewTimeout => "timeout",
            Self::Internal => "internal_error",
        }
    }
}
pub type Result<T> = std::result::Result<T, Error>;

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
        "checks":["workspace","import","retrieval","stats.descriptive","rag","harness"]
    }))
}

#[test]
fn self_test_exercises_installed_code_in_a_disposable_store() {
    let result = self_test().unwrap();
    assert_eq!(result["isolated"], true);
    assert_eq!(result["status"], "ok");
    assert!(
        result["checks"]
            .as_array()
            .unwrap()
            .contains(&json!("retrieval"))
    );
}

#[derive(Clone)]
pub struct App {
    pub library: Library,
    pub research: Research,
    data_root: std::path::PathBuf,
    directory_source: DirectorySource,
    jobs: Arc<Semaphore>,
    preview_jobs: Arc<Semaphore>,
    reader_history: reader::History,
    conversations: conversation::Store,
}

#[derive(Clone, Copy)]
enum DirectorySource {
    Default,
    Environment,
    Argument { overrides_environment: bool },
    ExplicitPath,
}

impl DirectorySource {
    fn describe(self, config: &mut Value) -> Result<()> {
        let label = match self {
            Self::Default => "default",
            Self::ExplicitPath => "explicit_path",
            Self::Argument {
                overrides_environment,
            } => {
                if overrides_environment {
                    config["ignored_env"]
                        .as_array_mut()
                        .ok_or(Error::Internal)?
                        .push(json!({"name":"SM_DATA_DIR","reason":"command_line"}));
                }
                "--data-dir"
            }
            Self::Environment => {
                config["env_override_keys"]
                    .as_array_mut()
                    .ok_or(Error::Internal)?
                    .push(json!("SM_DATA_DIR"));
                "SM_DATA_DIR"
            }
        };
        config["sources"]["data_dir"] = json!(label);
        Ok(())
    }
}

impl App {
    /// Resolve once at startup. Every interface sees the same origin label
    /// even if a launcher subsequently changes its process environment.
    pub fn open_user(explicit: Option<std::path::PathBuf>) -> Result<(Self, std::path::PathBuf)> {
        let env = std::env::var_os("SM_DATA_DIR");
        let source = match (&explicit, &env) {
            (Some(_), _) => DirectorySource::Argument {
                overrides_environment: env.as_ref().is_some_and(|s| !s.is_empty()),
            },
            (None, Some(_)) => DirectorySource::Environment,
            (None, None) => DirectorySource::Default,
        };
        let path = Self::data_directory(explicit.or_else(|| env.map(Into::into)))?;
        let mut app = Self::open(&path)?;
        app.directory_source = source;
        Ok((app, path))
    }

    /// Resolve the same user data location for every native entry point.
    pub fn data_directory(explicit: Option<std::path::PathBuf>) -> Result<std::path::PathBuf> {
        explicit
            .or_else(|| {
                directories::ProjectDirs::from("org", "SuperMedicine", "SuperMedicine")
                    .map(|dirs| dirs.data_local_dir().join("native"))
            })
            .filter(|path| !path.as_os_str().is_empty())
            .ok_or(Error::Invalid("请设置 --data-dir。"))
    }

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
            data_root: permissions::data_root(root)?,
            directory_source: DirectorySource::ExplicitPath,
            jobs: Arc::new(Semaphore::new(4)),
            preview_jobs: Arc::new(Semaphore::new(1)),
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
    /// Check the workspace generation before consulting local credentials.
    /// The bound library checks it again inside the write transaction.
    pub(crate) fn save_chat_archive(
        &self,
        library: &Library,
        ws: &str,
        input: Snapshot,
    ) -> Result<Summary> {
        library.workspace(ws)?;
        self.research.check_archive_credential(input.fields())?;
        Ok(library.save_chat_archive(ws, input)?)
    }
    pub fn settings(&self) -> Result<Value> {
        Ok(
            json!({"application_log":{"max_total_bytes":self.library.log_limit()?},
        "agents":{"mode":if self.library.multi_agent()?{"multi"}else{"single"}},
        "permission":self.permission_summary()?,"rag":{"provider":"local"},
        "study_records":{"templates":crate::records::catalog().len(),"sessions":true}}),
        )
    }
    pub fn status(&self) -> Result<Value> {
        let model = self.research.status();
        let workspaces = self.library.workspaces()?;
        Ok(json!({
            "version":env!("CARGO_PKG_VERSION"), "runtime":"rust",
            "credential_storage":self.research.credential_storage(),
            "capabilities":["library","reader","chat","history","experiences","models","diagnostics","online","logs","statistics","tools","figure","standards","self-evolution","monitor","collections","records","studies","permissions","external-tools","adapters"],
            "workspace_count":workspaces.len(),"paper_count":workspaces.iter().map(|w|w.paper_count).sum::<u64>(),
            "config_initialized":model.configured,"llm_provider":model.provider,"model":model,
            "multi_agent":self.library.multi_agent()?,"required":["harness","rag"],
            "required_runtime":{"harness":{"healthy":self.research.health().is_ok()},"rag":{"healthy":self.library.health().is_ok()}}
        }))
    }
    pub fn diagnostics(&self) -> Result<Value> {
        self.diagnostics_for("all")
    }
    pub fn diagnostics_for(&self, topic: &str) -> Result<Value> {
        if !matches!(topic, "all" | "install" | "config" | "llm") {
            return Err(Error::Missing);
        }
        self.library.health()?;
        self.research.health()?;
        let now = time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)
            .map_err(|_| Error::Internal)?;
        let check_install = || -> Result<Value> {
            let count = self.library.workspaces()?.len();
            Ok(crate::install::diagnose(&self.data_root, &now, count))
        };
        if topic == "install" {
            return check_install();
        }
        let config = || -> Result<Value> {
            let mut report = self.research.config_diagnostics()?;
            self.directory_source.describe(&mut report)?;
            report["ok"] = json!(true);
            report["exists"] = json!(true);
            report["checked_at"] = json!(now);
            report["log_limit"] = json!(self.library.log_limit()?);
            report["credential_storage"] = json!(self.research.credential_storage());
            Ok(report)
        };
        if topic == "config" {
            return config();
        }
        let model = self.research.status();
        let llm = json!({"ok":model.configured,"provider":model.provider,"model":model.model,
            "credential_storage":self.research.credential_storage(),"key_locked":model.key_locked,
            "checked_at":now,"network_tested":false,"missing":if model.configured {vec![]} else {vec!["服务配置或密钥"]}});
        if topic == "llm" {
            return Ok(llm);
        }
        let config = config()?;
        let install = check_install()?;
        Ok(
            json!({"ok":model.configured && install["ok"] == true,"config":config,"llm":llm,"install":install,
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
        let limits = self.research.retrieval_limits();
        let mut sources = self
            .blocking(move || {
                Ok(library.search_within(&key, &query, limits.top_k, papers.as_ref())?)
            })
            .await?;
        sources.retain(|hit| hit.score >= limits.min_score);
        self.bound_sources(&mut sources, false)?;
        Ok(sources)
    }

    // Clip before recording conversation origins, run fingerprints or citations.
    // The exact same nonempty archive substring is verified and sent to the model.
    fn bound_sources(
        &self,
        sources: &mut Vec<crate::library::Evidence>,
        selection: bool,
    ) -> Result<()> {
        let limits = self.research.retrieval_limits();
        let mut remaining = limits.max_context_chars;
        sources.truncate(limits.top_k);
        if selection
            && sources
                .iter()
                .any(|hit| hit.text.chars().count() > remaining)
        {
            return Err(Error::Invalid(
                "选文超过 rag.max_context_chars 限制，请缩短选文或调整检索配置。",
            ));
        }
        sources.retain_mut(|hit| {
            if remaining == 0 {
                return false;
            }
            if let Some((end, _)) = hit.text.char_indices().nth(remaining) {
                hit.text.truncate(end);
            }
            if hit.text.trim().is_empty() {
                return false;
            }
            remaining -= hit.text.chars().count();
            true
        });
        Ok(())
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
