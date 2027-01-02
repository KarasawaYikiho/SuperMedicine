//! Standalone and embedded statistics use one compiled template and the same
//! explicitly submitted workflow. The dialog survives Escape.
mod data;
mod figures;
mod input;
#[path = "../../../shared/statistical_json.rs"]
pub(crate) mod numeric_json;
mod results;
#[path = "../../../src/figure/table.rs"]
mod table;
#[cfg(test)]
mod tests;
mod workspace;

use data::{Method, Table};
use results::Download;
use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::HashMap,
    rc::Rc,
};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    Document, DomParser, Element, Event, HtmlDialogElement, HtmlElement, HtmlInputElement,
    HtmlSelectElement, HtmlTextAreaElement, ShadowRootInit, ShadowRootMode, SupportedType,
};
use workspace::Workbench;

thread_local! {
    static WORKBENCH: OnceCell<Workbench> = const { OnceCell::new() };
}

#[derive(Default)]
struct Mapping {
    action: Option<&'static str>,
    width: usize,
    names: Option<Vec<String>>,
    selections: HashMap<&'static str, Vec<usize>>,
    layouts: HashMap<&'static str, String>,
}

type Handler = Closure<dyn FnMut(Event)>;

struct View {
    root: Element,
    handlers: RefCell<Vec<Handler>>,
    revision: Cell<u64>,
    preview_id: Cell<u64>,
    import_id: Cell<u64>,
    importing: Cell<bool>,
    imported: RefCell<String>,
    mapping: RefCell<Mapping>,
    table: RefCell<Option<Table>>,
    download: RefCell<Option<Download>>,
    inspected: RefCell<Option<serde_json::Value>>,
    inspection_id: Cell<u64>,
}

fn document() -> Result<Document, JsValue> {
    web_sys::window()
        .and_then(|w| w.document())
        .ok_or_else(|| "无法打开统计工作台。".into())
}

// Only static tag and attribute names are used. File names, headings, preview
// values and results are text nodes, never parsed as markup.
fn add(parent: &Element, tag: &str, text: &str) -> HtmlElement {
    let child = parent
        .owner_document()
        .expect("attached template")
        .create_element(tag)
        .expect("static HTML tag");
    if !text.is_empty() {
        child.set_text_content(Some(text));
    }
    parent
        .append_child(&child)
        .expect("valid template container");
    child.unchecked_into()
}
fn attr(el: &Element, name: &str, value: &str) {
    el.set_attribute(name, value).expect("static attribute");
}
fn toggle(el: &Element, name: &str, on: bool) {
    if on {
        attr(el, name, "")
    } else {
        let _ = el.remove_attribute(name);
    }
}
fn all(root: &Element, selector: &str) -> Vec<HtmlElement> {
    let list = root.query_selector_all(selector).expect("static selector");
    (0..list.length())
        .filter_map(|i| list.item(i))
        .map(JsCast::unchecked_into)
        .collect()
}
fn bind(el: &Element, event: &str, callback: impl FnMut(Event) + 'static) -> Result<(), JsValue> {
    let handler = Closure::<dyn FnMut(Event)>::new(callback);
    el.add_event_listener_with_callback(event, handler.as_ref().unchecked_ref())?;
    // Only registered once per application lifetime, never on rebuilt controls.
    handler.forget();
    Ok(())
}

fn embed(doc: &Document) -> Result<(Element, HtmlDialogElement), JsValue> {
    let template = DomParser::new()?.parse_from_string(
        include_str!("../../assets/statistics.html"),
        SupportedType::TextHtml,
    )?;
    let root = template
        .query_selector("body > .study")?
        .ok_or("统计页面加载失败。")?;
    let bar = template
        .query_selector("body > .stats-bar")?
        .ok_or("统计页面加载失败。")?;
    let back = bar.query_selector("a")?.ok_or("统计页面加载失败。")?;
    if crate::access::required()
        && let Some(label) = bar.query_selector("span")?
    {
        label.set_text_content(Some("服务端计算"));
    }
    let dialog = doc
        .create_element("dialog")?
        .dyn_into::<HtmlDialogElement>()?;
    dialog.set_id("statistics-dialog");
    attr(&dialog, "aria-label", "统计与绘图");
    let host = add(&dialog, "div", "");
    let shadow = host.attach_shadow(&ShadowRootInit::new(ShadowRootMode::Open))?;
    let style = doc.create_element("link")?;
    attr(&style, "rel", "stylesheet");
    attr(&style, "href", "/static/statistics.css");
    shadow.append_child(&style)?;
    shadow.append_child(&bar)?;
    shadow.append_child(&root)?;
    let close = dialog.clone();
    bind(&back, "click", move |ev| {
        ev.prevent_default();
        close.close();
    })?;
    doc.body().ok_or("页面尚未就绪。")?.append_child(&dialog)?;
    Ok((root, dialog))
}

pub fn mount() -> Result<(), JsValue> {
    if WORKBENCH.with(|slot| slot.get().is_some()) {
        return Ok(());
    }
    let doc = document()?;
    let (root, dialog) = if let Some(root) = doc.query_selector("body > .study")? {
        (root, None)
    } else {
        if doc.get_element_by_id("open-statistics").is_none() {
            return Ok(());
        }
        let (root, dialog) = embed(&doc)?;
        // Both the navigation rail and the tools page open the same instance.
        // A new document would lose the in-memory login and workspace drafts.
        let body = doc.body().ok_or("页面尚未就绪。")?;
        for open in all(&body, "a[href='/statistics']") {
            bind(&open, "click", |event| {
                if event.dyn_ref::<web_sys::MouseEvent>().is_some_and(|mouse| {
                    mouse.ctrl_key() || mouse.meta_key() || mouse.shift_key() || mouse.alt_key()
                }) {
                    return;
                }
                event.prevent_default();
                crate::nav::go("statistics", "");
            })?;
        }
        (root, Some(dialog))
    };
    if crate::access::required()
        && let Some(help) = root.query_selector(".lede")?
    {
        help.set_text_content(Some("点击“开始计算”会将分析数据发送至服务器。请确认数据可以上传，并核对分析条件。结果需手动导出。"));
    }
    let workbench = Workbench::new(root, dialog)?;
    WORKBENCH.with(|slot| {
        let _ = slot.set(workbench);
    });
    Ok(())
}

pub use workspace::{has_input, retire, show, workspace_changed};

impl View {
    fn new(root: Element) -> Result<Rc<Self>, JsValue> {
        let view = Rc::new(Self {
            root,
            handlers: RefCell::default(),
            revision: Cell::new(0),
            preview_id: Cell::new(0),
            import_id: Cell::new(0),
            importing: Cell::new(false),
            imported: RefCell::default(),
            mapping: RefCell::default(),
            table: RefCell::default(),
            download: RefCell::default(),
            inspected: RefCell::default(),
            inspection_id: Cell::new(0),
        });
        view.bind_controls()?;
        view.update();
        Ok(view)
    }
    fn has_input(&self) -> bool {
        self.importing.get()
            || !self.values().value().trim().is_empty()
            || [
                "title",
                "x-label",
                "y-label",
                "panel-label",
                "figure-caption",
                "inspect-source",
                "inspect-width",
                "inspect-height",
                "inspect-dpi",
                "inspect-label",
            ]
            .iter()
            .any(|id| {
                let field = self.input(id);
                field.value() != field.default_value() || field.matches(":invalid").unwrap_or(false)
            })
    }
    fn el(&self, id: &str) -> HtmlElement {
        self.root
            .query_selector(&format!("#{id}"))
            .expect("static selector")
            .expect("compiled statistics control")
            .unchecked_into()
    }
    fn input(&self, id: &str) -> HtmlInputElement {
        self.el(id).unchecked_into()
    }
    fn select(&self, id: &str) -> HtmlSelectElement {
        self.el(id).unchecked_into()
    }
    fn values(&self) -> HtmlTextAreaElement {
        self.el("values").unchecked_into()
    }
    fn method(&self) -> Method {
        Method::get(&self.select("method").value())
    }
    fn text(&self, id: &str, text: &str) {
        self.el(id).set_text_content(Some(text))
    }
    fn error(&self, msg: &str, focus: bool) {
        self.text("error", msg);
        if focus {
            let _ = self.el("error").focus();
        }
    }
    async fn post(
        &self,
        path: &str,
        body: &serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        // The shared client reads the current workspace header when sending.
        // A file may have finished loading after its owner was detached.
        if !self.root.is_connected() {
            return Err("工作区已切换，请在原工作区重新提交。".into());
        }
        crate::api::post(path, body).await
    }
    fn confirm(&self, message: &str) -> bool {
        self.values().value().trim().is_empty()
            || web_sys::window().is_some_and(|w| w.confirm_with_message(message).unwrap_or(false))
    }
    fn on(
        self: &Rc<Self>,
        id: &str,
        kind: &str,
        f: impl Fn(&Rc<View>, Event) + 'static,
    ) -> Result<(), JsValue> {
        let weak = Rc::downgrade(self);
        let handler = Handler::new(move |event| {
            if let Some(view) = weak.upgrade() {
                f(&view, event);
            }
        });
        self.el(id)
            .add_event_listener_with_callback(kind, handler.as_ref().unchecked_ref())?;
        self.handlers.borrow_mut().push(handler);
        Ok(())
    }
    fn bind_controls(self: &Rc<Self>) -> Result<(), JsValue> {
        self.bind_figures()?;
        self.on("method", "change", |v, _| {
            v.select("layout").set_value(
                v.mapping
                    .borrow()
                    .layouts
                    .get(v.method().action)
                    .map_or("auto", String::as_str),
            );
            v.update();
        })?;
        self.on("layout", "change", |v, _| {
            v.mapping
                .borrow_mut()
                .layouts
                .insert(v.method().action, v.select("layout").value());
            v.update();
        })?;
        for id in ["header", "delimiter"] {
            self.on(id, "change", |v, _| v.update())?;
        }
        self.on("mapping", "change", |v, _| {
            v.invalidate();
            v.reserve_columns();
            if let Some(selected) = v.selected() {
                v.mapping
                    .borrow_mut()
                    .selections
                    .insert(v.method().action, selected);
            }
            if let Some(t) = v.table.borrow().as_ref() {
                v.preview(t)
            }
        })?;
        self.on("figure-options", "input", |v, _| v.invalidate())?;
        self.on("values", "input", |v, _| v.edit())?;
        self.on("example", "click", |v, _| {
            if v.confirm("用示例替换当前输入的数据？") {
                v.replace(v.method().example, "", "auto");
            }
        })?;
        self.on("clear", "click", |v, _| {
            if v.confirm("清空当前数据和计算结果？") {
                v.replace("", "", "auto");
                let _ = v.values().focus();
            }
        })?;
        self.on("import", "click", |v, _| v.input("source").click())?;
        self.on("source", "change", |v, _| v.import())?;
        self.on("sample", "submit", |v, event| {
            event.prevent_default();
            if let Err(error) = v.submit() {
                v.error(&error, true);
            }
        })?;
        self.on("download", "click", |v, _| {
            if v.export().is_err() {
                v.error("导出失败，请检查浏览器的下载权限。", true)
            }
        })
    }
    fn invalidate(&self) {
        self.revision.set(self.revision.get() + 1);
        self.download.take();
        self.el("save-spec").set_hidden(true);
        toggle(&self.el("download"), "disabled", true);
        self.select("export-format").set_disabled(true);
        self.el("export-format").set_hidden(self.method().plot());
        self.el("table-help").set_hidden(true);
        self.text("result-status", "");
        self.text("error", "");
        attr(&self.el("preview"), "open", "");
        self.text("output", "");
        let hint = add(&self.el("output"), "div", "");
        hint.set_class_name("placeholder");
        add(
            &hint,
            "b",
            if self.method().plot() {
                "等待绘图"
            } else {
                "等待计算"
            },
        );
        add(
            &hint,
            "span",
            "请核对列名和观测值。所选列中的空值会提示修正，不会填零或删除整行。",
        );
    }
    fn update(&self) {
        let method = self.method();
        self.text("instructions", method.hint);
        self.el("figure-options").set_hidden(!method.plot());
        self.el("layout-option").set_hidden(!method.grouped());
        self.text(
            "row-layout",
            if method.action == "stats.descriptive" {
                "合并全部数值"
            } else {
                "每行一组"
            },
        );
        self.text("auto-layout", "自动");
        self.values().set_placeholder(method.example);
        self.invalidate();
        if let Err(error) = self.refresh() {
            self.error(&error, false);
        }
    }
    fn submit(self: &Rc<Self>) -> Result<(), String> {
        self.invalidate();
        self.refresh()?;
        let method = self.method();
        let (body, columns) = self.request(method)?;
        if body.to_string().len() > 2 * 1024 * 1024 {
            return Err("计算请求超过 2 MB，请减少数据行数或所选列数。".into());
        }
        self.text("result-status", "正在计算…");
        self.text("output", "");
        let token = self.revision.get();
        let view = Rc::clone(self);
        spawn_local(async move {
            let path = if method.plot() {
                "/api/v1/figure"
            } else {
                "/api/v1/analysis"
            };
            let response = view.post(path, &body).await;
            if token != view.revision.get() {
                return;
            }
            match response.and_then(|data| view.render(method, data, columns)) {
                Ok(download) => {
                    view.download.replace(Some(download));
                    toggle(&view.el("download"), "disabled", false);
                    view.select("export-format").set_disabled(method.plot());
                    toggle(&view.el("preview"), "open", false);
                    view.text("result-status", "计算完成。");
                    let _ = view.el("output-heading").focus();
                }
                Err(error) => {
                    view.text("result-status", "");
                    view.error(&error, true);
                }
            }
        });
        Ok(())
    }
}
