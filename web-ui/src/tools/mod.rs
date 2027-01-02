//! Workspace catalog. Only compiled Rust entries have an execution action.
mod editor;
mod report;
#[cfg(test)]
mod tests;

use crate::{
    api,
    dialog::Dialog,
    dom::{self, *},
    projects::{self, Project},
};
use serde_json::{Value, json};
use std::{cell::Cell, collections::BTreeSet};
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
    LIST.set(LIST.get() + 1);
    SESSION.set(SESSION.get() + 1);
    close_scan();
    BUSY.set(false);
    empty(&dom::reset("tool-tbody"), 5, "选择工作区以查看工具");
}
pub fn can_leave() -> bool {
    !BUSY.get()
}
pub fn refresh() {
    LIST.set(LIST.get() + 1);
    let Some(project) = projects::current() else {
        reset();
        return;
    };
    let rev = LIST.get();
    task(async move {
        let native = project.request("GET", "tools", None).await;
        if !project.is_current() || rev != LIST.get() {
            return Ok(());
        }
        let imported = project.request("GET", "external-tools", None).await;
        if !project.is_current() || rev != LIST.get() {
            return Ok(());
        }
        let table = dom::reset("tool-tbody");
        for (response, key, caption) in [
            (native, "rust", "内置工具"),
            (imported, "tools", "外部工具"),
        ] {
            match response {
                Ok(value) => {
                    for entry in value[key].as_array().into_iter().flatten() {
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
    let (name, version, status) = if native {
        (field(item, "name"), field(item, "version"), "已启用")
    } else {
        (id, "见详情", "仅预检")
    };
    let tr = row(table, &[name, label, version, status, ""]);
    let actions = tr.last_element_child().expect("action cell");
    for (action, title) in [
        ("detail", "查看"),
        (
            "prepare",
            if native {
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
    let enabled = project.request("GET", "tools", None).await?;
    if stamp != SCAN.get() || !project.is_current() {
        return Ok(());
    }
    let selected: BTreeSet<_> = enabled["rust"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|tool| field(tool, "id"))
        .collect();
    let list = dom::reset("tool-scan-list");
    for tool in data["rust"].as_array().into_iter().flatten() {
        let id = field(tool, "id");
        if id.is_empty() || tool["language"] != "rust" || tool["status"] != "ready" {
            continue;
        }
        let active = selected.contains(id);
        let item = child(&list, "div", "scan-item", "");
        let wrap = child(&item, "label", "", "");
        let selector = child(&wrap, "input", "", "").unchecked_into::<HtmlInputElement>();
        selector.set_type("checkbox");
        selector.set_value(&format!("rust/{id}"));
        selector.set_disabled(active);
        child(&wrap, "strong", "", &format!("  {}　", field(tool, "name")));
        child(&wrap, "small", "text-dim", field(tool, "category"));
        if active {
            child(&wrap, "span", "status-badge success", "已启用");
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

struct Tool {
    project: Project,
    epoch: u64,
    route: String,
    id: String,
    lang: String,
}
impl Tool {
    fn current(&self) -> bool {
        self.epoch == SESSION.get() && self.project.is_current()
    }
    fn native(&self) -> bool {
        self.lang == "rust"
    }
    async fn open(&self, edit: bool) -> Ui {
        let source = self.project.request("GET", &self.route, None).await?;
        if !self.current() {
            return Ok(());
        }
        let meta = if self.native() {
            &source
        } else {
            &source["manifest"]
        };
        if meta["id"] != self.id || meta["language"] != self.lang {
            return Err("工具信息已更改，请刷新后重新选择。".into());
        }
        if edit {
            return editor::prepare(self, meta).await;
        }
        let dialog = Dialog::new(field(meta, "name"));
        dialog.line("用途", field(meta, "description"));
        dialog.line("工具编号", &self.id);
        dialog.line("运行环境", language(&self.lang).unwrap_or_default());
        dialog.line("版本", field(meta, "version"));
        if self.native() {
            dialog.line("分类", field(meta, "category"));
            dialog.line("操作方法", editor::guide(&self.id));
            dialog.line("示例参数", &editor::pretty(&meta["example"]));
        } else {
            dialog.line("入口文件", field(meta, "entrypoint"));
            dialog.line("已声明的依赖", &strings(meta, "dependencies"));
            dialog.line("参数", &editor::options(meta));
            dialog.line("导入内容摘要（SHA-256）", field(&source, "digest"));
            dialog.line("本机授权", field(&source, "warning"));
        }
        dialog.show("", false).await;
        Ok(())
    }
}
async fn help() -> Ui {
    let dialog = Dialog::new("使用分析工具");
    dialog.line("启用","选择工作区，点击「添加工具」，按名称或分析目的搜索并勾选。内置工具随应用提供，无需安装软件包。");
    dialog.line("填写参数","用「查看」核对适用场景。选择「检查并计算」后，将 JSON 示例中的数值替换为自己的数据。可先用示例熟悉操作。");
    dialog.line("复核与导出","参数检查通过后，核对工作区、方法和输入，再确认计算。质量检查通过的结果可下载 JSON。部分方法另提供数据表或图表。请人工复核方法假设与结果。");
    dialog.line(
        "使用电子表格",
        "如需直接粘贴表格并选列，请打开页面上方的「统计分析」。",
    );
    dialog.line("外部工具","已通过本机命令行导入的 Python 和 R 工具可在此查看并预检参数。网页不会启动脚本。请先审阅源码，确认可信后在本机命令行单独授权。");
    dialog.show("", false).await;
    Ok(())
}

pub fn mount() -> Result<(), JsValue> {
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
        if project.instance_id != data(&node, "instance") || language(&lang).is_none() || BUSY.get()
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
        let tool = Tool {
            project,
            epoch: SESSION.get(),
            route,
            id,
            lang,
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
