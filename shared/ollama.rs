//! Wire format and display rules shared by the service, Web and terminal.
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

pub(crate) const DEFAULT_ORIGIN: &str = "http://127.0.0.1:11434";
pub(crate) const MAX_MODELS: usize = 4096;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OllamaModel {
    pub name: String,
    /// Local storage size in bytes when supplied by the daemon.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

impl OllamaModel {
    pub(crate) fn label(&self) -> String {
        let Some(n) = self.size else {
            return self.name.clone();
        };
        for (factor, unit) in [(1 << 30, "GiB"), (1 << 20, "MiB"), (1 << 10, "KiB")] {
            if n >= factor {
                return format!("{} · {:.1} {unit}", self.name, n as f64 / factor as f64);
            }
        }
        format!("{} · {n} B", self.name)
    }
}

pub(crate) fn local_name(name: &str) -> bool {
    // The optional prefix is a registry[:port] and a namespace. The model
    // and tag cannot be a URL, a command option or a path escape.
    static NAME: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"^(?:[a-zA-Z0-9][a-zA-Z0-9._-]*(?::[0-9]{1,5})?/)?",
            r"(?:[a-zA-Z0-9][a-zA-Z0-9._-]*/)?",
            r"[a-zA-Z0-9][a-zA-Z0-9._-]*(?::[a-zA-Z0-9][a-zA-Z0-9._-]*)?$"
        ))
        .expect("Ollama model identifier")
    });
    name.len() <= 256
        && NAME.is_match(name)
        && !super::ollama_cloud(name)
        && !super::sensitive(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_inventory_labels_share_binary_units_and_handle_missing_sizes() {
        let mut model = OllamaModel {
            name: "local:v1".into(),
            size: None,
        };
        assert_eq!(model.label(), "local:v1");
        for (bytes, label) in [
            (0, "0 B"),
            (1023, "1023 B"),
            (1536, "1.5 KiB"),
            (1 << 20, "1.0 MiB"),
            (1 << 30, "1.0 GiB"),
        ] {
            model.size = Some(bytes);
            assert_eq!(model.label(), format!("local:v1 · {label}"));
        }
    }
}
