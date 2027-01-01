/**
     * SuperMedicine 网页界面 — 客户端逻辑
     *
     * 管理 WebSocket 连接、页面导航、API 调用、数据渲染和实时更新。
 */

(function () {
    "use strict";

    // ---- DOM 引用 ---------------------------------------------------------

    const chatKit = globalThis.SMChat;
    const messagesEl = document.getElementById("messages");
    const chatForm = document.getElementById("chat-form");
    const chatInput = document.getElementById("chat-input");
    const sendBtn = document.getElementById("send-btn");
    const statusIndicator = document.getElementById("status-indicator");
    const statusText = document.getElementById("status-text");
    const projectStatusEl = document.getElementById("project-status");
    const hamburgerBtn = document.getElementById("hamburger-btn");
    const drawerMenu = document.getElementById("drawer-menu");
    const drawerOverlay = document.getElementById("drawer-overlay");
    const drawerCloseBtn = document.getElementById("drawer-close-btn");
    const chatWsSelect = document.getElementById("chat-ws-select");
    const chatAgentMode = document.getElementById("chat-agent-mode");
    const webAuthTokenInput = document.getElementById("web-auth-token");
    const webAuthSave = document.getElementById("web-auth-save");
    let assistantStreamMessage = null;
    const pendingText = new Map();
    let streamFrame = null;

    const byId = id => document.getElementById(id);
    const native = document.documentElement.dataset?.runtime === "rust";
    const selectorIds = ["global-ws-select", "chat-ws-select", "paper-ws-select",
        "exp-ws-select", "tool-ws-select", "dialog-ws-select", "record-ws-select"];
    const projectName = project => project.display_name || project.name || project.id;
    const projects = new Map();
    let statusRevision = 0;
    let evidenceRevision = 0;
    let chatRequest = null;
    const compact = globalThis.matchMedia?.("(max-width: 900px)");
    const navigation = [...document.querySelectorAll(".drawer-nav .tab-btn")];

    function switchSettings(name) {
        document.querySelectorAll("[data-settings]").forEach(button => {
            const selected = button.dataset.settings === name;
            button.setAttribute("aria-pressed", String(selected));
            byId("settings-" + button.dataset.settings).hidden = !selected;
        });
    }

    function go(page, start) {
        if (page === "statistics" && native) {
            byId("open-statistics").click();
            return;
        }
        if (start === "import" && !currentWorkspaceId && !projects.size) {
            go("workspaces", "create");
            return;
        }
        const button = navigation.find(item => item.dataset.tab === page);
        if (!button) return;
        button.click();
        if (start === "create") {
            byId("workspace-form").classList.remove("hidden");
            byId("ws-id").focus();
        } else if (start === "import") {
            if (!currentWorkspaceId) {
                showToast("请选择要导入的工作区。", "warning");
                byId("paper-ws-select").focus();
                return;
            }
            byId("paper-form").classList.remove("hidden");
            byId(native ? "paper-file" : "paper-source").focus();
        } else if (page === "settings" && ["models", "permissions", "appearance", "general"].includes(start)) {
            switchSettings(start);
        }
    }

    function openFinder() {
        const dialog = byId("finder");
        if (dialog.open) return;
        closeDrawer();
        const field = byId("navigation-search");
        field.value = "";
        field.dispatchEvent(new Event("input"));
        dialog.showModal();
        field.focus();
    }

    function installFinder() {
        const field = byId("navigation-search");
        const dialog = byId("finder");
        const list = byId("finder-options");
        const items = [
            ...navigation.map(tab => [tab.textContent.trim(), tab.dataset.tab, "",
                tab.dataset.tab === "self-evolution" ? "自进化 复核模板" : ""]),
            ["新建工作区", "workspaces", "create"], ["导入论文", "papers", "import", "PDF 文献"],
            ["论文阅读器", "papers", "", "原文 选文 论文问答 阅读"],
            ["模型配置", "settings", "models", "LLM 模型服务"],
            ["权限与协作", "settings", "permissions", "多智能体"],
            ["外观", "settings", "appearance", "主题色 背景 图片 深色 浅色 透明度"],
            ["通用与日志", "settings", "general", "日志容量"],
            ...(native ? [["统计分析与绘图", "statistics", "", "生存分析 图表"]] : [])
        ];
        let index = 0;
        function highlight() {
            for (const [i, button] of [...list.children].entries()) {
                button.classList.toggle("selected", i === index);
                if (i === index) {
                    field.setAttribute("aria-activedescendant", button.id);
                    button.scrollIntoView({ block: "nearest" });
                }
            }
        }
        field.addEventListener("input", () => {
            list.replaceChildren();
            field.removeAttribute("aria-activedescendant");
            const query = field.value.trim().toLowerCase();
            for (const [label, page, start, aliases] of items) {
                if (![label, page, start, aliases].join(" ").toLowerCase().includes(query)) continue;
                const button = document.createElement("button");
                button.textContent = label;
                button.id = "goto-" + list.children.length;
                button.addEventListener("click", () => {
                    dialog.close();
                    go(page, start);
                });
                list.append(button);
            }
            if (!list.children.length) list.textContent = "没有匹配项";
            index = 0;
            highlight();
        });
        field.addEventListener("keydown", event => {
            if (event.isComposing || !list.children.length) return;
            const size = list.children.length;
            if (event.key === "Enter") list.children[index].click();
            else if (event.key === "ArrowUp") index = (index + size - 1) % size;
            else if (event.key === "ArrowDown") index = (index + 1) % size;
            else return;
            event.preventDefault();
            highlight();
        });
        byId("open-finder").addEventListener("click", openFinder);
        dialog.addEventListener("click", event => {
            if (event.target === dialog) dialog.close();
        });
    }

    function installWorkbench() {
        if (!navigation.length) return;
        if (native) {
            document.querySelectorAll("[data-native-label]").forEach(element => {
                element.textContent = element.dataset.nativeLabel;
            });
        }
        // Reuse the actual column headings on compact screens, even for dynamic rows.
        document.querySelectorAll(".data-table").forEach(table => {
            const labels = Array.from(table.querySelectorAll("thead th"), th => th.textContent.trim());
            function labelRow(row) {
                for (const cell of row.cells || []) {
                    if (cell.colSpan === 1) cell.dataset.label = labels[cell.cellIndex] || "";
                }
            }
            const tbody = table.tBodies[0];
            for (const row of tbody.rows) labelRow(row);
            new MutationObserver(changes => {
                for (const change of changes) change.addedNodes.forEach(labelRow);
            }).observe(tbody, {childList: true});
        });
        byId("global-ws-select").addEventListener("change", event => {
            handleWorkspaceSelection(event.target.value);
            if (compact?.matches) closeDrawer();
        });
        document.querySelectorAll("[data-go]").forEach(button => {
            button.addEventListener("click", () => go(button.dataset.go, button.dataset.start));
        });
        document.querySelectorAll("[data-settings]").forEach(button => {
            button.addEventListener("click", () => switchSettings(button.dataset.settings));
        });
        byId("hero-action").addEventListener("click", () => {
            const selected = projects.get(currentWorkspaceId);
            if (!selected) go("workspaces", "create");
            else if (selected.paper_count === 0) go("papers", "import");
            else go("chat");
        });
        byId("welcome-action").addEventListener("click", () => {
            const selected = projects.get(currentWorkspaceId);
            if (!selected) go("workspaces", projects.size ? undefined : "create");
            else go("papers", selected.paper_count === 0 ? "import" : undefined);
        });
        if (native) {
            byId("connection-help").textContent = "连接本机服务。";
            for (const id of ["llm-api-format", "llm-base-url", "llm-model"]) {
                byId(id).labels[0].textContent = byId(id).labels[0].textContent.replace("（可选）", "");
            }
            byId("llm-api-format").placeholder = "openai、responses、openrouter 或 anthropic";
        }
        const options = byId("chat-options");
        options.addEventListener("keydown", event => {
            if (event.key === "Escape" && options.open) {
                options.open = false;
                options.querySelector("summary").focus();
                event.stopPropagation();
            }
        });
        options.querySelector("[data-go]").addEventListener("click", () => { options.open = false; });
        const closeOptions = event => {
            if (options.open && !options.contains(event.target)) options.open = false;
        };
        document.addEventListener("pointerdown", closeOptions);
        document.addEventListener("focusin", closeOptions);
        byId("web-auth-token").addEventListener("keydown", event => {
            if (event.key === "Enter" && !event.isComposing) byId("web-auth-save").click();
        });
        byId("paper-search-query").addEventListener("keydown", event => {
            if (event.key === "Enter" && !event.isComposing) searchPapersOnline();
        });
        document.addEventListener("pointerdown", event => {
            if (!byId("connection").contains(event.target)) byId("connection").open = false;
        });
        navigation[0].setAttribute("aria-current", "page");
        compact?.addEventListener("change", closeDrawer);
        closeDrawer();
        installFinder();
        // Each curve is a projected cross-section of one illustrative surface.
        const contours = byId("contours");
        for (let layer = 0; layer < 42; layer++) {
            const curve = document.createElementNS(contours.namespaceURI, "path");
            const z = layer / 41;
            const points = [];
            for (let x = 0; x <= 445; x += 3) {
                const hill = Math.exp(-(((x - 203 - 116 * z) / (57 + 21 * z)) ** 2));
                const wave = 25 * Math.sin(x / 50 - z * 4.8);
                const y = 121 + z * 112 + wave - hill * (98 + 42 * Math.sin(z * Math.PI));
                points.push((x ? "L" : "M") + x + " " + y.toFixed(1));
            }
            curve.setAttribute("d", points.join(""));
            curve.setAttribute("opacity", (0.32 + 0.6 * z).toFixed(2));
            contours.append(curve);
        }
    }

    // Drafts and full conversations in inactive views also belong to this document.
    let statistics, openingStatistics = false;
    function hasUnsavedDrafts() {
        return logDraft || multiDraft || permissionDraft || providerDraft || statistics?.hasInput() ||
            paperReader?.hasDraft() || studyRecords?.hasDraft() ||
            [...draftFields, "ws-id", "ws-name", "paper-file", "log-message"].some(id => byId(id).value) ||
            [...workspaceViews.values()].some(view => view !== currentView && Object.values(view.drafts).some(Boolean));
    }

    function leavingNotice() {
        const pending = [];
        if (chatProcessing) pending.push("中断当前问答");
        if (hasUnsavedDrafts()) pending.push("丢弃未保存的草稿");
        if (paperReader?.hasConversation() || [...workspaceViews.values()].some(view => view.turns.length)) {
            pending.push("清除本窗口的问答和收藏");
        }
        return pending.length ? "离开将" + pending.join("、") + "。" : "";
    }

    async function openStatistics(event) {
        if (event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
        // Keep even an active model request alive. The standalone URL stays
        // available for direct navigation and browsers without Shadow DOM.
        if (globalThis.HTMLDialogElement && globalThis.ShadowRoot) {
            event.preventDefault();
            if (openingStatistics) return;
            const revision = navigationRevision;
            openingStatistics = true;
            try {
                if (!statistics) {
                    const { createStatistics } = await import("/static/statistics.js");
                    statistics = await createStatistics();
                }
                if (revision === navigationRevision && !document.querySelector("dialog[open]")) {
                    if (drawerMenu.classList.contains("open")) closeDrawer();
                    statistics.show();
                }
                return;
            } catch {
                showToast("统计页面加载失败，请重新连接后再试。", "error");
                return;
            } finally {
                openingStatistics = false;
            }
        }
        const warning = leavingNotice();
        if (!warning) return;
        event.preventDefault();
        const url = event.currentTarget.href;
        if (await openAppDialog({title: "打开统计分析", message: warning, acceptLabel: "离开工作台",
            danger: true, focusCancel: true})) location.assign(url);
    }

    function renderDashboard() {
        const selected = projects.get(currentWorkspaceId);
        const empty = selected?.paper_count === 0;
        byId("hero-kicker").textContent = selected ? "当前工作区" : "研究总览";
        byId("hero-title").textContent = selected ? projectName(selected) : (projects.size ? "选择工作区" : "工作区");
        byId("hero-label").textContent = !selected ? "新建工作区" : (empty ? "导入论文" : "发起问答");
        byId("hero-icon").setAttribute("d", selected && !empty
            ? "M6 18H4V4h16v14h-8l-6 4zM8 9h8m-8 4h5" : "M12 4v16M4 12h16");
        byId("hero-library").hidden = !selected || empty;
        byId("hero-detail").textContent = selected
            ? [projectName(selected) !== currentWorkspaceId ? currentWorkspaceId : "",
                Number.isSafeInteger(selected.paper_count) ? selected.paper_count + " 篇文献" : ""].filter(Boolean).join(" · ")
            : (projects.size ? "从下方列表打开已有工作区，或新建工作区。" : "创建工作区后即可导入文献。");
        byId("hero-detail").hidden = !byId("hero-detail").textContent;
        byId("welcome-detail").textContent = !selected ? "选择工作区后，可根据已索引的文献提问。" :
            (empty ? "当前工作区暂无文献。请先导入论文。" : "提问后可展开检索来源，查看文献片段。");
        byId("welcome-label").textContent = !selected ? (projects.size ? "选择工作区" : "新建工作区") :
            (empty ? "导入论文" : "查看论文库");
        byId("project-count").textContent = String(projects.size);
        const list = byId("project-list");
        list.replaceChildren();
        if (!projects.size) {
            list.innerHTML = '<div class="empty-state">暂无工作区</div>';
            return;
        }
        for (const [id, item] of projects) {
            const button = document.createElement("button");
            button.className = "project-row";
            const name = String(projectName(item));
            button.innerHTML = '<span class="monogram">' + escapeHtml(Array.from(name)[0]) +
                '</span><span><strong>' + escapeHtml(name) + '</strong><small>' + escapeHtml(id) +
                '</small></span><span>' + (Number.isSafeInteger(item.paper_count) ? item.paper_count + " 篇　" : "") +
                (id === currentWorkspaceId ? "当前" : "打开") + '</span>';
            button.addEventListener("click", () => {
                handleWorkspaceSelection(id);
                go("papers");
            });
            list.appendChild(button);
        }
    }


    // ---- 状态 -------------------------------------------------------------

    let ws = null;
    let reconnectTimer = null;
    const RECONNECT_DELAY = 3000;
    let currentWorkspaceId = null;
    let navigationRevision = 0;
    let selectorRevision = 0;
    // Keep questions and draft imports in this tab only. Other pages can
    // change the shared selector while a chat response is still in flight.
    const workspaceViews = new Map();
    const draftFields = [
        "chat-input", "paper-source", "paper-title", "paper-search-query",
        "exp-title", "exp-summary", "exp-tags", "se-instruction"
    ];
    let currentView = workspaceView(null);
    let chatView = null;
    messagesEl.replaceChildren(currentView.log);
    let chatProcessing = false;
    let chatSocket = null;
    let socketReady = false;
    let searchRevision = 0;
    let paperRevision = 0;
    let experienceRevision = 0;
    let dialogRevision = 0;
    let toolRevision = 0;
    let scanRevision = 0;
    let artifactRevision = 0;
    let logListRevision = 0;
    let logDetailRevision = 0;
    let latestDiagnostics = {};
    let webAuthToken = native ? "" : sessionStorage.getItem("supermedicine.webAuthToken") || "";

    // ---- 辅助函数 ---------------------------------------------------------

    function escapeHtml(text) {
        const div = document.createElement("div");
        div.textContent = text;
        return div.innerHTML;
    }

    function escapeAttribute(text) {
        return String(text == null ? "" : text)
            .replace(/&/g, "&amp;")
            .replace(/"/g, "&quot;")
            .replace(/</g, "&lt;")
            .replace(/>/g, "&gt;");
    }

    const notices = new Map();
    const smallNotices = globalThis.matchMedia?.("(max-width: 700px), (max-height: 500px)");
    function dismissNotice(message) {
        const notice = notices.get(message);
        if (!notice) return;
        clearTimeout(notice.timer);
        notice.element.remove();
        notices.delete(message);
    }
    function limitNotices() {
        const limit = smallNotices?.matches ? 1 : 3;
        if (notices.size <= limit) return;
        // Map order breaks ties in favour of the most recent notification.
        const ordered = [...notices].sort((a, b) => a[1].priority - b[1].priority);
        for (const [message] of ordered.slice(0, notices.size - limit)) dismissNotice(message);
    }
    smallNotices?.addEventListener("change", limitNotices);

    function showToast(message, type = "info") {
        const priority = type === "error" ? 2 : type === "warning" ? 1 : 0;
        const previous = notices.get(message);
        const element = previous?.element || document.createElement("button");
        if (previous) {
            clearTimeout(previous.timer);
            notices.delete(message);
        } else {
            element.type = "button";
            element.title = "关闭提示";
            element.textContent = message;
            element.addEventListener("click", () => dismissNotice(message));
        }
        if (!previous || priority >= previous.priority) element.className = "toast " + type;
        notices.set(message, { element, priority: Math.max(priority, previous?.priority || 0),
            timer: setTimeout(() => dismissNotice(message), 3000) });
        limitNotices();
        if (!previous && notices.has(message)) byId("toast-container").appendChild(element);
    }

    function openAppDialog(options) {
        const dialog = document.createElement("dialog");
        dialog.className = "app-dialog";
        dialog.setAttribute("aria-labelledby", "app-dialog-title");

        const panel = document.createElement("div");
        panel.className = "app-dialog-panel";
        const title = document.createElement("h3");
        title.id = "app-dialog-title";
        title.textContent = options.title || "SuperMedicine";
        const body = document.createElement(
            options.fields ? "form" : options.inputValue !== undefined
                ? (options.multiline ? "textarea" : "input")
                : (options.preformatted ? "pre" : "p")
        );
        body.className = "app-dialog-body";
        if (options.fields) {
            body.classList.add("tool-options");
            const hint = document.createElement("p");
            hint.textContent = options.message;
            body.append(hint);
            for (const field of options.fields) {
                const label = document.createElement("label");
                label.textContent = field.label;
                const control = document.createElement(field.choices ? "select" : field.multiline ? "textarea" : "input");
                control.name = field.name;
                if (field.choices) {
                    for (const [value, text] of field.choices) control.add(new Option(text, value));
                } else if (field.multiline) {
                    control.rows = field.rows || 6;
                } else {
                    control.type = field.min == null ? "text" : "number";
                    control.placeholder = field.hint || "";
                    if (field.min != null) {
                        control.min = String(field.min);
                        control.max = String(field.max ?? 2147483647);
                        control.step = "1";
                    }
                }
                if (field.value != null) control.value = field.value;
                if (field.required) control.required = true;
                label.append(control);
                body.append(label);
                if (field.onlyForKind) {
                    const kind = body.elements.namedItem("tool_kind");
                    const sync = function () {
                        control.disabled = label.hidden = kind.value !== field.onlyForKind;
                    };
                    kind.addEventListener("change", sync);
                    sync();
                }
            }
        } else if (options.inputValue !== undefined) {
            body.value = options.inputValue || "";
            if (options.multiline) body.rows = options.rows || 6;
            body.setAttribute("aria-label", options.inputLabel || options.title || "输入");
        } else {
            body.textContent = options.message || "";
        }
        const actions = document.createElement("div");
        actions.className = "app-dialog-actions";
        const cancel = document.createElement("button");
        cancel.type = "button";
        cancel.className = "btn btn-secondary";
        cancel.textContent = options.cancelLabel || "取消";
        const accept = document.createElement("button");
        accept.type = "button";
        accept.className = options.danger ? "btn btn-danger" : "btn btn-primary";
        accept.textContent = options.acceptLabel || "确定";
        if (options.showCancel !== false) actions.appendChild(cancel);
        actions.appendChild(accept);
        panel.append(title, body, actions);
        dialog.appendChild(panel);
        document.body.appendChild(dialog);

        return new Promise(function (resolve) {
            function finish(value) {
                dialog.close();
                dialog.remove();
                resolve(value);
            }
            if (options.showCancel !== false) {
                cancel.addEventListener("click", function () { finish(false); });
            }
            if (options.fields) {
                body.addEventListener("submit", function (event) {
                    event.preventDefault();
                    const values = Object.fromEntries(new FormData(body));
                    if (!options.save) return finish(values);
                    if (accept.disabled) return;
                    accept.disabled = cancel.disabled = true;
                    const inputs = [...body.elements];
                    for (const field of inputs) field.readOnly = true;
                    const hint = body.firstElementChild;
                    hint.textContent = "正在保存…";
                    Promise.resolve().then(() => options.save(values)).then(() => finish(true), error => {
                        accept.disabled = cancel.disabled = false;
                        for (const field of inputs) field.readOnly = false;
                        hint.textContent = error.message;
                        hint.setAttribute("role", "alert");
                        body.scrollTop = 0;
                    });
                });
                accept.addEventListener("click", function () { body.requestSubmit(); });
            } else {
                accept.addEventListener("click", function () {
                    finish(options.inputValue !== undefined ? body.value : true);
                });
            }
            dialog.addEventListener("cancel", function (event) {
                event.preventDefault();
                if (!accept.disabled) finish(false);
            });
            dialog.addEventListener("click", function (event) {
                if (event.target === dialog && !accept.disabled) finish(false);
            });
            dialog.showModal();
            (
                options.fields ? body.elements[0] : options.inputValue !== undefined
                    ? body
                    : (options.focusCancel && options.showCancel !== false ? cancel : accept)
            ).focus();
        });
    }

    function requestTextInput(title, value, options) {
        options = options || {};
        return openAppDialog({
            title: title,
            inputValue: value == null ? "" : String(value),
            inputLabel: options.label || title,
            multiline: Boolean(options.multiline),
            rows: options.rows,
            acceptLabel: options.acceptLabel || "保存",
            cancelLabel: "取消"
        });
    }

    function requestConfirmation(message, title) {
        return openAppDialog({
            title: title || "确认操作",
            message: message,
            danger: true,
            focusCancel: true
        });
    }

    function showJsonDetails(title, data) {
        const labels = {
            id: "标识",
            title: "标题",
            name: "名称",
            status: "状态",
            summary: "摘要",
            scope: "范围",
            model: "模型",
            provider: "提供方",
            api_format: "接口格式", base_url: "接口地址", reason: "说明",
            remote: "远程服务", read_only: "只读", credential_configured: "已配置密钥",
            suggested_scope: "建议范围", requires_confirmation: "需要确认", confirmed: "已确认",
            authors: "作者", pages: "页数", notes: "笔记", doi: "DOI", pmid: "PMID",
            imported_at: "导入时间", updated_at: "更新时间",
            language: "语言",
            tool_id: "工具",
            workspace_id: "工作区",
            missing_runtime: "缺少运行环境",
            dependencies: "所需依赖",
            columns: "分析列",
            tool_kind: "分析方法",
            clusters: "聚类数",
            n_components: "输出维数",
            n_neighbors: "邻居数",
            seed: "随机种子",
            version: "版本",
            message: "说明",
            tags: "标签",
            current_provider: "当前提供方",
            selected_protocol: "当前实验协议",
            available_protocol_count: "可用方案"
        };
        const blockedKey = /(token|secret|password|api.?key|trace|stack|path|directory|entrypoint|command|headers?)/i;
        function lines(value, prefix, depth) {
            if (depth > 3 || value == null) return [];
            if (Array.isArray(value)) {
                return value.slice(0, 30).flatMap(function (item, index) {
                    return lines(item, prefix + " " + (index + 1), depth + 1);
                });
            }
            if (typeof value !== "object") {
                if (typeof value === "boolean") return [prefix + "：" + (value ? "是" : "否")];
                const text = String(value).replace(/[\u0000-\u001f\u007f]/g, " ").trim();
                return text ? [prefix + "：" + text.slice(0, 500)] : [];
            }
            return Object.keys(value).flatMap(function (key) {
                const isLimit = key === "max_tokens" && Number.isSafeInteger(value[key]) && value[key] > 0;
                if (blockedKey.test(key) && !isLimit) return [];
                const label = Object.hasOwn(labels, key) ? labels[key] : interfaceLabel(key);
                const show = ["language", "status", "scope", "api_format", "tool_kind"].includes(key) &&
                    typeof value[key] === "string" ? interfaceLabel(value[key]) : value[key];
                return lines(show, prefix ? prefix + " / " + label : label, depth + 1);
            });
        }
        const message = lines(data, "", 0).join("\n") || "暂无可显示的信息。";
        return openAppDialog({
            title: title,
            message: message,
            preformatted: true,
            acceptLabel: "关闭",
            showCancel: false
        });
    }

    function addMessage(role, content, extraClass, displayRole) {
        const div = document.createElement("div");
        let cls = "message " + role;
        if (extraClass) cls += " " + extraClass;
        div.className = cls;

        const roleLabel = document.createElement("div");
        roleLabel.className = "role";
        const roleLabels = {
            user: "你",
            assistant: "SuperMedicine",
            progress: "处理进度",
            system: "系统提示"
        };
        roleLabel.textContent = displayRole || roleLabels[role] || "系统提示";
        div.appendChild(roleLabel);
        if (role === "assistant" && chatRequest?.process) div.appendChild(chatRequest.process.details);

        const body = document.createElement("div");
        body.className = "message-body";
        body.textContent = content;
        div.appendChild(body);

        const target = chatView || currentView;
        const follow = messagesEl.scrollHeight - messagesEl.scrollTop - messagesEl.clientHeight < 65;
        target.log.appendChild(div);
        if (target === currentView) byId("welcome").hidden = true;
        if (target === currentView && (role === "user" || follow)) messagesEl.scrollTop = messagesEl.scrollHeight;
        return div;
    }

    function flushStream() {
        streamFrame = null;
        const follow = messagesEl.scrollHeight - messagesEl.scrollTop - messagesEl.clientHeight < 48;
        for (const [target, chunks] of pendingText) {
            const body = target.querySelector(".message-body");
            chatKit.appendDelta(body, chunks.join(""));
        }
        pendingText.clear();
        if (chatRequest && chatView === currentView && assistantStreamMessage?.isConnected) {
            const owner = chatRequest;
            requestAnimationFrame(() => { owner.previewPainted = true; });
        }
        if (follow && chatView === currentView) messagesEl.scrollTop = messagesEl.scrollHeight;
    }

    function showChatPhase(status) {
        const visible = currentView === chatView;
        const follow = visible && messagesEl.scrollHeight - messagesEl.scrollTop - messagesEl.clientHeight < 65;
        chatRequest.process?.update(status);
        chatRequest.status = status;
        if (visible) chatPanel.update(status);
        if (follow) messagesEl.scrollTop = messagesEl.scrollHeight;
    }

    function appendStreamingMessage(content, agent) {
        if (!content) return;
        const target = assistantStreamMessage;
        if (!target) return;
        if (agent) target.querySelector(".role").textContent = "Agent · " + interfaceLabel(agent);
        target.classList.add("streaming");
        if (!pendingText.has(target)) pendingText.set(target, []);
        pendingText.get(target).push(content);
        if (streamFrame === null) streamFrame = requestAnimationFrame(flushStream);
    }

    function setConnected(connected) {
        statusIndicator.className = connected ? "connected" : "disconnected";
        statusText.textContent = connected ? "已连接" : "已断开";
    }

    function setChatProcessing(active) {
        chatProcessing = Boolean(active);
        byId("cancel-chat").hidden = !chatProcessing;
        byId("chat-hint").hidden = !chatProcessing || currentView === chatView;
        byId("chat-hint").textContent = byId("chat-hint").hidden ? "" : "另一个工作区的请求仍在处理";
        if (chatInput) chatInput.disabled = chatProcessing;
        if (sendBtn) sendBtn.disabled = chatProcessing;
        if (chatWsSelect) chatWsSelect.disabled = chatProcessing;
        if (chatAgentMode) chatAgentMode.disabled = chatProcessing;
        byId("resume-chat").disabled = chatProcessing;
        byId("new-chat").disabled = chatProcessing;
        chatPanel.update(currentView === chatView ? chatRequest?.status || "" : "");
    }

    // Format UI-owned identifiers only. Models, file names, IDs, user text
    // and protocol values keep their original spelling.
    function interfaceLabel(value) {
        const text = String(value || "");
        if (!/^[A-Za-z][A-Za-z0-9_. -]*$/.test(text)) return text;
        const names = { api: "API", llm: "LLM", url: "URL", id: "ID", gui: "GUI",
            cli: "CLI", tui: "TUI", json: "JSON", rag: "RAG", http: "HTTP", pdf: "PDF",
            openai: "OpenAI", openrouter: "OpenRouter", opentui: "OpenTUI" };
        return text.split(/[_ .-]+/).map(part => Object.hasOwn(names, part.toLowerCase())
            ? names[part.toLowerCase()] : part.charAt(0).toUpperCase() + part.slice(1)).join("");
    }

    function localizeStatus(value) {
        var statusMap = {
            completed: "已完成",
            complete: "已完成",
            success: "成功",
            error: "错误",
            failed: "失败",
            cancelled: "已取消",
            pending: "待处理",
            running: "运行中",
            active: "活跃",
            available: "可用",
            configured: "已配置",
            unknown: "未知",
            sandbox: "沙盒",
            conservative: "保守",
            full: "完全",
            general: "通用",
            workspace: "工作区",
            global: "全局"
        };
        var key = String(value || "").toLowerCase();
        return Object.hasOwn(statusMap, key) ? statusMap[key] : interfaceLabel(value) || "未知";
    }

    function workspaceView(id) {
        if (!workspaceViews.has(id)) {
            workspaceViews.set(id, { log: document.createElement("div"), turns: [], drafts: {} });
        }
        return workspaceViews.get(id);
    }

    function switchWorkspaceView(id) {
        const next = workspaceView(id);
        for (const field of draftFields) {
            const control = document.getElementById(field);
            if (!control) continue;
            currentView.drafts[field] = control.value;
            control.value = next.drafts[field] || "";
        }
        // Never transfer an opt-in to send a paper to a model or share a
        // note outside its workspace to the next selected project.
        document.getElementById("paper-enrich").checked = false;
        document.getElementById("exp-scope").selectedIndex = 0;
        currentView = next;
        messagesEl.replaceChildren(next.log);
        byId("welcome").hidden = Boolean(next.log.children.length);
        byId("paper-file").value = "";
        byId("resume-chat").checked = false;
        byId("evidence-query").value = "";
        clearEvidence();
        if (chatProcessing) setChatProcessing(true);
        messagesEl.scrollTop = messagesEl.scrollHeight;
    }

    function syncWorkspaceSelectors(workspaceId) {
        var normalized = workspaceId || "";
        selectorIds.forEach(function (selId) {
            var sel = document.getElementById(selId);
            if (sel) sel.value = normalized;
        });
        if (currentWorkspaceId !== (normalized || null)) {
            paperReader?.close();
            switchWorkspaceView(normalized || null);
            searchRevision++;
            paperRevision++;
            experienceRevision++;
            dialogRevision++;
            resetToolView();
            if (native) {
                artifactRevision++;
                renderSelfEvolution([]);
            }
            document.getElementById("paper-search-results").textContent = "";
            document.getElementById("paper-import-status").textContent = "";
            renderPapers([]);
            renderExperiences([]);
            renderDialogHistory([]);
        }
        currentWorkspaceId = normalized || null;
        chatPanel.update(currentView === chatView ? chatRequest?.status || "" : "");
        studyRecords?.bind(currentWorkspaceId, projects.get(currentWorkspaceId)?.instance_id);
        renderDashboard();
    }

    function refreshWorkspaceBoundViews(workspaceId) {
        var normalized = workspaceId || "";
        if (!normalized) return;
        var activeTab = document.querySelector(".tab-content.active");
        if (activeTab && activeTab.id === "tab-workspaces") renderWorkspaces([...projects.values()]);
        if (activeTab && activeTab.id === "tab-dashboard") fetchStatus();
        if (activeTab && activeTab.id === "tab-tools") loadTools(normalized);
        if (native && activeTab?.id === "tab-self-evolution") loadSelfEvolution();
        if (activeTab && activeTab.id === "tab-papers") loadPapers(normalized);
        if (activeTab && activeTab.id === "tab-experiences") loadExperiences(normalized);
        if (activeTab && activeTab.id === "tab-dialog") loadDialogHistory(normalized);
    }

    function handleWorkspaceSelection(workspaceId) {
        syncWorkspaceSelectors(workspaceId);
        refreshWorkspaceBoundViews(workspaceId);
    }

    // ---- 抽屉菜单 ---------------------------------------------------------

    function openDrawer() {
        if (!compact?.matches) return;
        drawerMenu.inert = false;
        drawerMenu.classList.add("open");
        byId("main").inert = true;
        document.querySelector("header").inert = true;
        drawerCloseBtn.focus();
        drawerOverlay.classList.add("active");
        hamburgerBtn.setAttribute("aria-expanded", "true");
        drawerMenu.setAttribute("aria-hidden", "false");
    }

    function closeDrawer() {
        const wasOpen = drawerMenu.classList.contains("open");
        drawerMenu.classList.remove("open");
        byId("main").inert = false;
        document.querySelector("header").inert = false;
        drawerMenu.inert = Boolean(compact?.matches);
        if (wasOpen && compact?.matches) hamburgerBtn.focus();
        drawerOverlay.classList.remove("active");
        hamburgerBtn.setAttribute("aria-expanded", "false");
        drawerMenu.setAttribute("aria-hidden", String(Boolean(compact?.matches)));
    }

    function toggleDrawer() {
        if (drawerMenu.classList.contains("open")) {
            closeDrawer();
        } else {
            openDrawer();
        }
    }

    hamburgerBtn.addEventListener("click", toggleDrawer);
    drawerCloseBtn.addEventListener("click", closeDrawer);
    drawerOverlay.addEventListener("click", closeDrawer);

    // ---- API 辅助 ---------------------------------------------------------

    function authorizedFetch(url, opts, workspaceId) {
        opts = opts || {};
        opts.headers = Object.assign({}, opts.headers || {});
        if (webAuthToken) opts.headers.Authorization = "Bearer " + webAuthToken;
        const chatRoute = url === "/api/v1/chat" || url === "/api/v1/chat/context";
        if (!native) {
            const scope = url.match(/^\/api\/v1\/workspaces\/([^/?]+)\/papers\/[^/?]+(?:\/(?:pages\/\d+|ask|find))?$/);
            const instance = projects.get(chatRoute ? workspaceId :
                scope && decodeURIComponent(scope[1]))?.instance_id;
            if (instance) opts.headers["X-Workspace-Instance"] = instance;
        }
        if (native) {
            opts.headers["X-SuperMedicine"] = "1";
            const match = url.match(/^\/api\/v1\/workspaces\/([^/?]+)/);
            const progress = url.startsWith("/api/v1/chat/progress/");
            const id = match ? decodeURIComponent(match[1]) : progress ?
                new URLSearchParams(url.slice(url.indexOf("?") + 1)).get("workspace_id") :
                chatRoute ? workspaceId : url.startsWith("/api/v1/self-evolution") ? currentWorkspaceId : null;
            if (id) {
                const instance = projects.get(id)?.instance_id;
                if (!instance) throw new Error("请刷新工作区后重试。");
                opts.headers["X-Workspace-Instance"] = instance;
            }
        }
        opts.redirect = "error";
        return fetch(url, opts);
    }

    async function apiCall(method, url, body, signal, progress) {
        const opts = {
            method: method,
            headers: { "Content-Type": "application/json" },
        };
        if (progress) opts.headers.Accept = "application/x-ndjson";
        if (method === "GET") opts.cache = "no-store";
        if (signal) opts.signal = signal;
        if (native && body instanceof File) {
            opts.headers["Content-Type"] = body.type || "application/octet-stream";
            opts.body = body;
        } else if (body) opts.body = JSON.stringify(body);

        let resp;
        try {
            resp = await authorizedFetch(url, opts, body?.workspace_id);
        } catch (_) {
            throw new Error("服务连接失败，请检查连接后重试。");
        }
        let payload = {};
        try {
            const streamed = progress && resp.ok && resp.headers?.get("Content-Type")?.split(";")[0] === "application/x-ndjson";
            payload = streamed ? await chatKit.readStream(resp.body, progress, signal) : await resp.json();
        } catch (_) {
            if (resp.ok && resp.status !== 204) throw new Error("服务返回的数据格式有误，请重试。");
        }
        const failedAnswer = method === "POST" && /\/papers\/[^/?]+\/ask$/.test(url) && payload?.status !== "success";
        if (!resp.ok || failedAnswer || (progress && payload?.error)) {
            const code = payload?.error?.code || payload?.code || "";
            const messages = {
                ...contextErrors,
                invalid_input: "输入不符合要求，请核对内容和长度。",
                not_found: "该记录已不存在，请刷新列表。",
                forbidden: "请求与当前页面或工作区不匹配，请刷新后重试。",
                busy: "正在处理其他任务，请稍后重试。",
                invalid_note: "请检查笔记内容。标题最多 256 字，摘要最多 16000 字，最多 32 个标签，每个标签最多 64 字。",
                note_not_found: "笔记已不存在，请刷新列表。",
                invalid_record: "请检查实验记录的模板、标题和字段。",
                record_not_found: "实验记录不存在，请刷新列表。",
                record_changed: "实验记录已修改。请先导出当前内容，再打开最新记录。",
                invalid_log: "请检查日志内容、长度和容量上限。",
                invalid_metadata: "文献资料格式有误，请检查各项内容。",
                paper_identity_conflict: "文献标识与已有记录冲突，请核对 DOI 或 PMID。",
                paper_source_unavailable: "文献原件不可读取，请重新选择。",
                page_not_found: "该页不存在或没有可读正文。",
                reader_history_expired: "本篇对话已失效，请清空对话后重试。",
                stale_history: "本篇对话已失效，请清空对话后重试。",
                stale_workspace: "工作区已更换，请刷新后重新打开论文。",
                invalid_paper_request: "请检查问题、选文和页码后重试。",
                empty_page: "本页没有可读正文，请切换页面。",
                llm_configuration_error: "请在设置中配置模型，再发送问题。",
                llm_error: "模型请求失败，请检查配置和服务状态。",
                invalid_selection: "选文与原文不一致，请重新选择。",
                invalid_query: "请检查检索词和结果数量。",
                library_unavailable: "文献库暂时无法读写，请检查目录权限和磁盘空间。",
                library_incompatible: "文献库版本不兼容，请核对数据目录和程序版本。",
                library_integrity: "文献库校验失败，请先核对备份。",
                harness_unavailable: "运行记录暂时无法读写，请检查数据目录。",
                invalid_workspace_id: "工作区 ID 请使用小写字母、数字和中间连字符。",
                workspace_exists: "该工作区 ID 已被使用，请更换标识。",
                invalid_paper_size: "文件为空或超过大小限制。",
                unsupported_paper_format: "不支持该文献格式，请检查文件类型。",
                paper_changed: "文献已更新，请刷新后再编辑。",
                evidence_changed: "来源已更改，本次问答已停止。请重新检索后提交。",
                note_changed: "笔记已更新，请刷新后再编辑。",
                credential_change_required: "更换地址时请重新填写密钥。",
                credential_unavailable: "当前用户无法读取密钥，请重新输入或勾选清除已保存的密钥。",
                read_only_provider: "该提供商来自只读配置。",
                remote_confirmation_required: "本次远程调用需要你的确认。",
                missing_provider: "请先配置服务商并核对密钥来源。",
                missing_api_key: "请填写当前服务要求的 API 密钥或指定密钥环境变量。",
                sensitive_input: "检测到敏感数据，请移除后重试。",
                authentication_failed: "模型认证失败，请检查密钥。",
                invalid_citation: "回答的引用未通过核对，未显示结果。",
                review_rejected: "回答未通过复核，未显示结果。",
                incomplete_response: "回答被截断，请检查模型生成上限。",
                rate_limited: "服务达到请求频率上限，请稍后重试。",
                task_running: "该工作区已有请求正在处理，请稍后重试。",
                timeout: "等待模型超时，请检查服务后重试。",
                not_recoverable: "未找到匹配的断点，请取消恢复选项后重新提问。",
                request_error: "模型请求失败，请检查配置和服务状态。",
                literature_unavailable: "在线检索服务暂不可用，请稍后重试。",
                workspace_changed: "工作区已被替换，请刷新列表重新选择。",
                workspace_conflict: "工作区已更新，请刷新列表后重试。",
                model_changed: "模型配置已更改，请核对服务商后重新发送。",
                revision_conflict: "记录已更新，请刷新后再编辑。",
                no_evidence: "未找到可用证据，请先导入正文或调整检索词。",
                insufficient_evidence: "当前文献库未找到足够的证据，请调整问题。",
                model_unavailable: "模型尚未就绪，请检查提供商和密钥设置。",
                ocr_required: "未提取到可读正文，请先识别文字后重试。",
                permission_denied: "操作未获授权，请检查权限设置。",
                authentication_required: "需要访问令牌，请在页面顶部填写后连接。",
                invalid_authentication: "访问令牌无效，请检查后重试。",
                workspace_not_found: "找不到所选工作区，请刷新列表。",
                provider_not_found: "找不到该模型提供方，请刷新配置。",
                paper_not_found: "找不到该论文，请刷新列表。",
                tool_not_found: "找不到该工具，请重新扫描。",
                confirmation_required: "该操作需要明确确认。",
                confirmation_mismatch: "确认信息与所选记录不符，请重新选择。",
                full_access_confirmation_required: "请明确确认切换到完全访问模式。",
                invalid_tool_candidate: "工具候选已变化或不可用，请重新扫描。",
                invalid_provider_options: "请检查接口格式、超时和生成参数。",
                config_conflict: "配置已由其他窗口修改，请刷新后重试。",
                chat_unavailable: "对话服务暂时不可用，请检查模型配置后重试。",
                internal_error: "系统暂时无法完成请求，请稍后重试。"
            };
            if (!native && (resp.status === 401 || code === "invalid_authentication")) {
                byId("connection").open = true;
                setConnected(false);
            }
            const error = new Error(
                (Object.hasOwn(messages, code) && messages[code]) ||
                (resp.status >= 500
                    ? "系统暂时无法完成请求，请稍后重试。"
                    : "请求未完成，请检查输入后重试。")
            );
            error.publicReason = error.message;
            error.code = code;
            throw error;
        }
        return payload;
    }

    // ---- 页面导航 ---------------------------------------------------------

    function initTabs() {
        var tabBtns = document.querySelectorAll(".tab-btn");
        tabBtns.forEach(function (btn) {
            btn.addEventListener("click", function () {
                var tabId = this.getAttribute("data-tab");
                navigationRevision++;

                // 更新按钮状态
                tabBtns.forEach(function (b) {
                    b.classList.remove("active");
                    b.removeAttribute("aria-current");
                });
                this.classList.add("active");
                this.setAttribute("aria-current", "page");
                byId("current-page").textContent = this.textContent;
                document.title = this.textContent + " · SuperMedicine";

                // 更新内容可见性
                document.querySelectorAll(".tab-content").forEach(function (c) {
                    c.classList.remove("active");
                });
                document.getElementById("tab-" + tabId).classList.add("active");

                // 选择后关闭抽屉菜单
                closeDrawer();

                byId("main").focus({ preventScroll: true });
                window.scrollTo(0, 0);
                if (tabId !== "settings") {
                    byId("llm-api-key").value = "";
                    byId("llm-clear-key").checked = false;
                }
                // 加载当前页面数据
                loadTabData(tabId);
            });
        });
    }

    function loadTabData(tabId) {
        switch (tabId) {
            case "dashboard":
                fetchStatus();
                loadWorkspaceSelectors();
                break;
            case "chat":
                loadWorkspaceSelectors();
                break;
            case "workspaces":
                loadWorkspaces();
                break;
            case "papers":
                loadWorkspaceSelectors().then(function () {
                    var wsId = document.getElementById("paper-ws-select").value;
                    if (wsId) loadPapers(wsId);
                });
                break;
            case "experiences":
                loadWorkspaceSelectors().then(function () {
                    var wsId = document.getElementById("exp-ws-select").value;
                    if (wsId) loadExperiences(wsId);
                });
                break;
            case "tools":
                loadWorkspaceSelectors().then(function () {
                    var wsId = document.getElementById("tool-ws-select").value;
                    if (wsId) loadTools(wsId);
                });
                break;
            case "experiments":
                studyRecords?.start();
                if (native) loadWorkspaceSelectors();
                else loadExperiments();
                break;
            case "dialog":
                loadWorkspaceSelectors().then(function () {
                    var wsId = document.getElementById("dialog-ws-select").value;
                    if (wsId) loadDialogHistory(wsId);
                });
                break;
            case "settings":
                loadSettings();
                loadLLMProviders();
                loadPermissions();
                loadMultiAgent();
                break;
            case "logs":
                loadLogs();
                break;
            case "self-evolution":
                loadSelfEvolution();
                break;
            case "diagnose":
                loadDiagnostics();
                break;
        }
    }

    // ---- 状态获取 ---------------------------------------------------------

    async function fetchStatus() {
        const revision = ++statusRevision;
        try {
            const data = await apiCall("GET", "/api/v1/status");
            if (revision !== statusRevision) return;
            if (native) {
                setConnected(true);
                byId("credential-storage").textContent = data.credential_storage === "windows_dpapi_user"
                    ? "密钥由 Windows 为当前用户加密。更换电脑或用户后需重新输入。"
                    : "密钥会写入未额外加密的本机数据库，请保护数据目录。";
            }
            const runtime = data.required_runtime || {};
            const state = feature => feature?.healthy === true ? "正常" :
                feature?.healthy === false ? "异常" : "待检查";
            const rows = [
                ["版本", (native ? "Rust · " : "") + (data.version || "未知")],
                [native ? "模型配置" : "配置", data.model?.key_locked ? "密钥不可用，请在设置中重新输入或清除" :
                    data.config_initialized ? "已初始化" : "未初始化"],
                ["模型", data.model?.model || data.llm_provider || "未配置"],
                [native ? "已建工作区" : "插件", native ? data.workspace_count ?? "未知" : String(data.plugin_count ?? "未知")],
                [native ? "文献总数" : "文献检索", native ? data.paper_count ?? "未知" : state(runtime.rag)]
            ];
            projectStatusEl.innerHTML = rows.map(([term, value]) =>
                '<div class="status-row"><span>' + escapeHtml(term) + '</span><strong>' +
                escapeHtml(value) + '</strong></div>').join("");
        } catch (err) {
            if (revision !== statusRevision) return;
            if (native) setConnected(false);
            projectStatusEl.textContent = "加载状态失败，" + err.message;
        }
    }

    // ---- 工作区管理 -------------------------------------------------------

    async function loadWorkspaces() {
        if (await loadWorkspaceSelectors() === false) {
            showToast("未能读取工作区，请检查连接。", "error");
        }
    }

    function renderWorkspaces(workspaces) {
        var tbody = document.getElementById("workspace-tbody");
        if (!workspaces.length) {
            tbody.innerHTML = '<tr><td colspan="4" class="empty-state">未找到工作区</td></tr>';
            return;
        }
        tbody.innerHTML = workspaces.map(function (ws) {
            return "<tr>" +
                "<td>" + escapeHtml(ws.id || ws.name || "-") + "</td>" +
                "<td>" + escapeHtml(projectName(ws) || "-") + "</td>" +
                "<td>" + (currentWorkspaceId === (ws.id || ws.name) ? "当前" : "可用") + "</td>" +
                "<td><button class=\"btn btn-secondary btn-sm\" data-action=\"open-workspace\" data-id=\"" +
                escapeAttribute(ws.id || ws.name) + "\">打开</button> " +
                "<button class=\"btn btn-danger btn-sm\" data-action=\"delete-workspace\" data-id=\"" + escapeAttribute(ws.id || ws.name) + "\">删除</button></td>" +
                "</tr>";
        }).join("");
    }

    function setupWorkspaceForm() {
        var form = document.getElementById("workspace-form");
        document.getElementById("btn-add-workspace").addEventListener("click", function () {
            form.classList.toggle("hidden");
        });
        document.getElementById("btn-cancel-workspace").addEventListener("click", function () {
            form.classList.add("hidden");
        });
        document.getElementById("btn-save-workspace").addEventListener("click", async function () {
            if (this.disabled) return;
            var id = document.getElementById("ws-id").value.trim();
            var name = document.getElementById("ws-name").value.trim();
            if (!id) {
                showToast("工作区ID为必填项", "warning");
                return;
            }
            const previous = currentView;
            const page = document.querySelector(".tab-content.active");
            this.disabled = true;
            try {
                const created = await apiCall("POST", "/api/v1/workspaces", { id: id, name: name || undefined });
                showToast("工作区创建成功", "success");
                const unchanged = byId("ws-id").value.trim() === id && byId("ws-name").value.trim() === name;
                if (unchanged) {
                    form.classList.add("hidden");
                    byId("ws-id").value = "";
                    byId("ws-name").value = "";
                }
                const refreshed = await loadWorkspaceSelectors();
                if (refreshed === false) {
                    showToast("工作区已创建，请稍后刷新列表。", "warning");
                } else if (refreshed && unchanged && previous === currentView &&
                    page === document.querySelector(".tab-content.active") && projects.has(id) &&
                    (!native || projects.get(id).instance_id === created?.instance_id) &&
                    !byId("ws-id").value && !byId("ws-name").value) {
                    handleWorkspaceSelection(id);
                    go("papers", "import");
                }
            } catch (err) {
                showToast("创建工作区失败: " + err.message, "error");
            } finally {
                this.disabled = false;
            }
        });
        document.getElementById("btn-refresh-workspaces").addEventListener("click", loadWorkspaces);
    }

    async function deleteWorkspace(id) {
        const selected = projects.get(id);
        const retention = native ? " 文献、私有笔记、工具选择、问答摘要、实验记录和候选模板将永久删除。通用笔记和独立运行审计记录会保留。" : "";
        if (!await requestConfirmation("确定要删除工作区 '" + id + "' 吗？" + retention, "删除工作区")) return;
        if (!selected || !projects.has(id) || projects.get(id).instance_id !== selected.instance_id) return;
        try {
            await apiCall("DELETE", "/api/v1/workspaces/" + encodeURIComponent(id), { confirm: id });
            showToast("工作区已删除", "success");
            if (!projects.has(id) || projects.get(id).instance_id !== selected.instance_id) return;
            retireWorkspace(id);
            projects.delete(id);
            renderWorkspaces([...projects.values()]);
            loadWorkspaceSelectors();
        } catch (err) {
            showToast("删除工作区失败: " + err.message, "error");
        }
    }

    // ---- 工作区选择器 -----------------------------------------------------

    function retireWorkspace(id) {
        paperReader?.forget(id);
        studyRecords?.retire(projects.get(id)?.instance_id);
        if (chatRequest?.workspaceId === id) endReceiving();
        if (currentWorkspaceId === id || chatWsSelect?.value === id) handleWorkspaceSelection("");
        workspaceViews.delete(id);
    }

    async function loadWorkspaceSelectors() {
        const revision = ++selectorRevision;
        try {
            const data = await apiCall("GET", "/api/v1/workspaces");
            if (revision !== selectorRevision) return;
            if (!Array.isArray(data)) throw new Error("未能读取工作区。");
            const workspaces = data;
            const next = new Map(workspaces.map(ws => [ws.id || ws.name, ws]));
            for (const [id, previous] of projects) {
                if (!next.has(id) || next.get(id).instance_id !== previous.instance_id) retireWorkspace(id);
            }
            projects.clear();
            for (const item of workspaces) projects.set(item.id || item.name, item);
            const selectors = selectorIds;
            selectors.forEach(function (selId) {
                var sel = document.getElementById(selId);
                if (!sel) return;
                var current = sel.value || currentWorkspaceId || "";
                var defaultOption = !native && selId === "chat-ws-select"
                    ? '<option value="">无工作区（全局）</option>'
                    : '<option value="">选择工作区</option>';
                sel.innerHTML = defaultOption;
                workspaces.forEach(function (ws) {
                    var opt = document.createElement("option");
                    opt.value = ws.id || ws.name;
                    const name = projectName(ws);
                    opt.textContent = name === opt.value ? name : name + " · " + opt.value;
                    sel.appendChild(opt);
                });
                if (current) sel.value = current;
            });
            syncWorkspaceSelectors(next.has(chatWsSelect.value) ? chatWsSelect.value : "");
            renderWorkspaces(workspaces);
            return true;
        } catch (err) {
            if (revision !== selectorRevision) return;
            byId("project-list").textContent = "无法读取工作区，请重新连接。";
            return false;
        }
    }

    // ---- 论文管理 ---------------------------------------------------------

    function reportImport(data, workspaceId, online = false) {
        if (workspaceId !== document.getElementById("paper-ws-select").value) return;
        const messages = {
            indexed: "已加入本地检索。",
            metadata_only: "仅保存书目信息，未建立正文索引。",
            imported: "已加入本地检索。",
            imported_with_index_error: "索引失败，可重新导入同一文件重试。",
            ocr_required: "需要 OCR，当前无法检索正文。",
            not_indexed: "仅保存元数据，未建立正文索引。"
        };
        const status = data?.index_status ?? data?.paper?.status;
        const warnings = Array.isArray(data?.warnings) ? data.warnings.length : 0;
        const prefix = data?.duplicate ? "论文已存在。" : "论文已保存。";
        const message = prefix + (Object.hasOwn(messages, status) ? messages[status] : "索引状态未知。") +
            (native && online ? " 在线记录仅含题录及数据源提供的摘要，未下载全文。" :
                (warnings ? " 导入提示：" + warnings + " 条。" : ""));
        document.getElementById("paper-import-status").textContent = message;
        showToast(message, ["imported", "indexed"].includes(status) && !warnings ? "success" : "warning");
    }

    function setupPaperForm() {
        var form = document.getElementById("paper-form");
        document.getElementById("btn-add-paper").addEventListener("click", function () {
            if (!document.getElementById("paper-ws-select").value) {
                showToast("请先选择工作区", "warning");
                return;
            }
            form.classList.toggle("hidden");
        });
        document.getElementById("btn-cancel-paper").addEventListener("click", function () {
            form.classList.add("hidden");
        });
        document.getElementById("btn-save-paper").addEventListener("click", async function () {
            if (this.disabled) return;
            const owner = currentView;
            var wsId = document.getElementById("paper-ws-select").value;
            var source = document.getElementById("paper-source").value.trim();
            var title = document.getElementById("paper-title").value.trim();
            var enrich = document.getElementById("paper-enrich").checked;
            const file = native ? byId("paper-file").files[0] : null;
            if (file && (!file.size || file.size > 64 * 1024 * 1024)) {
                showToast("请选择大小不超过 64 MiB 的非空文件。", "warning");
                return;
            }
            if (!wsId || (native ? !file : !source)) {
                showToast(native ? "请选择工作区和文献文件。" : "请选择工作区并输入源路径", "warning");
                return;
            }
            if (enrich && !await requestConfirmation("将论文内容发送给已配置的模型，提取元数据？", "确认模型充实")) return;
            if (currentView !== owner || wsId !== byId("paper-ws-select").value) return;
            this.disabled = true;
            try {
                var body = { source_path: source, enrich: enrich, confirm_enrich: enrich };
                if (title) body.metadata = { title: title };
                const url = "/api/v1/workspaces/" + encodeURIComponent(wsId) + "/papers";
                const result = native
                    ? await apiCall("POST", url + "/upload?" + new URLSearchParams({ filename: file.name, title }), file)
                    : await apiCall("POST", url, body);
                if (currentView !== owner || wsId !== byId("paper-ws-select").value) return;
                reportImport(result, wsId);
                loadPapers(wsId);
                if ((native && byId("paper-file").files[0] !== file) ||
                    byId("paper-title").value.trim() !== title ||
                    byId("paper-source").value.trim() !== source ||
                    byId("paper-enrich").checked !== enrich) return;
                if (native) byId("paper-file").value = "";
                form.classList.add("hidden");
                document.getElementById("paper-source").value = "";
                document.getElementById("paper-title").value = "";
                document.getElementById("paper-enrich").checked = false;
            } catch (err) {
                if (currentView === owner) showToast("导入论文失败：" + err.message, "error");
            } finally {
                this.disabled = false;
            }
        });
        document.getElementById("btn-refresh-papers").addEventListener("click", function () {
            var wsId = document.getElementById("paper-ws-select").value;
            if (wsId) loadPapers(wsId);
        });
        document.getElementById("btn-search-papers").addEventListener("click", function () {
            document.getElementById("paper-search-form").classList.toggle("hidden");
        });
        document.getElementById("btn-close-paper-search").addEventListener("click", function () {
            document.getElementById("paper-search-form").classList.add("hidden");
        });
        document.getElementById("btn-run-paper-search").addEventListener(
            "click", searchPapersOnline
        );
        document.getElementById("paper-ws-select").addEventListener("change", function () {
            handleWorkspaceSelection(this.value);
        });
    }

    async function searchPapersOnline() {
        var workspaceId = document.getElementById("paper-ws-select").value;
        var query = document.getElementById("paper-search-query").value.trim();
        var source = document.getElementById("paper-search-source").value;
        var container = document.getElementById("paper-search-results");
        if (!workspaceId) {
            showToast("请先选择工作区", "warning");
            return;
        }
        if (!query) {
            showToast("请输入论文检索词", "warning");
            return;
        }
        const revision = ++searchRevision;
        container.textContent = "正在检索…";
        try {
            var data = await apiCall(
                "GET",
                "/api/v1/papers/search?q=" + encodeURIComponent(query) +
                "&source=" + encodeURIComponent(source) + "&limit=20"
            );
            if (revision !== searchRevision) return;
            if (!Array.isArray(data)) throw new Error("检索结果格式错误。");
            renderOnlinePaperResults(data, workspaceId);
        } catch (error) {
            if (revision !== searchRevision) return;
            container.textContent = "";
            showToast("互联网论文检索失败：" + error.message, "error");
        }
    }

    function renderOnlinePaperResults(records, workspaceId) {
        var container = document.getElementById("paper-search-results");
        if (!records.length) {
            container.innerHTML = '<p class="empty-state">没有找到匹配论文</p>';
            return;
        }
        container.innerHTML = records.map(function (record) {
            var details = [
                record.journal,
                record.published,
                record.doi || record.pmid
            ].filter(Boolean).join(" · ");
            return '<article class="search-result-card">' +
                '<div class="search-result-main"><strong>' +
                escapeHtml(record.title || "未命名论文") + '</strong>' +
                '<div class="text-muted">' +
                escapeHtml((record.authors || []).join(", ") || "作者未知") +
                '</div><div class="text-dim">' + escapeHtml(details) +
                '</div></div><button class="btn btn-primary btn-sm" ' +
                'data-action="import-online-paper" data-workspace="' +
                escapeAttribute(workspaceId) + '" data-source="' +
                escapeAttribute(record.source) + '" data-id="' +
                escapeAttribute(record.external_id) + '">导入</button></article>';
        }).join("");
    }

    async function importOnlinePaper(button) {
        const { source, id: externalId, workspace: workspaceId } = button.dataset;
        if (button.disabled || !workspaceId || workspaceId !== document.getElementById("paper-ws-select").value) return;
        const owner = currentView;
        button.disabled = true;
        try {
            const result = await apiCall(
                "POST",
                "/api/v1/workspaces/" + encodeURIComponent(workspaceId) +
                "/papers/import-online",
                { source: source, external_id: externalId }
            );
            if (currentView !== owner) return;
            reportImport(result, workspaceId, true);
            await loadPapers(workspaceId);
        } catch (error) {
            if (currentView === owner) showToast("导入在线论文失败：" + error.message, "error");
        } finally {
            button.disabled = false;
        }
    }

    async function loadPapers(wsId) {
        if (!wsId || wsId !== document.getElementById("paper-ws-select").value) return;
        const revision = ++paperRevision;
        try {
            const data = await apiCall("GET", "/api/v1/workspaces/" + encodeURIComponent(wsId) + "/papers");
            if (revision !== paperRevision) return;
            if (!Array.isArray(data)) throw new Error("列表格式错误。");
            renderPapers(data);
        } catch (err) {
            if (revision !== paperRevision) return;
            showToast("加载论文失败: " + err.message, "error");
        }
    }

    function paperState(paper) {
        const statuses = { imported: "已索引", indexed: "已索引", not_indexed: "仅书目", metadata_only: "仅书目",
            ocr_required: "需要 OCR", imported_with_index_error: "索引失败" };
        const status = paper.index_status || paper.status;
        if (Object.hasOwn(statuses, status)) return statuses[status];
        return paper.enriched ? "已充实" : "已导入";
    }

    function renderPapers(papers) {
        var tbody = document.getElementById("paper-tbody");
        clearEvidence();
        if (!papers.length) {
            tbody.innerHTML = '<tr><td colspan="5" class="empty-state">未找到论文</td></tr>';
            return;
        }
        tbody.innerHTML = papers.map(function (p) {
            const reader = 'data-action="read-paper" data-workspace="' + escapeAttribute(currentWorkspaceId || "") +
                '" data-id="' + escapeAttribute(p.id || "") + '"';
            return "<tr>" +
                "<td>" + escapeHtml(p.id || "-") + "</td>" +
                '<td><button class="reader-link" ' + reader + ">" +
                    escapeHtml(p.title || p.metadata?.title || "未命名论文") + "</button></td>" +
                "<td>" + escapeHtml(p.authors || p.metadata?.authors || "-") + "</td>" +
                "<td><span class=\"status-badge info\">" + escapeHtml(paperState(p)) + "</span></td>" +
                "<td>" +
                '<button class="btn btn-primary btn-sm" ' + reader + '>阅读</button> ' +
                "<button class=\"btn btn-secondary btn-sm\" data-action=\"view-paper\" data-workspace=\"" + escapeAttribute(currentWorkspaceId || "") + "\" data-id=\"" + escapeAttribute(p.id || "") + "\">详情</button> " +
                "<button class=\"btn btn-secondary btn-sm\" data-action=\"edit-paper\" data-workspace=\"" + escapeAttribute(currentWorkspaceId || "") + "\" data-id=\"" + escapeAttribute(p.id || "") + "\">编辑</button> " +
                ((!native || p.pmid || p.doi) ? "<button class=\"btn btn-secondary btn-sm\" data-action=\"enrich-paper\" data-workspace=\"" + escapeAttribute(currentWorkspaceId || "") + "\" data-id=\"" + escapeAttribute(p.id || "") + "\">补全</button> " : "") +
                "<button class=\"btn btn-danger btn-sm\" data-action=\"delete-paper\" data-workspace=\"" + escapeAttribute(currentWorkspaceId || "") + "\" data-id=\"" + escapeAttribute(p.id || "") + "\">删除</button>" +
                "</td>" +
                "</tr>";
        }).join("");
    }

    async function viewPaper(wsId, paperId) {
        const revision = paperRevision;
        const nav = navigationRevision;
        try {
            const paper = await apiCall("GET", "/api/v1/workspaces/" + encodeURIComponent(wsId) + "/papers/" + encodeURIComponent(paperId));
            if (revision !== paperRevision || wsId !== currentWorkspaceId || nav !== navigationRevision) return;
            await showJsonDetails("论文详情", {
                title: paper.title, authors: paper.authors, doi: paper.doi, pmid: paper.pmid,
                pages: paper.pages, notes: paper.notes, tags: paper.tags, status: paperState(paper),
                imported_at: paper.imported_at, updated_at: paper.updated_at, id: paper.id
            });
        } catch (error) {
            if (nav === navigationRevision && revision === paperRevision) showToast("读取论文失败：" + error.message, "error");
        }
    }

    async function editPaper(wsId, paperId) {
        const revision = paperRevision;
        try {
            const paper = await apiCall("GET", "/api/v1/workspaces/" + encodeURIComponent(wsId) + "/papers/" + encodeURIComponent(paperId));
            if (revision !== paperRevision || wsId !== currentWorkspaceId) return;
            const metadata = native ? await openAppDialog({
                title: "编辑书目信息", acceptLabel: "保存", message: "仅修改当前工作区记录。清空标识符会移除该值。",
                fields: [
                    { name: "title", label: "标题", value: paper.title },
                    { name: "doi", label: "DOI", value: paper.doi },
                    { name: "pmid", label: "PMID", value: paper.pmid }
                ]
            }) : { title: await requestTextInput("编辑论文标题", paper.title || "") };
            if (!metadata || typeof metadata.title !== "string" || revision !== paperRevision || wsId !== currentWorkspaceId) return;
            metadata.title = metadata.title.trim();
            if (!metadata.title) {
                showToast("标题不能为空。", "warning");
                return;
            }
            await apiCall(
                "PATCH",
                "/api/v1/workspaces/" + encodeURIComponent(wsId) + "/papers/" + encodeURIComponent(paperId),
                { metadata, updated_at: native ? paper.updated_at : undefined }
            );
            showToast("论文已更新", "success");
            await loadPapers(wsId);
        } catch (error) {
            showToast("更新论文失败：" + error.message, "error");
        }
    }

    async function deletePaper(wsId, paperId) {
        const owner = currentView;
        if (!await requestConfirmation("从工作区「" + wsId + "」移除论文 " + paperId + " 及其索引？", "删除论文")) return;
        if (currentView !== owner) return;
        if (!wsId || wsId !== currentWorkspaceId) return;
        try {
            await apiCall(
                "DELETE",
                "/api/v1/workspaces/" + encodeURIComponent(wsId) + "/papers/" + encodeURIComponent(paperId),
                { confirm: paperId }
            );
            if (workspaceViews.get(wsId) === owner) paperReader?.forget(wsId, paperId);
            if (owner !== currentView) return;
            showToast("论文已删除", "success");
            await loadPapers(wsId);
        } catch (error) {
            showToast("删除论文失败：" + error.message, "error");
        }
    }

    async function enrichPaper(wsId, paperId) {
        if (!wsId || !paperId) return;
        try {
            const revision = paperRevision;
            const url = "/api/v1/workspaces/" + encodeURIComponent(wsId) + "/papers/" + encodeURIComponent(paperId);
            const body = { confirm_enrich: true };
            if (native) {
                const paper = await apiCall("GET", url);
                if (wsId !== currentWorkspaceId || revision !== paperRevision) return;
                if (!paper.pmid && !paper.doi) {
                    showToast("请先编辑文献，补充 PMID 或 DOI。", "warning");
                    return;
                }
                const target = paper.pmid ? "PubMed 发送 PMID " + paper.pmid : "Crossref 发送 DOI " + paper.doi;
                if (!await openAppDialog({
                    title: "补全书目信息", focusCancel: true, acceptLabel: "联网补全",
                    message: "向 " + target + "，查询并补全缺失的书目信息？"
                })) return;
                body.updated_at = paper.updated_at;
            } else if (!await requestConfirmation("将论文内容发送给已配置的模型，提取元数据？", "确认模型充实")) return;
            if (wsId !== currentWorkspaceId || revision !== paperRevision) return;
            const result = await apiCall("POST", url + "/enrich", body);
            if (wsId !== currentWorkspaceId || revision !== paperRevision) return;
            if (native || result.status === "enriched") showToast("已核对论文元数据", "success");
            else showToast("未更新元数据，请检查模型与权限配置。", "warning");
            loadPapers(wsId);
        } catch (err) {
            showToast("充实论文失败: " + err.message, "error");
        }
    }

    // ---- 笔记管理 ---------------------------------------------------------

    function noteTags(value) {
        return value.split(/[,，]/).map(tag => tag.trim()).filter(Boolean);
    }

    function setupExperienceForm() {
        var form = document.getElementById("experience-form");
        document.getElementById("btn-add-experience").addEventListener("click", function () {
            if (!document.getElementById("exp-ws-select").value) {
                showToast("请先选择工作区", "warning");
                return;
            }
            form.classList.toggle("hidden");
        });
        document.getElementById("btn-cancel-experience").addEventListener("click", function () {
            form.classList.add("hidden");
        });
        document.getElementById("btn-save-experience").addEventListener("click", async function () {
            if (this.disabled) return;
            const view = currentView;
            var wsId = document.getElementById("exp-ws-select").value;
            var scope = document.getElementById("exp-scope").value;
            var title = document.getElementById("exp-title").value.trim();
            var summary = document.getElementById("exp-summary").value.trim();
            var tags = document.getElementById("exp-tags").value.trim();
            if (!wsId) {
                showToast("请先选择工作区", "warning");
                return;
            }
            if (!title || !summary) {
                showToast("标题和摘要为必填项", "warning");
                return;
            }
            if (scope === "general" && !await requestConfirmation(
                "通用笔记可在所有工作区查看。请确认内容不包含项目细节或敏感信息。", "保存通用笔记"
            )) return;
            if (wsId !== currentWorkspaceId || view !== currentView) return;
            this.disabled = true;
            try {
                var body = { scope: scope, title: title, summary: summary, confirm: true };
                if (tags) body.tags = noteTags(tags);
                await apiCall("POST", "/api/v1/workspaces/" + encodeURIComponent(wsId) + "/experiences", body);
                if (view !== currentView) return;
                showToast("笔记已保存", "success");
                loadExperiences(wsId);
                if (byId("exp-scope").value !== scope || document.getElementById("exp-title").value.trim() !== title ||
                    document.getElementById("exp-summary").value.trim() !== summary ||
                    document.getElementById("exp-tags").value.trim() !== tags) return;
                form.classList.add("hidden");
                document.getElementById("exp-title").value = "";
                document.getElementById("exp-summary").value = "";
                document.getElementById("exp-tags").value = "";
                document.getElementById("exp-scope").selectedIndex = 0;
            } catch (err) {
                if (view === currentView) showToast("保存笔记失败：" + err.message, "error");
            } finally {
                this.disabled = false;
            }
        });
        document.getElementById("btn-refresh-experiences").addEventListener("click", function () {
            var wsId = document.getElementById("exp-ws-select").value;
            if (wsId) loadExperiences(wsId);
        });
        document.getElementById("exp-ws-select").addEventListener("change", function () {
            handleWorkspaceSelection(this.value);
        });
    }

    async function loadExperiences(wsId) {
        if (!wsId) wsId = document.getElementById("exp-ws-select").value;
        if (!wsId || wsId !== currentWorkspaceId) return;
        const revision = ++experienceRevision;
        try {
            const data = await apiCall("GET", "/api/v1/workspaces/" + encodeURIComponent(wsId) + "/experiences?include_general=true");
            if (revision !== experienceRevision) return;
            renderExperiences(Array.isArray(data) ? data : []);
        } catch (err) {
            if (revision !== experienceRevision) return;
            showToast("加载笔记失败: " + err.message, "error");
        }
    }

    function renderExperiences(experiences) {
        var tbody = document.getElementById("experience-tbody");
        if (!experiences.length) {
            tbody.innerHTML = '<tr><td colspan="5" class="empty-state">暂无笔记</td></tr>';
            return;
        }
        tbody.innerHTML = experiences.map(function (e) {
            var tags = Array.isArray(e.tags) ? e.tags.join(", ") : (e.tags || "-");
            return "<tr>" +
                "<td>" + escapeHtml(e.id || "-") + "</td>" +
                "<td>" + escapeHtml(e.title || "-") + "</td>" +
                "<td>" + escapeHtml(localizeStatus(e.scope || "-")) + "</td>" +
                "<td>" + escapeHtml(tags) + "</td>" +
                "<td>" +
                "<button class=\"btn btn-secondary btn-sm\" data-action=\"view-experience\" data-workspace=\"" + escapeAttribute(currentWorkspaceId || "") + "\" data-id=\"" + escapeAttribute(e.id || "") + "\">查看</button> " +
                "<button class=\"btn btn-secondary btn-sm\" data-action=\"edit-experience\" data-workspace=\"" + escapeAttribute(currentWorkspaceId || "") + "\" data-id=\"" + escapeAttribute(e.id || "") + "\" data-scope=\"" + escapeAttribute(e.scope || "") + "\">编辑</button> " +
                "<button class=\"btn btn-danger btn-sm\" data-action=\"delete-experience\" data-workspace=\"" + escapeAttribute(currentWorkspaceId || "") + "\" data-id=\"" + escapeAttribute(e.id || "") + "\" data-scope=\"" + escapeAttribute(e.scope || "") + "\" data-revision=\"" + escapeAttribute(e.revision) + "\">删除</button>" +
                "</td>" +
                "</tr>";
        }).join("");
    }

    async function viewExperience(wsId, experienceId) {
        const revision = experienceRevision;
        try {
            const item = await apiCall("GET", "/api/v1/workspaces/" + encodeURIComponent(wsId) + "/experiences/" + encodeURIComponent(experienceId));
            if (revision !== experienceRevision || wsId !== currentWorkspaceId) return;
            const tags = Array.isArray(item.tags) ? item.tags.join("、") : "";
            await openAppDialog({
                title: "笔记详情",
                message: (item.title || "未命名") + "\n" +
                    [localizeStatus(item.scope), tags, item.updated_at].filter(Boolean).join(" · ") +
                    "\n\n" + (item.summary || "暂无摘要。"),
                preformatted: true, showCancel: false, acceptLabel: "关闭"
            });
        } catch (error) {
            if (revision === experienceRevision) showToast("读取笔记失败：" + error.message, "error");
        }
    }

    async function editExperience(wsId, experienceId, scope) {
        const revision = experienceRevision;
        const view = currentView;
        const url = "/api/v1/workspaces/" + encodeURIComponent(wsId) + "/experiences/" + encodeURIComponent(experienceId);
        try {
            const item = await apiCall("GET", url);
            if (revision !== experienceRevision || wsId !== currentWorkspaceId) return;
            if (item.id !== experienceId || item.scope !== scope || (native && !Number.isSafeInteger(item.revision))) {
                throw new Error("记录已变化，请刷新列表。");
            }
            const tags = Array.isArray(item.tags) ? item.tags.join(", ") : "";
            const shared = scope === "general";
            const saved = await openAppDialog({
                title: shared ? "编辑通用笔记" : "编辑工作区笔记",
                message: shared ? "各工作区均可查看修改后的内容。请勿填写项目隐私。" : "仅修改工作区「" + wsId + "」中的记录。",
                fields: [
                    { name: "title", label: "标题", value: item.title, required: true, multiline: /[\r\n]/.test(item.title), rows: 2 },
                    { name: "summary", label: "摘要", value: item.summary, required: true, multiline: true },
                    { name: "tags", label: "标签（逗号分隔）", value: tags }
                ],
                acceptLabel: shared ? "保存到所有工作区" : "保存",
                async save(values) {
                    if (view !== currentView || wsId !== currentWorkspaceId) {
                        throw new Error("工作区已切换，未提交修改。请复制草稿后关闭。");
                    }
                    const title = values.title.trim();
                    const summary = values.summary.trim();
                    if (!title || !summary) throw new Error("请填写标题和摘要。");
                    await apiCall("PATCH", url, {
                        scope, title, summary, tags: values.tags === tags ? undefined : noteTags(values.tags),
                        revision: native ? item.revision : undefined
                    });
                }
            });
            if (!saved || view !== currentView) return;
            showToast("笔记已更新", "success");
            await loadExperiences(wsId);
        } catch (error) {
            if (view === currentView) showToast("更新笔记失败：" + error.message, "error");
        }
    }

    async function deleteExperience(wsId, expId, scope, revision) {
        const view = currentView;
        if (native && (!revision || !Number.isSafeInteger(Number(revision)))) {
            showToast("无法核对笔记版本，请刷新列表。", "warning");
            return;
        }
        const owner = scope === "general" ? "所有工作区共享的通用笔记" : "工作区 " + wsId + " 中的笔记";
        if (!await requestConfirmation("确定要删除" + owner + " " + expId + " 吗？", "删除笔记")) return;
        if (!wsId || wsId !== currentWorkspaceId || view !== currentView) return;
        try {
            await apiCall("DELETE", "/api/v1/workspaces/" + encodeURIComponent(wsId) + "/experiences/" + encodeURIComponent(expId),
                { scope, confirm: expId, revision: native ? Number(revision) : undefined });
            if (view !== currentView) return;
            showToast("笔记已删除", "success");
            loadExperiences(wsId);
        } catch (err) {
            if (view !== currentView) return;
            showToast("删除笔记失败：" + err.message, "error");
            if (err.code === "note_changed" || err.code === "note_not_found") loadExperiences(wsId);
        }
    }

    // ---- 工具管理 ---------------------------------------------------------

    function setupToolForm() {
        document.getElementById("btn-refresh-tools").addEventListener("click", function () {
            var wsId = document.getElementById("tool-ws-select").value;
            if (wsId) loadTools(wsId);
        });
        document.getElementById("tool-ws-select").addEventListener("change", function () {
            handleWorkspaceSelection(this.value);
        });
        document.getElementById("tool-lang-select").addEventListener("change", function () {
            resetToolView();
            loadTools();
        });
        document.getElementById("btn-scan-tools").addEventListener("click", scanTools);
        document.getElementById("btn-add-tool").addEventListener("click", function () {
            var wsId = document.getElementById("tool-ws-select").value;
            if (!wsId) {
                showToast("请先选择工作区", "warning");
                return;
            }
            scanTools();
        });
        document.getElementById("btn-cancel-scan").addEventListener("click", function () {
            scanRevision++;
            document.getElementById("tool-scan-results").classList.add("hidden");
        });
        document.getElementById("btn-add-scanned-tools").addEventListener("click", addScannedTools);
    }

    function resetToolView() {
        toolRevision++;
        scanRevision++;
        document.getElementById("tool-scan-results").classList.add("hidden");
        document.getElementById("tool-scan-list").textContent = "";
        renderTools([]);
    }

    async function loadTools(wsId) {
        if (!wsId) wsId = document.getElementById("tool-ws-select").value;
        if (!wsId || wsId !== currentWorkspaceId) return;
        const revision = ++toolRevision;
        try {
            var lang = document.getElementById("tool-lang-select").value;
            var url = "/api/v1/workspaces/" + encodeURIComponent(wsId) + "/tools";
            if (lang) url += "?language=" + encodeURIComponent(lang);
            const data = await apiCall("GET", url);
            if (revision !== toolRevision) return;
            renderTools(flattenToolGroups(data));
        } catch (err) {
            if (revision !== toolRevision) return;
            showToast("加载工具失败: " + err.message, "error");
        }
    }

    function flattenToolGroups(data) {
        if (Array.isArray(data)) return data;
        if (!data || typeof data !== "object") return [];
        return Object.keys(data).reduce(function (items, language) {
            var group = data[language];
            if (!Array.isArray(group)) return items;
            group.forEach(function (tool) {
                if (!tool || typeof tool !== "object") return;
                if (!tool.language) tool.language = language;
                items.push(tool);
            });
            return items;
        }, []);
    }

    function renderTools(tools) {
        var tbody = document.getElementById("tool-tbody");
        if (!tools.length) {
            tbody.innerHTML = '<tr><td colspan="5" class="empty-state">未找到工具</td></tr>';
            return;
        }
        tbody.innerHTML = tools.map(function (t) {
            return "<tr>" +
                "<td>" + escapeHtml(t.name || "-") + "</td>" +
                "<td>" + escapeHtml(interfaceLabel(t.language) || "-") + "</td>" +
                "<td>" + escapeHtml(t.version || "-") + "</td>" +
                "<td><span class=\"status-badge success\">已安装</span></td>" +
                "<td>" +
                "<button class=\"btn btn-secondary btn-sm\" data-action=\"view-tool\" data-workspace=\"" + escapeAttribute(currentWorkspaceId || "") + "\" data-language=\"" + escapeAttribute(t.language || "") + "\" data-id=\"" + escapeAttribute(t.id || t.tool_id || t.name || "") + "\">查看</button> " +
                "<button class=\"btn btn-primary btn-sm\" data-action=\"prepare-tool\" data-workspace=\"" + escapeAttribute(currentWorkspaceId || "") + "\" data-language=\"" + escapeAttribute(t.language || "") + "\" data-id=\"" + escapeAttribute(t.id || t.tool_id || t.name || "") + "\">检查</button>" +
                "</td>" +
                "</tr>";
        }).join("");
    }

    async function viewTool(wsId, language, toolId) {
        const revision = toolRevision;
        try {
            const tool = await apiCall("GET", "/api/v1/workspaces/" + encodeURIComponent(wsId) + "/tools/" + encodeURIComponent(language) + "/" + encodeURIComponent(toolId));
            if (revision !== toolRevision || wsId !== currentWorkspaceId) return;
            await showJsonDetails("工具详情", tool);
        } catch (error) {
            showToast("读取工具失败：" + error.message, "error");
        }
    }

    function downloadLocal(bytes, type, name) {
        const link = document.createElement("a");
        const url = URL.createObjectURL(new Blob([bytes], { type }));
        link.href = url;
        link.download = name;
        link.click();
        setTimeout(() => URL.revokeObjectURL(url), 10000);
    }

    // Only display recognized summary fields. Never dump a whole response,
    // free-text excerpts or a binary figure into the result dialog.
    function nativeSummary(output) {
        const labels = {
            count: "样本量", n: "有效样本量", n_original: "原始样本量",
            mean: "均值", std: "标准差", median: "中位数", min: "最小值", max: "最大值",
            slope: "斜率", intercept: "截距", r_squared: "决定系数", statistic: "统计量",
            p_value: "p 值", effect_size: "效应量", degrees_of_freedom: "自由度",
            f_statistic: "F 统计量", chi_square: "卡方统计量", components: "主成分数",
            vector_bytes: "矢量图字节数", clusters: "聚类数", n_neighbors: "邻居数"
        };
        const lines = [];
        for (const [key, label] of Object.entries(labels)) {
            const value = output[key];
            if (Number.isFinite(value)) lines.push(label + "　" + Number(value.toPrecision(8)));
        }
        if (output.audit?.verdict) lines.push("图表检查　" + output.audit.verdict);
        const claims = output.claim_audit_summary;
        if (claims) lines.push("需引文的论断　" + claims.citation_required_claims, "未通过　" + claims.blocked_claims);
        if (output.validation?.status) lines.push("引用复核　" + localizeStatus(output.validation.status));
        if (!lines.length) lines.push("本次结果没有可显示的汇总指标。");
        return lines.join("\n");
    }

    async function prepareNativeTool(wsId, toolId, revision) {
        const url = "/api/v1/workspaces/" + encodeURIComponent(wsId) + "/tools/rust/" + encodeURIComponent(toolId);
        const current = () => revision === toolRevision && wsId === currentWorkspaceId;
        const tool = await apiCall("GET", url);
        if (!current()) return;
        const text = await requestTextInput(tool.name + " · 参数示例", JSON.stringify(tool.example, null, 2), {
            label: "按示例输入 JSON 参数", multiline: true, rows: 12, acceptLabel: "检查参数"
        });
        if (!current() || text === false) return;
        let parameters;
        try { parameters = JSON.parse(text); }
        catch (_) { return showToast("请按示例输入完整的 JSON 对象。", "warning"); }
        const preview = await apiCall("POST", url + "/prepare", { dry_run: true, parameters });
        if (!current()) return;
        if (preview.executed !== false || preview.status !== "prepared" ||
            (preview.uses_example && Object.keys(tool.example).length !== 0)) {
            return showToast("请按示例填写待计算的数据。", "warning");
        }
        const accepted = await openAppDialog({
            title: tool.name + " · 输入检查通过",
            message: tool.description + "\n\n确认后在本机计算。",
            focusCancel: true, acceptLabel: "执行计算"
        });
        if (!accepted || !current()) return;
        const result = await apiCall("POST", url + "/run", parameters);
        if (!current()) return;
        if (result.tool_id !== toolId || result.backend !== "rust" || !result.output || typeof result.output !== "object") {
            return showToast("返回的结果与所选工具不符，已停止显示。", "error");
        }
        const problems = result.output.audit?.issues || [];
        const failed = result.status === "error" || result.output.status === "error" ||
            result.output.audit?.verdict === "FAIL" || result.output.claim_audit_summary?.gate_status === "blocked";
        const resultPreview = nativeSummary(result.output);
        const message = failed ? "质量检查未通过" : "计算完成 · 结果预览";
        const save = await openAppDialog({
            title: tool.name, message: [message, ...problems.map(p => p.message || p.code), "", resultPreview].join("\n"),
            preformatted: true, cancelLabel: "关闭", acceptLabel: failed ? "关闭" : "下载结果", showCancel: !failed
        });
        if (save && !failed && current()) {
            downloadLocal(JSON.stringify(result, null, 2), "application/json", "analysis-result.json");
        }
    }

    async function prepareTool(wsId, language, toolId) {
        const revision = toolRevision;
        try {
            if (native) {
                await prepareNativeTool(wsId, toolId, revision);
                return;
            }
            const fields = [
                { name: "input_path", label: "工作区内输入文件", hint: "例如 data/matrix.csv" },
                { name: "output_path", label: "工作区内输出文件", hint: "可留空，不能覆盖输入" }
            ];
            if (["python-data-analysis", "r-data-analysis"].includes(toolId)) {
                fields.push({ name: "tool_kind", label: "分析方法", choices: [
                    ["all-light", "轻量分析汇总"], ["descriptive", "描述统计"], ["missing", "缺失值"],
                    ["scale", "标准化"], ["correlation", "相关性"], ["linear-regression", "线性回归"],
                    ["logistic-regression", "逻辑回归"], ["pca", "主成分分析"], ["kmeans", "K 均值聚类"],
                    ["hierarchical-clustering", "层次聚类摘要"], ["time-series", "时间序列"],
                    ["t-test", "前后两半比较"], ["chi-square", "卡方检验"], ["anova", "方差分析"],
                    ["random-forest", "随机森林依赖检查"], ["gradient-boosting", "梯度提升依赖检查"]
                ] }, { name: "columns", label: "分析列（英文逗号分隔）", hint: "例如 x1,x2" },
                { name: "clusters", label: "聚类数", hint: "默认 2，最多 256", min: 2, max: 256, onlyForKind: "kmeans" });
            } else if (["umap", "r-umap"].includes(toolId)) {
                fields.push(
                    { name: "n_neighbors", label: "邻居数", hint: "默认 15，小于行数", min: 2 },
                    { name: "n_components", label: "输出维数", hint: "默认 2，一维请用 JSON", min: 1 },
                    { name: "seed", label: "随机种子", hint: "默认 42", min: 0 }
                );
            }
            const values = await openAppDialog({
                title: "检查工具参数 · " + toolId, fields: fields, acceptLabel: "检查",
                message: "只预览命令，不运行脚本，也不检查文件内容。内置工具未指定输入时使用示例数据。"
            });
            if (!values || revision !== toolRevision || wsId !== currentWorkspaceId) return;
            const request = { dry_run: true, parameters: {} };
            for (const field of fields) {
                if (field.onlyForKind && values.tool_kind !== field.onlyForKind) continue;
                const value = (values[field.name] || "").trim();
                if (!value) continue;
                if (field.name.endsWith("_path")) request[field.name] = value;
                else request.parameters[field.name] = field.min == null ? value : Number(value);
            }
            const result = await apiCall(
                "POST",
                "/api/v1/workspaces/" + encodeURIComponent(wsId) + "/tools/" + encodeURIComponent(language) + "/" + encodeURIComponent(toolId) + "/prepare",
                request
            );
            if (revision !== toolRevision || wsId !== currentWorkspaceId) return;
            await showJsonDetails("工具检查结果", {
                tool_id: result.tool_id,
                status: "命令已准备，未执行",
                message: result.dependency_status === "unchecked" ? "尚未核实依赖，请在运行环境中检查。" : "未声明额外依赖。",
                missing_runtime: result.missing_runtime,
                dependencies: result.dependencies,
                ...request.parameters
            });
        } catch (error) {
            if (wsId === currentWorkspaceId) showToast("检查工具失败：" + error.message, "error");
        }
    }

    async function scanTools() {
        const revision = ++scanRevision;
        try {
            var lang = document.getElementById("tool-lang-select").value;
            var url = "/api/v1/tools/scan";
            if (lang) url += "?language=" + encodeURIComponent(lang);
            const data = await apiCall("GET", url);
            if (revision !== scanRevision) return;
            renderScanResults(flattenToolGroups(data));
        } catch (err) {
            if (revision !== scanRevision) return;
            showToast("扫描工具失败: " + err.message, "error");
        }
    }

    function renderScanResults(tools) {
        var container = document.getElementById("tool-scan-list");
        document.getElementById("tool-scan-results").classList.remove("hidden");
        if (!tools.length) {
            container.innerHTML = '<p class="text-muted">未找到工具</p>';
            return;
        }
        container.innerHTML = tools.map(function (t, i) {
            // Numeric positions change when the server rescans without a language filter.
            var selection = t.language + "/" + t.id;
            var ready = t.status === "ready" && t.language && t.id;
            var label = (t.name || "未知") + " [" + selection + "]" + (ready ? "" : "（不可导入）");
            return '<div class="scan-item">' +
                '<input type="checkbox" id="scan-' + i + '" value="' + escapeAttribute(selection) + '"' + (ready ? "" : " disabled") + '>' +
                '<label for="scan-' + i + '">' + escapeHtml(label) + ' #' + escapeHtml(t.index || "-") + '</label>' +
                "</div>";
        }).join("");
    }

    async function addScannedTools() {
        var wsId = document.getElementById("tool-ws-select").value;
        if (!wsId) {
            showToast("请先选择工作区", "warning");
            return;
        }
        var checkboxes = document.querySelectorAll("#tool-scan-list input[type=checkbox]:checked");
        var selections = Array.from(checkboxes).map(function (cb) { return cb.value; });
        if (!selections.length) {
            showToast("请选择要添加的工具", "warning");
            return;
        }
        try {
            const revision = scanRevision;
            const result = await apiCall("POST", "/api/v1/workspaces/" + encodeURIComponent(wsId) + "/tools", { selections: selections });
            if (wsId !== currentWorkspaceId) return;
            if (result.status === "imported") {
                showToast("所选工具已在工作区中可用", "success");
                if (revision === scanRevision) document.getElementById("tool-scan-results").classList.add("hidden");
            } else if (result.status === "partial") {
                showToast("部分工具未能导入，请检查并重新扫描。", "warning");
            } else {
                showToast("工具未导入，请重新扫描。", "error");
                return;
            }
            loadTools(wsId);
        } catch (err) {
            showToast("添加工具失败: " + err.message, "error");
        }
    }

    // ---- 实验管理 ---------------------------------------------------------

    function setupExperimentForm() {
        var form = document.getElementById("experiment-form");
        document.getElementById("btn-start-experiment").addEventListener("click", function () {
            form.classList.toggle("hidden");
        });
        document.getElementById("btn-cancel-experiment").addEventListener("click", function () {
            form.classList.add("hidden");
        });
        document.getElementById("btn-save-experiment").addEventListener("click", async function () {
            var protocol = document.getElementById("exp-protocol").value.trim();
            var sessionId = document.getElementById("exp-session-id").value.trim();
            if (!protocol) {
                showToast("实验方案为必填项", "warning");
                return;
            }
            try {
                var body = { protocol: protocol };
                if (sessionId) body.session_id = sessionId;
                var started = await apiCall("POST", "/api/v1/experiments", body);
                showExperimentDetails(started);
                showToast("实验已启动", "success");
                form.classList.add("hidden");
                document.getElementById("exp-session-id").value = "";
                loadExperiments();
            } catch (err) {
                showToast("启动实验失败: " + err.message, "error");
            }
        });
        document.getElementById("btn-refresh-experiments").addEventListener("click", loadExperiments);
        document.getElementById("exp-protocol").addEventListener("change", function () {
            var option = this.options[this.selectedIndex];
            document.getElementById("exp-protocol-description").textContent =
                option && option.dataset.description
                    ? option.dataset.description
                    : "请选择实验方案。";
        });
    }

    async function loadExperiments() {
        try {
            const data = await apiCall("GET", "/api/v1/experiments");
            renderExperiments(Array.isArray(data) ? data : []);
        } catch (err) {
            showToast("加载实验失败: " + err.message, "error");
        }
    }

    function renderExperiments(experiments) {
        var tbody = document.getElementById("experiment-tbody");
        var select = document.getElementById("exp-protocol");
        var selected = select.value;
        select.innerHTML = '<option value="">选择已导入的实验方案</option>';
        experiments.forEach(function (protocol) {
            var option = document.createElement("option");
            option.value = protocol.protocol_id || "";
            option.textContent = protocol.title || protocol.protocol_id || "未命名方案";
            option.dataset.description = protocol.description || "";
            select.appendChild(option);
        });
        if (selected && Array.from(select.options).some(function (option) {
            return option.value === selected;
        })) {
            select.value = selected;
        }
        if (!experiments.length) {
            tbody.innerHTML = '<tr><td colspan="5" class="empty-state">未找到已导入的实验方案</td></tr>';
            return;
        }
        tbody.innerHTML = experiments.map(function (e) {
            return "<tr>" +
                "<td><strong>" + escapeHtml(e.title || e.protocol_id || "-") + "</strong>" +
                '<div class="text-dim">' + escapeHtml(e.protocol_id || "") + "</div></td>" +
                "<td>" + escapeHtml(e.description || "-") + "</td>" +
                "<td>" + escapeHtml(e.step_count || 0) + "</td>" +
                "<td>" + escapeHtml(e.version || "-") + "</td>" +
                '<td><button class="btn btn-primary btn-sm" data-action="select-experiment" data-id="' +
                escapeAttribute(e.protocol_id || "") + '">选择</button></td>' +
                "</tr>";
        }).join("");
    }

    function selectExperiment(protocolId) {
        var select = document.getElementById("exp-protocol");
        select.value = protocolId || "";
        select.dispatchEvent(new Event("change"));
        document.getElementById("experiment-form").classList.remove("hidden");
        select.focus();
    }

    function showExperimentDetails(data) {
        showJsonDetails("实验详情", data);
    }

    async function viewExperiment(sessionFile) {
        if (!sessionFile) return;
        try {
            var data = await apiCall(
                "GET",
                "/api/v1/experiments?session_file=" + encodeURIComponent(sessionFile)
            );
            showExperimentDetails(data);
        } catch (err) {
            showToast("加载实验详情失败: " + err.message, "error");
        }
    }

    // ---- 对话历史 ---------------------------------------------------------

    async function showRunMonitor() {
        const owner = currentView;
        const ws = currentWorkspaceId;
        if (!ws) return showToast("请先选择工作区。", "warning");
        const base = "/api/v1/workspaces/" + encodeURIComponent(ws);
        try {
            const [report, runs] = await Promise.all([
                apiCall("GET", base + "/monitor"), apiCall("GET", base + "/runs")
            ]);
            if (owner !== currentView) return;
            const totals = report.checkpoints;
            const audit = report.permission_audit;
            const lines = [
                "问答 " + totals.runs + " 次　尝试 " + totals.attempts + " 次　进行中 " + totals.running + " 次",
                "模型请求获准 " + audit.allowed + " 次　拒绝 " + audit.denied + " 次",
                ""
            ];
            for (const [name, summary] of Object.entries(report.performance)) {
                const mode = name === "multi" ? "四角色" : "单角色";
                lines.push(mode + "　成功 " + summary.success + "　失败 " + summary.failed +
                    "　取消 " + summary.cancelled + "　平均 " + Math.round(summary.avg_duration_ms) + " ms");
            }
            lines.push("", runs.length ? "最近的运行" : "当前工作区还没有运行记录。");
            for (const run of runs) {
                const time = new Date(run.updated * 1000).toLocaleString("zh-CN");
                lines.push(time + "　" + localizeStatus(run.state) + "　" + run.duration_ms + " ms",
                    "尝试 " + run.attempts + " 次　" + interfaceLabel(run.status) + "　" + run.roles.map(interfaceLabel).join(" → "));
            }
            await openAppDialog({ title: "运行与授权记录 · " + ws, message: lines.join("\n"),
                preformatted: true, showCancel: false, acceptLabel: "关闭" });
        } catch (error) {
            if (owner === currentView) showToast("无法读取运行记录。" + error.message, "error");
        }
    }

    function setupDialogHistoryForm() {
        if (native) byId("btn-run-monitor").addEventListener("click", showRunMonitor);
        var refreshBtn = document.getElementById("btn-refresh-dialog");
        if (refreshBtn) refreshBtn.addEventListener("click", function () {
            var wsId = document.getElementById("dialog-ws-select").value;
            if (wsId) loadDialogHistory(wsId);
        });
        var wsSelect = document.getElementById("dialog-ws-select");
        if (wsSelect) wsSelect.addEventListener("change", function () {
            handleWorkspaceSelection(this.value);
        });
    }

    async function loadDialogHistory(wsId) {
        var tbody = document.getElementById("dialog-tbody");
        if (!wsId) {
            if (tbody) tbody.innerHTML = '<tr><td colspan="3" class="empty-state">选择工作区以查看对话历史</td></tr>';
            return;
        }
        if (wsId !== currentWorkspaceId) return;
        const revision = ++dialogRevision;
        try {
            var data = await apiCall("GET", "/api/v1/workspaces/" + encodeURIComponent(wsId) + "/dialog-history");
            if (revision !== dialogRevision) return;
            renderDialogHistory(Array.isArray(data) ? data : []);
        } catch (err) {
            if (revision !== dialogRevision) return;
            showToast("加载对话历史失败: " + err.message, "error");
        }
    }

    function renderDialogHistory(events) {
        var tbody = document.getElementById("dialog-tbody");
        if (!tbody) return;
        if (!events.length) {
            tbody.innerHTML = '<tr><td colspan="3" class="empty-state">暂无对话历史</td></tr>';
            return;
        }
        tbody.innerHTML = events.map(function (event) {
            return "<tr>" +
                "<td>" + escapeHtml(interfaceLabel(event.event) || "-") + "</td>" +
                "<td>" + escapeHtml(event.summary || "-") + "</td>" +
                "<td>" + escapeHtml(event.created_at || "-") + "</td>" +
                "</tr>";
        }).join("");
    }

    // ---- LLM 配置 ---------------------------------------------------------

    const bytesPerGiB = 1073741824;
    let settingsRevision = 0;
    let logDraft = false;
    let multiRevision = 0;
    let multiDraft = false;
    let permissionRevision = 0;
    let permissionDraft = false;

    async function loadSettings() {
        const revision = ++settingsRevision;
        try {
            const data = await apiCall("GET", "/api/v1/settings");
            if (revision !== settingsRevision) return;
            const logSettings = data.application_log || {};
            const maxBytes = Number(logSettings.max_total_bytes ?? bytesPerGiB);
            if (!Number.isSafeInteger(maxBytes) || maxBytes <= 0) throw new Error("日志容量超出可编辑范围。");
            const gib = String(maxBytes / bytesPerGiB);
            if (!logDraft) byId("settings-log-limit-gib").value = gib;
            document.getElementById("settings-log-info").textContent =
                "当前上限：" + maxBytes + " 字节（" + gib + " GiB）";
            const multi = data.multi_agent?.enabled ?? (data.agents?.mode === "multi");
            document.getElementById("settings-overview-info").innerHTML =
                "<div><strong>Agent：</strong>" +
                (multi ? "四角色协作" : "单角色") + "</div>" +
                "<div><strong>权限：</strong>" +
                escapeHtml(interfaceLabel(data.permission?.mode || "conservative")) + "</div>" +
                "<div><strong>RAG：</strong>" +
                escapeHtml(interfaceLabel(data.rag?.provider || "local")) + "</div>" +
                (native ? "<div><strong>实验记录：</strong>" +
                    escapeHtml(String(data.study_records?.templates ?? "—")) + " 个模板</div>" :
                    "<div><strong>实验引导：</strong>" +
                    ((data.experiment_guide || {}).enabled === false ? "关闭" : "开启") + "</div>");
        } catch (err) {
            if (revision === settingsRevision) showToast("加载设置失败：" + err.message, "error");
        }
    }

    function setupSettingsForm() {
        byId("settings-log-limit-gib").addEventListener("input", () => { logDraft = true; });
        byId("multi-agent-enabled").addEventListener("change", () => { multiDraft = true; });
        byId("permission-mode-select").addEventListener("change", () => {
            permissionDraft = true;
            byId("permission-confirm-full").checked = false;
        });
        document.getElementById("btn-refresh-settings").addEventListener(
            "click",
            function () {
                logDraft = multiDraft = permissionDraft = false;
                byId("permission-confirm-full").checked = false;
                loadSettings();
                loadLLMProviders();
                loadPermissions();
                loadMultiAgent();
            }
        );
        document.getElementById("btn-save-log-settings").addEventListener(
            "click",
            async function () {
                if (this.disabled) return;
                const gib = Number(
                    document.getElementById("settings-log-limit-gib").value
                );
                const maxBytes = Math.round(gib * bytesPerGiB);
                if (!Number.isSafeInteger(maxBytes) || maxBytes <= 0) {
                    showToast("日志容量必须是正数。", "warning");
                    return;
                }
                if (native && (maxBytes < 1024 || maxBytes > 1024 * bytesPerGiB)) {
                    showToast("日志容量须在 1 KiB 至 1024 GiB 之间。", "warning");
                    return;
                }
                this.disabled = true;
                try {
                    await apiCall(
                        "POST",
                        "/api/v1/settings/application-log",
                        { max_total_bytes: maxBytes }
                    );
                    showToast("日志设置已应用。", "success");
                    if (Number(byId("settings-log-limit-gib").value) === gib) logDraft = false;
                    await loadSettings();
                } catch (err) {
                    showToast("保存日志设置失败：" + err.message, "error");
                } finally {
                    this.disabled = false;
                }
            }
        );
    }

    let providerRevision = 0;
    let providerFormRevision = 0;
    let providerDraft = false;
    const modelOptions = { timeout: "llm-timeout", max_tokens: "llm-max-tokens", temperature: "llm-temperature", top_p: "llm-top-p" };

    function clearProviderCredentials() {
        byId("llm-api-key").value = "";
        byId("llm-api-key-env").value = "";
        byId("llm-clear-key").checked = false;
    }

    function fillProviderForm(data = {}) {
        providerFormRevision++;
        providerDraft = false;
        clearProviderCredentials();
        byId("llm-key-locked").hidden = !data.key_locked;
        byId("llm-provider-name").value = data.provider || "";
        byId("llm-api-format").value = data.api_format || "";
        byId("llm-base-url").value = data.base_url || "";
        byId("llm-model").value = data.model || "";
        describeEndpoint();
        byId("llm-set-current").checked = false;
        for (const [key, id] of Object.entries(modelOptions)) {
            byId(id).value = Number.isFinite(data[key]) ? String(data[key]) : "";
        }
    }

    function providerEndpoint(value) {
        if (!value || typeof value !== "string" || /[\s\\?#*]|%5Bredacted%5D|\[redacted\]/i.test(value)) return "";
        try {
            const url = new URL(value);
            if (!["http:", "https:"].includes(url.protocol) || url.username || url.password) return "";
            return value;
        } catch (_) {
            return "";
        }
    }

    function describeEndpoint() {
        const help = byId("llm-endpoint-help");
        const raw = byId("llm-base-url").value.trim();
        const value = providerEndpoint(raw);
        if (!value) {
            help.textContent = raw ? "请填写 HTTP 或 HTTPS 地址，不要在地址中放入密钥、查询参数或片段。" :
                "支持本机服务、反向代理及自定义路径。请填写服务实际提供的模型名称。";
            return;
        }
        const url = new URL(value);
        const local = /^(?:localhost|127(?:\.\d+){3}|\[::1\])$/.test(url.hostname);
        const format = byId("llm-api-format").value.trim().toLowerCase() ||
            byId("llm-provider-name").value.trim().toLowerCase();
        const suffix = format === "anthropic" ? "/messages" :
            ["openai_responses", "responses"].includes(format) ? "/responses" : "/chat/completions";
        const path = url.pathname.replace(/\/+$/, "");
        if (!local && url.protocol !== "https:") {
            help.textContent = "远程服务请使用 HTTPS。本机服务可填写 localhost、127.0.0.1 或 [::1]。";
            return;
        }
        if (/\/(?:chat\/completions|messages|responses)$/.test(path) && !path.endsWith(suffix)) {
            help.textContent = "地址与接口格式不一致，请核对路径或填写基础地址。";
            return;
        }
        help.textContent = (local ? "本机服务 · " : "远程服务 · ") + url.origin +
            (path.endsWith(suffix) ? path : path + suffix) +
            (local ? "。无鉴权时可留空密钥。使用反向代理时，请核对上游服务。" : "");
    }

    async function loadLLMProviders() {
        const revision = ++providerRevision;
        try {
            const data = await apiCall("GET", "/api/v1/llm/providers");
            if (revision !== providerRevision) return;
            var providers = Array.isArray(data) ? data : (data.providers || []);
            renderLLMProviders(providers);
            const active = providers.find(p => p.current || p.active || p.selected);
            const name = data.current_provider || data.last_provider || (active && (active.provider || active.name));
            document.getElementById("llm-current-info").textContent = "提供商：" + (name || "无") +
                (active?.key_locked ? " · 密钥不可用，请点“恢复密钥”重新输入或清除。" : "");
        } catch (err) {
            if (revision !== providerRevision) return;
            document.getElementById("llm-current-info").textContent = "无法加载当前提供商";
            showToast("加载 LLM 提供商失败: " + err.message, "error");
        }
    }

    function renderLLMProviders(providers) {
        var tbody = document.getElementById("llm-tbody");
        if (!providers.length) {
            tbody.innerHTML = '<tr><td colspan="4" class="empty-state">未配置提供商</td></tr>';
            return;
        }
        tbody.innerHTML = providers.map(function (p) {
            var providerName = p.provider || p.name || "";
            return "<tr>" +
                "<td>" + escapeHtml(providerName || "-") + "</td>" +
                "<td>" + escapeHtml(p.model || "-") + "</td>" +
                "<td><span class=\"status-badge " + (!p.key_locked && (p.active || p.current || p.selected) ? "success" : "info") + "\">" +
                (p.key_locked ? "密钥不可用" : p.active || p.current || p.selected ? "当前" : "可用") + "</span></td>" +
                "<td>" +
                "<button class=\"btn btn-secondary btn-sm\" data-action=\"show-llm\" data-provider=\"" + escapeAttribute(providerName) + "\">详情</button> " +
                (p.key_locked ? "" : "<button class=\"btn btn-primary btn-sm\" data-action=\"switch-llm\" data-provider=\"" + escapeAttribute(providerName) + "\">切换</button> ") +
                (p.read_only ? "<span class=\"text-muted\">只读</span>" :
                    "<button class=\"btn btn-secondary btn-sm\" data-action=\"edit-llm\" data-provider=\"" + escapeAttribute(providerName) + "\">" +
                    (p.key_locked ? "恢复密钥" : "编辑") + "</button> " +
                    "<button class=\"btn btn-danger btn-sm\" data-action=\"delete-llm\" data-provider=\"" + escapeAttribute(providerName) + "\">删除</button>") +
                "</td>" +
                "</tr>";
        }).join("");
    }

    async function showLLM(provider, edit = false) {
        if (!provider) return;
        const revision = ++providerFormRevision;
        try {
            const data = await apiCall("GET", "/api/v1/llm/providers/" + encodeURIComponent(provider));
            if (revision !== providerFormRevision) return;
            const details = { provider, base_url: providerEndpoint(data.base_url) };
            for (const key of ["api_format", "model"]) {
                if (typeof data[key] === "string") details[key] = data[key];
            }
            for (const key of ["remote", "read_only"]) {
                if (typeof data[key] === "boolean") details[key] = data[key];
            }
            if (data.key_locked) {
                details.key_locked = true;
                details.message = "当前用户无法读取密钥，请使用“恢复密钥”重新输入或清除。";
            } else if (typeof data.has_api_key === "boolean") details.credential_configured = data.has_api_key;
            for (const key of Object.keys(modelOptions)) {
                if (Number.isFinite(data[key])) details[key] = data[key];
            }
            if (!edit) return showJsonDetails("LLM 提供商详情", details);
            if (data.read_only) return showToast("该提供商使用只读配置。", "warning");
            fillProviderForm(details);
            byId("llm-form").classList.remove("hidden");
            byId(data.key_locked ? "llm-api-key" : "llm-provider-name").focus();
        } catch (err) {
            if (revision === providerFormRevision) showToast("加载提供商详情失败：" + err.message, "error");
        }
    }

    async function switchLLM(provider) {
        try {
            await apiCall("POST", "/api/v1/llm/switch", { provider: provider });
            showToast("已切换至 " + provider, "success");
            loadLLMProviders();
        } catch (err) {
            showToast("切换提供商失败: " + err.message, "error");
        }
    }

    async function deleteLLM(provider) {
        if (!await requestConfirmation("删除提供商 " + provider + "？", "删除提供商")) return;
        try {
            await apiCall("DELETE", "/api/v1/llm/providers/" + encodeURIComponent(provider));
            showToast("提供商已删除", "success");
            await loadLLMProviders();
        } catch (error) {
            showToast("删除提供商失败：" + error.message, "error");
        }
    }

    function setupLLMForm() {
        document.getElementById("btn-refresh-llm").addEventListener("click", loadLLMProviders);
        var form = document.getElementById("llm-form");
        form.addEventListener("input", () => {
            providerFormRevision++;
            providerDraft = true;
        });
        byId("llm-base-url").addEventListener("input", describeEndpoint);
        byId("llm-api-format").addEventListener("input", describeEndpoint);
        byId("llm-provider-name").addEventListener("input", describeEndpoint);
        byId("llm-api-format").addEventListener("input", clearProviderCredentials);
        byId("llm-local-presets").addEventListener("click", event => {
            const endpoint = event.target.dataset?.endpoint;
            if (!endpoint) return;
            clearProviderCredentials();
            byId("llm-api-format").value = "openai";
            byId("llm-base-url").value = endpoint;
            byId("llm-base-url").dispatchEvent(new Event("input", { bubbles: true }));
            byId("llm-model").focus();
        });
        byId("llm-provider-name").addEventListener("input", () => { byId("llm-key-locked").hidden = true; });
        for (const id of ["llm-provider-name", "llm-base-url"]) {
            byId(id).addEventListener("input", clearProviderCredentials);
        }
        document.getElementById("btn-add-llm").addEventListener("click", function () {
            fillProviderForm();
            form.classList.remove("hidden");
            byId("llm-provider-name").focus();
        });
        document.getElementById("btn-cancel-llm").addEventListener("click", function () {
            fillProviderForm();
            form.classList.add("hidden");
        });
        document.getElementById("btn-save-llm").addEventListener("click", async function () {
            if (this.disabled) return;
            var provider = document.getElementById("llm-provider-name").value.trim();
            if (!provider) {
                showToast("提供商名称为必填项", "warning");
                return;
            }
            var body = {
                provider: provider,
                api_format: document.getElementById("llm-api-format").value.trim() || undefined,
                base_url: document.getElementById("llm-base-url").value.trim() || undefined,
                model: document.getElementById("llm-model").value.trim() || undefined,
                api_key_env: native ? undefined : (byId("llm-api-key-env").value.trim() || undefined),
                api_key: document.getElementById("llm-api-key").value.trim() || undefined,
                set_current: native ? undefined : byId("llm-set-current").checked
            };
            if (body.base_url && !providerEndpoint(body.base_url)) {
                showToast("请检查 BaseURL，密钥请填写到单独的输入框。", "warning");
                return;
            }
            if (native && (!body.base_url || !body.model || !body.api_format)) {
                showToast("请填写接口格式、接口地址和模型。", "warning");
                return;
            }
            body.clear_api_key = byId("llm-clear-key").checked;
            if (body.clear_api_key && (body.api_key || body.api_key_env)) {
                showToast("不能同时填写新密钥和清除旧密钥。", "warning");
                return;
            }
            for (const [key, id] of Object.entries(native ? {} : modelOptions)) {
                const raw = document.getElementById(id).value.trim();
                if (!raw) continue;
                const value = Number(raw);
                if (!Number.isFinite(value) || (key === "max_tokens" && !Number.isSafeInteger(value))) {
                    showToast("请检查参数 " + interfaceLabel(key) + " 的格式。", "warning");
                    document.getElementById(id).focus();
                    return;
                }
                body[key] = value;
            }
            const revision = ++providerFormRevision;
            this.disabled = true;
            try {
                await apiCall("POST", "/api/v1/llm/providers", body);
                showToast("LLM 提供商已保存", "success");
                if (revision === providerFormRevision) {
                    fillProviderForm();
                    form.classList.add("hidden");
                } else if (body.api_key && byId("llm-api-key").value.trim() === body.api_key) {
                    byId("llm-api-key").value = "";
                }
                loadLLMProviders();
            } catch (err) {
                showToast("保存 LLM 提供商失败: " + err.message, "error");
            } finally {
                this.disabled = false;
            }
        });
    }

    // ---- 权限 -------------------------------------------------------------

    async function loadPermissions() {
        const revision = ++permissionRevision;
        try {
            const data = await apiCall("GET", "/api/v1/permissions");
            if (revision !== permissionRevision) return;
            renderPermissions(data);
        } catch (err) {
            if (revision === permissionRevision) showToast("加载权限失败：" + err.message, "error");
        }
    }

    async function loadMultiAgent() {
        const revision = ++multiRevision;
        try {
            const data = await apiCall("GET", "/api/v1/multi-agent");
            if (revision !== multiRevision) return;
            if (!multiDraft) byId("multi-agent-enabled").value = String(Boolean(data.enabled));
            document.getElementById("multi-agent-info").textContent = data.enabled
                ? "已启用：任务自动经过完整四角色流程。"
                : "已关闭：任务使用轻量单流程。";
        } catch (err) {
            if (revision === multiRevision) showToast("加载多智能体设置失败：" + err.message, "error");
        }
    }

    function renderPermissions(data) {
        var modeSelect = document.getElementById("permission-mode-select");
        if (modeSelect && data.mode && !permissionDraft) modeSelect.value = data.mode;
        var modeInfo = document.getElementById("permission-mode-info");
        modeInfo.innerHTML =
            '<div><span class="text-muted">模式:</span> <strong>' + escapeHtml(interfaceLabel(data.mode) || "未知") + "</strong></div>" +
            '<div><span class="text-muted">状态:</span> ' + escapeHtml(interfaceLabel(data.status) || "无") + "</div>";

        var roots = data.authorized_external_roots || [];
        var rootsContainer = document.getElementById("permission-authorized-roots");
        rootsContainer.innerHTML = roots.length
            ? roots.map(function (root) {
                return '<div class="authorized-root"><code>' +
                    escapeHtml(root) +
                    '</code><button class="btn btn-danger btn-sm" ' +
                    'data-action="revoke-authorized-root" data-path="' +
                    escapeAttribute(root) + '">撤销</button></div>';
            }).join("")
            : '<p class="text-muted">尚未授权外部目录。</p>';
    }

    function setupPermissionForm() {
        document.getElementById("btn-set-multi-agent").addEventListener("click", async function () {
            if (this.disabled) return;
            var enabled = document.getElementById("multi-agent-enabled").value === "true";
            this.disabled = true;
            try {
                await apiCall("POST", "/api/v1/multi-agent", { enabled: enabled });
                showToast(enabled ? "完整四角色流程已启用" : "已切换为轻量单流程", "success");
                if (byId("multi-agent-enabled").value === String(enabled)) multiDraft = false;
                await Promise.all([loadMultiAgent(), loadSettings()]);
            } catch (err) {
                showToast("设置多智能体失败：" + err.message, "error");
            } finally {
                this.disabled = false;
            }
        });
        document.getElementById("btn-set-permission").addEventListener("click", async function () {
            if (this.disabled) return;
            var mode = document.getElementById("permission-mode-select").value;
            var confirmFull = document.getElementById("permission-confirm-full").checked;
            this.disabled = true;
            byId("permission-confirm-full").checked = false;
            try {
                await apiCall("POST", "/api/v1/permissions/mode", { mode: mode, confirm_full: confirmFull });
                showToast("权限模式已更新", "success");
                if (byId("permission-mode-select").value === mode) permissionDraft = false;
                await Promise.all([loadPermissions(), loadSettings()]);
            } catch (err) {
                showToast("设置权限模式失败: " + err.message, "error");
            } finally {
                this.disabled = false;
            }
        });
        document.getElementById("btn-authorize-path").addEventListener("click", async function () {
            var path = document.getElementById("permission-path").value.trim();
            if (!path) {
                showToast("路径为必填项", "warning");
                return;
            }
            try {
                await apiCall("POST", "/api/v1/permissions/authorize", { path: path });
                showToast("路径已授权", "success");
                document.getElementById("permission-path").value = "";
                loadPermissions();
            } catch (err) {
                showToast("授权路径失败: " + err.message, "error");
            }
        });
        document.getElementById("btn-revoke-path").addEventListener("click", async function () {
            var path = document.getElementById("permission-path").value.trim();
            if (!path) {
                showToast("路径为必填项", "warning");
                return;
            }
            try {
                await apiCall("POST", "/api/v1/permissions/revoke", { path: path });
                showToast("路径授权已撤销", "success");
                document.getElementById("permission-path").value = "";
                loadPermissions();
            } catch (err) {
                showToast("撤销路径授权失败: " + err.message, "error");
            }
        });
        document.getElementById("btn-check-path").addEventListener("click", async function () {
            var path = document.getElementById("permission-path").value.trim();
            if (!path) {
                showToast("路径为必填项", "warning");
                return;
            }
            try {
                var decision = await apiCall("POST", "/api/v1/permissions/check", {
                    path: path,
                    operation: "read"
                });
                document.getElementById("permission-check-result").textContent =
                    (decision.status === "allowed" ? "允许读取" : "不允许读取") +
                    (decision.reason ? "：" + decision.reason : "");
            } catch (err) {
                showToast("检查权限失败：" + err.message, "error");
            }
        });
        document.getElementById("btn-refresh-permissions").addEventListener("click", () => {
            permissionDraft = multiDraft = false;
            byId("permission-confirm-full").checked = false;
            loadPermissions();
            loadMultiAgent();
        });
    }

    // ---- 日志查看器 -------------------------------------------------------

    async function loadLogContent(name) {
        const revision = ++logDetailRevision;
        const pane = document.getElementById("log-content");
        pane.textContent = name ? "正在加载日志…" : "";
        if (!name) return;
        try {
            const data = await apiCall("GET", "/api/v1/logs/" + encodeURIComponent(name));
            if (revision !== logDetailRevision) return;
            pane.textContent = typeof data === "string" ? data : (data.content || "");
        } catch (err) {
            if (revision === logDetailRevision) pane.textContent = "[ERROR]LOG_READ_FAILED: " + err.message;
        }
    }

    async function loadLogs(written) {
        const revision = ++logListRevision;
        const selection = logDetailRevision;
        try {
            const data = await apiCall("GET", "/api/v1/logs?names_only=true");
            if (revision !== logListRevision) return;
            var logs = Array.isArray(data) ? data : [];
            var sel = document.getElementById("log-select");
            const current = sel.value;
            sel.innerHTML = '<option value="">选择日志</option>';
            logs.forEach(function (l) {
                var opt = document.createElement("option");
                opt.value = l.file || l.name || l.id || l;
                opt.textContent = l.file || l.name || l.id || l;
                sel.appendChild(opt);
            });
            const showWritten = written && written.file && selection === logDetailRevision;
            sel.value = showWritten ? written.file : current;
            if (!sel.value) sel.value = "";
            if (showWritten && sel.value && typeof written.content === "string") {
                logDetailRevision++;
                document.getElementById("log-content").textContent = written.content;
            } else if (selection === logDetailRevision || sel.value !== current) {
                await loadLogContent(sel.value);
            }
        } catch (err) {
            if (revision !== logListRevision) return;
            showToast("加载日志失败: " + err.message, "error");
        }
    }

    function setupLogForm() {
        document.getElementById("log-select").addEventListener("change", function () {
            loadLogContent(this.value);
        });
        document.getElementById("btn-refresh-logs").addEventListener("click", () => loadLogs());
        document.getElementById("btn-write-log").addEventListener("click", function () {
            document.getElementById("log-write-form").classList.toggle("hidden");
        });
        document.getElementById("btn-cancel-log").addEventListener("click", function () {
            document.getElementById("log-write-form").classList.add("hidden");
        });
        document.getElementById("btn-save-log").addEventListener("click", async function () {
            var message = document.getElementById("log-message").value.trim();
            if (!message) {
                showToast("消息为必填项", "warning");
                return;
            }
            const selection = logDetailRevision;
            this.disabled = true;
            try {
                const written = await apiCall("POST", "/api/v1/logs", { message: message });
                showToast("日志条目已写入", "success");
                const input = document.getElementById("log-message");
                if (input.value.trim() === message) {
                    document.getElementById("log-write-form").classList.add("hidden");
                    input.value = "";
                }
                await loadLogs(selection === logDetailRevision ? written : null);
            } catch (err) {
                showToast("写入日志失败: " + err.message, "error");
            } finally {
                this.disabled = false;
            }
        });
    }

    // ---- 自进化 -----------------------------------------------------------

    function artifactUrl(path = "") {
        return "/api/v1/self-evolution" + path +
            (native ? "?workspace_id=" + encodeURIComponent(currentWorkspaceId) : "");
    }

    function artifactPreview(item) {
        const files = item.result?.artifacts;
        if (!Array.isArray(files) || !files.length || files.some(f => typeof f.content !== "string")) return "";
        return files.map(f => f.content).join("\n\n");
    }

    async function loadSelfEvolution() {
        const revision = ++artifactRevision;
        if (native && !currentWorkspaceId) {
            renderSelfEvolution([]);
            return;
        }
        try {
            const data = await apiCall("GET", artifactUrl());
            if (revision !== artifactRevision) return;
            renderSelfEvolution(Array.isArray(data) ? data : []);
        } catch (err) {
            showToast((native ? "加载模板失败：" : "加载自进化数据失败：") + err.message, "error");
        }
    }

    function renderSelfEvolution(data) {
        var tbody = document.getElementById("self-evolution-tbody");
        if (!tbody) return;

        if (!data || data.length === 0) {
            const label = native ? (currentWorkspaceId ? "暂无模板" : "选择工作区以查看模板") : "暂无自进化制品";
            tbody.innerHTML = '<tr><td colspan="5" class="empty-state">' + label + '</td></tr>';
            return;
        }

        const types = new Map(Array.from(document.querySelectorAll("#se-artifact-type option"),
            option => [option.value, option.textContent]));
        tbody.innerHTML = data.map(function (item, index) {
            const status = native && item.status === "pending" ? "待复核" :
                (native && item.status === "success" ? "已复核" : localizeStatus(item.status || "pending"));
            return "<tr>" +
                "<td>" + (native ? "#" + (index + 1) : escapeHtml(item.id || "-")) + "</td>" +
                "<td>" + escapeHtml(types.get(item.type) || interfaceLabel(item.type) || "-") + "</td>" +
                "<td>" + escapeHtml(item.instruction || "-") + "</td>" +
                "<td><span class=\"status-badge " + (item.status === "success" ? "success" : item.status === "error" ? "error" : "info") + "\">" + escapeHtml(status) + "</span></td>" +
                "<td>" +
                (item.status === "pending" || item.status === "failed"
                    ? "<button class=\"btn btn-sm btn-primary\" data-action=\"confirm-artifact\" data-id=\"" + escapeAttribute(item.id) + "\">" + (native ? "复核" : "确认生成") + "</button> "
                    : "") +
                "<button class=\"btn btn-sm btn-secondary\" data-action=\"view-artifact\" data-id=\"" + escapeAttribute(item.id) + "\">查看</button> " +
                "<button class=\"btn btn-sm btn-danger\" data-action=\"delete-artifact\" data-id=\"" + escapeAttribute(item.id) + "\">删除</button>" +
                "</td>" +
                "</tr>";
        }).join("");
    }

    async function generateArtifact() {
        if (native && !currentWorkspaceId) return showToast("请先选择工作区。", "warning");
        const view = currentView;
        var instruction = document.getElementById("se-instruction").value;
        var artifactType = document.getElementById("se-artifact-type").value;

        if (!instruction.trim()) {
            showToast(native ? "请填写工作说明。" : "请填写生成指令。", "error");
            return;
        }

        try {
            var data = await apiCall("POST", "/api/v1/self-evolution/generate", {
                instruction: instruction,
                type: artifactType,
                workspace_id: currentWorkspaceId
            });
            if (view !== currentView) return;
            showToast(data.status === "success" ? (native ? "模板已复核" : "制品已生成") : "已加入待复核列表", "success");
            loadSelfEvolution();
            if (byId("se-instruction").value !== instruction) return;
            document.getElementById("self-evolution-form").classList.add("hidden");
            document.getElementById("se-instruction").value = "";
        } catch (err) {
            showToast((native ? "创建模板失败：" : "生成制品失败：") + err.message, "error");
        }
    }

    async function viewArtifact(id) {
        const view = currentView;
        try {
            var data = await apiCall("GET", artifactUrl("/" + encodeURIComponent(id)));
            if (view !== currentView) return;
            if (native) {
                const content = artifactPreview(data);
                if (!content) return showToast("没有可读的候选内容。", "warning");
                const confirmed = data.status === "success";
                const accepted = await openAppDialog({
                    title: confirmed ? "已复核的模板" : "候选预览", message: content,
                    preformatted: true, showCancel: confirmed, acceptLabel: confirmed ? "下载文本" : "关闭"
                });
                if (view === currentView && accepted && confirmed) {
                    downloadLocal(content, "text/plain;charset=utf-8", "reviewed-template.txt");
                }
                return;
            }
            showJsonDetails("自进化制品", data);
        } catch (err) {
            showToast((native ? "查看模板失败：" : "查看制品失败：") + err.message, "error");
        }
    }

    async function deleteArtifact(id) {
        const view = currentView;
        if (!await requestConfirmation(native ? "从当前工作区删除这条记录及保存的模板？" :
            "删除这条候选记录？已生成的文件会保留。", "删除候选记录") || view !== currentView) return;
        try {
            var data = await apiCall("DELETE", artifactUrl("/" + encodeURIComponent(id)), native ? {confirm:id} : undefined);
            if (view !== currentView) return;
            if (data.success) {
                showToast("已删除候选记录", "success");
                loadSelfEvolution();
            } else {
                showToast(data.error || (native ? "删除模板失败" : "删除制品失败"), "error");
            }
        } catch (err) {
            showToast((native ? "删除模板失败：" : "删除制品失败：") + err.message, "error");
        }
    }

    async function confirmArtifact(id) {
        const view = currentView;
        try {
            if (native) {
                const item = await apiCall("GET", artifactUrl("/" + encodeURIComponent(id)));
                const content = artifactPreview(item);
                if (view !== currentView || typeof content !== "string" || !content) return;
                if (!await openAppDialog({ title: "复核候选内容", message: content, preformatted: true,
                    focusCancel: true, acceptLabel: "确认保存" })) return;
            } else if (!await requestConfirmation("确认后将按沙箱权限生成该经验制品，是否继续？", "确认自进化候选")) return;
            if (view !== currentView) return;
            var data = await apiCall(
                "POST",
                artifactUrl("/" + encodeURIComponent(id) + "/confirm")
            );
            if (view !== currentView) return;
            showToast(
                data.status === "success" ? (native ? "已复核，可查看并下载模板" : "自进化制品已生成") : "操作未完成，请查看详情",
                data.status === "success" ? "success" : "warning"
            );
            loadSelfEvolution();
        } catch (error) {
            showToast((native ? "复核失败：" : "确认生成失败：") + error.message, "error");
        }
    }

    function setupSelfEvolutionForm() {
        var refreshBtn = document.getElementById("btn-refresh-self-evolution");
        if (refreshBtn) refreshBtn.addEventListener("click", loadSelfEvolution);

        var generateBtn = document.getElementById("btn-generate-artifacts");
        if (generateBtn) generateBtn.addEventListener("click", function () {
            document.getElementById("self-evolution-form").classList.toggle("hidden");
        });

        var saveBtn = document.getElementById("btn-save-artifact");
        if (saveBtn) saveBtn.addEventListener("click", generateArtifact);

        var cancelBtn = document.getElementById("btn-cancel-artifact");
        if (cancelBtn) cancelBtn.addEventListener("click", function () {
            document.getElementById("self-evolution-form").classList.add("hidden");
        });
    }

    // ---- 诊断 -------------------------------------------------------------

    async function loadDiagnostics() {
        try {
            const results = await Promise.all([
                apiCall("GET", "/api/v1/diagnose/config"),
                apiCall("GET", "/api/v1/diagnose/llm"),
                apiCall("GET", "/api/v1/diagnose/install")
            ]);
            var data = {
                config: results[0],
                llm: results[1],
                install: results[2]
            };
            latestDiagnostics = data;
            renderDiagnostics(data);
            return true;
        } catch (error) {
            showToast("加载诊断失败：" + error.message, "error");
            return false;
        }
    }

    function renderDiagnostics(data) {
        var configInfo = document.getElementById('diagnose-config-info');
        var llmInfo = document.getElementById('diagnose-llm-info');
        var installInfo = document.getElementById('diagnose-install-info');

        var config = data.config || {};
        var llm = data.llm || {};
        var install = data.install || {};
        if (configInfo) {
            configInfo.innerHTML =
                diagnosticStatus(config.ok, config.status === "missing" ? "未找到配置" : "配置可用") +
                (native ? '<p>可读取本地配置。</p>' : '<p>配置检查已结束。</p>') +
                (config.load_error
                    ? '<p class="text-error">无法读取配置，请检查文件格式和权限。</p>'
                    : '') +
                diagnosticCheckedAt(config.checked_at);
        }

        if (llmInfo) {
            var missing = Array.isArray(llm.missing) ? llm.missing : [];
            llmInfo.innerHTML =
                diagnosticStatus(Boolean(llm.ok), llm.ok ? "模型配置完整" : "模型配置不完整") +
                '<p><strong>当前提供商：</strong>' + escapeHtml(llm.provider || "未选择") + '</p>' +
                (missing.length
                    ? '<p><strong>缺少：</strong>' + escapeHtml(missing.map(interfaceLabel).join("、")) + '</p>'
                    : '') +
                diagnosticCheckedAt(llm.checked_at);
        }

        if (installInfo) {
            var checks = install.checks || {};
            var checkRows = Object.keys(checks).map(function (key) {
                var check = checks[key] || {};
                return '<p><span class="diagnostic-mark ' +
                    (check.ok ? 'success' : 'error') + '">' +
                    (check.ok ? '✓' : '✗') + '</span> <strong>' +
                    escapeHtml(interfaceLabel(check.label || key)) + '：</strong>' +
                    escapeHtml(check.detail || '-') + '</p>';
            }).join("");
            installInfo.innerHTML =
                diagnosticStatus(Boolean(install.ok), install.ok ? "安装环境可用" : "安装环境不完整") +
                '<p><strong>运行模式：</strong>' + escapeHtml(interfaceLabel(install.mode) || "未知") + '</p>' +
                checkRows +
                diagnosticCheckedAt(install.checked_at);
        }
    }

    function diagnosticStatus(ok, label) {
        return '<p><span class="status-badge ' + (ok ? 'success' : 'error') + '">' +
            (ok ? '正常' : '需处理') + '</span> ' + escapeHtml(label) + '</p>';
    }

    function diagnosticCheckedAt(value) {
        var checked = value ? new Date(value) : null;
        var display = checked && !Number.isNaN(checked.getTime())
            ? checked.toLocaleString() + "." + String(checked.getMilliseconds()).padStart(3, "0")
            : "尚未运行";
        return '<p class="diagnostic-checked-at">本次检查：' +
            escapeHtml(display) + '</p>';
    }

    function formatDiagnosticSummary(data) {
        var runtime = data.required_runtime || {};
        return [
            "总体状态：" + (data.ok ? "正常" : "需要处理"),
            "配置：" + ((data.config || {}).exists ? "已初始化" : "未初始化"),
            "LLM：" + ((data.llm || {}).ok ? "可用" : "未就绪"),
            "Harness：" +
                ((runtime.harness || {}).healthy ? "正常（强制启用）" : "异常"),
            "RAG：" + ((runtime.rag || {}).healthy ? "正常（强制启用）" : "异常")
        ].join("\n");
    }

    async function runConfigDiagnostics() {
        return runOneDiagnostic(
            "btn-diagnose-config",
            "检查配置",
            async function () {
                latestDiagnostics.config = await apiCall("GET", "/api/v1/diagnose/config");
                renderDiagnostics(latestDiagnostics);
                showToast("配置诊断已刷新", "success");
            }
        );
    }

    async function runLLMDiagnostics() {
        return runOneDiagnostic(
            "btn-diagnose-llm",
            "检查模型",
            async function () {
                latestDiagnostics.llm = await apiCall("GET", "/api/v1/diagnose/llm");
                renderDiagnostics(latestDiagnostics);
                showToast("模型诊断已刷新", "success");
            }
        );
    }

    async function runInstallDiagnostics() {
        return runOneDiagnostic(
            "btn-diagnose-install",
            "检查安装",
            async function () {
                latestDiagnostics.install = await apiCall("GET", "/api/v1/diagnose/install");
                renderDiagnostics(latestDiagnostics);
                showToast("安装诊断已刷新", "success");
            }
        );
    }

    async function runAllDiagnostics() {
        var ok = await runOneDiagnostic(
            "btn-run-all-diagnostics",
            "运行全部",
            loadDiagnostics
        );
        if (ok) showToast("全部诊断已刷新", "success");
    }

    async function runOneDiagnostic(buttonId, idleLabel, action) {
        var button = document.getElementById(buttonId);
        if (button) {
            button.disabled = true;
            button.textContent = "运行中…";
        }
        try {
            var result = await action();
            return result !== false;
        } catch (error) {
            showToast("诊断运行失败：" + error.message, "error");
            return false;
        } finally {
            if (button) {
                button.disabled = false;
                button.textContent = idleLabel;
            }
        }
    }

    function setupDiagnoseForm() {
        var refreshBtn = document.getElementById('btn-refresh-diagnose');
        var runAllBtn = document.getElementById('btn-run-all-diagnostics');
        var configBtn = document.getElementById('btn-diagnose-config');
        var llmBtn = document.getElementById('btn-diagnose-llm');
        var installBtn = document.getElementById('btn-diagnose-install');
        if (refreshBtn) refreshBtn.addEventListener('click', function () {
            runOneDiagnostic("btn-refresh-diagnose", "刷新", loadDiagnostics);
        });
        if (runAllBtn) runAllBtn.addEventListener('click', runAllDiagnostics);
        if (configBtn) configBtn.addEventListener('click', runConfigDiagnostics);
        if (llmBtn) llmBtn.addEventListener('click', runLLMDiagnostics);
        if (installBtn) installBtn.addEventListener('click', runInstallDiagnostics);
    }

    // ---- WebSocket -------------------------------------------------------

    const contextErrors = {
        remote_consent_required: "请核实服务地址并授权本次远程调用。",
        invalid_base_url: "请检查 BaseURL 的协议、主机、端口和路径。",
        context_expired: "上下文已过期或模型已切换，请导出记录或开启新对话。",
        context_full: "历史预算已满，请压缩上下文或调高预算。",
        context_empty: "没有可压缩的问答。",
        invalid_context: "上下文参数无效，请刷新页面。",
        model_changed: "模型配置已改变，请核对后重新发送。"
    };

    function showTurn(view, answer, result, sources) {
        const body = answer.querySelector(".message-body");
        const turn = {
            message: chatRequest.message, answer: body.textContent, ...chatRequest.origin,
            usage: chatKit.usage(result), replay: chatRequest.replay, marks: [],
            references: Array.isArray(sources) ? sources.map(chatKit.reference).filter(Boolean) : []
        };
        const mark = chatKit.record(view, view.turns, turn, result);
        chatKit.render(body, turn.answer);
        if (!chatRequest.previewPainted) chatKit.reveal(body);
        chatKit.tools(answer, turn, {
            panel: chatPanel,
            edit: async () => {
                if (currentView !== view || chatProcessing) return;
                if (chatInput.value.trim() && chatInput.value !== turn.message &&
                    !await requestConfirmation("用这条问题替换当前草稿？", "编辑问题")) return;
                if (currentView !== view || chatProcessing || !view.turns.includes(turn)) return;
                chatInput.value = turn.message;
                chatInput.focus();
            },
            retry: () => {
                if (currentView === view && view.turns.includes(turn)) sendMessage(turn.message, turn);
            }
        });
        if (mark) {
            view.log.appendChild(chatKit.marker(mark));
        }
    }

    function finishChat(result, fallback) {
        if (streamFrame !== null) {
            cancelAnimationFrame(streamFrame);
            flushStream();
        }
        const follow = messagesEl.scrollHeight - messagesEl.scrollTop - messagesEl.clientHeight < 65;
        const text = result?.display || result?.output;
        const completed = result?.status === "success" && !result.error &&
            typeof text === "string" && text.trim();
        if (completed) {
            chatRequest.process?.finish();
            let answer = assistantStreamMessage;
            if (assistantStreamMessage) {
                if (result.agent) assistantStreamMessage.querySelector(".role").textContent = "Agent · " + interfaceLabel(result.agent);
                assistantStreamMessage.querySelector(".message-body").textContent = text;
                assistantStreamMessage.classList.remove("streaming");
            } else {
                answer = addMessage("assistant", text, "", result.agent ? "Agent · " + interfaceLabel(result.agent) : undefined);
            }
            const sources = result.sources || result.metadata?.sources;
            if (Array.isArray(sources) && sources.some(source =>
                source && typeof source === "object" && Object.keys(source).length)) {
                const transcript = answer.querySelector(".message-body");
                // Replace only the service's appended list, including legacy
                // headings. Preserve the answer, review status and numbering.
                const original = typeof result.output === "string" ? result.output.trim() : "";
                if (original && typeof result.display === "string" && result.display.startsWith(original + "\n\n")) {
                    const tail = result.display.slice(original.length + 2).split("\n\n");
                    transcript.textContent = [original, ...tail.filter(part =>
                        !/^检索来源(?:（[^）\n]*）)?\n\[\d+\] /.test(part))].join("\n\n");
                }
                const entries = sourceList(sources, Array.isArray(result.citations) ? result.citations : [],
                    chatRequest.workspaceId, chatView);
                const references = document.createElement("details");
                references.className = "chat-references";
                const title = document.createElement("summary");
                title.textContent = "检索来源";
                references.append(title, entries);
                references.open = document.documentElement.hasAttribute?.("data-expanded") || false;
                answer.appendChild(references);
            }
            try {
                showTurn(chatView, answer, result, sources);
                if (!chatRequest.replay) {
                    chatView.drafts["chat-input"] = "";
                    if (currentView === chatView) chatInput.value = "";
                }
                if (follow && currentView === chatView) messagesEl.scrollTop = messagesEl.scrollHeight;
            } catch (error) {
                addMessage("system", error.publicReason || "回答已收到，无法更新上下文。", "error");
            }
        } else {
            assistantStreamMessage?.remove();
            const known = { ...contextErrors, llm_configuration_error: "请先配置模型。", incomplete_response: "回答中断或长度超限，请重试。",
                permission_denied: "操作未获授权。", harness_unavailable: "运行检查不可用，请先诊断。",
                no_evidence: "没有找到匹配证据，请调整提问或检查论文索引。", llm_error: "模型请求失败，请检查服务和密钥。" };
            const code = result?.error?.code || result?.code;
            addMessage("system", fallback || (Object.hasOwn(known, code) && known[code]) || "对话未完成，请检查连接和设置。", "error");
        }
        releaseChat();
    }

    function releaseChat() {
        assistantStreamMessage = null;
        chatSocket = null;
        chatView = null;
        chatRequest = null;
        setChatProcessing(false);
    }

    function connect() {
        if (native) return;
        if (ws && (ws.readyState === WebSocket.OPEN || ws.readyState === WebSocket.CONNECTING)) {
            return;
        }

        var proto = location.protocol === "https:" ? "wss:" : "ws:";
        var url = proto + "//" + location.host + "/ws/chat";
        socketReady = false;
        const socket = ws = new WebSocket(url);

        ws.onopen = function () {
            if (ws !== socket) return;
            if (webAuthToken) {
                ws.send(JSON.stringify({ type: "auth", token: webAuthToken }));
            } else {
                socketReady = true;
                setConnected(true);
            }
            if (reconnectTimer) {
                clearTimeout(reconnectTimer);
                reconnectTimer = null;
            }
        };

        function disconnected() {
            if (chatSocket === socket) finishChat(null, "连接已中断，输入已保留。");
            if (ws !== socket) return;
            socketReady = false;
            setConnected(false);
        }
        ws.onclose = function () {
            disconnected();
            if (ws === socket) scheduleReconnect();
        };

        ws.onerror = disconnected;

        ws.onmessage = function (event) {
            if (ws !== socket) return;
            let data;
            try {
                data = JSON.parse(event.data);
            } catch (_) {
                if (chatSocket === socket) finishChat(null, "无法解析对话结果。");
                return;
            }
            if (data?.type === "auth_ok") {
                socketReady = true;
                setConnected(true);
                return;
            }
            if (chatSocket !== socket) {
                if (data?.type === "error") showToast("对话连接失败，请检查访问令牌。", "error");
                return;
            }
            switch (data?.type) {
                case "progress":
                    if (!data.data) break;
                    if (data.data.kind === "status" && typeof data.data.message === "string") {
                        const phase = Object.hasOwn(chatKit.stages, data.data.stage) ? chatKit.stages[data.data.stage] :
                            data.data.message.includes("接收回复") ? "正在接收…" :
                            data.data.message.includes("发送请求") ? "正在生成…" : "正在处理…";
                        showChatPhase(phase);
                    } else if (data.data.kind === "assistant_delta") {
                        appendStreamingMessage(data.data.content || data.data.message || "", data.data.agent);
                    }
                    break;

                case "result":
                    finishChat(data.data);
                    break;
                case "error":
                    finishChat(data);
                    break;
                default:
                    finishChat(null, "对话服务暂时不可用，请检查配置后重试。");
            }
        };
    }

    function scheduleReconnect() {
        if (reconnectTimer) return;
        reconnectTimer = setTimeout(function () {
            reconnectTimer = null;
            connect();
        }, RECONNECT_DELAY);
    }

    // ---- 发送消息 ---------------------------------------------------------

    function sourceList(sources, cited, workspaceId, owner) {
        const list = document.createElement("div");
        list.className = "source-list";
        sources.forEach((source, index) => {
            if (!source || typeof source !== "object" || !Object.keys(source).length) return;
            const row = document.createElement("details");
            const heading = document.createElement("summary");
            const label = source.title || source.id || source.paper_id || source.source_id || "文献";
            const page = source.page;
            heading.textContent = "[" + (index + 1) + "] " + label +
                (page ? " · 第 " + page + " 页" : "") + (cited.includes(index + 1) ? " · 已引用" : "");
            row.appendChild(heading);
            const fragment = document.createElement("p");
            fragment.textContent = [source.doi && "DOI " + source.doi, source.pmid && "PMID " + source.pmid,
                source.text || source.snippet || source.chunk_id].filter(Boolean).join("\n") || "未提供原文片段。";
            row.appendChild(fragment);
            if (native && source.paper_id && Number.isSafeInteger(page) && page >= 1) {
                const button = document.createElement("button");
                button.className = "btn btn-secondary btn-sm";
                button.textContent = "查看来源页";
                button.addEventListener("click", async () => {
                    if (!workspaceId || currentView !== owner || workspaceId !== currentWorkspaceId) return;
                    const nav = navigationRevision;
                    button.disabled = true;
                    try {
                        const data = await apiCall("GET", "/api/v1/workspaces/" + encodeURIComponent(workspaceId) +
                            "/papers/" + encodeURIComponent(source.paper_id) + "/pages/" + page);
                        if (nav !== navigationRevision || currentView !== owner || !row.isConnected) return;
                        await openAppDialog({ title: label + " · 第 " + page + " 页", message: data.text || "该页无可读文字。",
                            showCancel: false, preformatted: true, acceptLabel: "关闭" });
                    } catch (error) {
                        if (nav === navigationRevision && currentView === owner) showToast("读取失败，请确认论文仍在当前工作区。", "error");
                    } finally {
                        button.disabled = false;
                    }
                });
                row.appendChild(button);
            }
            if (paperReader && source.paper_id && Number.isSafeInteger(page) && page >= 1) {
                const open = document.createElement("button");
                open.className = "btn btn-secondary btn-sm";
                open.textContent = "在阅读器中打开";
                open.addEventListener("click", () => {
                    if (currentView === owner && workspaceId === currentWorkspaceId) {
                        paperReader.open(workspaceId, source.paper_id, page, source.text || source.snippet);
                    }
                });
                row.appendChild(open);
            }
            list.appendChild(row);
        });
        return list;
    }

    async function searchEvidence(event) {
        event.preventDefault();
        const id = currentWorkspaceId;
        const query = byId("evidence-query").value.trim();
        const container = byId("evidence-results");
        if (!id || !query) {
            showToast("请选择工作区并填写检索词。", "warning");
            return;
        }
        const revision = ++evidenceRevision;
        container.textContent = "正在检索…";
        try {
            const records = await apiCall("GET", "/api/v1/workspaces/" + encodeURIComponent(id) +
                "/search?q=" + encodeURIComponent(query));
            if (revision !== evidenceRevision) return;
            if (!Array.isArray(records)) throw new Error();
            container.textContent = records.length ? "找到 " + records.length + " 条文献片段" : "未找到匹配的正文。";
            if (records.length) container.appendChild(sourceList(records, [], id, currentView));
        } catch (_) {
            if (revision === evidenceRevision) container.textContent = "检索失败，请刷新工作区后重试。";
        }
    }

    function clearEvidence() {
        evidenceRevision++;
        byId("evidence-results").textContent = "";
    }

    function endReceiving() {
        if (!chatProcessing || !chatRequest) return;
        const socket = chatSocket;
        chatRequest.controller?.abort();
        if (chatRequest.action) releaseChat();
        else finishChat(null, "已停止接收，问题已保留。服务端可能仍在处理本次请求。");
        if (socket) {
            ws = null;
            socketReady = false;
            socket.close();
            connect();
        }
    }

    async function authorizeQuestion(id, signal, owner, reading = false, summary = false) {
        const view = currentView;
        const valid = () => !signal.aborted && currentView === view && id === currentWorkspaceId;
        const model = native ? (await apiCall("GET", "/api/v1/status", null, signal)).model :
            await apiCall("GET", "/api/v1/llm/current", null, signal);
        if (!valid()) return null;
        function unavailable(code, message) {
            throw Object.assign(new Error(message), { code, publicReason: message });
        }
        if (model?.key_locked) unavailable("credential_unavailable", "密钥不可用，请在“设置 → 模型服务”中选择“恢复密钥”重新输入或清除。");
        if (!model || (native && !model.configured)) unavailable("missing_provider", "请在设置中配置模型，再发送问题。");
        if (model.revision == null || typeof model.remote !== "boolean") {
            unavailable("model_changed", "无法核实模型配置，请刷新后重试。");
        }
        const subject = summary ? "较早的问答及已有摘要，生成新的对话摘要" :
            "问题、对话上下文及" + (reading ? "本文相关片段和选文" :
                id ? "工作区「" + id + "」中的相关文献片段" : "相关检索结果");
        const extra = summary ? "本次摘要可能产生费用。" : chatKit.session(owner).auto ?
            "达到历史预算的 80% 时，将额外调用该模型生成摘要，可能产生费用。" : "";
        if (model.remote && !await openAppDialog({
            title: summary ? "压缩对话上下文" : "本次使用远程模型",
            message: "向 " + model.provider + " 的 " + model.model + "（" + model.base_url + "）发送" + subject + "？" + extra,
            focusCancel: true, acceptLabel: "同意并发送"
        })) return null;
        return valid() ? { allow_remote: model.remote, expected_revision: model.revision } : null;
    }

    async function manageChat(action) {
        if (chatProcessing) return;
        const view = currentView, id = currentWorkspaceId;
        const info = chatKit.session(view).info;
        const clearing = action === "clear";
        if (!clearing && !info?.retained) return showToast(contextErrors.context_empty, "info");
        if (clearing && !view.log.children.length && !info) return chatInput.focus();
        if (clearing && !await requestConfirmation("清除当前窗口的问答与上下文？已保存的对话历史和未发送的草稿会保留。", "新对话")) return;
        if (chatProcessing || currentView !== view || chatKit.session(view).info !== info) return;
        const request = chatRequest = { controller: new AbortController(), workspaceId: id, action,
            status: clearing ? "清除中…" : "核对模型…" };
        chatView = view;
        setChatProcessing(true);
        try {
            const signal = request.controller.signal;
            const grant = clearing ? {} : await authorizeQuestion(id, signal, view, false, true);
            if (!grant || request !== chatRequest || currentView !== view) return;
            if (!clearing) chatPanel.update(request.status = "正在压缩…");
            const result = await chatKit.action(apiCall, view, {
                workspace_id: id, agent_mode: chatAgentMode.value || undefined
            }, action, grant, signal);
            if (request !== chatRequest) return;
            if (clearing) {
                chatKit.reset(view);
                view.turns = [];
                view.log.replaceChildren();
                if (currentView === view) {
                    byId("welcome").hidden = false;
                    byId("resume-chat").checked = false;
                }
            } else {
                const mark = chatKit.checkpoint(view, view.turns, result);
                view.log.appendChild(chatKit.marker(mark));
                if (currentView === view) messagesEl.scrollTop = messagesEl.scrollHeight;
            }
        } catch (error) {
            if (request === chatRequest && view === currentView) {
                showToast(error.publicReason || "未能更新上下文，原对话已保留。", "error");
            }
        } finally {
            if (request === chatRequest) {
                releaseChat();
                if (currentView === view) chatInput.focus();
            }
        }
    }

    async function sendMessage(text, replay = null) {
        if (!text.trim() || chatProcessing) return;
        if (!replay && chatPanel.slash(text)) {
            chatInput.value = "";
            return;
        }
        const id = currentWorkspaceId, view = currentView;
        if (native && (!id || !projects.get(id)?.instance_id)) {
            showToast("请先选择工作区，再向文献库提问。", "warning");
            return;
        }
        const mode = chatAgentMode.value;
        const origin = chatKit.start(view, view.turns, replay);
        const request = chatRequest = { controller: new AbortController(), workspaceId: id,
            message: text, replay: Boolean(replay), origin };
        chatView = view;
        setChatProcessing(true);
        try {
            const grant = await authorizeQuestion(id, request.controller.signal, view);
            if (!grant || request !== chatRequest || currentView !== view) return;
            addMessage("user", text, "", replay ? "你 · 重新生成" : undefined);
            request.process = chatKit.processView();
            assistantStreamMessage = addMessage("assistant", "");
            const payload = { message: text, ...grant, conversation: chatKit.payload(view, origin.before) };
            if (id) payload.workspace_id = id;
            if (mode) payload.agent_mode = mode;
            if (native && !replay && byId("resume-chat").checked) {
                payload.resume = true;
                byId("resume-chat").checked = false;
            }
            if (!native && socketReady && ws?.readyState === WebSocket.OPEN) {
                chatSocket = ws;
                if (id) payload.workspace_instance = projects.get(id)?.instance_id;
                ws.send(JSON.stringify(payload));
                return;
            }
            const result = await chatKit.post(apiCall, "/api/v1/chat", payload, request.controller.signal, {
                workspace: id,
                delta(content) {
                    if (chatRequest === request) appendStreamingMessage(content);
                },
                update(status) {
                    if (chatRequest !== request) return;
                    showChatPhase(status);
                }
            });
            if (request === chatRequest) finishChat(result);
        } catch (error) {
            if (request === chatRequest) finishChat(null, error.publicReason || "请求未完成，请检查连接和模型设置。");
        } finally {
            if (request === chatRequest && !chatSocket) releaseChat();
        }
    }

    // ---- 事件监听 ---------------------------------------------------------

    chatForm.addEventListener("submit", function (e) {
        e.preventDefault();
        sendMessage(chatInput.value);
    });

    chatInput.addEventListener("keydown", function (e) {
        if (e.key === "Enter" && !e.shiftKey && !e.isComposing && e.keyCode !== 229) {
            e.preventDefault();
            chatForm.dispatchEvent(new Event("submit"));
        }
    });

    if (chatWsSelect) {
        chatWsSelect.addEventListener("change", function () {
            handleWorkspaceSelection(this.value);
        });
    }

    if (webAuthTokenInput) webAuthTokenInput.value = webAuthToken;
    if (webAuthSave) {
        webAuthSave.addEventListener("click", async function () {
            byId("connection").open = false;
            if (native) {
                fetchStatus();
                loadWorkspaceSelectors();
                return;
            }
            const warning = leavingNotice();
            if (warning && !await requestConfirmation(warning + "保存访问令牌并重新加载？", "重新连接")) return;
            if (chatProcessing) endReceiving();
            webAuthToken = webAuthTokenInput.value.trim();
            if (webAuthToken) {
                sessionStorage.setItem("supermedicine.webAuthToken", webAuthToken);
            } else {
                sessionStorage.removeItem("supermedicine.webAuthToken");
            }
            if (ws) ws.close();
            ws = null;
            socketReady = false;
            location.reload();
        });
    }

    // ---- 跳到当前页面 -----------------------------------------------------

    document.querySelector(".skip")?.addEventListener("click", event => {
        event.preventDefault();
        byId("main").focus();
    });

    // ---- 列表操作 ---------------------------------------------------------

    document.addEventListener("click", function (e) {
        var actionTarget = e.target.closest("[data-action]");
        if (!actionTarget) return;
        var action = actionTarget.dataset.action;
        if (action === "open-workspace") {
            handleWorkspaceSelection(actionTarget.dataset.id);
            go("papers");
        }
        if (action === "delete-workspace") deleteWorkspace(actionTarget.dataset.id);
        if (action === "read-paper" && actionTarget.dataset.workspace === currentWorkspaceId) {
            paperReader?.open(currentWorkspaceId, actionTarget.dataset.id);
        }
        if (action === "view-paper") viewPaper(actionTarget.dataset.workspace, actionTarget.dataset.id);
        if (action === "edit-paper") editPaper(actionTarget.dataset.workspace, actionTarget.dataset.id);
        if (action === "delete-paper") deletePaper(actionTarget.dataset.workspace, actionTarget.dataset.id);
        if (action === "enrich-paper") enrichPaper(actionTarget.dataset.workspace, actionTarget.dataset.id);
        if (action === "view-experience") viewExperience(actionTarget.dataset.workspace, actionTarget.dataset.id);
        if (action === "edit-experience") editExperience(actionTarget.dataset.workspace, actionTarget.dataset.id, actionTarget.dataset.scope);
        if (action === "delete-experience") deleteExperience(actionTarget.dataset.workspace, actionTarget.dataset.id, actionTarget.dataset.scope, actionTarget.dataset.revision);
        if (action === "view-tool") viewTool(actionTarget.dataset.workspace, actionTarget.dataset.language, actionTarget.dataset.id);
        if (action === "prepare-tool") prepareTool(actionTarget.dataset.workspace, actionTarget.dataset.language, actionTarget.dataset.id);
        if (action === "view-experiment") viewExperiment(actionTarget.dataset.id);
        if (action === "select-experiment") selectExperiment(actionTarget.dataset.id);
        if (action === "show-llm") showLLM(actionTarget.dataset.provider);
        if (action === "edit-llm") showLLM(actionTarget.dataset.provider, true);
        if (action === "switch-llm") switchLLM(actionTarget.dataset.provider);
        if (action === "delete-llm") deleteLLM(actionTarget.dataset.provider);
        if (action === "view-artifact") viewArtifact(actionTarget.dataset.id);
        if (action === "delete-artifact") deleteArtifact(actionTarget.dataset.id);
        if (action === "confirm-artifact") confirmArtifact(actionTarget.dataset.id);
        if (action === "import-online-paper") {
            importOnlinePaper(actionTarget);
        }
        if (action === "revoke-authorized-root") {
            document.getElementById("permission-path").value =
                actionTarget.dataset.path;
            document.getElementById("btn-revoke-path").click();
        }
    });

    // ---- 键盘快捷键 -------------------------------------------------------

    document.addEventListener("keydown", async function (e) {
        if (e.isComposing || e.defaultPrevented || document.querySelector("dialog[open]")) return;
        if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "f" && document.querySelector("#tab-chat.active")) {
            e.preventDefault();
            chatPanel.find();
            return;
        }
        if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
            e.preventDefault();
            openFinder();
            return;
        }
        if (e.key === "Escape") {
            if (byId("connection").open) byId("connection").open = false;
            else if (drawerMenu.classList.contains("open")) closeDrawer();
            else if (chatProcessing && document.querySelector("#tab-chat.active")) endReceiving();
            return;
        }

        // Ctrl+Q 仅关闭当前窗口；服务生命周期由启动它的进程管理。
        if (e.ctrlKey && e.key === "q") {
            e.preventDefault();
            const warning = leavingNotice();
            if (await requestConfirmation(warning + "确定要退出 SuperMedicine 吗？", "退出应用")) {
                if (native && typeof window.ipc?.postMessage === "function") {
                    window.ipc.postMessage("supermedicine:close");
                } else {
                    window.close();
                }
            }
        }

        // F11 切换全屏
        if (e.key === "F11") {
            e.preventDefault();
            if (document.fullscreenElement) {
                document.exitFullscreen();
            } else {
                document.documentElement.requestFullscreen();
            }
        }

        // Ctrl+1-9 切换页面
        if (e.ctrlKey && e.key >= "1" && e.key <= "9") {
            e.preventDefault();
            var tabIndex = parseInt(e.key, 10) - 1;
            var tabBtns = document.querySelectorAll(".tab-btn");
            if (tabIndex < tabBtns.length) {
                tabBtns[tabIndex].click();
            }
        }
    });

    function setupExtendedActions() {
        document.getElementById("btn-suggest-experience")?.addEventListener("click", async function () {
            const view = currentView;
            const workspaceId = document.getElementById("exp-ws-select").value;
            const summary = document.getElementById("exp-summary").value.trim();
            if (!workspaceId || !summary) {
                showToast("请先选择工作区并填写笔记摘要。", "warning");
                document.getElementById("experience-form").classList.remove("hidden");
                return;
            }
            try {
                const result = await apiCall(
                    "POST",
                    "/api/v1/workspaces/" + encodeURIComponent(workspaceId) + "/experiences/suggest",
                    {
                        title: document.getElementById("exp-title").value.trim() || null,
                        summary: summary,
                        tags: noteTags(byId("exp-tags").value)
                    }
                );
                if (view === currentView) showJsonDetails("笔记分类建议", result);
            } catch (error) {
                if (view === currentView) showToast("无法生成分类建议：" + error.message, "error");
            }
        });

        document.getElementById("btn-export-experiences")?.addEventListener("click", async function () {
            const view = currentView;
            const workspaceId = document.getElementById("exp-ws-select").value;
            if (!workspaceId) {
                showToast("请先选择工作区。", "warning");
                return;
            }
            try {
                const exported = await apiCall(
                    "POST",
                    "/api/v1/workspaces/" + encodeURIComponent(workspaceId) + "/experiences/export",
                    { format: "json", include_general: true }
                );
                if (view !== currentView) return;
                if (native) {
                    if (!Array.isArray(exported)) throw new Error("无法读取导出结果。");
                    const link = document.createElement("a");
                    link.href = URL.createObjectURL(new Blob([JSON.stringify(exported, null, 2)], { type: "application/json" }));
                    link.download = "research-notes.json";
                    link.click();
                    setTimeout(() => URL.revokeObjectURL(link.href), 10000);
                } else showToast("笔记已导出到受管数据目录。", "success");
            } catch (error) {
                if (view === currentView) showToast("导出失败：" + error.message, "error");
            }
        });

        document.getElementById("btn-init-tools")?.addEventListener("click", async function () {
            const workspaceId = document.getElementById("tool-ws-select").value;
            if (!workspaceId) {
                showToast("请先选择工作区。", "warning");
                return;
            }
            try {
                await apiCall(
                    "POST",
                    "/api/v1/workspaces/" + encodeURIComponent(workspaceId) + "/tools/initialize"
                );
                await loadTools();
                showToast("工具目录已初始化。", "success");
            } catch (error) {
                showToast("初始化失败：" + error.message, "error");
            }
        });

        document.getElementById("btn-experiment-context")?.addEventListener("click", async function () {
            const protocol = document.getElementById("exp-protocol").value.trim();
            const suffix = protocol ? "?protocol=" + encodeURIComponent(protocol) : "";
            try {
                const result = await apiCall("GET", "/api/v1/experiments/context" + suffix);
                showJsonDetails("实验上下文", {
                    status: result.selection_state === "selected" ? "已选择方案" : "未选择方案",
                    available_protocol_count: result.available_protocol_count
                });
            } catch (error) {
                showToast("读取实验上下文失败：" + error.message, "error");
            }
        });
    }

    // ---- 初始化 -----------------------------------------------------------

    const chatPanel = chatKit.panel({
        mount: byId("chat-context"), thread: messagesEl, input: chatInput, getOwner: () => native && !currentWorkspaceId ? null : currentView,
        busy: () => chatProcessing, turns: () => currentView.turns, download: downloadLocal,
        compact: () => manageChat("compact"), clear: () => manageChat("clear"),
        hint: message => showToast(message, "info")
    });
    chatPanel.update();
    byId("new-chat").addEventListener("click", () => manageChat("clear"));
    const paperReader = globalThis.createPaperReader?.({
        api: apiCall, download: downloadLocal,
        authorize: (ws, signal, state, summary) => authorizeQuestion(ws, signal, state, true, summary),
        confirm: requestConfirmation, settings: () => go("settings", "models"),
        toggleTheme: () => byId("theme-switch").click()
    });
    const studyRecords = globalThis.createStudyRecords?.({
        native, api: apiCall, notify: showToast, confirm: requestConfirmation,
        download: downloadLocal, selectWorkspace: handleWorkspaceSelection
    });
    initTabs();
    setupWorkspaceForm();
    setupPaperForm();
    setupExperienceForm();
    setupToolForm();
    if (!native) setupExperimentForm();
    setupDialogHistoryForm();
    setupSettingsForm();
    setupLLMForm();
    setupPermissionForm();
    setupLogForm();
    setupSelfEvolutionForm();
    setupDiagnoseForm();
    setupExtendedActions();
    installWorkbench();
    if (native) document.querySelectorAll('a[href="/statistics"]').forEach(link => {
        link.addEventListener("click", openStatistics);
    });
    byId("cancel-chat").addEventListener("click", endReceiving);
    byId("evidence-form").addEventListener("submit", searchEvidence);
    byId("evidence-query").addEventListener("input", clearEvidence);
    loadWorkspaceSelectors();
    fetchStatus();
    connect();
})();
