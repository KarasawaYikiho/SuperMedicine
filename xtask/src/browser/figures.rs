//! Drive the actual statistics dialog, verify its downloads, then reselect
//! them as local files. SVG keeps these tests independent of installed fonts.
use super::{cdp::Page, isolated, scenario::download};
use crate::Result;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Output, Stdio},
};

const INPUT: &str = "stats:#inspect-source";
const RUN: &str = "stats:#inspect-run";
const RESULT: &str = "stats:#inspect-result";
const SAVE: &str = "stats:#inspect-export";

fn close(page: &mut Page) -> Result<()> {
    page.key("Escape", 0)?;
    page.until("#statistics-dialog", "e && !e.open")
}

fn drafts(page: &mut Page) -> Result<()> {
    page.fill("#global-ws-select", "")?;
    page.click("#open-statistics")?;
    page.click("stats:#inspect-figure > summary")?;
    page.until(
        "body",
        "window.dispatchEvent(new Event('beforeunload',{cancelable:true}))",
    )?;
    page.fill("stats:#inspect-width", "5")?;
    close(page)?;
    page.fill("#global-ws-select", "demo")?;
    // Only the detached, unassigned draft is dirty.
    page.reject_reload()?;
    page.click("#open-statistics")?;
    page.value("stats:#inspect-width", "")?;
    page.value("stats:#values", "")?;
    close(page)?;
    page.fill("#global-ws-select", "")?;
    page.click("#open-statistics")?;
    page.value("stats:#inspect-width", "5")?;
    page.fill("stats:#inspect-width", "")?;
    page.until(
        "body",
        "window.dispatchEvent(new Event('beforeunload',{cancelable:true}))",
    )?;
    page.fill("stats:#inspect-dpi", "600")?;
    page.reject_reload()?;
    page.value("stats:#inspect-dpi", "600")?;
    page.fill("stats:#method", "line")?;
    // Force both input events into one task, independent of the CDP round-trip time.
    page.until(
        "stats:#values",
        r#"(()=>{
        const title = e.getRootNode().querySelector('#title');
        e.value = '0,1,2\n2,4,6';
        e.dispatchEvent(new Event('input',{bubbles:true}));
        title.value = 'Unassigned';
        title.dispatchEvent(new Event('input',{bubbles:true}));
        return true;
    })()"#,
    )?;
    page.until("stats:#preview", "e && !e.hidden")?;
    page.until("stats:#mapping", "e && !e.hidden")?;
    page.click("stats:#mapping input[value='2']")?;
    page.fill("stats:#method", "stats.ttest")?;
    page.fill("stats:#layout", "columns")?;
    page.fill("stats:#mapping select", "2")?;
    page.fill("stats:#method", "line")?;
    page.until("stats:#mapping input[value='2']", "e && !e.checked")?;
    page.fill("stats:#method", "stats.ttest")?;
    page.value("stats:#layout", "columns")?;
    page.value("stats:#mapping select", "2")?;
    close(page)?;
    page.fill("#global-ws-select", "demo")?;
    page.click("#open-statistics")?;
    page.value("stats:#title", "")?;
    page.value("stats:#method", "stats.descriptive")?;
    close(page)?;
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: unassigned statistics, reload, preview and method selections"
    );
    Ok(())
}

fn late_figure(page: &mut Page) -> Result<()> {
    let before = page.figure_requests;
    let status = page.retain_node("stats:#result-status")?;
    page.hold_figure_response()?;
    page.text("stats:#result-status", "正在计算")?;
    close(page)?;
    super::scenario::create(page, "figure-b", "绘图乙")?;
    page.click("#open-statistics")?;
    page.value("stats:#values", "")?;
    page.value("stats:#title", "")?;
    page.fill("stats:#values", "10,20,30")?;
    page.release_intercept()?;
    page.await_retained_text(status, "计算完成")?;
    if page.figure_requests != before + 1 {
        return Err("Chart submission must issue exactly one figure request".into());
    }
    page.value("stats:#values", "10,20,30")?;
    page.until("stats:#download", "e.disabled")?;
    page.until("stats:#output", "!e.querySelector('img')")?;
    close(page)?;
    page.fill("#global-ws-select", "demo")?;
    page.click("#open-statistics")?;
    page.value("stats:#title", "Trial")?;
    page.text("stats:#source-name", "trial.csv")?;
    page.text("stats:#result-status", "计算完成")
}

fn late_inspection(page: &mut Page) -> Result<()> {
    let before = page.figure_requests;
    let status = page.retain_node(RESULT)?;
    page.inspect_then_switch("figure-b")?;
    page.value("#global-ws-select", "figure-b")?;
    page.click("#open-statistics")?;
    page.await_retained_text(status, "工作区已切换")?;
    if page.figure_requests != before {
        return Err("A detached file was submitted in a different workspace".into());
    }
    page.until(INPUT, "e.files.length===0")?;
    page.until(RESULT, "!e.textContent")?;
    close(page)?;
    page.fill("#global-ws-select", "demo")?;
    page.click("#open-statistics")?;
    page.text(RESULT, "工作区已切换")?;
    page.until(RUN, "!e.disabled")?;
    page.click(RUN)?;
    page.text(RESULT, "文件检查 · 未通过")?;
    if page.figure_requests != before + 1 {
        return Err("Explicit retry must issue exactly one file inspection".into());
    }
    Ok(())
}

fn precision(page: &mut Page, downloads: &Path) -> Result<()> {
    page.fill("stats:#method", "stats.ttest")?;
    page.fill(
        "stats:#values",
        "0,1\n9.313225746154785e-10,1.0000000009313226",
    )?;
    page.click("stats:#sample button.primary")?;
    page.text("stats:#output", "0.9999999990686774")?;

    page.fill("stats:#method", "stats.descriptive")?;
    let values = [
        "90.33333333333333",
        "1000000000000000128.0",
        "18446744073709551616.0",
    ];
    page.fill("stats:#values", &values.join(","))?;
    page.click("stats:#sample button.primary")?;
    page.text("stats:#result-status", "计算完成")?;
    page.fill("stats:#export-format", "csv")?;
    page.click("stats:#download")?;
    let csv = "stats.descriptive.csv";
    let saved = String::from_utf8(download(downloads, csv)?)?;
    if !values.iter().all(|v| saved.contains(&format!("\"{v}\""))) {
        return Err("Statistics CSV changed the minimum, median or maximum".into());
    }

    // Reuse the downloaded maximum as a single observation. Check the
    // spelling directly, as parsing it again can mask a round-trip error.
    page.fill("stats:#values", "")?;
    page.upload("stats:#source", &downloads.join(csv))?;
    page.text("stats:#source-name", csv)?;
    page.click("stats:#header")?;
    page.text("stats:#mapping select option[value='6']", "最大值")?;
    page.fill("stats:#mapping select", "6")?;
    page.click("stats:#sample button.primary")?;
    page.text("stats:#result-status", "计算完成")?;
    page.fill("stats:#export-format", "json")?;
    page.click("stats:#download")?;
    let report = String::from_utf8(download(downloads, "stats.descriptive.json")?)?;
    if report.matches(values[2]).count() != 4 {
        return Err("CSV reimport changed the JSON mean, median, minimum or maximum".into());
    }
    Ok(())
}

fn plot(page: &mut Page, dir: &Path, downloads: &Path) -> Result<()> {
    let csv = dir.join("trial.csv");
    // The last two x values are adjacent binary64 numbers. They must remain
    // distinct for the saved line specification to pass the real redraw.
    let raw = concat!(
        "\u{feff}x,\"Group, A\",excluded,Large\r\n0,2,skip-row-a,1000000000000000128.0\r\n",
        "90.33333333333331,6,skip-row-b,NA\r\n90.33333333333333,9,skip-row-c,18446744073709551616.0\r\n"
    );
    fs::write(&csv, raw)?;
    page.fill("stats:#values", "")?;
    page.click("stats:#clear")?;
    page.until("stats:#sample-preview", "e && !e.childNodes.length")?;
    for field in [
        "dimensions",
        "preview-note",
        "source-name",
        "error",
        "result-status",
        "mapping",
    ] {
        page.until(&format!("stats:#{field}"), "e && !e.textContent")?;
    }
    page.until(
        "stats:#output",
        "e?.querySelector('.placeholder') && !e.querySelector('table,img,svg')",
    )?;
    page.until("stats:#download", "e.disabled")?;
    page.until("stats:#export-format", "e.disabled")?;
    page.until("stats:#save-spec", "e.hidden")?;
    page.fill("stats:#method", "line")?;
    page.upload("stats:#source", &csv)?;
    page.text("stats:#source-name", "trial.csv")?;
    page.click("stats:#header")?;
    page.text("stats:#dimensions", "3 行 · 4 列")?;
    page.text("stats:#sample-preview", "Group, A")?;
    page.fill("stats:#mapping select", "0")?;
    page.until(
        "stats:#mapping input[value='0']",
        "e?.disabled && !e.checked",
    )?;
    page.click("stats:#mapping input[value='2']")?;
    page.click("stats:#sample button.primary")?;
    page.text("stats:#error", "第 2 行、第 3 列不是数值")?;
    page.until("stats:#download", "e?.disabled")?;
    page.until("stats:#save-spec", "e?.hidden")?;
    page.click("stats:#mapping input[value='2']")?;
    page.click("stats:#mapping input[value='1']")?;
    page.click("stats:#mapping input[value='3']")?;
    for (selector, value) in [
        ("stats:#title", "Trial"),
        ("stats:#x-label", "Day"),
        ("stats:#y-label", "Score"),
        ("stats:#figure-caption", "Trial <A> & B"),
        ("stats:#panel-label", "(A)"),
        ("stats:#format", "svg"),
    ] {
        page.fill(selector, value)?;
    }
    page.fill("stats:#method", "scatter")?;
    page.fill("stats:#method", "line")?;
    page.until("stats:#mapping input[value='1']", "e.checked")?;
    page.until("stats:#mapping input[value='2']", "!e.checked")?;
    late_figure(page)?;
    page.text("stats:#output", "存在缺失观测")?;
    page.until(
        "stats:#output img.preview",
        "e?.complete && e.naturalWidth>0 && e.alt==='Trial <A> & B'",
    )?;
    page.click("stats:#output .figure-steps > summary")?;
    for step in ["面板标注 · 完成", "质量检查 · 完成", "导出 · 完成"] {
        page.text("stats:#output .figure-steps", step)?;
    }
    page.click("stats:#save-spec")?;
    let bytes = download(downloads, "figure-spec.json")?;
    let saved = std::str::from_utf8(&bytes)?;
    let spec: Value = serde_json::from_slice(&bytes)?;
    if spec["kind"] != "line"
        || spec["panel_label"] != "(A)"
        || spec["description"] != "Trial <A> & B"
        || spec["x"].as_array().map(Vec::len) != Some(3)
        || spec["x"][0] != 0.0
        || !saved.contains("90.33333333333331")
        || !saved.contains("90.33333333333333")
        || spec["series"].as_array().map(Vec::len) != Some(2)
        || spec["series"][0] != json!({"name":"Group, A","values":[2.0,6.0,9.0]})
        || spec["series"][1]["name"] != "Large"
        || !saved
            .split_whitespace()
            .collect::<String>()
            .contains(r#""values":[1000000000000000128.0,null,18446744073709551616.0]"#)
        || spec.to_string().contains("skip-row")
        || fs::read(&csv)? != raw.as_bytes()
    {
        return Err("Chart specification lost a selection or included unselected data".into());
    }
    page.click("stats:#download")?;
    let svg = String::from_utf8(download(downloads, "line.svg")?)?;
    if !svg.contains(">(A)</text>") || !svg.contains("<desc>Trial &lt;A&gt; &amp; B</desc>") {
        return Err("Original SVG missing its label or escaped caption".into());
    }
    page.fill("stats:#title", "Changed")?;
    page.until("stats:#download", "e?.disabled")?;
    page.until("stats:#save-spec", "e?.hidden")?;
    page.until("stats:#output", "e && !e.querySelector('img')")?;
    Ok(())
}

fn relabel(page: &mut Page, app: &Path, dir: &Path, downloads: &Path) -> Result<()> {
    page.click("stats:#inspect-figure > summary")?;
    page.upload(INPUT, &downloads.join("figure-spec.json"))?;
    page.text(RUN, "添加编号")?;
    page.until(SAVE, "e?.disabled")?;
    page.fill("stats:#inspect-label", "")?;
    page.click(RUN)?;
    page.text(RESULT, "请输入面板编号")?;
    page.until(SAVE, "e?.disabled")?;
    page.fill("stats:#inspect-label", "(B)")?;
    page.click(RUN)?;
    page.text(RESULT, "面板标注")?;
    page.click(SAVE)?;
    let svg = String::from_utf8(download(downloads, "figure-labelled.svg")?)?;
    if !svg.contains(">(B)</text>")
        || svg.contains(">(A)</text>")
        || !svg.contains(">Trial</text>")
        || !svg.contains("<desc>Trial &lt;A&gt; &amp; B</desc>")
    {
        return Err("The saved specification was not redrawn with the new label".into());
    }
    let labelled = downloads.join("figure-labelled.svg");
    let checked = audit(app, dir, &labelled, "{}")?;
    if !checked.status.success()
        || serde_json::from_slice::<Value>(&checked.stdout)?["output"]["verdict"] != "PASS"
    {
        return Err("Re-imported SVG did not pass the CLI audit".into());
    }
    page.upload(INPUT, &labelled)?;
    page.text(RUN, "检查图表")?;
    page.until(SAVE, "e?.disabled")?;
    page.until(RESULT, "e && !e.textContent")?;
    page.click(RUN)?;
    page.text(RESULT, "文件检查 · 通过")?;
    page.text(RESULT, "SVG ·")
}

fn inspect(page: &mut Page, dir: &Path, downloads: &Path) -> Result<()> {
    let active = dir.join("active.svg");
    fs::write(
        &active,
        r#"<svg xmlns="http://www.w3.org/2000/svg"><script>throw Error('unexpected execution')</script><rect width="2" height="2"/></svg>"#,
    )?;
    page.upload(INPUT, &active)?;
    page.click(RUN)?;
    page.text(RESULT, "文件检查 · 未通过")?;
    page.text(RESULT, "未执行或显示")?;
    page.until(
        RESULT,
        "e && !e.querySelector('svg, script, img, object, iframe')",
    )?;
    // The theme fixture is a real one-pixel PNG with no physical resolution.
    // At the lower target size it supplies exactly 100 pixels per inch.
    let pixel = downloads.join("pixel.png");
    page.upload(INPUT, &pixel)?;
    page.until(SAVE, "e?.disabled")?;
    page.fill("stats:#inspect-height", "0.01")?;
    for width in ["0.001", "1000.01"] {
        page.fill("stats:#inspect-width", width)?;
        page.click(RUN)?;
        page.text(RESULT, "0.01 至 1000 英寸")?;
        page.until(SAVE, "e?.disabled")?;
    }
    page.fill("stats:#inspect-width", "0.01")?;
    page.fill("stats:#inspect-dpi", "101")?;
    page.click(RUN)?;
    page.text(RESULT, "文件检查 · 未通过")?;
    page.text(RESULT, "有效分辨率不足")?;
    page.fill("stats:#inspect-dpi", "100")?;
    page.until(SAVE, "e?.disabled")?;
    page.until(RESULT, "e && !e.textContent")?;
    page.click(RUN)?;
    page.text(RESULT, "文件检查 · 需复核")?;
    page.text(RESULT, "100.00 × 100.00 dpi")?;
    page.click(SAVE)?;
    let report: Value = serde_json::from_slice(&download(downloads, "figure-audit.json")?)?;
    let out = &report["output"];
    let expected: String = Sha256::digest(fs::read(&pixel)?)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if report["action"] != "figure-check.audit"
        || out["verdict"] != "WARN"
        || out["size_px"] != json!([1, 1])
        || out["effective_dpi"] != json!([100.0, 100.0])
        || out["sha256"] != expected
        || out.get("path").is_some()
        || out.get("file").is_some()
        || out.get("base64").is_some()
    {
        return Err("Image audit failed to describe the selected PNG safely".into());
    }
    page.fill("stats:#inspect-width", "1000")?;
    page.click(RUN)?;
    page.text(RESULT, "文件检查 · 未通过")?;
    page.text(RESULT, "有效分辨率不足")
}

fn audit(app: &Path, dir: &Path, file: &Path, options: &str) -> Result<Output> {
    let mut child = isolated(app, dir)
        .current_dir(dir)
        .env("SM_DATA_DIR", dir.join("figure-audit-data"))
        .args(["figure", "figure-check.audit", "--file"])
        .arg(file)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    child
        .stdin
        .take()
        .ok_or("Missing chart stdin")?
        .write_all(options.as_bytes())?;
    Ok(child.wait_with_output()?)
}

fn cli(app: &Path, dir: &Path, pixel: &Path) -> Result<()> {
    let valid = audit(
        app,
        dir,
        pixel,
        r#"{"target_inches":[0.01,0.01],"min_dpi":100}"#,
    )?;
    if !valid.status.success()
        || serde_json::from_slice::<Value>(&valid.stdout)?["output"]["verdict"] != "WARN"
    {
        return Err("Local image CLI rejected the lower target bound".into());
    }
    for invalid in ["0.001", "1e-320", "1000.01"] {
        let result = audit(
            app,
            dir,
            pixel,
            &format!(r#"{{"target_inches":[{invalid},1]}}"#),
        )?;
        if result.status.success() || !result.stdout.is_empty() {
            return Err("Out-of-range chart width reached the audit".into());
        }
    }
    // Windows device and UNC paths share the leading separator pair. Exercise
    // a real file through local aliases without probing any remote host.
    #[cfg(windows)]
    {
        let path = pixel.to_str().ok_or("Expected a Unicode test path")?;
        let path = path.strip_prefix(r"\\?\").unwrap_or(path);
        for prefix in [r"\\?\", r"//?/", r"/\?\", r"\/?\"] {
            let alias = format!("{prefix}{path}");
            let result = audit(app, dir, Path::new(&alias), "{}")?;
            if result.status.success()
                || !result.stdout.is_empty()
                || !String::from_utf8_lossy(&result.stderr).contains("本机普通文件")
            {
                return Err("Windows network/device prefix accepted for chart input".into());
            }
        }
    }
    if dir.join("figure-audit-data").exists() {
        return Err("Read-only CLI audit initialized storage".into());
    }
    Ok(())
}

pub(super) fn check(page: &mut Page, app: &Path, dir: &Path, downloads: &Path) -> Result<()> {
    cli(app, dir, &downloads.join("pixel.png"))?;
    drafts(page)?;
    page.click("[data-tab=chat]")?;
    page.fill("#chat-input", "Figure review draft")?;
    page.click("#open-statistics")?;
    precision(page, downloads)?;
    plot(page, dir, downloads)?;
    relabel(page, app, dir, downloads)?;
    inspect(page, dir, downloads)?;
    page.key("Escape", 0)?;
    page.until("#statistics-dialog", "e && !e.open")?;
    page.value("#chat-input", "Figure review draft")?;
    page.click("[data-tab=chat]")?;
    page.fill("#chat-input", "")?;
    page.fill("#global-ws-select", "figure-b")?;
    page.click("#open-statistics")?;
    page.value("stats:#values", "10,20,30")?;
    page.until(INPUT, "e.files.length===0")?;
    close(page)?;
    page.fill("#global-ws-select", "demo")?;
    page.click("#open-statistics")?;
    page.until(INPUT, "e.files.length===1 && e.files[0].name==='pixel.png'")?;
    page.text(RESULT, "文件检查 · 未通过")?;
    late_inspection(page)?;
    close(page)?;
    super::scenario::open_workspace_list(page)?;
    let old = "[data-action=delete-project][data-id=figure-b]";
    page.click(old)?;
    page.click(".app-dialog .btn-danger")?;
    page.count(old, 0)?;
    super::scenario::create(page, "figure-b", "同名新绘图")?;
    page.click("#open-statistics")?;
    page.value("stats:#values", "")?;
    close(page)?;
    println!(
        "[INFO]BROWSER_SCENARIO_PASSED: Welch display, exact CSV and JSON reimport, chart gaps, relabel, SVG and PNG checks, CLI and UI bounds"
    );
    Ok(())
}
