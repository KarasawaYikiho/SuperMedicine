//! Display only addresses that the browser can serialize without changing.
//! The service rechecks the exact request URL before binding any credential.
#[path = "../../../shared/endpoint.rs"]
mod common;
pub(super) use common::{Endpoint, format_label, ollama, ollama_cloud, sensitive};

pub(super) fn parse(raw: &str, format: &str) -> Result<Endpoint, &'static str> {
    let parsed = common::parse(raw, format)?;
    #[cfg(target_arch = "wasm32")]
    {
        let target = format!("{}{}", parsed.base, parsed.route);
        let url = web_sys::Url::new(&target).map_err(|_| common::INVALID)?;
        if url.href() != target {
            return Err(common::INVALID);
        }
    }
    Ok(parsed)
}
