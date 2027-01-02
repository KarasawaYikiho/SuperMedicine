use crate::{dom::*, projects, statistics};
use std::cell::{Cell, RefCell};
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlDialogElement, KeyboardEvent};

const DRAWER_LAYOUT: &str = "(max-width: 900px)";

thread_local! {
    static PAGE: RefCell<String> = RefCell::new("dashboard".to_owned());
    static INDEX: Cell<usize> = const { Cell::new(0) };
}
pub fn page() -> String {
    PAGE.with_borrow(Clone::clone)
}
fn drawer(open: bool) {
    let was_open = el("drawer-menu").class_list().contains("open");
    class(&el("drawer-menu"), "open", open);
    class(&el("drawer-overlay"), "active", open);
    attr(
        &el("hamburger-btn"),
        "aria-expanded",
        if open { "true" } else { "false" },
    );
    let mobile = compact();
    flag(&el("drawer-menu"), "inert", !open && mobile);
    for node in query("body > header, body > .skip, #main") {
        flag(&node, "inert", open && mobile);
    }
    if open {
        let _ = el("drawer-close-btn").focus();
    } else if was_open && mobile {
        let _ = el("hamburger-btn").focus();
    }
}

fn drawer_tab(key: &KeyboardEvent) {
    let controls = query(
        "#drawer-menu button:enabled:not([hidden]), #drawer-menu select:enabled, #drawer-menu a[href]",
    );
    let (Some(first), Some(last), Some(active)) = (
        controls.first(),
        controls.last(),
        document().active_element(),
    ) else {
        return;
    };
    let (edge, next) = if key.shift_key() {
        (first, last)
    } else {
        (last, first)
    };
    if &active == edge {
        key.prevent_default();
        let _ = next.unchecked_ref::<web_sys::HtmlElement>().focus();
    }
}
fn compact() -> bool {
    window()
        .match_media(DRAWER_LAYOUT)
        .ok()
        .flatten()
        .is_some_and(|m| m.matches())
}
pub fn close_drawer() {
    drawer(false);
}

fn focus_navigation() {
    if compact() {
        let _ = el("hamburger-btn").focus();
    } else if let Some(active) = query(".drawer-nav [aria-current=page]").first() {
        let _ = active.unchecked_ref::<web_sys::HtmlElement>().focus();
    }
}

fn resize_drawer(mobile: bool, active: Option<Element>) {
    // Capture the old focus before making the collapsed drawer inert.
    let losing_focus = active.is_some_and(|active| {
        if mobile {
            el("drawer-menu").contains(Some(&active))
        } else {
            matches!(active.id().as_str(), "drawer-close-btn" | "hamburger-btn")
        }
    });
    close_drawer();
    if losing_focus {
        focus_navigation();
    }
}

pub fn settings(name: &str) {
    let name = if crate::access::required() {
        "appearance"
    } else {
        name
    };
    for button in query("[data-settings]") {
        let key = data(&button, "settings");
        let active = key == name;
        attr(
            &button,
            "aria-pressed",
            if active { "true" } else { "false" },
        );
        hide(&format!("settings-{key}"), !active);
    }
    if name != "models" {
        clear_key();
    }
}
fn clear_key() {
    crate::system::clear_credentials();
}
pub fn go(page: &str, start: &str) {
    crate::notes::cancel_open();
    if crate::access::required() && matches!(page, "logs" | "diagnose") {
        return;
    }
    if page == "statistics" {
        close_drawer();
        if statistics::show().is_err() {
            warn("暂时无法打开统计工作台。");
        }
        return;
    }
    if start == "import" && projects::count() == 0 {
        return go("workspaces", "create");
    }
    let Some(section) = document().get_element_by_id(&format!("tab-{page}")) else {
        return;
    };
    if page != "settings" {
        clear_key();
    }
    for btn in query(".drawer-nav [data-tab]") {
        let active = data(&btn, "tab") == page;
        class(&btn, "active", active);
        if active {
            attr(&btn, "aria-current", "page");
            let label = btn.text_content().unwrap_or_default();
            text("current-page", &label);
            document().set_title(&format!("{label} · SuperMedicine"));
        } else {
            let _ = btn.remove_attribute("aria-current");
        }
    }
    for tab in query(".tab-content.active") {
        class(&tab, "active", false);
    }
    class(&section, "active", true);
    PAGE.set(page.to_owned());
    close_drawer();
    flag(&el("chat-options"), "open", false);
    let _ = el("main").focus();
    window().scroll_to_with_x_and_y(0.0, 0.0);
    if page == "settings" && ["permissions", "models", "general", "appearance"].contains(&start) {
        settings(start);
    }
    crate::refresh_page(page);
    match start {
        "create" => {
            panel("workspace-form", true);
            let _ = el("ws-id").focus();
        }
        "import" if projects::current().is_some() => {
            panel("paper-form", true);
            let _ = el("paper-file").focus();
        }
        "import" => {
            notify("请选择要导入的工作区。");
            let _ = el("paper-ws-select").focus();
        }
        _ => {}
    }
}

fn finder() -> HtmlDialogElement {
    el("finder").unchecked_into()
}
fn render_options() {
    let list = reset("finder-options");
    let query_text = value("navigation-search").trim().to_lowercase();
    let mut items = vec![
        (
            "新建工作区".to_owned(),
            "workspaces".to_owned(),
            "create".to_owned(),
        ),
        (
            "导入论文".to_owned(),
            "papers".to_owned(),
            "import".to_owned(),
        ),
        (
            "模型服务 · BaseURL".to_owned(),
            "settings".to_owned(),
            "models".to_owned(),
        ),
        (
            "主题与背景".to_owned(),
            "settings".to_owned(),
            "appearance".to_owned(),
        ),
    ];
    if crate::access::required() {
        items.retain(|(_, _, start)| start != "models");
    }
    for item in query(".drawer-nav [data-tab]:not([hidden]), #open-statistics") {
        let page = if item.id() == "open-statistics" {
            "statistics".to_owned()
        } else {
            data(&item, "tab")
        };
        items.push((item.text_content().unwrap_or_default(), page, String::new()));
    }
    for (label, page, start) in items {
        if !format!("{label} {page} {start}")
            .to_lowercase()
            .contains(&query_text)
        {
            continue;
        }
        let btn = button(&list, "navigate", &label);
        btn.set_class_name("");
        attr(&btn, "data-go", &page);
        attr(&btn, "data-start", &start);
    }
    if list.child_element_count() == 0 {
        child(&list, "p", "empty-state", "没有匹配的操作");
    }
    focus_option(0);
}
fn focus_option(index: usize) {
    INDEX.set(index);
    for (i, btn) in query("#finder-options button").iter().enumerate() {
        class(btn, "selected", i == index);
        if i == index {
            let opts = web_sys::ScrollIntoViewOptions::new();
            opts.set_block(web_sys::ScrollLogicalPosition::Nearest);
            btn.scroll_into_view_with_scroll_into_view_options(&opts);
        }
    }
}
fn open_finder() {
    if document()
        .query_selector("dialog[open]")
        .ok()
        .flatten()
        .is_some()
    {
        return;
    }
    close_drawer();
    set("navigation-search", "");
    render_options();
    let _ = finder().show_modal();
    let _ = el("navigation-search").focus();
}
fn shortcut(key: KeyboardEvent) {
    if key.is_composing() || key.key_code() == 229 || key.default_prevented() {
        return;
    }
    let command = key.ctrl_key() || key.meta_key();
    if command && key.key().eq_ignore_ascii_case("k") {
        key.prevent_default();
        open_finder();
        return;
    }
    if !finder().open() && !query("dialog[open]").is_empty() {
        return;
    }
    if finder().open() {
        let matches = query("#finder-options button");
        if matches.is_empty() {
            return;
        }
        let active = INDEX.get().min(matches.len() - 1);
        let on_result = target(&key, "#finder-options button").is_some();
        let next = match key.key().as_str() {
            "ArrowDown" => (active + 1) % matches.len(),
            "ArrowUp" => (active + matches.len() - 1) % matches.len(),
            "Enter" => {
                key.prevent_default();
                let btn = &matches[active];
                finder().close();
                go(&data(btn, "go"), &data(btn, "start"));
                return;
            }
            _ => return,
        };
        key.prevent_default();
        if on_result {
            let _ = matches[next]
                .unchecked_ref::<web_sys::HtmlElement>()
                .focus();
        } else {
            focus_option(next);
        }
    } else if el("drawer-menu").class_list().contains("open") && key.key() == "Tab" {
        drawer_tab(&key);
    } else if key.key() == "Escape" && el("drawer-menu").class_list().contains("open") {
        close_drawer();
    } else if key.key() == "Escape" {
        if let Some(item) = ["chat-options", "connection"]
            .into_iter()
            .find(|id| el(id).has_attribute("open"))
        {
            flag(&el(item), "open", false);
            key.prevent_default();
            if let Ok(Some(summary)) = el(item).query_selector(":scope > summary") {
                let _ = summary.unchecked_ref::<web_sys::HtmlElement>().focus();
            }
        } else if page() == "chat" && !el("cancel-chat").hidden() {
            el("cancel-chat").click();
        }
    } else if command && !key.alt_key() && !key.shift_key() {
        if key.key().eq_ignore_ascii_case("q") {
            key.prevent_default();
            if !key.repeat() {
                task(crate::lifecycle::quit());
            }
        } else if let Ok(i @ 1..=9) = key.key().parse::<usize>()
            && let Some(tab) = query(".drawer-nav .tab-btn:not([hidden])").get(i - 1)
        {
            key.prevent_default();
            tab.unchecked_ref::<web_sys::HtmlElement>().click();
        }
    } else if key.key() == "F11" {
        key.prevent_default();
        if document().fullscreen_element().is_some() {
            document().exit_fullscreen();
        } else if let Some(root) = document().document_element() {
            let _ = root.request_fullscreen();
        }
    }
}

fn contours() -> Ui {
    let svg = document()
        .get_element_by_id("contours")
        .ok_or("缺少总览图。")?;
    for layer in 0..42 {
        let path = document().create_element_ns(Some("http://www.w3.org/2000/svg"), "path")?;
        let z = f64::from(layer) / 41.;
        let mut points = String::new();
        for x in (0..=445).step_by(3) {
            let xf = f64::from(x);
            let hill = (-((xf - 203. - 116. * z) / (57. + 21. * z)).powi(2)).exp();
            let wave = 25. * (xf / 50. - z * 4.8).sin();
            let y = 121. + z * 112. + wave - hill * (98. + 42. * (z * std::f64::consts::PI).sin());
            points.push_str(&format!("{}{x} {y:.1}", if x == 0 { 'M' } else { 'L' }));
        }
        attr(&path, "d", &points);
        attr(&path, "opacity", &format!("{:.2}", 0.32 + 0.6 * z));
        svg.append_child(&path)?;
    }
    Ok(())
}
pub fn mount() -> Ui {
    if crate::access::required() {
        for item in query(
            "[data-tab=logs], [data-tab=diagnose], [data-go=diagnose], [data-start=models], #tab-settings > .settings-tabs",
        ) {
            flag(&item, "hidden", true);
        }
        settings("appearance");
    }
    contours()?;
    close_drawer();
    attr(&el("navigation-search"), "autocomplete", "off");
    if let Some(btn) = document().query_selector(".drawer-nav [data-tab=dashboard]")? {
        attr(&btn, "aria-current", "page");
    }
    click("hamburger-btn", || {
        drawer(!el("drawer-menu").class_list().contains("open"))
    })?;
    click("drawer-close-btn", close_drawer)?;
    click("drawer-overlay", close_drawer)?;
    on_layout_change(DRAWER_LAYOUT, resize_drawer)?;
    on("statistics-dialog", "close", |_| {
        // When the launcher became inert, Chromium can leave focus on the
        // shadow host until after the dialog's close event.
        if document().active_element().is_some_and(|active| {
            active.tag_name() == "BODY" || el("statistics-dialog").contains(Some(&active))
        }) && query("dialog[open]").is_empty()
        {
            focus_navigation();
        }
    })?;
    click("open-finder", open_finder)?;
    on("navigation-search", "input", |_| render_options())?;
    on("finder-options", "focusin", |event| {
        if let Some(button) = target(&event, "#finder-options button")
            && let Some(index) = query("#finder-options button")
                .iter()
                .position(|b| *b == button)
        {
            focus_option(index);
        }
    })?;
    listen(&document(), "keydown", |event| {
        if let Ok(key) = event.dyn_into::<KeyboardEvent>() {
            shortcut(key);
        }
    })?;
    for name in ["pointerdown", "focusin"] {
        listen(&document(), name, |event| {
            // A confirmation dialog temporarily owns focus. Keep its launcher
            // visible so the browser can restore focus when it is cancelled.
            if target(&event, "dialog.app-dialog[open]").is_some() {
                return;
            }
            for id in ["chat-options", "connection"] {
                if el(id).has_attribute("open") && target(&event, &format!("#{id}")).is_none() {
                    flag(&el(id), "open", false);
                }
            }
        })?;
    }
    listen(&document(), "click", |event| {
        if let Some(node) = target(&event, ".toast") {
            node.remove();
            return;
        }
        if let Some(node) = target(&event, "[data-tab],[data-go],[data-settings]") {
            if finder().open() {
                finder().close();
            }
            if node.has_attribute("data-settings") {
                settings(&data(&node, "settings"));
                crate::system::refresh("settings");
                return;
            }
            let page = if node.has_attribute("data-tab") {
                data(&node, "tab")
            } else {
                data(&node, "go")
            };
            go(&page, &data(&node, "start"));
        }
    })
}
