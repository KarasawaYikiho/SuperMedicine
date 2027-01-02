//! Shared root theme for the workspace, reader, and standalone statistics page.
//! The statistics shadow tree inherits its custom properties from this root.
mod picture;
mod storage;
mod theme;
mod view;

use std::{cell::RefCell, collections::VecDeque, rc::Rc};
use theme::{Edit, Theme};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    Document, Element, Event, EventTarget, HtmlInputElement, HtmlSelectElement, MediaQueryList,
    Window,
};

type Result<T> = std::result::Result<T, JsValue>;
fn window() -> Result<Window> {
    web_sys::window().ok_or(JsValue::NULL)
}
fn document() -> Result<Document> {
    window()?.document().ok_or(JsValue::NULL)
}

const READ_FAILED: &str = "无法读取外观。更改仅在本页生效，请重新打开后重试。";

#[derive(Default, PartialEq)]
enum Load {
    #[default]
    Pending,
    Ready,
    Failed,
}

// Reapply early edits over the stored preferences, keeping previews unsaved.
#[derive(Default)]
struct Settings {
    current: Theme,
    load: Load,
    early: Vec<(Edit, bool)>,
    pending: VecDeque<Theme>,
    saved_image: Rc<str>,
}
impl Settings {
    fn edit(&mut self, edit: Edit, commit: bool) {
        self.current.apply(&edit);
        match self.load {
            Load::Pending => self.early.push((edit, commit)),
            Load::Ready if commit => self.pending.push_back(self.current.clone()),
            _ => (),
        }
    }
    fn read_failed(&mut self) {
        // A failed read is distinct from an empty store. Keep local previews
        // but never queue a default snapshot over settings we could not read.
        self.load = Load::Failed;
        self.early.clear();
    }
    fn restore(&mut self, theme: Theme) {
        self.saved_image = theme.image.clone();
        self.current = theme;
        self.load = Load::Ready;
        for (edit, commit) in std::mem::take(&mut self.early) {
            self.edit(edit, commit);
        }
    }
}
#[derive(Default)]
struct State {
    settings: Settings,
    desktop: bool,
    saving: bool,
    generation: u64,
    rendered_image: Option<Rc<str>>,
    scheme: Option<MediaQueryList>,
    listeners: Vec<Subscription>,
}
thread_local! {static STATE:RefCell<State>=RefCell::new(State::default());}
impl State {
    fn system_dark(&self) -> bool {
        self.scheme.as_ref().is_some_and(MediaQueryList::matches)
    }
}
pub fn sync() -> Result<()> {
    let (theme, system_dark, changed) = STATE.with_borrow(|s| {
        let theme = s.settings.current.clone();
        let changed = s
            .rendered_image
            .as_ref()
            .is_none_or(|image| !Rc::ptr_eq(image, &theme.image));
        (theme, s.system_dark(), changed)
    });
    view::apply(&theme, system_dark, changed)?;
    if changed {
        STATE.with_borrow_mut(|s| s.rendered_image = Some(theme.image));
    }
    Ok(())
}

fn schedule() {
    let start = STATE.with_borrow_mut(|s| {
        if s.saving || s.settings.pending.is_empty() {
            return false;
        }
        s.saving = true;
        true
    });
    if start {
        spawn_local(save());
    }
}
async fn save() {
    loop {
        let next = STATE.with_borrow_mut(|s| {
            s.settings
                .pending
                .pop_front()
                .map(|snapshot| (s.desktop, snapshot, s.settings.saved_image.clone()))
        });
        let Some((desktop, snapshot, previous)) = next else {
            STATE.with_borrow_mut(|s| s.saving = false);
            return;
        };
        match storage::write(desktop, &snapshot, &previous).await {
            Ok(()) => STATE.with_borrow_mut(|s| s.settings.saved_image = snapshot.image),
            Err(_) if STATE.with_borrow(|s| s.settings.pending.is_empty()) => {
                view::status("无法保存外观，当前页面仍可使用。")
            }
            Err(_) => (), // A newer queued snapshot retries all fields, including any unsaved image.
        }
    }
}
fn update(edit: Edit, commit: bool) -> Result<()> {
    STATE.with_borrow_mut(|s| s.settings.edit(edit, commit));
    sync()?;
    if commit {
        if STATE.with_borrow(|s| s.settings.load == Load::Failed) {
            view::status(READ_FAILED);
            return Ok(());
        }
        view::status("");
        schedule();
    }
    Ok(())
}
pub fn toggle() -> Result<()> {
    let dark = STATE.with_borrow(|s| s.settings.current.dark(s.system_dark()));
    update(
        Edit::Mode(if dark { "light".into() } else { "dark".into() }),
        true,
    )
}
fn invalidate_image() -> u64 {
    STATE.with_borrow_mut(|s| {
        s.generation = s.generation.wrapping_add(1);
        s.generation
    })
}
fn choose_file(input: &HtmlInputElement) {
    let Some(file) = input.files().and_then(|files| files.get(0)) else {
        return;
    };
    input.set_value("");
    let generation = invalidate_image();
    view::status("正在处理图片…");
    spawn_local(async move {
        let result = picture::read(file).await;
        if STATE.with_borrow(|s| s.generation) != generation {
            return;
        }
        match result {
            Ok(url) => report(update(Edit::Image(Rc::from(url)), true)),
            Err(message) => view::status(message),
        }
    });
}
fn click(target: Element) -> Result<()> {
    let Some(button) = target.closest("button")? else {
        return Ok(());
    };
    match button.id().as_str() {
        "theme-switch" => toggle(),
        "appearance-auto" => update(Edit::Background(String::new()), true),
        "appearance-choose" => {
            if let Some(input) = document()?.get_element_by_id("appearance-file") {
                input.dyn_into::<HtmlInputElement>()?.click();
            }
            Ok(())
        }
        "appearance-remove" => {
            invalidate_image();
            update(Edit::Image(Rc::from("")), true)
        }
        "appearance-reset" => {
            invalidate_image();
            update(Edit::Reset, true)
        }
        _ => {
            if let Some(accent) = button.get_attribute("data-accent") {
                update(Edit::Accent(accent), true)
            } else {
                Ok(())
            }
        }
    }
}
fn dispatch(event: Event) -> Result<()> {
    let Some(target) = event.target().and_then(|e| e.dyn_into::<Element>().ok()) else {
        return Ok(());
    };
    if event.type_() == "click" {
        return click(target);
    }
    let id = target.id();
    if !id.starts_with("appearance-") {
        return Ok(());
    }
    let commit = event.type_() == "change";
    if id == "appearance-mode" {
        return if commit {
            update(
                Edit::Mode(target.dyn_into::<HtmlSelectElement>()?.value()),
                true,
            )
        } else {
            Ok(())
        };
    }
    let Some(input) = target.dyn_ref::<HtmlInputElement>() else {
        return Ok(());
    };
    let edit = match id.as_str() {
        "appearance-accent" => Edit::Accent(input.value()),
        "appearance-background" => Edit::Background(input.value()),
        "appearance-opacity" => Edit::Opacity(input.value().parse().map_err(|_| JsValue::NULL)?),
        "appearance-motion" if commit => Edit::Motion(input.checked()),
        "appearance-glass" if commit => Edit::Glass(input.checked()),
        "appearance-fold" if commit => Edit::Fold(input.checked()),
        "appearance-file" if commit => {
            choose_file(input);
            return Ok(());
        }
        _ => return Ok(()),
    };
    update(edit, commit)
}

struct Subscription {
    target: EventTarget,
    name: &'static str,
    // Opening the hidden file input synchronously dispatches another click.
    // A mutable wasm closure cannot be re-entered until the first one returns.
    listener: Closure<dyn Fn(Event)>,
}
impl Subscription {
    fn new(target: &EventTarget, name: &'static str, run: fn(Event) -> Result<()>) -> Result<Self> {
        let listener =
            Closure::wrap(Box::new(move |event| report(run(event))) as Box<dyn Fn(Event)>);
        target.add_event_listener_with_callback(name, listener.as_ref().unchecked_ref())?;
        Ok(Self {
            target: target.clone(),
            name,
            listener,
        })
    }
}
impl Drop for Subscription {
    fn drop(&mut self) {
        let _ = self
            .target
            .remove_event_listener_with_callback(self.name, self.listener.as_ref().unchecked_ref());
    }
}
fn report(result: Result<()>) {
    if result.is_err() {
        view::status("无法应用外观，请重试。");
    }
}
pub fn mount() -> Result<()> {
    if STATE.with_borrow(|s| !s.listeners.is_empty()) {
        return sync();
    }
    let doc = document()?;
    let desktop = doc
        .document_element()
        .and_then(|el| el.get_attribute("data-desktop"))
        .as_deref()
        == Some("true");
    let scheme = window()?
        .match_media("(prefers-color-scheme: dark)")
        .ok()
        .flatten();
    let mut listeners = Vec::new();
    for name in ["click", "input", "change"] {
        listeners.push(Subscription::new(&doc, name, dispatch)?);
    }
    if let Some(media) = &scheme {
        listeners.push(Subscription::new(media, "change", |_| {
            if STATE.with_borrow(|s| s.settings.current.mode == "system") {
                sync()?;
            }
            Ok(())
        })?);
    }
    STATE.with_borrow_mut(|s| {
        s.desktop = desktop;
        s.scheme = scheme;
        s.listeners = listeners;
    });
    sync()?;
    spawn_local(async move {
        let Ok(theme) = storage::read(desktop).await else {
            STATE.with_borrow_mut(|s| s.settings.read_failed());
            view::status(READ_FAILED);
            return;
        };
        STATE.with_borrow_mut(|s| s.settings.restore(theme));
        report(sync());
        schedule();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_initial_read_never_overwrites_an_unknown_theme_with_defaults() {
        let mut settings = Settings::default();
        settings.edit(Edit::Opacity(27), true);
        settings.read_failed();
        settings.edit(Edit::Mode("dark".into()), true);
        assert_eq!(settings.current.mode, "dark");
        assert_eq!(settings.current.opacity, 27);
        assert!(settings.early.is_empty() && settings.pending.is_empty());
    }

    #[test]
    fn early_interaction_preserves_unrelated_persisted_fields_and_save_order() {
        let mut s = Settings::default();
        s.edit(Edit::Opacity(13), false);
        s.edit(Edit::Opacity(55), true);
        s.edit(Edit::Mode("dark".into()), true);
        assert!(s.pending.is_empty());
        let data = serde_json::json!({"accent":"#325cc4","motion":false,"image":"data:image/jpeg;base64,/9j/2Q=="});
        s.restore(Theme::restore(&data));
        assert_eq!(s.pending.len(), 2);
        assert_eq!(s.pending[0].opacity, 55);
        assert_eq!(s.pending[0].mode, "system");
        assert_eq!(s.pending[1].mode, "dark");
        assert_eq!(s.current.accent, "#325cc4");
        assert!(!s.current.motion);
        assert!(
            s.pending[1]
                .payload(Some(&s.saved_image))
                .get("image")
                .is_none()
        );
    }
}
