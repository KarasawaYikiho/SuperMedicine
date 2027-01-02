//! Workspace catalog. Only compiled Rust entries have an execution action.
mod drafts;
mod editor;
mod native;
mod report;
#[path = "../../../shared/tool_state.rs"]
mod state;
use state::ToolState;
#[cfg(test)]
mod tests;

use crate::{
    api,
    dialog::Dialog,
    dom::{self, *},
    projects::{self, Project},
};
use serde_json::{Value, json};
use std::{cell::Cell, collections::BTreeMap};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{HtmlElement, HtmlInputElement};

thread_local! {
    static LIST: Cell<u64> = const {Cell::new(0)};
    static SCAN: Cell<u64> = const {Cell::new(0)};
    static SESSION: Cell<u64> = const {Cell::new(0)};
    static BUSY: Cell<bool> = const {Cell::new(false)};
}

fn close_scan() {
    SCAN.set(SCAN.get() + 1);
    panel("tool-scan-results", false);
    dom::reset("tool-scan-list");
    set("tool-filter", "");
    text("tool-matches", "");
}
pub fn reset() {
    flag(&el("tool-drafts"), "open", false);
    drafts::render();
    LIST.set(LIST.get() + 1);
    SESSION.set(SESSION.get() + 1);
    close_scan();
    BUSY.set(false);
    empty(&dom::reset("tool-tbody"), 5, "选择工作区以查看工具");
}
pub fn can_leave() -> bool {
    !BUSY.get() && drafts::is_empty()
}
pub fn retire(instance: &str) {
    drafts::retire(instance);
}
pub fn refresh() {
    LIST.set(LIST.get() + 1);
    let Some(project) = projects::current() else {
        reset();
        return;
    };
    let rev = LIST.get();
    task(async move {
        let native = project.request("GET", "tools/state", None).await;
        if !project.is_current() || rev != LIST.get() {
            return Ok(());
        }
        let imported = project.request("GET", "external-tools", None).await;
        if !project.is_current() || rev != LIST.get() {
            return Ok(());
        }
        let table = dom::reset("tool-tbody");
        for (response, builtin, caption) in
            [(native, true, "内置工具"), (imported, false, "外部工具")]
        {
            match response {
                Ok(value) => {
                    if value["workspace_id"] != project.id || !value["tools"].is_array() {
                        empty(&table, 5, &format!("{caption}清单已失效，请刷新。"));
                        continue;
                    }
                    for entry in value["tools"].as_array().into_iter().flatten() {
                        if (entry["language"] == "rust") != builtin {
                            continue;
                        }
                        render_row(&table, entry, &project.instance_id);
                    }
                }
                Err(e) => empty(
                    &table,
                    5,
                    &format!("{caption}暂时不可用。{}", api::reason(&e)),
                ),
            }
        }
        if table.child_element_count() == 0 {
            empty(&table, 5, "点击「添加工具」，选择本工作区需要的分析方法。");
        }
        Ok(())
    });
}

fn render_row(table: &HtmlElement, item: &Value, instance: &str) {
    let lang = field(item, "language");
    let id = field(item, "id");
    let Some(label) = language(lang) else {
        return;
    };
    let native = lang == "rust";
    let state = ToolState::read(item);
    let (name, version, status) = if native {
        (
            field(item, "name"),
            field(item, "version"),
            native::label(item),
        )
    } else {
        let status = match &state {
            Some(state) if state.enabled => "已启用 · 仅预检",
            Some(_) => "已停用",
            None => "状态未知",
        };
        (id, "见详情", status)
    };
    let tr = row(table, &[name, label, version, status, ""]);
    let actions = tr.last_element_child().expect("action cell");
    for (action, title) in [
        ("detail", if native { "详情与设置" } else { "查看" }),
        (
            "prepare",
            if native && item["preview_only"] == false {
                "检查并计算"
            } else {
                "预检参数"
            },
        ),
    ] {
        let node = button(&actions, action, title);
        attr(&node, "data-instance", instance);
        attr(&node, "data-language", lang);
        attr(&node, "data-id", id);
        if native {
            attr(&node, "data-revision", field(item, "revision"));
            if action == "prepare" && item["enabled"] != true {
                flag(&node, "disabled", true);
                attr(&node, "title", "在「详情与设置」中启用工具。");
                continue;
            }
        } else {
            let Some(state) = &state else {
                flag(&node, "disabled", true);
                attr(&node, "title", "请刷新工具清单。");
                continue;
            };
            attr(&node, "data-digest", &state.digest);
            attr(&node, "data-revision", &state.revision);
            attr(
                &node,
                "data-enabled",
                if state.enabled { "true" } else { "false" },
            );
            if action == "prepare" && !state.enabled {
                flag(&node, "disabled", true);
                attr(&node, "title", "工具已停用，请在服务端命令行启用后刷新。");
                continue;
            }
        }
        if action == "prepare" {
            node.set_class_name("btn btn-primary btn-sm");
        }
    }
}

fn language(key: &str) -> Option<&'static str> {
    match key {
        "rust" => Some("Rust"),
        "python" => Some("Python"),
        "r" => Some("R"),
        _ => None,
    }
}

async fn scan() -> Ui {
    let project = projects::active()?;
    close_scan();
    let stamp = SCAN.get();
    let data = api::get("/api/v1/tools/scan").await?;
    let enabled = project.request("GET", "tools/state", None).await?;
    if stamp != SCAN.get() || !project.is_current() {
        return Ok(());
    }
    if enabled["workspace_id"] != project.id {
        return Err("工作区已切换，请刷新工具清单。".into());
    }
    let selected: BTreeMap<_, _> = enabled["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|tool| (field(tool, "id"), tool))
        .collect();
    let list = dom::reset("tool-scan-list");
    for tool in data["rust"].as_array().into_iter().flatten() {
        let id = field(tool, "id");
        if id.is_empty() || tool["language"] != "rust" || tool["status"] != "ready" {
            continue;
        }
        let installed = selected.get(id);
        let item = child(&list, "div", "scan-item", "");
        let wrap = child(&item, "label", "", "");
        let selector = child(&wrap, "input", "", "").unchecked_into::<HtmlInputElement>();
        selector.set_type("checkbox");
        selector.set_value(&format!("rust/{id}"));
        selector.set_disabled(installed.is_some());
        child(&wrap, "strong", "", &format!("  {}　", field(tool, "name")));
        child(&wrap, "small", "text-dim", field(tool, "category"));
        if let Some(state) = installed {
            let label = if state["enabled"] == false {
                "已停用 · 请在详情中启用"
            } else {
                native::label(state)
            };
            child(&wrap, "span", "status-badge", label);
        }
        child(&item, "p", "field-help", field(tool, "description"));
        attr(&item, "data-key", id);
    }
    attr(&list, "data-instance", &project.instance_id);
    panel("tool-scan-results", true);
    filter();
    let _ = el("tool-filter").focus();
    Ok(())
}
fn filter() {
    let needle = value("tool-filter").trim().to_lowercase();
    let mut count = 0;
    for item in query("#tool-scan-list .scan-item") {
        let text = format!(
            "{} {}",
            data(&item, "key"),
            item.text_content().unwrap_or_default()
        );
        let show = text.to_lowercase().contains(&needle);
        flag(&item, "hidden", !show);
        count += usize::from(show);
    }
    let marked = query("#tool-scan-list input:checked").len();
    text(
        "tool-matches",
        &format!("找到 {count} 项，已选 {marked} 项"),
    );
}
async fn add() -> Ui {
    let project = projects::active()?;
    if data(&el("tool-scan-list"), "instance") != project.instance_id {
        return Err("请重新选择要添加的工具。".into());
    }
    let selections: Vec<_> = query("#tool-scan-list input:checked:not(:disabled)")
        .into_iter()
        .map(|entry| entry.unchecked_into::<HtmlInputElement>().value())
        .collect();
    if selections.is_empty() {
        return Err("请先勾选需要的工具。".into());
    }
    let token = SCAN.get();
    let result = project
        .request("POST", "tools", Some(&json!({"selections":selections})))
        .await?;
    if !project.is_current() {
        return Ok(());
    }
    if result["status"] != "imported" {
        return Err("未能启用工具，请刷新后重试。".into());
    }
    if token == SCAN.get() {
        close_scan();
    }
    notify(&format!(
        "本工作区新启用 {} 项工具。",
        result["added_count"]
    ));
    refresh();
    Ok(())
}

enum Installation {
    Builtin(String),
    External(ToolState),
}

struct Tool {
    project: Project,
    epoch: u64,
    route: String,
    id: String,
    lang: String,
    installation: Installation,
}
impl Tool {
    fn current(&self) -> bool {
        self.epoch == SESSION.get() && self.project.is_current()
    }
    fn native(&self) -> bool {
        matches!(self.installation, Installation::Builtin(_))
    }
    fn external(&self) -> Option<&ToolState> {
        match &self.installation {
            Installation::Builtin(_) => None,
            Installation::External(state) => Some(state),
        }
    }
    fn revision(&self) -> &str {
        match &self.installation {
            Installation::Builtin(revision) => revision,
            Installation::External(state) => &state.revision,
        }
    }
    async fn changed(&self) {
        if !self.current() {
            return;
        }
        refresh();
        let dialog = Dialog::new("工具状态已更改");
        dialog.line("请重新核对", "先前的预检已失效，请按当前工具设置重新预检。");
        drafts::show_saved(self, &dialog);
        dialog.show("", false).await;
    }
    async fn latest(&self) -> Result<Option<Value>, JsValue> {
        let route = if self.native() {
            format!("{}/state", self.route)
        } else {
            self.route.clone()
        };
        let source = self.project.request("GET", &route, None).await;
        if !self.current() {
            return Ok(None);
        }
        let source = match source {
            Ok(source) => source,
            Err(error) => {
                refresh();
                let dialog = Dialog::new("暂时无法核对工具");
                dialog.line("预检未确认", &api::reason(&error));
                drafts::show_saved(self, &dialog);
                dialog.show("", false).await;
                return Ok(None);
            }
        };
        let meta = if self.native() {
            &source
        } else {
            &source["manifest"]
        };
        let wrong_tool = meta["id"] != self.id || meta["language"] != self.lang;
        if self.native() {
            if wrong_tool
                || source["workspace_id"] != self.project.id
                || source["revision"] != self.revision()
                || source["enabled"] != true
            {
                self.changed().await;
                return Ok(None);
            }
        } else if wrong_tool
            || source["workspace_id"] != self.project.id
            || ToolState::read(&source).as_ref() != self.external()
        {
            self.changed().await;
            return Ok(None);
        }
        Ok(Some(source))
    }
    async fn open(&self, edit: bool) -> Ui {
        if self.native() && !edit {
            return native::settings(self).await;
        }
        let Some(source) = self.latest().await? else {
            return Ok(());
        };
        let meta = if self.native() {
            &source
        } else {
            &source["manifest"]
        };
        if edit {
            if self.external().is_some_and(|s| !s.enabled) {
                return Err("工具已停用，请在服务端命令行启用后刷新。".into());
            }
            return editor::prepare(self, meta).await;
        }
        let dialog = Dialog::new(field(meta, "name"));
        dialog.line("用途", field(meta, "description"));
        dialog.line("工具编号", &self.id);
        dialog.line("运行环境", language(&self.lang).unwrap_or_default());
        dialog.line("版本", field(meta, "version"));
        if let Some(state) = self.external() {
            dialog.line("工具状态", state.label());
            dialog.line("修订号", &state.revision);
            dialog.line(
                "管理方式",
                "在服务端命令行启用、停用或替换工具。更改后请刷新工具清单。",
            );
            dialog.line("入口文件", field(meta, "entrypoint"));
            dialog.line("已声明的依赖", &strings(meta, "dependencies"));
            dialog.line("参数", &editor::options(meta));
            dialog.line("导入内容摘要（SHA-256）", field(&source, "digest"));
            dialog.line("执行授权", field(&source, "warning"));
        }
        dialog.show("", false).await;
        Ok(())
    }
}
async fn help() -> Ui {
    let dialog = Dialog::new("使用分析工具");
    dialog.line("启用","选择工作区，点击「添加工具」，按名称或分析目的搜索并勾选。内置工具随应用提供，无需安装软件包。");
    dialog.line(
        "工具设置",
        "在「详情与设置」中选择启用、仅预检或停用。展开「最近变更」可查看当前工作区的设置记录。",
    );
    dialog.line(
        "填写参数",
        "选择「检查并计算」或「预检参数」，将 JSON 示例中的数值替换为自己的数据。",
    );
    dialog.line(
        "工具草稿",
        "退出编辑器时，修改过的输入会留在当前窗口。回到原工作区可继续编辑，或在「工具草稿」中查看和移除。",
    );
    dialog.line("复核与导出","参数检查通过后，核对工作区、方法和输入，再确认计算。质量检查通过的结果可下载 JSON。部分方法另提供数据表或图表。请人工复核方法假设与结果。");
    dialog.line(
        "使用电子表格",
        "如需直接粘贴表格并选列，请打开页面上方的「统计分析」。",
    );
    dialog.line("外部工具","可查看 Python 和 R 工具的清单与状态，预检已启用工具的参数。在服务端命令行更改或运行脚本，更改后刷新清单并重新预检。");
    dialog.show("", false).await;
    Ok(())
}

pub fn mount() -> Result<(), JsValue> {
    drafts::mount()?;
    if crate::access::required() {
        text(
            "tools-execution-help",
            "预检和计算会将参数发送到服务器。请确认数据可以上传。",
        );
    }
    let toolbar = el("btn-add-tool").parent_element().ok_or("缺少工具栏。")?;
    let guide = button(&toolbar, "tools-help", "使用说明");
    guide.set_id("tools-help");
    click("tools-help", || task(help()))?;
    let list = el("tool-scan-list");
    let section = el("tool-scan-results");
    if let Some(title) = section.query_selector("h3")? {
        title.set_text_content(Some("选择内置工具"));
    }
    let search = create("div", "library-filter", "");
    let field = child(&search, "input", "", "");
    field.set_id("tool-filter");
    attr(&field, "type", "search");
    attr(&field, "placeholder", "搜索名称、分类或用途");
    attr(&field, "aria-label", "搜索内置工具");
    let count = child(&search, "span", "text-muted", "");
    count.set_id("tool-matches");
    attr(&count, "role", "status");
    section.insert_before(&search, Some(&list))?;
    class(&list, "search-results", true);
    click("btn-refresh-tools", refresh)?;
    // Returning from a local CLI or another window may invalidate the list.
    // Do not replace an open editor or rebind its selected revision.
    listen(&window(), "focus", |_| {
        if crate::nav::page() == "tools" && projects::current().is_some() {
            refresh();
        }
    })?;
    action("btn-add-tool", scan)?;
    click("btn-cancel-scan", close_scan)?;
    action("btn-add-scanned-tools", add)?;
    on("tool-filter", "input", |_| filter())?;
    on("tool-scan-list", "change", |_| filter())?;
    on("tool-tbody", "click", |ev| {
        let Some(node) = target(&ev, "button[data-instance]") else {
            return;
        };
        let Some(project) = projects::current() else {
            return;
        };
        let lang = data(&node, "language");
        let id = data(&node, "id");
        if project.instance_id != data(&node, "instance")
            || language(&lang).is_none()
            || BUSY.get()
            || node.has_attribute("disabled")
        {
            return;
        }
        let prefix = if lang == "rust" {
            "tools"
        } else {
            "external-tools"
        };
        let route = format!("{prefix}/{lang}/{}", encode(&id));
        let edit = data(&node, "action") == "prepare";
        let installation = if lang == "rust" {
            let revision = data(&node, "revision");
            if !native::revision_valid(&revision) {
                refresh();
                return;
            }
            Installation::Builtin(revision)
        } else {
            let Some(state) = data(&node, "enabled")
                .parse::<bool>()
                .ok()
                .and_then(|enabled| {
                    ToolState::new(&data(&node, "digest"), &data(&node, "revision"), enabled)
                })
            else {
                refresh();
                return;
            };
            if edit && !state.enabled {
                return;
            }
            Installation::External(state)
        };
        let tool = Tool {
            project,
            epoch: SESSION.get(),
            route,
            id,
            lang,
            installation,
        };
        BUSY.set(true);
        flag(&node, "disabled", true);
        task(async move {
            let result = tool.open(edit).await;
            flag(&node, "disabled", false);
            if tool.current() {
                BUSY.set(false);
                result
            } else {
                Ok(())
            }
        });
    })?;
    Ok(())
}
