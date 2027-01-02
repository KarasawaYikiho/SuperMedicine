//! Research notebook. Edits retain the original revision and scope until the
//! server accepts them, even if the user temporarily switches workspaces.
use crate::{api, dialog::Dialog, dom::*, projects};
use serde::Deserialize;
use serde_json::json;
use std::cell::{Cell, RefCell};
use wasm_bindgen::JsCast;

#[derive(Clone, Deserialize, PartialEq, Eq)]
struct Note {
    id: String,
    scope: String,
    title: String,
    summary: String,
    tags: Vec<String>,
    revision: u64,
    updated_at: String,
}
impl Note {
    fn scope_name(&self) -> &'static str {
        if self.scope == "general" {
            "通用"
        } else {
            "工作区"
        }
    }
    fn matches(&self, query: &str) -> bool {
        query.is_empty()
            || [&self.title, &self.summary]
                .into_iter()
                .chain(&self.tags)
                .any(|s| s.to_lowercase().contains(query))
    }
}
#[derive(Default, PartialEq, Eq)]
pub struct Draft {
    session: u64,
    old: Option<Note>,
    scope: String,
    title: String,
    summary: String,
    tags: String,
    open: bool,
}
impl Draft {
    fn acknowledge(&mut self, submitted: &Draft, saved: Note) {
        if self == submitted {
            *self = Self::default();
        } else if self.open
            && self.session == submitted.session
            && self.old == submitted.old
            && self.scope == submitted.scope
        {
            // Preserve input typed after submission as the next revision.
            self.old = Some(saved);
        }
    }
    pub fn changed(&self) -> bool {
        match &self.old {
            Some(n) => {
                self.title != n.title || self.summary != n.summary || self.tags != n.tags.join(", ")
            }
            None => [&self.title, &self.summary, &self.tags]
                .iter()
                .any(|field| !field.trim().is_empty()),
        }
    }
    fn editing(mut n: Note) -> Self {
        // Textareas expose LF even when a CLI-imported note used CRLF.
        n.summary = n.summary.replace("\r\n", "\n").replace('\r', "\n");
        Self {
            session: 0,
            title: n.title.clone(),
            scope: n.scope.clone(),
            summary: n.summary.clone(),
            tags: n.tags.join(", "),
            open: true,
            old: Some(n),
        }
    }
    fn validate(&self) -> Result<(), &'static str> {
        if self.title.trim().is_empty() || self.summary.trim().is_empty() {
            return Err("请填写笔记标题和内容。");
        }
        if self.title.trim().chars().count() > 256 || self.summary.trim().chars().count() > 16000 {
            return Err("标题限 256 字，内容限 16000 字。");
        }
        if self.old.as_ref().is_some_and(|n| n.scope != self.scope) {
            return Err("编辑时不能更改笔记范围。");
        }
        Ok(())
    }
}
thread_local! {
    static NEXT_SESSION:Cell<u64>=const {Cell::new(0)};
    static SESSION:Cell<u64>=const {Cell::new(0)};
    static OLD: RefCell<Option<Note>> = const {RefCell::new(None)};
    static ITEMS: RefCell<Vec<Note>> = const {RefCell::new(Vec::new())};
    static LOAD: Cell<u64> = const {Cell::new(0)};
}
pub fn capture() -> Draft {
    Draft {
        session: SESSION.get(),
        old: OLD.with_borrow(Clone::clone),
        scope: value("exp-scope"),
        title: value("exp-title"),
        summary: value("exp-summary"),
        tags: value("exp-tags"),
        open: !el("experience-form").class_list().contains("hidden"),
    }
}
pub fn restore(draft: Draft) {
    if draft.session == 0 {
        NEXT_SESSION.set(NEXT_SESSION.get() + 1);
        SESSION.set(NEXT_SESSION.get());
    } else {
        SESSION.set(draft.session);
    }
    let editing = draft.old.is_some();
    set("exp-title", &draft.title);
    set("exp-summary", &draft.summary);
    set("exp-tags", &draft.tags);
    set(
        "exp-scope",
        if draft.scope == "general" {
            "general"
        } else {
            "workspace"
        },
    );
    disable("exp-scope", editing);
    text(
        "exp-heading",
        if editing {
            "编辑笔记"
        } else {
            "添加笔记"
        },
    );
    OLD.set(draft.old);
    panel("experience-form", draft.open);
}
pub fn clear() {
    LOAD.set(LOAD.get() + 1);
    ITEMS.with_borrow_mut(Vec::clear);
    set("exp-filter", "");
    render();
}

fn tags(raw: &str) -> Result<Vec<String>, &'static str> {
    let mut tags = Vec::new();
    for s in raw
        .split([',', '，', '、', '\n'])
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        if s.chars().count() > 64 {
            return Err("每个标签限 64 字。");
        }
        if !tags.iter().any(|tag| tag == s) {
            tags.push(s.to_owned());
        }
        if tags.len() > 32 {
            return Err("最多可添加 32 个标签。");
        }
    }
    Ok(tags)
}
fn render() {
    let body = reset("experience-tbody");
    let query = value("exp-filter").trim().to_lowercase();
    let selected = projects::current().is_some();
    disable("btn-export-experiences", !selected);
    if !selected {
        empty(&body, 5, "选择工作区以查看笔记");
        return;
    }
    ITEMS.with_borrow(|items| {
        for note in items.iter().filter(|n| n.matches(&query)) {
            let stamp = short_time(&note.updated_at);
            let tr = row(
                &body,
                &[
                    &note.title,
                    note.scope_name(),
                    &note.tags.join("、"),
                    &stamp,
                    "",
                ],
            );
            let actions = tr.last_element_child().expect("actions");
            for (op, label) in [
                ("view-experience", "查看"),
                ("edit-experience", "编辑"),
                ("delete-experience", "删除"),
            ] {
                let btn = button(&actions, op, label);
                attr(&btn, "data-id", &note.id);
                if op == "delete-experience" {
                    btn.set_class_name("btn btn-sm btn-danger");
                }
            }
        }
        if body.child_element_count() == 0 {
            empty(
                &body,
                5,
                if items.is_empty() {
                    "暂无笔记"
                } else {
                    "没有匹配的笔记"
                },
            );
        }
    });
}
pub async fn refresh() -> Ui {
    let Some(p) = projects::current() else {
        clear();
        return Ok(());
    };
    let rev = LOAD.get() + 1;
    LOAD.set(rev);
    let data = p
        .request("GET", "experiences?include_general=true", None)
        .await;
    if !p.is_current() || rev != LOAD.get() {
        return Ok(());
    }
    ITEMS.set(serde_json::from_value(data?).map_err(|_| "无法读取笔记列表。")?);
    render();
    Ok(())
}

async fn edit(note: Option<Note>) -> Ui {
    let p = projects::active()?;
    let current = capture();
    if current.old.as_ref().map(|n| &n.id) == note.as_ref().map(|n| &n.id) {
        panel("experience-form", true);
    } else {
        if current.changed() && !crate::confirm("切换笔记", "放弃尚未保存的修改？").await
        {
            return Ok(());
        }
        if !p.is_current() || current != capture() {
            return Ok(());
        }
        restore(note.map(Draft::editing).unwrap_or_else(|| Draft {
            open: true,
            ..Default::default()
        }));
    }
    let _ = el("exp-title").focus();
    Ok(())
}
async fn cancel() -> Ui {
    let p = projects::active()?;
    let draft = capture();
    if draft.changed() && !crate::confirm("取消编辑", "放弃尚未保存的修改？").await {
        return Ok(());
    }
    if p.is_current() && draft == capture() {
        restore(Draft::default());
    }
    Ok(())
}
async fn save() -> Ui {
    let p = projects::active()?;
    let draft = capture();
    draft.validate()?;
    let mut body = json!({"scope":draft.scope,"title":draft.title.trim(),"summary":draft.summary.trim(),"confirm":true});
    if draft
        .old
        .as_ref()
        .is_none_or(|n| draft.tags != n.tags.join(", "))
    {
        body["tags"] = json!(tags(&draft.tags)?);
    }
    let (method, path) = if let Some(note) = &draft.old {
        body["revision"] = json!(note.revision);
        ("PATCH", format!("experiences/{}", encode(&note.id)))
    } else {
        ("POST", "experiences".into())
    };
    if draft.scope == "general"
        && !crate::confirm("保存通用笔记", "所有工作区均可查看这条笔记。确认保存？").await
    {
        return Ok(());
    }
    if !p.is_current() || draft != capture() {
        return Ok(());
    }
    let reply = api::request_scoped(method, &p.path(&path), Some(&body), &p.instance_id).await?;
    let saved: Note =
        serde_json::from_value(reply).map_err(|_| "请刷新笔记列表，核对保存结果。")?;
    if !p.is_current() {
        projects::update_parked_note(&p.instance_id, |latest| latest.acknowledge(&draft, saved));
        return Ok(());
    }
    let mut latest = capture();
    latest.acknowledge(&draft, saved);
    if !latest.open {
        restore(latest);
    } else if latest.old.is_some() {
        OLD.set(latest.old);
        disable("exp-scope", true);
        text("exp-heading", "编辑笔记");
    }
    notify("笔记已保存。");
    refresh().await
}
async fn suggest() -> Ui {
    let p = projects::active()?;
    let old = capture();
    if old.summary.trim().is_empty() {
        let _ = el("exp-summary").focus();
        return Err("请先填写内容。".into());
    }
    let data = p
        .request(
            "POST",
            "experiences/suggest",
            Some(&json!({"summary":old.summary})),
        )
        .await?;
    let mut labels = tags(&old.tags)?;
    let mut add = vec![];
    for tag in data["tags"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s.as_str())
    {
        if !labels.iter().any(|v| v == tag) {
            labels.push(tag.into());
            add.push(tag);
        }
    }
    if old != capture() {
        return Ok(());
    }
    if add.is_empty() {
        notify("暂无新标签建议。");
        return Ok(());
    }
    if labels.len() > 32 {
        return Err("最多可添加 32 个标签。".into());
    }
    let dialog = Dialog::new("建议标签");
    dialog.line("根据笔记内容推荐", &add.join("、"));
    if dialog.show("添加标签", false).await && p.is_current() && capture() == old {
        set("exp-tags", &labels.join(", "));
    }
    Ok(())
}
async fn interact(action: String, id: String) -> Ui {
    let p = projects::active()?;
    let Some(note) = ITEMS.with_borrow(|rows| rows.iter().find(|n| n.id == id).cloned()) else {
        return Ok(());
    };
    match action.as_str() {
        "edit-experience" => return edit(Some(note)).await,
        "view-experience" => {
            let dialog = Dialog::new(&note.title);
            dialog.line(note.scope_name(), &note.summary);
            dialog.line("标签", &note.tags.join("、"));
            dialog.line("更新时间", &short_time(&note.updated_at));
            if dialog.show("导出此篇", false).await && p.is_current() {
                export_selection(Some(&note)).await?;
            }
        }
        "delete-experience" => {
            let scope = if note.scope == "general" {
                "从所有工作区删除通用笔记"
            } else {
                "删除工作区笔记"
            };
            let draft = capture();
            let editing = draft.old.as_ref().is_some_and(|n| n.id == id);
            let extra = if editing && draft.changed() {
                "当前草稿也会清除。"
            } else {
                ""
            };
            if !crate::confirm("删除笔记", &format!("{scope}「{}」？{extra}", note.title)).await
                || !p.is_current()
            {
                return Ok(());
            }
            let body = json!({"confirm":id,"scope":note.scope,"revision":note.revision});
            api::request_scoped(
                "DELETE",
                &p.path(&format!("experiences/{}", encode(&id))),
                Some(&body),
                &p.instance_id,
            )
            .await?;
            if !p.is_current() {
                projects::update_parked_note(&p.instance_id, |latest| {
                    if editing && *latest == draft {
                        *latest = Draft::default();
                    }
                });
                return Ok(());
            }
            if editing && draft == capture() {
                restore(Draft::default());
            }
            notify("笔记已删除。");
            refresh().await?;
        }
        _ => {}
    }
    Ok(())
}
async fn export() -> Ui {
    export_selection(None).await
}

async fn export_selection(note: Option<&Note>) -> Ui {
    let p = projects::active()?;
    let dialog = Dialog::new("导出笔记");
    dialog.line("工作区", &p.display_name);
    if let Some(n) = note {
        dialog.line(n.scope_name(), &n.title);
    }
    let label = child(&dialog.body, "label", "form-group", "格式");
    let format = child(&label, "select", "", "").unchecked_into::<web_sys::HtmlSelectElement>();
    for (value, title) in [("json", "JSON"), ("md", "Markdown")] {
        attr(&child(&format, "option", "", title), "value", value);
    }
    let shared = note.is_none().then(|| {
        let label = child(&dialog.body, "label", "", "");
        let field = child(&label, "input", "", "").unchecked_into::<web_sys::HtmlInputElement>();
        field.set_type("checkbox");
        child(&label, "span", "", " 同时导出通用笔记");
        field
    });
    if !dialog.show("下载", false).await || !p.is_current() {
        return Ok(());
    }
    let include =
        note.is_some_and(|n| n.scope == "general") || shared.is_some_and(|field| field.checked());
    let format = format.value();
    let selection = json!({
        "include_general":include, "format":format,
        "id":note.map(|n| n.id.as_str()), "revision":note.map(|n| n.revision)
    });
    let data = p
        .request("POST", "experiences/export", Some(&selection))
        .await?;
    if !p.is_current() {
        return Ok(());
    }
    let name = match note {
        Some(n) => format!("{}-note-{}", p.id, n.id),
        None => format!("{}-notes", p.id),
    };
    if format == "md" {
        let content = data["content"].as_str().ok_or("无法读取导出结果。")?;
        if data["count"].as_u64().unwrap_or_default() == 0 {
            return Err("暂无可导出的笔记。".into());
        }
        return download(
            &format!("{name}.md"),
            "text/markdown;charset=utf-8",
            content.as_bytes(),
        );
    }
    let rows = data.as_array().ok_or("无法读取导出结果。")?;
    if rows.is_empty() {
        return Err("暂无可导出的笔记。".into());
    }
    download_json(&format!("{name}.json"), rows)
}
pub fn mount() -> Ui {
    on("experience-form", "keydown", |event| {
        let Some(key) = event.dyn_ref::<web_sys::KeyboardEvent>() else {
            return;
        };
        if key.is_composing()
            || key.key_code() == 229
            || key.default_prevented()
            || key.alt_key()
            || key.shift_key()
            || !(key.ctrl_key() || key.meta_key())
            || target(&event, "#exp-summary, #exp-title, #exp-tags").is_none()
            || !(key.key() == "Enter" || key.key().eq_ignore_ascii_case("s"))
        {
            return;
        }
        key.prevent_default();
        if !key.repeat() {
            el("btn-save-experience").click();
        }
    })?;
    on("exp-filter", "input", |_| render())?;
    action("btn-refresh-experiences", refresh)?;
    action("btn-save-experience", save)?;
    action("btn-suggest-experience", suggest)?;
    action("btn-cancel-experience", cancel)?;
    action("btn-export-experiences", export)?;
    click("btn-add-experience", || task(edit(None)))?;
    on("experience-tbody", "click", |event| {
        if let Some(btn) = target(&event, "[data-action]") {
            task(interact(data(&btn, "action"), data(&btn, "id")));
        }
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tags_are_unique_bounded_and_accept_chinese_separators() {
        assert_eq!(
            tags(" 数据、数据，文献,图表\n 写作 ").unwrap(),
            ["数据", "文献", "图表", "写作"]
        );
        assert!(tags(&"甲".repeat(65)).is_err());
        assert!(tags(&(0..33).map(|i| i.to_string()).collect::<Vec<_>>().join(",")).is_err());
    }
    #[test]
    fn revision_and_scope_stay_with_the_original() {
        let n = Note {
            id: "n".into(),
            scope: "workspace".into(),
            title: "t".into(),
            summary: "ABC\r\nnext".into(),
            tags: vec!["检索".into()],
            revision: 42,
            updated_at: "".into(),
        };
        assert!(n.matches("abc") && n.matches("检索"));
        let mut draft = Draft::editing(n);
        assert_eq!(draft.summary, "ABC\nnext");
        assert!(!draft.changed());
        draft.scope = "general".into();
        assert!(draft.validate().is_err());
        draft.summary.push('x');
        assert!(draft.changed());
    }

    #[test]
    fn a_late_ack_rebases_only_the_original_editor() {
        let draft = |session, summary: &str| Draft {
            session,
            scope: "workspace".into(),
            title: "N".into(),
            summary: summary.into(),
            open: true,
            ..Default::default()
        };
        let saved = Note {
            id: "n".into(),
            scope: "workspace".into(),
            title: "N".into(),
            summary: "one".into(),
            tags: vec![],
            revision: 1,
            updated_at: String::new(),
        };
        let submitted = draft(7, "one");
        let mut unchanged = draft(7, "one");
        unchanged.acknowledge(&submitted, saved.clone());
        assert!(!unchanged.open && !unchanged.changed());
        let mut continued = draft(7, "one\ntwo");
        continued.acknowledge(&submitted, saved.clone());
        assert_eq!(continued.summary, "one\ntwo");
        assert_eq!(continued.old.unwrap().revision, 1);
        let mut replacement = draft(8, "one");
        replacement.acknowledge(&submitted, saved);
        assert!(replacement.old.is_none() && replacement.open);
    }
}
