use super::{
    Tool,
    drafts::{self, Inputs},
    report,
};
use crate::{api, dialog::Dialog, dom::*};
use serde_json::{Value, json};
use web_sys::HtmlTextAreaElement;

pub(super) fn guide(id: &str) -> &'static str {
    if id.starts_with("data.") {
        "columns 按顺序列出列名，rows 每行给出等长的观测值。缺失项用 null 表示。进行降维或聚类前请检查量纲和异常值。"
    } else if id.starts_with("r.survival.") {
        "按受试者顺序填写时间与事件，1 表示观察到事件，0 表示删失。若有协变量，每个数组对应一列。"
    } else if id.starts_with("figure") {
        "按示例填写图表参数。生成图表时可将 formats 设为 [\"svg\", \"png\"]。请先复核图幅、标签、字体和分辨率。"
    } else if id.starts_with("standard.") {
        "请提供真实书目信息或待检查的文本。工具只检查所提供的内容，引用与原文是否相符仍需人工核对。"
    } else {
        "各数组元素需要是数值。请核对分组、样本独立性与缺失值处理方式。"
    }
}

pub(super) fn pretty(data: &Value) -> String {
    serde_json::to_string_pretty(data).unwrap_or_default()
}
pub(super) fn options(manifest: &Value) -> String {
    let mut lines = Vec::new();
    for key in ["inputs", "outputs"] {
        for item in manifest[key].as_array().into_iter().flatten() {
            let name = field(item, "name");
            let kind = field(item, "type");
            let required = if item["required"] == true {
                "必填"
            } else {
                "可选"
            };
            let default = item
                .get("default")
                .map(|v| format!("，默认 {v}"))
                .unwrap_or_default();
            let desc = field(item, "description");
            lines.push(format!("{name}　{kind}（{required}{default}） {desc}"));
        }
    }
    lines.join("\n")
}

fn external_example(meta: &Value) -> Value {
    let mut params = json!({});
    for arg in meta["inputs"].as_array().into_iter().flatten() {
        let key = field(arg, "name");
        if key == "input" {
            continue;
        }
        match (field(meta, "id"), key) {
            ("python-data-analysis" | "r-data-analysis", "tool-kind") => {
                params[key] = json!("all-light")
            }
            ("python-data-analysis" | "r-data-analysis", "clusters") => (),
            ("heatmap" | "r-heatmap" | "umap" | "r-umap", "tool-kind") => (),
            _ if arg.get("default").is_some() => params[key] = arg["default"].clone(),
            _ if arg["required"] == true => params[key] = Value::Null,
            _ => (),
        }
    }
    params
}

fn parse(text: &str, numeric: bool) -> Result<Value, String> {
    let data: Value = if numeric {
        crate::statistics::numeric_json::parse(text)
    } else {
        serde_json::from_str(text)
    }
    .map_err(|e| {
        if e.is_data() || e.line() == 0 {
            return "请检查数值范围和精度、重复字段或嵌套层数。".to_owned();
        }
        format!(
            "第 {} 行第 {} 列的 JSON 格式有误，请检查引号、逗号和括号。",
            e.line(),
            e.column()
        )
    })?;
    if !data.is_object() {
        return Err("请用大括号包围参数，填写一个完整的 JSON 对象。".to_owned());
    }
    Ok(data)
}

fn request(native: bool, params: &Value, table: &str, format: &str) -> Value {
    if native {
        return json!({"dry_run":true,"parameters":params});
    }
    let mut body = json!({"parameters":params});
    if !table.trim().is_empty() {
        body["input"] = json!(table);
        body["input_format"] = json!(
            if table.lines().next().is_some_and(|line| line.contains('\t')) {
                "tsv"
            } else {
                "csv"
            }
        );
    }
    if !format.trim().is_empty() {
        body["output_format"] = json!(format.trim());
    }
    body
}

fn valid(preview: &Value, id: &str, lang: &str, blank_example: bool) -> bool {
    preview["tool_id"] == id
        && preview["language"] == lang
        && preview["status"] == "prepared"
        && preview["dry_run"] == true
        && preview["executed"] == false
        && if lang == "rust" {
            preview["uses_example"] == false || (preview["uses_example"] == true && blank_example)
        } else {
            preview.get("approval").is_none()
        }
}

fn extra(
    dlg: &Dialog,
    meta: &Value,
    table: &str,
    format: &str,
) -> (Option<HtmlTextAreaElement>, Option<HtmlTextAreaElement>) {
    let has = |list: &str, name: &str| {
        meta[list]
            .as_array()
            .into_iter()
            .flatten()
            .any(|p| p["name"] == name)
    };
    // A manifest change may remove a field. Keep restored values visible
    // so that an old table or format can never be sent from a hidden field.
    let input = (has("inputs", "input") || !table.is_empty()).then(|| {
        let field = dlg.field("输入表格（CSV 或 TSV 文本）", table, 5);
        field.set_placeholder("直接粘贴表格，请勿填写本地路径。");
        field
    });
    let output = (has("outputs", "output") || !format.is_empty()).then(|| {
        let field = dlg.field("输出格式（按清单填写扩展名）", format, 1);
        field.set_placeholder("例如 json、txt 或 png，可选项可留空");
        field
    });
    (input, output)
}

async fn preflight_report(name: &str, result: &Value) {
    let dialog = Dialog::new(&format!("{name} · 预检通过"));
    dialog.line(
        "执行状态",
        "已检查参数，未启动脚本。脚本和依赖检查需要在服务端命令行授权。",
    );
    let status = match field(result, "dependency_status") {
        "none_declared" => "工具未声明依赖",
        "missing_runtime" => "未找到解释器",
        _ => "尚未检查依赖是否可用",
    };
    dialog.line("依赖状态", status);
    dialog.line("预检修订号", field(result, "revision"));
    dialog.line(
        "有效范围",
        "结果只对应本次预检的修订。工具替换或停用后，请刷新清单并重新预检。",
    );
    dialog.line("内容摘要（SHA-256）", field(result, "digest"));
    dialog.line("缺少的运行环境", field(result, "missing_runtime"));
    dialog.line("清单声明的依赖", &strings(result, "dependencies"));
    dialog.line("传入参数", &strings(result, "arguments"));
    dialog.line("执行须知", field(result, "warning"));
    dialog.show("", false).await;
}

pub(super) async fn prepare(tool: &Tool, meta: &Value) -> Ui {
    let native = tool.native();
    let name = field(meta, "name");
    let example = if native {
        meta["example"].clone()
    } else {
        external_example(meta)
    };
    let initial = Inputs {
        text: pretty(&example),
        ..Inputs::default()
    };
    let description = if native {
        field(meta, "description").into()
    } else {
        options(meta)
    };
    let Some(mut values) = drafts::recover(tool, &description, &initial).await else {
        return Ok(());
    };
    let mut error = String::new();
    let endpoint = format!("{}/prepare", tool.route);
    while tool.current() {
        let editor = Dialog::new(&format!("{name} · 检查参数"));
        editor.line("用途", field(meta, "description"));
        if native {
            editor.line("填写方法", guide(&tool.id));
        } else {
            let state = tool.external().ok_or("请重新选择工具。")?;
            editor.line("当前修订号", &state.revision);
            editor.line("仅检查参数","仅按已导入的工具清单校验。请填写标量参数，输入表格和输出格式请在下方单独填写。不支持路径、脚本或命令。");
            editor.line("工具清单", &options(meta));
        }
        if !error.is_empty() {
            attr(
                &child(&editor.body, "p", "text-warning", &error),
                "role",
                "alert",
            );
        }
        let area = editor.field(
            if native {
                "参数（JSON）"
            } else {
                "参数（JSON，可留空对象）"
            },
            &values.text,
            if native { 10 } else { 5 },
        );
        attr(&area, "spellcheck", "false");
        let (input, output) = if native {
            (None, None)
        } else {
            extra(&editor, meta, &values.table, &values.format)
        };
        let accepted = editor.show("检查参数", false).await;
        if !tool.current() {
            return Ok(());
        }
        let next = Inputs {
            text: area.value(),
            table: input.map(|field| field.value()).unwrap_or_default(),
            format: output.map(|field| field.value()).unwrap_or_default(),
        };
        // Save before parsing so syntax errors and a failed preflight never
        // erase an edit. Opening and closing an example isn't an edit.
        if next == initial && next != values {
            // An explicit return to the example replaces the saved edit.
            drafts::complete(tool);
        } else if next != initial && (accepted || next != values) {
            drafts::save(tool, name, &next);
            if !accepted {
                notify("输入已保留在本窗口的「工具草稿」中。");
            }
        }
        if !accepted {
            return Ok(());
        }
        values = next;
        let params = match parse(
            &values.text,
            native && crate::statistics::numeric_json::numeric_tool(&tool.id),
        ) {
            Ok(data) => data,
            Err(message) => {
                error = message;
                continue;
            }
        };
        let mut req = request(native, &params, &values.table, &values.format);
        if native {
            req["expected_revision"] = json!(tool.revision());
        } else {
            let state = tool.external().ok_or("请重新选择工具。")?;
            req = json!({"digest":state.digest,"revision":state.revision,"request":req});
        }
        // The local CLI can replace an installation while this dialog is
        // open. Never resubmit the previous edit to a changed snapshot.
        if tool.latest().await?.is_none() {
            return Ok(());
        }
        let response = tool.project.request("POST", &endpoint, Some(&req)).await;
        if !tool.current() {
            return Ok(());
        }
        // Also guard a late reply, including parameter errors from the
        // replacement. Only an unchanged preflight may reopen the editor.
        if tool.latest().await?.is_none() {
            return Ok(());
        }
        let preview = match response {
            Ok(p) => p,
            Err(message) => {
                error = api::reason(&message);
                continue;
            }
        };
        if !native
            && !tool
                .external()
                .is_some_and(|s| s.matches_plan(&preview, &tool.project.id, &tool.lang, &tool.id))
        {
            tool.changed().await;
            return Ok(());
        }
        if !valid(&preview, &tool.id, &tool.lang, example == json!({})) {
            error = "预检结果与输入不符。请核对示例并填写待计算的数据。".into();
            continue;
        }
        if !native {
            drafts::complete(tool);
            preflight_report(name, &preview).await;
            return Ok(());
        }
        if preview["revision"] != tool.revision() || !preview["preview_only"].is_boolean() {
            super::refresh();
            return Err("工具设置已更新，请重新选择工具。".into());
        }
        let review = Dialog::new(&format!("{name} · 参数检查通过"));
        review.line("工作区", &tool.project.display_name);
        let reviewed_text = if crate::statistics::numeric_json::numeric_tool(&tool.id) {
            serde_json::to_string_pretty(&crate::statistics::numeric_json::MeasurementJson::new(
                &params,
            ))
            .map_err(|_| "无法显示核对过的参数。")?
        } else {
            pretty(&params)
        };
        if preview["preview_only"] == true {
            drafts::complete(tool);
            review.line("仅预检", "如需计算，请先在「详情与设置」中更改工作区模式。");
            review
                .field("检查过的参数", &reviewed_text, 7)
                .set_read_only(true);
            review.show("", false).await;
            return Ok(());
        }
        review.line(
            "计算方式",
            "Rust 内置工具。请确认使用的数据、列顺序和所选方法。",
        );
        if params == example && example != json!({}) {
            review.line(
                "使用示例",
                "当前参数仍与内置示例相同。若要分析自己的数据，请取消并修改参数。",
            );
        }
        // Show the same numeric spellings that will be sent to Rust.
        let verified = review.field("即将计算的参数", &reviewed_text, 7);
        verified.set_read_only(true);
        if !review.show("确认计算", false).await {
            error.clear();
            continue;
        }
        if !tool.current() || tool.latest().await?.is_none() {
            return Ok(());
        }
        let reviewed = json!({"expected_revision":tool.revision(), "parameters":params});
        let result = tool
            .project
            .request("POST", &format!("{}/run", tool.route), Some(&reviewed))
            .await;
        if !tool.current() || tool.latest().await?.is_none() {
            return Ok(());
        }
        match result {
            Ok(data) if data["revision"] == tool.revision() => {
                return report::present(tool, name, &data).await;
            }
            Ok(_) => return Err("工具修订号已更改，请重新预检。".into()),
            Err(e) => error = api::reason(&e),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn browser_never_builds_an_external_run_request() {
        let p = json!({"label":"x"});
        assert_eq!(
            request(false, &p, "a\tb\n1\t2", "png"),
            json!({"parameters":p,"input":"a\tb\n1\t2","input_format":"tsv","output_format":"png"})
        );
        assert_eq!(
            request(true, &p, "ignored", "ignored"),
            json!({"dry_run":true,"parameters":p})
        );
        assert!(parse("[]", false).is_err());
        assert!(parse("null", false).is_err());
        assert!(parse("bad", false).is_err());
        assert!(parse("{}", false).is_ok());
        let original = r#"{"data":[9.007199254740993e15]}"#;
        assert!(parse(original, true).unwrap_err().contains("精度"));
        assert!(parse(original, false).is_ok());
        assert!(
            parse(r#"{"x":1,"\u0078":2}"#, true)
                .unwrap_err()
                .contains("重复字段")
        );
        assert!(
            parse(r#"{"x":[1,]}"#, true)
                .unwrap_err()
                .contains("JSON 格式")
        );
    }
    #[test]
    fn confirmation_is_bound_to_identity_and_exact_example_semantics() {
        let mut preview = json!({"dry_run":true,"executed":false,"tool_id":"chart","language":"rust","status":"prepared","uses_example":true});
        assert!(valid(&preview, "chart", "rust", true));
        assert!(!valid(&preview, "chart", "rust", false));
        assert!(!valid(&preview, "other", "rust", true));
        preview["language"] = json!("python");
        assert!(valid(&preview, "chart", "python", false));
        preview["approval"] = json!("never");
        assert!(!valid(&preview, "chart", "python", false));
    }
}
