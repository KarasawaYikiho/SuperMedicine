"use strict";

// The embedded and standalone views share the same static layout and handler.
// Import only the two sections from the local page, never its scripts or head.
export async function createStatistics() {
    const response = await fetch("/statistics", { redirect: "error", mode: "same-origin" });
    if (!response.ok || !response.headers.get("content-type")?.startsWith("text/html")) throw Error();
    const page = new DOMParser().parseFromString(await response.text(), "text/html");
    const bar = page.querySelector("body > .stats-bar");
    const study = page.querySelector("body > .study");
    const back = bar?.querySelector('a[href="/"]');
    if (!back || !study || study.querySelector("script, iframe, object, embed")) throw Error();

    const dialog = document.createElement("dialog");
    dialog.id = "statistics-dialog";
    dialog.setAttribute("aria-label", "统计与绘图");
    const host = document.createElement("div");
    dialog.append(host);
    const root = host.attachShadow({ mode: "open" });
    const style = document.createElement("link");
    style.rel = "stylesheet";
    style.href = "/static/statistics.css";
    const loaded = new Promise((resolve, reject) => {
        style.onload = resolve;
        style.onerror = reject;
    });
    back.addEventListener("click", event => {
        event.preventDefault();
        dialog.close();
    });
    root.append(style, bar, study);
    document.body.append(dialog);
    try {
        await loaded;
        const hasInput = setup(root);
        return { show: () => dialog.showModal(), hasInput };
    } catch (error) {
        dialog.remove();
        throw error;
    }
}

function setup(root) {
    const $ = id => root.getElementById(id);
    const method = $("method"), values = $("values"), output = $("output");
    const specs = {
        "stats.descriptive": ["每行一个观测值，也可在一行输入多个数。", "19, 21, 22, 22, 23, 25, 29"],
        "stats.ttest": ["每行一个独立样本组，共两行。每组至少两个数。", "8, 11, 12, 15, 16\n10, 14, 17, 19"],
        "stats.anova": ["每行一组。至少两组，每组至少两个数。", "9, 12, 11\n14, 11, 15\n16, 18, 15"],
        "stats.regression": ["每行一个观测，依次输入自变量 X 和因变量 Y。", "1, 2\n2, 4\n3, 7\n4, 8\n5, 11"],
        "r.survival.km": ["每行输入时间和事件。1 代表事件发生，0 代表删失。", "1, 0\n2, 0\n2, 1\n3, 1\n4, 1"],
        "r.survival.logrank": ["每行输入时间、事件和组别。事件与组别都只可取 0 或 1。", "1, 1, 0\n2, 1, 1\n3, 0, 0\n4, 1, 1"],
        "r.survival.cox": ["每行输入时间、事件和一个或多个协变量。事件只可取 0 或 1。", "1,1,1,0\n1,1,4,1\n2,0,2,0\n3,1,3,1\n3,1,5,1\n5,1,2,0\n6,1,1,1\n7,0,0,1\n8,1,6,0\n9,0,3,0"],
    };
    const figure = ["每行依次输入横轴数值、一个或多个系列的数值。每列代表一个系列。", "1,8,4\n2,11,7\n3,9,8\n4,14,11\n5,15,9"];
    const labels = {
        count:"观测数", mean:"均值", std:"样本标准差", min:"最小值", max:"最大值", median:"中位数",
        statistic:"统计量", p_value:"P 值", degrees_of_freedom:"自由度", effect_size:"Cohen’s d",
        f_statistic:"F 统计量", df_between:"组间自由度", df_within:"组内自由度", slope:"斜率",
        intercept:"截距", r_squared:"决定系数 R²", n:"观测数", total_subjects:"总人数",
        total_events:"事件数", median_survival:"中位生存时间", observed:"第一组观察事件数", expected:"第一组预期事件数",
        variance:"方差", log_likelihood:"对数部分似然", n_subjects:"总人数", n_events:"事件数", ties:"并列事件处理",
    };
    const isPlot = () => !Object.hasOwn(specs, method.value);
    let revision = 0, file = null, preview = null, active = null;
    function element(tag, text, parent) {
        const node = document.createElement(tag);
        if (text != null) node.textContent = text;
        parent.append(node);
        return node;
    }
    function reset() {
        revision++;
        active?.abort();
        if (preview) URL.revokeObjectURL(preview);
        active = preview = file = null;
        $("download").disabled = true;
        $("table-help").hidden = true;
        $("error").textContent = "";
        output.replaceChildren();
        const hint = element("div", null, output);
        hint.className = "placeholder";
        element("b", isPlot() ? "图表与检查结果将显示在这里" : "等待计算", hint);
        element("span", "可以粘贴电子表格中的数值。使用英文逗号、制表符或空格分隔，不含表头。空单元格不会自动填补。", hint);
    }
    function update() {
        const spec = specs[method.value] || figure;
        $("instructions").textContent = spec[0];
        $("figure-options").hidden = !isPlot();
        values.placeholder = spec[1];
        reset();
    }
    method.onchange = update;
    $("sample").oninput = reset;
    $("example").onclick = () => {
        if (values.value.trim() && !confirm("用示例替换当前输入的数据？")) return;
        values.value = (specs[method.value] || figure)[1];
        reset();
    };
    $("clear").onclick = () => { values.value = ""; reset(); values.focus(); };
    function request() {
        const action = method.value;
        const text = values.value.replace(/(?:\r?\n)+$/, "");
        if (text.length > 1500000) throw Error("数据过多，请减少输入行数。");
        const rows = text.split(/\r?\n/).map((line, i) => {
            const fields = /[,\t]/.test(line) ? line.split(/[,\t]/) : line.trim().split(/\s+/);
            return fields.map(raw => {
                if (!/^[+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?$/i.test(raw.trim()) || !Number.isFinite(Number(raw))) {
                    throw Error("请核对第 " + (i + 1) + " 行，不能含空值、表头或非数值内容。");
                }
                return Number(raw);
            });
        });
        if (action === "stats.descriptive") return { action, data: rows.flat() };
        if (action === "stats.ttest") {
            if (rows.length !== 2) throw Error("请提供两组独立观测，每行一组。");
            return { action, group1:rows[0], group2:rows[1] };
        }
        if (action === "stats.anova") return { action, groups:rows };
        const width = rows[0].length;
        if (width < 2 || width > 26 || rows.some(row => row.length !== width)) throw Error("请检查数据列数和各行长度。");
        const col = (n, list = rows) => list.map(row => row[n]);
        const tail = n => rows[0].slice(n).map((_, i) => col(n + i));
        if (isPlot()) {
            const params = { kind:action, title:$("title").value.trim() || method.selectedOptions[0].text,
                x_label:$("x-label").value.trim() || "X", y_label:$("y-label").value.trim() || "Y",
                series:tail(1).map((v, i) => ({ name:"系列 " + (i+1), values:v })),
                formats:[$("format").value] };
            if (["heatmap", "bar"].includes(action)) params.labels = col(0).map(String);
            else params.x = col(0);
            return { action:"figure.workflow", params };
        }
        if (action === "r.survival.logrank") {
            if (width !== 3 || rows.some(r => ![0,1].includes(r[2]))) throw Error("第三列须为 0 或 1。");
            const a = rows.filter(r => r[2] === 0), b = rows.filter(r => r[2] === 1);
            return { action, times1:col(0,a), events1:col(1,a), times2:col(0,b), events2:col(1,b) };
        }
        if (action === "r.survival.cox" && width >= 3) return { action, times:col(0), events:col(1), covariates:tail(2) };
        if (width !== 2 || action === "r.survival.cox") throw Error("请按当前方法要求检查列数。");
        if (action === "stats.regression") return { action, x:col(0), y:col(1) };
        return { action, times:col(0), events:col(1) };
    }
    function fmt(x) {
        if (x == null) return "无法估计";
        if (typeof x !== "number") return String(x);
        return x !== 0 && Math.abs(x) < 0.0001 ? x.toExponential(4) : String(Number(x.toPrecision(7)));
    }
    function sizeResults() {
        const plot = output.querySelector(".chart .plot");
        if (plot) {
            const width = plot.ownerSVGElement.getBoundingClientRect().width;
            plot.setAttribute("width", Math.max(1, width - 73));
        }
        let overflow = false;
        for (const region of output.querySelectorAll(".result-table")) {
            if (region.scrollWidth > region.clientWidth) {
                region.tabIndex = 0;
                region.setAttribute("aria-describedby", "table-help");
                overflow = true;
            } else {
                region.removeAttribute("tabindex");
                region.removeAttribute("aria-describedby");
            }
        }
        $("table-help").hidden = !overflow;
    }
    new ResizeObserver(sizeResults).observe(output);
    function table(name, headers, rows) {
        const region = element("div", null, output);
        region.className = "result-table";
        region.setAttribute("role", "region");
        region.setAttribute("aria-label", name);
        const grid = element("table", null, region);
        const tr = element("tr", null, element("thead", null, grid));
        headers.forEach(h => element("th", h, tr));
        const body = element("tbody", null, grid);
        for (const row of rows.slice(0, 500)) {
            const line = element("tr", null, body);
            row.forEach(v => element("td", fmt(v), line));
        }
        if (rows.length > 500) element("p", "仅显示前 500 行，导出文件包含全部结果。", output);
    }
    function survival(points) {
        if (!points.length) return;
        const node = (tag, attrs, text) => {
            const el = document.createElementNS("http://www.w3.org/2000/svg", tag);
            for (const [key, value] of Object.entries(attrs)) el.setAttribute(key, value);
            if (text) el.textContent = text;
            return el;
        };
        // Only the plotting area scales. Keep labels in CSS pixels at any width.
        const svg = node("svg", { class:"chart", role:"img", "aria-label":"Kaplan–Meier 生存曲线" });
        const plot = node("svg", { class:"plot", x:55, y:26, height:150, viewBox:"0 0 415 150", preserveAspectRatio:"none" });
        svg.append(plot);
        for (const y of [0, 0.5, 1]) {
            const pos = 150 * (1 - y);
            plot.append(node("line", { x1:0, x2:415, y1:pos, y2:pos }));
            svg.append(node("text", { x:46, y:pos+30, "text-anchor":"end" }, y*100 + "%"));
        }
        const end = points.at(-1).time;
        let d = "M0 0";
        for (const p of points) d += "H" + (end ? 415*p.time/end : 0) + "V" + (150*(1-p.survival_prob));
        plot.append(node("path", { d }));
        svg.append(node("text",{ x:54, y:200 },"0"), node("text",{ x:"100%", dx:-18, y:200,"text-anchor":"end" },"时间  " + fmt(end)));
        output.append(svg);
    }
    function render(data) {
        const result = data.output;
        output.replaceChildren();
        if (isPlot()) {
            for (const issue of result.audit?.issues || []) element("p", issue.message, output);
            if (result.audit?.verdict === "FAIL") throw Error("图表未通过质量检查，已禁止导出。");
            const png = $("format").value === "png";
            if (!(png ? result.png_base64 : result.svg)) throw Error("未能生成该格式，请核对数据和字体。");
            const bytes = png ? Uint8Array.from(atob(result.png_base64), c => c.charCodeAt(0)) : result.svg;
            file = new Blob([bytes], {type:png ? "image/png" : "image/svg+xml"});
            const image = element("img", null, output);
            image.className = "preview";
            image.alt = "图表预览";
            preview = image.src = URL.createObjectURL(file);
        } else {
            if (result.time_points) survival(result.time_points);
            const metrics = Object.entries(result).filter(([k]) => labels[k]).map(([k, v]) =>
                [labels[k], k === "ties" && v === "breslow" ? "Breslow" : v]);
            table("统计摘要", ["指标","结果"], metrics);
            if (result.time_points) table("生存曲线明细", ["时间","在险","事件","删失","生存率","95% 区间"],result.time_points.map(p =>
                [p.time,p.at_risk,p.events,p.censored,p.survival_prob,fmt(p.confidence_lower)+" – "+fmt(p.confidence_upper)]));
            if (result.coefficients) table("Cox 回归系数", ["协变量","系数","标准误","HR","95% 区间","P 值"], result.coefficients.map((b,i) =>
                [i+1,b,result.standard_errors[i],result.hazard_ratios[i],result.confidence_intervals[i].map(fmt).join(" – "),result.p_values[i]]));
            sizeResults();
            file = new Blob([JSON.stringify({action:method.value,...data}, null, 2)], {type:"application/json"});
        }
        $("download").disabled = false;
    }
    $("sample").onsubmit = async event => {
        event.preventDefault();
        reset();
        const token = revision;
        active = new AbortController();
        try {
            const payload = request();
            output.textContent = "正在本机处理…";
            const res = await fetch(isPlot() ? "/api/v1/figure" : "/api/v1/analysis", {
                method:"POST", headers:{"Content-Type":"application/json","X-SuperMedicine":"1"},
                body:JSON.stringify(payload), redirect:"error", signal:active.signal
            });
            const data = await res.json();
            if (token !== revision) return;
            if (!res.ok) {
                output.replaceChildren();
                $("error").textContent = data.error?.message || "请检查数据与方法。";
                return;
            }
            render(data);
        } catch (error) {
            if (token !== revision) return;
            if (!output.querySelector("p")) output.replaceChildren();
            $("error").textContent = error instanceof TypeError || error instanceof SyntaxError ? "服务不可用，请检查连接。" : error.message;
        }
    };
    $("download").onclick = () => {
        if (!file) return;
        const link = document.createElement("a");
        link.href = URL.createObjectURL(file);
        link.download = method.value + "." + (isPlot() ? $("format").value : "json");
        link.click();
        setTimeout(() => URL.revokeObjectURL(link.href),10000);
    };
    update();
    return () => [values, $("title"), $("x-label"), $("y-label")].some(input => input.value.trim());
}

if (document.getElementById("sample")) setup(document);
