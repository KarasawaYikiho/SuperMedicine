// The editor also works in file mode in the compatibility workbench.
"use strict";

globalThis.createStudyRecords = function ({ native, api, confirm, notify, download, selectWorkspace }) {
    const el = id => document.getElementById("record-" + id);
    const editor = el("editor"), choices = el("choices"), query = el("query");
    const drafts = new Map();
    let catalog, loading, session, offset = 0, saved = false, listing = 0, selection = 0, timer;
    let templates = new Map();
    const current = () => templates.get(session.data.template);
    const endpoint = () => "/api/v1/workspaces/" + encodeURIComponent(session.ws) + "/records";
    const warn = message => notify(message, "warning");

    function fields(template) {
        const details = template.fields.map((label, i) => ({ id: "detail" + (i + 1), label, limit: 512 }));
        return [...catalog.fields.slice(0, 4), ...details, ...catalog.fields.slice(4)];
    }
    const multi = id => ["files", "results", "review"].includes(id);
    const validText = (v, limit, multiline = false) =>
        typeof v === "string" && v.length <= limit &&
        !(multiline ? /[\x00-\x08\x0b\x0c\x0e-\x1f\x7f-\x9f]/ : /[\x00-\x1f\x7f-\x9f]/).test(v);
    function valid(doc) {
        if (!doc || doc.format !== catalog.format || !templates.has(doc.template) ||
            !validText(doc.title, 160) || !doc.title.trim() ||
            Object.keys(doc).some(k => !["format", "template", "title", "fields"].includes(k)) ||
            !doc.fields || typeof doc.fields !== "object" || Array.isArray(doc.fields)) return false;
        const allowed = new Map(fields(templates.get(doc.template)).map(item => [item.id, item.limit]));
        for (const [id, v] of Object.entries(doc.fields)) {
            if (!allowed.has(id) || !validText(v, allowed.get(id), multi(id))) return false;
            if (id === "date" && v) {
                const date = document.createElement("input");
                date.type = "date";
                date.value = v;
                if (date.value !== v || v.length !== 10) return false;
            }
        }
        return true;
    }
    function blank(template) {
        const now = new Date();
        const date = new Date(now.getTime() - now.getTimezoneOffset() * 60000).toISOString().slice(0, 10);
        return { format: catalog.format, template, title: "", fields: { date } };
    }
    function refreshState() {
        el("state").textContent = session.busy ? "处理中…" : session.dirty ? "未保存" :
            session.id ? "已保存 · 修订 " + session.revision : "新记录";
        el("save").disabled = !session.ws || session.busy;
        el("delete").hidden = !session.id;
        el("body").disabled = el("delete").disabled = el("import").disabled = session.busy;
        el("export").disabled = session.busy;
        el("saved").disabled = !session.ws;
        el("context").textContent = !native ? "可导出文件，稍后再打开编辑。" :
            !session.ws ? "选择工作区后可保存，也可直接导出文件。" : "保存在本机工作区";
    }
    function highlight() {
        for (const button of choices.children) {
            button.setAttribute("aria-pressed", String(button.dataset.key ===
                (saved ? session.id : session.data.template)));
        }
    }
    function renderEditor(focus = false) {
        const template = current();
        el("name").textContent = template.name;
        el("title").value = session.data.title;
        el("title").setCustomValidity("");
        el("fields").replaceChildren(...fields(template).map(({ id, label, limit }) => {
            const row = document.createElement("div");
            const caption = document.createElement("label");
            const control = document.createElement(multi(id) ? "textarea" : "input");
            row.className = "form-group" + (multi(id) || id === "detail3" ? " wide" : "");
            if (multi(id)) control.rows = id === "results" ? 4 : 2;
            else control.type = id === "date" ? "date" : "text";
            control.id = caption.htmlFor = "record-" + id;
            control.name = id;
            control.autocomplete = "off";
            control.maxLength = limit;
            control.value = session.data.fields[id] || "";
            caption.textContent = label;
            row.append(caption, control);
            return row;
        }));
        editor.hidden = false;
        refreshState();
        highlight();
        if (focus) {
            el("title").focus({ preventScroll: true });
            if (window.matchMedia("(max-width: 1060px)").matches) editor.scrollIntoView({block:"start"});
        }
    }
    function display(doc, prior = null, imported = false) {
        Object.assign(session, { data: doc, id: prior?.id, revision: prior?.revision, dirty: imported });
        renderEditor(true);
    }
    async function replace(load) {
        if (session.busy) return;
        const token = ++selection;
        if (session.dirty && !await confirm("当前修改尚未保存，确定替换吗？", "替换记录")) return;
        if (token !== selection) return;
        try {
            const item = await load();
            if (token === selection) display(item.data, item.prior, item.imported);
        } catch (e) {
            if (token === selection) warn(e.message);
        }
    }
    function choice(key, name, detail, open) {
        const button = document.createElement("button"), note = document.createElement("small");
        button.type = "button";
        button.dataset.key = key;
        button.textContent = name;
        note.textContent = detail;
        button.append(note);
        button.addEventListener("click", open);
        return button;
    }
    async function browse() {
        clearTimeout(timer);
        const token = ++listing;
        el("pages").hidden = true;
        choices.replaceChildren();
        choices.scrollTop = 0;
        const text = query.value.trim();
        if (!saved) {
            const matches = catalog.templates.filter(t => (!el("group").value || t.group === el("group").value) &&
                [t.name, t.group, t.id, ...t.fields].join(" ").toLowerCase().includes(text.toLowerCase()));
            el("count").textContent = matches.length ? matches.length + " 个模板" : "没有匹配的模板";
            choices.replaceChildren(...matches.map(t => choice(t.id, t.name, t.group, () =>
                replace(() => ({data: blank(t.id)})))));
        } else {
            el("count").textContent = "读取中…";
            try {
                const url = endpoint() + "?" + new URLSearchParams({ q: text, offset });
                const page = await api("GET", url);
                if (token !== listing) return;
                el("count").textContent = page.items.length ? "第 " + (offset / 40 + 1) + " 页" : "没有匹配的记录";
                el("pages").hidden = !offset && !page.more;
                el("prev").disabled = !offset;
                el("next").disabled = !page.more;
                choices.replaceChildren(...page.items.map(item => choice(item.id, item.title,
                    templates.get(item.template).name + " · " + item.updated_at.slice(0,10), () =>
                        replace(async () => {
                            const prior = await api("GET", endpoint() + "/" + item.id);
                            return {data: prior.data, prior};
                        }))));
            } catch (e) {
                if (token === listing) el("count").textContent = e.message;
            }
        }
        highlight();
    }
    function mode(showSaved) {
        saved = showSaved && Boolean(session.ws);
        offset = 0;
        el("catalog").setAttribute("aria-pressed", String(!saved));
        el("saved").setAttribute("aria-pressed", String(saved));
        el("group").hidden = saved;
        el("group").value = query.value = "";
        query.placeholder = saved ? "搜索标题、编号或内容" : "搜索模板，如流式、IHC";
        browse();
    }
    function bind(ws, instance) {
        if (!native) ws = instance = "";
        const key = instance || "";
        if (session?.key === key) return;
        ++selection;
        ++listing;
        clearTimeout(timer);
        const unassigned = session?.key === "" && session.dirty && key ? session : null;
        session = drafts.get(key) || { key, ws, busy: false, dirty: false };
        // A new file can be opened before its destination is chosen. Never
        // replace another workspace's existing draft or saved selection.
        if (unassigned && !session.dirty && !session.id && !session.busy) {
            session.data = unassigned.data;
            session.dirty = true;
            drafts.delete("");
        }
        drafts.set(key,session);
        if (catalog) {
            session.data ||= blank(catalog.templates[0].id);
            renderEditor();
            mode(false);
        }
    }
    async function start() {
        if (catalog) {
            if (saved) browse();
            return;
        }
        if (loading) return loading;
        loading = (async () => {
            try {
                catalog = await api("GET", "/static/record-templates.json");
                templates = new Map(catalog.templates.map(t => [t.id, t]));
                for (const name of new Set(catalog.templates.map(t => t.group))) el("group").add(new Option(name,name));
                session.data = blank(catalog.templates[0].id);
                renderEditor();
                mode(false);
                el("catalog").disabled = el("query").disabled = el("group").disabled = false;
            } catch (_) {
                catalog = null;
                el("context").textContent = "模板读取失败，请重新打开实验页。";
            } finally { loading = null; }
        })();
        return loading;
    }
    function documentValue() {
        el("title").setCustomValidity(session.data.title.trim() ? "" : "请填写记录标题。");
        if (!editor.reportValidity()) return;
        const data = {...session.data, title: session.data.title.trim()};
        if (valid(data)) return data;
        warn("请检查日期、字段类型或内容长度。");
    }

    editor.addEventListener("input", event => {
        ++selection;
        const field = event.target;
        if (field === el("title")) {
            field.setCustomValidity("");
            session.data.title = field.value;
        } else if (field.name) session.data.fields[field.name] = field.value;
        session.dirty = true;
        refreshState();
    });
    async function persist(remove) {
        if (!native || !session.ws || session.busy) return;
        const owner = session, token = ++selection;
        if (remove && (!owner.id || !await confirm("删除「" + owner.data.title + "」及其未保存的修改？", "删除实验记录"))) return;
        if (token !== selection) return;
        const data = remove ? null : documentValue();
        if (!remove && !data) return;
        const url = endpoint() + (owner.id ? "/" + owner.id : "");
        const body = remove ? { confirm:owner.id, revision:owner.revision } :
            owner.id ? { revision:owner.revision, data } : data;
        owner.busy = true;
        refreshState();
        try {
            const result = await api(remove ? "DELETE" : owner.id ? "PUT" : "POST", url, body);
            const next = remove ? blank(owner.data.template) : result.data;
            Object.assign(owner, { data:next, id:result.id, revision:result.revision, dirty:false });
            if (session === owner) {
                renderEditor();
                mode(true);
                notify(remove ? "记录已删除" : "记录已保存", "success");
            }
        } catch (e) {
            if (session === owner) warn(e.message);
        } finally {
            owner.busy = false;
            if (session === owner) refreshState();
        }
    }
    editor.addEventListener("submit", e => {e.preventDefault(); persist(false);});
    el("delete").addEventListener("click", () => persist(true));
    el("export").addEventListener("click", () => {
        const data = documentValue();
        if (!data) return;
        download(JSON.stringify(data, null, 2) + "\n", "application/json", data.template + "-record.json");
        if (!native) {
            session.dirty = false;
            refreshState();
            el("state").textContent = "已导出";
        } else notify("已开始导出 JSON", "success");
    });
    el("import").addEventListener("click", () => el("file").click());
    el("file").addEventListener("change", event => {
        const file = event.target.files[0];
        event.target.value = "";
        if (!file) return;
        replace(async () => {
            try {
                if (file.size > 131072) throw new Error();
                const data = JSON.parse(new TextDecoder("utf-8",{fatal:true}).decode(await file.arrayBuffer()).replace(/^\uFEFF/, ""));
                if (!valid(data)) throw new Error();
                return {data, imported:true};
            } catch (_) { throw new Error("请选择有效的实验记录 JSON 文件（最大 128 KiB）。"); }
        });
    });
    el("catalog").addEventListener("click", () => mode(false));
    el("saved").addEventListener("click", () => mode(true));
    el("group").addEventListener("change", browse);
    query.addEventListener("input", () => {
        ++listing;
        offset = 0;
        clearTimeout(timer);
        if (saved) timer = setTimeout(browse,180);
        else browse();
    });
    el("prev").addEventListener("click", () => { offset = Math.max(0, offset-40); browse(); });
    el("next").addEventListener("click", () => { offset += 40; browse(); });
    el("ws-select").addEventListener("change", e => selectWorkspace(e.target.value));
    el("catalog").disabled = el("query").disabled = el("group").disabled =
        el("saved").disabled = el("import").disabled = true;
    bind("", "");
    return { start, bind, retire: instance => drafts.delete(instance),
        hasDraft: () => [...drafts.values()].some(item => item.dirty || item.busy) };
};
