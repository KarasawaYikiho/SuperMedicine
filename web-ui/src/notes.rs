//! Research notebook. Edits retain the original revision and scope until the
//! server accepts them, even if the user temporarily switches workspaces.
use crate::{api, dialog::Dialog, dom::*, projects};
use serde::Deserialize;
use serde_json::json;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, JsValue};

#[path = "../../shared/reader_excerpt.rs"]
mod reader_excerpt;
pub use reader_excerpt::ReaderExcerpt;

#[derive(Clone, Deserialize, PartialEq, Eq)]
struct Note {
    id: String,
    scope: String,
    title: String,
    summary: String,
    tags: Vec<String>,
    revision: u64,
    updated_at: String,
    #[serde(default)]
    has_source: bool,
}
impl Note {
    /// Keep the list in the server's update order without letting a delayed
    /// save overwrite a newer revision that a refresh has already returned.
    fn apply_receipt(&self, items: &mut Vec<Self>) -> bool {
        if let Some(index) = items.iter().position(|n| n.id == self.id) {
            if items[index].revision >= self.revision {
                return false;
            }
            items.remove(index);
        }
        let index = items.partition_point(|n| {
            n.updated_at > self.updated_at || (n.updated_at == self.updated_at && n.id < self.id)
        });
        items.insert(index, self.clone());
        true
    }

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
mod draft;
pub use draft::Draft;
use draft::tags;

// A refresh can reveal a committed note before its save response arrives.
// Keep confirmed deletions only for the lifetime of that one submission.
struct PendingSave {
    session: u64,
    deleted: Vec<String>,
}

thread_local! {
    static NEXT_SESSION:Cell<u64>=const {Cell::new(0)};
    static SESSION:Cell<u64>=const {Cell::new(0)};
    static EDIT:Cell<u64>=const {Cell::new(0)};
    static SAVING: RefCell<Option<PendingSave>> = const {RefCell::new(None)};
    static OLD: RefCell<Option<Note>> = const {RefCell::new(None)};
    static SOURCE: RefCell<Option<Rc<ReaderExcerpt>>> = const {RefCell::new(None)};
    static ITEMS: RefCell<Vec<Note>> = const {RefCell::new(Vec::new())};
    static LOAD: Cell<u64> = const {Cell::new(0)};
    static OPEN_SOURCE: Cell<u64> = const {Cell::new(0)};
}

pub(super) fn cancel_open() {
    OPEN_SOURCE.set(OPEN_SOURCE.get().wrapping_add(1));
}

fn edited() {
    cancel_open();
    EDIT.set(EDIT.get().wrapping_add(1));
}

pub fn capture() -> Draft {
    Draft {
        session: SESSION.get(),
        edit: EDIT.get(),
        old: OLD.with_borrow(Clone::clone),
        source: SOURCE.with_borrow(Clone::clone),
        scope: value("exp-scope"),
        title: value("exp-title"),
        summary: value("exp-summary"),
        tags: value("exp-tags"),
        open: !el("experience-form").class_list().contains("hidden"),
    }
}
pub fn restore(draft: Draft) {
    EDIT.set(draft.edit);
    if draft.session == 0 {
        NEXT_SESSION.set(NEXT_SESSION.get() + 1);
        SESSION.set(NEXT_SESSION.get());
    } else {
        SESSION.set(draft.session);
    }
    let editing = draft.old.is_some();
    let clipping = draft.source.is_some();
    let citation = draft
        .source
        .as_ref()
        .map(|s| s.citation())
        .unwrap_or_default();
    text("exp-citation", &citation);
    text(
        "exp-excerpt",
        draft.source.as_ref().map_or("", |s| &s.excerpt),
    );
    el("exp-excerpt").set_scroll_top(0);
    hide("exp-source", !clipping);
    text(
        "exp-summary-label",
        if clipping {
            "批注（选填）"
        } else {
            "内容"
        },
    );
    attr(
        &el("exp-summary"),
        "placeholder",
        if clipping {
            "写下想法，保存时会一并保留原文…"
        } else {
            "输入笔记内容…"
        },
    );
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
    let saving =
        SAVING.with_borrow(|pending| pending.as_ref().is_some_and(|s| s.session == SESSION.get()));
    disable("exp-scope", editing || clipping || saving);
    text(
        "exp-heading",
        if clipping {
            "摘录笔记"
        } else if editing {
            "编辑笔记"
        } else {
            "添加笔记"
        },
    );
    OLD.set(draft.old);
    SOURCE.set(draft.source);
    panel("experience-form", draft.open);
}

/// Transfer the reviewed text synchronously. No request can replace the editor
/// or change the selected workspace between the guard and the transfer.
pub fn from_reader(source: ReaderExcerpt) {
    if projects::current().is_none_or(|p| p.instance_id != source.instance_id) {
        return warn("工作区已更换，请重新打开论文。");
    }
    let current = capture();
    if !current.can_receive_excerpt() || el("btn-save-experience").has_attribute("disabled") {
        task(async move {
            let dialog = Dialog::new("已有笔记正在编辑");
            dialog
                .body
                .set_text_content(Some("请先保存或取消当前笔记，再摘录原文。"));
            if dialog.show("查看笔记", false).await
                && projects::current().is_some_and(|p| p.instance_id == source.instance_id)
                && current == capture()
            {
                crate::reader::close();
                crate::nav::go("experiences", "");
                let _ = el("exp-summary").focus();
            }
            Ok(())
        });
        return;
    }
    let title = format!(
        "{} · 第 {} 页",
        source.title.chars().take(230).collect::<String>(),
        source.page
    );
    restore(Draft {
        title,
        scope: "workspace".into(),
        source: Some(Rc::new(source)),
        open: true,
        ..Default::default()
    });
    crate::reader::close();
    crate::nav::go("experiences", "");
    let _ = el("exp-summary").focus();
}
pub fn clear() {
    LOAD.set(LOAD.get() + 1);
    ITEMS.with_borrow_mut(Vec::clear);
    set("exp-filter", "");
    render();
}

fn render() {
    cancel_open();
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
                ("source-experience", "原文"),
                ("edit-experience", "编辑"),
                ("delete-experience", "删除"),
            ] {
                if op == "source-experience" && !note.has_source {
                    continue;
                }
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
    let notes: Vec<Note> = serde_json::from_value(data?).map_err(|_| "无法读取笔记列表。")?;
    // Keep the existing buttons alive across pointer-down and pointer-up
    // when the list only confirms a receipt we have already displayed.
    if ITEMS.with_borrow(|items| *items != notes) {
        ITEMS.set(notes);
        render();
    }
    Ok(())
}

async fn edit(note: Option<Note>) -> Ui {
    cancel_open();
    let p = projects::active()?;
    let current = capture();
    if current.same_revision(note.as_ref()) {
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
    let mut body = json!({
        "scope": draft.scope,
        "title": draft.title.trim(),
        "summary": draft.summary.trim(),
        "confirm": true,
    });
    if let Some(source) = draft.source.as_deref() {
        if p.instance_id != source.instance_id {
            return Err("工作区已更换，无法在此保存原文摘录。".into());
        }
        body["source"] = json!(source);
    }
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
    // A pending create already belongs to one scope. Keep editing enabled
    // without allowing the same draft to become a second, shared create.
    SAVING.set(Some(PendingSave {
        session: draft.session,
        deleted: Vec::new(),
    }));
    disable("exp-scope", true);
    let result = api::request_scoped(method, &p.path(&path), Some(&body), &p.instance_id).await;
    let pending = SAVING.take();
    if SESSION.get() == draft.session {
        disable("exp-scope", draft.old.is_some() || draft.source.is_some());
    }
    let reply = match result {
        Ok(reply) => reply,
        Err(err) => return recover_conflict(&p, &draft, err).await,
    };
    let saved: Note =
        serde_json::from_value(reply).map_err(|_| "请刷新笔记列表，核对保存结果。")?;
    if !draft.accepts(&saved) {
        return Err("未能核对保存结果，草稿已保留。请刷新笔记列表后核对。".into());
    }
    if pending.is_some_and(|s| s.deleted.contains(&saved.id)) {
        // A later delete wins. Only dismiss the exact submitted draft.
        // Never rebase subsequent typing onto a deleted revision.
        if p.is_current() {
            if capture() == draft {
                restore(Draft::default());
            }
        } else {
            projects::update_parked_note(&p.instance_id, |latest| {
                if *latest == draft {
                    *latest = Draft::default();
                }
            });
        }
        return Ok(());
    }
    if !p.is_current() {
        projects::update_parked_note(&p.instance_id, |latest| latest.acknowledge(&draft, saved));
        return Ok(());
    }
    // View, Edit and Export must see the acknowledged revision immediately.
    if ITEMS.with_borrow_mut(|items| saved.apply_receipt(items)) {
        render();
    }
    let mut latest = capture();
    latest.acknowledge(&draft, saved);
    if !latest.open
        || (draft.source.is_some() && latest.session == draft.session && latest.source.is_none())
    {
        restore(latest);
    } else if latest.old.is_some() {
        OLD.set(latest.old);
        disable("exp-scope", true);
        text("exp-heading", "编辑笔记");
    }
    p.after_write("笔记已保存", None, refresh()).await
}

async fn recover_conflict(p: &projects::Project, submitted: &Draft, error: JsValue) -> Ui {
    if !p.is_current() {
        return Ok(());
    }
    let (title, message) = if submitted.old.is_some() && api::Problem::NoteConflict.matches(&error)
    {
        (
            "原笔记已修改或删除",
            "可将这次编辑转为新的工作区草稿，核对后另存。原笔记保持不变。",
        )
    } else if submitted.source.is_some() && api::Problem::ExcerptConflict.matches(&error) {
        (
            "原文已变化",
            "可将题名、摘录和批注转为普通工作区草稿。请核对原文后再保存。",
        )
    } else {
        return Err(error);
    };
    let current = capture();
    if !current.open || current.session != submitted.session || crate::nav::page() != "experiences"
    {
        return Ok(());
    }
    let dialog = Dialog::new(title);
    dialog.body.set_text_content(Some(message));
    if dialog.show("转为新草稿", false).await && p.is_current() && current == capture() {
        restore(current.private_copy());
        let _ = el("exp-title").focus();
        notify("已转为工作区草稿，尚未保存。");
        refresh().await?;
    }
    Ok(())
}

async fn suggest() -> Ui {
    let p = projects::active()?;
    let old = capture();
    let content = old.content();
    if content.trim().is_empty() {
        let _ = el("exp-summary").focus();
        return Err("请先填写内容。".into());
    }
    let data = p
        .request(
            "POST",
            "experiences/suggest",
            Some(&json!({"summary":content})),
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
        edited();
    }
    Ok(())
}
async fn open_source(p: &projects::Project, note: &Note) -> Ui {
    let request = OPEN_SOURCE.get();
    let path = format!(
        "experiences/{}/source?revision={}&include_page=true",
        encode(&note.id),
        note.revision
    );
    let result = p.request("GET", &path, None).await;
    // A click on another row, an edit, navigation or a fresh list supersedes
    // this request, even when the user returns to the same workspace.
    if !p.is_current()
        || request != OPEN_SOURCE.get()
        || crate::nav::page() != "experiences"
        || !query("dialog[open]").is_empty()
    {
        return Ok(());
    }
    match result {
        Ok(reply) => {
            let source = serde_json::from_value(reply).map_err(|_| "无法读取摘录位置。")?;
            crate::reader::open_source(source)
        }
        Err(error)
            if api::Problem::NoteConflict.matches(&error)
                || api::Problem::ExcerptConflict.matches(&error) =>
        {
            refresh().await?;
            if p.is_current() && crate::nav::page() == "experiences" {
                warn("笔记或原文已变化，请核对最新笔记。");
            }
            Ok(())
        }
        Err(error) => Err(error),
    }
}

async fn interact(action: String, id: String) -> Ui {
    cancel_open();
    let p = projects::active()?;
    let Some(note) = ITEMS.with_borrow(|rows| rows.iter().find(|n| n.id == id).cloned()) else {
        return Ok(());
    };
    match action.as_str() {
        "source-experience" if note.has_source && note.scope == "workspace" => {
            return open_source(&p, &note).await;
        }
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
            SAVING.with_borrow_mut(|pending| {
                if let Some(save) = pending {
                    save.deleted.push(id.clone());
                }
            });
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
            ITEMS.with_borrow_mut(|items| items.retain(|n| n.id != id));
            render();
            p.after_write("笔记已删除", None, refresh()).await?;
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
    // Typing and then undoing an edit still owns the current editor. An
    // older receipt may update its base revision, but must not close it.
    for id in ["exp-title", "exp-summary", "exp-tags"] {
        on(id, "input", |_| edited())?;
    }
    on("exp-scope", "change", |_| edited())?;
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
