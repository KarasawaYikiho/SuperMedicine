"""JSON subprocess bridge from the Bun OpenTUI shell to application services."""

from __future__ import annotations

import json
import re
import sys
from pathlib import Path
from typing import TYPE_CHECKING, Any
from urllib.parse import urlsplit

from core.config_center import ConfigCenter
from core.conversation import active_model, model_revision
from core.llm_providers.config import is_local_endpoint, validate_base_url
from core.runtime_paths import RuntimePaths
from core.services import (
    AgentHarnessService,
    ExperienceEvolutionService,
    ExperimentToolService,
    LLMService,
    PaperRAGService,
    PermissionLogSystemService,
    ServiceResult,
    WorkspaceService,
)
from core.web.errors import APIError
from core.web.presentation import clean_text, public_chat_result
from permission.redaction import redact_sensitive

if TYPE_CHECKING:
    from core.tui.bridge import ChatTransfer


_CONTROL_CHARACTERS = re.compile(r"[\x00-\x1f\x7f]")
_ROUTE_LABELS = {
    "settings": "设置",
    "chat": "对话",
    "dashboard": "状态",
    "workspace": "工作区",
    "paper": "论文",
    "experience": "研究笔记",
    "tool": "工具",
    "dialog": "对话历史",
    "llm": "模型",
    "experiment": "实验",
    "log": "日志",
    "permission": "权限",
    "self-evolution": "自进化",
    "diagnose": "诊断",
}
_DISPLAY_KEYS = {
    "settings": ("section", "value", "mode", "provider"),
    "chat": ("summary", "event", "title"),
    "workspace": ("name", "id"),
    "paper": ("title", "name", "id"),
    "experience": ("title", "name", "id"),
    "tool": ("name", "language", "id"),
    "dialog": ("summary", "event", "title"),
    "llm": ("provider", "current", "model"),
    "experiment": ("name", "title", "id", "status"),
    "log": ("file", "title", "name", "id"),
    "permission": ("mode_label", "mode", "enabled", "status"),
    "self-evolution": ("title", "name", "id", "status"),
    "diagnose": ("title", "name", "status", "message"),
}
_DISPLAY_VALUE_TRANSLATIONS = {
    "conservative": "保守模式",
    "full_access": "完全访问模式",
    "enabled": "已启用",
    "disabled": "未启用",
    "running": "运行中",
    "completed": "已完成",
    "failed": "失败",
    "pending": "等待中",
    "ready": "就绪",
}


def _configure_utf8_stdio() -> None:
    """Keep the JSONL protocol Unicode-safe on Windows and redirected pipes."""
    for stream in (sys.stdin, sys.stdout):
        reconfigure = getattr(stream, "reconfigure", None)
        if reconfigure is not None:
            reconfigure(encoding="utf-8")


def multi_agent_operation(action: str, project_root: str | Path | RuntimePaths) -> dict[str, Any]:
    service = _system(_paths(project_root))
    if action == "status":
        result = service.multi_agent_status()
    elif action == "enable":
        result = service.set_multi_agent_enabled(True)
    elif action == "disable":
        result = service.set_multi_agent_enabled(False)
    else:
        raise ValueError(f"Unsupported multi-agent bridge action: {action}")
    return result.to_dict()


def _records(result: ServiceResult[Any]) -> list[Any]:
    """Return real records only; empty/error state is carried as page metadata."""

    if not result.ok:
        return []
    data = result.data
    if isinstance(data, list):
        return data
    return [data] if data not in (None, {}, "") else []


def _page_notice(result: ServiceResult[Any]) -> str:
    if result.ok:
        return ""
    return "数据暂时无法读取，请稍后重试。"


def _first_page_notice(*results: ServiceResult[Any]) -> str:
    return next((notice for result in results if (notice := _page_notice(result))), "")


def _safe_label(value: Any, fallback: str) -> str:
    text = clean_text(str(value))
    text = _CONTROL_CHARACTERS.sub(" ", text)
    text = " ".join(text.split()).strip()
    return (text or fallback)[:160]


def _presentation_entry(route: str, record: Any) -> dict[str, Any]:
    fallback = f"{_ROUTE_LABELS.get(route, '页面')}记录"
    if isinstance(record, str):
        return {"label": _safe_label(record, fallback)}
    if not isinstance(record, dict):
        return {"label": fallback}

    parts: list[str] = []
    for key in _DISPLAY_KEYS.get(route, ("title", "name", "id", "status")):
        value = record.get(key)
        if isinstance(value, bool):
            if key == "current":
                value = "当前" if value else ""
            elif key == "enabled":
                value = "已启用" if value else "未启用"
            else:
                value = "是" if value else "否"
        if isinstance(value, str):
            value = _DISPLAY_VALUE_TRANSLATIONS.get(value.lower(), value)
        if isinstance(value, (str, int, float)) and str(value).strip():
            parts.append(_safe_label(value, fallback))
        if len(parts) == 2:
            break
    entry: dict[str, Any] = {"label": " · ".join(parts) or fallback}
    if route == "workspace" and record.get("id"):
        entry["activation"] = {"id": _safe_label(record["id"], "")}
    elif route == "llm" and record.get("provider"):
        entry["activation"] = {
            "provider": _safe_label(record["provider"], "")
        }
        if record.get("current") and record.get("model"):
            entry["label"] += " · " + _safe_label(record["model"], "")
    elif route == "permission" and "enabled" in record and "mode" not in record:
        entry["label"] = "MultiAgent · " + entry["label"]
    return entry


def _present(route: str, records: list[Any]) -> list[dict[str, Any]]:
    return [_presentation_entry(route, record) for record in records]


def _tool_records(result: ServiceResult[Any]) -> list[dict[str, Any]]:
    if not result.ok or not isinstance(result.data, dict):
        return []
    return [
        tool
        for group in result.data.values() if isinstance(group, list)
        for tool in group if isinstance(tool, dict)
    ]


def _settings_records(result: ServiceResult[Any]) -> list[dict[str, str]]:
    if not result.ok or not isinstance(result.data, dict):
        return []
    records: list[dict[str, str]] = []
    for section, value in result.data.items():
        if section == "tui_theme":
            continue
        if isinstance(value, dict):
            summary = ", ".join(
                f"{key}={redact_sensitive(str(item))}"
                for key, item in value.items()
                if not isinstance(item, (dict, list))
            )
        else:
            summary = str(redact_sensitive(str(value)))
        records.append({"section": str(section), "value": summary or "已配置"})
    return records


def _theme(value: Any) -> dict[str, Any] | None:
    """Reject unknown keys, control characters, paths and non-integer opacity."""
    if not isinstance(value, dict) or set(value) != {"mode", "accent", "background", "opacity"}:
        return None
    if value["mode"] not in ("dark", "light", "system"):
        return None
    if type(value["opacity"]) is not int or not 0 <= value["opacity"] <= 100:
        return None
    for key in ("accent", "background"):
        color = value[key]
        if not isinstance(color, str) or (color and not re.fullmatch(r"#[0-9a-fA-F]{6}", color)):
            return None
    return dict(value)


def _save_theme(paths: RuntimePaths, value: Any) -> dict[str, Any]:
    theme = _theme(value)
    if theme is None:
        return ServiceResult.failure("invalid_theme", "请检查主题设置。").to_dict()
    config = ConfigCenter(paths.config_path)
    try:
        config.set("tui_theme", theme)
        config.save()
    except (OSError, ValueError):
        return ServiceResult.failure("config_conflict", "无法保存主题，请检查配置。").to_dict()
    return ServiceResult.success(theme).to_dict()


def catalog_snapshot(project_root: Any) -> dict[str, Any]:
    """Return all OpenTUI page records from shared application services."""
    paths = _paths(project_root)
    root = paths.project_root
    system = _system(paths)
    evolution = ExperienceEvolutionService(root, config_path=paths.config_path)
    runtime = system.runtime_state()
    runtime_data = runtime.data if runtime.ok and isinstance(runtime.data, dict) else {}
    workspace_id = str(runtime_data.get("last_workspace_id") or "")

    workspaces = WorkspaceService(root, config_path=paths.config_path).list()
    llm = LLMService(root, config_path=paths.config_path).list_providers()
    config = ConfigCenter(paths.config_path)
    model = active_model(config)
    try:
        target = urlsplit(validate_base_url(model.base_url, model.api_format))
        origin = f"{target.scheme}://{target.netloc}"
    except ValueError:
        origin = ""
    instance = next((
        item.get("instance_id", "") for item in _records(workspaces)
        if isinstance(item, dict) and item.get("id") == workspace_id
    ), "")
    experiments = _tools(paths)
    capabilities = system.plugin_capabilities()
    capability_data = (
        capabilities.data
        if capabilities.ok and isinstance(capabilities.data, dict)
        else {}
    )
    missing_workspace: ServiceResult[list[Any]] = ServiceResult.success(
        [], meta={"service": "opentui", "reason": "workspace_not_selected"}
    )
    dialog = (
        AgentHarnessService(root).list_dialog_events(workspace_id)
        if workspace_id
        else missing_workspace
    )
    papers = (
        PaperRAGService(root, config_path=paths.config_path).list_papers(workspace_id)
        if workspace_id
        else missing_workspace
    )
    experiences = (
        evolution.list_experiences(
            workspace_id, include_general=True
        )
        if workspace_id
        else missing_workspace
    )
    tools = experiments.list_tools(workspace_id) if workspace_id else missing_workspace
    experiment_records = experiments.list_experiments()
    log_records = system.list_logs(names_only=True)
    permission_status = system.permission_status()
    multi_agent_status = system.multi_agent_status()
    settings = system.settings()
    evolution_records = evolution.list_evolution_artifacts()
    diagnostics = system.config_diagnostics()
    pages = {
        "settings": _present("settings", _settings_records(settings)),
        "chat": _present("chat", _records(dialog)),
        "dashboard": [
            {"label": f"工作区：{len(workspaces.data or []) if workspaces.ok else 0} 个"},
            {"label": f"可用插件：{sum(1 for value in capability_data.values() if isinstance(value, dict) and value.get('enabled'))} 个"},
            {"label": f"当前工作区：{_safe_label(workspace_id, '未选择') if workspace_id else '未选择'}"},
        ],
        "workspace": _present("workspace", _records(workspaces)),
        "paper": _present("paper", _records(papers)),
        "experience": _present("experience", _records(experiences)),
        "tool": _present("tool", _tool_records(tools)),
        "dialog": _present("dialog", _records(dialog)),
        "llm": _present("llm", _llm_records(llm)),
        "experiment": _present("experiment", _records(experiment_records)),
        "log": _present("log", _records(log_records)),
        "permission": _present(
            "permission", _records(permission_status) + _records(multi_agent_status)
        ),
        "self-evolution": _present("self-evolution", _records(evolution_records)),
        "diagnose": _present("diagnose", _records(diagnostics)),
    }
    notice_results = {
        "settings": (settings,),
        "chat": (dialog,),
        "dashboard": (runtime, workspaces, capabilities),
        "workspace": (workspaces,),
        "paper": (papers,),
        "experience": (experiences,),
        "tool": (tools,),
        "dialog": (dialog,),
        "llm": (llm,),
        "experiment": (experiment_records,),
        "log": (log_records,),
        "permission": (permission_status, multi_agent_status),
        "self-evolution": (evolution_records,),
        "diagnose": (diagnostics,),
    }
    notices = {
        route: notice
        for route, results in notice_results.items()
        if (notice := _first_page_notice(*results))
    }
    return ServiceResult.success(
        {
            "pages": pages,
            "theme": _theme(config.get("tui_theme")),
            "notices": notices,
            "runtime_state": runtime_data,
            "current_provider": _safe_label(llm.data.get("current_provider") or "", "")
            if llm.ok and isinstance(llm.data, dict) else "",
            "workspace_instance": instance,
            "model_revision": model_revision(config),
            "model_remote": not is_local_endpoint(model.base_url),
            "model_origin": origin,
            "chat_model": _safe_label(f"{model.provider} / {model.model}", "") if model.model else "",
            "capabilities": capability_data,
        },
        meta={"service": "opentui", "operation": "catalog_snapshot"},
    ).to_dict()


def _llm_records(result: ServiceResult[Any]) -> list[dict[str, Any]]:
    if not result.ok or not isinstance(result.data, dict):
        return []
    current = result.data.get("current_provider")
    providers = result.data.get("providers")
    if not isinstance(providers, dict) or not providers:
        return []
    return [
        {
            "provider": name,
            "model": values.get("model", ""),
            "current": name == current,
        }
        for name, values in providers.items()
        if isinstance(values, dict)
    ]


def _paths(target: RuntimePaths | str | Path) -> RuntimePaths:
    if isinstance(target, RuntimePaths):
        return target
    return RuntimePaths.resolve(project_root=target)


def _system(paths: RuntimePaths) -> PermissionLogSystemService:
    return PermissionLogSystemService(
        paths.project_root, config_path=paths.config_path, resource_root=paths.resource_root
    )


def _tools(paths: RuntimePaths) -> ExperimentToolService:
    return ExperimentToolService(
        paths.project_root, config_path=paths.config_path, resource_root=paths.resource_root
    )


def _runtime_workspace(paths: RuntimePaths) -> str:
    state = _system(paths).runtime_state()
    if not state.ok or not isinstance(state.data, dict):
        return ""
    return str(state.data.get("last_workspace_id") or "")


def _workspace_changed() -> dict[str, Any]:
    return ServiceResult.failure(
        "workspace_changed", "工作区已变更，请重新选择工作区后重试。"
    ).to_dict()


def _execute_chat(
    value: str, target: Any, *, expected_workspace: str | None = None,
    progress_callback: Any = None, transfer: ChatTransfer | None = None,
    request: dict[str, Any] | None = None,
) -> dict[str, Any]:
    """Run TUI chat through the same Kernel runtime as Web."""
    from core.application import ApplicationFacade
    from core.web.runtime import WebRuntime

    paths = _paths(target)
    workspace_id = _runtime_workspace(paths)
    if expected_workspace is not None and expected_workspace != workspace_id:
        return _workspace_changed()
    runtime = WebRuntime(
        {
            "agent_harness": AgentHarnessService,
            "experiment_tool": ExperimentToolService,
            "experience_evolution": ExperienceEvolutionService,
            "llm": LLMService,
            "paper_rag": PaperRAGService,
            "permission_log_system": PermissionLogSystemService,
            "workspace": lambda root: WorkspaceService(root, config_path=paths.config_path),
        },
        project_root=paths.project_root,
        resource_root=paths.resource_root,
        application=ApplicationFacade(paths),
    )
    meta = {"service": "opentui", "operation": "chat"}
    try:
        options: dict[str, Any] = {"workspace_id": workspace_id or None}
        if transfer is not None and request is not None:
            if transfer.cursor and transfer.prior is None:
                return ServiceResult.failure(
                    "context_expired", "上下文已失效，请开始新对话。", meta=meta,
                ).to_dict()
            if transfer.prior is not None:
                runtime.context_store.restore(transfer.cursor, transfer.prior)
            options.update(
                conversation=request["conversation"],
                expected_revision=request.get("model_revision"),
                instance=request.get("workspace_instance"),
                allow_remote=request.get("allow_remote") is True,
            )
        if transfer is not None and value in ("/compact", "/new"):
            clear = value == "/new"
            view = runtime.update_context(action="clear" if clear else "compact", **options)
            if clear:
                transfer.change = ("", None)
                return ServiceResult.success({"message": "已开始新对话。"}, meta=meta).to_dict()
            data: dict[str, Any] = {"message": "已压缩上下文。"}
        else:
            result = runtime.execute_chat_message(value, progress_callback=progress_callback, **options)
            view = public_chat_result(result)
            if view["status"] != "success":
                return ServiceResult.failure(
                    view["error"]["code"], view["error"]["message"], meta=meta,
                ).to_dict()
            data = {"message": view["display"], "sources": view["metadata"]["sources"]}
        if transfer is not None and (context := view.get("context")):
            cursor = context["cursor"]
            state = runtime.context_store.export(cursor)
            if state is None:
                raise APIError(409, "context_expired", "上下文已失效，请开始新对话。")
            data["context"] = context
            transfer.change = (cursor, state)
        return ServiceResult.success(data, meta=meta).to_dict()
    except APIError as exc:
        return ServiceResult.failure(exc.code, clean_text(exc.message), meta=meta).to_dict()
    except Exception:
        return ServiceResult.failure(
            "chat_unavailable", "对话服务暂时不可用，请检查模型配置后重试。", meta=meta,
        ).to_dict()
    finally:
        runtime.close()


def _add_provider(value: str, paths: RuntimePaths) -> dict[str, Any]:
    """Configure a new provider by environment reference, never by inline key."""
    fields = value.split()
    if len(fields) >= 3:
        name, base_url, model, *extra = fields
        key_env = extra.pop(0) if extra and "=" not in extra[0] else None
        if key_env == "-":
            key_env = None
        options: dict[str, Any] = {}
        for field in extra:
            key, _, option = field.partition("=")
            if (key not in {"timeout", "temperature", "top_p", "max_tokens", "api_format"}
                    or key in options or not option):
                return ServiceResult.failure("invalid_provider_options", "请检查模型选项。").to_dict()
            options[key] = option
        try:
            base_url = validate_base_url(base_url)
            valid = re.fullmatch(r"[A-Za-z0-9_-]+", name) and (
                is_local_endpoint(base_url) if key_env is None
                else re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", key_env)
            )
        except ValueError:
            valid = False
        if valid:
            service = LLMService(paths.project_root, config_path=paths.config_path)
            existing = service.list_providers()
            if not existing.ok or not existing.data:
                return existing.to_dict()
            if name.lower() in existing.data["providers"]:
                return ServiceResult.failure("provider_exists", "提供方已存在。").to_dict()
            result = service.add_provider(
                name, service.provider_values(
                    base_url=base_url, model=model, api_key_env=key_env, **options
                ),
                set_current=True,
            )
            if result.ok:
                return ServiceResult.success({"provider": name.lower()}).to_dict()
            return ServiceResult.failure(
                result.error.code if result.error else "llm_configuration_error",
                "请检查模型与密钥环境变量。",
            ).to_dict()
    return ServiceResult.failure("invalid_provider_input", "请检查提供方参数。").to_dict()


def _preview_tool(tools: ExperimentToolService, workspace: str, value: str) -> dict[str, Any]:
    """Parse a tool ID and an optional JSON object. Never accept shell input."""
    target, *tail = value.removeprefix("check:").strip().split(maxsplit=1) or [""]
    language, _, tool_id = target.partition("/")
    try:
        options = json.loads(tail[0]) if tail else {}
        if not isinstance(options, dict) or language not in {"python", "r"} or not tool_id:
            raise ValueError
    except (ValueError, RecursionError):
        return ServiceResult.failure("invalid_tool_candidate", "请检查工具 ID 和 JSON 参数。").to_dict()
    result = tools.prepare_tool(
        workspace, language, tool_id, dry_run=True,
        input_path=options.pop("input_path", None), output_path=options.pop("output_path", None),
        parameters=options,
    )
    if not result.ok or not result.data:
        return ServiceResult.failure(
            result.error.code if result.error else "tool_error", "请检查工具和参数。"
        ).to_dict()
    # Do not send local paths, file contents or arbitrary commands to the terminal.
    return ServiceResult.success({
        key: result.data[key] for key in ("tool_id", "language", "status", "dry_run", "missing_runtime")
    }).to_dict()


def perform_action(
    route: str, value: str, target: Any, *, expected_workspace: str | None = None
) -> dict[str, Any]:
    """Execute the primary business action exposed by each TUI page."""
    paths = _paths(target)
    workspace_id = ""
    if route in {"paper", "experience", "tool", "dialog"}:
        workspace_id = _runtime_workspace(paths)
        if expected_workspace is not None and expected_workspace != workspace_id:
            return _workspace_changed()
    if route == "dashboard":
        return _system(paths).application_status().to_dict()
    if route == "settings":
        service = _system(paths)
        if not value.strip():
            return service.settings().to_dict()
        try:
            max_total_bytes = int(value.strip())
        except ValueError:
            return ServiceResult.failure(
                "invalid_log_limit",
                "日志总上限必须是正整数（字节）。",
                meta={"service": "opentui", "route": route},
            ).to_dict()
        return service.set_application_log_limit(max_total_bytes).to_dict()
    if route == "workspace":
        return submit_value(route, value, paths)
    if route == "paper":
        if not workspace_id:
            return ServiceResult.failure(
                "paper_input_required",
                "请先选择工作区。",
                meta={"service": "opentui", "route": route},
            ).to_dict()
        papers = PaperRAGService(paths.project_root, config_path=paths.config_path)
        if value.lower().startswith("search:"):
            query = value.split(":", 1)[1].strip()
            source = "pubmed"
            prefix, separator, rest = query.partition(":")
            if separator and prefix.lower() in ("pubmed", "crossref"):
                source, query = prefix.lower(), rest.strip()
            if not query:
                return ServiceResult.failure(
                    "paper_query_required", "请输入论文检索词。"
                ).to_dict()
            result = papers.search_online(query, source=source)
            response = result.to_dict()
            response["meta"]["workspace_id"] = workspace_id
            return response
        for source in ("pubmed", "crossref"):
            prefix = source + ":"
            if value.lower().startswith(prefix):
                return papers.import_online(
                    workspace_id, source, value[len(prefix) :].strip()
                ).to_dict()
        if not value:
            return papers.list_papers(
                workspace_id
            ).to_dict()
        return papers.import_paper(
            workspace_id, value
        ).to_dict()
    if route == "experience":
        if not workspace_id or not value:
            return ServiceResult.failure(
                "experience_input_required",
                "请先选择工作区并输入笔记内容。",
                meta={"service": "opentui", "route": route},
            ).to_dict()
        return ExperienceEvolutionService(paths.project_root, config_path=paths.config_path).add_experience(
            workspace_id,
            "workspace",
            value[:60],
            value,
            confirm=True,
        ).to_dict()
    if route == "tool":
        if not workspace_id:
            return ServiceResult.failure(
                "workspace_not_selected",
                "请先选择工作区。",
                meta={"service": "opentui", "route": route},
            ).to_dict()
        tools = _tools(paths)
        if value.startswith("check:"):
            return _preview_tool(tools, workspace_id, value)
        if value == "init":
            return tools.initialize_tools(workspace_id).to_dict()
        if value.startswith("add:"):
            selections = [
                item.strip()
                for item in value.removeprefix("add:").split(",")
                if item.strip()
            ]
            if not selections:
                return ServiceResult.failure("invalid_tool_candidate", "请选择工具。").to_dict()
            return tools.import_tools(workspace_id, selections).to_dict()
        scanned = tools.scan_tools(value.strip() or None)
        response = scanned.to_dict()
        response["meta"]["workspace_id"] = workspace_id
        if scanned.ok:
            response["data"] = [
                {key: item[key] for key in ("name", "language", "id", "status")}
                for item in _tool_records(scanned)
            ]
        return response
    if route == "llm":
        if value.startswith("add:"):
            return _add_provider(value.removeprefix("add:"), paths)
        return activate_record("llm", {"provider": value}, paths)
    if route == "experiment":
        if not value:
            return ServiceResult.failure(
                "protocol_required",
                "请输入实验协议。",
                meta={"service": "opentui", "route": route},
            ).to_dict()
        return _tools(paths).start_experiment(value).to_dict()
    if route == "log":
        return submit_value(route, value, paths)
    if route == "permission":
        if value in ("multi:on", "multi:off"):
            return multi_agent_operation("enable" if value == "multi:on" else "disable", paths)
        if value:
            return ServiceResult.failure("invalid_agent_mode", "请检查多 Agent 设置。").to_dict()
        return _system(paths).permission_status().to_dict()
    if route == "self-evolution":
        return ExperienceEvolutionService(paths.project_root, config_path=paths.config_path).list_evolution_artifacts().to_dict()
    if route == "diagnose":
        return _system(paths).system_diagnostics().to_dict()
    if route == "dialog":
        if not workspace_id:
            return ServiceResult.success([], meta={"service": "opentui"}).to_dict()
        return AgentHarnessService(paths.project_root).list_dialog_events(workspace_id).to_dict()
    return ServiceResult.failure(
        "unsupported_route_action",
        "此页面没有可执行操作。",
        meta={"service": "opentui", "route": route},
    ).to_dict()


def activate_record(
    route: str, record: dict[str, Any], project_root: str | Path | RuntimePaths,
) -> dict[str, Any]:
    """Activate a selected OpenTUI record through its application service."""
    paths = _paths(project_root)
    if route == "tool":
        selected = _runtime_workspace(paths)
        if not selected or selected != record.get("workspace_id"):
            return ServiceResult.failure(
                "workspace_changed", "工作区已变更，请重新扫描。"
            ).to_dict()
        language, tool_id = record.get("language"), record.get("id")
        if language not in ("python", "r") or not isinstance(tool_id, str) or not tool_id:
            return ServiceResult.failure("invalid_tool_candidate", "请选择工具。").to_dict()
        tools = _tools(paths)
        return tools.import_tools(selected, [f"{language}/{tool_id}"]).to_dict()
    if route == "paper":
        selected = _runtime_workspace(paths)
        if not selected or selected != record.get("workspace_id"):
            return ServiceResult.failure(
                "workspace_changed", "工作区已变更，请重新检索。"
            ).to_dict()
        source = record.get("source")
        external_id = record.get("external_id")
        if source not in ("pubmed", "crossref") or not isinstance(external_id, str) or not external_id.strip():
            return ServiceResult.failure(
                "invalid_paper_request", "请选择有效论文。"
            ).to_dict()
        return PaperRAGService(paths.project_root, config_path=paths.config_path).import_online(
            selected, source, external_id.strip()
        ).to_dict()
    if route == "workspace":
        workspace_id = str(record.get("id") or "")
        shown = WorkspaceService(paths.project_root, config_path=paths.config_path).show(workspace_id)
        if not shown.ok:
            return shown.to_dict()
        saved = _system(paths).set_runtime_state_value(
            "last_workspace_id", workspace_id
        )
        return saved.to_dict()
    if route == "llm":
        provider = str(record.get("provider") or "")
        # switch_provider persists both current and last provider in one save.
        return LLMService(paths.project_root, config_path=paths.config_path).switch_provider(provider).to_dict()
    return ServiceResult.success(
        record, meta={"service": "opentui", "operation": "activate", "route": route}
    ).to_dict()


def submit_value(
    route: str, value: str, project_root: str | Path | RuntimePaths,
    *, expected_workspace: str | None = None, progress_callback: Any = None,
    transfer: ChatTransfer | None = None, request: dict[str, Any] | None = None,
) -> dict[str, Any]:
    """Submit the OpenTUI input bar to a route-specific application service."""
    paths = _paths(project_root)
    if route == "workspace":
        created = WorkspaceService(paths.project_root, config_path=paths.config_path).create(value, fail_if_exists=True)
        if not created.ok:
            return created.to_dict()
        saved = _system(paths).set_runtime_state_value(
            "last_workspace_id", value
        )
        return (created if saved.ok else saved).to_dict()
    if route == "chat":
        return _execute_chat(
            value, paths, expected_workspace=expected_workspace, progress_callback=progress_callback,
            transfer=transfer, request=request,
        )
    if route == "log":
        # The bridge needs an acknowledgement, not the entire launch log.
        return _system(paths).write_log(value, receipt_only=True).to_dict()
    return ServiceResult.failure(
        "unsupported_route_submission",
        f"OpenTUI input submission is not defined for route: {route}",
        meta={"service": "opentui", "operation": "submit", "route": route},
    ).to_dict()


def bridge_request(
    request: dict[str, Any], target: Any, *, progress_callback: Any = None,
    transfer: ChatTransfer | None = None,
) -> dict[str, Any]:
    paths = _paths(target)
    operation = str(request.get("operation") or "")
    if operation == "catalog":
        return catalog_snapshot(paths)
    if operation == "theme":
        return _save_theme(paths, request.get("value"))
    if operation == "multi-agent":
        return multi_agent_operation(
            str(request.get("action") or "status"), paths
        )
    if operation == "state":
        system = _system(paths)
        if request.get("action") == "set":
            return system.set_runtime_state_value(
                str(request.get("key") or ""), request.get("value")
            ).to_dict()
        return system.runtime_state().to_dict()
    if operation == "activate":
        record = request.get("record")
        if not isinstance(record, dict):
            return ServiceResult.failure(
                "invalid_bridge_record",
                "OpenTUI activation record must be an object",
                meta={"service": "opentui", "operation": operation},
            ).to_dict()
        return activate_record(
            str(request.get("route") or ""), record, paths,
        )
    if operation == "submit":
        return submit_value(
            str(request.get("route") or ""),
            str(request.get("value") or ""),
            paths,
            expected_workspace=request.get("workspace_id"),
            progress_callback=progress_callback,
            transfer=transfer, request=request,
        )
    if operation == "action":
        return perform_action(
            str(request.get("route") or ""),
            str(request.get("value") or "").strip(),
            paths,
            expected_workspace=request.get("workspace_id"),
        )
    return ServiceResult.failure(
        "unsupported_bridge_operation",
        f"Unsupported OpenTUI bridge operation: {operation}",
        meta={"service": "opentui", "operation": operation},
    ).to_dict()


def jsonl_bridge(project_root: str | Path) -> int:
    exit_code = 0
    for line in sys.stdin:
        if not line.strip():
            continue
        try:
            request = json.loads(line)
            if not isinstance(request, dict):
                raise ValueError("JSONL request must be an object")
            payload = bridge_request(request, project_root)
        except Exception as exc:
            payload = ServiceResult.failure(
                "invalid_bridge_request", str(exc), meta={"service": "opentui"}
            ).to_dict()
        sys.stdout.write(json.dumps(payload, ensure_ascii=False) + "\n")
        sys.stdout.flush()
        if not payload["ok"]:
            exit_code = 1
    return exit_code


def main(argv: list[str] | None = None) -> int:
    _configure_utf8_stdio()
    argv = list(sys.argv[1:] if argv is None else argv)
    if len(argv) == 2 and argv[0] == "--jsonl":
        return jsonl_bridge(argv[1])
    if len(argv) != 3 or argv[0] != "multi-agent":
        raise SystemExit(
            "usage: service_bridge multi-agent <status|enable|disable> <root>"
        )
    payload = multi_agent_operation(argv[1], argv[2])
    sys.stdout.write(json.dumps(payload, ensure_ascii=False))
    return 0 if payload["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
