//! Each embedded draft owns its controls, file selection, requests and results.
//! Detached controls stay in this tab only. None is the unassigned draft.
use super::{View, WORKBENCH};
use std::{cell::RefCell, collections::HashMap, rc::Rc};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, HtmlDialogElement, Node};

pub(super) enum Workbench {
    Standalone(Rc<View>),
    Embedded {
        dialog: HtmlDialogElement,
        host: Node,
        template: Element,
        drafts: RefCell<HashMap<Option<String>, Rc<View>>>,
    },
}

impl Workbench {
    pub(super) fn new(root: Element, dialog: Option<HtmlDialogElement>) -> Result<Self, JsValue> {
        let Some(dialog) = dialog else {
            return Ok(Self::Standalone(View::new(root)?));
        };
        let host = root.parent_node().ok_or("统计页面加载失败。")?;
        root.remove();
        Ok(Self::Embedded {
            dialog,
            host,
            template: root,
            drafts: RefCell::default(),
        })
    }
}

pub fn show() -> Result<(), JsValue> {
    WORKBENCH.with(|slot| {
        let Some(Workbench::Embedded {
            dialog,
            host,
            template,
            drafts,
        }) = slot.get()
        else {
            return Err("统计工作台尚未就绪。".into());
        };
        let key = crate::workspace().map(|(_, instance)| instance);
        let view = {
            let mut drafts = drafts.borrow_mut();
            match drafts.entry(key) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.get().clone(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    let root = template.clone_node_with_deep(true)?.unchecked_into();
                    entry.insert(View::new(root)?).clone()
                }
            }
        };
        if !view.root.is_connected() {
            host.append_child(&view.root)?;
        }
        if !dialog.open() {
            dialog.show_modal()?;
        }
        Ok(())
    })
}

pub fn workspace_changed() {
    WORKBENCH.with(|slot| {
        if let Some(Workbench::Embedded { dialog, drafts, .. }) = slot.get() {
            if dialog.open() {
                dialog.close();
            }
            for view in drafts.borrow().values() {
                if view.root.is_connected() {
                    view.root.remove();
                }
            }
        }
    });
}

pub fn retire(instance: &str) {
    WORKBENCH.with(|slot| {
        if let Some(Workbench::Embedded { drafts, .. }) = slot.get()
            && let Some(view) = drafts.borrow_mut().remove(&Some(instance.to_owned()))
        {
            view.root.remove();
            view.revision.set(view.revision.get() + 1);
            view.inspection_id.set(view.inspection_id.get() + 1);
            crate::lifecycle::schedule();
        }
    });
}

pub fn has_input() -> bool {
    WORKBENCH.with(|slot| match slot.get() {
        None => false,
        Some(Workbench::Standalone(view)) => view.has_input(),
        Some(Workbench::Embedded { drafts, .. }) => {
            drafts.borrow().values().any(|view| view.has_input())
        }
    })
}
