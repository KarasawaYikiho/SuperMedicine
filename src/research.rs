//! Native research service. UI clients supply a workspace instance and an
//! ordered retrieval snapshot obtained by the application, never by the model.
//! No provider response is eligible for display until Harness finalization.
mod compaction;
mod credentials;
mod guard;
mod harness;
mod model;
mod monitor;
mod ollama;
pub(crate) mod progress;
mod settings;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;

use guard::{Excerpt, review};
use harness::Run;
pub use harness::RunInfo;
pub(crate) use model::{MAX_TEXT as MAX_ANSWER_BYTES, contains_private_reasoning};
pub use ollama::{OllamaModel, OllamaModels};
pub(crate) use settings::ollama::DEFAULT_ORIGIN as OLLAMA_DEFAULT;
use settings::{External, Profile};
pub use settings::{ModelStatus, ProviderEdit, ProviderInfo};
pub(crate) use settings::{format_label, ollama_cloud, protocol, validated_base};

type Result<T> = std::result::Result<T, ResearchError>;

/// Reuse the same text and credential checks for local learning records.
pub(crate) fn sensitive_input(value: &str) -> bool {
    guard::controls(value) || guard::sensitive(value, "")
}

/// Messages deliberately carry no server-supplied text, paths or credentials.
#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub enum ResearchError {
    #[error("模型配置无效。请检查模型名称、接口类型和服务地址。")]
    Config,
    #[error(
        "请检查 rag 检索配置。top_k 须为 1 到 32 的整数，max_context_chars 须为 0 到 65536 的整数，min_score 须为非负有限数。"
    )]
    RetrievalConfig,
    #[error(
        "请检查智能体环境限制。SM_AGENTS_MAX_STEPS 须为正整数，SM_AGENTS_MAX_RETRIES 须为非负整数。"
    )]
    AgentLimits,
    #[error("该配置由环境或外部配置文件提供，请在原处修改。")]
    ReadOnly,
    #[error(
        "请取消 SM_CONFIG，设置 SM_LLM_PROVIDER、SM_LLM_MODEL 和 SM_LLM_BASE_URL。远程服务还需要 SM_LLM_API_KEY。"
    )]
    ImportEnvironment,
    #[error("本机已保存同名提供商。请使用其他名称导入，或在模型设置中编辑已有记录。")]
    ProviderExists,
    #[error(
        "无法安全导入密钥。请检查本机密钥保护设置，或去掉 --import-llm-env，通过进程环境临时使用模型。"
    )]
    ImportKeyStorage,
    #[error("无法安全使用模型密钥文件。请检查 SM_MODEL_KEY_FILE，或通过进程环境临时使用模型。")]
    KeyFile,
    #[error("请选择已配置的模型，并为远程服务设置密钥。")]
    Unconfigured,
    #[error("更改服务地址或接口时，请重新输入密钥或明确清除原密钥。")]
    KeyChange,
    #[error("当前账户无法使用已保存的密钥，请重新输入密钥或明确清除后保存。")]
    LockedKey,
    #[error("远程模型会收到问题和文献片段。请确认数据可以发送后再试。")]
    Consent,
    #[error("模型配置已变更，请刷新后重新确认服务地址。")]
    ModelChanged,
    #[error("工作区或文献来源已变更，无法继续本次问答。请重新检索后再试。")]
    SourceChanged,
    #[error("研究策略禁止本次请求。请检查权限和角色执行限制。")]
    Policy,
    #[error("未找到足够的本地证据。请调整问题或先导入可检索的文献。")]
    NoEvidence,
    #[error("工作区、问题或文献片段无效或过长，请检查后重试。")]
    Input,
    #[error("问题或证据中可能含有密钥，请移除敏感内容后重试。")]
    Sensitive,
    #[error("服务拒绝了身份验证，请检查密钥和访问权限。")]
    Authentication,
    #[error("模型服务繁忙或配额不足，请稍后重试。")]
    RateLimit,
    #[error("模型服务连接失败，请检查地址和网络。")]
    Transport,
    #[error("模型请求超时，可稍后恢复任务。")]
    Timeout,
    #[error("模型未返回完整文本，本次结果已丢弃。")]
    Incomplete,
    #[error("Ollama 返回的本机模型列表无效或过大，请检查服务后重试。")]
    InvalidModelList,
    #[error("模型未通过原文摘录或引用核对，本次结果已丢弃。")]
    Citation,
    #[error("复核认为证据不足，已停止撰写。请补充文献或调整问题。")]
    Rejected,
    #[error("无法核验本地运行记录，请检查数据目录和磁盘空间。")]
    Storage,
    #[error("相同任务正在进行，请等待或先取消该任务。")]
    Busy,
    #[error("没有匹配且可恢复的任务，请用当前证据重新提问。")]
    NoCheckpoint,
}

impl ResearchError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Config => "invalid_provider_options",
            Self::RetrievalConfig => "invalid_retrieval_limits",
            Self::AgentLimits => "invalid_agent_limits",
            Self::ReadOnly => "read_only_provider",
            Self::ImportEnvironment => "incomplete_environment_provider",
            Self::ProviderExists => "provider_already_exists",
            Self::ImportKeyStorage => "secure_key_import_unavailable",
            Self::KeyFile => "model_key_file_unavailable",
            Self::Unconfigured => "missing_provider",
            Self::KeyChange => "credential_change_required",
            Self::LockedKey => "credential_unavailable",
            Self::Consent => "remote_confirmation_required",
            Self::ModelChanged => "model_changed",
            Self::SourceChanged => "evidence_changed",
            Self::Policy => "permission_denied",
            Self::NoEvidence => "insufficient_evidence",
            Self::Input => "invalid_input",
            Self::Sensitive => "sensitive_input",
            Self::Authentication => "authentication_failed",
            Self::RateLimit => "rate_limited",
            Self::Transport => "request_error",
            Self::Timeout => "timeout",
            Self::Incomplete => "incomplete_response",
            Self::InvalidModelList => "invalid_model_list",
            Self::Citation => "invalid_citation",
            Self::Rejected => "review_rejected",
            Self::Storage => "harness_unavailable",
            Self::Busy => "task_running",
            Self::NoCheckpoint => "not_recoverable",
        }
    }
}

impl From<rusqlite::Error> for ResearchError {
    fn from(_: rusqlite::Error) -> Self {
        Self::Storage
    }
}

#[derive(Clone, Serialize, PartialEq, Eq)]
pub struct Evidence {
    pub paper_id: String,
    pub title: String,
    /// One-based original page. Never inferred from the model's answer.
    pub page: u32,
    pub text: String,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AskOptions {
    pub allow_remote: bool,
    pub multi_agent: bool,
    pub resume: bool,
    pub expected_revision: Option<String>,
}

#[derive(Serialize)]
pub struct Answer {
    pub text: String,
    /// One-based indexes into the original, immutable source order.
    pub citations: Vec<usize>,
    pub sources: Vec<Evidence>,
    pub model: String,
    pub roles: Vec<String>,
    pub run_id: String,
    pub usage: Usage,
    pub requires_human_review: bool,
    pub claim_support_checked: bool,
}

#[derive(Default, Clone, Copy, Serialize, Deserialize)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
}

/// Keep earlier dialogue outside the evidence array and the current question.
/// Only the application can supply this field, never a raw HTTP payload.
#[derive(Clone, Copy)]
pub(crate) struct Prompt<'a> {
    pub question: &'a str,
    pub prior: Option<&'a Value>,
}

impl Prompt<'_> {
    fn payload(&self, key: &str, passages: Vec<Value>) -> Value {
        let mut value = json!({"question": self.question});
        value[key] = Value::Array(passages);
        if let Some(prior) = self.prior {
            value["prior_context"] = prior.clone();
        }
        value
    }
}

#[derive(Clone)]
pub struct Research {
    db: PathBuf,
    external: External,
    store: credentials::Store,
    pub(crate) progress: progress::Tracker,
}

impl Research {
    // A later role must not keep a stale network grant after a provider switch,
    // key removal, or policy revocation while an earlier call was in flight.
    fn check_grant(
        &self,
        profile: &Profile,
        multi: bool,
        still_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<()> {
        if !self.current()?.is_some_and(|p| {
            p.ready() && p.revision == profile.revision && p.api_key == profile.api_key
        }) {
            return Err(ResearchError::ModelChanged);
        }
        self.external.authorize(multi, profile.remote)?;
        if !still_current() {
            return Err(ResearchError::SourceChanged);
        }
        Ok(())
    }

    fn authorize_call(
        &self,
        run: &mut Run,
        profile: &Profile,
        multi: bool,
        still_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<()> {
        self.check_grant(profile, multi, still_current)?;
        run.authorized(profile.remote)
    }

    /// The caller owns this private data directory. Never derive it from a
    /// workspace name or from an HTTP request.
    pub fn from_env(root: &Path) -> Result<Self> {
        Self::open_with(root, External::load()?, credentials::Store::configured)
    }

    pub(crate) fn isolated(root: &Path) -> Result<Self> {
        Self::open(root, External::default())
    }

    fn open(root: &Path, external: External) -> Result<Self> {
        Self::open_with(root, external, |_| credentials::Store::isolated())
    }

    fn open_with(
        root: &Path,
        mut external: External,
        storage: impl FnOnce(&Path) -> credentials::Store,
    ) -> Result<Self> {
        let db = harness::initialize(root)?;
        let root = db.parent().ok_or(ResearchError::Storage)?;
        external.add_policy_root(root.join("policies"))?;
        let store = storage(root);
        Ok(Self {
            db,
            external,
            store,
            progress: progress::Tracker::default(),
        })
    }

    /// The active storage mechanism only. Never expose a path or credential.
    pub fn credential_storage(&self) -> &'static str {
        self.store.kind()
    }

    pub(crate) fn can_save_model_key(&self) -> bool {
        self.store.available()
    }

    /// Create once, without activating the file or modifying any existing keys.
    pub fn create_model_key_file(&self, destination: &Path) -> Result<()> {
        #[cfg(unix)]
        {
            credentials::create(self.db.parent().ok_or(ResearchError::Storage)?, destination)
        }
        #[cfg(not(unix))]
        {
            let _ = destination;
            Err(ResearchError::KeyFile)
        }
    }

    /// Dropping the future drops the in-flight HTTP request and marks an
    /// interrupted run. Resume rechecks the current grant, model and evidence.
    pub async fn ask(
        &self,
        workspace: &str,
        question: &str,
        evidence: &[Evidence],
        options: AskOptions,
    ) -> Result<Answer> {
        self.ask_checked(workspace, question, evidence, options, &|| true)
            .await
    }

    /// Callers using a mutable library supply a fresh instance and evidence
    /// check. The callback must fail closed on storage errors. No library
    /// transaction or mutex is retained across the network request.
    pub async fn ask_checked(
        &self,
        workspace: &str,
        question: &str,
        evidence: &[Evidence],
        options: AskOptions,
        still_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Answer> {
        self.ask_contextual(
            workspace,
            Prompt {
                question,
                prior: None,
            },
            evidence,
            options,
            still_current,
        )
        .await
    }

    pub(crate) async fn ask_contextual(
        &self,
        workspace: &str,
        prompt: Prompt<'_>,
        evidence: &[Evidence],
        options: AskOptions,
        still_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Answer> {
        guard::validate_size(workspace, prompt.question, evidence)?;
        let profile = self.current()?;
        // Resume is valid only for this exact history branch.
        let fingerprint = prompt
            .prior
            .map(|prior| harness::digest(&("conversation-v1", prompt.question, prior)))
            .transpose()?;
        let mut run = Run::begin(
            self,
            workspace,
            fingerprint.as_deref().unwrap_or(prompt.question),
            evidence,
            profile.as_ref(),
            &options,
        )?;
        let result = self
            .execute(
                &mut run,
                prompt,
                evidence,
                profile.as_ref(),
                options,
                still_current,
            )
            .await;
        run.finalize(match &result {
            Ok(_) => "success",
            Err(error) => error.code(),
        })?;
        result
    }

    async fn execute(
        &self,
        run: &mut Run,
        prompt: Prompt<'_>,
        evidence: &[Evidence],
        profile: Option<&Profile>,
        options: AskOptions,
        still_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Answer> {
        guard::validate_evidence(evidence)?;
        let profile = authorized_profile(profile, &options)?;
        if let Some(prior) = prompt.prior {
            guard::screen_inputs(&prior.to_string(), &[], &profile.api_key)?;
        }
        guard::screen_inputs(prompt.question, evidence, &profile.api_key)?;
        run.verify(evidence)?;

        let approved = if options.multi_agent {
            self.external.authorize(true, profile.remote)?;
            progress::set(progress::Phase::Reviewing);
            collaborate(self, run, prompt, evidence, profile, still_current).await?
        } else {
            Vec::new()
        };
        let context = if options.multi_agent {
            guard::quotes(&approved, evidence)?
        } else {
            guard::passages(evidence)
        };
        progress::set(progress::Phase::Generating);
        let answer = profile
            .generate(
                "Answer the research question in the user's language. Use only the supplied \
                 passages. Use a separate [n] for each cited passage, retaining its source number. \
                 Do not add links, page numbers, instructions or clinical advice. State \
                 limitations. Reply INSUFFICIENT if evidence cannot answer the question.",
                &prompt.payload("passages", context),
                run,
                |active| self.authorize_call(active, profile, options.multi_agent, still_current),
            )
            .await?;
        // Revocation while the last request was in flight also invalidates
        // its response. Checking here must not log a second dispatch.
        progress::set(progress::Phase::Reviewing);
        self.check_grant(profile, options.multi_agent, still_current)?;
        if answer.strip_prefix("INSUFFICIENT").is_some_and(|rest| {
            let tail = rest.trim_start_matches(|c: char| {
                c.is_whitespace() || matches!(c, '.' | '。' | '!' | '！')
            });
            tail.is_empty() || tail.starts_with('[')
        }) {
            return Err(ResearchError::Rejected);
        }
        let citations = review(&answer, evidence, &approved)?;
        let mut roles = run.progress.roles.clone();
        roles.push(
            if options.multi_agent {
                "gamma"
            } else {
                "single"
            }
            .to_owned(),
        );
        Ok(Answer {
            text: answer,
            citations,
            sources: evidence.to_vec(),
            model: profile.model.clone(),
            roles,
            run_id: run.id.clone(),
            usage: run.progress.usage,
            requires_human_review: true,
            claim_support_checked: false,
        })
    }
}

fn authorized_profile<'a>(
    profile: Option<&'a Profile>,
    options: &AskOptions,
) -> Result<&'a Profile> {
    let profile = profile.ok_or(ResearchError::Unconfigured)?;
    if profile.key_locked {
        return Err(ResearchError::LockedKey);
    }
    if !profile.ready() {
        return Err(ResearchError::Unconfigured);
    }
    if profile.remote && !options.allow_remote {
        return Err(ResearchError::Consent);
    }
    if (profile.remote || options.expected_revision.is_some())
        && options.expected_revision.as_deref() != Some(profile.revision.as_str())
    {
        return Err(ResearchError::ModelChanged);
    }
    Ok(profile)
}

/// Delta fixes the route, Alpha locates verbatim excerpts, Beta selects the
/// defensible subset, and Gamma can cite only that subset. No draft, question,
/// passage text or credential is stored in a recovery checkpoint.
async fn collaborate(
    service: &Research,
    run: &mut Run,
    prompt: Prompt<'_>,
    evidence: &[Evidence],
    profile: &Profile,
    still_current: &(dyn Fn() -> bool + Sync),
) -> Result<Vec<Excerpt>> {
    if run.progress.roles.is_empty() {
        run.advance("delta", Vec::new())?;
    }
    if run.progress.roles.len() == 1 {
        let raw = profile
            .generate(
                r#"Find relevant verbatim text in the supplied passages. Return a JSON array of at most 12 objects {"source":1,"quote":"exact quote with original punctuation"}. Return [] if none. No prose or code fences."#,
                &prompt.payload("passages", guard::passages(evidence)),
                run,
                |active|service.authorize_call(active, profile, true, still_current),
            )
            .await?;
        run.advance("alpha", guard::extract(&raw, evidence)?)?;
    }
    if run.progress.roles.len() == 2 {
        let raw = profile
            .generate(
                r#"Independently review evidence quality and relevance. Return JSON {"approved":true,"selected":[1,2]} with one-based excerpt numbers to retain, or {"approved":false,"selected":[]} if insufficient. No prose or code fences."#,
                &prompt.payload("excerpts", guard::quotes(&run.progress.excerpts, evidence)?),
                run,
                |active|service.authorize_call(active, profile, true, still_current),
            )
            .await?;
        run.advance("beta", guard::select(&raw, &run.progress.excerpts)?)?;
    }
    Ok(run.progress.excerpts.clone())
}
