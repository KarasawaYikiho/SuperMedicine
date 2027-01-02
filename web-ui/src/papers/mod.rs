//! Library browsing, reversible local filtering and instance-bound paper actions.
mod collections;
mod search;
use crate::{
    api, confirm,
    dialog::Dialog,
    dom::*,
    projects::{self, Project},
    reader,
};
pub use search::source;
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
};
use web_sys::AbortController;

const PAGE_SIZE: usize = 40;
thread_local! {
    static PAPERS: RefCell<Vec<Value>> = const {RefCell::new(Vec::new())};
    static REQUEST: Cell<u64> = const {Cell::new(0)};
    static PAGE: Cell<usize> = const {Cell::new(0)};
    static UPLOADS: RefCell<HashMap<String, AbortController>> = RefCell::default();
}
fn matches(paper: &Value, filter: &str) -> bool {
    filter.is_empty()
        || ["title", "doi", "pmid", "id"]
            .iter()
            .any(|k| field(paper, k).to_lowercase().contains(filter))
        || ["authors", "tags"]
            .iter()
            .any(|k| strings(paper, k).to_lowercase().contains(filter))
}
fn label(status: &str) -> &'static str {
    match status {
        "imported" | "indexed" => "可阅读",
        "ocr_required" => "需 OCR",
        "imported_with_index_error" => "提取失败",
        "not_indexed" => "仅原件",
        _ => "已导入",
    }
}
fn render() {
    let filter = value("paper-filter").trim().to_lowercase();
    let root = reset("paper-tbody");
    PAPERS.with_borrow(|all| {
        let filtered: Vec<_> = all.iter().filter(|p| matches(p, &filter)).collect();
        let total = filtered.len();
        let pages = total.div_ceil(PAGE_SIZE);
        let page = PAGE.get().min(pages.saturating_sub(1));
        PAGE.set(page);
        text(
            "paper-total",
            &if pages > 1 {
                format!("{total} 篇 · {}/{}", page + 1, pages)
            } else {
                format!("{total} 篇")
            },
        );
        for id in ["papers-prev", "papers-next"] {
            hide(id, pages < 2);
        }
        disable("papers-prev", page == 0);
        disable("papers-next", page + 1 >= pages);
        if total == 0 {
            empty(
                &root,
                5,
                if projects::current().is_none() {
                    "选择工作区以查看论文"
                } else if all.is_empty() {
                    "导入第一篇论文后即可检索正文。"
                } else {
                    "没有匹配的论文。"
                },
            );
        }
        for paper in filtered.into_iter().skip(page * PAGE_SIZE).take(PAGE_SIZE) {
            let id = field(paper, "id");
            let authors = strings(paper, "authors");
            let tr = row(
                &root,
                &[
                    id.get(..8).unwrap_or(id),
                    "",
                    if authors.is_empty() { "—" } else { &authors },
                    label(field(paper, "status")),
                    "",
                ],
            );
            attr(&tr, "data-paper", id);
            let title = tr.children().item(1).expect("paper title");
            let open = button(&title, "read-paper", field(paper, "title"));
            open.set_class_name("reader-link");
            let actions = child(
                &tr.last_element_child().expect("paper actions"),
                "div",
                "paper-actions",
                "",
            );
            for (key, name) in [
                ("paper-info", "详情"),
                ("paper-edit", "编辑"),
                ("paper-export", "原件"),
                ("paper-enrich", "补全"),
                ("paper-delete", "删除"),
            ] {
                if key == "paper-enrich"
                    && field(paper, "doi").is_empty()
                    && field(paper, "pmid").is_empty()
                {
                    continue;
                }
                let btn = button(&actions, key, name);
                if key == "paper-delete" {
                    class(&btn, "btn-danger", true);
                }
            }
        }
    });
}

pub fn clear() {
    REQUEST.set(REQUEST.get() + 1);
    attr(&el("paper-tbody"), "aria-busy", "false");
    PAGE.set(0);
    PAPERS.with_borrow_mut(Vec::clear);
    search::clear();
    collections::clear();
    upload_controls();
    render();
}
pub async fn load() -> Ui {
    let Some(project) = projects::current() else {
        clear();
        return Ok(());
    };
    let token = REQUEST.get() + 1;
    REQUEST.set(token);
    attr(&el("paper-tbody"), "aria-busy", "true");
    let result = project.request("GET", "papers", None).await;
    if token != REQUEST.get() || !project.is_current() {
        return Ok(());
    }
    attr(&el("paper-tbody"), "aria-busy", "false");
    let Value::Array(papers) = result? else {
        return Err("文献列表格式有误。".into());
    };
    // A routine refresh can arrive between pointer down and pointer up.
    // Keep existing controls and keyboard focus when the list is unchanged.
    if PAPERS.with_borrow(|current| *current != papers) {
        PAPERS.set(papers);
        render();
    }
    collections::reload().await
}
async fn refresh_after_change() -> Ui {
    projects::refresh().await?;
    load().await
}

fn list(input: &str) -> Vec<String> {
    input
        .split(['、', ';', '；', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}
async fn edit(project: &Project, paper: &Value) -> Ui {
    let dialog = Dialog::new("编辑文献");
    let title = dialog.field("标题", field(paper, "title"), 2);
    let authors = dialog.field("作者（顿号或换行分隔）", &strings(paper, "authors"), 2);
    let doi = dialog.field("DOI", field(paper, "doi"), 1);
    let pmid = dialog.field("PMID", field(paper, "pmid"), 1);
    let tags = dialog.field("标签（顿号或换行分隔）", &strings(paper, "tags"), 1);
    let notes = dialog.field("笔记", field(paper, "notes"), 4);
    if !dialog.show("保存", false).await {
        return Ok(());
    }
    let body = json!({"updated_at":paper["updated_at"],"metadata":{
        "title":title.value(),"authors":list(&authors.value()),"doi":doi.value(),"pmid":pmid.value(),
        "tags":list(&tags.value()),"notes":notes.value()
    }});
    project
        .request(
            "PATCH",
            &format!("papers/{}", field(paper, "id")),
            Some(&body),
        )
        .await?;
    notify("文献信息已更新。");
    load().await
}

fn filename(paper: &Value) -> String {
    let raw = field(paper, "title").trim();
    let stem: String = raw
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .take(110)
        .collect();
    let stem = stem.trim_matches(['.', ' ']);
    let extension = match field(paper, "format") {
        ext @ (".pdf" | ".md" | ".txt" | ".ris" | ".tex" | ".bib") => ext,
        _ => ".bin",
    };
    format!(
        "{}{extension}",
        if stem.is_empty() { "paper" } else { stem }
    )
}
async fn paper_action(key: String, id: String) -> Ui {
    let project = projects::active()?;
    let path = format!("papers/{id}");
    if key == "read-paper" {
        return reader::open(&id, None, "");
    }
    let item = project.request("GET", &path, None).await?;
    let title = field(&item, "title");
    match key.as_str() {
        "paper-info" => {
            let dialog = Dialog::new(title);
            for (name, value) in [
                ("作者", strings(&item, "authors")),
                ("DOI", field(&item, "doi").to_owned()),
                ("PMID", field(&item, "pmid").to_owned()),
                ("标签", strings(&item, "tags")),
                ("笔记", field(&item, "notes").to_owned()),
                ("格式", field(&item, "format").to_uppercase()),
                ("总页数", item["pages"].to_string()),
                ("导入时间", field(&item, "imported_at").to_owned()),
                ("SHA-256", id),
            ] {
                dialog.line(name, &value);
            }
            dialog.show("", false).await;
        }
        "paper-export" => {
            let bytes = api::file_bytes(
                &project.path(&format!("{path}/original")),
                &project.instance_id,
            )
            .await?;
            if project.is_current() {
                download(&filename(&item), "application/octet-stream", &bytes)?;
            }
        }
        "paper-edit" => return edit(&project, &item).await,
        "paper-delete" => {
            if confirm(
                "删除论文",
                &format!(
                    "从「{}」删除《{title}》的原件和索引？",
                    project.display_name
                ),
            )
            .await
            {
                project
                    .request("DELETE", &path, Some(&json!({"confirm":id})))
                    .await?;
                reader::forget(&project.instance_id, Some(&id));
                crate::chat::retire_paper(&project.instance_id, &id);
                search::clear();
                notify("论文已删除。");
                refresh_after_change().await?;
            }
        }
        "paper-enrich" => {
            let provider = if field(&item, "pmid").is_empty() {
                "Crossref (DOI)"
            } else {
                "PubMed (PMID)"
            };
            if confirm(
                "补全文献信息",
                &format!("向 {provider} 提交《{title}》的标识符，补全缺失的书目信息？"),
            )
            .await
            {
                project
                    .request(
                        "POST",
                        &format!("{path}/enrich"),
                        Some(&json!({"confirm_enrich":true,"updated_at":item["updated_at"]})),
                    )
                    .await?;
                load().await?;
                notify("已核对文献信息。");
            }
        }
        _ => {}
    }
    Ok(())
}
fn import_status(data: &Value) {
    let title = field(&data["paper"], "title");
    let action = if data["duplicate"] == true {
        "已有文献"
    } else {
        "已导入"
    };
    let mut status = format!(
        "{action}《{title}》 · {}",
        label(field(data, "index_status"))
    );
    for warning in data["warnings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        status.push(' ');
        status.push_str(warning);
    }
    text("paper-import-status", &status);
}
pub fn retire(instance: &str) {
    if let Some(job) = UPLOADS.with_borrow_mut(|jobs| jobs.remove(instance)) {
        job.abort();
    }
}
fn current_upload() -> Option<AbortController> {
    let project = projects::current()?;
    UPLOADS.with_borrow(|jobs| jobs.get(&project.instance_id).cloned())
}
fn upload_controls() {
    let job = current_upload();
    let busy = job.is_some();
    let stopping = job.is_some_and(|j| j.signal().aborted());
    disable("btn-save-paper", busy);
    disable("btn-cancel-paper", stopping);
    text("btn-cancel-paper", if busy { "停止导入" } else { "取消" });
    if busy {
        text(
            "paper-import-status",
            if stopping {
                "正在停止导入…"
            } else {
                "正在导入并建立索引…"
            },
        );
    }
}
fn cancel_upload() {
    if let Some(job) = current_upload() {
        job.abort();
        upload_controls();
        return;
    }
    let Some(project) = projects::current() else {
        return;
    };
    let file = input("paper-file").files().and_then(|f| f.get(0));
    let title = value("paper-title");
    task(async move {
        if (file.is_some() || !title.trim().is_empty())
            && !confirm(
                "放弃本次导入？",
                "将清除已选文件和填写的标题，磁盘上的原文件会保留。",
            )
            .await
        {
            return Ok(());
        }
        if !project.is_current()
            || current_upload().is_some()
            || value("paper-title") != title
            || input("paper-file").files().and_then(|f| f.get(0)) != file
        {
            return Ok(());
        }
        set("paper-file", "");
        set("paper-title", "");
        panel("paper-form", false);
        let _ = el("btn-add-paper").focus();
        Ok(())
    });
}
async fn upload() -> Ui {
    let project = projects::active()?;
    if current_upload().is_some() {
        return Ok(());
    }
    let file = input("paper-file")
        .files()
        .and_then(|f| f.get(0))
        .ok_or("请选择文献文件。")?;
    if file.size() <= 0. || file.size() > 64. * 1024. * 1024. {
        return Err("请选择不超过 64 MiB 的非空文件。".into());
    }
    let title = value("paper-title");
    let url = project.path(&format!(
        "papers/upload?filename={}&title={}",
        encode(&file.name()),
        encode(title.trim())
    ));
    let job = AbortController::new()?;
    let signal = job.signal();
    UPLOADS.with_borrow_mut(|jobs| jobs.insert(project.instance_id.clone(), job));
    upload_controls();
    let response = api::upload(&url, &file, &signal, &project.instance_id).await;
    // An upload which has already committed can still appear in the library.
    // Keep the original request in charge of the stop button until refresh.
    let cancelled = if signal.aborted() && project.is_current() {
        Some(refresh_after_change().await)
    } else {
        None
    };
    UPLOADS.with_borrow_mut(|jobs| jobs.remove(&project.instance_id));
    if !project.is_current() {
        if response.is_ok() {
            projects::uploaded(&project.instance_id, &file, &title);
        }
        return Ok(());
    }
    upload_controls();
    text("paper-import-status", "");
    if let Some(result) = cancelled {
        result?;
        text("paper-import-status", "已停止等待，论文列表已刷新。");
        return Ok(());
    }
    let data = response?;
    import_status(&data);
    if input("paper-file")
        .files()
        .and_then(|f| f.get(0))
        .is_some_and(|selected| selected == file)
        && value("paper-title") == title
    {
        set("paper-file", "");
        set("paper-title", "");
        panel("paper-form", false);
    }
    // Reimporting the same paper may leave the server's list unchanged.
    if PAGE.replace(0) != 0 || !value("paper-filter").is_empty() {
        set("paper-filter", "");
        render();
    }
    refresh_after_change().await
}

pub fn mount() -> Ui {
    for (button, form, field) in [
        ("btn-add-paper", "paper-form", "paper-file"),
        (
            "btn-search-papers",
            "paper-search-form",
            "paper-search-query",
        ),
    ] {
        click(button, move || {
            if projects::current().is_none() {
                warn("请先选择工作区。");
                let _ = el("paper-ws-select").focus();
                return;
            }
            panel(form, true);
            let _ = el(field).focus();
        })?;
    }
    click("btn-cancel-paper", cancel_upload)?;
    click("btn-save-paper", || task(upload()))?;
    action("btn-refresh-papers", refresh_after_change)?;
    on("paper-filter", "input", |_| {
        PAGE.set(0);
        render();
    })?;
    click("papers-prev", || {
        PAGE.set(PAGE.get().saturating_sub(1));
        render();
    })?;
    click("papers-next", || {
        PAGE.set(PAGE.get() + 1);
        render();
    })?;
    on("paper-tbody", "click", |event| {
        let Some(trigger) = target(&event, "[data-action]") else {
            return;
        };
        let Some(row) = target(&event, "[data-paper]") else {
            return;
        };
        let id = data(&row, "paper");
        let key = data(&trigger, "action");
        flag(&trigger, "disabled", true);
        task(async move {
            let result = paper_action(key, id).await;
            flag(&trigger, "disabled", false);
            result
        });
    })?;
    collections::mount()?;
    search::mount()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normalized_metadata_search_and_safe_download_names() {
        let paper = json!({"title":"../../Study: A","tags":["结果"],"authors":["Chen, B."],"format":".pdf","doi":"10.5000/ABC"});
        for term in ["study", "结果", "chen, b.", "10.5000/abc"] {
            assert!(matches(&paper, term));
        }
        assert!(!matches(&paper, "private"));
        let name = filename(&paper);
        assert!(name.ends_with(".pdf") && !name.contains(['/', ':', '\\']));
        assert_eq!(
            list("Smith, A.、 李某\nSantos, B."),
            vec!["Smith, A.", "李某", "Santos, B."]
        );
        assert_eq!(
            filename(&json!({"title":"...","format":".exe"})),
            "paper.bin"
        );
    }
}
