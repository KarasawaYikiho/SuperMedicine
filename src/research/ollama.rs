//! User-requested inventory of an existing loopback Ollama service. This is
//! metadata only: no model request, discovery probe, credentials or pull.
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use reqwest::{Client, StatusCode, redirect};
use serde::Serialize;
use serde_json::Value;

pub use super::settings::ollama::OllamaModel;
use super::settings::ollama::{MAX_MODELS, local_name};
use super::{
    OLLAMA_DEFAULT, ProviderEdit, ProviderInfo, Research, ResearchError as E, Result, ollama_cloud,
};

#[cfg(test)]
mod tests;

const MAX_BYTES: usize = 2 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct OllamaModels {
    pub models: Vec<OllamaModel>,
    pub revision: String,
}

impl Research {
    /// Only for an explicit user action on the built-in Ollama preset.
    /// No caller-provided address is accepted, even during initial setup.
    pub async fn default_ollama_models(&self) -> Result<Vec<OllamaModel>> {
        self.read_ollama_inventory(None).await
    }

    /// Read the installed models for one saved provider, without selecting it.
    pub async fn ollama_models(
        &self,
        provider: &str,
        expected_revision: &str,
    ) -> Result<OllamaModels> {
        let target = self.pinned_ollama(provider, expected_revision)?;
        let models = self.read_ollama_inventory(Some(&target)).await?;
        Ok(OllamaModels {
            models,
            revision: target.revision,
        })
    }

    fn inventory_request(&self, target: Option<&ProviderInfo>) -> Result<reqwest::RequestBuilder> {
        self.external.authorize(false, false)?;
        let client = Client::builder()
            .no_proxy()
            .redirect(redirect::Policy::none())
            .connect_timeout(Duration::from_secs(2))
            .timeout(TIMEOUT)
            .build()
            .map_err(|_| E::Transport)?;
        let base = target.map_or(OLLAMA_DEFAULT, |t| t.base_url.as_str());
        Ok(client.get(format!("{base}/api/tags")))
    }

    async fn read_ollama_inventory(
        &self,
        target: Option<&ProviderInfo>,
    ) -> Result<Vec<OllamaModel>> {
        let models = fetch(self.inventory_request(target)?).await?;
        // Do not hold a database transaction during network I/O. A changed
        // or removed service, or a withdrawn grant, invalidates this result.
        if let Some(target) = target {
            match self.pinned_ollama(&target.provider, &target.revision) {
                Ok(_) => (),
                Err(E::Storage) => return Err(E::Storage),
                Err(_) => return Err(E::ModelChanged),
            }
        }
        self.external.authorize(false, false)?;
        Ok(models)
    }

    fn pinned_ollama(&self, provider: &str, expected: &str) -> Result<ProviderInfo> {
        if expected.trim().is_empty() {
            return Err(E::Input);
        }
        let target = self.ollama_provider(provider)?;
        if target.revision != expected {
            return Err(E::ModelChanged);
        }
        Ok(target)
    }

    /// The caller confirms the exact name from the user-requested inventory.
    /// Save only the model, with a second revision check inside the write.
    pub fn select_ollama_model(
        &self,
        provider: &str,
        model: &str,
        expected_revision: &str,
    ) -> Result<ProviderInfo> {
        let target = self.pinned_ollama(provider, expected_revision)?;
        if !local_name(model) {
            return Err(E::Config);
        }
        self.save_provider_checked(
            ProviderEdit {
                provider: target.provider,
                api_format: target.api_format,
                base_url: target.base_url,
                model: model.to_owned(),
                ..Default::default()
            },
            Some(expected_revision),
        )
    }
}

fn transport(error: reqwest::Error) -> E {
    if error.is_timeout() {
        E::Timeout
    } else {
        E::Transport
    }
}

async fn fetch(request: reqwest::RequestBuilder) -> Result<Vec<OllamaModel>> {
    let mut response = request.send().await.map_err(transport)?;
    if response.status() != StatusCode::OK {
        return Err(E::Transport);
    }
    if response
        .content_length()
        .is_some_and(|n| n > MAX_BYTES as u64)
    {
        return Err(E::InvalidModelList);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(transport)? {
        if chunk.len() > MAX_BYTES - bytes.len() {
            return Err(E::InvalidModelList);
        }
        bytes.extend_from_slice(&chunk);
    }
    parse(&bytes)
}

// Apply the same provenance checks to installed names and every native chat
// record. An alias can look local while its parent or details report a cloud model.
pub(super) fn reports_remote(item: &Value) -> bool {
    [item, &item["details"]].into_iter().any(|entry| {
        [
            "remote_model",
            "remote_host",
            "remote",
            "is_remote",
            "cloud",
            "is_cloud",
        ]
        .iter()
        .any(|field| {
            entry
                .get(field)
                .is_some_and(|v| !v.is_null() && v != false && v != "")
        }) || ["model", "parent_model"]
            .iter()
            .any(|field| entry[*field].as_str().is_some_and(ollama_cloud))
    })
}

fn parse(bytes: &[u8]) -> Result<Vec<OllamaModel>> {
    let body: Value = serde_json::from_slice(bytes).map_err(|_| E::InvalidModelList)?;
    let items = body["models"].as_array().ok_or(E::InvalidModelList)?;
    if !body["error"].is_null() || items.len() > MAX_MODELS {
        return Err(E::InvalidModelList);
    }
    let mut local = BTreeMap::new();
    let mut excluded = BTreeSet::new();
    for item in items {
        let Some(name) = item["name"].as_str().filter(|s| local_name(s)) else {
            continue;
        };
        if reports_remote(item) || item.get("model").is_some_and(|model| model != name) {
            // Conflicting entries cannot turn a remote alias into a local one,
            // regardless of the order returned by a gateway.
            excluded.insert(name);
            continue;
        }
        let size = item["size"].as_u64();
        local.entry(name).or_insert(size);
    }
    Ok(local
        .into_iter()
        .filter(|(name, _)| !excluded.contains(name))
        .map(|(name, size)| OllamaModel {
            name: name.to_owned(),
            size,
        })
        .collect())
}
