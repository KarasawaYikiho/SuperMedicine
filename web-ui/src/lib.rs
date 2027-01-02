//! SuperMedicine's local, shared Web and Desktop renderer.
mod access;
mod activity;
mod api;
mod appearance;
mod artifacts;
mod chat;
mod dialog;
mod dom;
mod lifecycle;
mod markdown;
mod nav;
mod notes;
mod papers;
mod projects;
mod reader;
mod records;
mod statistics;
mod system;
mod tools;
use wasm_bindgen::prelude::*;

pub use dialog::confirm;
use dom::{document, listen, task, warn};
pub use dom::{download, notify};
pub use projects::workspace;

fn retire(instance: &str) {
    papers::retire(instance);
    reader::forget(instance, None);
    chat::retire(instance);
    statistics::retire(instance);
    records::retire(instance);
    tools::retire(instance);
}

fn workspace_changed() {
    reader::close();
    papers::clear();
    notes::clear();
    activity::clear();
    artifacts::clear();
    tools::reset();
    statistics::workspace_changed();
    chat::select_workspace();
    if let Err(error) = records::reset() {
        warn(&api::reason(&error));
    }
    refresh_page(&nav::page());
}

fn refresh_page(page: &str) {
    match page {
        "dashboard" => {
            task(projects::status());
        }
        "settings" | "logs" | "diagnose" => system::refresh(page),
        "papers" => task(papers::load()),
        "chat" => chat::show(),
        "experiences" => task(notes::refresh()),
        "dialog" => task(activity::refresh()),
        "self-evolution" => task(artifacts::refresh()),
        "tools" => tools::refresh(),
        "workspaces" => task(projects::refresh()),
        "experiments" => {
            if let Err(error) = records::refresh() {
                warn(&api::reason(&error));
            }
        }
        _ => {}
    }
}

#[wasm_bindgen(start)]
pub fn start() -> Result<(), JsValue> {
    if access::required() {
        return access::mount();
    }
    mount_app()
}

fn mount_app() -> Result<(), JsValue> {
    appearance::mount()?;
    statistics::mount()?;
    if document().get_element_by_id("main").is_none() {
        return lifecycle::guard_unload(statistics::has_input);
    }
    records::mount()?;
    nav::mount()?;
    if !access::required() {
        system::mount()?;
    }
    papers::mount()?;
    reader::mount()?;
    chat::mount()?;
    notes::mount()?;
    activity::mount()?;
    artifacts::mount()?;
    tools::mount()?;
    projects::mount()?;
    listen(&document(), "click", |event| {
        if let Err(err) = markdown::handle_click(&event) {
            warn(&api::reason(&err));
        }
    })?;
    lifecycle::mount()
}
