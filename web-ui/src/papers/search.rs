use super::{import_status, refresh_after_change};
use crate::{api, dom::*, projects, reader};
use serde_json::{Value, json};
use std::cell::Cell;
use wasm_bindgen::JsCast;
use web_sys::{Element, KeyboardEvent};

thread_local! {
    static LOCAL: Cell<u64> = const {Cell::new(0)};
    static ONLINE: Cell<u64> = const {Cell::new(0)};
}
pub fn clear() {
    super::collections::forget_hits();
    LOCAL.set(LOCAL.get() + 1);
    ONLINE.set(ONLINE.get() + 1);
    reset("evidence-results");
    reset("paper-search-results");
}

pub fn source(parent: &Element, hit: &Value, number: usize, cited: bool) {
    let page = hit["page"].as_u64().unwrap_or(1);
    let title = field(hit, "title");
    let details = child(parent, "details", "", "");
    let label = format!(
        "[{number}] {title} · 第 {page} 页{}",
        if cited { " · 已引用" } else { "" }
    );
    child(&details, "summary", "", &label);
    let excerpt = child(&details, "p", "source-excerpt", field(hit, "text"));
    attr(&excerpt, "dir", "auto");
    let button = button(&details, "source-read", "回到原文");
    attr(&button, "data-paper", field(hit, "paper_id"));
    attr(&button, "data-page", &page.to_string());
    if let Some((_, instance)) = projects::workspace() {
        attr(&button, "data-owner", &instance);
    }
}

async fn local() -> Ui {
    let project = projects::active()?;
    let query = value("evidence-query").trim().to_owned();
    if query.is_empty() {
        return Err("请填写检索词。".into());
    }
    let token = LOCAL.get() + 1;
    LOCAL.set(token);
    super::collections::forget_hits();
    text("evidence-results", "正在检索正文…");
    let result = project
        .request(
            "GET",
            &format!("search?q={}&limit=20&diagnostics=true", encode(&query)),
            None,
        )
        .await;
    if !project.is_current() || token != LOCAL.get() {
        return Ok(());
    }
    let panel = reset("evidence-results");
    let data = result?;
    let items = data["hits"].as_array().ok_or("检索结果格式有误。")?;
    let report = &data["diagnostics"];
    let count = |name: &str| report[name].as_u64().unwrap_or_default();
    let indexed = count("indexed_passages");
    if items.is_empty() {
        let reason = if indexed == 0 {
            "当前工作区没有可检索的正文。请先导入含文字的论文。"
        } else if count("query_terms") == 0 {
            "未识别到检索词，请输入关键词。"
        } else {
            "未找到相关段落。可尝试更短的关键词。"
        };
        child(&panel, "p", "text-muted", reason);
    } else {
        let list = child(&panel, "div", "source-list", "");
        let total = count("matched_passages");
        let label = if report["truncated"] == true {
            format!("相关段落 · 显示前 {} 条，共 {total} 条", items.len())
        } else {
            format!("相关段落 · {}", items.len())
        };
        child(&list, "strong", "", &label);
        super::collections::choices(&list, items, &project.instance_id);
    }
    let detail = child(&panel, "details", "activity-detail", "");
    child(&detail, "summary", "", "检索详情");
    child(
        &detail,
        "p",
        "field-help",
        &format!(
            "BM25 · 索引 {indexed} 段 · 命中 {}/{} 个检索词 · 匹配 {} 段",
            count("matched_terms"),
            count("query_terms"),
            count("matched_passages")
        ),
    );
    Ok(())
}
async fn online() -> Ui {
    let project = projects::active()?;
    let query = value("paper-search-query").trim().to_owned();
    if query.is_empty() {
        return Err("请填写要检索的标题、标识或关键词。".into());
    }
    let service = value("paper-search-source");
    let token = ONLINE.get() + 1;
    ONLINE.set(token);
    text("paper-search-results", "正在联网检索…");
    let result = api::get(&format!(
        "/api/v1/papers/search?source={}&q={}&limit=15",
        encode(&service),
        encode(&query)
    ))
    .await;
    if token != ONLINE.get() || !project.is_current() {
        return Ok(());
    }
    let panel = reset("paper-search-results");
    let data = result?;
    let items = data.as_array().ok_or("在线检索结果格式有误。")?;
    if items.is_empty() {
        panel.set_text_content(Some("没有匹配的文献。"));
        return Ok(());
    }
    for record in items {
        let card = child(&panel, "article", "search-result-card", "");
        let info = child(&card, "div", "", "");
        child(&info, "strong", "", field(record, "title"));
        let subtitle = [
            strings(record, "authors"),
            field(record, "journal").to_owned(),
            field(record, "published").to_owned(),
        ];
        child(
            &info,
            "p",
            "text-muted",
            &subtitle
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · "),
        );
        if !field(record, "abstract").is_empty() {
            let detail = child(&info, "details", "", "");
            child(&detail, "summary", "", "摘要");
            child(&detail, "p", "", field(record, "abstract"));
        }
        let add = button(&card, "import-online", "导入");
        attr(&add, "data-source", field(record, "source"));
        attr(&add, "data-external", field(record, "external_id"));
        attr(&add, "data-owner", &project.instance_id);
    }
    Ok(())
}
async fn import(btn: Element) -> Ui {
    let project = projects::active()?;
    if data(&btn, "owner") != project.instance_id {
        return Err("工作区已更换，请重新检索。".into());
    }
    let selection = json!({"source":data(&btn,"source"),"external_id":data(&btn,"external")});
    flag(&btn, "disabled", true);
    let result = project
        .request("POST", "papers/import-online", Some(&selection))
        .await;
    flag(&btn, "disabled", false);
    let data = result?;
    import_status(&data);
    btn.set_text_content(Some("已导入"));
    flag(&btn, "disabled", true);
    refresh_after_change().await
}
fn jump(btn: &Element) -> Ui {
    let (_, instance) = projects::require()?;
    if data(btn, "owner") != instance {
        return Err("来源不属于当前工作区。".into());
    }
    let excerpt = btn
        .closest("details")?
        .and_then(|d| d.query_selector(".source-excerpt").ok().flatten())
        .and_then(|e| e.text_content())
        .unwrap_or_default();
    let page = data(btn, "page").parse().map_err(|_| "来源页码有误。")?;
    if btn.closest("#paper-reader")?.is_some() {
        reader::focus_page(page, &excerpt);
        Ok(())
    } else {
        reader::open(&data(btn, "paper"), Some(page), &excerpt)
    }
}
pub fn mount() -> Ui {
    on("evidence-form", "submit", |event| {
        event.prevent_default();
        task(local());
    })?;
    on("evidence-query", "input", |_| {
        super::collections::forget_hits();
        LOCAL.set(LOCAL.get() + 1);
        reset("evidence-results");
    })?;
    click("btn-close-paper-search", || {
        ONLINE.set(ONLINE.get() + 1);
        panel("paper-search-form", false);
        reset("paper-search-results");
        let _ = el("btn-search-papers").focus();
    })?;
    for (id, name) in [
        ("paper-search-query", "input"),
        ("paper-search-source", "change"),
    ] {
        on(id, name, |_| {
            ONLINE.set(ONLINE.get() + 1);
            reset("paper-search-results");
        })?;
    }
    action("btn-run-paper-search", online)?;
    on("paper-search-query", "keydown", |event| {
        if let Ok(key) = event.dyn_into::<KeyboardEvent>()
            && key.key() == "Enter"
            && !key.is_composing()
            && key.key_code() != 229
            && !key.default_prevented()
        {
            key.prevent_default();
            if !key.repeat() {
                el("btn-run-paper-search").click();
            }
        }
    })?;
    listen(&document(), "click", |event| {
        if let Some(btn) = target(&event, "[data-action=import-online]") {
            task(import(btn));
        } else if let Some(btn) = target(&event, "[data-action=source-read]")
            && let Err(error) = jump(&btn)
        {
            warn(&api::reason(&error));
        }
    })
}
