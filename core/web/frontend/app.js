/**
     * SuperMedicine 网页界面 — 客户端逻辑
     *
     * 管理 WebSocket 连接、页面导航、API 调用、数据渲染和实时更新。
 */

(function () {
    "use strict";

    // ---- DOM 引用 ---------------------------------------------------------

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
    let thinkingMessage = null;
    let assistantStreamMessage = null;
    const pendingText = new Map();
    let streamFrame = null;

    function installDocumentationShell() {
        document.documentElement.classList.add("docs-shell");

        const drawerHeader = document.querySelector(".drawer-header");
        if (drawerHeader) {
            const search = document.createElement("input");
            search.id = "navigation-search";
            search.type = "search";
            search.placeholder = "搜索功能（Ctrl+K）";
            search.setAttribute("aria-label", "搜索功能");
            drawerHeader.after(search);
            search.addEventListener("input", function () {
                const query = search.value.trim().toLowerCase();
                document.querySelectorAll(".drawer-nav .tab-btn").forEach(function (button) {
                    button.hidden = Boolean(query) &&
                        !button.textContent.toLowerCase().includes(query);
                });
            });
        }

    }

    // ---- 状态 -------------------------------------------------------------

    let ws = null;
    let reconnectTimer = null;
    const RECONNECT_DELAY = 3000;
    let currentWorkspaceId = null;
    let chatProcessing = false;
    let chatSocket = null;
    let socketReady = false;
    let searchRevision = 0;
    let paperRevision = 0;
    let experienceRevision = 0;
    let dialogRevision = 0;
    let toolRevision = 0;
    let scanRevision = 0;
    let logListRevision = 0;
    let logDetailRevision = 0;
    let latestDiagnostics = {};
    let webAuthToken = sessionStorage.getItem("supermedicine.webAuthToken") || "";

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

    function showToast(message, type) {
        type = type || "info";
        const container = document.getElementById("toast-container");
        const toast = document.createElement("div");
        toast.className = "toast " + type;
        toast.textContent = message;
        container.appendChild(toast);
        setTimeout(function () {
            toast.remove();
        }, 3000);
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
                const control = document.createElement(field.choices ? "select" : "input");
                control.name = field.name;
                if (field.choices) {
                    for (const [value, text] of field.choices) control.add(new Option(text, value));
                } else {
                    control.type = field.min == null ? "text" : "number";
                    control.placeholder = field.hint;
                    if (field.min != null) {
                        control.min = String(field.min);
                        control.max = String(field.max ?? 2147483647);
                        control.step = "1";
                    }
                }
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
                    finish(Object.fromEntries(new FormData(body)));
                });
                accept.addEventListener("click", function () { body.requestSubmit(); });
            } else {
                accept.addEventListener("click", function () {
                    finish(options.inputValue !== undefined ? body.value : true);
                });
            }
            dialog.addEventListener("cancel", function (event) {
                event.preventDefault();
                finish(false);
            });
            dialog.addEventListener("click", function (event) {
                if (event.target === dialog) finish(false);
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
                const text = String(value).replace(/[\u0000-\u001f\u007f]/g, " ").trim();
                return text ? [prefix + "：" + text.slice(0, 500)] : [];
            }
            return Object.keys(value).flatMap(function (key) {
                const isLimit = key === "max_tokens" && Number.isSafeInteger(value[key]) && value[key] > 0;
                if (blockedKey.test(key) && !isLimit) return [];
                const label = labels[key] || key.replace(/_/g, " ");
                return lines(value[key], prefix ? prefix + " / " + label : label, depth + 1);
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

        const body = document.createElement("div");
        body.className = "message-body";
        body.textContent = content;
        div.appendChild(body);

        messagesEl.appendChild(div);
        messagesEl.scrollTop = messagesEl.scrollHeight;
        return div;
    }

    function flushStream() {
        streamFrame = null;
        const follow = messagesEl.scrollHeight - messagesEl.scrollTop - messagesEl.clientHeight < 48;
        for (const [target, chunks] of pendingText) {
            const body = target.querySelector(".message-body");
            if (!body.firstChild) body.appendChild(document.createTextNode(""));
            body.firstChild.appendData(chunks.join(""));
        }
        pendingText.clear();
        if (follow) messagesEl.scrollTop = messagesEl.scrollHeight;
    }

    function appendStreamingMessage(kind, content, agent) {
        if (!content) return;
        var label = agent ? "Agent · " + agent : "SuperMedicine";
        var target;
        if (kind === "thinking_content") {
            if (!thinkingMessage) {
                thinkingMessage = addMessage(
                    "progress", "", "thinking", "思考过程 · " + (agent || "Agent")
                );
            }
            target = thinkingMessage;
        } else {
            if (!assistantStreamMessage) {
                assistantStreamMessage = addMessage(
                    "assistant", "", "streaming", label
                );
            }
            target = assistantStreamMessage;
        }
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
        if (chatInput) chatInput.disabled = chatProcessing;
        if (sendBtn) sendBtn.disabled = chatProcessing;
        if (chatWsSelect) chatWsSelect.disabled = chatProcessing;
        if (chatAgentMode) chatAgentMode.disabled = chatProcessing;
    }

    function selectedChatWorkspace() {
        return chatWsSelect ? (chatWsSelect.value || null) : null;
    }

    function localizeStatus(value) {
        var statusMap = {
            completed: "已完成",
            complete: "已完成",
            success: "成功",
            error: "错误",
            failed: "失败",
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
        return statusMap[key] || value || "未知";
    }

    function syncWorkspaceSelectors(workspaceId) {
        var normalized = workspaceId || "";
        ["chat-ws-select", "paper-ws-select", "exp-ws-select", "tool-ws-select", "dialog-ws-select"].forEach(function (selId) {
            var sel = document.getElementById(selId);
            if (sel) sel.value = normalized;
        });
        if (currentWorkspaceId !== (normalized || null)) {
            searchRevision++;
            paperRevision++;
            experienceRevision++;
            dialogRevision++;
            resetToolView();
            document.getElementById("paper-search-results").textContent = "";
            document.getElementById("paper-import-status").textContent = "";
            renderPapers([]);
            renderExperiences([]);
            renderDialogHistory([]);
        }
        currentWorkspaceId = normalized || null;
    }

    function refreshWorkspaceBoundViews(workspaceId) {
        var normalized = workspaceId || "";
        if (!normalized) return;
        var activeTab = document.querySelector(".tab-content.active");
        if (activeTab && activeTab.id === "tab-tools") loadTools(normalized);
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
        drawerMenu.classList.add("open");
        drawerOverlay.classList.add("active");
        hamburgerBtn.setAttribute("aria-expanded", "true");
        drawerMenu.setAttribute("aria-hidden", "false");
    }

    function closeDrawer() {
        drawerMenu.classList.remove("open");
        drawerOverlay.classList.remove("active");
        hamburgerBtn.setAttribute("aria-expanded", "false");
        drawerMenu.setAttribute("aria-hidden", "true");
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

    function authorizedFetch(url, opts) {
        opts = opts || {};
        opts.headers = Object.assign({}, opts.headers || {});
        if (webAuthToken) opts.headers.Authorization = "Bearer " + webAuthToken;
        return fetch(url, opts);
    }

    async function apiCall(method, url, body) {
        const opts = {
            method: method,
            headers: { "Content-Type": "application/json" },
        };
        if (method === "GET") opts.cache = "no-store";
        if (body) opts.body = JSON.stringify(body);

        const resp = await authorizedFetch(url, opts);
        let payload = {};
        try {
            payload = await resp.json();
        } catch (_) {
            payload = {};
        }
        if (!resp.ok) {
            const code = payload?.error?.code || payload?.code || "";
            const messages = {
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
            throw new Error(
                messages[code] ||
                (resp.status >= 500
                    ? "系统暂时无法完成请求，请稍后重试。"
                    : "请求未完成，请检查输入后重试。")
            );
        }
        return payload;
    }

    // ---- 页面导航 ---------------------------------------------------------

    function initTabs() {
        var tabBtns = document.querySelectorAll(".tab-btn");
        tabBtns.forEach(function (btn) {
            btn.addEventListener("click", function () {
                var tabId = this.getAttribute("data-tab");

                // 更新按钮状态
                tabBtns.forEach(function (b) {
                    b.classList.remove("active");
                });
                this.classList.add("active");

                // 更新内容可见性
                document.querySelectorAll(".tab-content").forEach(function (c) {
                    c.classList.remove("active");
                });
                document.getElementById("tab-" + tabId).classList.add("active");

                // 选择后关闭抽屉菜单
                closeDrawer();

                // 加载当前页面数据
                loadTabData(tabId);
            });
        });
    }

    function loadTabData(tabId) {
        switch (tabId) {
            case "dashboard":
                fetchStatus();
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
                loadExperiments();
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
        try {
            const data = await apiCall("GET", "/api/v1/status");

            projectStatusEl.innerHTML =
                '<div class="status-card">' +
                '<div class="label">版本</div>' +
                '<div class="value">' + escapeHtml(data.version || "未知") + "</div>" +
                "</div>" +
                '<div class="status-card">' +
                '<div class="label">配置</div>' +
                '<div class="value">' + (data.config_initialized ? "已初始化" : "未初始化") + "</div>" +
                "</div>" +
                '<div class="status-card">' +
                '<div class="label">插件</div>' +
                '<div class="value">' + (data.plugin_count ?? 0) + "</div>" +
                "</div>" +
                '<div class="status-card">' +
                '<div class="label">LLM 提供商</div>' +
                '<div class="value">' + escapeHtml(data.llm_provider || "无") + "</div>" +
                "</div>";
        } catch (err) {
            projectStatusEl.innerHTML =
                '<div style="color:var(--color-error)">加载状态失败: ' +
                escapeHtml(err.message) + "</div>";
        }
    }

    // ---- 工作区管理 -------------------------------------------------------

    async function loadWorkspaces() {
        try {
            const data = await apiCall("GET", "/api/v1/workspaces");
            renderWorkspaces(Array.isArray(data) ? data : []);
        } catch (err) {
            showToast("加载工作区失败: " + err.message, "error");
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
                "<td>" + escapeHtml(ws.name || ws.id || "-") + "</td>" +
                "<td><span class=\"status-badge success\">活跃</span></td>" +
                "<td><button class=\"btn btn-danger btn-sm\" data-action=\"delete-workspace\" data-id=\"" + escapeAttribute(ws.id || ws.name) + "\">删除</button></td>" +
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
            var id = document.getElementById("ws-id").value.trim();
            var name = document.getElementById("ws-name").value.trim();
            if (!id) {
                showToast("工作区ID为必填项", "warning");
                return;
            }
            try {
                await apiCall("POST", "/api/v1/workspaces", { id: id, name: name || undefined });
                showToast("工作区创建成功", "success");
                form.classList.add("hidden");
                document.getElementById("ws-id").value = "";
                document.getElementById("ws-name").value = "";
                loadWorkspaces();
                loadWorkspaceSelectors().then(function () { handleWorkspaceSelection(id); });
            } catch (err) {
                showToast("创建工作区失败: " + err.message, "error");
            }
        });
        document.getElementById("btn-refresh-workspaces").addEventListener("click", loadWorkspaces);
    }

    async function deleteWorkspace(id) {
        if (!await requestConfirmation("确定要删除工作区 '" + id + "' 吗？", "删除工作区")) return;
        try {
            await apiCall("DELETE", "/api/v1/workspaces/" + encodeURIComponent(id), { confirm: id });
            showToast("工作区已删除", "success");
            loadWorkspaces();
            if (currentWorkspaceId === id || selectedChatWorkspace() === id) {
                handleWorkspaceSelection("");
            }
            loadWorkspaceSelectors();
        } catch (err) {
            showToast("删除工作区失败: " + err.message, "error");
        }
    }

    // ---- 工作区选择器 -----------------------------------------------------

    async function loadWorkspaceSelectors() {
        try {
            const data = await apiCall("GET", "/api/v1/workspaces");
            var workspaces = Array.isArray(data) ? data : [];
            var selectors = ["paper-ws-select", "exp-ws-select", "tool-ws-select", "chat-ws-select", "dialog-ws-select"];
            selectors.forEach(function (selId) {
                var sel = document.getElementById(selId);
                if (!sel) return;
                var current = sel.value || currentWorkspaceId || "";
                var defaultOption = selId === "chat-ws-select"
                    ? '<option value="">无工作区（全局）</option>'
                    : '<option value="">选择工作区</option>';
                sel.innerHTML = defaultOption;
                workspaces.forEach(function (ws) {
                    var opt = document.createElement("option");
                    opt.value = ws.id || ws.name;
                    opt.textContent = ws.name || ws.id;
                    sel.appendChild(opt);
                });
                if (current) sel.value = current;
            });
            syncWorkspaceSelectors(chatWsSelect.value);
        } catch (err) {
            // 选择器加载失败时保持静默
        }
    }

    // ---- 论文管理 ---------------------------------------------------------

    function reportImport(data, workspaceId) {
        if (workspaceId !== document.getElementById("paper-ws-select").value) return;
        const messages = {
            imported: "已加入本地检索。",
            imported_with_index_error: "索引失败，可重新导入同一文件重试。",
            ocr_required: "需要 OCR，当前无法检索正文。",
            not_indexed: "仅保存元数据，未建立正文索引。"
        };
        const status = data?.index_status;
        const warnings = Array.isArray(data?.warnings) ? data.warnings.length : 0;
        const prefix = data?.duplicate ? "论文已存在。" : "论文已保存。";
        const message = prefix + (Object.hasOwn(messages, status) ? messages[status] : "索引状态未知。") +
            (warnings ? " 导入提示：" + warnings + " 条。" : "");
        document.getElementById("paper-import-status").textContent = message;
        showToast(message, status === "imported" && !warnings ? "success" : "warning");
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
            var wsId = document.getElementById("paper-ws-select").value;
            var source = document.getElementById("paper-source").value.trim();
            var title = document.getElementById("paper-title").value.trim();
            var enrich = document.getElementById("paper-enrich").checked;
            if (!wsId || !source) {
                showToast("请选择工作区并输入源路径", "warning");
                return;
            }
            if (enrich && !await requestConfirmation("将论文内容发送给已配置的模型，提取元数据？", "确认模型充实")) return;
            if (wsId !== document.getElementById("paper-ws-select").value) return;
            this.disabled = true;
            try {
                var body = { source_path: source, enrich: enrich, confirm_enrich: enrich };
                if (title) body.metadata = { title: title };
                const result = await apiCall("POST", "/api/v1/workspaces/" + encodeURIComponent(wsId) + "/papers", body);
                if (wsId !== document.getElementById("paper-ws-select").value) return;
                reportImport(result, wsId);
                form.classList.add("hidden");
                document.getElementById("paper-source").value = "";
                document.getElementById("paper-title").value = "";
                document.getElementById("paper-enrich").checked = false;
                loadPapers(wsId);
            } catch (err) {
                showToast("导入论文失败: " + err.message, "error");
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
        button.disabled = true;
        try {
            const result = await apiCall(
                "POST",
                "/api/v1/workspaces/" + encodeURIComponent(workspaceId) +
                "/papers/import-online",
                { source: source, external_id: externalId }
            );
            reportImport(result, workspaceId);
            await loadPapers(workspaceId);
        } catch (error) {
            showToast("导入在线论文失败：" + error.message, "error");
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

    function renderPapers(papers) {
        var tbody = document.getElementById("paper-tbody");
        if (!papers.length) {
            tbody.innerHTML = '<tr><td colspan="5" class="empty-state">未找到论文</td></tr>';
            return;
        }
        tbody.innerHTML = papers.map(function (p) {
            return "<tr>" +
                "<td>" + escapeHtml(p.id || "-") + "</td>" +
                "<td>" + escapeHtml(p.title || p.metadata?.title || "-") + "</td>" +
                "<td>" + escapeHtml(p.authors || p.metadata?.authors || "-") + "</td>" +
                "<td><span class=\"status-badge " + (p.enriched ? "success" : "info") + "\">" + (p.enriched ? "已充实" : "已导入") + "</span></td>" +
                "<td>" +
                "<button class=\"btn btn-secondary btn-sm\" data-action=\"view-paper\" data-workspace=\"" + escapeAttribute(currentWorkspaceId || "") + "\" data-id=\"" + escapeAttribute(p.id || "") + "\">查看</button> " +
                "<button class=\"btn btn-secondary btn-sm\" data-action=\"edit-paper\" data-workspace=\"" + escapeAttribute(currentWorkspaceId || "") + "\" data-id=\"" + escapeAttribute(p.id || "") + "\">编辑</button> " +
                "<button class=\"btn btn-secondary btn-sm\" data-action=\"enrich-paper\" data-workspace=\"" + escapeAttribute(currentWorkspaceId || "") + "\" data-id=\"" + escapeAttribute(p.id || "") + "\">充实</button> " +
                "<button class=\"btn btn-danger btn-sm\" data-action=\"delete-paper\" data-workspace=\"" + escapeAttribute(currentWorkspaceId || "") + "\" data-id=\"" + escapeAttribute(p.id || "") + "\">删除</button>" +
                "</td>" +
                "</tr>";
        }).join("");
    }

    async function viewPaper(wsId, paperId) {
        const revision = paperRevision;
        try {
            const paper = await apiCall("GET", "/api/v1/workspaces/" + encodeURIComponent(wsId) + "/papers/" + encodeURIComponent(paperId));
            if (revision !== paperRevision || wsId !== currentWorkspaceId) return;
            await showJsonDetails("论文详情", paper);
        } catch (error) {
            showToast("读取论文失败：" + error.message, "error");
        }
    }

    async function editPaper(wsId, paperId) {
        const revision = paperRevision;
        try {
            const paper = await apiCall("GET", "/api/v1/workspaces/" + encodeURIComponent(wsId) + "/papers/" + encodeURIComponent(paperId));
            if (revision !== paperRevision || wsId !== currentWorkspaceId) return;
            const title = await requestTextInput("编辑论文标题", paper.title || "");
            if (title === false || title === null || revision !== paperRevision || wsId !== currentWorkspaceId) return;
            await apiCall(
                "PATCH",
                "/api/v1/workspaces/" + encodeURIComponent(wsId) + "/papers/" + encodeURIComponent(paperId),
                { metadata: { title: String(title).trim() } }
            );
            showToast("论文已更新", "success");
            await loadPapers(wsId);
        } catch (error) {
            showToast("更新论文失败：" + error.message, "error");
        }
    }

    async function deletePaper(wsId, paperId) {
        if (!await requestConfirmation("删除该论文？", "删除论文")) return;
        if (!wsId || wsId !== currentWorkspaceId) return;
        try {
            await apiCall(
                "DELETE",
                "/api/v1/workspaces/" + encodeURIComponent(wsId) + "/papers/" + encodeURIComponent(paperId),
                { confirm: paperId }
            );
            showToast("论文已删除", "success");
            await loadPapers(wsId);
        } catch (error) {
            showToast("删除论文失败：" + error.message, "error");
        }
    }

    async function enrichPaper(wsId, paperId) {
        if (!wsId || !paperId) return;
        try {
            if (!await requestConfirmation("将论文内容发送给已配置的模型，提取元数据？", "确认模型充实")) return;
            if (wsId !== currentWorkspaceId) return;
            const result = await apiCall("POST", "/api/v1/workspaces/" + encodeURIComponent(wsId) + "/papers/" + encodeURIComponent(paperId) + "/enrich", { confirm_enrich: true });
            if (result.status === "enriched") showToast("论文元数据已更新", "success");
            else showToast("未更新元数据，请检查模型与权限配置。", "warning");
            loadPapers(wsId);
        } catch (err) {
            showToast("充实论文失败: " + err.message, "error");
        }
    }

    // ---- 经验管理 ---------------------------------------------------------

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
            try {
                var body = { scope: scope, title: title, summary: summary };
                if (tags) body.tags = tags.split(",").map(function (t) { return t.trim(); });
                await apiCall("POST", "/api/v1/workspaces/" + encodeURIComponent(wsId) + "/experiences", body);
                if (wsId !== currentWorkspaceId) return;
                showToast("经验保存成功", "success");
                form.classList.add("hidden");
                document.getElementById("exp-title").value = "";
                document.getElementById("exp-summary").value = "";
                document.getElementById("exp-tags").value = "";
                loadExperiences(wsId);
            } catch (err) {
                showToast("保存经验失败: " + err.message, "error");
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
            const data = await apiCall("GET", "/api/v1/workspaces/" + encodeURIComponent(wsId) + "/experiences");
            if (revision !== experienceRevision) return;
            renderExperiences(Array.isArray(data) ? data : []);
        } catch (err) {
            if (revision !== experienceRevision) return;
            showToast("加载经验失败: " + err.message, "error");
        }
    }

    function renderExperiences(experiences) {
        var tbody = document.getElementById("experience-tbody");
        if (!experiences.length) {
            tbody.innerHTML = '<tr><td colspan="5" class="empty-state">未找到经验</td></tr>';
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
                "<button class=\"btn btn-danger btn-sm\" data-action=\"delete-experience\" data-workspace=\"" + escapeAttribute(currentWorkspaceId || "") + "\" data-id=\"" + escapeAttribute(e.id || "") + "\" data-scope=\"" + escapeAttribute(e.scope || "") + "\">删除</button>" +
                "</td>" +
                "</tr>";
        }).join("");
    }

    async function viewExperience(wsId, experienceId) {
        const revision = experienceRevision;
        try {
            const item = await apiCall("GET", "/api/v1/workspaces/" + encodeURIComponent(wsId) + "/experiences/" + encodeURIComponent(experienceId));
            if (revision !== experienceRevision || wsId !== currentWorkspaceId) return;
            await showJsonDetails("经验详情", item);
        } catch (error) {
            showToast("读取经验失败：" + error.message, "error");
        }
    }

    async function editExperience(wsId, experienceId, scope) {
        const revision = experienceRevision;
        try {
            const item = await apiCall("GET", "/api/v1/workspaces/" + encodeURIComponent(wsId) + "/experiences/" + encodeURIComponent(experienceId));
            if (revision !== experienceRevision || wsId !== currentWorkspaceId) return;
            const summary = await requestTextInput(
                "编辑经验摘要",
                item.summary || "",
                { multiline: true, rows: 7 }
            );
            if (summary === false || summary === null || revision !== experienceRevision || wsId !== currentWorkspaceId) return;
            await apiCall(
                "PATCH",
                "/api/v1/workspaces/" + encodeURIComponent(wsId) + "/experiences/" + encodeURIComponent(experienceId),
                { scope: scope, summary: String(summary).trim() }
            );
            showToast("经验已更新", "success");
            await loadExperiences(wsId);
        } catch (error) {
            showToast("更新经验失败：" + error.message, "error");
        }
    }

    async function deleteExperience(wsId, expId, scope) {
        if (!await requestConfirmation("确定要删除工作区 " + wsId + " 中的经验 " + expId + " 吗？", "删除经验")) return;
        if (!wsId || wsId !== currentWorkspaceId) return;
        try {
            await apiCall("DELETE", "/api/v1/workspaces/" + encodeURIComponent(wsId) + "/experiences/" + encodeURIComponent(expId), { scope: scope, confirm: expId });
            showToast("经验已删除", "success");
            loadExperiences(wsId);
        } catch (err) {
            showToast("删除经验失败: " + err.message, "error");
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
                "<td>" + escapeHtml(t.language || "-") + "</td>" +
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

    async function prepareTool(wsId, language, toolId) {
        const revision = toolRevision;
        try {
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

    function setupDialogHistoryForm() {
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
                "<td>" + escapeHtml(event.event || "-") + "</td>" +
                "<td>" + escapeHtml(event.summary || "-") + "</td>" +
                "<td>" + escapeHtml(event.created_at || "-") + "</td>" +
                "</tr>";
        }).join("");
    }

    // ---- LLM 配置 ---------------------------------------------------------

    async function loadSettings() {
        try {
            const data = await apiCall("GET", "/api/v1/settings");
            const logSettings = data.application_log || {};
            const maxBytes = Number(logSettings.max_total_bytes || 1073741824);
            document.getElementById("settings-log-limit-gib").value =
                String(Math.round((maxBytes / 1073741824) * 1000) / 1000);
            document.getElementById("settings-log-info").textContent =
                "当前上限：" + maxBytes + " 字节（" +
                (maxBytes / 1073741824).toFixed(3) + " GiB）";
            document.getElementById("settings-overview-info").innerHTML =
                "<div><strong>Agent：</strong>" +
                escapeHtml((data.agents || {}).mode || "single") + "</div>" +
                "<div><strong>权限：</strong>" +
                escapeHtml((data.permission || {}).mode || "conservative") + "</div>" +
                "<div><strong>RAG：</strong>" +
                escapeHtml((data.rag || {}).provider || "local") + "</div>" +
                "<div><strong>实验引导：</strong>" +
                ((data.experiment_guide || {}).enabled === false ? "关闭" : "开启") +
                "</div>";
        } catch (err) {
            showToast("加载设置失败：" + err.message, "error");
        }
    }

    function setupSettingsForm() {
        document.getElementById("btn-refresh-settings").addEventListener(
            "click",
            function () {
                loadSettings();
                loadLLMProviders();
                loadPermissions();
                loadMultiAgent();
            }
        );
        document.getElementById("btn-save-log-settings").addEventListener(
            "click",
            async function () {
                const gib = Number(
                    document.getElementById("settings-log-limit-gib").value
                );
                const maxBytes = Math.round(gib * 1073741824);
                if (!Number.isFinite(gib) || gib <= 0 || maxBytes <= 0) {
                    showToast("日志容量必须是正数。", "warning");
                    return;
                }
                try {
                    await apiCall(
                        "POST",
                        "/api/v1/settings/application-log",
                        { max_total_bytes: maxBytes }
                    );
                    showToast("日志设置已应用。", "success");
                    await loadSettings();
                } catch (err) {
                    showToast("保存日志设置失败：" + err.message, "error");
                }
            }
        );
    }

    let providerRevision = 0;
    async function loadLLMProviders() {
        const revision = ++providerRevision;
        try {
            const data = await apiCall("GET", "/api/v1/llm/providers");
            if (revision !== providerRevision) return;
            var providers = Array.isArray(data) ? data : (data.providers || []);
            renderLLMProviders(providers);
            const active = providers.find(p => p.current || p.active);
            const name = data.current_provider || data.last_provider || (active && (active.provider || active.name));
            document.getElementById("llm-current-info").textContent = "提供商：" + (name || "无");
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
            var providerName = p.name || p.provider || "";
            return "<tr>" +
                "<td>" + escapeHtml(providerName || "-") + "</td>" +
                "<td>" + escapeHtml(p.model || "-") + "</td>" +
                "<td><span class=\"status-badge " + (p.active || p.current ? "success" : "info") + "\">" + (p.active || p.current ? "当前" : "可用") + "</span></td>" +
                "<td>" +
                "<button class=\"btn btn-secondary btn-sm\" data-action=\"show-llm\" data-provider=\"" + escapeAttribute(providerName) + "\">详情</button> " +
                "<button class=\"btn btn-primary btn-sm\" data-action=\"switch-llm\" data-provider=\"" + escapeAttribute(providerName) + "\">切换</button> " +
                "<button class=\"btn btn-danger btn-sm\" data-action=\"delete-llm\" data-provider=\"" + escapeAttribute(providerName) + "\">删除</button>" +
                "</td>" +
                "</tr>";
        }).join("");
    }

    async function showLLM(provider) {
        if (!provider) return;
        try {
            var data = await apiCall("GET", "/api/v1/llm/providers/" + encodeURIComponent(provider));
            showJsonDetails("LLM 提供商详情", data);
        } catch (err) {
            showToast("加载提供商详情失败: " + err.message, "error");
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
        document.getElementById("btn-add-llm").addEventListener("click", function () {
            form.classList.toggle("hidden");
        });
        document.getElementById("btn-cancel-llm").addEventListener("click", function () {
            document.getElementById("llm-api-key").value = "";
            form.classList.add("hidden");
        });
        document.getElementById("btn-save-llm").addEventListener("click", async function () {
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
                api_key_env: document.getElementById("llm-api-key-env").value.trim() || undefined,
                api_key: document.getElementById("llm-api-key").value.trim() || undefined,
                set_current: document.getElementById("llm-set-current").checked
            };
            const numeric = {timeout: "llm-timeout", max_tokens: "llm-max-tokens", temperature: "llm-temperature", top_p: "llm-top-p"};
            for (const [key, id] of Object.entries(numeric)) {
                const raw = document.getElementById(id).value.trim();
                if (!raw) continue;
                const value = Number(raw);
                if (!Number.isFinite(value) || (key === "max_tokens" && !Number.isSafeInteger(value))) {
                    showToast("请检查参数 " + key + " 的格式。", "warning");
                    document.getElementById(id).focus();
                    return;
                }
                body[key] = value;
            }
            this.disabled = true;
            try {
                await apiCall("POST", "/api/v1/llm/providers", body);
                showToast("LLM 提供商已保存", "success");
                form.classList.add("hidden");
                ["llm-provider-name", "llm-api-format", "llm-base-url", "llm-model", "llm-api-key-env", "llm-api-key", ...Object.values(numeric)].forEach(function (id) {
                    document.getElementById(id).value = "";
                });
                document.getElementById("llm-set-current").checked = false;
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
        try {
            const data = await apiCall("GET", "/api/v1/permissions");
            renderPermissions(data);
        } catch (err) {
            showToast("加载权限失败: " + err.message, "error");
        }
    }

    async function loadMultiAgent() {
        try {
            const data = await apiCall("GET", "/api/v1/multi-agent");
            document.getElementById("multi-agent-enabled").value = String(Boolean(data.enabled));
            document.getElementById("multi-agent-info").textContent = data.enabled
                ? "已启用：任务自动经过完整四角色流程。"
                : "已关闭：任务使用轻量单流程。";
        } catch (err) {
            showToast("加载多智能体设置失败：" + err.message, "error");
        }
    }

    function renderPermissions(data) {
        var modeSelect = document.getElementById("permission-mode-select");
        if (modeSelect && data.mode) modeSelect.value = data.mode;
        var modeInfo = document.getElementById("permission-mode-info");
        modeInfo.innerHTML =
            '<div><span class="text-muted">模式:</span> <strong>' + escapeHtml(data.mode || "未知") + "</strong></div>" +
            '<div><span class="text-muted">状态:</span> ' + escapeHtml(data.status || "无") + "</div>";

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
            var enabled = document.getElementById("multi-agent-enabled").value === "true";
            try {
                await apiCall("POST", "/api/v1/multi-agent", { enabled: enabled });
                showToast(enabled ? "完整四角色流程已启用" : "已切换为轻量单流程", "success");
                loadMultiAgent();
            } catch (err) {
                showToast("设置多智能体失败：" + err.message, "error");
            }
        });
        document.getElementById("btn-set-permission").addEventListener("click", async function () {
            var mode = document.getElementById("permission-mode-select").value;
            var confirmFull = document.getElementById("permission-confirm-full").checked;
            try {
                await apiCall("POST", "/api/v1/permissions/mode", { mode: mode, confirm_full: confirmFull });
                showToast("权限模式已更新", "success");
                loadPermissions();
            } catch (err) {
                showToast("设置权限模式失败: " + err.message, "error");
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
        document.getElementById("btn-refresh-permissions").addEventListener("click", loadPermissions);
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
            if (revision === logDetailRevision) pane.textContent = "加载日志出错: " + err.message;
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

    async function loadSelfEvolution() {
        try {
            const data = await apiCall("GET", "/api/v1/self-evolution");
            renderSelfEvolution(Array.isArray(data) ? data : []);
        } catch (err) {
            showToast("加载自进化数据失败: " + err.message, "error");
        }
    }

    function renderSelfEvolution(data) {
        var tbody = document.getElementById("self-evolution-tbody");
        if (!tbody) return;

        if (!data || data.length === 0) {
            tbody.innerHTML = '<tr><td colspan="5" class="empty-state">未找到自进化制品</td></tr>';
            return;
        }

        tbody.innerHTML = data.map(function (item) {
            return "<tr>" +
                "<td>" + escapeHtml(item.id || "-") + "</td>" +
                "<td>" + escapeHtml(item.type || "-") + "</td>" +
                "<td>" + escapeHtml(item.instruction || "-") + "</td>" +
                "<td><span class=\"status-badge " + (item.status === "success" ? "success" : item.status === "error" ? "error" : "info") + "\">" + escapeHtml(localizeStatus(item.status || "pending")) + "</span></td>" +
                "<td>" +
                (item.status === "pending" || item.status === "failed"
                    ? "<button class=\"btn btn-sm btn-primary\" data-action=\"confirm-artifact\" data-id=\"" + escapeAttribute(item.id) + "\">确认生成</button> "
                    : "") +
                "<button class=\"btn btn-sm btn-secondary\" data-action=\"view-artifact\" data-id=\"" + escapeAttribute(item.id) + "\">查看</button> " +
                "<button class=\"btn btn-sm btn-danger\" data-action=\"delete-artifact\" data-id=\"" + escapeAttribute(item.id) + "\">删除</button>" +
                "</td>" +
                "</tr>";
        }).join("");
    }

    async function generateArtifact() {
        var instruction = document.getElementById("se-instruction").value;
        var artifactType = document.getElementById("se-artifact-type").value;

        if (!instruction.trim()) {
            showToast("请填写候选经验", "error");
            return;
        }

        try {
            var data = await apiCall("POST", "/api/v1/self-evolution/generate", {
                instruction: instruction,
                type: artifactType,
                workspace_id: currentWorkspaceId
            });
            showToast(data.status === "success" ? "该制品已生成" : "已加入待人工确认列表", "success");
            loadSelfEvolution();
            document.getElementById("self-evolution-form").classList.add("hidden");
            document.getElementById("se-instruction").value = "";
        } catch (err) {
            showToast("生成制品失败: " + err.message, "error");
        }
    }

    async function viewArtifact(id) {
        try {
            var data = await apiCall("GET", "/api/v1/self-evolution/" + encodeURIComponent(id));
            showJsonDetails("自进化制品", data);
        } catch (err) {
            showToast("查看制品失败: " + err.message, "error");
        }
    }

    async function deleteArtifact(id) {
        if (!await requestConfirmation("删除这条候选记录？已生成的文件会保留。", "删除候选记录")) return;
        try {
            var data = await apiCall("DELETE", "/api/v1/self-evolution/" + encodeURIComponent(id));
            if (data.success) {
                showToast("已删除候选记录", "success");
                loadSelfEvolution();
            } else {
                showToast(data.error || "删除制品失败", "error");
            }
        } catch (err) {
            showToast("删除制品失败: " + err.message, "error");
        }
    }

    async function confirmArtifact(id) {
        if (!await requestConfirmation(
            "确认后将按沙箱权限生成该经验制品，是否继续？",
            "确认自进化候选"
        )) return;
        try {
            var data = await apiCall(
                "POST",
                "/api/v1/self-evolution/" + encodeURIComponent(id) + "/confirm"
            );
            showToast(
                data.status === "success" ? "自进化制品已生成" : "生成未完成，请查看详情",
                data.status === "success" ? "success" : "warning"
            );
            loadSelfEvolution();
        } catch (error) {
            showToast("确认生成失败：" + error.message, "error");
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
                '<p><strong>配置文件：</strong>' + escapeHtml(config.path || config.config_path || "-") + '</p>' +
                (config.load_error
                    ? '<p class="text-error"><strong>读取错误：</strong>' + escapeHtml(config.load_error) + '</p>'
                    : '') +
                diagnosticCheckedAt(config.checked_at);
        }

        if (llmInfo) {
            var missing = Array.isArray(llm.missing) ? llm.missing : [];
            llmInfo.innerHTML =
                diagnosticStatus(Boolean(llm.ok), llm.ok ? "模型配置完整" : "模型配置不完整") +
                '<p><strong>当前提供商：</strong>' + escapeHtml(llm.provider || "未选择") + '</p>' +
                (missing.length
                    ? '<p><strong>缺少：</strong>' + escapeHtml(missing.join("、")) + '</p>'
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
                    escapeHtml(check.label || key) + '：</strong>' +
                    escapeHtml(check.detail || '-') + '</p>';
            }).join("");
            installInfo.innerHTML =
                diagnosticStatus(Boolean(install.ok), install.ok ? "安装环境可用" : "安装环境不完整") +
                '<p><strong>运行模式：</strong>' + escapeHtml(install.mode || "unknown") + '</p>' +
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
            "运行配置",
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
            "运行 LLM",
            async function () {
                latestDiagnostics.llm = await apiCall("GET", "/api/v1/diagnose/llm");
                renderDiagnostics(latestDiagnostics);
                showToast("LLM 诊断已刷新", "success");
            }
        );
    }

    async function runInstallDiagnostics() {
        return runOneDiagnostic(
            "btn-diagnose-install",
            "运行安装",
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

    function finishChat(result, fallback) {
        if (streamFrame !== null) {
            cancelAnimationFrame(streamFrame);
            flushStream();
        }
        const text = result?.display || result?.output;
        const completed = result?.status === "success" && !result.error &&
            typeof text === "string" && text.trim();
        if (completed) {
            if (assistantStreamMessage) {
                assistantStreamMessage.querySelector(".message-body").textContent = text;
                assistantStreamMessage.classList.remove("streaming");
            } else {
                addMessage("assistant", text, "", result.agent ? "Agent · " + result.agent : undefined);
            }
            chatInput.value = "";
        } else {
            assistantStreamMessage?.remove();
            addMessage("system", fallback || result?.error?.message || "对话未完成，请重试。", "error");
        }
        thinkingMessage = null;
        assistantStreamMessage = null;
        chatSocket = null;
        setChatProcessing(false);
    }

    function connect() {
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
                    if (data.data.kind === "thinking_content") {
                        appendStreamingMessage(
                            "thinking_content",
                            data.data.content || data.data.message || "",
                            data.data.agent
                        );
                    } else if (data.data.kind === "assistant_delta") {
                        appendStreamingMessage(
                            "assistant_delta",
                            data.data.content || data.data.message || "",
                            data.data.agent
                        );
                    } else if (
                        data.data.kind === "status" &&
                        typeof data.data.message === "string" &&
                        data.data.message.trim()
                    ) {
                        addMessage(
                            "progress",
                            data.data.message,
                            "progress",
                            data.data.agent
                                ? "Agent · " + data.data.agent
                                : "处理进度"
                        );
                    }
                    break;

                case "result":
                    finishChat(data.data);
                    break;
                case "error":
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

    function sendMessage(text) {
        if (!text.trim()) return;
        if (chatProcessing) return;

        addMessage("user", text);
        thinkingMessage = null;
        assistantStreamMessage = null;
        setChatProcessing(true);

        var selectedWorkspace = selectedChatWorkspace();
        var payload = { message: text };
        if (selectedWorkspace) {
            payload.workspace_id = selectedWorkspace;
        }
        if (chatAgentMode && chatAgentMode.value) {
            payload.agent_mode = chatAgentMode.value;
        }

        if (socketReady && ws?.readyState === WebSocket.OPEN) {
            chatSocket = ws;
            try {
                ws.send(JSON.stringify(payload));
            } catch (_) {
                finishChat(null, "连接已中断，输入已保留。");
            }
        } else {
            apiCall("POST", "/api/v1/chat", payload)
                .then(function (data) { finishChat(data); })
                .catch(function () { finishChat(null, "对话请求失败，请检查配置后重试。"); });
        }
    }

    // ---- 事件监听 ---------------------------------------------------------

    chatForm.addEventListener("submit", function (e) {
        e.preventDefault();
        sendMessage(chatInput.value);
    });

    chatInput.addEventListener("keydown", function (e) {
        if (e.key === "Enter" && !e.shiftKey) {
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
        webAuthSave.addEventListener("click", function () {
            webAuthToken = webAuthTokenInput.value.trim();
            if (webAuthToken) {
                sessionStorage.setItem("supermedicine.webAuthToken", webAuthToken);
            } else {
                sessionStorage.removeItem("supermedicine.webAuthToken");
            }
            if (ws) ws.close();
            fetchStatus();
            connect();
        });
    }

    // ---- 锚点平滑滚动 -----------------------------------------------------

    document.querySelectorAll('a[href^="#"]').forEach(function (anchor) {
        anchor.addEventListener("click", function (e) {
            e.preventDefault();
            var target = document.querySelector(this.getAttribute("href"));
            if (target) {
                target.scrollIntoView({
                    behavior: "smooth",
                    block: "start"
                });
            }
        });
    });

    // ---- 点击关闭提示 -----------------------------------------------------

    document.addEventListener("click", function (e) {
        if (e.target.classList.contains("toast")) {
            e.target.style.animation = "toastOut 0.3s ease forwards";
            setTimeout(function () {
                e.target.remove();
            }, 300);
        }

        var actionTarget = e.target.closest("[data-action]");
        if (!actionTarget) return;
        var action = actionTarget.dataset.action;
        if (action === "delete-workspace") deleteWorkspace(actionTarget.dataset.id);
        if (action === "view-paper") viewPaper(actionTarget.dataset.workspace, actionTarget.dataset.id);
        if (action === "edit-paper") editPaper(actionTarget.dataset.workspace, actionTarget.dataset.id);
        if (action === "delete-paper") deletePaper(actionTarget.dataset.workspace, actionTarget.dataset.id);
        if (action === "enrich-paper") enrichPaper(actionTarget.dataset.workspace, actionTarget.dataset.id);
        if (action === "view-experience") viewExperience(actionTarget.dataset.workspace, actionTarget.dataset.id);
        if (action === "edit-experience") editExperience(actionTarget.dataset.workspace, actionTarget.dataset.id, actionTarget.dataset.scope);
        if (action === "delete-experience") deleteExperience(actionTarget.dataset.workspace, actionTarget.dataset.id, actionTarget.dataset.scope);
        if (action === "view-tool") viewTool(actionTarget.dataset.workspace, actionTarget.dataset.language, actionTarget.dataset.id);
        if (action === "prepare-tool") prepareTool(actionTarget.dataset.workspace, actionTarget.dataset.language, actionTarget.dataset.id);
        if (action === "view-experiment") viewExperiment(actionTarget.dataset.id);
        if (action === "select-experiment") selectExperiment(actionTarget.dataset.id);
        if (action === "show-llm") showLLM(actionTarget.dataset.provider);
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
        // Ctrl/Cmd + K 聚焦搜索框（如果存在）
        if ((e.ctrlKey || e.metaKey) && e.key === "k") {
            e.preventDefault();
            var searchInput = document.querySelector('input[type="search"]');
            if (searchInput) {
                searchInput.focus();
            }
        }

        // Escape 关闭弹窗和抽屉
        if (e.key === "Escape") {
            var modals = document.querySelectorAll(".modal.active");
            modals.forEach(function (modal) {
                modal.classList.remove("active");
            });
            closeDrawer();
        }

        // Ctrl+Q 仅关闭当前窗口；服务生命周期由启动它的进程管理。
        if (e.ctrlKey && e.key === "q") {
            e.preventDefault();
            if (await requestConfirmation("确定要退出 SuperMedicine 吗？", "退出应用")) {
                window.close();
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
            const workspaceId = document.getElementById("exp-ws-select").value;
            const summary = document.getElementById("exp-summary").value.trim();
            if (!workspaceId || !summary) {
                showToast("请先选择工作区并填写经验摘要。", "warning");
                document.getElementById("experience-form").classList.remove("hidden");
                return;
            }
            try {
                const result = await apiCall(
                    "POST",
                    "/api/v1/workspaces/" + encodeURIComponent(workspaceId) + "/experiences/suggest",
                    {
                        title: document.getElementById("exp-title").value.trim() || null,
                        summary: summary
                    }
                );
                showJsonDetails("经验分类建议", result);
            } catch (error) {
                showToast("无法生成分类建议：" + error.message, "error");
            }
        });

        document.getElementById("btn-export-experiences")?.addEventListener("click", async function () {
            const workspaceId = document.getElementById("exp-ws-select").value;
            if (!workspaceId) {
                showToast("请先选择工作区。", "warning");
                return;
            }
            try {
                await apiCall(
                    "POST",
                    "/api/v1/workspaces/" + encodeURIComponent(workspaceId) + "/experiences/export",
                    { format: "json", include_general: true }
                );
                showToast("经验已导出到受管数据目录。", "success");
            } catch (error) {
                showToast("导出失败：" + error.message, "error");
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

    installDocumentationShell();
    initTabs();
    setupWorkspaceForm();
    setupPaperForm();
    setupExperienceForm();
    setupToolForm();
    setupExperimentForm();
    setupDialogHistoryForm();
    setupSettingsForm();
    setupLLMForm();
    setupPermissionForm();
    setupLogForm();
    setupSelfEvolutionForm();
    setupDiagnoseForm();
    setupExtendedActions();
    loadWorkspaceSelectors();
    fetchStatus();
    connect();
})();
