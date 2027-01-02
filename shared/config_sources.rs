//! Shared, display-only projection of the configuration diagnostic.
//! Never insert server strings, custom credential bindings or values into a UI.
use serde_json::Value;

type Row = (&'static str, &'static str);
pub struct Report {
    pub current: &'static str,
    pub title: String,
    pub groups: Vec<(&'static str, Vec<Row>)>,
}

const VARIABLES: [&str; 11] = [
    "SM_DATA_DIR",
    "SM_LLM_PROVIDER",
    "SM_LLM_MODEL",
    "SM_LLM_API_FORMAT",
    "SM_LLM_BASE_URL",
    "SM_LLM_API_KEY",
    "SM_RAG_TOP_K",
    "SM_RAG_MIN_SCORE",
    "SM_RAG_MAX_CONTEXT_CHARS",
    "SM_AGENTS_MAX_STEPS",
    "SM_AGENTS_MAX_RETRIES",
];

fn source(value: &Value) -> &'static str {
    let key = value.as_str().unwrap_or_default();
    match key {
        "default" => "程序默认",
        "--data-dir" => "命令行 --data-dir",
        "explicit_path" => "启动时指定",
        "saved" => "本机设置",
        "SM_CONFIG" => "配置文件",
        "environment" => "环境配置",
        "api_key_env" => "指定的密钥变量",
        "provider_env" => "服务专用变量",
        "missing_binding" => "指定的密钥变量未设置",
        "locked" => "已保存的密钥不可用",
        "none" => "未设置",
        _ => VARIABLES
            .into_iter()
            .find(|&name| name == key)
            .unwrap_or("来源待核对"),
    }
}

fn omitted(item: &Value) -> Option<Row> {
    let name = VARIABLES.into_iter().find(|&key| item["name"] == key)?;
    let message = match item["reason"].as_str()? {
        "command_line" => "已采用命令行指定的目录",
        "same_limit" => "与当前限制相同",
        "would_relax_limit" => "保留更严格的限制",
        "route_changed" => "地址或协议已变更，请重新核对密钥",
        "local_proxy" => "本机代理仅使用专门绑定的密钥",
        "ollama" => "本机 Ollama 不使用通用密钥",
        "inactive_provider" => "当前未选择该服务",
        "saved_selection" => "已按本机设置切换服务",
        _ => "原因待核对",
    };
    Some((name, message))
}

pub fn report(config: &Value) -> Option<Report> {
    let fields = config.get("sources")?.as_object()?;
    if fields.is_empty() || config["ok"] != true {
        return None;
    }
    let label = |key: &str| source(fields.get(key).unwrap_or(&Value::Null));
    let current = match (
        fields.get("model")?.as_str()?,
        fields.get("provider")?.as_str()?,
    ) {
        ("none", "none") => "尚未选择模型服务。",
        ("none" | "unavailable", _) => "当前服务不可用，请检查模型设置。",
        ("SM_LLM_MODEL", _) => "当前模型由环境变量指定。",
        (_, "SM_LLM_PROVIDER" | "environment") => "当前服务由环境变量指定。",
        (_, "SM_CONFIG") => "当前服务由配置文件指定。",
        (_, "saved") => "当前服务来自本机设置。",
        _ => "当前服务的来源待核对。",
    };
    let mut groups = Vec::new();
    let ignored: Vec<Row> = config["ignored_env"]
        .as_array()
        .into_iter()
        .flatten()
        .take(32)
        .filter_map(omitted)
        .collect();
    let title = if ignored.is_empty() {
        "配置来源".to_owned()
    } else {
        let title = format!("配置来源 · {} 项未采用", ignored.len());
        groups.push(("未采用的环境设置", ignored));
        title
    };
    let mut model = vec![
        ("服务选择", label("provider")),
        ("模型名称", label("model")),
        ("接口类型", label("api_format")),
        ("服务地址", label("base_url")),
        ("密钥来源", label("api_key")),
    ];
    if let Some(storage) = config["credential_storage"].as_str() {
        model.push((
            "保存密钥",
            match storage {
                "windows_dpapi_user" => "Windows 当前用户加密",
                "model_key_file" => "独立密钥文件加密",
                "unavailable" => "加密存储不可用",
                _ => "保护方式待核对",
            },
        ));
    }
    let mut files = Vec::new();
    if fields.contains_key("data_dir") {
        files.push(("数据目录", label("data_dir")));
    }
    if config["config_file_loaded"] == true {
        files.push(("配置文件", "已读取 SM_CONFIG"));
    }
    if !files.is_empty() {
        groups.push(("本机文件", files));
    }
    groups.push(("模型服务", model));
    groups.push((
        "检索与任务限制",
        vec![
            ("检索条数", label("rag.top_k")),
            ("最低得分", label("rag.min_score")),
            ("摘录字符数", label("rag.max_context_chars")),
            ("最大步骤数", label("agents.max_steps")),
            ("恢复重试次数", label("agents.max_retries")),
        ],
    ));
    Some(Report {
        current,
        title,
        groups,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_fixed_labels_are_rendered_and_unsupported_payloads_have_no_disclosure() {
        for data in [
            json!(null),
            json!({"ok":true}),
            json!({"ok":false,"sources":{"model":"saved"}}),
        ] {
            assert!(report(&data).is_none());
        }
        let data = json!({"ok":true, "config_file_loaded":true, "credential_storage":"private-setting", "sources":{
            "provider":"saved", "model":"SM_LLM_MODEL", "base_url":"private-route",
            "api_key":"private-binding", "rag.top_k":"SM_RAG_TOP_K"},
            "env_override_keys":["private-setting"], "ignored_env":[
                {"name":"private-name","reason":"same_limit"},
                {"name":"SM_LLM_API_KEY","reason":"local_proxy"},
                {"name":"SM_RAG_MIN_SCORE","reason":"private-reason"}]});
        let card = report(&data).unwrap();
        assert_eq!(card.current, "当前模型由环境变量指定。");
        assert_eq!(card.title, "配置来源 · 2 项未采用");
        assert_eq!(
            card.groups[0].1[0],
            ("SM_LLM_API_KEY", "本机代理仅使用专门绑定的密钥")
        );
        let rows = format!("{:?}", card.groups);
        assert!(rows.contains("SM_RAG_TOP_K") && rows.contains("已读取 SM_CONFIG"));
        assert!(rows.contains("保护方式待核对"));
        assert!(!rows.contains("private-"));
    }

    #[test]
    fn an_unavailable_or_unselected_service_is_distinct_from_a_saved_selection() {
        for (model, provider, expected) in [
            ("none", "none", "尚未选择"),
            ("unavailable", "saved", "不可用"),
            ("saved", "saved", "本机设置"),
            ("SM_CONFIG", "SM_CONFIG", "配置文件"),
            ("saved", "SM_LLM_PROVIDER", "环境变量"),
        ] {
            let card =
                report(&json!({"ok":true,"sources":{"model":model,"provider":provider}})).unwrap();
            assert!(card.current.contains(expected));
            assert_eq!(card.title, "配置来源");
            assert_eq!(card.groups.len(), 2);
        }
    }
}
