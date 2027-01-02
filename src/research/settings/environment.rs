//! Import only the supported read-only configuration. Never enumerate the
//! process environment or treat a project directory as a trusted config root.
use std::env;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::atomic::Ordering;

use serde_json::Value;

use super::{E, External, Profile, ProviderEdit, Result, guard, name};

#[derive(Clone, Copy)]
pub(crate) struct RetrievalLimits {
    pub top_k: usize,
    pub max_context_chars: usize,
    pub min_score: f64,
}

impl Default for RetrievalLimits {
    fn default() -> Self {
        Self {
            top_k: 6,
            max_context_chars: 12_000,
            // The native index uses BM25. Apply a threshold only when
            // explicitly configured, preserving existing native rankings.
            min_score: 0.0,
        }
    }
}

impl RetrievalLimits {
    fn parse(raw: &Value) -> Result<Self> {
        if !raw.is_object() {
            return Err(E::RetrievalConfig);
        }
        let mut limits = Self::default();
        if let Some(value) = raw.get("top_k") {
            limits.top_k = unsigned(value).map_err(|_| E::RetrievalConfig)? as usize;
        }
        if let Some(value) = raw.get("max_context_chars") {
            limits.max_context_chars = unsigned(value).map_err(|_| E::RetrievalConfig)? as usize;
        }
        if let Some(value) = raw.get("min_score") {
            limits.min_score = finite(value).map_err(|_| E::RetrievalConfig)?;
        }
        // Match the research guard's 32 passages and 256 KiB, allowing
        // four bytes per Unicode scalar. Zero explicitly disables excerpts.
        if !(1..=32).contains(&limits.top_k)
            || limits.max_context_chars > 65_536
            || limits.min_score < 0.0
        {
            return Err(E::RetrievalConfig);
        }
        Ok(limits)
    }
}

pub(super) fn unsigned(value: &Value) -> Result<u32> {
    match value {
        Value::String(s) => s.trim().parse().map_err(|_| E::Config),
        _ => value
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or(E::Config),
    }
}

pub(super) fn finite(value: &Value) -> Result<f64> {
    match value {
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => value.as_f64(),
    }
    .filter(|n| n.is_finite())
    .ok_or(E::Config)
}

fn config_path(file: OsString, home: impl FnOnce() -> Option<PathBuf>) -> Result<Option<PathBuf>> {
    // Preserve non-UTF-8 paths on platforms that support them.
    let file = match file.to_str() {
        Some(s) => PathBuf::from(s.trim()),
        None => PathBuf::from(file),
    };
    if file.as_os_str().is_empty() {
        return Ok(None);
    }
    let path = if let Ok(rest) = file.strip_prefix("~") {
        home().ok_or(E::Config)?.join(rest)
    } else {
        file
    };
    std::path::absolute(path).map(Some).map_err(|_| E::Config)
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
        Self::load_with(env::var_os("SM_CONFIG"), env::home_dir, &variable)
    }

    pub(super) fn load_with(
        file: Option<OsString>,
        home: impl FnOnce() -> Option<PathBuf>,
        lookup: &impl Fn(&str) -> Result<Option<String>>,
    ) -> Result<Self> {
        let mut settings = Self::default();
        if let Some(file) = file
            && let Some(path) = config_path(file, home)?
        {
            // Never fall back to a saved provider when an explicit import fails.
            settings.import(guard::yaml(&path)?, lookup)?;
            settings.add_policy_root(path.parent().ok_or(E::Config)?.join("policies"))?;
        }
        let provider = lookup("SM_LLM_PROVIDER")?;
        let model = lookup("SM_LLM_MODEL")?;
        let base_url = lookup("SM_LLM_BASE_URL")?;
        let api_format = lookup("SM_LLM_API_FORMAT")?;
        let api_key = lookup("SM_LLM_API_KEY")?;
        let override_profile = model.is_some() || base_url.is_some() || api_format.is_some();
        if provider.is_none() && !override_profile && api_key.is_none() {
            return Ok(settings);
        }
        let id = name(
            provider
                .as_ref()
                .or(settings.selected.as_ref())
                .map(String::as_str)
                .unwrap_or("environment"),
        )?;
        settings
            .startup_selection
            .store(provider.is_some() || override_profile, Ordering::SeqCst);
        settings.selected = Some(id.clone());
        let prior = settings.profiles.get(&id);
        if !override_profile && api_key.is_none() {
            // A provider name alone may also select an existing native entry.
            // Never read native credentials into an external profile.
            return Ok(settings);
        }
        let complete_route = prior.is_none() && base_url.is_some() && model.is_some();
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
        let mut profile = Profile::new(&edit, String::new(), String::new())?;
        let same_route = prior.filter(|previous| {
            previous.base_url == profile.base_url && previous.api_format == profile.api_format
        });
        // A generic cloud credential is not an instruction to authenticate
        // to a local YAML proxy. Such proxies can bind api_key_env explicitly.
        // A complete environment-only route can supply its own local key.
        let key = api_key
            .filter(|_| profile.api_format != "ollama")
            .filter(|_| (profile.remote && same_route.is_some()) || complete_route)
            .or_else(|| same_route.map(|p| p.api_key.clone()));
        if let Some(key) = key {
            profile = Profile::new(&edit, key, String::new())?;
        }
        if let Some(previous) = same_route {
            profile.explicit_key_env = previous.explicit_key_env;
            profile.generation.clone_from(&previous.generation);
            profile.timeout = previous.timeout;
        }
        Self::bind_revision(&mut profile)?;
        settings.profiles.insert(id, profile);
        Ok(settings)
    }

    #[cfg(test)]
    pub(in crate::research) fn read_legacy(&mut self, config: Value) -> Result<()> {
        self.import(config, &variable)
    }

    fn import(
        &mut self,
        config: Value,
        lookup: &impl Fn(&str) -> Result<Option<String>>,
    ) -> Result<()> {
        if !config.is_object() {
            return Err(E::Config);
        }
        if let Some(rag) = config.get("rag") {
            self.retrieval = RetrievalLimits::parse(rag)?;
        }
        if let Some(agents) = config.get("agents") {
            if !agents.is_object() {
                return Err(E::Config);
            }
            self.max_steps = agents.get("max_steps").map(unsigned).transpose()?;
            self.max_retries = agents.get("max_retries").map(unsigned).transpose()?;
            if self.max_steps == Some(0) {
                return Err(E::Config);
            }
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
                .enumerate()
                .map(|(index, v)| {
                    Ok((
                        string(v, "provider")?
                            .or(string(v, "name")?)
                            .or(string(v, "id")?)
                            .unwrap_or_else(|| format!("provider_{index}")),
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
                model: string(item, "model")?
                    .or_else(|| {
                        (id == "openrouter" && item["model"].is_null())
                            .then(|| "anthropic/claude-3.5-sonnet".to_owned())
                    })
                    .ok_or(E::Config)?,
                api_format: string(item, "api_format")?
                    .or(string(item, "format")?)
                    .unwrap_or_else(|| default_format(&id)),
                base_url: string(item, "base_url")?
                    .or(string(item, "baseURL")?)
                    .or_else(|| {
                        (id == "openrouter"
                            && item["base_url"].is_null()
                            && item["baseURL"].is_null())
                        .then(|| "https://openrouter.ai/api/v1".to_owned())
                    })
                    .ok_or(E::Config)?,
                ..ProviderEdit::default()
            };
            let mut profile = Profile::new(&edit, String::new(), String::new())?;
            // A local mapping called "openai" must never inherit a cloud
            // OPENAI_API_KEY unless the operator explicitly selected it.
            let env_name = string(item, "api_key_env")?;
            let explicit_key_env = env_name.is_some();
            if profile.api_format == "ollama" && explicit_key_env {
                return Err(E::Config);
            }
            let valid_variable =
                |key: &str| key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
            let key = match (string(item, "api_key")?, env_name) {
                (Some(key), _) => Some(key),
                (None, Some(var)) if valid_variable(&var) => lookup(&var)?,
                (None, Some(_)) => return Err(E::Config),
                // Even an explicit empty/null binding disables inference.
                (None, None)
                    if profile.remote
                        && item.get("api_key_env").is_none()
                        && valid_variable(&id) =>
                {
                    lookup(&format!("{}_API_KEY", id.to_ascii_uppercase()))?
                }
                _ => None,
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
}

fn default_format(id: &str) -> String {
    if id.contains("anthropic") || id.contains("claude") {
        "anthropic"
    } else {
        "openai"
    }
    .to_owned()
}
