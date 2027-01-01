"use strict";

// A context cursor is a capability, kept only in the owning tab. The server
// decides what reaches the model. No transcript or summary is sent back by JS.
globalThis.SMChat = (() => {
    const fmt = value => value.toLocaleString("en-US");
    const make = (tag, cls, text) => {
        const element = document.createElement(tag);
        if (cls) element.className = cls;
        if (text != null) element.textContent = text;
        return element;
    };
    function button(label, action, cls = "context-action") {
        const node = make("button", cls, label);
        node.type = "button";
        node.addEventListener("click", action);
        return node;
    }
    function session(owner) {
        return owner.memory ??= { budget: 4096, auto: true, info: null, usage: null };
    }
    function payload(owner, cursor = session(owner).info?.cursor) {
        const { budget, auto } = session(owner);
        return { budget, auto, ...(cursor ? { cursor } : {}) };
    }
    function reference(source, index) {
        if (!source || typeof source !== "object" || !Object.keys(source).length) return "";
        const label = source.title || source.id || source.paper_id || source.source_id || "文献";
        return "[" + (index + 1) + "] " + label + (source.page ? " · 第 " + source.page + " 页" : "");
    }
    function usage(result) {
        const u = result.usage || result.metadata?.usage;
        const input = u?.input_tokens ?? u?.prompt_tokens;
        const output = u?.output_tokens ?? u?.completion_tokens;
        if (Number.isSafeInteger(input) && input >= 0 && Number.isSafeInteger(output) &&
            output >= 0 && input + output > 0) return { input, output };
        return null;
    }
    function accept(owner, result, manual = false, previousCount) {
        const memory = session(owner);
        const info = result.context;
        if (!info || typeof info.cursor !== "string" || !info.cursor ||
            ![info.used, info.compacted, info.retained, info.turns, info.budget]
                .every(value => Number.isSafeInteger(value) && value >= 0) ||
            info.budget < 1024 || info.budget > 8192 || info.retained + info.compacted !== info.turns ||
            info.cursor.length > 128 || !["none", "model", "local"].includes(info.method) ||
            typeof info.summary !== "string") {
            // Never silently continue from the previous cursor after an incomplete reply.
            if (!manual) memory.info = null;
            const message = "未收到有效的上下文状态，请检查服务版本。";
            throw Object.assign(new Error(message), { publicReason: message });
        }
        const previous = previousCount ?? memory.info?.compacted ?? 0;
        memory.info = info;
        memory.budget = info.budget;
        if (!manual) memory.usage = usage(result);
        if (info.compacted <= previous && !manual) return null;
        return {
            count: info.compacted, retained: info.retained, method: info.method,
            summary: info.summary, used: info.used, manual
        };
    }
    const stages = {
        retrieving: "正在检索…", generating: "正在生成…", reviewing: "正在复核…",
        compacting: "正在压缩…", receiving: "正在接收…"
    };
    // Stream frames carry public status and reviewed text. Commit a turn only
    // after receiving its terminal record and a complete UTF-8 stream.
    async function readStream(body, progress, signal) {
        const reader = body.getReader();
        const decoder = new TextDecoder("utf-8", { fatal: true });
        let rest = "", bytes = 0, result;
        const chunks = [];
        progress.connected();
        function acceptFrame(line) {
            if (!line.trim()) return;
            if (result) throw new Error("重复的对话结果。");
            const event = JSON.parse(line);
            if (event.type === "phase" && Object.hasOwn(stages, event.phase)) {
                progress.update(stages[event.phase]);
            } else if (event.type === "delta" && typeof event.text === "string") {
                chunks.push(event.text);
                progress.delta?.(event.text);
            } else if (event.type === "done" && event.result?.status === "success" && chunks.length) {
                const output = chunks.join("");
                result = { ...event.result, output, text: output };
            } else if (event.type === "error" && event.error?.code) {
                result = { status: "error", error: event.error };
            } else throw new Error("无效的对话事件。");
        }
        try {
            while (true) {
                const { done, value } = await reader.read();
                signal?.throwIfAborted();
                if (done) break;
                bytes += value.byteLength;
                if (bytes > 16 * 1024 * 1024) throw new Error("回答过长。");
                const lines = (rest + decoder.decode(value, { stream: true })).split("\n");
                rest = lines.pop();
                for (const line of lines) acceptFrame(line);
            }
            acceptFrame(rest + decoder.decode());
            if (!result) throw new Error("对话连接已中断。");
            return result;
        } catch (error) {
            await reader.cancel().catch(() => {});
            throw error;
        } finally { reader.releaseLock(); }
    }
    function processView(history = []) {
        const details = make("details", "chat-process");
        const summary = make("summary", "", "处理中…");
        const steps = make("ol");
        details.append(summary, steps);
        details.open = true;
        details.dataset.active = "true";
        const labels = {
            "正在检索…": "检索文献", "正在生成…": "生成回答", "正在复核…": "复核回答",
            "正在压缩…": "压缩上下文", "正在接收…": "接收回答"
        };
        const phases = [];
        function update(status) {
            const label = labels[status];
            if (!label || phases.at(-1) === status || phases.length >= 32) return;
            phases.push(status);
            steps.append(make("li", "", label));
        }
        function finish() {
            details.dataset.active = "false";
            details.hidden = phases.length === 0;
            details.open = document.documentElement?.hasAttribute?.("data-expanded") || false;
            summary.textContent = "处理过程";
            return phases;
        }
        for (const phase of history) update(phase);
        if (history.length) finish();
        return { details, update, finish };
    }
    function appendDelta(target, content) {
        if (!content || target.dataset.imagePending) return;
        // A long encoded image would displace the text while still incomplete.
        if (/data:image\//i.test(content) || /[A-Za-z0-9+/]{180}/.test(content)) {
            target.dataset.imagePending = "true";
            return;
        }
        if (target.childNodes.length > 160) target.replaceChildren(target.textContent);
        target.append(make("span", "chat-delta", content));
    }
    // Progress is advisory. The POST owns the result, timeout and cancellation.
    async function post(api, path, body, signal, progress) {
        if (!progress) return api("POST", path, body, signal);
        if (document.documentElement?.dataset?.runtime !== "rust") {
            return api("POST", path, body, signal, progress.paper ? { ...progress, connected() {} } : undefined);
        }
        if (!globalThis.crypto?.randomUUID) return api("POST", path, body, signal);
        const id = crypto.randomUUID();
        const scope = new URLSearchParams({ workspace_id: progress.workspace });
        if (progress.paper) scope.set("paper_id", progress.paper);
        const url = "/api/v1/chat/progress/" + id + "?" + scope;
        const request = new AbortController();
        let timer;
        function stop() {
            clearTimeout(timer);
            request.abort();
        }
        async function poll() {
            if (request.signal.aborted) return;
            try {
                const { phase } = await api("GET", url, null, request.signal);
                if (!request.signal.aborted && Object.hasOwn(stages, phase)) progress.update(stages[phase]);
            } catch { /* A progress read cannot invalidate a reviewed answer. */ }
            if (!request.signal.aborted) timer = setTimeout(poll, 750);
        }
        signal.addEventListener("abort", stop, { once: true });
        timer = setTimeout(poll, 350);
        try {
            return await api("POST", path, { ...body, request_id: id }, signal, { ...progress, connected: stop });
        } finally {
            stop();
            signal.removeEventListener("abort", stop);
        }
    }
    async function action(api, owner, scope, name, grant, signal) {
        const conversation = payload(owner);
        if (name === "clear") {
            // Regenerating the first exchange creates a separate server lineage.
            // Compaction can replace an earlier turn in place. Try the active
            // cursor first, then other snapshots if that capability has expired.
            const roots = new Map();
            for (const turn of owner.turns || owner.log || []) {
                if (!turn.after) continue;
                if (!roots.has(turn.root)) roots.set(turn.root, []);
                roots.get(turn.root).push(turn.after.cursor);
            }
            if (!roots.size && conversation.cursor) roots.set("", [conversation.cursor]);
            for (const candidates of roots.values()) {
                // Newest displayed snapshot first, unless this branch is active.
                candidates.reverse();
                const active = candidates.indexOf(conversation.cursor);
                if (active > 0) candidates.unshift(...candidates.splice(active, 1));
                for (const cursor of candidates) {
                    try {
                        const cleared = await api("POST", "/api/v1/chat/context", {
                            ...scope, action: name, conversation: { ...conversation, cursor }
                        }, signal);
                        if (cleared.status !== "success") throw new Error("未能清空上下文。");
                        break;
                    } catch (error) {
                        if (error.code !== "context_expired") throw error;
                    }
                }
            }
            return;
        }
        const result = await api("POST", "/api/v1/chat/context", {
            ...scope, action: name, conversation, ...grant
        }, signal);
        if (result.status !== "success") throw new Error("上下文操作未完成。");
        return result;
    }
    function reset(owner) {
        const memory = session(owner);
        memory.info = memory.usage = null;
    }
    async function copy(text, trigger) {
        const original = trigger.textContent;
        try {
            await navigator.clipboard.writeText(text);
            trigger.textContent = "已复制";
        } catch {
            // Clipboard permissions can be disabled in embedded WebView2.
            const field = make("textarea", "chat-copy-field");
            field.value = text;
            trigger.parentNode.appendChild(field);
            field.select();
            let ok = false;
            try { ok = document.execCommand("copy"); } catch { /* show a manual action */ }
            field.remove();
            trigger.textContent = ok ? "已复制" : "请手动复制";
        }
        trigger.disabled = true;
        setTimeout(() => { trigger.textContent = original; trigger.disabled = false; }, 1350);
    }
    function copyButton(text, label = "复制") {
        return button(label, event => copy(text, event.currentTarget));
    }
    const markNodes = new WeakMap();
    function marker(event) {
        const box = make("details", "context-checkpoint");
        markNodes.set(event, box);
        const label = make("summary");
        const title = make("span", "", (event.manual ? "手动压缩" : "已自动压缩") + " · " +
            (event.method === "local" ? "本地摘要" : "模型摘要"));
        label.append(title);
        const content = make("div", "context-checkpoint-body");
        content.append(make("small", "", "累计压缩 " + event.count + " 轮 · 保留 " + event.retained +
            " 轮原文 · 约 " + fmt(event.used) + " Token"), make("p", "", event.summary),
            copyButton(event.summary, "复制摘要"));
        box.append(label, content);
        return box;
    }
    function exportText(turns) {
        const blocks = ["# SuperMedicine · 对话记录"];
        for (const turn of turns) {
            blocks.push("## 提问" + (turn.starred ? " ★" : "") + (turn.page ? " · 第 " + turn.page + " 页" : ""), turn.message,
                "## 回答", turn.answer);
            if (turn.replay) blocks.push("从原问题之前的上下文重新生成。");
            if (turn.review) blocks.push(turn.review);
            if (turn.references?.length) blocks.push("### 来源", turn.references.join("\n"));
            for (const mark of turn.marks || []) {
                blocks.push("### 上下文压缩 · " + (mark.method === "local" ? "本地摘要" : "模型摘要"), mark.summary);
            }
        }
        return blocks.join("\n\n") + "\n";
    }

    // Decode only in-message raster resources. Never parse a model response as
    // HTML or fetch a URL embedded in a paper, answer, link or image attribute.
    function raster(source, alt) {
        const data = /^data:image\/(png|jpeg|gif|webp);base64,([A-Za-z0-9+/]+={0,2})$/i.exec(source);
        if (!data || data[2].length > 350000 || data[2].length % 4) return null;
        const type = data[1].toLowerCase(), body = data[2];
        const signature = { png: "iVBORw0KGgo", jpeg: "/9j/", gif: "R0lGOD", webp: "UklGR" };
        if (!body.startsWith(signature[type])) return null;
        const img = make("img", "chat-image");
        img.alt = alt || "回答中的图片";
        img.loading = "lazy";
        img.decoding = "async";
        img.referrerPolicy = "no-referrer";
        img.addEventListener("error", () => img.replaceWith(make("span", "context-note", img.alt + "（图片损坏）")), { once: true });
        img.src = source;
        return img;
    }
    function inline(target, text) {
        const pattern = /`([^`\n]+)`|\*\*([^*\n]+)\*\*|!\[([^\]\n]{0,300})\]\((data:image\/[^\s)]+)\)|<img\s+src=["'](data:image\/[^\s"']+)["'](?:\s+alt=["']([^"'\n]{0,300})["'])?\s*\/?>/gi;
        let offset = 0;
        for (const m of text.matchAll(pattern)) {
            const content = m[4] || m[5] ? raster(m[4] || m[5], m[3] || m[6]) :
                make(m[1] ? "code" : "strong", "", m[1] || m[2]);
            target.append(text.slice(offset, m.index), content || m[0]);
            offset = m.index + m[0].length;
        }
        target.append(text.slice(offset));
    }
    // A loopback transport can deliver every reviewed frame in a single paint.
    // Stagger the first visible phrases without delaying submission, selection or copying.
    function reveal(target) {
        if (!target.isConnected || !document.createTreeWalker || !globalThis.Intl?.Segmenter ||
            document.documentElement.hasAttribute("data-still") ||
            globalThis.matchMedia?.("(prefers-reduced-motion: reduce)").matches) return;
        const walker = document.createTreeWalker(target, NodeFilter.SHOW_TEXT);
        const nodes = [];
        let size = 0;
        while (size < 1200 && walker.nextNode()) {
            const node = walker.currentNode;
            if (!node.data.trim() || node.parentElement.closest("details,pre,code,button,table")) continue;
            nodes.push(node);
            size += node.data.length;
        }
        if (!size) return;
        const split = new Intl.Segmenter(undefined, { granularity: "grapheme" });
        const batch = Math.max(3, Math.ceil(Math.min(size, 1200) / 36));
        let index = 0;
        for (const node of nodes) {
            if (index >= 36) break;
            const fragment = document.createDocumentFragment();
            let start = 0, count = 0;
            for (const item of split.segment(node.data)) {
                if (++count < batch && item.index + item.segment.length < node.data.length) continue;
                const end = item.index + item.segment.length;
                const piece = make("span", "chat-phrase", node.data.slice(start, end));
                piece.style.animationDelay = index++ * 12 + "ms";
                fragment.append(piece);
                start = end;
                count = 0;
                if (index >= 36) break;
            }
            if (start < node.data.length) fragment.append(node.data.slice(start));
            node.replaceWith(fragment);
        }
    }
    function answerSections(markdown) {
        const groups = [{ lines: [] }];
        const conclusion = /^(?:结论|最终结论|主要结论|核心结论|答案|最终答案|简答|回答|总结|结论与建议|conclusions?|final answer|answer|summary)$/i;
        const supporting = /^(?:分析|分析过程|思考过程|思路|推导过程|推理过程|背景|方法|研究背景|分析方法|详细分析|补充说明|证据分析|讨论|依据|analysis|reasoning|background|methods?|discussion|approach|rationale)$/i;
        let fence;
        for (const line of markdown.replace(/\r\n?/g, "\n").split("\n")) {
            const marker = /^\s*(`{3,}|~{3,})/.exec(line)?.[1];
            if (marker || fence) {
                if (!fence) fence = marker;
                else if (marker?.startsWith(fence) && line.trim() === marker) fence = null;
                groups.at(-1).lines.push(line);
                continue;
            }
            const heading = /^ {0,3}#{1,6}\s+(.+)$/.exec(line)?.[1];
            const raw = (heading || line).trim();
            const label = /^(?:\*\*)?([^*：:\n]{1,42}?)(?:\*\*)?\s*(?:[：:](?:\*\*)?\s*(.*))?$/.exec(raw);
            const name = label?.[1].trim();
            const folded = name && supporting.test(name);
            const final = name && conclusion.test(name);
            if (heading || final || folded || (label && raw.startsWith("**") && raw.endsWith("**"))) {
                groups.push({ folded, final, name, lines: [line], body: label?.[2] || "" });
            } else groups.at(-1).lines.push(line);
        }
        const nonempty = group => Boolean(group.body?.trim() || group.lines.slice(1).some(line => line.trim()));
        if (!groups.some(group => group.final && nonempty(group))) return null;
        const caution = /^(?:[-*#>_\s]|\d+[.)、])*(?:风险|警告|注意事项|局限|限制|禁忌|部分引用|引用待核实|缺少引用|部分检索|未检索到|warnings?|risks?|limitations?)/i;
        for (const group of groups) {
            if (group.folded && (!nonempty(group) || caution.test(group.body) ||
                group.lines.some(line => caution.test(line)))) group.folded = false;
        }
        return groups.some(g => g.folded) ? groups : null;
    }
    function render(target, markdown) {
        if (!markdown || typeof markdown !== "string") return;
        const sections = answerSections(markdown);
        if (!sections) return markdownBody(target, markdown);
        target.classList.add("chat-prose");
        target.replaceChildren();
        for (const section of sections) {
            const text = section.lines.join("\n");
            if (!text.trim()) continue;
            const body = make("div", "chat-part");
            if (section.folded) {
                const details = make("details", "chat-analysis");
                details.open = document.documentElement?.hasAttribute?.("data-expanded") || false;
                details.append(make("summary", "", section.name), body);
                markdownBody(body, [section.body, ...section.lines.slice(1)].join("\n"));
                target.append(details);
            } else {
                markdownBody(body, text);
                target.append(body);
            }
        }
    }
    function markdownBody(target, markdown) {
        if (!markdown || typeof markdown !== "string") return;
        target.classList.add("chat-prose");
        const lines = markdown.replace(/\r\n?/g, "\n").split("\n");
        const fragment = document.createDocumentFragment();
        let block;
        for (let i = 0; i < lines.length; i++) {
            const line = lines[i];
            if (!line.trim()) { block = null; continue; }
            const fence = /^\s*```([^\s`]*)/.exec(line);
            if (fence) {
                const code = [];
                while (++i < lines.length && !/^\s*```\s*$/.test(lines[i])) code.push(lines[i]);
                const box = make("div", "chat-code");
                const head = make("div", "chat-code-head");
                head.append(make("span", "", fence[1].slice(0, 36) || "纯文本"), copyButton(code.join("\n"), "复制代码"));
                box.append(head, make("pre", "", code.join("\n")));
                fragment.append(box);
                block = null;
                continue;
            }
            if (line.includes("|") && lines[i + 1]?.includes("|") &&
                lines[i + 1].trim().replace(/^\||\|$/g, "").split("|")
                    .every(cell => /^:?-{3,}:?$/.test(cell.trim()))) {
                const wrap = make("div", "chat-table");
                const table = make("table");
                const row = (value, tag) => {
                    const tr = make("tr");
                    for (const cell of value.trim().replace(/^\||\|$/g, "").split("|")) {
                        const td = make(tag);
                        inline(td, cell.trim());
                        tr.append(td);
                    }
                    table.append(tr);
                };
                row(line, "th");
                i++;
                while (lines[i + 1]?.includes("|")) row(lines[++i], "td");
                wrap.append(table);
                fragment.append(wrap);
                block = null;
                continue;
            }
            const item = /^\s*(?:([-*+])|(\d+)[.)])\s+(.+)$/.exec(line);
            const heading = /^#{1,6}\s+(.+)$/.exec(line);
            const quote = /^>\s?(.*)$/.exec(line);
            const tag = item ? (item[1] ? "ul" : "ol") : heading ? "h4" : quote ? "blockquote" : "p";
            if (!block || block.localName !== tag || heading) {
                block = make(tag);
                if (tag === "ol" && item[2].length < 7) block.start = Number(item[2]);
                fragment.append(block);
            }
            if (item) {
                const li = make("li");
                inline(li, item[3]);
                block.append(li);
            } else {
                if (block.childNodes.length) block.append(make("br"));
                inline(block, heading?.[1] ?? quote?.[1] ?? line);
            }
        }
        target.replaceChildren(fragment);
    }
    const turnNodes = new WeakMap();
    function tools(row, turn, { edit, retry, panel }) {
        turnNodes.set(turn, row);
        const bar = make("div", "chat-tools");
        const extra = make("details", "chat-extra");
        const more = make("summary", "context-action");
        const actions = make("div");
        extra.append(more, actions);
        if (turn.replay) actions.append(make("span", "context-note", "已重新生成"));
        const save = button("", () => {
            turn.starred = !turn.starred;
            label();
        });
        function label() {
            more.textContent = turn.starred ? "★ 更多" : "更多";
            save.textContent = turn.starred ? "★ 已收藏" : "☆ 收藏";
            save.setAttribute("aria-pressed", String(Boolean(turn.starred)));
        }
        label();
        const branch = button("从此继续", () => panel.resume(turn), "context-action chat-resume");
        branch.title = "后续提问从这条回答继续，其他记录仍可查看";
        bar.append(copyButton(turn.answer, "复制回答"), button("重新生成", retry), extra);
        actions.append(button("编辑问题", edit), save, branch);
        if (turn.usage) actions.append(make("small", "", "输入 " + fmt(turn.usage.input) + " · 输出 " + fmt(turn.usage.output)));
        row.append(bar);
    }

    function record(owner, turns, turn, result) {
        const mark = accept(owner, result, false, turn.previousCount);
        turn.after = session(owner).info;
        turn.root = turn.root || turn.after.cursor;
        turn.marks = mark ? [mark] : [];
        turns.push(turn);
        return mark;
    }
    function checkpoint(owner, turns, result) {
        const current = turns.findLast(t => t.after === session(owner).info);
        if (!current) throw new Error("找不到当前问答。");
        const mark = accept(owner, result, true);
        current.after = session(owner).info;
        current.marks.push(mark);
        return mark;
    }
    function start(owner, turns, replay) {
        if (replay) return { before: replay.before, previousCount: replay.previousCount,
            root: replay.before ? replay.root : null };
        const info = session(owner).info;
        const current = info && turns.findLast(t => t.after === info);
        return { before: info?.cursor || null, previousCount: info?.compacted || 0, root: current?.root };
    }
    function detach(turns) {
        for (const turn of turns) {
            turnNodes.delete(turn);
            for (const mark of turn.marks) markNodes.delete(mark);
        }
    }

    function panel({ mount, getOwner, busy, compact, clear, download, turns, hint, input, thread }) {
        const trigger = button("", () => pop.hidden ? open() : close(), "context-trigger");
        const ring = make("span", "context-ring");
        const caption = make("span");
        trigger.append(ring, caption);
        trigger.setAttribute("aria-controls", mount.id + "-panel");
        trigger.setAttribute("aria-expanded", "false");
        trigger.setAttribute("aria-haspopup", "dialog");
        const pop = make("div", "context-panel");
        pop.id = mount.id + "-panel";
        pop.hidden = true;
        pop.setAttribute("role", "dialog");
        pop.setAttribute("aria-label", "对话上下文");
        const title = make("div", "context-title");
        title.append(make("strong", "", "对话上下文"), button("关闭", () => close(true)));
        const values = make("div", "context-values");
        const value = make("strong"), remaining = make("span");
        values.append(value, remaining);
        const bar = make("div", "context-progress"), fill = make("div");
        bar.setAttribute("role", "meter");
        bar.setAttribute("aria-label", "历史上下文估算用量");
        bar.setAttribute("aria-valuemin", "0");
        bar.setAttribute("aria-valuemax", "100");
        bar.append(fill);
        const count = make("div", "context-note");
        const charge = make("div", "context-note");
        const preview = make("details", "context-preview");
        const heading = make("summary"), summary = make("p");
        preview.append(heading, summary);
        const settings = make("div", "context-settings");
        const capacity = make("label", "", "历史预算");
        const budget = make("select");
        budget.setAttribute("aria-label", "历史上下文预算");
        for (const n of [1024, 2048, 4096, 8192]) {
            const option = make("option", "", fmt(n) + " Token");
            option.value = String(n);
            budget.append(option);
        }
        capacity.append(budget);
        const toggle = make("label", "", "达到 80% 后自动压缩");
        const auto = make("input");
        auto.type = "checkbox";
        toggle.append(auto);
        settings.append(capacity, toggle);
        const explanation = make("p", "context-note");
        const actions = make("div", "context-actions");
        function command(name, run) {
            const action = button(name, () => { close(); run(); }, "btn btn-sm btn-secondary");
            actions.append(action);
            return action;
        }
        const compress = command("立即压缩", compact);
        const save = command("导出对话", exportChat);
        const restart = command("新对话", clear);
        const finder = make("div", "chat-finder");
        const search = make("input");
        search.type = "search";
        search.placeholder = "查找问题、回答和摘要";
        search.setAttribute("aria-label", "查找当前对话");
        const saved = button("☆ 收藏", () => {
            starred = !starred;
            matches();
        });
        let starred = false;
        const results = make("div", "chat-matches");
        function matches() {
            const q = search.value.trim().toLowerCase();
            results.replaceChildren();
            saved.setAttribute("aria-pressed", String(starred));
            saved.textContent = starred ? "★ 已收藏" : "☆ 收藏";
            results.hidden = !q && !starred;
            if (!results.hidden) {
                const list = turns().filter(t => (!starred || t.starred) && (!q ||
                    [t.message, t.answer, ...(t.marks || []).map(m => m.summary)]
                        .some(value => value.toLowerCase().includes(q))));
                results.append(make("small", "context-note", "找到 " + list.length + " 条问答"));
                for (const turn of list.reverse()) {
                    const mark = q && !turn.message.toLowerCase().includes(q) && !turn.answer.toLowerCase().includes(q)
                        ? turn.marks.findLast(m => m.summary.toLowerCase().includes(q)) : null;
                    const target = button((turn.starred ? "★ " : "") + (mark ? "摘要 · " : "") + turn.message.slice(0, 120), () => {
                        close();
                        const row = mark ? markNodes.get(mark) : turnNodes.get(turn);
                        if (!row?.isConnected) return;
                        if (mark) row.open = true;
                        else if (q) {
                            for (const box of row.querySelectorAll(".chat-analysis")) {
                                if (box.textContent.toLowerCase().includes(q)) box.open = true;
                            }
                        }
                        row.scrollIntoView({ block: "center" });
                        row.tabIndex = -1;
                        row.focus({ preventScroll: true });
                    }, "chat-match");
                    results.append(target);
                }
            }
            position();
        }
        search.addEventListener("input", matches);
        search.addEventListener("keydown", event => {
            if (event.key === "Enter" && !event.isComposing) {
                event.preventDefault();
                results.querySelector("button")?.click();
            }
        });
        finder.append(search, saved);
        pop.append(title, values, bar, count, charge, preview, settings, explanation, actions, finder, results);
        const live = make("span", "context-live");
        live.setAttribute("role", "status");
        live.hidden = true;
        mount.append(live, trigger, pop);
        let owner, activeTurn;
        const latest = button("↓ 最新", () => {
            thread.scrollTop = thread.scrollHeight;
            latest.hidden = true;
        }, "chat-latest");
        latest.hidden = true;
        if (thread) {
            mount.prepend?.(latest);
            thread.addEventListener("scroll", () => {
                latest.hidden = !turns().length ||
                    thread.scrollHeight - thread.scrollTop - thread.clientHeight < 100;
            }, { passive: true });
        }
        function resume(turn) {
            const state = getOwner();
            if (busy() || !state || !turns().includes(turn)) return;
            session(state).info = turn.after;
            session(state).usage = turn.usage;
            update();
            hint("已切换到所选回答，可从这里继续提问。");
            input?.focus();
        }
        function highlight(turn, active) {
            const el = turnNodes.get(turn)?.querySelector(".chat-resume");
            if (!el) return;
            el.textContent = active ? "当前上下文" : "从此继续";
            el.disabled = active;
            el.setAttribute("aria-pressed", String(active));
        }
        function update(status = busy() ? live.textContent : "") {
            const state = getOwner();
            if (owner !== state || (activeTurn && !turns().length)) {
                close();
                preview.open = false;
                owner = state;
                latest.hidden = true;
                live.textContent = search.value = "";
                results.replaceChildren();
                starred = false;
            }
            mount.hidden = !state;
            if (!state) { summary.textContent = ""; charge.textContent = ""; activeTurn = null; return; }
            const memory = session(state);
            const info = memory.info;
            if (info !== activeTurn?.after || !info) {
                highlight(activeTurn, false);
                activeTurn = info ? turns().findLast(t => t.after === info) : null;
            }
            highlight(activeTurn, true);
            if (!info) latest.hidden = true;
            const used = info?.used || 0;
            const limit = memory.budget;
            const pct = Math.floor(used * 100 / limit);
            const level = used >= limit ? "full" : used * 5 >= limit * 4 ? "near" : "normal";
            const text = "历史上下文约 " + fmt(used) + " / " + fmt(limit) + " Token，已用 " + pct + "%";
            trigger.title = text;
            trigger.setAttribute("aria-label", text + "，查看与管理");
            mount.dataset.level = level;
            mount.style.setProperty("--context-fill", Math.min(100, pct) + "%");
            caption.textContent = pct + "%";
            value.textContent = "约 " + fmt(used) + " / " + fmt(limit) + " Token";
            remaining.textContent = used > limit ? "超出预算" : "剩余 " + (100 - pct) + "%";
            bar.setAttribute("aria-valuenow", String(Math.min(100, pct)));
            bar.setAttribute("aria-valuetext", text);
            count.textContent = (info?.turns || 0) + " 轮问答 · 保留 " + (info?.retained || 0) +
                " 轮原文 · 已压缩 " + (info?.compacted || 0) + " 轮";
            charge.hidden = !memory.usage;
            charge.textContent = memory.usage ? "上次请求用量 · 输入 " + fmt(memory.usage.input) +
                " / 输出 " + fmt(memory.usage.output) + " Token" : "";
            preview.hidden = !info?.summary;
            heading.textContent = info?.method === "local" ? "本地摘要" : "模型摘要";
            summary.textContent = info?.summary || "";
            budget.value = String(limit);
            auto.checked = memory.auto;
            explanation.textContent = "历史估算不含系统指令、本轮问题与检索片段。" +
                (memory.auto ? "压缩会调用已授权模型，失败时使用本地摘要。" : "自动压缩已关闭，达到预算后请手动压缩。");
            auto.disabled = budget.disabled = busy();
            compress.disabled = busy() || !info?.retained;
            save.disabled = !turns().length;
            restart.disabled = busy() || (!info && !turns().length && !state.log?.childElementCount);
            live.hidden = !status;
            live.textContent = status;
            if (!pop.hidden) matches();
        }
        function exportChat() {
            if (!turns().length) return hint("暂无可导出的对话。");
            download(exportText(turns()), "text/markdown;charset=utf-8", "SuperMedicine-chat.md");
        }
        function position() {
            if (pop.hidden) return;
            const box = trigger.getBoundingClientRect();
            const left = Math.max(10, Math.min(innerWidth - pop.offsetWidth - 10, box.right - pop.offsetWidth));
            pop.style.left = left + "px";
            pop.style.bottom = Math.max(10, Math.min(innerHeight - pop.offsetHeight - 10, innerHeight - box.top + 9)) + "px";
        }
        function open() {
            if (!getOwner()) return hint("请先选择工作区。");
            update();
            pop.hidden = false;
            matches();
            trigger.setAttribute("aria-expanded", "true");
            position();
            title.querySelector("button").focus({ preventScroll: true });
        }
        function close(focus = false) {
            pop.hidden = true;
            trigger.setAttribute("aria-expanded", "false");
            if (focus) trigger.focus({ preventScroll: true });
        }
        function find() {
            open();
            if (!pop.hidden) search.focus();
        }
        function slash(value) {
            const commands = { "/": open, "/context": open, "/find": find, "/compact": compact, "/new": clear, "/export": exportChat };
            const name = value.trim().toLowerCase();
            if (!Object.hasOwn(commands, name)) return false;
            commands[name]();
            return true;
        }
        auto.addEventListener("change", () => {
            if (owner && !busy()) session(owner).auto = auto.checked;
            update();
        });
        budget.addEventListener("change", () => {
            if (owner && !busy()) session(owner).budget = Number(budget.value);
            update();
        });
        preview.addEventListener("toggle", position);
        document.addEventListener("pointerdown", e => { if (!pop.hidden && !mount.contains(e.target)) close(); }, true);
        document.addEventListener("focusin", e => { if (!pop.hidden && !mount.contains(e.target)) close(); });
        document.addEventListener("keydown", e => {
            if (!pop.hidden && e.key === "Escape") {
                e.preventDefault();
                e.stopImmediatePropagation();
                close(true);
            }
        }, true);
        globalThis.addEventListener("resize", position);
        document.addEventListener("scroll", position, true);
        return { update, close, slash, resume, find };
    }
    return { panel, post, readStream, reveal, stages, processView, appendDelta, reference, action, payload, detach, start, record, checkpoint, accept, session, reset, marker, render, tools, usage };
})();
