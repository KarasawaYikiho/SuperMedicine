use super::model::{Draft, MAX_BYTES, PAGE, Page, Workspace};
use super::{Editor, add, attr, today};
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::File;

fn component(value: &str) -> String {
    js_sys::encode_uri_component(value).into()
}
fn base(ws: &str) -> String {
    format!("/api/v1/workspaces/{}/records", component(ws))
}
fn reason(value: JsValue) -> String {
    value
        .as_string()
        .filter(|msg| !msg.trim().is_empty() && msg.len() <= 512 && !msg.contains(['\r', '\n']))
        .unwrap_or_else(|| "记录请求失败，请核对当前工作区和修订号。".into())
}

impl Editor {
    pub(super) fn mode(self: &Rc<Self>, show_saved: bool) {
        let mut state = self.state.borrow_mut();
        let saved = show_saved && state.workspace.is_some();
        state.saved = saved;
        state.offset = 0;
        drop(state);
        attr(
            &self.el("catalog"),
            "aria-pressed",
            if saved { "false" } else { "true" },
        );
        attr(
            &self.el("saved"),
            "aria-pressed",
            if saved { "true" } else { "false" },
        );
        self.el("group").set_hidden(saved);
        self.group().set_value("");
        let query = self.input("query");
        query.set_value("");
        query.set_placeholder(if saved {
            "搜索标题、编号或内容"
        } else {
            "搜索模板，如流式、IHC"
        });
        self.browse(false);
    }
    fn choice(&self, key: &str, title: &str, detail: &str) {
        let button = add(&self.el("choices"), "button", title);
        attr(&button, "type", "button");
        attr(&button, "data-key", key);
        add(&button, "small", detail);
    }
    pub(super) fn browse(self: &Rc<Self>, debounce: bool) {
        let mut state = self.state.borrow_mut();
        state.listing += 1;
        let token = state.listing;
        let saved = state.saved;
        drop(state);
        self.el("pages").set_hidden(true);
        self.text("choices", "");
        self.el("choices").set_scroll_top(0);
        if !saved {
            let matches = self
                .catalog
                .search(&self.input("query").value(), &self.group().value());
            let message = if matches.is_empty() {
                "没有匹配的模板".into()
            } else {
                format!("{} 个模板", matches.len())
            };
            self.text("count", &message);
            for t in matches {
                self.choice(&t.id, &t.name, &t.group);
            }
            self.highlight();
            return;
        }
        self.text("count", "读取中…");
        let editor = Rc::clone(self);
        let run = move || {
            spawn_local(async move {
                editor.load_page(token).await;
            })
        };
        if debounce && let Some(w) = web_sys::window() {
            let callback = Closure::once_into_js(run);
            let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(
                callback.unchecked_ref(),
                180,
            );
        } else {
            run();
        }
    }
    async fn load_page(&self, token: u64) {
        let (owner, offset) = {
            let state = self.state.borrow();
            if token != state.listing || !state.saved || state.workspace != crate::workspace() {
                return;
            }
            (state.workspace.clone(), state.offset)
        };
        let Some((ws, _)) = &owner else { return };
        let url = format!(
            "{}?q={}&offset={offset}",
            base(ws),
            component(self.input("query").value().trim())
        );
        let result = crate::api::request("GET", &url, None).await;
        if token != self.state.borrow().listing || crate::workspace() != owner {
            return;
        }
        let page: Page = match result.map_err(reason).and_then(|v| {
            serde_json::from_value(v).map_err(|_| "读取记录列表失败，请重试。".into())
        }) {
            Ok(page) => page,
            Err(error) => {
                self.text("count", &error);
                return;
            }
        };
        self.text(
            "count",
            &if page.items.is_empty() {
                "没有匹配的记录".into()
            } else {
                format!("第 {} 页", offset / PAGE + 1)
            },
        );
        self.el("pages").set_hidden(offset == 0 && !page.more);
        self.disable("prev", offset == 0);
        self.disable("next", !page.more);
        for item in page.items {
            let Some(template) = self.catalog.template(&item.template) else {
                continue;
            };
            self.choice(
                &item.id,
                &item.title,
                &format!(
                    "{} · {}",
                    template.name,
                    item.updated_at.chars().take(10).collect::<String>()
                ),
            );
        }
        self.highlight();
    }
    fn selected(&self, owner: &Workspace, token: u64) -> bool {
        let state = self.state.borrow();
        state.selection == token && state.workspace == *owner && crate::workspace() == *owner
    }
    pub(super) fn open(self: &Rc<Self>, key: Option<String>, file: Option<File>) {
        let mut state = self.state.borrow_mut();
        if state.current().writing.is_some() || crate::workspace() != state.workspace {
            return;
        }
        state.selection += 1;
        let (owner, token, dirty, saved) = (
            state.workspace.clone(),
            state.selection,
            state.current().dirty,
            state.saved,
        );
        drop(state);
        let editor = Rc::clone(self);
        spawn_local(async move {
            if dirty && !crate::confirm("替换记录", "当前修改尚未保存，确定替换吗？").await
            {
                return;
            }
            if !editor.selected(&owner, token) {
                return;
            }
            let result = if let Some(file) = file {
                let doc = if file.size() > MAX_BYTES as f64 {
                    None
                } else {
                    JsFuture::from(file.array_buffer())
                        .await
                        .ok()
                        .and_then(|bytes| {
                            editor
                                .catalog
                                .import(&js_sys::Uint8Array::new(&bytes).to_vec())
                        })
                };
                doc.map(|doc| Draft::new(doc, true))
                    .ok_or_else(|| "请选择有效的实验记录 JSON 文件（最大 128 KiB）。".into())
            } else if let Some(id) = key {
                if saved {
                    let Some((ws, _)) = &owner else { return };
                    let url = format!("{}/{}", base(ws), component(&id));
                    crate::api::request("GET", &url, None)
                        .await
                        .map_err(reason)
                        .and_then(|value| {
                            editor
                                .catalog
                                .read(value, Some(&id))
                                .ok_or_else(|| "未能核对记录内容，请重新读取。".into())
                        })
                } else {
                    let Some(template) = editor.catalog.template(&id) else {
                        return;
                    };
                    Ok(Draft::new(
                        editor.catalog.blank(&template.id, &today()),
                        false,
                    ))
                }
            } else {
                return;
            };
            if !editor.selected(&owner, token) {
                return;
            }
            match result {
                Ok(draft) => {
                    *editor.state.borrow_mut().current_mut() = draft;
                    editor.render(true);
                    crate::lifecycle::schedule();
                }
                Err(message) => crate::notify(&message),
            }
        });
    }
    pub(super) fn persist(self: &Rc<Self>, remove: bool) {
        let state = self.state.borrow();
        if state.workspace.is_none()
            || state.workspace != crate::workspace()
            || state.current().writing.is_some()
        {
            return;
        }
        drop(state);
        let document = if remove {
            None
        } else {
            let Some(doc) = self.document_value() else {
                return;
            };
            Some(doc)
        };
        let mut state = self.state.borrow_mut();
        let Some((ws, _)) = &state.workspace else {
            return;
        };
        let draft = state.current();
        let Some((method, body)) = draft.mutation(document.as_ref()) else {
            return;
        };
        let prior = draft.prior.clone();
        let mut url = base(ws);
        if let Some(prior) = &prior {
            url.push('/');
            url.push_str(&component(&prior.id));
        }
        let title = draft.data.title.clone();
        let template = draft.data.template.clone();
        state.selection += 1;
        let (owner, token) = (state.workspace.clone(), state.selection);
        drop(state);
        let editor = Rc::clone(self);
        spawn_local(async move {
            if remove
                && !crate::confirm(
                    "删除实验记录",
                    &format!("删除「{title}」及其未保存的修改？"),
                )
                .await
            {
                return;
            }
            if !editor.selected(&owner, token) {
                return;
            }
            editor.state.borrow_mut().current_mut().writing = Some(token);
            crate::lifecycle::schedule();
            editor.status();
            let result = crate::api::request(method, &url, Some(&body))
                .await
                .map_err(reason)
                .and_then(|value| {
                    if remove {
                        if value["ok"] != true {
                            return Err("未能确认删除，请重新读取记录。".into());
                        }
                        Ok(Draft::new(editor.catalog.blank(&template, &today()), false))
                    } else {
                        editor
                            .catalog
                            .read(value, prior.as_ref().map(|id| id.id.as_str()))
                            .filter(|next| {
                                next.data.template == template
                                    && prior.as_ref().is_none_or(|old| {
                                        next.prior
                                            .as_ref()
                                            .is_some_and(|new| new.revision > old.revision)
                                    })
                            })
                            .ok_or_else(|| "未能确认新修订，请保留草稿并重新读取记录。".into())
                    }
                });
            let (next, error) = match result {
                Ok(d) => (Some(d), None),
                Err(e) => (None, Some(e)),
            };
            // A completed write belongs to its original instance only. Closing
            // or deleting a workspace must never resurrect its editor.
            let active = editor.state.borrow_mut().finish(&owner, token, next);
            crate::lifecycle::schedule();
            if !active || crate::workspace() != owner {
                return;
            }
            if let Some(error) = error {
                editor.status();
                crate::notify(&error);
            } else {
                editor.render(false);
                editor.mode(true);
                crate::notify(if remove {
                    "记录已删除"
                } else {
                    "记录已保存"
                });
            }
        });
    }
}
