//! Read a model list only on request. Changing the target or typing a new
//! model retires the read, including any response already queued by fetch.
use super::{DIRTY, EDITING, PROVIDERS, Provider, cached, endpoint, revision};
use crate::{api, dom::*};
use endpoint::ollama::{DEFAULT_ORIGIN as PRESET, MAX_MODELS, OllamaModel, local_name};
use serde::Deserialize;
use std::cell::RefCell;
use web_sys::AbortController;

const BUTTON: &str = "btn-llm-installed";
const LIST: &str = "llm-installed-list";
const STATUS: &str = "llm-installed-status";
const INVALID: &str = "模型列表不可用，请重新读取。";

#[derive(Clone, PartialEq, Debug)]
enum Target {
    Preset,
    Saved { name: String, revision: String },
}

impl Target {
    fn resolve(
        url: &str,
        format: &str,
        name: &str,
        original: Option<&Provider>,
        latest: Option<&Provider>,
    ) -> Option<Self> {
        if format != "ollama" {
            return None;
        }
        let destination = endpoint::parse(url, format).ok()?;
        match (original, latest) {
            (None, None) if destination.base == PRESET => Some(Self::Preset),
            (Some(p), Some(last))
                if p.provider == name
                    && last.provider == name
                    && !p.read_only
                    && !last.read_only
                    && !p.has_api_key
                    && !p.key_locked
                    && !p.invalid_config
                    && p.revision == last.revision
                    && p.destination().ok()? == destination =>
            {
                Some(Self::Saved {
                    name: name.to_owned(),
                    revision: p.revision.clone(),
                })
            }
            _ => None,
        }
    }

    fn path(&self) -> String {
        match self {
            Self::Preset => "/api/v1/llm/ollama/models".into(),
            Self::Saved { name, revision } => {
                format!(
                    "{PROVIDERS}/{}/models?expected_revision={revision}",
                    encode(name)
                )
            }
        }
    }

    fn models(&self, response: serde_json::Value) -> Result<Vec<OllamaModel>, &'static str> {
        #[derive(Deserialize)]
        struct Response {
            models: Vec<OllamaModel>,
            revision: Option<String>,
        }
        let reply: Response = serde_json::from_value(response).map_err(|_| INVALID)?;
        let expected = match self {
            Self::Preset => None,
            Self::Saved { revision, .. } => Some(revision),
        };
        if reply.revision.as_ref() != expected
            || reply.models.len() > MAX_MODELS
            || reply.models.iter().any(|item| !local_name(&item.name))
        {
            return Err(INVALID);
        }
        Ok(reply.models)
    }
}

thread_local! {
    static CURRENT: RefCell<Option<Target>> = const { RefCell::new(None) };
    static ACTIVE: RefCell<Option<AbortController>> = const { RefCell::new(None) };
}

fn target() -> Option<Target> {
    let name = value("llm-provider-name").trim().to_lowercase();
    EDITING.with_borrow(|p| {
        Target::resolve(
            &value("llm-base-url"),
            &value("llm-api-format"),
            &name,
            p.as_ref(),
            cached(&name).as_ref(),
        )
    })
}

pub(super) fn reset_lookup() {
    if let Some(job) = ACTIVE.take() {
        job.abort();
    }
    disable(BUTTON, false);
    text(BUTTON, "选择已安装模型");
    text(STATUS, "");
    reset(LIST).set_hidden(true);
}

pub(super) fn sync() {
    let next = target();
    hide("llm-installed", next.is_none());
    if CURRENT.with_borrow(|old| old != &next) {
        reset_lookup();
        CURRENT.set(next);
    }
}

async fn lookup() -> Ui {
    let Some(source) = target() else {
        return Ok(());
    };
    reset_lookup();
    let job = AbortController::new()?;
    let signal = job.signal();
    ACTIVE.set(Some(job));
    disable(BUTTON, true);
    text(STATUS, "正在读取…");
    let reply = api::controlled("GET", &source.path(), None, Some(&signal)).await;
    if signal.aborted() {
        return Ok(());
    }
    ACTIVE.take();
    disable(BUTTON, false);
    text(STATUS, "");
    if target().as_ref() != Some(&source) {
        return Ok(());
    }
    let models = source.models(reply?)?;
    if models.is_empty() {
        text(STATUS, "没有可用的本机模型。");
        return Ok(());
    }
    let list = reset(LIST);
    let hint = child(
        &list,
        "option",
        "",
        &format!("选择模型（{}）", models.len()),
    );
    attr(&hint, "value", "");
    attr(&hint, "disabled", "");
    for item in models {
        let opt = child(&list, "option", "", &item.label());
        attr(&opt, "value", &item.name);
    }
    set(LIST, "");
    list.set_hidden(false);
    text(BUTTON, "刷新模型列表");
    // An explicit move to another field during a slow lookup wins.
    if document()
        .active_element()
        .is_none_or(|e| e.id() == BUTTON || e.tag_name() == "BODY")
    {
        list.focus()?;
    }
    Ok(())
}

pub(super) fn mount() -> Ui {
    click(BUTTON, || task(lookup()))?;
    on(LIST, "change", |_| {
        let choice = value(LIST);
        if !local_name(&choice)
            || el(LIST).hidden()
            || !CURRENT.with_borrow(|old| old.is_some() && *old == target())
        {
            return;
        }
        revision();
        DIRTY.set(true);
        set("llm-model", &choice);
        reset_lookup();
        let _ = el("llm-model").focus();
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn setup_is_preset_only_and_an_edit_is_bound_to_its_saved_target() {
        let mut p = super::super::tests::prior();
        p.has_api_key = false;
        p.api_format = "ollama".into();
        p.base_url = format!("{PRESET}/proxy");
        let resolve = |url: &str, old, latest| Target::resolve(url, "ollama", "local", old, latest);
        assert_eq!(
            resolve("http://localhost:11434/api/chat", None, None),
            Some(Target::Preset)
        );
        assert_eq!(resolve(&p.base_url, None, None), None);
        assert_eq!(resolve(PRESET, None, Some(&p)), None);
        assert_eq!(resolve(PRESET, Some(&p), Some(&p)), None);
        assert!(resolve(&p.base_url, Some(&p), Some(&p)).is_some());
        let mut other = p.clone();
        other.revision = "f".repeat(64);
        assert_eq!(resolve(&p.base_url, Some(&p), Some(&other)), None);
        assert_eq!(resolve(&p.base_url, Some(&p), None), None);
        let mut imported = p.clone();
        imported.read_only = true;
        assert_eq!(resolve(&p.base_url, Some(&imported), Some(&imported)), None);
        assert_eq!(Target::resolve(PRESET, "openai", "local", None, None), None);
    }

    #[test]
    fn lists_require_the_expected_revision_and_public_local_names() {
        let source = Target::Saved {
            name: "local".into(),
            revision: "fresh".into(),
        };
        let data = json!({"revision":"fresh","models":[{"name":"local:small","size":1610612736},{"name":"plain"}]});
        let entries = source.models(data.clone()).unwrap();
        assert_eq!(entries[0].label(), "local:small · 1.5 GiB");
        assert_eq!(entries[1].label(), "plain");
        assert!(Target::Preset.models(data).is_err());
        assert!(
            source
                .models(json!({"revision":"stale","models":[]}))
                .is_err()
        );
        assert!(source.models(json!({"models":[]})).is_err());
        for name in ["", "hidden\u{202e}item", "x:8b-cloud", "password=private"] {
            assert!(
                source
                    .models(json!({"revision":"fresh","models":[{"name":name}]}))
                    .is_err()
            );
        }
    }
}
