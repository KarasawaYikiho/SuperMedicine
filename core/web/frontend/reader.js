"use strict";

// One in-memory thread per paper and workspace instance. No paper text goes into browser storage.
globalThis.createPaperReader = function ({ api, authorize, confirm, settings, toggleTheme }) {
    const el = id => document.getElementById("reader-" + id);
    const dialog = document.getElementById("paper-reader");
    const text = el("text"), question = el("question"), thread = el("thread");
    const sessions = new Map();
    const key = (ws, id) => JSON.stringify([ws, id]);
    let active, pageRequest, chatRequest, selection = "", size = 18;
    let hits = [], hit = 0;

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
        if (!active) return;
        const { quote, page, pages, log } = active.state;
        const busy = Boolean(chatRequest);
        const ready = active.verified && Boolean(quote || active.content?.trim());
        el("page").disabled = !pages || Boolean(pageRequest);
        el("prev").disabled = el("page").disabled || page <= 1;
        el("next").disabled = el("page").disabled || page >= pages;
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
    function find(delta = 0) {
        const query = el("query").value.trim();
        if (!delta) {
            hit = 0;
            hits = [];
            if (query) {
                const pattern = new RegExp(query.replace(/[.*+?^\x24{}()|[\]\\]/g, "\\$&"), "giu");
                // Bound allocations for multi-megabyte single-page documents.
                for (const match of active.content.matchAll(pattern)) {
                    hits.push([match.index, match.index + match[0].length]);
                    if (hits.length === 10000) break;
                }
            }
        } else if (hits.length) hit = (hit + delta + hits.length) % hits.length;
        el("count").textContent = query ? hits.length ? (hit + 1) + "/" + hits.length +
            (hits.length === 10000 ? "+" : "") : "无匹配" : "";
        showMatch(...(hits[hit] || []));
    }
    function search(show) {
        el("find").hidden = !show;
        el("search").setAttribute("aria-expanded", String(show));
        if (show) {
            el("query").focus();
            el("query").select();
        } else {
            el("query").value = "";
            find();
        }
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
        stop();
        pageRequest?.abort();
        pageRequest = null;
        active = null;
        selection = "";
        hits = [];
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
    async function read(page, target = "") {
        const owner = active;
        const state = owner.state;
        pane("read");
        pageRequest?.abort();
        const request = new AbortController();
        pageRequest = request;
        owner.retry = null;
        owner.content = "";
        selection = "";
        hits = [];
        el("count").textContent = "";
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
            owner.content = data.text;
            el("page-label").textContent = (owner.format ? owner.format + "    /    " : "") + "第 " + page + " 页";
            el("page-status").textContent = data.text.trim() ? "" : "本页没有可读文字。";
            if (target) {
                search(false);
                const pos = data.text.indexOf(target);
                showMatch(pos, pos + target.length);
            } else find();
        } catch (error) {
            if (pageRequest !== request) return;
            state.page = page;
            offerRetry(error, () => read(page, target));
        } finally {
            if (pageRequest === request) {
                pageRequest = null;
                controls();
            }
        }
    }
    function appendTurn(turn, pending = false) {
        const row = document.createElement("div");
        row.className = "reader-turn" + (pending ? " pending" : "");
        const prompt = document.createElement("p");
        prompt.className = "reader-prompt";
        prompt.textContent = turn.message;
        const origin = document.createElement("small");
        origin.textContent = (turn.quoted ? "选文" : "本文") + " · 第 " + turn.page + " 页";
        const response = document.createElement("p");
        response.textContent = turn.answer || "正在阅读…";
        row.append(prompt, origin, response);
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
        el("messages").appendChild(row);
        return row;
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
        search(false);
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
                await read(n >= 1 && n <= state.pages ? n : 1, fragment);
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
    async function ask(event) {
        event.preventDefault();
        const message = question.value.trim();
        if (!active || !message || chatRequest || el("send").disabled) return;
        const owner = active;
        const { state } = owner;
        const { quote, log } = state;
        const page = quote?.page || state.page;
        const request = chatRequest = new AbortController();
        const history = log.slice(-3).flatMap(turn => [
            { role: "user", content: turn.message },
            { role: "assistant", content: Array.from(turn.answer).slice(0, 4000).join("") }
        ]);
        feedback("正在核对模型配置…");
        controls();
        let pending;
        try {
            const grant = await authorize(owner.ws, request.signal);
            if (!grant || request !== chatRequest) return;
            const turn = { page, message, quoted: Boolean(quote) };
            pending = appendTurn(turn, true);
            thread.scrollTop = thread.scrollHeight;
            feedback();
            const result = await api("POST", owner.path + "/ask",
                { ...grant, message, page, selection: quote?.text, history }, request.signal);
            if (request !== chatRequest) return;
            const answer = result.output || result.text;
            if (result.status !== "success" || result.error || typeof answer !== "string" || !answer.trim()) {
                throw new Error("未收到有效回答，请检查模型配置后重试。");
            }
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
            log.push(turn);
            pending.remove();
            appendTurn(turn);
            state.draft = question.value = "";
            state.quote = null;
            owner.scrollOnShow = !thread.clientHeight;
            thread.scrollTop = thread.scrollHeight;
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
        if (!el("find").hidden && dialog.dataset.pane === "read") search(false);
        else close();
    });
    dialog.addEventListener("keydown", e => {
        if (e.isComposing) return;
        if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "f") {
            e.preventDefault();
            pane("read");
            search(true);
        }
    });
    el("read-tab").addEventListener("click", () => pane("read"));
    el("chat-tab").addEventListener("click", () => pane("chat"));
    el("close").addEventListener("click", close);
    el("theme").addEventListener("click", toggleTheme);
    el("settings").addEventListener("click", () => { close(); settings(); });
    el("retry").addEventListener("click", () => active?.retry?.());
    el("prev").addEventListener("click", () => read(active.state.page - 1));
    el("next").addEventListener("click", () => read(active.state.page + 1));
    el("pager").addEventListener("submit", e => {
        e.preventDefault();
        const n = Number(el("page").value);
        if (!Number.isInteger(n) || n < 1 || n > active.state.pages) {
            el("page").value = String(active.state.page);
            el("page").select();
        } else read(n);
    });
    el("smaller").addEventListener("click", () => scale(-2));
    el("larger").addEventListener("click", () => scale(2));
    el("search").addEventListener("click", () => search(el("find").hidden));
    el("find-close").addEventListener("click", () => search(false));
    el("query").addEventListener("input", () => find());
    el("find").addEventListener("submit", e => { e.preventDefault(); find(1); });
    el("find-prev").addEventListener("click", () => find(-1));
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
    el("clear").addEventListener("click", async () => {
        const owner = active;
        if (await confirm("清空本窗口中这篇论文的问答？", "清空对话") && active === owner) {
            owner.state.log = [];
            el("messages").replaceChildren();
            feedback();
            controls();
        }
    });
    el("composer").addEventListener("submit", ask);
    el("stop").addEventListener("click", stop);
    return {
        open, close, forget,
        hasDraft: () => [...sessions.values()].some(s => Boolean(s.draft || s.quote))
    };
};
