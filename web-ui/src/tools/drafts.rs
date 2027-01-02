//! Keep unfinished tool inputs in this window. A draft is always owned by
//! one workspace instance and never carries a preflight or execution grant.
use super::{BUSY, Tool, language};
use crate::{dialog::Dialog, dom::*, projects};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};
use wasm_bindgen::JsCast;
use web_sys::HtmlElement;

#[derive(Clone, Default, Eq, PartialEq)]
pub(super) struct Inputs {
    pub text: String,
    pub table: String,
    pub format: String,
}

struct Draft {
    name: String,
    revision: String,
    inputs: Inputs,
}

impl Draft {
    fn show(&self, dialog: &Dialog) {
        dialog.line("草稿原修订号", &self.revision);
        for (name, value) in [
            ("原参数（JSON）", &self.inputs.text),
            ("原输入表格", &self.inputs.table),
            ("原输出格式", &self.inputs.format),
        ] {
            if !value.is_empty() {
                dialog.field(name, value, 3).set_read_only(true);
            }
        }
    }
}

#[derive(Ord, PartialOrd, Eq, PartialEq)]
struct Key {
    instance: String,
    lang: String,
    id: String,
}
impl From<&Tool> for Key {
    fn from(tool: &Tool) -> Self {
        Self {
            instance: tool.project.instance_id.clone(),
            lang: tool.lang.clone(),
            id: tool.id.clone(),
        }
    }
}
type Store = BTreeMap<Key, Rc<Draft>>;
thread_local! {
    static DRAFTS: RefCell<Store> = const {RefCell::new(BTreeMap::new())};
}

pub(super) fn is_empty() -> bool {
    DRAFTS.with_borrow(Store::is_empty)
}

pub(super) fn retire(instance: &str) {
    DRAFTS.with_borrow_mut(|all| all.retain(|key, _| key.instance != instance));
    render();
}

pub(super) fn save(tool: &Tool, name: &str, inputs: &Inputs) {
    DRAFTS.with_borrow_mut(|all| {
        all.insert(
            Key::from(tool),
            Rc::new(Draft {
                name: name.to_owned(),
                revision: tool.revision().to_owned(),
                inputs: inputs.clone(),
            }),
        );
    });
    render();
}

pub(super) fn complete(tool: &Tool) {
    if DRAFTS.with_borrow_mut(|all| all.remove(&Key::from(tool)).is_some()) {
        render();
    }
}

pub(super) fn show_saved(tool: &Tool, dialog: &Dialog) {
    if let Some(draft) = DRAFTS.with_borrow(|all| all.get(&Key::from(tool)).cloned()) {
        dialog.line(
            "草稿已保留",
            "回到当前工作区，在「工具草稿」中继续编辑或移除。",
        );
        draft.show(dialog);
    }
}

pub(super) async fn recover(tool: &Tool, description: &str, initial: &Inputs) -> Option<Inputs> {
    let Some(draft) = DRAFTS.with_borrow(|all| all.get(&Key::from(tool)).cloned()) else {
        return Some(initial.clone());
    };
    let dialog = Dialog::new("核对上次的工具草稿");
    dialog.line("当前工作区", &tool.project.display_name);
    dialog.line("当前修订号", tool.revision());
    dialog.line(
        if tool.native() {
            "用途"
        } else {
            "当前工具清单"
        },
        description,
    );
    draft.show(&dialog);
    dialog.line("恢复方式", "载入后请核对参数并重新预检。取消会保留草稿。");
    dialog
        .show("载入草稿", false)
        .await
        .then(|| draft.inputs.clone())
}

pub(super) fn render() {
    let list = reset("tool-draft-list");
    let project = projects::current();
    DRAFTS.with_borrow(|all| {
        for (key, draft) in all {
            if project
                .as_ref()
                .is_none_or(|p| key.instance != p.instance_id)
            {
                continue;
            }
            let row = child(&list, "div", "draft-row", "");
            let title = child(&row, "span", "draft-label", &draft.name);
            let lang = language(&key.lang).unwrap_or_default();
            child(&title, "small", "", &format!("{lang} · {}", key.id));
            for (action, label) in [("resume", "继续编辑"), ("inspect", "查看与移除")] {
                let btn = button(&row, action, label);
                attr(
                    &btn,
                    "aria-label",
                    &format!("{label} · {} · {lang}", draft.name),
                );
                attr(&btn, "data-id", &key.id);
                attr(&btn, "data-language", &key.lang);
                attr(&btn, "data-instance", &key.instance);
            }
        }
    });
    let count = list.child_element_count();
    hide("tool-drafts", count == 0);
    if count == 0 {
        flag(&el("tool-drafts"), "open", false);
    }
    text("tool-draft-count", &format!("工具草稿 · {count}"));
}

fn remove_matching(all: &mut Store, key: &Key, shown: &Rc<Draft>) -> bool {
    if all.get(key).is_some_and(|d| Rc::ptr_eq(d, shown)) {
        all.remove(key);
        return true;
    }
    false
}

pub(super) fn mount() -> Ui {
    on("tool-draft-list", "click", |event| {
        let (Some(node), Some(project)) =
            (target(&event, "button[data-instance]"), projects::current())
        else {
            return;
        };
        let key = Key {
            instance: data(&node, "instance"),
            lang: data(&node, "language"),
            id: data(&node, "id"),
        };
        if key.instance != project.instance_id || BUSY.get() {
            return;
        }
        let Some(draft) = DRAFTS.with_borrow(|all| all.get(&key).cloned()) else {
            return;
        };
        match data(&node, "action").as_str() {
            "resume" => {
                // Re-enter the normal revision check through the current
                // catalog row. No saved action or endpoint is replayed.
                let button = query("#tool-tbody button[data-action=prepare]:enabled")
                    .into_iter()
                    .find(|btn| {
                        data(btn, "instance") == key.instance
                            && data(btn, "language") == key.lang
                            && data(btn, "id") == key.id
                    });
                if let Some(button) = button {
                    button.unchecked_into::<HtmlElement>().click();
                } else {
                    warn("当前工具不可用，请刷新清单或检查启用状态。草稿仍可查看。");
                }
            }
            "inspect" => task(async move {
                let dialog = Dialog::new("查看工具草稿");
                dialog.line("工作区", &project.display_name);
                dialog.line("工具", &draft.name);
                draft.show(&dialog);
                if dialog.show("移除草稿", true).await
                    && project.is_current()
                    && DRAFTS.with_borrow_mut(|all| remove_matching(all, &key, &draft))
                {
                    render();
                    let focus = if el("tool-drafts").hidden() {
                        "btn-refresh-tools"
                    } else {
                        "tool-draft-count"
                    };
                    let _ = el(focus).focus();
                    notify("已移除工具草稿。");
                }
                Ok(())
            }),
            _ => {}
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_confirmation_cannot_remove_a_new_identical_draft_or_another_owner() {
        let k = |instance: &str, lang: &str| Key {
            instance: instance.into(),
            lang: lang.into(),
            id: "chart".into(),
        };
        let new = || {
            Rc::new(Draft {
                name: "图表".into(),
                revision: "1".into(),
                inputs: Inputs::default(),
            })
        };
        let mut all = Store::new();
        let prior = new();
        let current = new();
        all.insert(k("first", "r"), current.clone());
        all.insert(k("second", "r"), new());
        all.insert(k("first", "python"), new());
        assert!(!remove_matching(&mut all, &k("first", "r"), &prior));
        assert!(!remove_matching(&mut all, &k("second", "r"), &current));
        assert!(remove_matching(&mut all, &k("first", "r"), &current));
        assert_eq!(all.len(), 2);
    }
}
