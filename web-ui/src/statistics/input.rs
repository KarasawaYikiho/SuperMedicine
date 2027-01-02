use super::{Method, Table, View, add, all, attr, data::LIMIT};
use serde_json::{Value, json};
use std::rc::Rc;
use wasm_bindgen::{JsCast, closure::Closure};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{HtmlInputElement, HtmlSelectElement};

impl View {
    pub(super) fn replace(&self, text: &str, name: &str, sep: &str) {
        self.imported.replace(name.to_owned());
        self.text("source-name", name);
        self.input("header").set_checked(false);
        self.select("delimiter").set_value(sep);
        self.select("layout").set_value("auto");
        self.mapping.take();
        self.text("mapping", "");
        self.values().set_value(text);
        self.update();
        crate::lifecycle::schedule();
    }
    pub(super) fn import(self: &Rc<Self>) {
        let input = self.input("source");
        let Some(file) = input.files().and_then(|files| files.item(0)) else {
            return;
        };
        input.set_value("");
        let id = self.import_id.get() + 1;
        self.import_id.set(id);
        self.importing.set(false);
        crate::lifecycle::schedule();
        let token = self.revision.get();
        if file.size() > LIMIT as f64 {
            self.error("文件超过 1.5 MB，请精简数据后再导入。", true);
            return;
        }
        self.importing.set(true);
        let view = Rc::clone(self);
        spawn_local(async move {
            let bytes = JsFuture::from(file.array_buffer()).await;
            if view.import_id.get() != id {
                return;
            }
            view.importing.set(false);
            crate::lifecycle::schedule();
            if view.revision.get() != token {
                return;
            }
            let Some(text) = bytes
                .ok()
                .and_then(|v| String::from_utf8(js_sys::Uint8Array::new(&v).to_vec()).ok())
            else {
                view.error("文件读取失败，请另存为 UTF-8 编码的 CSV 或 TSV。", true);
                return;
            };
            let name = file.name();
            let sep = if name.to_ascii_lowercase().ends_with(".tsv") {
                "tab"
            } else {
                ","
            };
            if let Err(error) = Table::read(&text, sep, false) {
                view.error(&error, true);
                return;
            }
            if !view.values().value().trim().is_empty()
                && view.root.get_bounding_client_rect().width() == 0.
            {
                view.error("已保留原数据。请重新选择文件并确认替换。", false);
            } else if view.confirm("用所选文件替换当前数据和计算结果？") {
                view.replace(text.trim_start_matches('\u{feff}'), &name, sep);
            }
        });
    }
    pub(super) fn edit(self: &Rc<Self>) {
        if !self.imported.borrow().is_empty() {
            self.text(
                "source-name",
                &format!("{}（已编辑）", self.imported.borrow()),
            );
        }
        self.invalidate();
        self.el("preview").set_hidden(true);
        self.el("mapping").set_hidden(true);
        let view = Rc::clone(self);
        // Editing labels invalidates a result, but must not cancel a pending table read.
        let token = self.preview_id.get() + 1;
        self.preview_id.set(token);
        let done = Closure::once_into_js(move || {
            if view.preview_id.get() == token
                && let Err(error) = view.refresh()
            {
                view.error(&error, false);
            }
        });
        if let Some(w) = web_sys::window() {
            let _ =
                w.set_timeout_with_callback_and_timeout_and_arguments_0(done.unchecked_ref(), 150);
        }
    }
    pub(super) fn refresh(&self) -> Result<(), String> {
        self.preview_id.set(self.preview_id.get() + 1);
        self.table.take();
        for id in ["header-help", "preview", "mapping"] {
            self.el(id).set_hidden(true);
        }
        let text = self.values().value();
        if text.is_empty() {
            self.mapping.take();
            self.text("mapping", "");
            self.text("sample-preview", "");
            self.text("dimensions", "");
            self.text("preview-note", "");
            return Ok(());
        }
        let header = self.input("header").checked();
        let table = Table::read(&text, &self.select("delimiter").value(), header)?;
        self.el("header-help").set_hidden(!table.likely_header());
        let method = self.method();
        let by_col = !method.grouped()
            || match self.select("layout").value().as_str() {
                "columns" => true,
                "rows" => false,
                _ => {
                    !self.imported.borrow().is_empty()
                        || header
                        || (method.action == "stats.descriptive"
                            && table.rows.len() > 1
                            && table.width > 1)
                }
            };
        let layout = if by_col {
            "按列选择"
        } else if method.action == "stats.descriptive" {
            "合并全部数值"
        } else {
            "每行一组"
        };
        self.text("auto-layout", &format!("自动 · {layout}"));
        if by_col && table.width > 256 {
            return Err("按列选择最多支持 256 列，请精简表格。".into());
        }
        // Preserve each method's choices only while the columns still match.
        let mut mapping = self.mapping.borrow_mut();
        if mapping.width != table.width || mapping.names != table.names {
            mapping.width = table.width;
            mapping.names.clone_from(&table.names);
            mapping.selections.clear();
            mapping.action = None;
        }
        if by_col && mapping.action != Some(method.action) {
            self.text("mapping", "");
            self.build_mapping(
                method,
                &table,
                mapping.selections.get(method.action).map(Vec::as_slice),
            );
            mapping.action = Some(method.action);
        }
        drop(mapping);
        self.el("mapping").set_hidden(!by_col);
        self.preview(&table);
        self.table.replace(Some(table));
        Ok(())
    }
    fn build_mapping(&self, method: Method, table: &Table, saved: Option<&[usize]>) {
        let panel = self.el("mapping");
        let fields = add(&panel, "div", "");
        fields.set_class_name("roles");
        for (n, role) in method.roles.iter().enumerate() {
            let label = add(&fields, "label", role);
            let select = add(&label, "select", "").unchecked_into::<HtmlSelectElement>();
            attr(&add(&select, "option", "请选择"), "value", "");
            for i in 0..table.width {
                attr(
                    &add(&select, "option", &table.name(i)),
                    "value",
                    &i.to_string(),
                );
            }
            if let Some(i) = saved
                .and_then(|s| s.get(n).copied())
                .or_else(|| method.suggest(table, n))
            {
                select.set_value(&i.to_string());
            }
        }
        if let Some(many) = method.many {
            let group = add(&panel, "fieldset", "");
            add(&group, "legend", &format!("{many}（可多选）"));
            let choices = add(&group, "div", "");
            choices.set_class_name("choices");
            for i in 0..table.width {
                let label = add(&choices, "label", "");
                label.set_class_name("check");
                let check = add(&label, "input", "").unchecked_into::<HtmlInputElement>();
                check.set_type("checkbox");
                check.set_value(&i.to_string());
                check.set_checked(saved.map_or_else(
                    || table.names.is_none() && i >= method.roles.len(),
                    |selected| selected[method.roles.len()..].contains(&i),
                ));
                add(&label, "span", &table.name(i));
            }
            self.reserve_columns();
        }
    }
    pub(super) fn reserve_columns(&self) {
        let panel = self.el("mapping");
        let used = all(&panel, "select")
            .into_iter()
            .map(|s| s.unchecked_into::<HtmlSelectElement>().value())
            .collect::<Vec<_>>();
        for el in all(&panel, "input") {
            let input = el.unchecked_into::<HtmlInputElement>();
            input.set_disabled(used.contains(&input.value()));
            if input.disabled() {
                input.set_checked(false);
            }
        }
    }
    pub(super) fn selected(&self) -> Option<Vec<usize>> {
        let panel = self.el("mapping");
        if panel.hidden() {
            return None;
        }
        Some(
            all(&panel, "select, input:checked")
                .into_iter()
                .map(|node| {
                    let value = if let Some(select) = node.dyn_ref::<HtmlSelectElement>() {
                        select.value()
                    } else {
                        node.unchecked_into::<HtmlInputElement>().value()
                    };
                    value.parse().unwrap_or(usize::MAX)
                })
                .collect(),
        )
    }
    pub(super) fn preview(&self, table: &Table) {
        self.text(
            "dimensions",
            &format!(
                "{} 行 · {} 列 · {}",
                table.rows.len(),
                table.width,
                table.separator
            ),
        );
        self.text("sample-preview", "");
        let grid = add(&self.el("sample-preview"), "table", "");
        let head = add(&add(&grid, "thead", ""), "tr", "");
        attr(&add(&head, "th", "原行"), "scope", "col");
        let selected = self.selected().unwrap_or_default();
        let mut indices = selected
            .iter()
            .copied()
            .filter(|&j| j < table.width)
            .take(12)
            .collect::<Vec<_>>();
        indices.sort_unstable();
        indices.dedup();
        for i in 0..table.width {
            if indices.len() >= 12 {
                break;
            }
            if !indices.contains(&i) {
                indices.push(i);
            }
        }
        indices.sort_unstable();
        for &i in &indices {
            let cell = add(
                &head,
                "th",
                table.heading(i).unwrap_or(&format!("第 {} 列", i + 1)),
            );
            attr(&cell, "scope", "col");
            cell.set_title(&table.name(i));
            if selected.contains(&i) {
                cell.set_class_name("selected");
            }
        }
        let body = add(&grid, "tbody", "");
        for (i, row) in table.rows.iter().take(5).enumerate() {
            let line = add(&body, "tr", "");
            attr(
                &add(&line, "th", &table.lines[i].to_string()),
                "scope",
                "row",
            );
            for &j in &indices {
                match row.get(j).map(String::as_str) {
                    Some("") => add(&line, "td", "空值").set_class_name("missing"),
                    Some(value) => add(&line, "td", value).set_title(value),
                    None => {
                        add(&line, "td", "—");
                    }
                }
            }
        }
        self.text(
            "preview-note",
            &format!(
                "预览前 {} 行、{} 列。计算时检查全部所选数据。",
                table.rows.len().min(5),
                indices.len()
            ),
        );
        self.el("preview").set_hidden(false);
    }
    pub(super) fn request(&self, method: Method) -> Result<(Value, Vec<String>), String> {
        let table = self.table.borrow();
        let table = table.as_ref().ok_or("请先输入数据。")?;
        let selected = self.selected();
        let figure = if method.plot() {
            let text = |id: &str, default: &str| {
                let value = self.input(id).value();
                if value.trim().is_empty() {
                    default.to_owned()
                } else {
                    value.trim().to_owned()
                }
            };
            let title = self
                .select("method")
                .query_selector("option:checked")
                .ok()
                .flatten()
                .and_then(|el| el.text_content())
                .unwrap_or_default();
            json!({"title":text("title",&title),"x_label":text("x-label","X"),"y_label":text("y-label","Y"),
                "description":text("figure-caption",""),"panel_label":text("panel-label",""),
                "formats":[self.select("format").value()]})
        } else {
            Value::Null
        };
        let body = table.request(method, selected.as_deref(), figure)?;
        let columns = selected
            .unwrap_or_default()
            .into_iter()
            .map(|j| table.name(j))
            .collect();
        Ok((body, columns))
    }
}
