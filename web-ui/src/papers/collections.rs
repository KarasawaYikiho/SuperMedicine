//! Selection and review of local sources. A stale workspace response must
//! never repaint another workspace or trigger its downloads.
use super::{Dialog, Project, confirm, projects, source};
use crate::dom::*;
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use web_sys::Element;

thread_local! {
    static HITS:RefCell<Option<(String,Vec<Value>)>>=const {RefCell::new(None)};
    static LIST:Cell<u64>=const {Cell::new(0)};
    static VIEW:Cell<u64>=const {Cell::new(0)};
}

pub(super) fn forget_hits() {
    HITS.set(None);
}

pub(super) fn clear() {
    LIST.set(LIST.get() + 1);
    VIEW.set(VIEW.get() + 1);
    reset("collection-list");
    reset("collection-preview");
    flag(&el("evidence-collections"), "open", false);
}

pub(super) fn choices(list: &Element, items: &[Value], owner: &str) {
    HITS.set(Some((owner.into(), items.to_vec())));
    let bar = child(list, "div", "form-actions", "");
    let toggle = button(&bar, "collection-toggle", "全选");
    attr(&toggle, "id", "collection-toggle");
    let save = button(&bar, "collection-save", "保存所选段落");
    attr(&save, "id", "collection-save");
    flag(&save, "disabled", true);
    for (i, item) in items.iter().enumerate() {
        let row = child(list, "div", "form-row", "");
        let check = child(&row, "input", "", "");
        attr(&check, "type", "checkbox");
        attr(&check, "data-hit", &i.to_string());
        attr(
            &check,
            "aria-label",
            &format!("选择第 {} 个检索段落", i + 1),
        );
        let details = child(&row, "div", "form-group-grow", "");
        source(&details, item, i + 1, false);
    }
}

fn update_count() {
    let total = query("#evidence-results [data-hit]").len();
    if total == 0 {
        return;
    }
    let count = query("#evidence-results [data-hit]:checked").len();
    text(
        "collection-toggle",
        if total == count {
            "取消全选"
        } else {
            "全选"
        },
    );
    text("collection-save", &format!("保存所选段落（{count}）"));
    disable("collection-save", count == 0);
}

fn toggle() {
    let boxes = query("#evidence-results [data-hit]");
    let all = boxes
        .iter()
        .all(|element| element.matches(":checked").unwrap_or(false));
    for element in boxes {
        use wasm_bindgen::JsCast;
        element
            .unchecked_into::<web_sys::HtmlInputElement>()
            .set_checked(!all);
    }
    update_count();
}

fn selected(project: &Project) -> Vec<Value> {
    HITS.with_borrow(|hits| {
        let Some((owner, items)) = hits else {
            return vec![];
        };
        if owner != &project.instance_id {
            return vec![];
        }
        query("#evidence-results [data-hit]:checked")
            .iter()
            .filter_map(|el| items.get(data(el, "hit").parse::<usize>().ok()?).cloned())
            .collect()
    })
}

async fn save() -> Ui {
    let project = projects::active()?;
    let items = selected(&project);
    if items.is_empty() {
        return Err("请先勾选需要保存的检索段落。".into());
    }
    let dialog = Dialog::new("保存为证据集");
    dialog.line("工作区", &project.display_name);
    dialog.line("已选段落", &items.len().to_string());
    let name = dialog.field(
        "证据集名称（最多 80 个字）",
        &value("evidence-query")
            .trim()
            .chars()
            .take(80)
            .collect::<String>(),
        1,
    );
    if !dialog.show("保存", false).await || !project.is_current() {
        return Ok(());
    }
    let key = name.value().trim().to_owned();
    if !(1..=80).contains(&key.chars().count()) {
        return Err("请填写 1 至 80 个字的名称。".into());
    }
    let body = json!({"key":key,"data":items});
    project.request("POST", "collections", Some(&body)).await?;
    if project.is_current() {
        notify("已保存到当前工作区的证据集。");
        let panel = el("evidence-collections");
        if panel.has_attribute("open") {
            reload().await?
        } else {
            flag(&panel, "open", true);
        }
    }
    Ok(())
}

fn render(project: &Project, items: &[Value]) {
    let list = reset("collection-list");
    if items.is_empty() {
        child(&list, "p", "text-muted", "尚未保存证据集。");
    }
    for item in items {
        let row = child(&list, "article", "search-result-card form-row", "");
        let heading = child(&row, "div", "form-group-grow", "");
        child(&heading, "strong", "", field(item, "key"));
        child(
            &heading,
            "div",
            "text-muted",
            &format!(
                "{} 篇文献 · {} 个段落 · {}",
                item["papers"],
                item["segments"],
                short_time(field(item, "created_at"))
            ),
        );
        let reason = field(item, "stale_reason");
        if !reason.is_empty() {
            child(
                &heading,
                "p",
                "field-help",
                &format!("已失效 · {reason}，请重新检索。"),
            );
        }
        let controls = child(&row, "div", "form-actions", "");
        for (action, label) in [
            ("retrieve", "查看"),
            ("export", "导出 JSON"),
            ("delete", "删除"),
        ] {
            let btn = button(&controls, "collection-item", label);
            attr(&btn, "data-operation", action);
            attr(&btn, "data-owner", &project.instance_id);
            attr(&btn, "data-key", field(item, "key"));
            attr(&btn, "data-id", field(item, "id"));
            flag(&btn, "disabled", action != "delete" && !reason.is_empty());
        }
    }
}

pub(super) async fn reload() -> Ui {
    let token = LIST.get() + 1;
    LIST.set(token);
    VIEW.set(VIEW.get() + 1);
    reset("collection-preview");
    reset("collection-list");
    if !el("evidence-collections").has_attribute("open") {
        return Ok(());
    }
    let Some(project) = projects::current() else {
        text("collection-list", "请先选择工作区。");
        return Ok(());
    };
    let value = project.request("GET", "collections", None).await;
    if token != LIST.get() || !project.is_current() {
        return Ok(());
    }
    let value = value?;
    render(
        &project,
        value["items"].as_array().ok_or("证据集列表格式有误。")?,
    );
    Ok(())
}

async fn operate(btn: &Element) -> Ui {
    let project = projects::active()?;
    if data(btn, "owner") != project.instance_id {
        return Err("工作区已更换，请刷新证据集。".into());
    }
    let key = data(btn, "key");
    let id = data(btn, "id");
    let action = data(btn, "operation");
    if action == "delete" {
        if confirm(
            "删除证据集",
            &format!(
                "从「{}」删除证据集「{key}」？原始文献会保留。",
                project.display_name
            ),
        )
        .await
            && project.is_current()
        {
            project
                .request(
                    "DELETE",
                    "collections",
                    Some(&json!({"key":key,"confirm":id})),
                )
                .await?;
            if project.is_current() {
                notify("证据集已删除，原始文献已保留。");
                reload().await?;
            }
        }
        return Ok(());
    }
    let export = action == "export";
    let route = if export {
        "collections/export"
    } else {
        "collections/retrieve"
    };
    let token = VIEW.get() + 1;
    VIEW.set(token);
    if !export {
        reset("collection-preview");
    }
    let result = project
        .request("POST", route, Some(&json!({"key":key,"id":id})))
        .await;
    if !project.is_current() || token != VIEW.get() {
        return Ok(());
    }
    let value = match result {
        Ok(data) => data,
        Err(error) => {
            let _ = reload().await;
            return Err(error);
        }
    };
    if field(&value, "id") != id || value["found"] != true {
        return Err("证据集已变化，请刷新列表。".into());
    }
    if export {
        return download_json(&format!("evidence-{id}.json"), &value);
    }
    let view = reset("collection-preview");
    child(&view, "strong", "", &key);
    for (index, item) in value["data"]
        .as_array()
        .ok_or("证据集格式有误。")?
        .iter()
        .enumerate()
    {
        source(&view, item, index + 1, false);
    }
    Ok(())
}

pub(super) fn mount() -> Ui {
    on("evidence-collections", "toggle", |_| task(reload()))?;
    on("evidence-results", "change", |_| update_count())?;
    on("evidence-results", "click", |event| {
        if target(&event, "[data-action=collection-toggle]").is_some() {
            toggle()
        }
        if let Some(button) = target(&event, "[data-action=collection-save]") {
            flag(&button, "disabled", true);
            task(async move {
                let result = save().await;
                update_count();
                result
            });
        }
    })?;
    on("collection-list", "click", |event| {
        if let Some(button) = target(&event, "[data-action=collection-item]") {
            flag(&button, "disabled", true);
            task(async move {
                let result = operate(&button).await;
                flag(&button, "disabled", false);
                result
            });
        }
    })
}
