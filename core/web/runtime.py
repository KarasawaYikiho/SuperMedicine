"""Shared runtime helpers for Web route adapters."""

from __future__ import annotations

from collections import OrderedDict
from hashlib import sha256
import json
from pathlib import Path
import logging
from threading import Lock
from typing import Any, Callable, Iterable

from core.config_center import ConfigCenter
from core.conversation import ContextStore
from core.paper_import.reader import PaperPage, PaperQuestion
from core.services import ServiceResult
from core.web.conversation import ChatContext, output_credentials, protect_answer, protect_progress
from core.web.errors import APIError
from permission.redaction import redact_sensitive

logger = logging.getLogger(__name__)


def web_error(message: str, status_code: int, *, code: str | None = None) -> Any:
    """Return the shared public error envelope without leaking server failures."""
    from core.web.errors import APIError, api_error_response

    codes = {
        "No message provided": "message_required",
        "No workspace id provided": "workspace_id_required",
        "No source_path provided": "source_path_required",
        "scope, title, and summary are required": "experience_fields_required",
        "scope is required": "experience_scope_required",
        "No provider specified": "provider_required",
        "No mode specified": "permission_mode_required",
        "No path specified": "path_required",
        "No protocol specified": "protocol_required",
        "step_id and input_json are required": "experiment_step_input_required",
        "instruction is required": "invalid_self_evolution_request",
        "source and external_id are required": "online_paper_fields_required",
        "agent_mode must be 'single' or 'multi'": "invalid_agent_mode",
        "enabled must be a boolean": "invalid_multi_agent_state",
    }
    if status_code >= 500 and code != "shutdown_unavailable":
        return api_error_response(
            APIError(
                status_code,
                code or "internal_error",
                "系统暂时无法完成请求，请稍后重试。",
            )
        )
    return api_error_response(
        APIError(status_code, code or codes.get(message, "request_error"), message)
    )


def service_data(result: ServiceResult[Any]) -> Any:
    """Return legacy data on success and stable HTTP semantics on failure."""
    if result.ok:
        return result.data
    error = result.error
    code = error.code if error else "service_error"
    public_code = {
        "evolution_artifact_not_found": "artifact_not_found",
    }.get(code, code)
    status_code = {
        "invalid_workspace_id": 400,
        "invalid_log_session": 400,
        "message_required": 400,
        "confirmation_mismatch": 400,
        "full_access_confirmation_required": 400,
        "workspace_exists": 409,
        "stale_workspace": 409,
        "config_conflict": 409,
        "credential_change_required": 409,
        "workspace_not_found": 404,
        "permission_denied": 403,
        "required_file_missing": 500,
        "missing_provider": 400,
        "provider_not_found": 404,
        "missing_base_url": 422,
        "invalid_base_url": 422,
        "missing_api_key": 422,
        "missing_model": 422,
        "invalid_provider_options": 422,
        "incomplete_provider_config": 422,
        "paper_source_missing": 404,
        "paper_not_found": 404,
        "online_paper_unavailable": 503,
        "invalid_paper_request": 400,
        "unsupported_paper_format": 422,
        "invalid_tool_language": 422,
        "invalid_tool_id": 422,
        "invalid_tool_manifest": 422,
        "invalid_tool_candidate": 422,
        "tool_not_found": 404,
        "tool_error": 422,
        "experiment_error": 400,
        "experiment_session_not_found": 404,
        "experience_error": 400,
        "confirmation_required": 400,
        "evolution_artifact_not_found": 404,
        "invalid_artifact_id": 400,
        "system_error": 500,
        "agent_harness_error": 400,
    }.get(code, 500)
    # Tool exceptions can contain absolute filesystem paths or raw manifest
    # values. Only the stable error code and a public hint belong in HTTP.
    hints = {
        "tool_error": "工具参数或路径无效，请检查输入、输出和选项。",
        "invalid_tool_candidate": "无法导入该工具，请重新扫描并检查工具清单。",
        "invalid_tool_manifest": "工具清单不完整或无效。",
        "tool_not_found": "工作区中未找到指定工具。",
    }
    return web_error(
        hints.get(code, error.message if error else "Service failed"), status_code, code=public_code
    )


def llm_provider_list_response(result: Any) -> Any:
    """Expose the provider collection as the list consumed by the Web UI."""
    if not isinstance(result, dict):
        return result
    current = str(result.get("current_provider") or "")
    raw_providers = result.get("providers", {})
    provider_items: Iterable[tuple[str, Any]]
    if isinstance(raw_providers, dict):
        provider_items = raw_providers.items()
    elif isinstance(raw_providers, list):
        provider_items = (
            (str(item.get("provider") or item.get("name") or ""), item)
            for item in raw_providers
            if isinstance(item, dict)
        )
    else:
        provider_items = ()
    providers: list[dict[str, Any]] = []
    for name, values in provider_items:
        if not isinstance(values, dict):
            continue
        provider = dict(values)
        provider_name = str(provider.get("provider") or name)
        provider["provider"] = provider_name
        provider["current"] = provider_name == current
        providers.append(provider)
    return {**result, "providers": providers}


def experiment_session_path(
    session_file: str,
    project_root: str | Path | None = None,
    data_root: str | Path | None = None,
) -> Path:
    """Resolve a Web-selected experiment only inside managed storage."""
    root = Path(project_root or Path.cwd()).resolve()
    storage = (
        Path(data_root).resolve()
        if data_root is not None
        else (root / ".supermedicine").resolve()
    ) / "experiments"
    storage = storage.resolve()
    requested = Path(session_file)
    if requested.is_absolute():
        candidate = requested.resolve()
    elif requested.parts[:2] == (".supermedicine", "experiments"):
        candidate = (storage.joinpath(*requested.parts[2:])).resolve()
    else:
        candidate = (storage / requested).resolve()
    try:
        candidate.relative_to(storage)
    except ValueError as exc:
        raise ValueError("Experiment session file is outside managed storage") from exc
    if candidate.suffix.lower() != ".json":
        raise ValueError("Experiment session file must be JSON")
    return candidate


class WebRuntime:
    """Own lazily initialized process state used by HTTP and WebSocket routes."""

    def __init__(
        self,
        service_factories: dict[str, Callable[[Path], Any]],
        *,
        project_root: str | Path | None = None,
        resource_root: str | Path | None = None,
        application: Any = None,
        auth_token: str | None = None,
        shutdown_callback: Callable[[], None] | None = None,
    ) -> None:
        self._instances: dict[str, Any] = {}
        self._kernel_lock = Lock()
        self.context_store = ContextStore()
        self._reader_lock = Lock()
        self._reader_turns: OrderedDict[bytes, None] = OrderedDict()
        self._service_factories = service_factories
        self.project_root = Path(project_root).resolve() if project_root is not None else None
        self.resource_root = (
            Path(resource_root).resolve() if resource_root is not None else None
        )
        self.application = application
        self.data_root = (
            Path(application.paths.data_root).resolve()
            if application is not None and hasattr(application, "paths")
            else (
                (self.project_root or Path.cwd()) / ".supermedicine"
            ).resolve()
        )
        self.auth_token = auth_token
        self.shutdown_callback = shutdown_callback

    def service(self, name: str) -> Any:
        """Create a request-scoped application service from injected factories."""
        return self._service_factories[name](self.project_root or Path.cwd())

    def get_kernel(self) -> Any:
        # HTTP and WebSocket handlers run on executor threads; constructing
        # twice would orphan one kernel and its database handles at shutdown.
        with self._kernel_lock:
            if "kernel" not in self._instances:
                from core.kernel import Kernel
                from permission.policy import ensure_default_policy_in

                project_dir = self.project_root or Path.cwd()
                resource_dir = self.resource_root or project_dir
                config_path = (
                    self.application.paths.config_path
                    if self.application is not None
                    else project_dir / ".supermedicine" / "config.yaml"
                )
                policies_dir = config_path.parent / "policies"
                ensure_default_policy_in(policies_dir, source_root=resource_dir)
                self._instances["kernel"] = Kernel(
                    config_path=config_path,
                    plugins_dir=resource_dir / "plugins",
                    policies_dir=policies_dir,
                    project_root=project_dir,
                )
            return self._instances["kernel"]

    def close(self) -> None:
        """Release lazily created process resources during server shutdown."""
        self.context_store.clear()
        with self._kernel_lock:
            kernel = self._instances.pop("kernel", None)
            if kernel is not None:
                kernel.close()

    def workspace_context(self, workspace_id: str | None) -> dict[str, Any] | None:
        if not workspace_id:
            return None
        service = self.service("workspace")
        result = service.show(workspace_id)
        if not result.ok and result.error is not None:
            if result.error.code == "invalid_workspace_id":
                raise APIError(400, "invalid_workspace_id", "无效的工作区标识。")
            if result.error.code == "workspace_not_found":
                raise APIError(404, "workspace_not_found", "工作区不存在，请重新选择。")
        workspace = service.require_data(result)
        return {
            "id": workspace["id"],
            "path": workspace["path"],
            "metadata": workspace["metadata"],
        }

    def chat_config(self) -> ConfigCenter:
        config = ConfigCenter(
            self.application.paths.config_path if self.application is not None
            else self.data_root / "config.yaml"
        )
        if config.load_error:
            raise APIError(409, "config_conflict", "无法读取模型配置，请检查设置。")
        return config

    def update_context(
        self, *, workspace_id: str | None, conversation: dict[str, Any], action: str,
        paper_id: str | None = None, allow_remote: bool = False,
        expected_revision: str | None = None, instance: str | None = None,
        agent_mode: str | None = None,
        cancelled: Callable[[], bool] | None = None,
    ) -> dict[str, Any]:
        if (
            action not in ("compact", "clear") or agent_mode not in (None, "single", "multi")
            or (workspace_id is not None and not isinstance(workspace_id, str))
        ):
            raise APIError(400, "invalid_context", "请检查对话上下文参数。")
        ctx = ChatContext.open(
            self, conversation, self.workspace_context(workspace_id), paper_id=paper_id,
            allow_remote=allow_remote, expected_revision=expected_revision, instance=instance,
            action=action,
        )
        if action == "clear":
            self.context_store.clear(ctx.state.lineage)
            return {"status": "success"}
        ctx.cancelled = cancelled
        ctx.compress()
        return {"status": "success", "context": ctx.save()}

    def execute_reader(
        self, page: PaperPage, question: PaperQuestion, *,
        conversation: dict[str, Any] | None = None, allow_remote: bool = False,
        expected_revision: str | None = None, instance: str | None = None,
        agent_mode: str | None = None,
        progress_callback: Callable[[dict[str, Any]], None] | None = None,
        cancelled: Callable[[], bool] | None = None,
    ) -> dict[str, Any]:
        """Accept follow-ups only from answered turns of this same paper."""
        from core.web.presentation import public_chat_result

        def digest(user: str, answer: str) -> bytes:
            pair = [page.workspace_id, page.instance_id, page.paper_id, user.strip(), answer.strip()[:4000].strip()]
            return sha256(json.dumps(pair, ensure_ascii=False).encode("utf-8")).digest()

        with self._reader_lock:
            for previous, answer in zip(question.history[::2], question.history[1::2]):
                if digest(previous[1], answer[1]) not in self._reader_turns:
                    raise APIError(409, "stale_history", "对话已失效，请清空后重试。")
        workspace = self.workspace_context(page.workspace_id)
        if workspace is None or workspace["metadata"].get("instance_id") != page.instance_id:
            raise APIError(409, "stale_workspace", "工作区已更换，请重新打开论文。")
        params: dict[str, Any] = {"_workspace": workspace, "_reader": (page, question)}
        ctx = None
        if conversation is not None:
            if question.history:
                raise APIError(400, "invalid_context", "请通过对话标识继续提问。")
            ctx = ChatContext.open(
                self, conversation, workspace, paper_id=page.paper_id, instance=instance,
                allow_remote=allow_remote, expected_revision=expected_revision,
            )
            ctx.cancelled = cancelled
            params["_conversation"] = ctx.prompt()
        secrets = output_credentials(ctx, self.chat_config())
        result = self.get_kernel().execute_task(
            question.message,
            params=params,
            agent_id="delta",
            progress_callback=progress_callback,
            use_agent_chain=None if agent_mode is None else agent_mode == "multi",
        )
        protect_answer(result, secrets)
        if ctx is not None:
            ctx.complete(question.message, result, progress_callback)
            return public_chat_result(result)
        public = public_chat_result(result)
        if public["status"] == "success":
            key = digest(question.message, public["output"])
            with self._reader_lock:
                self._reader_turns[key] = None
                self._reader_turns.move_to_end(key)
                if len(self._reader_turns) > 256:
                    self._reader_turns.popitem(last=False)
        return public

    def execute_chat_message(
        self,
        message: str,
        *,
        workspace_id: str | None = None,
        agent_mode: str | None = None,
        progress_callback: Any = None,
        conversation: dict[str, Any] | None = None,
        allow_remote: bool = False,
        expected_revision: str | None = None,
        instance: str | None = None,
        cancelled: Callable[[], bool] | None = None,
    ) -> dict[str, Any]:
        project_dir = self.project_root or Path.cwd()
        kernel = self.get_kernel()
        workspace_context = self.workspace_context(workspace_id)
        params: dict[str, Any] | None = None
        if workspace_context is not None:
            workspace_id = str(workspace_context["id"])
            params = {"_workspace": workspace_context}
        # The cached Kernel reloads *inside* execute_task. Writing its old
        # snapshot here would undo provider and permission edits from other routes.
        ctx = None
        if conversation is not None:
            ctx = ChatContext.open(
                self, conversation, workspace_context, instance=instance,
                allow_remote=allow_remote, expected_revision=expected_revision,
            )
            ctx.cancelled = cancelled
            params = {**(params or {}), "_conversation": ctx.prompt()}
        config = self.chat_config()
        secrets = output_credentials(ctx, config)
        if progress_callback is not None:
            progress_callback = protect_progress(progress_callback, secrets, ctx)
        if config.get_runtime_state()["last_workspace_id"] != (workspace_id or ""):
            config.set_runtime_state_value("last_workspace_id", workspace_id or "", save=True)
        result = kernel.execute_task(
            message,
            params=params,
            progress_callback=progress_callback,
            use_agent_chain=None if agent_mode is None else agent_mode == "multi",
        )
        if cancelled and cancelled():
            raise APIError(499, "cancelled", "请求已取消。")
        protect_answer(result, secrets)
        if ctx is not None:
            ctx.complete(message, result, progress_callback)
        if workspace_context is not None:
            history = self.service("agent_harness")
            history_metadata = {
                "task_id": str(result.get("task_id") or result.get("run_id") or ""),
                "agent": str(result.get("agent") or "alpha"),
                "status": str(result.get("status") or "unknown"),
            }
            for event, summary in (
                ("user_message", f"已提交用户请求（{len(message)} 字符）"),
                (
                    "assistant_message",
                    "Agent 执行成功"
                    if result.get("status") == "success"
                    else f"Agent 执行结束：{result.get('status') or 'unknown'}",
                ),
            ):
                appended = history.append_dialog_event(
                    workspace_id,
                    event=event,
                    summary=summary,
                    metadata=history_metadata,
                )
                if not appended.ok:
                    logger.warning(
                        "Dialog history event was not persisted: %s",
                        appended.error.message
                        if appended.error is not None
                        else "unknown error",
                    )
        if result.get("status") == "success":
            from core.services import ExperienceEvolutionService

            safe_message = str(redact_sensitive(message[:500]))
            recommendation = ExperienceEvolutionService(
                project_dir,
                config_path=kernel._config_path,
            ).recommend_evolution(
                "复盘本次 Agent 执行并提炼可复用经验：" + safe_message,
                workspace_id=workspace_id,
                source={
                    "kind": "agent_discovery",
                    "agent": str(result.get("agent") or "alpha"),
                    "task_id": str(result.get("task_id") or ""),
                },
            )
            if not recommendation.ok:
                logger.warning(
                    "Self-evolution recommendation was not queued: %s",
                    recommendation.error.message
                    if recommendation.error is not None
                    else "unknown error",
                )
        if workspace_context is not None:
            metadata = result.setdefault("metadata", {})
            if isinstance(metadata, dict):
                metadata.setdefault("workspace", workspace_context)
                metadata.setdefault("workspace_id", workspace_id)
        return result
