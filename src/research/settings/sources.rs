//! Record only fixed source labels while resolving settings. No raw paths,
//! service addresses, credential variable names or values enter this report.
use super::{E, External, ProviderInfo, Research, Result, RetrievalLimits, unsigned};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

type Labels = BTreeMap<&'static str, &'static str>;

#[derive(Clone, Copy)]
pub(super) struct Route {
    pub model: &'static str,
    pub base_url: &'static str,
    pub api_format: &'static str,
    pub api_key: &'static str,
}

impl Route {
    pub fn uniform(source: &'static str) -> Self {
        Self {
            model: source,
            base_url: source,
            api_format: source,
            api_key: source,
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct Sources {
    pub file_loaded: bool,
    pub selected_by_file: bool,
    pub variables: BTreeSet<&'static str>,
    pub ignored: Labels,
    limits: Labels,
}

const RAG: [(&str, &str); 3] = [
    ("rag.top_k", "SM_RAG_TOP_K"),
    ("rag.max_context_chars", "SM_RAG_MAX_CONTEXT_CHARS"),
    ("rag.min_score", "SM_RAG_MIN_SCORE"),
];
const AGENTS: [(&str, &str); 2] = [
    ("agents.max_steps", "SM_AGENTS_MAX_STEPS"),
    ("agents.max_retries", "SM_AGENTS_MAX_RETRIES"),
];

impl Sources {
    pub fn file(&mut self, data: &Value) {
        self.file_loaded = true;
        for (field, _) in RAG.into_iter().chain(AGENTS) {
            let (group, key) = field.split_once('.').expect("fixed section.field");
            if data[group].get(key).is_some() {
                self.limits.insert(field, "SM_CONFIG");
            }
        }
    }

    fn tighten<T: PartialOrd>(
        &mut self,
        (key, env): (&'static str, &'static str),
        current: T,
        proposed: T,
        minimum: bool,
    ) -> bool {
        let relaxes = if minimum {
            proposed < current
        } else {
            proposed > current
        };
        if proposed == current {
            self.ignored.insert(env, "same_limit");
        } else if relaxes {
            self.ignored.insert(env, "would_relax_limit");
        } else {
            self.limits.insert(key, env);
            return true;
        }
        false
    }

    pub fn selection(&self) -> &'static str {
        if self.variables.contains("SM_LLM_PROVIDER") {
            "SM_LLM_PROVIDER"
        } else if self.selected_by_file {
            "SM_CONFIG"
        } else {
            "environment"
        }
    }
}

impl External {
    /// Limits from the process may restrict, but cannot expand, a validated
    /// file setting or native default. Validate before comparing to that cap.
    pub(super) fn restrict(
        &mut self,
        lookup: &impl Fn(&str) -> Result<Option<String>>,
    ) -> Result<()> {
        let mut raw = json!({});
        for (field, var) in RAG {
            if let Some(value) = lookup(var)? {
                raw[&field["rag.".len()..]] = Value::String(value);
            }
        }
        let limits = RetrievalLimits::parse(&raw)?;
        if raw.get("top_k").is_some()
            && self
                .sources
                .tighten(RAG[0], self.retrieval.top_k, limits.top_k, false)
        {
            self.retrieval.top_k = limits.top_k;
        }
        if raw.get("max_context_chars").is_some()
            && self.sources.tighten(
                RAG[1],
                self.retrieval.max_context_chars,
                limits.max_context_chars,
                false,
            )
        {
            self.retrieval.max_context_chars = limits.max_context_chars;
        }
        if raw.get("min_score").is_some()
            && self
                .sources
                .tighten(RAG[2], self.retrieval.min_score, limits.min_score, true)
        {
            self.retrieval.min_score = limits.min_score;
        }
        for (index, pair) in AGENTS.into_iter().enumerate() {
            let Some(value) = lookup(pair.1)? else {
                continue;
            };
            let proposed = unsigned(&Value::String(value)).map_err(|_| E::AgentLimits)?;
            let (slot, default) = if index == 0 {
                if proposed == 0 {
                    return Err(E::AgentLimits);
                }
                (&mut self.max_steps, Self::DEFAULT_STEPS)
            } else {
                (&mut self.max_retries, Self::DEFAULT_RETRIES)
            };
            if self
                .sources
                .tighten(pair, slot.unwrap_or(default), proposed, false)
            {
                *slot = Some(proposed);
            }
        }
        Ok(())
    }

    fn route_sources(&self, active: Option<&ProviderInfo>) -> Route {
        let Some(provider) = active else {
            return Route::uniform("none");
        };
        if provider.invalid_config {
            return Route::uniform("unavailable");
        }
        if let Some(profile) = self.profiles.get(&provider.provider) {
            return profile.sources;
        }
        let mut route = Route::uniform("saved");
        if provider.key_locked {
            route.api_key = "locked";
        } else if !provider.has_api_key {
            route.api_key = "none";
        }
        route
    }
}

impl Research {
    pub(crate) fn agent_limits(&self) -> (u32, u32) {
        (
            self.external.max_steps.unwrap_or(External::DEFAULT_STEPS),
            self.external.retry_limit(),
        )
    }

    pub(crate) fn config_diagnostics(&self) -> Result<Value> {
        let (providers, selection) = self.providers_with_source()?;
        let active = providers.iter().find(|provider| provider.selected);
        let route = self.external.route_sources(active);
        let source = &self.external.sources;
        let mut labels = source.limits.clone();
        for (field, _) in RAG.into_iter().chain(AGENTS) {
            labels.entry(field).or_insert("default");
        }
        labels.extend([
            ("provider", selection),
            ("model", route.model),
            ("api_format", route.api_format),
            ("base_url", route.base_url),
            ("api_key", route.api_key),
        ]);
        let mut applied: BTreeSet<_> = labels
            .values()
            .copied()
            .filter(|name| name.starts_with("SM_"))
            .collect();
        if source.file_loaded {
            applied.insert("SM_CONFIG");
        }
        let mut ignored = source.ignored.clone();
        for &name in &source.variables {
            if !applied.contains(name) {
                ignored.entry(name).or_insert(if name == "SM_LLM_PROVIDER" {
                    "saved_selection"
                } else {
                    "inactive_provider"
                });
            } else {
                ignored.remove(name);
            }
        }
        let ignored: Vec<_> = ignored
            .into_iter()
            .map(|(name, reason)| json!({"name":name, "reason":reason}))
            .collect();
        Ok(
            json!({"providers":providers.len(), "config_file_loaded":source.file_loaded,
            "sources":labels, "env_override_keys":applied,"ignored_env":ignored}),
        )
    }
}
