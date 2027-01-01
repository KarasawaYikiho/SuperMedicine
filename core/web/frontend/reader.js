"use strict";

// One in-memory thread per paper and workspace instance. No paper text goes into browser storage.
globalThis.createPaperReader = function ({ api, authorize, confirm, settings, toggleTheme, download }) {
    const el = id => document.getElementById("reader-" + id);
    const dialog = document.getElementById("paper-reader");
    const text = el("text"), question = el("question"), thread = el("thread");
    const sessions = new Map();
    const key = (ws, id) => JSON.stringify([ws, id]);
    let active, pageRequest, chatRequest, selection = "", size = 18;
    const finder = createReaderSearch(el, api, () => active, page => read(page, "", true), showMatch);
    const kit = globalThis.SMChat;
    const context = kit.panel({
        mount: el("context"), thread, input: question, getOwner: () => active?.verified ? active.state : null,
        busy: () => Boolean(chatRequest), turns: () => active?.state.log || [],
        compact: () => manage("compact"), clear: () => manage("clear"),
        download, hint: message => feedback(message)
    });
    context.update();

    function pane(name) {
        dialog.dataset.pane = name;
        if (name === "chat" && active?.scrollOnShow) {
            thread.scrollTop = thread.scrollHeight;
            active.scrollOnShow = false;
        }
        for (const tab of ["read", "chat"]) {
            el(tab + "-tab").setAttribute("aria-pressed", String(name === tab));
        }
    }
    function feedback(message = "", error = false) {
        el("feedback").textContent = message;
        el("feedback").classList.toggle("error", error);
        el("settings").hidden = true;
    }
    function controls() {
        context.update();
        if (!active) return;
        const { quote, page, pages, log } = active.state;
        const displayed = active.displayPage || page;
        el("search").disabled = !pages;
        el("find-all").hidden = pages <= 1;
        const busy = Boolean(chatRequest);
        const ready = active.verified && Boolean(quote || active.content?.trim());
        el("page").disabled = !pages || Boolean(pageRequest);
        el("prev").disabled = el("page").disabled || displayed <= 1;
        el("next").disabled = el("page").disabled || displayed >= pages;
        el("clear").disabled = busy || !log.length;
        el("quoted").hidden = !quote;
        el("excerpt").textContent = quote?.text || "";
        el("unquote").disabled = busy;
        el("scope").textContent = quote ? "选文 · 第 " + quote.page + " 页" :
            ready ? "本文 · 第 " + page + " 页" : "暂无可引用正文";
        el("send").disabled = !ready || busy || !question.value.trim();
        el("send").hidden = busy;
        el("stop").hidden = !busy;
        question.disabled = !active.verified || !pages;
        question.readOnly = busy;
        for (const button of el("start").querySelectorAll("button")) button.disabled = busy || !ready;
        el("start").hidden = Boolean(log.length || busy);
        el("quote").disabled = busy || !selection;
    }
    function updateSelection() {
        if (!active) return;
        const range = document.getSelection();
        const value = range && !range.isCollapsed && text.contains(range.anchorNode) &&
            text.contains(range.focusNode) ? range.getRangeAt(0).toString().trim() : "";
        const length = value.length <= 8000 ? Array.from(value).length : value.length;
        selection = length <= 4000 ? value : "";
        el("selection-info").textContent = selection ? "已选 " + length + " 字" :
            value ? "选文最多 4,000 字" : "选中原文后可引用提问";
        el("quote").disabled = Boolean(chatRequest) || !selection;
    }
    function showMatch(start, end) {
        const content = active.content;
        if (start == null || start < 0) {
            text.textContent = content;
            return;
        }
        const mark = document.createElement("mark");
        mark.className = "active";
        mark.textContent = content.slice(start, end);
        text.replaceChildren(content.slice(0, start), mark, content.slice(end));
        mark.scrollIntoView({ block: "center" });
    }
    function stop() {
        if (!chatRequest) return;
        chatRequest.abort();
        chatRequest = null;
        el("messages").querySelector(".pending")?.remove();
        feedback("已停止接收，问题已保留。");
        controls();
    }
    function close() {
        if (!active) return;
        if (active.content) active.state.readTop = el("scroll").scrollTop;
        stop();
        finder.close();
        pageRequest?.abort();
        pageRequest = null;
        kit.detach(active.state.log);
        active = null;
        context.update();
        selection = "";
        if (dialog.open) dialog.close();
        text.replaceChildren();
        el("messages").replaceChildren();
        question.value = "";
        el("query").value = "";
        for (const id of ["title", "subtitle", "paper-title", "byline", "excerpt"]) el(id).textContent = "";
    }
    function forget(ws, id) {
        if (active?.ws === ws && (!id || id === active.id)) close();
        for (const [k, state] of sessions) {
            if (state.ws === ws && (!id || state.id === id)) sessions.delete(k);
        }
    }
    function offerRetry(error, retry) {
        active.retry = retry;
        el("page-status").textContent = error.message;
        el("retry").hidden = false;
    }
    async function read(page, target = "", fromFind = false, restoreTop = 0) {
        const owner = active;
        const state = owner.state;
        if (target) finder.close();
        finder.beforeRead(fromFind);
        owner.displayPage = page;
        owner.loading = true;
        pane("read");
        pageRequest?.abort();
        const request = new AbortController();
        pageRequest = request;
        owner.retry = null;
        owner.content = "";
        selection = "";
        text.replaceChildren();
        el("selection-info").textContent = "选中原文后可引用提问";
        el("scroll").scrollTop = 0;
        el("retry").hidden = true;
        el("page-status").textContent = "正在读取原文…";
        el("page-label").textContent = "";
        el("page").value = String(page);
        controls();
        try {
            const data = await api("GET", owner.path + "/pages/" + page, null, request.signal);
            if (pageRequest !== request) return;
            if (data.paper_id !== owner.id || data.page !== page || typeof data.text !== "string") {
                throw new Error("原文与所选论文或页码不一致。");
            }
            state.page = page;
            owner.loading = false;
            owner.content = data.text;
            el("page-label").textContent = (owner.format ? owner.format + "    /    " : "") + "第 " + page + " 页";
            el("page-status").textContent = data.text.trim() ? "" : "本页没有可读文字。";
            if (target) {
                const pos = data.text.indexOf(target);
                showMatch(pos, pos + target.length);
            } else {
                finder.pageReady();
                if (restoreTop) el("scroll").scrollTop = restoreTop;
            }
        } catch (error) {
            if (pageRequest !== request) return;
            owner.loading = false;
            offerRetry(error, () => read(page, target, fromFind, restoreTop));
        } finally {
            if (pageRequest === request) {
                pageRequest = null;
                controls();
            }
        }
    }
    function appendTurn(turn, progress) {
        const row = document.createElement("div");
        row.className = "reader-turn" + (progress ? " pending" : "");
        const prompt = document.createElement("p");
        prompt.className = "reader-prompt";
        prompt.textContent = turn.message;
        const origin = document.createElement("small");
        origin.textContent = (turn.quoted ? "选文" : "本文") + " · 第 " + turn.page + " 页";
        const response = document.createElement("div");
        response.className = "reader-response";
        row.append(prompt, origin);
        if (progress) row.append(progress.details);
        else if (turn.phases?.length) row.append(kit.processView(turn.phases).details);
        row.append(response);
        el("messages").appendChild(row);
        if (!progress) finishTurn(row, turn, false);
        return row;
    }
    function finishTurn(row, turn, animate) {
        // Keep the prompt and the live step list in place as the answer arrives.
        row.className = "reader-turn";
        const response = row.querySelector(".reader-response");
        if (turn.review) {
            const review = document.createElement("small");
            review.textContent = turn.review;
            row.appendChild(review);
        }
        for (const source of turn.refs || []) {
            const button = document.createElement("button");
            button.className = "reader-reference";
            button.textContent = (source.cited ? "" : "来源 ") + "[" + source.number + "] 第 " + source.page + " 页";
            button.title = source.snippet || "查看来源页";
            button.addEventListener("click", () => read(source.page, source.snippet));
            row.appendChild(button);
        }
        const owner = active;
        kit.render(response, turn.answer);
        if (animate) kit.reveal(response);
        kit.tools(row, turn, {
            panel: context,
            edit: async () => {
                if (chatRequest || owner !== active) return;
                if ((question.value.trim() || owner.state.quote) &&
                    !await confirm("用这条问题及其选文替换当前草稿？", "编辑问题")) return;
                if (chatRequest || owner !== active || !owner.state.log.includes(turn)) return;
                owner.state.draft = question.value = turn.message;
                owner.state.quote = turn.quote;
                controls();
                question.focus();
            },
            retry: () => {
                if (owner === active && owner.state.log.includes(turn)) ask(null, turn);
            }
        });
        for (const mark of turn.marks) el("messages").appendChild(kit.marker(mark));
    }
    async function open(ws, id, page, fragment) {
        if (!ws || !id) return;
        close();
        const path = "/api/v1/workspaces/" + encodeURIComponent(ws) + "/papers/" + encodeURIComponent(id);
        // Wait for a fresh identity before exposing any cached text.
        const state = { ws, id, log: [], draft: "", page: 1, pages: 0 };
        const owner = active = { ws, id, path, state, content: "", verified: false };
        const request = pageRequest = new AbortController();
        pane("read");
        feedback();
        finder.close();
        el("page-status").textContent = "正在读取论文…";
        el("retry").hidden = true;
        el("title").textContent = "论文阅读器";
        el("selection-info").textContent = "选中原文后可引用提问";
        el("total").textContent = "";
        el("page-label").textContent = "";
        el("page").value = "";
        question.value = state.draft;
        dialog.showModal();
        controls();
        try {
            const paper = await api("GET", path, null, request.signal);
            if (active !== owner) return;
            if (paper.id !== id) throw new Error("论文标识不一致，请刷新论文库。");
            const cached = sessions.get(key(ws, id));
            if (cached && cached.imported === paper.imported_at) Object.assign(state, cached);
            state.imported = paper.imported_at;
            sessions.set(key(ws, id), state);
            owner.verified = true;
            question.value = state.draft;
            const title = paper.title || paper.metadata?.title || "未命名论文";
            const authors = paper.authors || paper.metadata?.authors;
            const authorText = Array.isArray(authors) ? authors.join(", ") : authors;
            owner.format = String(paper.format || "").replace(/^\./, "").toUpperCase();
            el("title").textContent = el("paper-title").textContent = title;
            el("subtitle").textContent = [ws, authorText, paper.doi].filter(Boolean).join(" · ");
            el("byline").textContent = [authorText, paper.doi && "DOI " + paper.doi, paper.pmid && "PMID " + paper.pmid].filter(Boolean).join("   ·   ");
            state.pages = Number.isSafeInteger(paper.pages) && paper.pages > 0 ? paper.pages : 0;
            el("total").textContent = "/ " + state.pages;
            for (const turn of state.log) appendTurn(turn);
            owner.scrollOnShow = !thread.clientHeight;
            thread.scrollTop = thread.scrollHeight;
            if (state.pages) {
                const n = page || state.page;
                await read(n >= 1 && n <= state.pages ? n : 1, fragment, false, page ? 0 : state.readTop);
            } else {
                state.quote = null;
                el("page-status").textContent = paper.status === "ocr_required" ? "请先识别扫描件中的文字。" :
                    "这条记录没有可读正文。请导入含文字的 PDF、TXT 或 Markdown 文件。";
            }
        } catch (error) {
            if (active !== owner) return;
            offerRetry(error, () => open(ws, id, page, fragment));
        } finally {
            if (pageRequest === request) {
                pageRequest = null;
                controls();
            }
        }
    }
    async function manage(action) {
        if (!active?.verified || chatRequest) return;
        const owner = active, { state } = owner;
        const clearing = action === "clear";
        const info = kit.session(state).info;
        if (!clearing && !info?.retained) return feedback("没有可压缩的问答。");
        if (clearing && (!state.log.length || !await confirm("清空本窗口中这篇论文的问答与上下文？", "新对话"))) return;
        if (owner !== active || chatRequest || info !== kit.session(state).info) return;
        const request = chatRequest = new AbortController();
        controls();
        try {
            const grant = clearing ? {} : await authorize(owner.ws, request.signal, state, true);
            if (!grant || request !== chatRequest) return;
            context.update(clearing ? "清除中…" : "正在压缩…");
            const result = await kit.action(api, state, {
                workspace_id: owner.ws, paper_id: owner.id
            }, action, grant, request.signal);
            if (request !== chatRequest) return;
            if (clearing) {
                kit.reset(state);
                state.log = [];
                el("messages").replaceChildren();
            } else {
                const mark = kit.checkpoint(state, state.log, result);
                el("messages").appendChild(kit.marker(mark));
                thread.scrollTop = thread.scrollHeight;
            }
            feedback();
        } catch (error) {
            if (request === chatRequest) feedback(error.publicReason || "未能更新上下文，原对话已保留。", true);
        } finally {
            if (request === chatRequest) {
                chatRequest = null;
                controls();
                question.focus();
            }
        }
    }
    async function ask(event, replay = null) {
        event?.preventDefault();
        const message = replay?.message || question.value.trim();
        if (!active?.verified || !message || chatRequest) return;
        const owner = active;
        const { state } = owner;
        if (!replay && context.slash(message)) {
            state.draft = question.value = "";
            controls();
            return;
        }
        if (!replay && el("send").disabled) return;
        const { log } = state;
        const quote = replay ? replay.quote : state.quote;
        const page = replay?.page || quote?.page || state.page;
        const origin = kit.start(state, log, replay);
        const request = chatRequest = new AbortController();
        feedback("正在核对模型配置…");
        controls();
        let pending;
        try {
            const grant = await authorize(owner.ws, request.signal, state, false);
            if (!grant || request !== chatRequest) return;
            const turn = { page, message, quoted: Boolean(quote), quote, ...origin, replay: Boolean(replay), marks: [] };
            const progress = kit.processView();
            pending = appendTurn(turn, progress);
            const draft = pending.querySelector(".reader-response");
            thread.scrollTop = thread.scrollHeight;
            feedback();
            const result = await kit.post(api, owner.path + "/ask", {
                ...grant, message, page, selection: quote?.text, conversation: kit.payload(state, origin.before)
            }, request.signal, {
                workspace: owner.ws, paper: owner.id,
                update(status) {
                    if (request !== chatRequest) return;
                    const follow = thread.scrollHeight - thread.scrollTop - thread.clientHeight < 65;
                    progress.update(status);
                    context.update(status);
                    if (follow) thread.scrollTop = thread.scrollHeight;
                },
                delta(content) {
                    if (request !== chatRequest) return;
                    const follow = thread.scrollHeight - thread.scrollTop - thread.clientHeight < 48;
                    kit.appendDelta(draft, content);
                    if (follow) thread.scrollTop = thread.scrollHeight;
                }
            });
            if (request !== chatRequest) return;
            const answer = result.output || result.text;
            if (result.status !== "success" || result.error || typeof answer !== "string" || !answer.trim()) {
                throw new Error("未收到有效回答，请检查模型配置后重试。");
            }
            turn.phases = progress.finish();
            turn.answer = answer.trim();
            const review = result.metadata?.citation_review?.status;
            if (review === "unknown_reference") turn.review = "部分引用未在检索来源中找到。";
            if (review === "unverified") turn.review = "引用待核实。";
            const sources = result.sources || result.metadata?.sources || [];
            const cited = new Set(Array.isArray(result.citations) ? result.citations :
                Array.from(turn.answer.matchAll(/\[([0-9]{1,6})\](?!\()/g), m => Number(m[1])));
            const refs = sources.flatMap((source, index) => {
                if (source?.paper_id !== owner.id || !Number.isSafeInteger(source.page) ||
                    source.page < 1 || source.page > state.pages) return [];
                return [{ number: index + 1, cited: cited.has(index + 1), page: source.page, snippet: source.text || source.snippet || "" }];
            });
            const matches = refs.filter(ref => ref.cited);
            turn.refs = matches.length ? matches : refs;
            turn.usage = kit.usage(result);
            turn.references = turn.refs.map(ref => "[" + ref.number + "] 第 " + ref.page + " 页");
            const follow = thread.scrollHeight - thread.scrollTop - thread.clientHeight < 65;
            kit.record(state, log, turn, result);
            finishTurn(pending, turn, true);
            pending = null;
            if (!replay) {
                state.draft = question.value = "";
                state.quote = null;
            }
            owner.scrollOnShow = !thread.clientHeight;
            if (follow) thread.scrollTop = thread.scrollHeight;
        } catch (error) {
            if (request !== chatRequest) return;
            feedback(error.message, true);
            el("settings").hidden = !["missing_provider", "credential_unavailable", "model_unavailable",
                "authentication_failed", "chat_unavailable", "llm_configuration_error", "llm_error"].includes(error.code);
        } finally {
            pending?.remove();
            if (request === chatRequest) {
                chatRequest = null;
                if (!pending && !el("feedback").classList.contains("error")) feedback();
                controls();
            }
        }
    }
    function scale(delta) {
        size = Math.max(14, Math.min(30, size + delta));
        dialog.style.setProperty("--reader-size", size + "px");
        el("smaller").disabled = size <= 14;
        el("larger").disabled = size >= 30;
    }
    const grip = el("grip");
    function split(value) {
        const ratio = Math.max(40, Math.min(70, Math.round(value)));
        dialog.style.setProperty("--reader-split", ratio + "%");
        grip.setAttribute("aria-valuenow", String(ratio));
    }
    grip.addEventListener("pointerdown", e => {
        grip.setPointerCapture(e.pointerId);
        grip.classList.add("dragging");
    });
    grip.addEventListener("pointermove", e => {
        if (grip.hasPointerCapture(e.pointerId)) split(100 * e.clientX / dialog.clientWidth);
    });
    grip.addEventListener("lostpointercapture", () => grip.classList.remove("dragging"));
    grip.addEventListener("keydown", e => {
        if (!["ArrowLeft", "ArrowRight"].includes(e.key)) return;
        e.preventDefault();
        split(Number(grip.getAttribute("aria-valuenow")) + (e.key === "ArrowLeft" ? -3 : 3));
    });
    grip.addEventListener("dblclick", () => split(60));
    dialog.addEventListener("cancel", e => {
        e.preventDefault();
        if (!el("find").hidden && dialog.dataset.pane === "read") finder.close(true);
        else close();
    });
    dialog.addEventListener("keydown", e => {
        if (e.isComposing) return;
        if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "f") {
            e.preventDefault();
            if (!e.shiftKey && el("conversation").contains(e.target)) {
                context.find();
            } else {
                pane("read");
                finder.open(e.shiftKey);
            }
        }
    });
    el("read-tab").addEventListener("click", () => pane("read"));
    el("chat-tab").addEventListener("click", () => pane("chat"));
    el("close").addEventListener("click", close);
    el("theme").addEventListener("click", toggleTheme);
    el("settings").addEventListener("click", () => { close(); settings(); });
    el("retry").addEventListener("click", () => active?.retry?.());
    el("prev").addEventListener("click", () => read(active.displayPage - 1));
    el("next").addEventListener("click", () => read(active.displayPage + 1));
    el("pager").addEventListener("submit", e => {
        e.preventDefault();
        const n = Number(el("page").value);
        if (!Number.isInteger(n) || n < 1 || n > active.state.pages) {
            el("page").value = String(active.displayPage);
            el("page").select();
        } else read(n);
    });
    el("smaller").addEventListener("click", () => scale(-2));
    el("larger").addEventListener("click", () => scale(2));
    document.addEventListener("selectionchange", updateSelection);
    el("quote").addEventListener("pointerdown", e => e.preventDefault());
    el("quote").addEventListener("click", () => {
        if (!selection || chatRequest) return;
        active.state.quote = { text: selection, page: active.state.page };
        document.getSelection().removeAllRanges();
        controls();
        pane("chat");
        question.focus();
    });
    el("unquote").addEventListener("click", () => { active.state.quote = null; controls(); });
    el("start").querySelectorAll("button").forEach(button => button.addEventListener("click", () => {
        question.value = active.state.draft = button.textContent;
        controls();
        question.focus();
    }));
    question.addEventListener("input", () => { active.state.draft = question.value; controls(); });
    question.addEventListener("keydown", e => {
        if (e.key === "Enter" && !e.shiftKey && !e.isComposing && e.keyCode !== 229) {
            e.preventDefault();
            el("composer").requestSubmit();
        }
    });
    el("clear").addEventListener("click", () => manage("clear"));
    el("composer").addEventListener("submit", ask);
    el("stop").addEventListener("click", stop);
    return {
        open, close, forget,
        hasConversation: () => [...sessions.values()].some(s => s.log.length),
        hasDraft: () => [...sessions.values()].some(s => Boolean(s.draft || s.quote))
    };
};

// Page search stays local. Full-paper search returns offsets into verified
// pages, so changing matches only fetches text when a page boundary is crossed.
function createReaderSearch(el, api, current, navigate, highlight) {
    const form = el("find"), input = el("query"), scope = el("find-all");
    const counter = el("count"), error = el("find-error");
    const limit = 10000;
    let whole = false, timer, request, hits = [], index = -1, truncated = false;

    function reset() {
        if (timer != null) clearTimeout(timer);
        timer = null;
        request?.abort();
        request = null;
        hits = [];
        index = -1;
        truncated = false;
        counter.textContent = "";
        error.hidden = true;
        error.textContent = "";
    }
    function scopeMode(full) {
        whole = full && current()?.state.pages > 1;
        scope.setAttribute("aria-pressed", String(whole));
        input.placeholder = whole ? "查找全文" : "查找本页文字";
        input.setAttribute("aria-label", input.placeholder);
    }
    function open(full) {
        form.hidden = false;
        el("search").setAttribute("aria-expanded", "true");
        if (full && !whole) {
            scopeMode(true);
            search();
        }
        input.focus();
        input.select();
    }
    function close(restoreFocus = false) {
        reset();
        form.hidden = true;
        el("search").setAttribute("aria-expanded", "false");
        input.value = "";
        scopeMode(false);
        if (current()) highlight();
        if (restoreFocus) el("search").focus();
    }
    function show() {
        const owner = current();
        const count = hits.length + (truncated ? "+" : "");
        counter.textContent = !hits.length ? "无匹配" : index < 0 ?
            "共 " + count + " 处" : (index + 1) + "/" + count;
        if (index < 0) return highlight();
        const [page, start, end] = hits[index];
        if (owner.state.page !== page || owner.loading) return navigate(page);
        if (end > owner.content.length) {
            reset();
            return failure("原文已变化，请重新查找。");
        }
        highlight(start, end);
    }
    function failure(message) {
        counter.textContent = "";
        error.hidden = false;
        error.textContent = message;
    }
    function local(query) {
        const owner = current();
        const pattern = new RegExp(query.replace(/[.*+?^\x24{}()|[\]\\]/g, "\\$&"), "giu");
        for (const match of owner.content.matchAll(pattern)) {
            if (hits.length === limit) {
                truncated = true;
                break;
            }
            hits.push([owner.state.page, match.index, match.index + match[0].length]);
        }
        index = hits.length ? 0 : -1;
        show();
    }
    async function across(query, reverse) {
        const owner = current();
        const pending = request = new AbortController();
        counter.textContent = "查找中…";
        try {
            const result = await api("POST", owner.path + "/find", { query }, pending.signal);
            if (pending !== request || current() !== owner) return;
            if (result.paper_id !== owner.id || result.pages !== owner.state.pages ||
                !Array.isArray(result.hits) || result.hits.length > limit ||
                !result.hits.every(item => Array.isArray(item) && item.length === 3 &&
                    item.every(Number.isSafeInteger) && item[0] >= 1 && item[0] <= result.pages &&
                    item[1] >= 0 && item[2] > item[1])) {
                return failure("查找结果与原文不符，请重新打开论文。");
            }
            hits = result.hits;
            truncated = result.truncated === true;
            locate(reverse);
        } catch (reason) {
            if (pending === request) failure(reason.publicReason || "查找失败，请重试或改用本页查找。");
        } finally {
            if (pending === request) request = null;
        }
    }
    function locate(reverse) {
        const page = current().state.page;
        index = reverse ? hits.findLastIndex(item => item[0] <= page) : hits.findIndex(item => item[0] >= page);
        if (index < 0 && hits.length) index = reverse ? hits.length - 1 : 0;
        show();
    }
    function search(delay = false, reverse = false) {
        reset();
        const owner = current();
        if (!owner?.verified || owner.loading) return;
        const query = input.value.trim();
        if (!query) return highlight();
        if (!whole) return local(query);
        highlight();
        if (!delay) return across(query, reverse);
        timer = setTimeout(() => {
            timer = null;
            across(query, reverse);
        }, 400);
    }
    function move(delta) {
        if (timer != null || !error.hidden) return search(false, delta < 0);
        if (request || !hits.length) return;
        if (index < 0) return locate(delta < 0);
        index = (index + delta + hits.length) % hits.length;
        show();
    }
    function pageReady() {
        if (!whole || !hits.length) return search();
        const page = current().state.page;
        if (hits[index]?.[0] !== page) index = hits.findIndex(item => item[0] === page);
        show();
    }
    function beforeRead(fromFind) {
        if (!fromFind) {
            if (whole && hits.length) index = -1;
            else reset();
        }
    }
    scope.addEventListener("click", () => {
        scopeMode(!whole);
        search();
        input.focus();
    });
    el("search").addEventListener("click", () => form.hidden ? open() : close(true));
    el("find-close").addEventListener("click", () => close(true));
    input.addEventListener("input", event => {
        if (event.isComposing) reset();
        else search(true);
    });
    input.addEventListener("keydown", event => {
        if (event.isComposing || event.keyCode === 229) return;
        if (event.key === "Enter" || event.key === "Escape") {
            event.preventDefault();
            if (event.key === "Escape") close(true);
            else move(event.shiftKey ? -1 : 1);
        }
    });
    form.addEventListener("submit", event => { event.preventDefault(); move(1); });
    el("find-prev").addEventListener("click", () => move(-1));
    return { open, close, beforeRead, pageReady };
}
