//! Inspect local content only after an explicit request. Downloadable SVG
//! comes exclusively from the structured renderer, never a selected SVG.
use super::{Download, View, add, toggle};
use serde_json::{Value, json};
use std::rc::Rc;
use wasm_bindgen::JsValue;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::HtmlElement;

pub(super) fn steps(root: &HtmlElement, output: &Value) {
    if let Some(caption) = output["description"].as_str() {
        add(root, "p", caption);
    }
    if !output["steps"].is_object() {
        return;
    }
    let detail = add(root, "details", "");
    detail.set_class_name("figure-steps");
    add(&detail, "summary", "绘图步骤与检查结果");
    let list = add(&detail, "ol", "");
    for (key, title) in [
        ("step_0_intent", "绘图任务"),
        ("step_1_profile", "数据概览"),
        ("step_2_chart_select", "图表选择"),
        ("step_3_journal_spec", "图幅与分辨率"),
        ("step_4_style", "样式"),
        ("step_5_plot_recipe", "绘制图表"),
        ("step_6_layout_labels", "面板标注"),
        ("step_6_qa", "质量检查"),
        ("step_7_export", "导出"),
    ] {
        let step = &output["steps"][key];
        let state = match step["status"].as_str() {
            Some("success") => "完成",
            Some("error") => "未通过",
            Some("skipped") => "已跳过",
            _ => "无结果",
        };
        let extra = match key {
            "step_1_profile" => format!(" · {} 行 × {} 列", step["n_rows"], step["n_cols"]),
            "step_3_journal_spec" => format!(
                " · {} × {} mm，{} dpi",
                step["width_mm"], step["height_mm"], step["dpi"]
            ),
            "step_6_qa" => format!(" · {}", step["report"]["verdict"].as_str().unwrap_or("")),
            _ => step["reason"]
                .as_str()
                .map(|s| format!(" · {s}"))
                .unwrap_or_default(),
        };
        add(&list, "li", &format!("{title} · {state}{extra}"));
    }
}
impl View {
    pub(super) fn bind_figures(self: &Rc<Self>) -> Result<(), JsValue> {
        self.on("save-spec", "click", |v, _| {
            if let Some(Download::Figure { spec, .. }) = v.download.borrow().as_ref()
                && spec.is_object()
                && crate::dom::download_json(
                    "figure-spec.json",
                    &super::numeric_json::MeasurementJson::new(spec),
                )
                .is_err()
            {
                v.error("图表规格保存失败。", true);
            }
        })?;
        self.on("inspect-figure", "input", |v, _| v.reset_inspection())?;
        self.on("inspect-source", "change", |v, _| v.reset_inspection())?;
        self.on("inspect-run", "click", |v, _| {
            v.reset_inspection();
            let token = v.inspection_id.get();
            let view = Rc::clone(v);
            toggle(&v.el("inspect-run"), "disabled", true);
            v.text("inspect-result", "正在检查…");
            spawn_local(async move {
                let result = view.inspect(token).await;
                if token != view.inspection_id.get() {
                    return;
                }
                toggle(&view.el("inspect-run"), "disabled", false);
                match result {
                    Ok(data) => view.show_inspection(data),
                    Err(err) => view.text("inspect-result", &err),
                }
            })
        })?;
        self.on("inspect-export", "click", |v, _| {
            let data = v.inspected.borrow();
            let Some(value) = data.as_ref() else { return };
            let result = if value["action"] == "figure-layout.labels" {
                if let Some(svg) = value["output"]["svg"].as_str() {
                    crate::dom::download("figure-labelled.svg", "image/svg+xml", svg.as_bytes())
                } else {
                    return;
                }
            } else {
                crate::dom::download_json("figure-audit.json", value)
            };
            if result.is_err() {
                v.text("inspect-result", "导出失败，请检查浏览器下载权限。");
            }
        })
    }
    fn reset_inspection(&self) {
        self.inspection_id.set(self.inspection_id.get() + 1);
        self.inspected.take();
        self.text("inspect-result", "");
        let file = self.input("inspect-source").files().and_then(|f| f.item(0));
        let label = file
            .as_ref()
            .is_some_and(|f| f.name().to_lowercase().ends_with(".json"));
        self.el("inspect-resolution").set_hidden(label);
        self.el("inspect-label-row").set_hidden(!label);
        self.text(
            "inspect-run",
            if label {
                "添加编号"
            } else {
                "检查图表"
            },
        );
        self.text(
            "inspect-export",
            if label {
                "导出标注图 SVG"
            } else {
                "导出检查报告"
            },
        );
        toggle(&self.el("inspect-export"), "disabled", true);
        toggle(&self.el("inspect-run"), "disabled", file.is_none());
    }
    async fn inspect(&self, token: u64) -> Result<Value, String> {
        let file = self
            .input("inspect-source")
            .files()
            .and_then(|f| f.item(0))
            .ok_or("请先选择图表。")?;
        if file.size() <= 0. || file.size() > 1_500_000. {
            return Err("文件为空或超过 1.5 MB。".into());
        }
        let name = file.name();
        let ext = name
            .rsplit_once('.')
            .ok_or("请检查文件扩展名。")?
            .1
            .to_ascii_lowercase();
        let mut body = match ext.as_str() {
            "json" => {
                let label = self.input("inspect-label").value();
                if label.trim().is_empty() {
                    return Err("请输入面板编号。".into());
                }
                json!({"action":"figure-layout.labels","params":{"labels":[label.trim()],"formats":"svg"}})
            }
            "svg" | "pdf" | "eps" | "png" | "jpg" | "jpeg" | "tif" | "tiff" => {
                let dpi = self
                    .input("inspect-dpi")
                    .value()
                    .parse::<u32>()
                    .ok()
                    .filter(|d| (1..=9600).contains(d))
                    .ok_or("请填写 1 至 9600 的整数 DPI。")?;
                let mut params = json!({"min_dpi":dpi});
                let width = self.input("inspect-width").value();
                let height = self.input("inspect-height").value();
                if !width.is_empty() || !height.is_empty() {
                    let size = |s: &str| {
                        s.parse::<f64>()
                            .ok()
                            .filter(|n| (0.01..=1000.).contains(n))
                            .ok_or("请同时填写目标宽度和高度，范围为 0.01 至 1000 英寸。")
                    };
                    params["target_inches"] = json!([size(&width)?, size(&height)?]);
                }
                json!({"action":"figure-check.audit","params":params})
            }
            _ => return Err("请选择 PNG、JPEG、TIFF、SVG、PDF、EPS 图表或 JSON 图表规格。".into()),
        };
        let raw = JsFuture::from(file.array_buffer())
            .await
            .map_err(|_| "文件读取失败。")?;
        if self.inspection_id.get() != token {
            return Err("文件选择已改变。".into());
        }
        let data = js_sys::Uint8Array::new(&raw)
            .to_vec()
            .into_iter()
            .map(char::from)
            .collect::<String>();
        let encoded = web_sys::window()
            .ok_or("页面不可用。")?
            .btoa(&data)
            .map_err(|_| "文件编码失败。")?;
        body["params"]["file"] = json!({"format":ext,"base64":encoded});
        self.post("/api/v1/figure", &body).await
    }
    fn show_inspection(&self, data: Value) {
        let result = &data["output"];
        let audit = &result["audit"];
        let grade = match audit["verdict"].as_str() {
            Some("PASS") => "通过",
            Some("WARN") => "需复核",
            Some("FAIL") => "未通过",
            _ => {
                self.text("inspect-result", "未收到完整检查结果。");
                return;
            }
        };
        self.text("inspect-result", "");
        let root = self.el("inspect-result");
        let label = data["action"] == "figure-layout.labels";
        add(
            &root,
            "strong",
            &format!(
                "{} · {grade}",
                if label {
                    "面板标注"
                } else {
                    "文件检查"
                }
            ),
        );
        if let Some(ext) = result["ext"].as_str() {
            add(
                &root,
                "p",
                &format!("{} · {} 字节", ext.to_uppercase(), result["size_bytes"]),
            );
        }
        for (key, title, unit) in [
            ("size_px", "像素尺寸", "px"),
            ("dpi", "标记分辨率", "dpi"),
            ("effective_dpi", "目标图幅分辨率", "dpi"),
            ("size_inches", "图幅", "英寸"),
        ] {
            if let (Some(x), Some(y)) = (result[key][0].as_f64(), result[key][1].as_f64()) {
                add(&root, "p", &format!("{title} · {x:.2} × {y:.2} {unit}"));
            }
        }
        if let Some(issues) = audit["issues"].as_array() {
            for issue in issues {
                if let Some(message) = issue["message"].as_str() {
                    add(&root, "p", message);
                }
            }
        }
        add(&root, "p", "请人工复核图面、单位与投稿要求。");
        if !label || result["svg"].is_string() && data["status"] == "success" {
            self.inspected.replace(Some(data));
            toggle(&self.el("inspect-export"), "disabled", false);
        }
    }
}
