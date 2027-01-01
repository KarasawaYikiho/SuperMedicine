"""Domain route registration for the SuperMedicine Web adapter."""

from __future__ import annotations

import asyncio
from collections import deque
from collections.abc import Callable
from datetime import datetime
import json
import logging
import os
from pathlib import Path
import sys
from threading import Event
from typing import Any

from fastapi import Header, Request, WebSocket
from starlette.types import Message

from core.paper_import.reader import PaperQuestion
from core.llm_output import visible_text
from core.web.conversation import current_model
from core.web.errors import APIError
from core.web.presentation import ChatProgress, clean_text, public_chat_result
from core.web.reader_stream import NDJSON, Progress, stream_reader
from core.web.runtime import (
    WebRuntime,
    experiment_session_path,
    llm_provider_list_response,
    service_data,
    web_error,
)


def _request_flag(request: dict[str, Any], key: str, *, default: bool = False) -> bool:
    """Only literal JSON booleans can opt in to an operation."""
    value = request.get(key, default)
    if not isinstance(value, bool):
        raise APIError(400, "invalid_boolean", f"{key} must be a boolean")
    return value


def _conversation_options(request: dict[str, Any], instance: str | None) -> dict[str, Any]:
    if "conversation" not in request:
        return {}
    if not isinstance(request["conversation"], dict) or "history" in request:
        raise APIError(400, "invalid_context", "请通过对话标识继续提问。")
    return {
        "conversation": request["conversation"],
        "allow_remote": _request_flag(request, "allow_remote"),
        "expected_revision": request.get("expected_revision"),
        "instance": instance,
    }


async def _stop_task(task: asyncio.Task[Any]) -> None:
    """Reap a child without replacing the ASGI caller's cancellation."""
    if not task.done():
        task.cancel()
        await asyncio.wait((task,))
    if not task.cancelled():
        task.exception()


async def _until_disconnect(connection: Request, work: Callable[..., Any], *args: Any, **kwargs: Any) -> Any:
    """Forward client disconnects to a synchronous worker."""
    stopped = Event()

    async def watch() -> None:
        # FastAPI has already parsed the body. No other task reads this channel.
        while (await connection.receive())["type"] != "http.disconnect":
            continue
        stopped.set()

    watcher = asyncio.create_task(watch())
    try:
        return await asyncio.to_thread(work, *args, cancelled=stopped.is_set, **kwargs)
    finally:
        stopped.set()
        await _stop_task(watcher)


def application_data(result: Any) -> Any:
    """Map the application facade result without routing through the CLI."""
    if result.ok:
        return result.data
    error = result.error
    assert error is not None
    status_code = {
        "validation_error": 422,
        "not_found": 404,
        "permission_denied": 403,
        "conflict": 409,
        "dependency_unavailable": 503,
        "internal_error": 500,
    }.get(error.code, 500)
    return web_error(error.message, status_code, code=error.code)

logger = logging.getLogger(__name__)


def _chat_response(result: Any) -> dict[str, Any]:
    # Preserve the legacy plain-output API shape for custom kernels. The UI
    # still requires an explicit success status before clearing user input.
    if isinstance(result, dict) and result.keys() == {"output"} and isinstance(result["output"], str):
        return {"output": clean_text(visible_text(result["output"]))}
    return public_chat_result(result)


def register_status_routes(app: Any, runtime: WebRuntime) -> None:
    # ---- REST endpoints --------------------------------------------------

    @app.get("/api/v1/health")
    async def health() -> dict[str, str]:
        """Return the minimal readiness signal used by the desktop launcher."""
        return {"status": "ok"}

    # Filesystem-heavy handlers run in the framework worker pool. Keep
    # health and WebSocket delivery on the event loop during imports.
    @app.get("/api/v1/status")
    def get_status() -> Any:
        """Return project status information."""
        return service_data(
            runtime.service("permission_log_system").application_status()
        )

    @app.post("/api/v1/chat")
    async def chat(
        request: dict[str, Any], connection: Request,
        instance: str | None = Header(default=None, alias="X-Workspace-Instance"),
    ) -> dict[str, Any]:
        """Send a message to the Kernel and return the response."""
        message = request.get("message", "")
        workspace_id = request.get("workspace_id")
        agent_mode = request.get("agent_mode")
        if workspace_id is not None and not isinstance(workspace_id, str):
            return web_error("Invalid workspace id", 400, code="invalid_workspace_id")
        workspace_id = workspace_id or None
        if not isinstance(message, str) or not message.strip():
            return web_error("No message provided", 400)
        if agent_mode not in (None, "single", "multi"):
            return web_error("agent_mode must be 'single' or 'multi'", 400)

        try:
            result = await _until_disconnect(
                connection, runtime.execute_chat_message,
                message, workspace_id=workspace_id, agent_mode=agent_mode,
                **_conversation_options(request, instance),
            )
            return _chat_response(result)
        except APIError:
            raise
        except Exception:
            logger.warning("Chat service failed")
            return web_error(
                "对话服务暂时不可用，请检查模型配置后重试。",
                500,
                code="chat_unavailable",
            )

    @app.post("/api/v1/chat/context")
    async def chat_context(
        request: dict[str, Any], connection: Request,
        instance: str | None = Header(default=None, alias="X-Workspace-Instance"),
    ) -> dict[str, Any]:
        options = _conversation_options(request, instance)
        if not options:
            raise APIError(400, "invalid_context", "请提供对话标识。")
        return await _until_disconnect(
            connection, runtime.update_context,
            workspace_id=request.get("workspace_id"), paper_id=request.get("paper_id"),
            action=request.get("action", ""), agent_mode=request.get("agent_mode"), **options,
        )


def register_workspace_paper_routes(app: Any, runtime: WebRuntime) -> None:
    @app.get("/api/v1/papers/search")
    def paper_search(
        q: str, source: str = "pubmed", limit: int = 10
    ) -> Any:
        """Search user-selected public literature metadata providers."""
        return service_data(
            runtime.service("paper_rag").search_online(
                q, source=source, limit=limit
            )
        )


    @app.get("/api/v1/workspaces")
    def workspace_list() -> Any:
        """List all workspaces."""
        return application_data(runtime.application.list_workspaces())

    @app.post("/api/v1/workspaces")
    def workspace_create(request: dict[str, Any]) -> dict[str, Any]:
        """Initialize a new workspace."""
        workspace_id = request.get("id", "")
        if not isinstance(workspace_id, str) or not workspace_id.strip():
            return web_error("No workspace id provided", 400)
        return application_data(
            runtime.application.create_workspace(workspace_id, name=request.get("name"))
        )

    @app.get("/api/v1/workspaces/{workspace_id}")
    def workspace_get(workspace_id: str) -> dict[str, Any]:
        """Show one workspace by id."""
        return application_data(runtime.application.get_workspace(workspace_id))

    @app.delete("/api/v1/workspaces/{workspace_id}")
    def workspace_remove(
        workspace_id: str, request: dict[str, Any] | None = None
    ) -> dict[str, Any]:
        """Delete a workspace after confirmation."""
        return application_data(
            runtime.application.delete_workspace(
                workspace_id, confirm=(request or {}).get("confirm")
            )
        )

    # ---- Paper endpoints --------------------------------------------------

    @app.get("/api/v1/workspaces/{workspace_id}/papers")
    def paper_list(workspace_id: str) -> Any:
        """List papers in a workspace."""
        return service_data(runtime.service("paper_rag").list_papers(workspace_id))

    @app.post("/api/v1/workspaces/{workspace_id}/papers")
    def paper_create(
        workspace_id: str, request: dict[str, Any]
    ) -> dict[str, Any]:
        """Import a paper into a workspace."""
        source_path = request.get("source_path", "")
        if not source_path:
            return web_error("No source_path provided", 400)
        return service_data(
            runtime.service("paper_rag").import_paper(
                workspace_id,
                source_path,
                metadata=request.get("metadata"),
                enrich=_request_flag(request, "enrich"),
                confirm_enrich=_request_flag(request, "confirm_enrich"),
            )
        )

    @app.post("/api/v1/workspaces/{workspace_id}/papers/import-online")
    def paper_import_online(
        workspace_id: str, request: dict[str, Any]
    ) -> dict[str, Any]:
        """Import a selected online record as a managed Markdown paper."""
        source = str(request.get("source") or "")
        external_id = str(request.get("external_id") or "")
        if not source or not external_id:
            return web_error("source and external_id are required", 400)
        return service_data(
            runtime.service("paper_rag").import_online(
                workspace_id, source, external_id
            )
        )

    @app.get("/api/v1/workspaces/{workspace_id}/papers/{paper_id}")
    def paper_get(
        workspace_id: str, paper_id: str,
        instance: str | None = Header(default=None, alias="X-Workspace-Instance"),
    ) -> dict[str, Any]:
        """Show one paper by id."""
        return service_data(
            runtime.service("paper_rag").show_paper(workspace_id, paper_id, instance=instance)
        )

    @app.get("/api/v1/workspaces/{workspace_id}/papers/{paper_id}/pages/{page}")
    def read_page(
        workspace_id: str, paper_id: str, page: int,
        instance: str | None = Header(default=None, alias="X-Workspace-Instance"),
    ) -> Any:
        result = runtime.service("paper_rag").read_page(workspace_id, paper_id, page, instance=instance)
        if not result.ok:
            return service_data(result)
        source = result.data
        return {"paper_id": paper_id, "page": page, "pages": source.pages, "text": source.text}

    @app.post("/api/v1/workspaces/{workspace_id}/papers/{paper_id}/find")
    async def find_in_paper(
        workspace_id: str, paper_id: str, request: dict[str, Any], connection: Request,
        instance: str = Header(alias="X-Workspace-Instance"),
    ) -> Any:
        if set(request) != {"query"} or not isinstance(request["query"], str):
            raise APIError(400, "invalid_query", "请输入查找内容。")
        result = await _until_disconnect(
            connection, runtime.service("paper_rag").find_in_paper,
            workspace_id, paper_id, request["query"], instance=instance,
        )
        return service_data(result)

    @app.post("/api/v1/workspaces/{workspace_id}/papers/{paper_id}/ask")
    async def ask_paper(
        workspace_id: str, paper_id: str, request: dict[str, Any], connection: Request,
        instance: str | None = Header(default=None, alias="X-Workspace-Instance"),
        accept: str = Header(default="", alias="Accept"),
    ) -> Any:
        if "conversation" in request and accept.strip().lower() == NDJSON:
            return stream_reader(lambda progress, cancelled: _answer_paper(
                workspace_id, paper_id, request, instance, progress, cancelled,
            ))
        return await _until_disconnect(connection, _answer_paper, workspace_id, paper_id, request, instance)

    def _answer_paper(
        workspace_id: str, paper_id: str, request: dict[str, Any], instance: str | None,
        progress: Progress | None = None, cancelled: Callable[[], bool] | None = None,
    ) -> Any:
        options = _conversation_options(request, instance)
        if options:
            if request.get("agent_mode") not in (None, "single", "multi"):
                raise APIError(400, "invalid_agent_mode", "无效的 Agent 模式。")
            options["agent_mode"] = request.get("agent_mode")
            request = {k: v for k, v in request.items() if k not in options or k == "instance"}
            options["cancelled"] = cancelled
        try:
            question = PaperQuestion.parse(request)
        except ValueError as exc:
            raise APIError(400, "invalid_paper_request", str(exc)) from exc
        if progress is not None:
            progress({"kind": "status", "stage": "retrieving"})
            options["progress_callback"] = progress
        result = runtime.service("paper_rag").read_page(
            workspace_id, paper_id, question.page, instance=instance
        )
        if not result.ok:
            if progress is not None:
                code = result.error.code if result.error else "paper_unavailable"
                raise APIError(422, code, "无法读取本页，请重新打开论文。")
            return service_data(result)
        if question.selection not in result.data.text:
            raise APIError(400, "invalid_selection", "选文与当前页不符，请重新选择。")
        if not result.data.text.strip():
            raise APIError(422, "empty_page", "本页没有可提取的文字，请换页或导入可搜索的文件。")
        return runtime.execute_reader(result.data, question, **options)

    @app.patch("/api/v1/workspaces/{workspace_id}/papers/{paper_id}")
    def paper_update(
        workspace_id: str, paper_id: str, request: dict[str, Any]
    ) -> dict[str, Any]:
        """Edit paper metadata."""
        metadata = request.get("metadata", {})
        return service_data(
            runtime.service("paper_rag").edit_metadata(workspace_id, paper_id, metadata)
        )

    @app.delete("/api/v1/workspaces/{workspace_id}/papers/{paper_id}")
    def paper_delete(
        workspace_id: str, paper_id: str, request: dict[str, Any]
    ) -> dict[str, Any]:
        """Delete a paper and its local RAG records after confirmation."""
        return service_data(
            runtime.service("paper_rag").delete_paper(
                workspace_id,
                paper_id,
                confirm=request.get("confirm", ""),
            )
        )

    @app.post("/api/v1/workspaces/{workspace_id}/papers/{paper_id}/enrich")
    def paper_enrich(
        workspace_id: str, paper_id: str, request: dict[str, Any]
    ) -> dict[str, Any]:
        """Enrich a paper with LLM-extracted metadata."""
        return service_data(
            runtime.service("paper_rag").enrich_metadata(
                workspace_id,
                paper_id,
                confirm=_request_flag(request, "confirm_enrich"),
            )
        )


def register_experience_tool_routes(app: Any, runtime: WebRuntime) -> None:
    # ---- Experience endpoints ---------------------------------------------

    @app.get("/api/v1/workspaces/{workspace_id}/experiences")
    def experience_list(workspace_id: str, include_general: bool = False) -> Any:
        """List experiences in a workspace."""
        return service_data(
            runtime.service("experience_evolution").list_experiences(
                workspace_id, include_general=include_general
            )
        )

    @app.post("/api/v1/workspaces/{workspace_id}/experiences")
    def experience_create(
        workspace_id: str, request: dict[str, Any]
    ) -> dict[str, Any]:
        """Add a new experience."""
        scope = request.get("scope", "")
        title = request.get("title", "")
        summary = request.get("summary", "")
        if not all([scope, title, summary]):
            return web_error("scope, title, and summary are required", 400)
        return service_data(
            runtime.service("experience_evolution").add_experience(
                workspace_id,
                scope,
                title,
                summary,
                tags=request.get("tags"),
                confirm=_request_flag(request, "confirm", default=scope == "workspace"),
            )
        )

    @app.get("/api/v1/workspaces/{workspace_id}/experiences/{experience_id}")
    def experience_get(workspace_id: str, experience_id: str) -> dict[str, Any]:
        """View one experience by id."""
        return service_data(
            runtime.service("experience_evolution").view_experience(
                experience_id, workspace_id
            )
        )

    @app.post("/api/v1/workspaces/{workspace_id}/experiences/suggest")
    def experience_suggest(
        workspace_id: str, request: dict[str, Any]
    ) -> dict[str, Any]:
        """Suggest a safe scope and tags before persisting an experience."""
        summary = str(request.get("summary") or "").strip()
        if not summary:
            return web_error("请填写经验摘要。", 400, code="summary_required")
        return service_data(
            runtime.service("experience_evolution").suggest_experience(
                workspace_id,
                summary,
                title=request.get("title"),
                tags=request.get("tags"),
            )
        )

    @app.patch("/api/v1/workspaces/{workspace_id}/experiences/{experience_id}")
    def experience_update(
        workspace_id: str, experience_id: str, request: dict[str, Any]
    ) -> dict[str, Any]:
        """Edit one experience without exposing its backing file."""
        scope = str(request.get("scope") or "").strip()
        if not scope:
            return web_error("请选择经验范围。", 400, code="scope_required")
        return service_data(
            runtime.service("experience_evolution").edit_experience(
                experience_id,
                workspace_id,
                scope,
                title=request.get("title"),
                summary=request.get("summary"),
                tags=request.get("tags"),
            )
        )

    @app.post("/api/v1/workspaces/{workspace_id}/experiences/export")
    def experience_export(
        workspace_id: str, request: dict[str, Any]
    ) -> dict[str, Any]:
        """Export experiences to managed data storage and return JSON metadata."""
        export_format = str(request.get("format") or "json").strip().lower()
        if export_format not in {"json", "md"}:
            return web_error(
                "导出格式必须是 json 或 md。",
                400,
                code="invalid_experience_export_format",
            )
        output_path = (
            runtime.data_root
            / "exports"
            / f"{workspace_id}-experiences.{export_format}"
        )
        result = runtime.service("experience_evolution").export_experiences(
            workspace_id,
            export_format,
            include_general=_request_flag(request, "include_general"),
            path=output_path,
        )
        if not result.ok:
            return service_data(result)
        return {
            "status": "exported",
            "format": export_format,
            "path": str(output_path),
            "size_bytes": output_path.stat().st_size,
        }

    @app.delete("/api/v1/workspaces/{workspace_id}/experiences/{experience_id}")
    def experience_remove(
        workspace_id: str, experience_id: str, request: dict[str, Any]
    ) -> dict[str, Any]:
        """Delete one experience after confirmation."""
        scope = request.get("scope", "")
        if not scope:
            return web_error("scope is required", 400)
        return service_data(
            runtime.service("experience_evolution").delete_experience(
                experience_id, workspace_id, scope, confirm=request.get("confirm", "")
            )
        )

    # ---- Tool endpoints ---------------------------------------------------

    @app.get("/api/v1/workspaces/{workspace_id}/tools")
    def tool_list(workspace_id: str, language: str | None = None) -> Any:
        """List tools in a workspace."""
        return service_data(
            runtime.service("experiment_tool").list_tools(
                workspace_id, language=language
            )
        )

    @app.post("/api/v1/workspaces/{workspace_id}/tools")
    def tool_create(workspace_id: str, request: dict[str, Any]) -> dict[str, Any]:
        """Add tools to a workspace."""
        return service_data(
            runtime.service("experiment_tool").import_tools(
                workspace_id,
                request.get("selections"),
                language=request.get("language"),
                overwrite=_request_flag(request, "overwrite"),
            )
        )

    @app.post("/api/v1/workspaces/{workspace_id}/tools/initialize")
    def tool_initialize(workspace_id: str) -> dict[str, Any]:
        """Create the workspace tool layout."""
        return service_data(
            runtime.service("experiment_tool").initialize_tools(workspace_id)
        )

    @app.get("/api/v1/workspaces/{workspace_id}/tools/{language}/{tool_id}")
    def tool_get(
        workspace_id: str, language: str, tool_id: str
    ) -> dict[str, Any]:
        """Show one tool using safe service data."""
        return service_data(
            runtime.service("experiment_tool").show_tool(
                workspace_id, language, tool_id
            )
        )

    @app.post("/api/v1/workspaces/{workspace_id}/tools/{language}/{tool_id}/prepare")
    def tool_prepare(
        workspace_id: str, language: str, tool_id: str, request: dict[str, Any]
    ) -> dict[str, Any]:
        """Validate and prepare a tool invocation."""
        if request.keys() - {"dry_run", "input_path", "output_path", "parameters"}:
            return web_error("Unknown tool preparation option", 422, code="tool_error")
        return service_data(
            runtime.service("experiment_tool").prepare_tool(
                workspace_id,
                language,
                tool_id,
                dry_run=_request_flag(request, "dry_run"),
                input_path=request.get("input_path"),
                output_path=request.get("output_path"),
                parameters=request.get("parameters"),
            )
        )

    @app.get("/api/v1/tools/scan")
    def tool_scan(language: str | None = None) -> Any:
        """Scan for available tools."""
        return service_data(runtime.service("experiment_tool").scan_tools(language))

    # ---- LLM endpoints ---------------------------------------------------


def register_llm_permission_routes(app: Any, runtime: WebRuntime) -> None:

    @app.get("/api/v1/settings")
    def settings_get() -> Any:
        """Return all persistent settings through one discoverable endpoint."""
        return service_data(
            runtime.service("permission_log_system").settings()
        )

    @app.post("/api/v1/settings/application-log")
    def settings_application_log(
        request: dict[str, Any],
    ) -> Any:
        """Update the total historical application-log size limit."""
        value = request.get("max_total_bytes")
        if isinstance(value, bool) or not isinstance(value, int):
            return web_error("max_total_bytes must be an integer", 400)
        return service_data(
            runtime.service(
                "permission_log_system"
            ).set_application_log_limit(value)
        )

    @app.get("/api/v1/llm/current")
    def llm_current() -> dict[str, Any]:
        return current_model(runtime.chat_config())

    @app.get("/api/v1/llm/providers")
    def llm_providers() -> Any:
        """List configured LLM providers."""
        return llm_provider_list_response(
            service_data(runtime.service("llm").list_providers())
        )

    @app.post("/api/v1/llm/providers")
    def llm_provider_create(request: dict[str, Any]) -> dict[str, Any]:
        """Add or update one LLM provider."""
        provider = request.get("provider") or request.get("name") or ""
        if not isinstance(provider, str) or not provider.strip():
            return web_error("No provider specified", 400)
        values = {
            key: request[key]
            for key in (
                "api_format",
                "base_url",
                "baseURL",
                "api_key",
                "api_key_env",
                "model",
                "timeout",
                "temperature",
                "max_tokens",
                "top_p",
                "headers",
            )
            if request.get(key) is not None
        }
        return service_data(
            runtime.service("llm").save_provider(
                provider,
                values,
                set_current=_request_flag(request, "set_current"),
                clear_api_key=_request_flag(request, "clear_api_key"),
            )
        )

    @app.get("/api/v1/llm/providers/{name}")
    def llm_provider_get(name: str) -> dict[str, Any]:
        """Show one LLM provider."""
        return service_data(runtime.service("llm").show_provider(name, include_status=True))

    @app.delete("/api/v1/llm/providers/{name}")
    def llm_provider_delete(name: str) -> dict[str, Any]:
        """Delete one configured provider."""
        return service_data(runtime.service("llm").delete_provider(name))

    @app.post("/api/v1/llm/switch")
    def llm_switch(request: dict[str, Any]) -> dict[str, Any]:
        """Switch the active LLM provider."""
        provider = request.get("provider", "")
        if not isinstance(provider, str) or not provider.strip():
            return web_error("No provider specified", 400)
        return service_data(runtime.service("llm").switch_provider(provider))

    # ---- Permission endpoints ---------------------------------------------

    @app.get("/api/v1/permissions")
    def permission_status() -> dict[str, Any]:
        """Show current permission status."""
        return service_data(
            runtime.service("permission_log_system").permission_status()
        )

    @app.post("/api/v1/permissions/mode")
    def permission_set_mode(request: dict[str, Any]) -> dict[str, Any]:
        """Set the permission mode."""
        mode = request.get("mode", "")
        if not mode:
            return web_error("No mode specified", 400)
        return service_data(
            runtime.service("permission_log_system").set_permission_mode(
                mode, explicit_confirmation=_request_flag(request, "confirm_full")
            )
        )

    @app.post("/api/v1/permissions/authorize")
    def permission_authorize(request: dict[str, Any]) -> dict[str, Any]:
        """Authorize an external path."""
        path = request.get("path", "")
        if not path:
            return web_error("No path specified", 400)
        return service_data(
            runtime.service("permission_log_system").authorize_directory(path)
        )

    @app.post("/api/v1/permissions/revoke")
    def permission_revoke(request: dict[str, Any]) -> dict[str, Any]:
        """Revoke an authorized external path."""
        path = request.get("path", "")
        if not path:
            return web_error("No path specified", 400)
        return service_data(
            runtime.service("permission_log_system").revoke_directory(path)
        )

    @app.post("/api/v1/permissions/check")
    def permission_check(request: dict[str, Any]) -> dict[str, Any]:
        """Check whether the current mode allows one path operation."""
        path = request.get("path", "")
        if not path:
            return web_error("No path specified", 400)
        return service_data(
            runtime.service("permission_log_system").access_decision(
                path, str(request.get("operation") or "read")
            )
        )


def register_multi_agent_routes(app: Any, runtime: WebRuntime) -> None:
    @app.get("/api/v1/multi-agent")
    def multi_agent_status() -> Any:
        return service_data(
            runtime.service("permission_log_system").multi_agent_status()
        )

    @app.post("/api/v1/multi-agent")
    def multi_agent_set(request: dict[str, Any]) -> Any:
        enabled = request.get("enabled")
        if not isinstance(enabled, bool):
            return web_error("enabled must be a boolean", 400)
        return service_data(
            runtime.service("permission_log_system").set_multi_agent_enabled(enabled)
        )


def register_log_experiment_routes(app: Any, runtime: WebRuntime) -> None:
    # ---- Log endpoints ----------------------------------------------------

    @app.get("/api/v1/logs")
    def log_list(names_only: bool = False) -> Any:
        """List available logs."""
        return service_data(runtime.service("permission_log_system").list_logs(names_only=names_only))

    @app.get("/api/v1/logs/{name}")
    def log_get(name: str) -> dict[str, Any]:
        """Show one log by name."""
        return service_data(runtime.service("permission_log_system").show_log(name))

    @app.post("/api/v1/logs")
    def log_create(request: dict[str, Any]) -> dict[str, Any]:
        """Write a log entry."""
        message = request.get("message", "")
        if not message:
            return web_error("No message provided", 400)
        return service_data(
            runtime.service("permission_log_system").write_log(
                message, session_id=request.get("session_id")
            )
        )

    # ---- Experiment endpoints ---------------------------------------------

    @app.get("/api/v1/experiments")
    def experiment_list(session_file: str | None = None) -> Any:
        """List protocols or show one persisted experiment session in full."""
        try:
            if session_file:
                path = experiment_session_path(
                    session_file, runtime.project_root, runtime.data_root
                )
                return service_data(
                    runtime.service("experiment_tool").show_experiment(path)
                )
            return service_data(runtime.service("experiment_tool").list_experiments())
        except ValueError as exc:
            return web_error(str(exc), 400)

    @app.get("/api/v1/experiments/context")
    def experiment_context(protocol: str | None = None) -> dict[str, Any]:
        """Return the selected protocol context used by the model."""
        return service_data(
            runtime.service("experiment_tool").experiment_context(protocol)
        )

    @app.post("/api/v1/experiments/configs")
    def experiment_config_create(request: dict[str, Any]) -> dict[str, Any]:
        """Create a reviewed experiment configuration."""
        return service_data(
            runtime.service("experiment_tool").add_experiment_config(
                instruction=request.get("instruction"),
                config=request.get("config"),
                filename=request.get("filename"),
                overwrite=_request_flag(request, "overwrite"),
            )
        )

    @app.post("/api/v1/experiments")
    def experiment_create(request: dict[str, Any]) -> dict[str, Any]:
        """Start a new experiment."""
        protocol = request.get("protocol", "")
        if not protocol:
            return web_error("No protocol specified", 400)
        return service_data(
            runtime.service("experiment_tool").start_experiment(
                protocol, session_id=request.get("session_id")
            )
        )

    @app.post("/api/v1/experiments/{session_file}/submit")
    def experiment_submit(
        session_file: str, request: dict[str, Any]
    ) -> dict[str, Any]:
        """Submit data for an experiment step."""
        step_id = request.get("step_id", "")
        input_json = request.get("input_json", "")
        if not all([step_id, input_json]):
            return web_error("step_id and input_json are required", 400)
        try:
            path = experiment_session_path(
                session_file, runtime.project_root, runtime.data_root
            )
        except ValueError as exc:
            return web_error(str(exc), 400)
        return service_data(
            runtime.service("experiment_tool").submit_experiment(
                path,
                step_id,
                input_json,
                calculate=_request_flag(request, "calculate"),
            )
        )


def register_agent_evolution_routes(app: Any, runtime: WebRuntime) -> None:
    # ---- Dialog history endpoints ----------------------------------------

    @app.get("/api/v1/workspaces/{workspace_id}/dialog-history")
    def dialog_history_list(workspace_id: str) -> Any:
        """List redacted dialog history summary events for a workspace."""
        return service_data(
            runtime.service("agent_harness").list_dialog_events(workspace_id)
        )

    # ---- Self Evolution endpoints ----------------------------------------

    @app.get("/api/v1/self-evolution")
    def self_evolution_list() -> Any:
        """List self evolution artifacts."""
        return service_data(
            runtime.service("experience_evolution").list_evolution_artifacts()
        )

    @app.post("/api/v1/self-evolution/generate")
    def self_evolution_generate(request: dict[str, Any]) -> dict[str, Any]:
        """Generate a self evolution artifact."""
        instruction = request.get("instruction", "")
        artifact_type = request.get("type", "markdown")
        if not instruction:
            return web_error("instruction is required", 400)
        return service_data(
            runtime.service("experience_evolution").recommend_evolution(
                instruction,
                artifact_type=artifact_type,
                workspace_id=request.get("workspace_id"),
                source={"kind": "manual"},
            )
        )

    @app.post("/api/v1/self-evolution/{artifact_id}/confirm")
    def self_evolution_confirm(artifact_id: str) -> dict[str, Any]:
        """Confirm and generate one queued recommendation."""
        return service_data(
            runtime.service("experience_evolution").confirm_evolution(artifact_id)
        )

    @app.get("/api/v1/self-evolution/{artifact_id}")
    def self_evolution_get(artifact_id: str) -> dict[str, Any]:
        """View one self evolution artifact."""
        return service_data(
            runtime.service("experience_evolution").get_evolution_artifact(artifact_id)
        )

    @app.delete("/api/v1/self-evolution/{artifact_id}")
    def self_evolution_delete(artifact_id: str) -> dict[str, Any]:
        """Delete one self evolution artifact."""
        return service_data(
            runtime.service("experience_evolution").delete_evolution_artifact(
                artifact_id
            )
        )


def register_diagnostic_routes(app: Any, runtime: WebRuntime) -> None:
    # ---- Diagnose endpoints ----------------------------------------------

    def checked_at() -> str:
        return datetime.now().astimezone().isoformat(timespec="milliseconds")

    @app.get("/api/v1/diagnose")
    def diagnose_all() -> Any:
        """Get all diagnostics."""
        return service_data(
            runtime.service("permission_log_system").system_diagnostics()
        )

    @app.get("/api/v1/diagnose/all")
    def diagnose_all_compat() -> Any:
        """Compatibility alias for full diagnostics."""
        return diagnose_all()

    @app.get("/api/v1/diagnose/config")
    def diagnose_config() -> Any:
        """Get config diagnostics."""
        result = runtime.service("permission_log_system").system_diagnostics()
        if not result.ok:
            return service_data(result)
        data = dict(result.data.get("config", {}))
        data["path"] = data.get("config_path", "")
        data["ok"] = bool(data.get("exists")) and not bool(data.get("load_error"))
        data["status"] = (
            "ready"
            if data["ok"]
            else ("invalid" if data.get("load_error") else "missing")
        )
        data["checked_at"] = checked_at()
        return data

    @app.get("/api/v1/diagnose/llm")
    def diagnose_llm() -> Any:
        """Get LLM diagnostics."""
        result = runtime.service("permission_log_system").system_diagnostics()
        if not result.ok:
            return service_data(result)
        data = dict(result.data.get("llm", {}))
        data["status"] = "ready" if data.get("ok") else "incomplete"
        data["checked_at"] = checked_at()
        return data

    @app.get("/api/v1/diagnose/install")
    def diagnose_install() -> Any:
        """Get install diagnostics."""
        result = runtime.service("permission_log_system").system_diagnostics()
        if not result.ok:
            return service_data(result)
        project_root = (
            Path(runtime.application.paths.project_root)
            if runtime.application is not None
            else Path(runtime.project_root or runtime.data_root.parent)
        ).resolve()
        resource_root = Path(runtime.resource_root or project_root).resolve()
        data_root = Path(runtime.data_root).resolve()
        install_record = data_root / "install-record.json"
        frozen = bool(getattr(sys, "frozen", False))
        executable = Path(sys.executable).resolve()
        source_checkout = (resource_root / ".git").is_dir()
        checks = {
            "entrypoints": {
                "ok": (frozen and executable.is_file())
                or (
                    (resource_root / "cli_entry.py").is_file()
                    and (resource_root / "gui_entry.py").is_file()
                ),
                "label": "CLI 与 GUI 启动入口",
                "detail": str(executable if frozen else resource_root),
            },
            "runtime": {
                "ok": bool(
                    result.data.get("required_runtime", {})
                    .get("harness", {})
                    .get("healthy")
                )
                and bool(
                    result.data.get("required_runtime", {})
                    .get("rag", {})
                    .get("healthy")
                ),
                "label": "必需运行时",
                "detail": "Harness + RAG",
            },
            "data_root": {
                "ok": data_root.is_dir() and os.access(data_root, os.W_OK),
                "label": "用户数据目录",
                "detail": str(data_root),
            },
            "installation": {
                "ok": frozen or install_record.is_file() or source_checkout,
                "label": "安装记录或源码工作区",
                "detail": (
                    "standalone executable"
                    if frozen
                    else (
                        str(install_record)
                        if install_record.is_file()
                        else ("source checkout" if source_checkout else "not found")
                    )
                ),
            },
        }
        return {
            "audit": result.data.get("audit", {}),
            "database": result.data.get("database", {}),
            "log_storage": result.data.get("log_storage", {}),
            "required_runtime": result.data.get("required_runtime", {}),
            "mode": (
                "release"
                if frozen or install_record.is_file()
                else ("source" if source_checkout else "unknown")
            ),
            "checks": checks,
            "ok": all(bool(item["ok"]) for item in checks.values()),
            "checked_at": checked_at(),
        }


    @app.post("/api/v1/shutdown")
    async def shutdown() -> Any:
        """Request shutdown only when the embedding server supplied a controller."""
        if runtime.shutdown_callback is None:
            return web_error(
                "Server shutdown is not available in this runtime",
                503,
                code="shutdown_unavailable",
            )
        runtime.shutdown_callback()
        return {"status": "closing", "message": "Server shutdown requested"}


def register_websocket_routes(app: Any, runtime: WebRuntime) -> None:
    # ---- WebSocket chat --------------------------------------------------

    @app.websocket("/ws/chat")
    async def websocket_chat(websocket: WebSocket) -> None:
        """Send public progress and the final answer in order."""
        await websocket.accept()
        if runtime.auth_token is not None:
            auth_frame = await websocket.receive()
            if auth_frame["type"] == "websocket.disconnect":
                return
            try:
                auth_message = json.loads(auth_frame.get("text") or "")
            except (ValueError, RecursionError):
                auth_message = {}
            if not isinstance(auth_message, dict):
                auth_message = {}
            supplied_token = auth_message.get("token", "")
            if (auth_message.get("type") != "auth"
                    or not isinstance(supplied_token, str) or not supplied_token):
                await websocket.send_json(
                    {
                        "type": "error",
                        "code": "authentication_required",
                        "content": "WebSocket authentication is required",
                    }
                )
                await websocket.close(code=1008)
                return
            from core.web.security import verify_token

            if not verify_token(supplied_token, runtime.auth_token):
                await websocket.send_json(
                    {
                        "type": "error",
                        "code": "invalid_authentication",
                        "content": "WebSocket authentication failed",
                    }
                )
                await websocket.close(code=1008)
                return
            await websocket.send_json({"type": "auth_ok"})
        logger.info("WebSocket client connected")

        # Keep reading disconnects even when more questions arrive mid-answer.
        pending: deque[Message] = deque(maxlen=8)
        incoming = asyncio.create_task(websocket.receive())
        try:
            while True:
                if pending:
                    frame = pending.popleft()
                else:
                    frame = await incoming
                    if frame["type"] == "websocket.disconnect":
                        return
                    incoming = asyncio.create_task(websocket.receive())
                raw = frame.get("text")
                if not isinstance(raw, str):
                    await websocket.send_json({"type": "error", "content": "仅支持文本消息。"})
                    continue
                try:
                    data = json.loads(raw)
                except json.JSONDecodeError:
                    data = {"message": raw}
                except (ValueError, RecursionError):
                    await websocket.send_json({"type": "error", "content": "无效的消息格式。"})
                    continue

                if not isinstance(data, dict):
                    await websocket.send_json({"type": "error", "content": "No message provided"})
                    continue
                message = data.get("message", "")
                workspace_id = data.get("workspace_id")
                if workspace_id is not None and not isinstance(workspace_id, str):
                    await websocket.send_json({"type": "error", "content": "无效的工作区。"})
                    continue
                workspace_id = workspace_id or None
                agent_mode = data.get("agent_mode")
                if agent_mode not in (None, "single", "multi"):
                    await websocket.send_json({"type": "error", "content": "无效的 Agent 模式。"})
                    continue
                if not isinstance(message, str) or not message.strip():
                    await websocket.send_json(
                        {"type": "error", "content": "No message provided"}
                    )
                    continue

                stopped = Event()

                async def _stream_result() -> None:
                    loop = asyncio.get_running_loop()

                    stream = ChatProgress()

                    def progress_callback(info: dict[str, Any]) -> None:
                        if stopped.is_set():
                            raise APIError(499, "cancelled", "请求已取消。")
                        progress = stream.take(info)
                        if progress is None:
                            return
                        # Keep progress and terminal frames in order.
                        asyncio.run_coroutine_threadsafe(
                            websocket.send_json({"type": "progress", "data": progress}),
                            loop,
                        ).result(timeout=10)

                    try:
                        result = await asyncio.to_thread(
                            runtime.execute_chat_message,
                            message,
                            workspace_id=workspace_id,
                            agent_mode=agent_mode,
                            progress_callback=progress_callback,
                            cancelled=stopped.is_set,
                            **_conversation_options(data, data.get("workspace_instance")),
                        )
                        await websocket.send_json({"type": "result", "data": _chat_response(result)})
                    except APIError as exc:
                        await websocket.send_json({"type": "error", "code": exc.code, "content": exc.message})
                    except Exception:
                        logger.warning("WebSocket chat service failed")
                        await websocket.send_json(
                            {
                                "type": "error",
                                "content": "Chat service is temporarily unavailable; please retry.",
                            }
                        )

                reply = asyncio.create_task(_stream_result())
                try:
                    while not reply.done():
                        await asyncio.wait((incoming, reply), return_when=asyncio.FIRST_COMPLETED)
                        if incoming.done():
                            next_frame = incoming.result()
                            if next_frame["type"] == "websocket.disconnect":
                                return
                            if len(pending) == pending.maxlen:
                                stopped.set()
                                await websocket.close(code=1013, reason="消息队列已满，请稍后重试。")
                                return
                            pending.append(next_frame)
                            incoming = asyncio.create_task(websocket.receive())
                    reply.result()
                finally:
                    stopped.set()
                    await _stop_task(reply)

        except Exception as exc:
            logger.info("WebSocket disconnected: %s", exc)
        finally:
            await _stop_task(incoming)


def register_static_routes(app: Any, runtime: WebRuntime) -> None:
    from fastapi.responses import HTMLResponse
    from fastapi.staticfiles import StaticFiles
    from core.web.desktop import frontend_directory

    # ---- Static files & index --------------------------------------------

    frontend_dir = frontend_directory()
    if frontend_dir.is_dir():
        app.mount("/static", StaticFiles(directory=str(frontend_dir)), name="static")

        @app.get("/", response_class=HTMLResponse)
        def index() -> str:
            """Serve the frontend index page."""
            index_file = frontend_dir / "index.html"
            if index_file.exists():
                html = index_file.read_text(encoding="utf-8")
                if getattr(app.state, "desktop_appearance", False):
                    html = html.replace("<html ", '<html data-desktop="true" ', 1)
                return html
            return "<h1>SuperMedicine Web</h1><p>Frontend not found.</p>"
