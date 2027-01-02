use super::{
    Result, document,
    theme::{self, Theme},
};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Document, Element, HtmlElement, HtmlInputElement, HtmlSelectElement};

fn field<T: JsCast>(doc: &Document, id: &str) -> Result<T> {
    doc.get_element_by_id(id)
        .and_then(|e| e.dyn_into().ok())
        .ok_or(JsValue::NULL)
}
fn status_line(doc: &Document, text: &str) -> bool {
    let Some(el) = doc.get_element_by_id("appearance-status") else {
        return false;
    };
    el.set_text_content(Some(text));
    true
}
pub(super) fn status(text: &str) {
    if !document().is_ok_and(|doc| status_line(&doc, text)) && !text.is_empty() {
        crate::notify(text);
    }
}
fn controls(doc: &Document, theme: &Theme, dark: bool, base: &str) -> Result<()> {
    let Some(mode) = doc.get_element_by_id("appearance-mode") else {
        return Ok(());
    };
    mode.dyn_into::<HtmlSelectElement>()?.set_value(&theme.mode);
    for (key, active) in [
        ("appearance-glass", theme.glass),
        ("appearance-motion", theme.motion),
        ("appearance-fold", theme.fold),
    ] {
        field::<HtmlInputElement>(doc, key)?.set_checked(active);
    }
    let default_accent = if dark { "#7ad7be" } else { "#10685e" };
    field::<HtmlInputElement>(doc, "appearance-accent")?.set_value(if theme.accent.is_empty() {
        default_accent
    } else {
        &theme.accent
    });
    field::<HtmlInputElement>(doc, "appearance-background")?.set_value(
        if theme.background.is_empty() {
            base
        } else {
            &theme.background
        },
    );
    field::<HtmlElement>(doc, "appearance-auto")?.set_hidden(theme.background.is_empty());
    field::<HtmlElement>(doc, "appearance-custom")?
        .set_hidden(theme.background.is_empty() && theme.image.is_empty());
    field::<HtmlElement>(doc, "appearance-remove")?.set_hidden(theme.image.is_empty());
    field::<Element>(doc, "appearance-choose")?.set_text_content(Some(if theme.image.is_empty() {
        "选择图片"
    } else {
        "更换图片"
    }));
    let value = format!("{}%", theme.opacity);
    let slider = field::<HtmlInputElement>(doc, "appearance-opacity")?;
    slider.set_value(&theme.opacity.to_string());
    slider.set_attribute("aria-valuetext", &value)?;
    field::<Element>(doc, "appearance-value")?.set_text_content(Some(&value));
    let choices = doc.query_selector_all("button[data-accent]")?;
    for i in 0..choices.length() {
        let Some(button) = choices
            .item(i)
            .and_then(|n| n.dyn_into::<HtmlElement>().ok())
        else {
            continue;
        };
        let code = button.get_attribute("data-accent").unwrap_or_default();
        let display = if theme::color(&code) {
            code.as_str()
        } else {
            "#10685e"
        };
        button.style().set_property("background-color", display)?;
        button.set_attribute(
            "aria-pressed",
            if code.eq_ignore_ascii_case(&theme.accent) {
                "true"
            } else {
                "false"
            },
        )?;
    }
    Ok(())
}

pub(super) fn apply(theme: &Theme, system_dark: bool, update_image: bool) -> Result<()> {
    let doc = document()?;
    let root = doc
        .document_element()
        .ok_or(JsValue::NULL)?
        .dyn_into::<HtmlElement>()?;
    let dark = theme.dark(system_dark);
    let base = if dark { "#101717" } else { "#f7f8f8" };
    let custom = !theme.background.is_empty() || !theme.image.is_empty();
    root.set_attribute("data-theme", if dark { "dark" } else { "light" })?;
    for (key, enabled) in [
        ("data-solid", !theme.glass),
        ("data-still", !theme.motion),
        ("data-expanded", !theme.fold),
        ("data-wall", custom && theme.opacity > 0),
    ] {
        root.toggle_attribute_with_force(key, enabled)?;
    }
    let style = root.style();
    let colors = theme::palette(dark, &theme.accent);
    for (i, key) in theme::TOKENS.iter().enumerate() {
        if let Some(ref values) = colors {
            style.set_property(key, &values[i])?;
        } else {
            style.remove_property(key)?;
        }
    }
    style.set_property(
        "--wall-base",
        if theme.background.is_empty() {
            "var(--bg)"
        } else {
            &theme.background
        },
    )?;
    if update_image {
        if theme.image.is_empty() {
            style.set_property("--wall-image", "none")?;
        } else {
            style.set_property("--wall-image", &format!("url(\"{}\")", theme.image))?;
        }
    }
    style.set_property(
        "--wall-opacity",
        &(f64::from(theme.opacity) / 100.0).to_string(),
    )?;
    if let Some(meta) = doc.query_selector("meta[name=\"theme-color\"]")? {
        meta.set_attribute("content", base)?;
    }
    if let Some(toggle) = doc.get_element_by_id("theme-switch") {
        let label = if dark {
            "切换到浅色主题"
        } else {
            "切换到深色主题"
        };
        toggle.set_attribute("aria-label", label)?;
        toggle.set_attribute("title", label)?;
    }
    controls(&doc, theme, dark, base)
}
