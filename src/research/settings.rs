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
use super::{
    credentials::{Binding, Store, valid_plaintext},
    guard,
};

mod environment;
#[cfg(any(unix, test))]
mod legacy_keys;
mod sources;
use environment::{RetrievalLimits, finite, unsigned};
use sources::{Route, Sources};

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
    pub invalid_config: bool,
    pub key_locked: bool,
    pub provider: String,
    pub revision: String,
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
    sources: Route,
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

#[path = "../../shared/endpoint.rs"]
mod endpoint;
pub(crate) use endpoint::{format_label, ollama, ollama_cloud, protocol};

pub(crate) fn validated_base(raw: &str, format: &str) -> Result<String> {
    Ok(destination(raw, format)?.base)
}

pub(super) fn api_path(format: &str) -> Result<&'static str> {
    protocol(format)
        .map(|(_, route)| route)
        .map_err(|_| E::Config)
}

fn destination(raw: &str, format: &str) -> Result<endpoint::Endpoint> {
    let endpoint = endpoint::parse(raw, format).map_err(|_| E::Config)?;
    // Validate the exact request target again with the transport's parser.
    // Do not bind credentials to a spelling the transport would reinterpret.
    let target = format!("{}{}", endpoint.base, endpoint.route);
    let url = Url::parse(&target).map_err(|_| E::Config)?;
    let host = url.host_str().ok_or(E::Config)?;
    let local = host == "[::1]"
        || host
            .parse::<std::net::Ipv4Addr>()
            .is_ok_and(|ip| ip.is_loopback());
    if url.as_str() != target
        || local == endpoint.remote
        || !(url.scheme() == "https" || (local && url.scheme() == "http"))
        || url.port() == Some(0)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(E::Config);
    }
    Ok(endpoint)
}

impl Profile {
    fn new(edit: &ProviderEdit, key: String, revision: String) -> Result<Self> {
        let provider = name(&edit.provider)?;
        let model = edit.model.trim().to_string();
        let endpoint = destination(&edit.base_url, &edit.api_format)?;
        if model.is_empty()
            || model.len() > 256
            || model.chars().any(char::is_control)
            || (endpoint.format == "ollama" && (!key.is_empty() || ollama_cloud(&model)))
            || key.len() > 4096
            || !key.bytes().all(|byte| byte.is_ascii_graphic())
            || guard::sensitive(&model, &key)
            || endpoint.contains_key(&key)
            || guard::sensitive(&endpoint.base, &key)
            || guard::sensitive(&provider, &key)
        {
            return Err(E::Config);
        }
        Ok(Self {
            sources: Route::uniform("saved"),
            key_locked: false,
            provider,
            model,
            api_format: endpoint.format.to_owned(),
            base_url: endpoint.base,
            api_key: key,
            explicit_key_env: false,
            remote: endpoint.remote,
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
            invalid_config: false,
            key_locked: self.key_locked,
            provider: self.provider.clone(),
            revision: self.revision.clone(),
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
        let ollama = self.api_format == "ollama";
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
                        || (field == "top_k" && !anthropic && !ollama)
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
                        _ => !anthropic && !responses && !ollama && (-2.0..=2.0).contains(&number),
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
    sources: Sources,
    profiles: BTreeMap<String, Profile>,
    selected: Option<String>,
    startup_selection: Arc<AtomicBool>,
    retrieval: RetrievalLimits,
    pub max_retries: Option<u32>,
    max_steps: Option<u32>,
    policies: Vec<(PathBuf, Arc<AtomicBool>)>,
}

impl External {
    const DEFAULT_STEPS: u32 = 4;
    const DEFAULT_RETRIES: u32 = 3;

    pub(super) fn retry_limit(&self) -> u32 {
        self.max_retries.unwrap_or(Self::DEFAULT_RETRIES)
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
        if self.max_steps.unwrap_or(Self::DEFAULT_STEPS) < if multi { 4 } else { 1 } {
            return Err(E::Policy);
        }
        self.check_roots(|path| guard::permissions(path, multi, remote, false))
    }
}

// Invalid records must not be represented by a usable Profile. A record whose
// identity cannot be verified is neither a repair candidate nor an empty slot.
enum Native {
    Valid(Profile),
    Repair(ProviderInfo),
    Hidden,
}

impl Native {
    fn revision(&self) -> Result<&str> {
        match self {
            Self::Valid(p) => Ok(&p.revision),
            Self::Repair(p) => Ok(&p.revision),
            Self::Hidden => Err(E::Storage),
        }
    }

    fn info(self, selected: bool) -> Result<ProviderInfo> {
        match self {
            Self::Valid(p) => Ok(p.info(selected, false)),
            Self::Repair(mut info) => {
                info.selected = selected;
                Ok(info)
            }
            Self::Hidden => Err(E::Storage),
        }
    }
}

fn native(conn: &Connection, id: &str, store: &Store) -> Result<Option<Native>> {
    use rusqlite::types::ValueRef;
    let mut stmt =
        conn.prepare("SELECT model,format,url,key,revision FROM providers WHERE name=?1")?;
    let mut rows = stmt.query([id])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    let Ok(revision) = row.get_ref(4)?.as_str() else {
        return Ok(Some(Native::Hidden));
    };
    if name(id).as_deref() != Ok(id) || !Uuid::parse_str(revision).is_ok_and(|uuid| !uuid.is_nil())
    {
        return Ok(Some(Native::Hidden));
    }

    // STRICT TEXT can still contain invalid UTF-8. A malformed key is
    // locked, never silently reinterpreted as a keyless local connection.
    let key = row.get_ref(3)?.as_str().ok();
    let [
        ValueRef::Text(model),
        ValueRef::Text(api_format),
        ValueRef::Text(base_url),
    ] = [row.get_ref(0)?, row.get_ref(1)?, row.get_ref(2)?]
    else {
        return Ok(Some(Native::Hidden));
    };
    let repair = || -> Result<Option<Native>> {
        let has_key = key != Some("");
        // Distinguish even different invalid byte sequences in a stale form.
        // Never include the credential or its ciphertext in the revision.
        let route = [model, api_format, base_url].map(crate::checksum::sha256);
        let revision = digest(&("repair-v2", id, revision, route, has_key))?;
        Ok(Some(Native::Repair(ProviderInfo {
            provider: id.to_string(),
            revision,
            invalid_config: true,
            key_locked: has_key,
            has_api_key: has_key,
            model: String::new(),
            api_format: String::new(),
            base_url: String::new(),
            remote: false,
            selected: false,
            read_only: false,
        })))
    };
    let [Ok(model), Ok(api_format), Ok(base_url)] =
        [model, api_format, base_url].map(std::str::from_utf8)
    else {
        return repair();
    };
    let credential = key.and_then(|stored| {
        Binding {
            provider: id,
            url: base_url,
            format: api_format,
            revision,
        }
        .read(store, stored)
    });
    if credential
        .as_deref()
        .is_some_and(|value| guard::sensitive(id, value))
    {
        return Ok(Some(Native::Hidden));
    }
    let locked = credential.is_none();
    let edit = ProviderEdit {
        provider: id.to_string(),
        model: model.into(),
        api_format: api_format.into(),
        base_url: base_url.into(),
        ..Default::default()
    };
    match Profile::new(&edit, credential.unwrap_or_default(), revision.into()) {
        Ok(mut profile) => {
            profile.key_locked = locked;
            External::bind_revision(&mut profile)?;
            Ok(Some(Native::Valid(profile)))
        }
        Err(E::Config) => repair(),
        Err(error) => Err(error),
    }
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
    /// Explicit opt-in only. Opening a Unix database never migrates plaintext.
    pub fn protect_legacy_model_keys(&self) -> Result<usize> {
        #[cfg(any(unix, test))]
        if matches!(self.store, Store::File(_)) {
            return legacy_keys::protect(self);
        }
        Err(E::KeyFile)
    }

    /// A conversation can span provider switches. Check the readable keys in
    /// both configuration sources in place, including shadowed native profiles.
    pub(crate) fn check_archive_credential<'a>(
        &self,
        fields: impl Iterator<Item = &'a str> + Clone,
    ) -> Result<()> {
        let matches = |p: &Profile| {
            !p.api_key.is_empty() && fields.clone().any(|text| text.contains(&p.api_key))
        };
        if self.external.profiles.values().any(matches) {
            return Err(E::Sensitive);
        }
        let mut db = connect(&self.db)?;
        let tx = db.transaction()?;
        let mut stmt = tx.prepare("SELECT name,key FROM providers WHERE key<>''")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            // A locked legacy value must still be redacted from archives.
            // Never turn it into a grant for a model request.
            if let Ok(key) = row.get_ref(1)?.as_str()
                && valid_plaintext(key)
                && fields.clone().any(|text| text.contains(key))
            {
                return Err(E::Sensitive);
            }
            if let Ok(id) = row.get_ref(0)?.as_str()
                && let Some(Native::Valid(profile)) = native(&tx, id, &self.store)?
                && matches(&profile)
            {
                return Err(E::Sensitive);
            }
        }
        Ok(())
    }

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
        Ok(self.selection(conn)?.0)
    }

    fn selection(&self, conn: &Connection) -> Result<(Option<String>, &'static str)> {
        // Process overrides are never persisted. An explicit in-session save
        // or switch takes precedence, including across clones of this service.
        if self.external.startup_selection.load(Ordering::SeqCst) {
            return Ok((
                self.external.selected.clone(),
                self.external.sources.selection(),
            ));
        }
        // A present but unreadable choice is a deliberate stop. Only an
        // absent row can inherit an external default, which may be remote.
        let saved = conn
            .query_row("SELECT name FROM selection WHERE id=1", [], |row| {
                Ok(row.get_ref(0)?.as_str().ok().map(str::to_owned))
            })
            .optional()?;
        let (id, source) = match saved {
            Some(id) => (id, "saved"),
            None if self.external.selected.is_some() => (
                self.external.selected.clone(),
                self.external.sources.selection(),
            ),
            None => (None, "none"),
        };
        Ok((id.filter(|s| name(s).as_ref() == Ok(s)), source))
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
        match native(&tx, &id, &self.store)? {
            Some(Native::Valid(profile)) => Ok(Some(profile)),
            Some(Native::Hidden) => Err(E::Storage),
            Some(Native::Repair(_)) | None => Ok(None),
        }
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
        Ok(self.providers_with_source()?.0)
    }

    fn providers_with_source(&self) -> Result<(Vec<ProviderInfo>, &'static str)> {
        let mut conn = connect(&self.db)?;
        let tx = conn.transaction()?;
        let (current, source) = self.selection(&tx)?;
        let mut profiles = self
            .external
            .profiles
            .iter()
            .map(|(id, p)| (id.clone(), p.info(current.as_ref() == Some(id), true)))
            .collect::<BTreeMap<_, _>>();
        let mut stmt = tx.prepare("SELECT name FROM providers ORDER BY name")?;
        for id in stmt.query_map([], |row| {
            Ok(row.get_ref(0)?.as_str().ok().map(str::to_owned))
        })? {
            let Some(id) = id? else { continue };
            if let std::collections::btree_map::Entry::Vacant(entry) = profiles.entry(id) {
                let stored = native(&tx, entry.key(), &self.store)?.ok_or(E::Storage)?;
                if !matches!(stored, Native::Hidden) {
                    let selected = current.as_ref() == Some(entry.key());
                    entry.insert(stored.info(selected)?);
                }
            }
        }
        Ok((profiles.into_values().collect(), source))
    }

    pub fn save_provider(&self, edit: ProviderEdit) -> Result<ProviderInfo> {
        self.write_provider(edit, |_| true)
    }

    /// Only an explicit CLI import may persist a fully environment-supplied
    /// provider. Never fill missing fields from YAML or saved credentials.
    pub fn import_environment_provider(&self) -> Result<()> {
        let source = &self.external.sources;
        if source.file_loaded
            || !["SM_LLM_PROVIDER", "SM_LLM_MODEL", "SM_LLM_BASE_URL"]
                .iter()
                .all(|key| source.variables.contains(key))
        {
            return Err(E::ImportEnvironment);
        }
        let profile = self
            .external
            .selected
            .as_ref()
            .and_then(|id| self.external.profiles.get(id))
            .filter(|profile| profile.ready())
            .ok_or(E::ImportEnvironment)?;
        if !self.store.available() && !profile.api_key.is_empty() {
            return Err(E::ImportKeyStorage);
        }
        let mut conn = connect(&self.db)?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Check under the same writer lock as the insert, even for a damaged
        // or hidden record. Never read or transfer a previous credential.
        if tx
            .prepare("SELECT 1 FROM providers WHERE name=?1")?
            .exists([&profile.provider])?
        {
            return Err(E::ProviderExists);
        }
        if !self.external.startup_selection.load(Ordering::SeqCst) {
            return Err(E::ModelChanged);
        }
        let mut native = profile.clone();
        native.revision = Uuid::new_v4().to_string();
        match self.commit_provider(tx, native) {
            Ok(_) => Ok(()),
            Err(E::LockedKey | E::KeyFile) => Err(E::ImportKeyStorage),
            Err(err) => Err(err),
        }
    }

    /// Read only the named native route. SQL checks whether a credential is
    /// present without returning any key or ciphertext to the caller.
    pub fn ollama_provider(&self, provider: &str) -> Result<ProviderInfo> {
        let id = name(provider)?;
        if self.external.profiles.contains_key(&id) {
            return Err(E::ReadOnly);
        }
        let mut db = connect(&self.db)?;
        let tx = db.transaction()?;
        let mut stmt =
            tx.prepare("SELECT model,format,url,revision,key='' FROM providers WHERE name=?1")?;
        let mut rows = stmt.query([&id])?;
        let row = rows.next()?.ok_or(E::ModelChanged)?;
        let text =
            |index: usize| -> Result<&str> { row.get_ref(index)?.as_str().map_err(|_| E::Config) };
        if !row.get::<_, bool>(4)? || protocol(text(1)?).map_err(|_| E::Config)?.0 != "ollama" {
            return Err(E::Config);
        }
        let revision = text(3)?;
        if !Uuid::parse_str(revision).is_ok_and(|v| !v.is_nil()) {
            return Err(E::Config);
        }
        let edit = ProviderEdit {
            provider: id.clone(),
            model: text(0)?.into(),
            api_format: "ollama".into(),
            base_url: text(2)?.into(),
            ..Default::default()
        };
        let mut profile = Profile::new(&edit, String::new(), revision.into())?;
        if profile.remote || !profile.ready() {
            return Err(E::Config);
        }
        External::bind_revision(&mut profile)?;
        Ok(profile.info(self.selected(&tx)?.as_ref() == Some(&id), false))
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
        let info = native(&tx, &id, &self.store)?
            .map(|p| p.info(selected))
            .transpose()?;
        Ok(info.map(|p| {
            let revision = p.revision.clone();
            (p, revision)
        }))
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
        let prior = native(&tx, &id, &self.store)?;
        if !accepts(prior.as_ref().map(Native::revision).transpose()?) {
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
        let prior = match prior {
            Some(Native::Valid(p)) => Some(p),
            Some(Native::Repair(info)) if keep && info.has_api_key => return Err(E::LockedKey),
            Some(Native::Hidden) => return Err(E::Storage),
            _ => None,
        };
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
        if keep
            && !credential.is_empty()
            && protocol(&edit.api_format).map_err(|_| E::Config)?.0 == "ollama"
        {
            return Err(E::KeyChange);
        }
        let profile = Profile::new(&edit, credential.to_owned(), Uuid::new_v4().to_string())?;
        if keep
            && !credential.is_empty()
            && prior.as_ref().is_some_and(|p| {
                p.base_url != profile.base_url || p.api_format != profile.api_format
            })
        {
            return Err(E::KeyChange);
        }
        self.commit_provider(tx, profile)
    }

    fn commit_provider(
        &self,
        tx: rusqlite::Transaction<'_>,
        mut profile: Profile,
    ) -> Result<ProviderInfo> {
        let stored = Binding {
            provider: &profile.provider,
            url: &profile.base_url,
            format: &profile.api_format,
            revision: &profile.revision,
        }
        .seal(&self.store, &profile.api_key)?;
        tx.execute(
            "INSERT INTO providers(name,model,format,url,key,revision) VALUES(?1,?2,?3,?4,?5,?6)
             ON CONFLICT(name) DO UPDATE SET model=excluded.model, format=excluded.format,
                 url=excluded.url, key=excluded.key, revision=excluded.revision",
            params![
                profile.provider,
                profile.model,
                profile.api_format,
                profile.base_url,
                stored,
                profile.revision
            ],
        )?;
        // Bind the public revision exactly as native() will on the next read.
        // The credential and database always use the private UUID above.
        External::bind_revision(&mut profile)?;
        select(&tx, &profile.provider)?;
        tx.commit()?;
        self.external
            .startup_selection
            .store(false, Ordering::SeqCst);
        Ok(profile.info(true, false))
    }

    pub fn select_provider(&self, provider: &str) -> Result<()> {
        self.select_provider_checked(provider, None)
    }

    pub(crate) fn select_provider_checked(
        &self,
        provider: &str,
        expected: Option<&str>,
    ) -> Result<()> {
        let id = name(provider)?;
        let mut conn = connect(&self.db)?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let target = match self.external.profiles.get(&id) {
            Some(p) => Some(p.info(false, true)),
            None => native(&tx, &id, &self.store)?
                .map(|p| p.info(false))
                .transpose()?,
        };
        if expected.is_some() && target.as_ref().map(|p| p.revision.as_str()) != expected {
            return Err(E::ModelChanged);
        }
        if target.ok_or(E::Unconfigured)?.invalid_config {
            return Err(E::Config);
        }
        select(&tx, &id)?;
        tx.commit()?;
        self.external
            .startup_selection
            .store(false, Ordering::SeqCst);
        Ok(())
    }

    pub fn delete_provider(&self, provider: &str) -> Result<()> {
        self.delete_provider_checked(provider, None)
    }

    pub(crate) fn delete_provider_checked(
        &self,
        provider: &str,
        expected: Option<&str>,
    ) -> Result<()> {
        let id = name(provider)?;
        if self.external.profiles.contains_key(&id) {
            return Err(E::ReadOnly);
        }
        let mut conn = connect(&self.db)?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let stored = native(&tx, &id, &self.store)?;
        let revision = stored.as_ref().map(Native::revision).transpose()?;
        if expected.is_some() && revision != expected {
            return Err(E::ModelChanged);
        }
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
