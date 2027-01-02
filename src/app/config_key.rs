//! Project a single known setting from the same startup snapshot as diagnose
//! config. Input is a selector only, never an environment lookup or JSON path.
use super::{App, Error, Result, Value, json};
use std::str::FromStr;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ConfigKey(&'static str, &'static str, &'static str);

const MAXIMUM: &str = "环境变量只能降低上限。";
const ROUTE: &str = "仅采用当前选中服务的配置。切换地址或协议时需重新核对密钥。";

const KEYS: &[ConfigKey] = &[
    ConfigKey(
        "SM_DATA_DIR",
        "data_dir",
        "命令行指定的目录优先，其次使用环境变量和系统默认目录。",
    ),
    ConfigKey("SM_CONFIG", "config_file", "仅加载明确指定的只读配置文件。"),
    ConfigKey(
        "SM_MODEL_KEY_FILE",
        "credential_storage",
        "Windows 使用当前用户加密。Unix 仅采用通过安全检查的独立密钥文件。",
    ),
    ConfigKey(
        "SM_LLM_PROVIDER",
        "provider",
        "启动时可指定服务。手动保存或切换服务后采用新的选择。",
    ),
    ConfigKey("SM_LLM_MODEL", "model", ROUTE),
    ConfigKey("SM_LLM_BASE_URL", "base_url", ROUTE),
    ConfigKey("SM_LLM_API_FORMAT", "api_format", ROUTE),
    ConfigKey(
        "SM_LLM_API_KEY",
        "api_key",
        "仅使用与当前服务地址和协议匹配的凭据。不会显示密钥或自定义变量名。",
    ),
    ConfigKey("SM_RAG_TOP_K", "rag.top_k", MAXIMUM),
    ConfigKey("SM_RAG_MAX_CONTEXT_CHARS", "rag.max_context_chars", MAXIMUM),
    ConfigKey(
        "SM_RAG_MIN_SCORE",
        "rag.min_score",
        "环境变量只能提高最低得分。",
    ),
    ConfigKey("SM_AGENTS_MAX_STEPS", "agents.max_steps", MAXIMUM),
    ConfigKey("SM_AGENTS_MAX_RETRIES", "agents.max_retries", MAXIMUM),
];

impl ConfigKey {
    /// The selectors recognized by the configuration report, in display order.
    pub fn names() -> impl Iterator<Item = &'static str> {
        KEYS.iter().map(|key| key.0)
    }
}

impl FromStr for ConfigKey {
    type Err = &'static str;
    fn from_str(raw: &str) -> std::result::Result<Self, Self::Err> {
        const UNKNOWN: &str = "请选择 diagnose --help 中列出的配置键。";
        if raw.len() > 64 || !raw.is_ascii() {
            return Err(UNKNOWN);
        }
        let key = raw.to_ascii_uppercase().replace('-', "_");
        let key = key.strip_prefix("SM_").unwrap_or(&key);
        KEYS.iter()
            .copied()
            .find(|item| item.0.strip_prefix("SM_") == Some(key))
            .ok_or(UNKNOWN)
    }
}

impl App {
    /// Only the five validated numeric limits may include an effective value.
    pub fn diagnose_config_key(&self, key: ConfigKey) -> Result<Value> {
        let report = self.diagnostics_for("config")?;
        let ConfigKey(name, field, rule) = key;
        let source = match field {
            "config_file" if report["config_file_loaded"] == true => "SM_CONFIG",
            "config_file" => "none",
            "credential_storage" => report[field].as_str().ok_or(Error::Internal)?,
            _ => report["sources"][field].as_str().ok_or(Error::Internal)?,
        };
        let applied =
            source == name || (field == "credential_storage" && source == "model_key_file");
        let reason = if applied {
            None
        } else {
            Some(match source {
                "windows_dpapi_user" => "platform_managed",
                "unavailable" if field == "credential_storage" => "missing_or_unusable",
                _ => report["ignored_env"]
                    .as_array()
                    .ok_or(Error::Internal)?
                    .iter()
                    .find(|item| item["name"] == name)
                    .and_then(|item| item["reason"].as_str())
                    .unwrap_or("not_set"),
            })
        };
        let mut response = json!({"ok":true,"key":name,"field":field,"source":source,
            "applied":applied,"reason":reason,"rule":rule});
        let limits = self.research.retrieval_limits();
        let (steps, retries) = self.research.agent_limits();
        response["effective_value"] = match field {
            "rag.top_k" => json!(limits.top_k),
            "rag.min_score" => json!(limits.min_score),
            "rag.max_context_chars" => json!(limits.max_context_chars),
            "agents.max_steps" => json!(steps),
            "agents.max_retries" => json!(retries),
            _ => return Ok(response),
        };
        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn aliases_cannot_select_arbitrary_names_or_nested_fields() {
        let mut names = BTreeSet::new();
        for &key in KEYS {
            assert!(names.insert(key.0));
            for spelling in [
                key.0.to_string(),
                key.0.to_ascii_lowercase().replace('_', "-"),
                key.0[3..].to_ascii_lowercase(),
                key.0[3..].replace('_', "-"),
            ] {
                assert_eq!(spelling.parse::<ConfigKey>().unwrap(), key);
            }
        }
        assert_eq!(
            "sM_RaG-ToP_k".parse::<ConfigKey>().unwrap().0,
            "SM_RAG_TOP_K"
        );
        for selector in [
            "",
            "SM_",
            "*",
            "rag.top_k",
            "AGENTS_MODE",
            "SM_PERMISSION_MODE",
            "SM_PROJECT_ROOT",
            "SM_UNKNOWN_OPTION",
            "CUSTOM_PROXY_SECRET",
            "SM_SM_CONFIG",
            "SM__CONFIG",
            "llm--model",
            "rag-top-k ",
            "rag-top-k\n",
            "K",
            "../config",
            "config\0",
        ] {
            assert!(selector.parse::<ConfigKey>().is_err());
        }
    }

    #[test]
    fn only_numeric_limits_have_values_and_none_are_reloaded_from_the_process() {
        let temp = tempfile::tempdir().unwrap();
        let app = App::isolated(temp.path()).unwrap();
        for &key in KEYS {
            let report = app.diagnose_config_key(key).unwrap();
            assert_eq!(report["key"], key.0);
            assert_eq!(report["field"], key.1);
            let limit = key.0.starts_with("SM_RAG_") || key.0.starts_with("SM_AGENTS_");
            assert_eq!(
                report.get("effective_value").is_some_and(Value::is_number),
                limit
            );
            assert_eq!(report.get("effective_value").is_some(), limit);
            assert!(report.get("providers").is_none() && report.get("ignored_env").is_none());
        }
    }
}
