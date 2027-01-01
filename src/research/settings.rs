//! The private database and imported configuration are distinct authorities.
//! Selecting a provider never copies credentials between them.
use std::collections::BTreeMap;
use std::env;
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use reqwest::Url;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use super::harness::{connect, digest};
use super::{Research, ResearchError as E, Result};
use super::{credentials::Binding, guard};

#[derive(Clone, Default, Serialize)]
pub struct ModelStatus {
    pub key_locked: bool,
    pub provider: String,
    pub model: String,
    pub api_format: String,
    pub configured: bool,
    pub remote: bool,
    pub revision: String,
    pub base_url: String,
}

#[derive(Clone, Serialize)]
pub struct ProviderInfo {
    pub key_locked: bool,
    pub provider: String,
    pub model: String,
    pub api_format: String,
    pub base_url: String,
    pub has_api_key: bool,
    pub selected: bool,
    pub read_only: bool,
    pub remote: bool,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct ProviderEdit {
    pub provider: String,
    pub model: String,
    pub api_format: String,
    pub base_url: String,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub clear_api_key: bool,
}

#[derive(Clone)]
pub(super) struct Profile {
    pub key_locked: bool,
    pub provider: String,
    pub model: String,
    pub api_format: String,
    pub base_url: String,
    pub api_key: String,
    explicit_key_env: bool,
    pub remote: bool,
    pub revision: String,
    pub timeout: f64,
    pub generation: BTreeMap<String, Value>,
}

fn name(raw: &str) -> Result<String> {
    let name = raw.trim().to_lowercase();
    if name.is_empty()
        || matches!(name.as_str(), "." | "..")
        || name.len() > 128
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || "-_.".contains(c))
        || guard::sensitive(&name, "")
    {
        return Err(E::Config);
    }
    Ok(name)
}

const CHAT: &str = "/chat/completions";
const RESPONSES: &str = "/responses";
const MESSAGES: &str = "/messages";

pub(super) fn api_path(format: &str) -> Result<&'static str> {
    match format {
        "openai" | "openrouter" => Ok(CHAT),
        "responses" => Ok(RESPONSES),
        "anthropic" => Ok(MESSAGES),
        _ => Err(E::Config),
    }
}

fn safe_path(path: &str) -> bool {
    if path.starts_with('/')
        || path.contains("//")
        || path.split('/').any(|part| matches!(part, "." | ".."))
    {
        return false;
    }
    let mut decoded = Vec::with_capacity(path.len());
    let mut bytes = path.bytes();
    while let Some(byte) = bytes.next() {
        if byte != b'%' {
            decoded.push(byte);
            continue;
        }
        let mut hex = || bytes.next().and_then(|b| char::from(b).to_digit(16));
        let (Some(high), Some(low)) = (hex(), hex()) else {
            return false;
        };
        let value = ((high << 4) | low) as u8;
        if value.is_ascii_control() || b"./\\?#%".contains(&value) {
            return false;
        }
        decoded.push(value);
    }
    std::str::from_utf8(&decoded).is_ok_and(|s| !guard::sensitive(s, "") && !guard::controls(s))
}

fn endpoint(raw: &str, format: &str) -> Result<(String, bool)> {
    if raw.len() > 2048
        || !raw.is_ascii()
        || raw.contains('\\')
        || raw.chars().any(|c| c.is_whitespace() || c.is_control())
        || guard::sensitive(raw, "")
    {
        return Err(E::Config);
    }
    // Check the submitted path before URL normalization removes dot segments.
    // A reverse proxy and the client must resolve the same route.
    let (_, rest) = raw.split_once("://").ok_or(E::Config)?;
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    if authority.is_empty()
        || authority.contains(['@', '%'])
        || authority.ends_with(':')
        || !safe_path(path)
    {
        return Err(E::Config);
    }
    let mut url = Url::parse(raw).map_err(|_| E::Config)?;
    if !matches!(url.scheme(), "https" | "http")
        || url.host_str().is_none()
        || url.port() == Some(0)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(E::Config);
    }
    // Never let DNS, a redirect or a system proxy decide what "local" means.
    let raw_host = authority.split(':').next().ok_or(E::Config)?;
    if url
        .host_str()
        .is_some_and(|s| s.parse::<std::net::Ipv4Addr>().is_ok() && s != raw_host)
    {
        // Reject abbreviated, octal and integer IPv4 spellings.
        return Err(E::Config);
    }
    if url.host_str() == Some("localhost") {
        url.set_host(Some("127.0.0.1")).map_err(|_| E::Config)?;
    }
    let host = url.host_str().ok_or(E::Config)?;
    let remote = host != "[::1]"
        && !host
            .parse::<std::net::Ipv4Addr>()
            .is_ok_and(|ip| ip.is_loopback());
    if remote && url.scheme() != "https" {
        return Err(E::Config);
    }
    let mut base = url.as_str().trim_end_matches('/');
    let path = url.path().trim_end_matches('/');
    let routes = [CHAT, RESPONSES, MESSAGES];
    if let Some(suffix) = routes.iter().find(|&&suffix| path.ends_with(suffix)) {
        let prefix = path.strip_suffix(suffix).ok_or(E::Config)?;
        if *suffix != api_path(format)? || routes.iter().any(|&route| prefix.ends_with(route)) {
            return Err(E::Config);
        }
        base = base.strip_suffix(suffix).ok_or(E::Config)?;
    }
    Ok((base.to_owned(), remote))
}

impl Profile {
    fn new(edit: &ProviderEdit, key: String, revision: String) -> Result<Self> {
        let provider = name(&edit.provider)?;
        let model = edit.model.trim().to_string();
        let api_format = match edit.api_format.trim().to_lowercase().as_str() {
            "openai" => "openai",
            "openrouter" => "openrouter",
            "responses" | "openai_responses" => "responses",
            "anthropic" => "anthropic",
            _ => return Err(E::Config),
        }
        .to_owned();
        let (base_url, remote) = endpoint(&edit.base_url, &api_format)?;
        if model.is_empty()
            || model.len() > 256
            || model.chars().any(char::is_control)
            || key.len() > 4096
            || !key.bytes().all(|byte| byte.is_ascii_graphic())
            || guard::sensitive(&model, &key)
            || guard::sensitive(&base_url, &key)
            || guard::sensitive(&provider, &key)
        {
            return Err(E::Config);
        }
        Ok(Self {
            key_locked: false,
            provider,
            model,
            api_format,
            base_url,
            api_key: key,
            explicit_key_env: false,
            remote,
            revision,
            timeout: 60.0,
            generation: BTreeMap::new(),
        })
    }

    pub fn ready(&self) -> bool {
        !self.key_locked && (!(self.remote || self.explicit_key_env) || !self.api_key.is_empty())
    }

    fn info(&self, selected: bool, read_only: bool) -> ProviderInfo {
        ProviderInfo {
            key_locked: self.key_locked,
            provider: self.provider.clone(),
            model: self.model.clone(),
            api_format: self.api_format.clone(),
            base_url: self.base_url.clone(),
            has_api_key: !self.api_key.is_empty(),
            remote: self.remote,
            selected,
            read_only,
        }
    }

    fn options(&mut self, raw: &Value) -> Result<()> {
        let anthropic = self.api_format == "anthropic";
        let responses = self.api_format == "responses";
        // Custom headers must never be silently forwarded to a different URL.
        if raw
            .get("headers")
            .is_some_and(|v| !v.as_object().is_some_and(|h| h.is_empty()))
        {
            return Err(E::Config);
        }
        for field in [
            "timeout",
            "temperature",
            "top_p",
            "max_tokens",
            "max_output_tokens",
            "top_k",
            "frequency_penalty",
            "presence_penalty",
        ] {
            let Some(value) = raw.get(field) else {
                continue;
            };
            let number = value.as_f64().filter(|x| x.is_finite()).ok_or(E::Config)?;
            let valid = match field {
                "timeout" => (1.0..=180.0).contains(&number),
                "temperature" => (0.0..=if anthropic { 1.0 } else { 2.0 }).contains(&number),
                "top_p" => number > 0.0 && number <= 1.0,
                "max_tokens" | "max_output_tokens" | "top_k" => {
                    value.as_u64().is_some_and(|n| (1..=1_000_000).contains(&n))
                        && (field != "top_k" || anthropic)
                        && (field != "max_output_tokens"
                            || (responses && raw.get("max_tokens").is_none()))
                }
                _ => !anthropic && !responses && (-2.0..=2.0).contains(&number),
            };
            if !valid {
                return Err(E::Config);
            }
            if field == "timeout" {
                self.timeout = number;
            } else {
                let target = if responses && field == "max_tokens" {
                    "max_output_tokens"
                } else {
                    field
                };
                self.generation.insert(target.to_string(), value.clone());
            }
        }
        Ok(())
    }
}

#[derive(Clone, Default)]
pub(super) struct External {
    profiles: BTreeMap<String, Profile>,
    selected: Option<String>,
    pub max_retries: Option<u32>,
    max_steps: Option<u32>,
    policies: Vec<(PathBuf, Arc<AtomicBool>)>,
}

fn variable(key: &str) -> Result<Option<String>> {
    match env::var(key) {
        Ok(v) if !v.trim().is_empty() => Ok(Some(v.trim().to_owned())),
        Ok(_) | Err(env::VarError::NotPresent) => Ok(None),
        Err(_) => Err(E::Config),
    }
}

fn string(value: &Value, field: &str) -> Result<Option<String>> {
    match value.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.trim().is_empty() => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.trim().to_string())),
        _ => Err(E::Config),
    }
}

impl External {
    pub fn load() -> Result<Self> {
        let mut settings = Self::default();
        if let Some(file) = env::var_os("SM_CONFIG").filter(|s| !s.is_empty()) {
            let path = std::path::absolute(file).map_err(|_| E::Config)?;
            // A missing explicitly selected configuration must not silently
            // switch the request to a provider saved in the native database.
            settings.read_legacy(guard::yaml(&path)?)?;
            settings.add_policy_root(path.parent().ok_or(E::Config)?.join("policies"))?;
        }
        let provider = variable("SM_LLM_PROVIDER")?;
        let model = variable("SM_LLM_MODEL")?;
        let base_url = variable("SM_LLM_BASE_URL")?;
        let api_format = variable("SM_LLM_API_FORMAT")?;
        let api_key = variable("SM_LLM_API_KEY")?;
        if provider.is_some()
            || model.is_some()
            || base_url.is_some()
            || api_key.is_some()
            || api_format.is_some()
        {
            let id = name(
                provider
                    .or_else(|| settings.selected.clone())
                    .as_deref()
                    .unwrap_or("environment"),
            )?;
            let prior = settings.profiles.get(&id);
            let edit = ProviderEdit {
                provider: id.clone(),
                model: model
                    .or_else(|| prior.map(|p| p.model.clone()))
                    .ok_or(E::Config)?,
                base_url: base_url
                    .or_else(|| prior.map(|p| p.base_url.clone()))
                    .ok_or(E::Config)?,
                api_format: api_format
                    .or_else(|| prior.map(|p| p.api_format.clone()))
                    .unwrap_or_else(|| default_format(&id)),
                ..ProviderEdit::default()
            };
            let mut profile = Profile::new(&edit, api_key.unwrap_or_default(), String::new())?;
            if let Some(previous) = prior
                && previous.base_url == profile.base_url
                && previous.api_format == profile.api_format
            {
                if profile.api_key.is_empty() {
                    // Recheck all displayable fields against the effective
                    // credential after applying environment overrides.
                    profile = Profile::new(&edit, previous.api_key.clone(), String::new())?;
                }
                profile.explicit_key_env = previous.explicit_key_env;
                profile.generation.clone_from(&previous.generation);
                profile.timeout = previous.timeout;
            }
            Self::bind_revision(&mut profile)?;
            settings.profiles.insert(id.clone(), profile);
            settings.selected = Some(id);
        }
        Ok(settings)
    }

    fn bind_revision(profile: &mut Profile) -> Result<()> {
        // No API key or reusable credential digest is exposed as a revision.
        profile.revision = digest(&(
            "settings-v1",
            &profile.revision,
            &profile.provider,
            &profile.model,
            &profile.base_url,
            &profile.api_format,
            profile.explicit_key_env,
            profile.timeout,
            &profile.generation,
        ))?;
        Ok(())
    }

    pub(super) fn read_legacy(&mut self, config: Value) -> Result<()> {
        if !config.is_object() {
            return Err(E::Config);
        }
        if let Some(agents) = config.get("agents") {
            if !agents.is_object() {
                return Err(E::Config);
            }
            let limit = |key: &str| -> Result<Option<u32>> {
                agents
                    .get(key)
                    .map(|value| {
                        value
                            .as_u64()
                            .and_then(|n| u32::try_from(n).ok())
                            .ok_or(E::Config)
                    })
                    .transpose()
            };
            self.max_steps = limit("max_steps")?;
            self.max_retries = limit("max_retries")?;
        }
        let Some(llm) = config.get("llm") else {
            return Ok(());
        };
        if !llm.is_object() {
            return Err(E::Config);
        }
        let entries = match llm.get("providers") {
            Some(Value::Object(map)) => map
                .iter()
                .map(|(key, value)| (key.clone(), value))
                .collect(),
            Some(Value::Array(items)) => items
                .iter()
                .map(|v| {
                    Ok((
                        string(v, "provider")?
                            .or(string(v, "name")?)
                            .or(string(v, "id")?)
                            .ok_or(E::Config)?,
                        v,
                    ))
                })
                .collect::<Result<Vec<_>>>()?,
            None => Vec::new(),
            _ => return Err(E::Config),
        };
        for (key, item) in entries {
            if !item.is_object() {
                return Err(E::Config);
            }
            let id = name(&key)?;
            let edit = ProviderEdit {
                provider: id.clone(),
                model: string(item, "model")?.ok_or(E::Config)?,
                api_format: string(item, "api_format")?
                    .or(string(item, "format")?)
                    .unwrap_or_else(|| default_format(&id)),
                base_url: string(item, "base_url")?
                    .or(string(item, "baseURL")?)
                    .ok_or(E::Config)?,
                ..ProviderEdit::default()
            };
            let mut profile = Profile::new(&edit, String::new(), String::new())?;
            // A local mapping called "openai" must never inherit a cloud
            // OPENAI_API_KEY unless the operator explicitly selected it.
            let env_name = string(item, "api_key_env")?;
            let explicit_key_env = env_name.is_some();
            let key = match (string(item, "api_key")?, env_name) {
                (Some(key), _) => Some(key),
                (None, None) if !profile.remote => None,
                (None, env_name) => {
                    let var = env_name.unwrap_or_else(|| format!("{}_API_KEY", id.to_uppercase()));
                    if !var.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                        return Err(E::Config);
                    }
                    variable(&var)?
                }
            };
            if let Some(key) = key {
                profile = Profile::new(&edit, key, String::new())?;
            }
            profile.explicit_key_env = explicit_key_env;
            profile.options(item)?;
            Self::bind_revision(&mut profile)?;
            if self.profiles.insert(id, profile).is_some() {
                return Err(E::Config);
            }
        }
        self.selected = string(llm, "provider")?
            .or(string(llm, "last_provider")?)
            .map(|s| name(&s))
            .transpose()?;
        Ok(())
    }

    pub fn add_policy_root(&mut self, path: PathBuf) -> Result<()> {
        if !self.policies.iter().any(|(p, _)| p == &path) {
            let required = match std::fs::symlink_metadata(&path) {
                Ok(_) => true,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
                Err(_) => return Err(E::Policy),
            };
            self.policies
                .push((path, Arc::new(AtomicBool::new(required))));
        }
        Ok(())
    }

    // A policy which disappears during a session has not granted permission.
    // Native and explicitly imported policy roots apply cumulatively.
    fn check_policies(&self, multi: bool, remote: bool, online: bool) -> Result<()> {
        for (path, required) in &self.policies {
            match std::fs::symlink_metadata(path) {
                Ok(_) => required.store(true, Ordering::SeqCst),
                Err(e)
                    if e.kind() == std::io::ErrorKind::NotFound
                        && !required.load(Ordering::SeqCst) =>
                {
                    continue;
                }
                Err(_) => return Err(E::Policy),
            }
            guard::permissions(path, multi, remote, online)?;
        }
        Ok(())
    }

    pub fn authorize(&self, multi: bool, remote: bool) -> Result<()> {
        if self.max_steps.unwrap_or(4) < if multi { 4 } else { 1 } {
            return Err(E::Policy);
        }
        self.check_policies(multi, remote, false)
    }
}

fn default_format(id: &str) -> String {
    if id.contains("anthropic") || id.contains("claude") {
        "anthropic"
    } else {
        "openai"
    }
    .to_owned()
}

fn native(conn: &Connection, id: &str) -> Result<Option<Profile>> {
    let row = conn
        .query_row(
            "SELECT model,format,url,key,revision FROM providers WHERE name=?1",
            [id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                ))
            },
        )
        .optional()?;
    row.map(|(model, api_format, base_url, key, revision)| {
        let credential = Binding {
            provider: id,
            url: &base_url,
            format: &api_format,
            revision: &revision,
        }
        .read(&key);
        let locked = credential.is_none();
        let mut profile = Profile::new(
            &ProviderEdit {
                provider: id.to_string(),
                model,
                api_format,
                base_url,
                ..Default::default()
            },
            credential.unwrap_or_default(),
            revision,
        )?;
        profile.key_locked = locked;
        Uuid::parse_str(&profile.revision).map_err(|_| E::Storage)?;
        External::bind_revision(&mut profile)?;
        Ok(profile)
    })
    .transpose()
}

fn select(conn: &Connection, id: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO selection(id,name) VALUES(1,?1)
                  ON CONFLICT(id) DO UPDATE SET name=excluded.name",
        [id],
    )?;
    Ok(())
}

impl Research {
    /// Applies the user's network policy to the built-in literature clients.
    /// The caller must separately obtain consent and pin approved destinations.
    pub fn authorize_online(&self) -> Result<()> {
        self.external.check_policies(false, true, true)
    }

    fn selected(&self, conn: &Connection) -> Result<Option<String>> {
        let saved: Option<String> = conn
            .query_row("SELECT name FROM selection WHERE id=1", [], |row| {
                row.get(0)
            })
            .optional()?;
        Ok(saved
            .or_else(|| self.external.selected.clone())
            .filter(|s| !s.is_empty()))
    }

    pub(super) fn current(&self) -> Result<Option<Profile>> {
        let mut conn = connect(&self.db)?;
        let tx = conn.transaction()?;
        let Some(id) = self.selected(&tx)? else {
            return Ok(None);
        };
        if let Some(profile) = self.external.profiles.get(&id) {
            return Ok(Some(profile.clone()));
        }
        native(&tx, &id)
    }

    pub fn status(&self) -> ModelStatus {
        match self.current() {
            Ok(Some(p)) => ModelStatus {
                key_locked: p.key_locked,
                configured: p.ready(),
                remote: p.remote,
                provider: p.provider,
                model: p.model,
                api_format: p.api_format,
                revision: p.revision,
                base_url: p.base_url,
            },
            _ => ModelStatus::default(),
        }
    }

    pub fn providers(&self) -> Result<Vec<ProviderInfo>> {
        let mut conn = connect(&self.db)?;
        let tx = conn.transaction()?;
        let current = self.selected(&tx)?;
        let mut profiles = self.external.profiles.clone();
        let mut stmt = tx.prepare("SELECT name FROM providers ORDER BY name")?;
        for id in stmt.query_map([], |row| row.get::<_, String>(0))? {
            let id = id?;
            if let std::collections::btree_map::Entry::Vacant(entry) = profiles.entry(id) {
                let profile = native(&tx, entry.key())?.ok_or(E::Storage)?;
                entry.insert(profile);
            }
        }
        Ok(profiles
            .into_iter()
            .map(|(name, p)| {
                p.info(
                    current.as_ref() == Some(&name),
                    self.external.profiles.contains_key(&name),
                )
            })
            .collect())
    }

    pub fn save_provider(&self, edit: ProviderEdit) -> Result<ProviderInfo> {
        let id = name(&edit.provider)?;
        if self.external.profiles.contains_key(&id) {
            return Err(E::ReadOnly);
        }
        let mut conn = connect(&self.db)?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let prior = native(&tx, &id)?;
        let replacement = edit
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if edit.clear_api_key && replacement.is_some() {
            return Err(E::Config);
        }
        let keep = replacement.is_none() && !edit.clear_api_key;
        if keep && prior.as_ref().is_some_and(|p| p.key_locked) {
            return Err(E::LockedKey);
        }
        let credential = if keep {
            prior
                .as_ref()
                .map(|p| p.api_key.as_str())
                .unwrap_or_default()
        } else {
            replacement.unwrap_or_default()
        };
        let profile = Profile::new(&edit, credential.to_owned(), Uuid::new_v4().to_string())?;
        if keep
            && !credential.is_empty()
            && prior.as_ref().is_some_and(|p| {
                p.base_url != profile.base_url || p.api_format != profile.api_format
            })
        {
            return Err(E::KeyChange);
        }
        let stored = Binding {
            provider: &id,
            url: &profile.base_url,
            format: &profile.api_format,
            revision: &profile.revision,
        }
        .seal(&profile.api_key)?;
        tx.execute(
            "INSERT INTO providers(name,model,format,url,key,revision) VALUES(?1,?2,?3,?4,?5,?6)
             ON CONFLICT(name) DO UPDATE SET model=excluded.model, format=excluded.format,
                 url=excluded.url, key=excluded.key, revision=excluded.revision",
            params![
                id,
                profile.model,
                profile.api_format,
                profile.base_url,
                stored,
                profile.revision
            ],
        )?;
        select(&tx, &id)?;
        tx.commit()?;
        Ok(profile.info(true, false))
    }

    pub fn select_provider(&self, provider: &str) -> Result<()> {
        let id = name(provider)?;
        let mut conn = connect(&self.db)?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !self.external.profiles.contains_key(&id) && native(&tx, &id)?.is_none() {
            return Err(E::Unconfigured);
        }
        select(&tx, &id)?;
        tx.commit()?;
        Ok(())
    }

    pub fn delete_provider(&self, provider: &str) -> Result<()> {
        let id = name(provider)?;
        if self.external.profiles.contains_key(&id) {
            return Err(E::ReadOnly);
        }
        let mut conn = connect(&self.db)?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if tx.execute("DELETE FROM providers WHERE name=?1", [&id])? != 1 {
            return Err(E::Unconfigured);
        }
        // Deletion never silently switches the next dispatch to a remote fallback.
        if self.selected(&tx)?.as_ref() == Some(&id) {
            select(&tx, "")?;
        }
        tx.commit()?;
        Ok(())
    }
}
