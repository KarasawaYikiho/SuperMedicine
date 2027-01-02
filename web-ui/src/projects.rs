//! The instance token, rather than the user-editable workspace id, owns local drafts.
use crate::{api, dom::*, nav};
use serde::Deserialize;
use serde_json::json;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
};
use wasm_bindgen::JsValue;
use web_sys::File;

#[derive(Clone, Deserialize)]
pub struct Project {
    pub id: String,
    pub instance_id: String,
    pub display_name: String,
    pub paper_count: u64,
}

const SELECTORS: [&str; 8] = [
    "global-ws-select",
    "chat-ws-select",
    "paper-ws-select",
    "exp-ws-select",
    "tool-ws-select",
    "dialog-ws-select",
    "record-ws-select",
    "se-ws-select",
];
#[derive(Default)]
struct Draft {
    paper_title: String,
    file: Option<File>,
    import_open: bool,
    search_open: bool,
    online_query: String,
    online_source: String,
    local_query: String,
    note: crate::notes::Draft,
    template: crate::artifacts::Draft,
}

#[derive(Default)]
struct Projects {
    all: Vec<Project>,
    selected: Option<String>,
    drafts: HashMap<String, Draft>,
}

thread_local! {
    static PROJECTS: RefCell<Projects> = RefCell::default();
    static REVISION: Cell<u64> = const {Cell::new(0)};
    static STATUS_REVISION: Cell<u64> = const {Cell::new(0)};
}
pub fn current() -> Option<Project> {
    PROJECTS.with_borrow(|state| {
        state
            .all
            .iter()
            .find(|p| Some(&p.instance_id) == state.selected.as_ref())
            .cloned()
    })
}
pub fn workspace() -> Option<(String, String)> {
    current().map(|p| (p.id, p.instance_id))
}
pub fn require() -> Result<(String, String), JsValue> {
    workspace().ok_or_else(|| "请先选择工作区。".into())
}
pub fn count() -> usize {
    PROJECTS.with_borrow(|state| state.all.len())
}

impl Project {
    pub fn is_current(&self) -> bool {
        PROJECTS.with_borrow(|state| state.selected.as_ref() == Some(&self.instance_id))
    }
    pub fn path(&self, route: &str) -> String {
        format!("/api/v1/workspaces/{}/{}", self.id, route)
    }
    pub async fn request(
        &self,
        method: &str,
        route: &str,
        body: Option<&serde_json::Value>,
    ) -> api::Reply {
        api::for_instance(method, &self.path(route), body, &self.instance_id).await
    }

    /// A read failure after a confirmed write should never prompt another
    /// submission. Suppress notices in a new workspace or login session.
    pub(super) async fn after_write(
        &self,
        committed: &str,
        notice: Option<&str>,
        refresh: impl Future<Output = Ui>,
    ) -> Ui {
        let revision = crate::access::revision();
        let result = refresh.await;
        if !self.is_current() || revision != crate::access::revision() {
            return Ok(());
        }
        if result.is_err() {
            return Err(format!("{committed}，列表未更新，请刷新列表。").into());
        }
        notify(&format!("{}。", notice.unwrap_or(committed)));
        Ok(())
    }
}
pub fn active() -> Result<Project, JsValue> {
    current().ok_or_else(|| "请先选择工作区。".into())
}

fn capture() -> Draft {
    Draft {
        paper_title: value("paper-title"),
        file: input("paper-file").files().and_then(|f| f.get(0)),
        import_open: !el("paper-form").class_list().contains("hidden"),
        search_open: !el("paper-search-form").class_list().contains("hidden"),
        online_query: value("paper-search-query"),
        online_source: value("paper-search-source"),
        local_query: value("evidence-query"),
        note: crate::notes::capture(),
        template: crate::artifacts::Draft::capture(),
    }
}
pub fn has_drafts() -> bool {
    let dirty = |d: &Draft| {
        d.note.changed()
            || d.file.is_some()
            || !d.paper_title.trim().is_empty()
            || d.template.pending()
    };
    ["ws-id", "ws-name"]
        .iter()
        .any(|id| !value(id).trim().is_empty())
        || dirty(&capture())
        || PROJECTS.with_borrow(|state| state.drafts.values().any(dirty))
}

/// A late write can update its parked editor, never a replacement workspace.
pub(super) fn update_parked_note(instance: &str, apply: impl FnOnce(&mut crate::notes::Draft)) {
    PROJECTS.with_borrow_mut(|state| {
        if let Some(draft) = state.drafts.get_mut(instance) {
            apply(&mut draft.note);
        }
    });
}

/// A completed background import must not discard a file or title selected
/// after the upload began, even when the editor is currently parked.
pub(super) fn uploaded(instance: &str, file: &File, title: &str) {
    PROJECTS.with_borrow_mut(|state| {
        if let Some(draft) = state.drafts.get_mut(instance)
            && draft.file.as_ref() == Some(file)
            && draft.paper_title == title
        {
            draft.paper_title.clear();
            draft.file = None;
            draft.import_open = false;
        }
    });
}

pub(super) fn template_saved(instance: &str, submitted: &crate::artifacts::Draft) {
    PROJECTS.with_borrow_mut(|state| {
        if let Some(draft) = state.drafts.get_mut(instance) {
            draft.template.acknowledge(submitted);
        }
    });
}

fn restore(draft: Draft) {
    set("paper-title", &draft.paper_title);
    set("paper-search-query", &draft.online_query);
    set(
        "paper-search-source",
        if draft.online_source.is_empty() {
            "pubmed"
        } else {
            &draft.online_source
        },
    );
    set("paper-file", "");
    if let Some(file) = draft.file
        && let Ok(transfer) = web_sys::DataTransfer::new()
        && transfer.items().add_with_file(&file).is_ok()
    {
        input("paper-file").set_files(transfer.files().as_ref());
    }
    for id in [
        "evidence-results",
        "paper-search-results",
        "paper-import-status",
    ] {
        reset(id);
    }
    set("evidence-query", &draft.local_query);
    set("paper-filter", "");
    crate::notes::restore(draft.note);
    draft.template.restore();
    panel("paper-form", draft.import_open);
    panel("paper-search-form", draft.search_open);
}
pub fn select(id: &str) {
    let selected = PROJECTS.with_borrow(|state| state.all.iter().find(|p| p.id == id).cloned());
    let new_key = selected.as_ref().map(|p| p.instance_id.clone());
    let old_key = PROJECTS.with_borrow(|state| state.selected.clone());
    if new_key != old_key {
        let draft = capture();
        let next = PROJECTS.with_borrow_mut(|state| {
            if let Some(old) = old_key
                && state.all.iter().any(|p| p.instance_id == old)
            {
                state.drafts.insert(old, draft);
            }
            state.selected = new_key.clone();
            new_key
                .and_then(|key| state.drafts.remove(&key))
                .unwrap_or_default()
        });
        restore(next);
        crate::workspace_changed();
    }
    for selector in SELECTORS {
        set(
            selector,
            selected.as_ref().map(|p| p.id.as_str()).unwrap_or(""),
        );
    }
    disable("evidence-query", selected.is_none());
    for button in query("#evidence-form button") {
        flag(&button, "disabled", selected.is_none());
    }
    render();
}
pub async fn refresh() -> Ui {
    reload(None).await
}
async fn reload(wanted: Option<String>) -> Ui {
    let token = REVISION.with(|r| r.replace(r.get() + 1) + 1);
    let data = api::get("/api/v1/workspaces").await?;
    if token != REVISION.get() {
        return Ok(());
    }
    let projects: Vec<Project> =
        serde_json::from_value(data).map_err(|_| "无法读取工作区列表。")?;
    let (retired, id) = PROJECTS.with_borrow_mut(|state| {
        let retired: Vec<_> = state
            .all
            .iter()
            .filter(|p| !projects.iter().any(|n| n.instance_id == p.instance_id))
            .map(|p| p.instance_id.clone())
            .collect();
        for key in &retired {
            state.drafts.remove(key);
        }
        let active = projects
            .iter()
            .find(|p| Some(&p.instance_id) == state.selected.as_ref())
            .map(|p| p.id.clone());
        state.all = projects;
        (retired, wanted.or(active).unwrap_or_default())
    });
    for key in retired {
        crate::retire(&key);
    }
    PROJECTS.with_borrow(|state| {
        for selector in SELECTORS {
            let list = reset(selector);
            attr(&child(&list, "option", "", "选择工作区"), "value", "");
            for project in &state.all {
                let mut label = project.display_name.clone();
                if label != project.id {
                    label.push_str(" · ");
                    label.push_str(&project.id);
                }
                attr(&child(&list, "option", "", &label), "value", &project.id);
            }
        }
    });
    select(&id);
    Ok(())
}

fn render() {
    let active = current();
    let empty = active.as_ref().is_some_and(|p| p.paper_count == 0);
    text("project-count", &count().to_string());
    text(
        "hero-kicker",
        if active.is_some() {
            "当前工作区"
        } else {
            "研究总览"
        },
    );
    text(
        "hero-title",
        active
            .as_ref()
            .map(|p| p.display_name.as_str())
            .unwrap_or(if count() > 0 {
                "选择工作区"
            } else {
                "工作区"
            }),
    );
    text(
        "hero-label",
        if active.is_none() {
            "新建工作区"
        } else if empty {
            "导入论文"
        } else {
            "发起问答"
        },
    );
    text(
        "hero-detail",
        &match &active {
            Some(p) if p.id != p.display_name => format!("{} · {} 篇文献", p.id, p.paper_count),
            Some(p) => format!("{} 篇文献", p.paper_count),
            None if count() > 0 => "从下方列表打开已有工作区，或新建工作区。".to_owned(),
            None => "创建工作区后即可导入文献。".to_owned(),
        },
    );
    if let Some(icon) = document().get_element_by_id("hero-icon") {
        attr(
            &icon,
            "d",
            if active.is_some() && !empty {
                "M6 18H4V4h16v14h-8l-6 4zM8 9h8m-8 4h5"
            } else {
                "M12 4v16M4 12h16"
            },
        );
    }
    hide("hero-library", active.is_none() || empty);
    text(
        "welcome-detail",
        if active.is_none() {
            "选择工作区后，可根据已索引的文献提问。"
        } else if empty {
            "当前工作区暂无文献，请先导入论文。"
        } else {
            "提问后可展开检索来源，核对文献原文。"
        },
    );
    text(
        "welcome-label",
        if active.is_none() {
            "选择工作区"
        } else if empty {
            "导入论文"
        } else {
            "查看论文库"
        },
    );
    let dashboard = reset("project-list");
    let table = reset("workspace-tbody");
    if count() == 0 {
        child(&dashboard, "p", "empty-state", "暂无工作区");
        crate::dom::empty(&table, 4, "暂无工作区");
    }
    PROJECTS.with_borrow(|state| {
        for p in &state.all {
            let selected = Some(&p.instance_id) == state.selected.as_ref();
            let item = button(&dashboard, "open-project", "");
            item.set_class_name("project-row");
            attr(&item, "data-id", &p.id);
            child(
                &item,
                "span",
                "monogram",
                &p.display_name.chars().next().unwrap_or('研').to_string(),
            );
            let title = child(&item, "span", "", "");
            child(&title, "strong", "", &p.display_name);
            child(&title, "small", "", &p.id);
            child(
                &item,
                "span",
                "",
                &format!(
                    "{} 篇　{}",
                    p.paper_count,
                    if selected { "当前" } else { "打开" }
                ),
            );
            let tr = row(
                &table,
                &[
                    &p.id,
                    &p.display_name,
                    if selected { "当前" } else { "就绪" },
                    "",
                ],
            );
            let actions = tr.last_element_child().expect("action column");
            for (key, label) in [("open-project", "打开"), ("delete-project", "删除")] {
                let btn = button(&actions, key, label);
                attr(&btn, "data-id", &p.id);
                if key == "delete-project" {
                    btn.set_class_name("btn btn-sm btn-danger");
                }
            }
        }
    });
}

async fn create_project() -> Ui {
    let id = value("ws-id").trim().to_owned();
    let name = value("ws-name").trim().to_owned();
    if id.is_empty() {
        return Err("请填写工作区 ID。".into());
    }
    api::request(
        "POST",
        "/api/v1/workspaces",
        Some(&json!({"id":id,"name":(!name.is_empty()).then_some(&name)})),
    )
    .await?;
    if value("ws-id").trim() == id && value("ws-name").trim() == name {
        set("ws-id", "");
        set("ws-name", "");
        panel("workspace-form", false);
    }
    reload(Some(id)).await?;
    notify("已创建工作区。");
    nav::go("papers", "import");
    Ok(())
}

async fn delete_project(id: String) -> Ui {
    let Some(project) = PROJECTS.with_borrow(|s| s.all.iter().find(|p| p.id == id).cloned()) else {
        return Ok(());
    };
    if !crate::confirm(
        "删除工作区",
        &format!(
            "将删除「{}」({id}) 中的 {} 篇文献、笔记、实验记录和项目数据。此操作无法撤销。",
            project.display_name, project.paper_count
        ),
    )
    .await
    {
        return Ok(());
    }
    api::request_scoped(
        "DELETE",
        &format!("/api/v1/workspaces/{id}"),
        Some(&json!({"confirm":id})),
        &project.instance_id,
    )
    .await?;
    refresh().await?;
    notify("工作区已删除。");
    Ok(())
}
pub async fn status() -> Ui {
    let token = STATUS_REVISION.with(|r| r.replace(r.get() + 1) + 1);
    let res = api::get("/api/v1/status").await;
    if token != STATUS_REVISION.get() {
        return Ok(());
    }
    class(&el("status-indicator"), "disconnected", res.is_err());
    class(&el("status-indicator"), "connected", res.is_ok());
    text(
        "status-text",
        if res.is_err() {
            "未连接"
        } else {
            "已连接"
        },
    );
    let data = match res {
        Ok(v) => v,
        Err(e) => {
            text("project-status", "暂时无法连接服务。");
            return Err(e);
        }
    };
    let root = reset("project-status");
    let model = field(&data["model"], "model");
    for (label, detail) in [
        ("版本", format!("Rust · {}", field(&data, "version"))),
        (
            "模型",
            if model.is_empty() { "未配置" } else { model }.to_owned(),
        ),
        ("工作区", data["workspace_count"].to_string()),
        ("文献总数", data["paper_count"].to_string()),
    ] {
        let r = child(&root, "div", "status-row", "");
        child(&r, "span", "", label);
        child(&r, "strong", "", &detail);
    }
    if !crate::access::required() {
        crate::system::credential_storage(field(&data, "credential_storage"));
    }
    Ok(())
}
pub fn mount() -> Ui {
    for selector in SELECTORS {
        on(selector, "change", move |_| {
            select(&value(selector));
            nav::close_drawer();
        })?;
    }
    action("btn-refresh-workspaces", refresh)?;
    click("btn-add-workspace", || nav::go("workspaces", "create"))?;
    click("btn-cancel-workspace", || panel("workspace-form", false))?;
    action("btn-save-workspace", create_project)?;
    click("web-auth-save", || {
        task(status());
        task(refresh());
    })?;
    click("hero-action", || match current() {
        None => nav::go("workspaces", "create"),
        Some(p) if p.paper_count == 0 => nav::go("papers", "import"),
        _ => nav::go("chat", ""),
    })?;
    click("welcome-action", || match current() {
        None => nav::go("workspaces", if count() == 0 { "create" } else { "" }),
        Some(p) => nav::go("papers", if p.paper_count == 0 { "import" } else { "" }),
    })?;
    listen(&document(), "click", |ev| {
        let Some(btn) = target(&ev, "[data-action]") else {
            return;
        };
        let id = data(&btn, "id");
        match data(&btn, "action").as_str() {
            "open-project" => {
                select(&id);
                nav::go("papers", "");
            }
            "delete-project" => task(delete_project(id)),
            _ => {}
        }
    })?;
    task(refresh());
    task(status());
    Ok(())
}
