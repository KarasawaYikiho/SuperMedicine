//! The private database and imported configuration are distinct authorities.
//! Selecting a provider never copies credentials between them.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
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

mod environment;
use environment::{RetrievalLimits, finite, unsigned};

#[cfg(test)]
mod tests;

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
            let normalized = match field {
                "max_tokens" | "max_output_tokens" | "top_k" => {
                    let count = unsigned(value)?;
                    if !(1..=1_000_000).contains(&count)
                        || (field == "top_k" && !anthropic)
                        || (field == "max_output_tokens"
                            && (!responses || raw.get("max_tokens").is_some()))
                    {
                        return Err(E::Config);
                    }
                    Value::from(count)
                }
                _ => {
                    let number = finite(value)?;
                    let valid = match field {
                        "timeout" => (1.0..=180.0).contains(&number),
                        "temperature" => {
                            (0.0..=if anthropic { 1.0 } else { 2.0 }).contains(&number)
                        }
                        "top_p" => number > 0.0 && number <= 1.0,
                        _ => !anthropic && !responses && (-2.0..=2.0).contains(&number),
                    };
                    if !valid {
                        return Err(E::Config);
                    }
                    if field == "timeout" {
                        self.timeout = number;
                        continue;
                    }
                    Value::from(number)
                }
            };
            let target = if responses && field == "max_tokens" {
                "max_output_tokens"
            } else {
                field
            };
            self.generation.insert(target.to_string(), normalized);
        }
        Ok(())
    }
}

#[derive(Clone, Default)]
pub(super) struct External {
    profiles: BTreeMap<String, Profile>,
    selected: Option<String>,
    startup_selection: Arc<AtomicBool>,
    retrieval: RetrievalLimits,
    pub max_retries: Option<u32>,
    max_steps: Option<u32>,
    policies: Vec<(PathBuf, Arc<AtomicBool>)>,
}

impl External {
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
    fn check_roots(&self, check: impl Fn(&Path) -> Result<()>) -> Result<()> {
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
            check(path)?;
        }
        Ok(())
    }

    pub fn authorize(&self, multi: bool, remote: bool) -> Result<()> {
        if self.max_steps.unwrap_or(4) < if multi { 4 } else { 1 } {
            return Err(E::Policy);
        }
        self.check_roots(|path| guard::permissions(path, multi, remote, false))
    }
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
    pub(crate) fn retrieval_limits(&self) -> RetrievalLimits {
        self.external.retrieval
    }

    /// Applies the user's network policy to the built-in literature clients.
    /// The caller must separately obtain consent and pin approved destinations.
    pub fn authorize_online(&self) -> Result<()> {
        self.external
            .check_roots(|path| guard::permissions(path, false, true, true))
    }

    pub(crate) fn authorize_tool(&self, scope: &str) -> Result<()> {
        self.external
            .check_roots(|path| guard::tool_permissions(path, scope))
    }

    fn selected(&self, conn: &Connection) -> Result<Option<String>> {
        // Process overrides are never persisted. An explicit in-session save
        // or switch takes precedence, including across clones of this service.
        if self.external.startup_selection.load(Ordering::SeqCst) {
            return Ok(self.external.selected.clone());
        }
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
        self.write_provider(edit, |_| true)
    }

    /// The terminal form can stay open while another client edits a provider.
    /// Only the public fields and an opaque revision may leave the service.
    pub(crate) fn provider_for_edit(
        &self,
        provider: &str,
    ) -> Result<Option<(ProviderInfo, String)>> {
        let id = name(provider)?;
        if self.external.profiles.contains_key(&id) {
            return Err(E::ReadOnly);
        }
        let mut db = connect(&self.db)?;
        let tx = db.transaction()?;
        let selected = self.selected(&tx)?.as_ref() == Some(&id);
        Ok(native(&tx, &id)?.map(|p| (p.info(selected, false), p.revision)))
    }

    /// A missing revision is a create-only request, never an upsert.
    pub(crate) fn save_provider_checked(
        &self,
        edit: ProviderEdit,
        revision: Option<&str>,
    ) -> Result<ProviderInfo> {
        self.write_provider(edit, |current| current == revision)
    }

    fn write_provider(
        &self,
        edit: ProviderEdit,
        accepts: impl FnOnce(Option<&str>) -> bool,
    ) -> Result<ProviderInfo> {
        let id = name(&edit.provider)?;
        if self.external.profiles.contains_key(&id) {
            return Err(E::ReadOnly);
        }
        let mut conn = connect(&self.db)?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let prior = native(&tx, &id)?;
        if !accepts(prior.as_ref().map(|p| p.revision.as_str())) {
            return Err(E::ModelChanged);
        }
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
        self.external
            .startup_selection
            .store(false, Ordering::SeqCst);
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
        self.external
            .startup_selection
            .store(false, Ordering::SeqCst);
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
        let selected = self.selected(&tx)?.as_ref() == Some(&id);
        if selected {
            select(&tx, "")?;
        }
        tx.commit()?;
        if selected {
            self.external
                .startup_selection
                .store(false, Ordering::SeqCst);
        }
        Ok(())
    }
}
