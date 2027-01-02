use super::{Method, View, add, attr};
use js_sys::{Array, Uint8Array};
use serde_json::{Value, json};
use std::fmt::Write;
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use web_sys::{Blob, BlobPropertyBag, Element, HtmlAnchorElement, HtmlElement, Url};

pub(super) enum Download {
    Report(Value),
    Figure {
        blob: Blob,
        url: String,
        spec: Value,
    },
}
impl Drop for Download {
    fn drop(&mut self) {
        if let Self::Figure { url, .. } = self {
            let _ = Url::revoke_object_url(url);
        }
    }
}

const METRICS: &[(&str, &str)] = &[
    ("count", "观测数"),
    ("mean", "均值"),
    ("std", "样本标准差"),
    ("min", "最小值"),
    ("max", "最大值"),
    ("median", "中位数"),
    ("statistic", "统计量"),
    ("p_value", "P 值"),
    ("degrees_of_freedom", "自由度"),
    ("effect_size", "Cohen’s d"),
    ("f_statistic", "F 统计量"),
    ("df_between", "组间自由度"),
    ("df_within", "组内自由度"),
    ("slope", "斜率"),
    ("intercept", "截距"),
    ("r_squared", "决定系数 R²"),
    ("n", "观测数"),
    ("total_subjects", "总人数"),
    ("total_events", "事件数"),
    ("median_survival", "中位生存时间"),
    ("observed", "第一组观察事件数"),
    ("expected", "第一组预期事件数"),
    ("variance", "方差"),
    ("log_likelihood", "对数部分似然"),
    ("n_subjects", "总人数"),
    ("n_events", "事件数"),
    ("ties", "并列事件处理"),
];

fn metrics(result: &Value) -> impl Iterator<Item = (&'static str, &Value)> {
    METRICS
        .iter()
        .filter_map(|&(key, label)| result.get(key).map(|v| (label, v)))
}
fn raw(value: &Value) -> String {
    match value {
        Value::Number(n) => super::numeric_json::number_text(n),
        Value::String(s) if s == "breslow" => "Breslow".into(),
        _ => "无法估计".into(),
    }
}
fn fmt(value: &Value) -> String {
    let Some(n) = value.as_f64() else {
        return raw(value);
    };
    if n == 0. {
        return "0".into();
    }
    let exp = n.abs().log10().floor() as i32;
    if !(-4..=6).contains(&exp) {
        return format!("{n:.6e}");
    }
    let places = (6 - exp) as usize;
    let text = format!("{n:.places$}");
    if places == 0 {
        return text;
    }
    let label = text.trim_end_matches('0').trim_end_matches('.');
    // A rounded probability, R² or ratio must not look exactly equal
    // to one when the downloadable estimate is still distinguishable.
    if matches!(label, "1" | "-1") && n.abs() != 1. {
        return raw(value);
    }
    label.to_owned()
}

#[test]
fn summary_keeps_estimates_distinct_from_exact_one() {
    for n in [0.9999999990686774, 1.0000000000000002, -0.9999999990686774] {
        let value = json!(n);
        assert_eq!(fmt(&value), raw(&value));
        let csv = csv(&json!({"action":"stats.ttest","output":{"statistic":n}}));
        assert!(csv.contains(&raw(&value)));
    }
    assert_eq!(fmt(&json!(1.)), "1");
    assert_eq!(fmt(&json!(-1.)), "-1");
    assert_eq!(fmt(&json!(0.03125)), "0.03125");
}

fn csv_record(out: &mut String, fields: &[String]) {
    for (i, value) in fields.iter().enumerate() {
        if i != 0 {
            out.push(',');
        }
        out.push('"');
        out.push_str(&value.replace('"', "\"\""));
        out.push('"');
    }
    out.push_str("\r\n");
}

// Export all details at full precision. Column labels are prefixed by their
// ordinal in the source table so a heading cannot become a spreadsheet formula.
pub(super) fn csv(report: &Value) -> String {
    let output = &report["output"];
    let mut text = String::from("\u{feff}");
    let mut headers = vec!["分析方法".to_owned(), "需人工复核".to_owned()];
    let mut values = vec![
        report["action"].as_str().unwrap_or_default().to_owned(),
        "是".to_owned(),
    ];
    for (label, value) in metrics(output) {
        headers.push(label.to_owned());
        values.push(raw(value));
    }
    let n = values.len();
    if let Some(points) = output["time_points"].as_array().filter(|v| !v.is_empty()) {
        headers.extend(
            [
                "时间",
                "在险",
                "事件",
                "删失",
                "生存率",
                "95% 下限",
                "95% 上限",
            ]
            .map(String::from),
        );
        csv_record(&mut text, &headers);
        for p in points {
            values.truncate(n);
            values.extend(
                [
                    "time",
                    "at_risk",
                    "events",
                    "censored",
                    "survival_prob",
                    "confidence_lower",
                    "confidence_upper",
                ]
                .map(|key| raw(&p[key])),
            );
            csv_record(&mut text, &values);
        }
    } else if let Some(coefficients) = output["coefficients"].as_array() {
        headers.extend(
            [
                "协变量",
                "系数",
                "标准误",
                "HR",
                "95% 下限",
                "95% 上限",
                "P 值",
            ]
            .map(String::from),
        );
        csv_record(&mut text, &headers);
        for (i, b) in coefficients.iter().enumerate() {
            values.truncate(n);
            let interval = &output["confidence_intervals"][i];
            values.extend([
                report["columns"][i + 2]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
                raw(b),
                raw(&output["standard_errors"][i]),
                raw(&output["hazard_ratios"][i]),
                raw(&interval[0]),
                raw(&interval[1]),
                raw(&output["p_values"][i]),
            ]);
            csv_record(&mut text, &values);
        }
    } else {
        csv_record(&mut text, &headers);
        csv_record(&mut text, &values);
    }
    text
}

fn blob(bytes: &[u8], mime: &str) -> Result<Blob, JsValue> {
    let options = BlobPropertyBag::new();
    options.set_type(mime);
    let parts = Array::new();
    parts.push(&Uint8Array::from(bytes));
    Blob::new_with_u8_array_sequence_and_options(&parts, &options)
}

fn grid(parent: &Element, name: &str, headers: &[&str]) -> HtmlElement {
    let region = add(parent, "div", "");
    region.set_class_name("result-table");
    attr(&region, "role", "region");
    attr(&region, "aria-label", name);
    if headers.len() > 2 {
        region.set_tab_index(0);
        attr(&region, "aria-describedby", "table-help");
    }
    let table = add(&region, "table", "");
    let tr = add(&add(&table, "thead", ""), "tr", "");
    for h in headers {
        attr(&add(&tr, "th", h), "scope", "col");
    }
    add(&table, "tbody", "")
}
fn row<const N: usize>(body: &Element, fields: [String; N]) {
    let tr = add(body, "tr", "");
    for value in fields {
        add(&tr, "td", &value);
    }
}
fn svg(parent: &Element, tag: &str, attrs: &[(&str, &str)]) -> Element {
    let node = parent
        .owner_document()
        .expect("attached output")
        .create_element_ns(Some("http://www.w3.org/2000/svg"), tag)
        .expect("static SVG tag");
    for &(name, value) in attrs {
        attr(&node, name, value);
    }
    parent.append_child(&node).expect("SVG container");
    node
}

fn survival(output: &Element, points: &[Value]) {
    let chart = svg(
        output,
        "svg",
        &[
            ("class", "chart"),
            ("role", "img"),
            ("aria-label", "Kaplan–Meier 生存曲线"),
        ],
    );
    // The nested plotting area scales independently of the label font.
    let plot = svg(
        &chart,
        "svg",
        &[
            ("class", "plot"),
            ("x", "15%"),
            ("width", "80%"),
            ("y", "26"),
            ("height", "150"),
            ("viewBox", "0 0 415 150"),
            ("preserveAspectRatio", "none"),
        ],
    );
    for (pos, y, label) in [
        ("0", "30", "100%"),
        ("75", "105", "50%"),
        ("150", "180", "0%"),
    ] {
        svg(
            &plot,
            "line",
            &[("x1", "0"), ("x2", "415"), ("y1", pos), ("y2", pos)],
        );
        svg(
            &chart,
            "text",
            &[("x", "15%"), ("dx", "-6"), ("y", y), ("text-anchor", "end")],
        )
        .set_text_content(Some(label));
    }
    let end = &points[points.len() - 1]["time"];
    let max = end.as_f64().unwrap_or_default();
    let mut path = String::from("M0 0");
    for p in points {
        let x = if max == 0. {
            0.
        } else {
            415. * p["time"].as_f64().unwrap_or_default() / max
        };
        let y = 150. * (1. - p["survival_prob"].as_f64().unwrap_or_default());
        let _ = write!(path, "H{x:.6}V{y:.6}");
    }
    svg(&plot, "path", &[("d", &path)]);
    svg(&chart, "text", &[("x", "15%"), ("y", "200")]).set_text_content(Some("0"));
    svg(
        &chart,
        "text",
        &[("x", "95%"), ("y", "200"), ("text-anchor", "end")],
    )
    .set_text_content(Some(&format!("时间  {}", fmt(end))));
}

impl View {
    pub(super) fn render(
        &self,
        method: Method,
        mut data: Value,
        columns: Vec<String>,
    ) -> Result<Download, String> {
        let output = self.el("output");
        let result = &data["output"];
        if method.plot() {
            super::figures::steps(&output, result);
            if let Some(issues) = result["audit"]["issues"].as_array() {
                for issue in issues {
                    if let Some(message) = issue["message"].as_str() {
                        add(&output, "p", message);
                    }
                }
            }
            if data["status"] == "error"
                || !matches!(result["audit"]["verdict"].as_str(), Some("PASS" | "WARN"))
            {
                return Err("图表未通过质量检查，已禁止导出。".into());
            }
            let error = "未能生成该格式，请核对数据和字体。";
            let image = if self.select("format").value() == "png" {
                let encoded = result["png_base64"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or(error)?;
                let bytes = web_sys::window()
                    .ok_or(error)?
                    .atob(encoded)
                    .map_err(|_| error)?
                    .chars()
                    .map(|c| c as u8)
                    .collect::<Vec<_>>();
                blob(&bytes, "image/png")
            } else {
                blob(
                    result["svg"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .ok_or(error)?
                        .as_bytes(),
                    "image/svg+xml",
                )
            }
            .map_err(|_| error)?;
            let url = Url::create_object_url_with_blob(&image).map_err(|_| error)?;
            let img = add(&output, "img", "");
            img.set_class_name("preview");
            attr(
                &img,
                "alt",
                result["description"].as_str().unwrap_or("图表预览"),
            );
            attr(&img, "src", &url);
            self.el("save-spec").set_hidden(!result["spec"].is_object());
            return Ok(Download::Figure {
                blob: image,
                url,
                spec: result["spec"].clone(),
            });
        }
        if metrics(result).next().is_none() {
            return Err("未收到完整的统计结果，请重新计算。".into());
        }
        let points = result["time_points"].as_array().filter(|v| !v.is_empty());
        if let Some(points) = points {
            survival(&output, points);
        }
        let body = grid(&output, "统计摘要", &["指标", "结果"]);
        for (label, value) in metrics(result) {
            row(&body, [label.to_owned(), fmt(value)]);
        }
        if let Some(points) = points {
            self.el("table-help").set_hidden(false);
            let body = grid(
                &output,
                "生存曲线明细",
                &["时间", "在险", "事件", "删失", "生存率", "95% 区间"],
            );
            for p in points.iter().take(500) {
                row(
                    &body,
                    [
                        fmt(&p["time"]),
                        fmt(&p["at_risk"]),
                        fmt(&p["events"]),
                        fmt(&p["censored"]),
                        fmt(&p["survival_prob"]),
                        format!(
                            "{} – {}",
                            fmt(&p["confidence_lower"]),
                            fmt(&p["confidence_upper"])
                        ),
                    ],
                );
            }
            if points.len() > 500 {
                add(&output, "p", "仅显示前 500 行，导出文件包含全部结果。");
            }
        }
        if let Some(coefficients) = result["coefficients"].as_array() {
            self.el("table-help").set_hidden(false);
            let body = grid(
                &output,
                "Cox 回归系数",
                &["协变量", "系数", "标准误", "HR", "95% 区间", "P 值"],
            );
            for (i, b) in coefficients.iter().enumerate() {
                let ci = &result["confidence_intervals"][i];
                let name = columns
                    .get(i + 2)
                    .ok_or("协变量与系数数量不符，请重新计算。")?;
                row(
                    &body,
                    [
                        name.clone(),
                        fmt(b),
                        fmt(&result["standard_errors"][i]),
                        fmt(&result["hazard_ratios"][i]),
                        format!("{} – {}", fmt(&ci[0]), fmt(&ci[1])),
                        fmt(&result["p_values"][i]),
                    ],
                );
            }
        }
        data["action"] = json!(method.action);
        data["columns"] = json!(columns);
        Ok(Download::Report(data))
    }
    pub(super) fn export(&self) -> Result<(), JsValue> {
        let download = self.download.borrow();
        let (body, format) = match download.as_ref() {
            None => return Ok(()),
            Some(Download::Figure { blob, .. }) => (blob.clone(), self.select("format").value()),
            Some(Download::Report(report)) if self.select("export-format").value() == "csv" => (
                blob(csv(report).as_bytes(), "text/csv;charset=utf-8")?,
                "csv".into(),
            ),
            Some(Download::Report(report)) => (
                blob(
                    &serde_json::to_vec_pretty(&super::numeric_json::MeasurementJson::new(report))
                        .map_err(|_| "无法生成统计报告。")?,
                    "application/json",
                )?,
                "json".into(),
            ),
        };
        let link = super::document()?
            .create_element("a")?
            .dyn_into::<HtmlAnchorElement>()?;
        let url = Url::create_object_url_with_blob(&body)?;
        link.set_href(&url);
        link.set_download(&format!("{}.{format}", self.method().action));
        link.click();
        let revoke = Closure::once_into_js(move || {
            let _ = Url::revoke_object_url(&url);
        });
        if let Some(window) = web_sys::window() {
            window.set_timeout_with_callback_and_timeout_and_arguments_0(
                revoke.unchecked_ref(),
                10_000,
            )?;
        }
        Ok(())
    }
}
