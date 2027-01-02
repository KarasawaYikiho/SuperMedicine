//! Only display known result fields. Source passages and binary payloads must
//! never be dumped into the DOM as markup or shown as a raw JSON response.
use super::Tool;
use crate::{dialog::Dialog, dom::*};
use serde_json::Value;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::HtmlSelectElement;

const METRICS: &[(&str, &str)] = &[
    ("count", "样本量"),
    ("n_original", "原始观测数"),
    ("n", "有效观测数"),
    ("mean", "均值"),
    ("std", "样本标准差"),
    ("median", "中位数"),
    ("min", "最小值"),
    ("max", "最大值"),
    ("statistic", "统计量"),
    ("df", "自由度"),
    ("degrees_of_freedom", "自由度"),
    ("p_value", "p 值"),
    ("effect_size", "效应量"),
    ("f_statistic", "F 统计量"),
    ("df_between", "组间自由度"),
    ("df_within", "组内自由度"),
    ("slope", "斜率"),
    ("intercept", "截距"),
    ("coefficient", "回归系数"),
    ("r_squared", "决定系数 R²"),
    ("n_subjects", "受试者数"),
    ("n_events", "事件数"),
    ("total_subjects", "受试者数"),
    ("total_events", "事件数"),
    ("median_survival", "中位生存时间"),
    ("log_likelihood", "对数部分似然"),
    ("observed", "观察事件数"),
    ("expected", "期望事件数"),
    ("components", "主成分数"),
    ("n_neighbors", "邻居数"),
    ("n_components", "输出维数"),
    ("connected_components", "连通分量数"),
    ("seed", "随机种子"),
    ("k", "聚类数"),
    ("iterations", "迭代次数"),
    ("inertia", "簇内平方和"),
    ("first_difference_mean", "一阶差分均值"),
    ("lag1_autocorrelation", "一阶自相关"),
    ("vector_bytes", "矢量图字节数"),
    ("total_items", "核对项数"),
    ("found_items", "关键词匹配项数"),
    ("compliance_rate", "关键词匹配率（%）"),
];

fn failed(data: &Value) -> bool {
    let out = &data["output"];
    matches!(data["status"].as_str(), Some("error" | "failed"))
        || out["status"] == "error"
        || out["audit"]["verdict"] == "FAIL"
        || out["plot"]["audit"]["verdict"] == "FAIL"
        || out["claim_audit_summary"]["gate_status"] == "blocked"
        || out["validation"]["status"] == "error"
}

fn metrics(out: &Value) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    for &(key, label) in METRICS {
        if out[key].is_number() {
            rows.push(vec![label.into(), cell(&out[key])]);
        }
    }
    for (key, label) in [
        ("citation_required_claims", "需引文的论断"),
        ("needs_human_review_claims", "需复核的论断"),
        ("blocked_claims", "未通过的论断"),
    ] {
        let value = &out["claim_audit_summary"][key];
        if value.is_number() {
            rows.push(vec![label.into(), value.to_string()]);
        }
    }
    rows
}

pub(super) struct Table {
    pub(super) heading: Vec<String>,
    pub(super) rows: Vec<Vec<String>>,
    total: usize,
}
impl Table {
    fn preview(&self, dialog: &Dialog) {
        let region = child(&dialog.body, "div", "data-table-container", "");
        let grid = child(&region, "table", "data-table", "");
        let tr = child(&child(&grid, "thead", "", ""), "tr", "", "");
        for label in &self.heading {
            child(&tr, "th", "", label);
        }
        let body = child(&grid, "tbody", "", "");
        for entries in &self.rows {
            row(
                &body,
                &entries.iter().map(String::as_str).collect::<Vec<_>>(),
            );
        }
        if self.total > self.rows.len() {
            child(
                &dialog.body,
                "p",
                "field-help",
                &format!("仅预览前 {} 行，共 {} 行。", self.rows.len(), self.total),
            );
        }
    }
    pub(super) fn csv(&self) -> String {
        let mut output = String::from("\u{feff}");
        for row in std::iter::once(&self.heading).chain(&self.rows) {
            for (i, field) in row.iter().enumerate() {
                if i > 0 {
                    output.push(',');
                }
                output.push('"');
                // User-provided column headings can be spreadsheet formulas.
                // Preserve native negative numbers as usable numeric cells.
                if field.trim_start().starts_with(['=', '+', '-', '@'])
                    && !field.parse::<f64>().is_ok_and(|n| n.is_finite())
                {
                    output.push('\'');
                }
                output.push_str(&field.replace('"', "\"\""));
                output.push('"');
            }
            output.push_str("\r\n");
        }
        output
    }
}

fn cell(item: &Value) -> String {
    match item {
        Value::Number(n) => crate::statistics::numeric_json::number_text(n),
        Value::String(t) => t.clone(),
        Value::Bool(b) => if *b { "是" } else { "否" }.into(),
        _ => String::new(),
    }
}

// The contingency test treats e.g. 1 and "1" as distinct categories.
// Inspect the full axis before truncating preview rows, preserving the
// order of first appearance and the original labels on single-type axes.
fn category_labels(levels: &[Value]) -> Vec<String> {
    let mixed = levels.iter().any(Value::is_number) && levels.iter().any(Value::is_string);
    levels
        .iter()
        .map(|level| match level {
            Value::Number(n) if mixed => format!("数值 · {n}"),
            Value::String(s) if mixed => format!("文本 · {s}"),
            _ => cell(level),
        })
        .collect()
}

pub(super) fn table(out: &Value, limit: usize) -> Option<Table> {
    if let Some(observed) = out["observed"].as_array().filter(|items| !items.is_empty()) {
        let labels = out["levels"][0].as_array()?;
        let columns = out["levels"][1].as_array()?;
        if labels.len() != observed.len()
            || columns.is_empty()
            || observed
                .iter()
                .any(|r| r.as_array().is_none_or(|v| v.len() != columns.len()))
        {
            return None;
        }
        let mut heading = vec!["观测频数".to_owned()];
        heading.extend(category_labels(columns));
        let rows = observed
            .iter()
            .zip(category_labels(labels))
            .take(limit)
            .map(|(values, label)| {
                let mut row = vec![label];
                row.extend(values.as_array().into_iter().flatten().map(cell));
                row
            })
            .collect();
        return Some(Table {
            heading,
            rows,
            total: labels.len(),
        });
    }
    for (key, axis) in [("embedding", "UMAP"), ("scores", "PC")] {
        if let Some(items) = out[key].as_array().filter(|a| !a.is_empty()) {
            let cols = items[0].as_array()?.len();
            if cols == 0
                || items
                    .iter()
                    .any(|v| v.as_array().is_none_or(|a| a.len() != cols))
            {
                return None;
            }
            let mut heading = vec!["原数据行".to_string()];
            heading.extend((1..=cols).map(|i| format!("{axis}{i}")));
            let rows = items
                .iter()
                .take(limit)
                .enumerate()
                .map(|(i, values)| {
                    let mut row = vec![cell(&out["source_rows"][i])];
                    row.extend(values.as_array().into_iter().flatten().map(cell));
                    row
                })
                .collect();
            return Some(Table {
                heading,
                rows,
                total: items.len(),
            });
        }
    }
    if let Some(labels) = out["labels"]
        .as_array()
        .filter(|items| items.first().is_some_and(Value::is_number))
    {
        return Some(Table {
            heading: vec!["原数据行".into(), "簇编号".into()],
            total: labels.len(),
            rows: labels
                .iter()
                .take(limit)
                .enumerate()
                .map(|(i, label)| vec![cell(&out["source_rows"][i]), cell(label)])
                .collect(),
        });
    }
    if let Some(coefficients) = out["coefficients"].as_array().filter(|a| !a.is_empty()) {
        let heading = [
            "协变量序号",
            "系数",
            "标准误",
            "风险比",
            "置信下限",
            "置信上限",
            "p 值",
        ]
        .map(str::to_string)
        .to_vec();
        let rows = coefficients
            .iter()
            .take(limit)
            .enumerate()
            .map(|(i, c)| {
                vec![
                    (i + 1).to_string(),
                    cell(c),
                    cell(&out["standard_errors"][i]),
                    cell(&out["hazard_ratios"][i]),
                    cell(&out["confidence_intervals"][i][0]),
                    cell(&out["confidence_intervals"][i][1]),
                    cell(&out["p_values"][i]),
                ]
            })
            .collect();
        return Some(Table {
            heading,
            rows,
            total: coefficients.len(),
        });
    }
    if let Some(series) = out["series"]
        .as_array()
        .filter(|a| a.first().is_some_and(|entry| entry["z_score"].is_array()))
    {
        let n = series[0]["z_score"].as_array()?.len();
        let mut heading = vec!["原数据行".to_owned()];
        for entry in series {
            for measure in ["标准分数", "最小最大归一化"] {
                heading.push(format!("{} · {measure}", field(entry, "column")));
            }
        }
        let rows = (0..n.min(limit))
            .map(|i| {
                let mut row = vec![cell(&out["source_rows"][i])];
                for series in series {
                    row.push(cell(&series["z_score"][i]));
                    row.push(cell(&series["min_max"][i]));
                }
                row
            })
            .collect();
        return Some(Table {
            heading,
            rows,
            total: n,
        });
    }
    let columns: &[(&str, &[(&str, &str)])] = &[
        (
            "profile",
            &[
                ("name", "序列"),
                ("n", "数量"),
                ("missing", "缺失数"),
                ("mean", "均值"),
                ("sd", "标准差"),
                ("median", "中位数"),
                ("n_outliers_iqr", "四分位距法离群值数"),
            ],
        ),
        (
            "time_points",
            &[
                ("time", "时间"),
                ("at_risk", "风险集"),
                ("events", "事件数"),
                ("censored", "删失"),
                ("survival_prob", "生存概率"),
                ("confidence_lower", "置信下限"),
                ("confidence_upper", "置信上限"),
            ],
        ),
        (
            "series",
            &[
                ("column", "变量"),
                ("count", "数量"),
                ("mean", "均值"),
                ("std", "标准差"),
                ("min", "最小值"),
                ("median", "中位数"),
                ("max", "最大值"),
            ],
        ),
        (
            "pairs",
            &[
                ("left", "变量一"),
                ("right", "变量二"),
                ("pearson", "Pearson"),
                ("spearman", "Spearman"),
            ],
        ),
        (
            "merges",
            &[
                ("id", "节点"),
                ("left", "左节点"),
                ("right", "右节点"),
                ("distance", "距离"),
                ("size", "大小"),
            ],
        ),
        (
            "missing",
            &[
                ("column", "变量"),
                ("missing", "缺失数"),
                ("missing_rate", "缺失比例"),
            ],
        ),
    ];
    for &(key, cols) in columns {
        let entries = if key == "profile" {
            &out["profile"]["columns"]
        } else {
            &out[key]
        };
        if let Some(items) = entries.as_array().filter(|a| !a.is_empty()) {
            let heading = cols.iter().map(|(_, name)| (*name).to_owned()).collect();
            let rows = items
                .iter()
                .take(limit)
                .map(|entry| cols.iter().map(|(k, _)| cell(&entry[k])).collect())
                .collect();
            return Some(Table {
                heading,
                rows,
                total: items.len(),
            });
        }
    }
    None
}

fn chart(out: &Value) -> &Value {
    if out["plot"].is_object() {
        &out["plot"]
    } else {
        out
    }
}
pub(super) fn exports(report: &Value) -> Vec<(&'static str, &'static str)> {
    if failed(report) {
        return vec![];
    }
    let out = &report["output"];
    let mut choices = vec![("json", "完整结果 · JSON")];
    if table(out, 0).is_some() {
        choices.push(("data", "结果表 · CSV"));
    }
    if !metrics(out).is_empty() {
        choices.push(("summary", "汇总指标 · CSV"));
    }
    let figure = chart(out);
    if field(figure, "svg").starts_with("<svg ") {
        choices.push(("svg", "矢量图 · SVG"));
    }
    if field(figure, "png_base64").starts_with("iVBORw0KGgo") {
        choices.push(("png", "位图 · PNG"));
    }
    if field(figure, "grayscale_png_base64").starts_with("iVBORw0KGgo") {
        choices.push(("gray", "灰度图 · PNG"));
    }
    choices
}

fn save(id: &str, report: &Value, key: &str) -> Ui {
    if !exports(report).iter().any(|item| item.0 == key) {
        return Err("此结果暂时无法导出。".into());
    }
    let out = &report["output"];
    let figure = chart(out);
    let (ext, mime, data) = match key {
        "json" => (
            "json",
            "application/json",
            serde_json::to_vec_pretty(&crate::statistics::numeric_json::MeasurementJson::report(
                report,
            ))
            .map_err(|_| "结果无法序列化。")?,
        ),
        "summary" | "data" => {
            let table = if key == "summary" {
                let rows = metrics(out);
                Table {
                    heading: vec!["指标".into(), "数值".into()],
                    total: rows.len(),
                    rows,
                }
            } else {
                table(out, usize::MAX).ok_or("没有可导出的表格。")?
            };
            ("csv", "text/csv;charset=utf-8", table.csv().into_bytes())
        }
        "svg" => (
            "svg",
            "image/svg+xml",
            field(figure, "svg").as_bytes().to_vec(),
        ),
        "png" | "gray" => {
            let source = field(
                figure,
                if key == "gray" {
                    "grayscale_png_base64"
                } else {
                    "png_base64"
                },
            );
            let data = window()
                .atob(source)?
                .chars()
                .map(|c| c as u8)
                .collect::<Vec<_>>();
            if !data.starts_with(b"\x89PNG\r\n\x1a\n") {
                return Err("图表文件格式不正确。".into());
            }
            ("png", "image/png", data)
        }
        _ => return Err("未知导出格式。".into()),
    };
    let suffix = match key {
        "summary" => "-summary",
        "gray" => "-gray",
        _ => "",
    };
    download(&format!("{id}{suffix}.{ext}"), mime, &data)
}

pub(super) async fn present(tool: &Tool, name: &str, result: &Value) -> Ui {
    let out = &result["output"];
    if !tool.native()
        || result["backend"] != "rust"
        || result["tool_id"] != tool.id
        || !out.is_object()
    {
        return Err(JsValue::from_str(
            "返回的结果与所选工具不符。请重新检查参数。",
        ));
    }
    let dialog = Dialog::new(&format!(
        "{name} · {}",
        if failed(result) {
            "质量检查未通过"
        } else {
            "计算结果"
        }
    ));
    let figures = chart(out);
    let summaries = metrics(out);
    if !summaries.is_empty() {
        let values = summaries
            .iter()
            .map(|row| row.join("　"))
            .collect::<Vec<_>>()
            .join("\n");
        dialog.line("汇总指标", &values);
    }
    if out["asymptotic_warning"] == true {
        dialog.line("请注意", "部分期望频数小于 5，卡方近似可能不可靠。");
    }
    dialog.line("结果说明", field(out, "interpretation"));
    dialog.line("注意事项", field(out, "warning"));
    dialog.line("引用复核", field(&out["validation"], "message"));
    dialog.line("格式化引用", field(out, "citation"));
    dialog.line("面板编号", &strings(out, "labels"));
    dialog.line("可用字体", &strings(out, "fonts"));
    if let Some(style) = out.get("style") {
        dialog.line("图表样式", &super::editor::pretty(style));
    }
    dialog.line("图表检查", field(&figures["audit"], "verdict"));
    for item in figures["audit"]["issues"].as_array().into_iter().flatten() {
        dialog.line("复核意见", field(item, "message"));
    }
    if let Some(preview) = table(out, 12) {
        preview.preview(&dialog);
    }
    let available = exports(result);
    if available.is_empty() {
        dialog.line("导出已停用", "请复核上方提示，修改输入后再计算。");
        dialog.show("", false).await;
        return Ok(());
    }
    // A response with the wrong tool identity or a failed quality check
    // still needs the original parameters for correction.
    super::drafts::complete(tool);
    let png = field(figures, "png_base64");
    let svg = field(figures, "svg");
    let url = if png.starts_with("iVBORw0KGgo") {
        Some(format!("data:image/png;base64,{png}"))
    } else if svg.starts_with("<svg ") {
        Some(format!("data:image/svg+xml,{}", encode(svg)))
    } else {
        None
    };
    if let Some(url) = url {
        // Keep server-generated charts in an image context, never as active DOM.
        let img = child(&dialog.body, "img", "", "");
        attr(&img, "alt", "计算生成的图表预览");
        attr(&img, "src", &url);
        img.style().set_property("max-width", "100%")?;
    }
    dialog.line(
        "人工复核",
        "请核对方法假设与数据来源。完整结果可能包含输入内容，请妥善保存。",
    );
    let wrap = child(&dialog.body, "label", "form-group", "导出内容");
    let chooser = child(&wrap, "select", "", "").unchecked_into::<HtmlSelectElement>();
    for (id, caption) in available {
        attr(&child(&chooser, "option", "", caption), "value", id);
    }
    if dialog.show("下载结果", false).await && tool.current() {
        save(&tool.id, result, &chooser.value())?;
    }
    Ok(())
}
