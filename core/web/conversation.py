"""Validate a chat cursor and coordinate history updates outside Kernel results."""

from __future__ import annotations

from collections.abc import Callable
from dataclasses import dataclass, field
from pathlib import Path
from typing import TYPE_CHECKING, Any

from core.config_center import ConfigCenter
from core.conversation import ContextScope, ContextState, ContextView, PromptHistory, active_model, model_revision
from core.llm_output import visible_text
from core.llm_providers.config import LLMProviderConfig, is_credential_header, is_local_endpoint, validate_base_url
from core.paper_import.contracts import PaperImportError
from core.web.errors import APIError
from core.web.presentation import ChatProgress, clean_text, public_chat_result

if TYPE_CHECKING:
    from core.web.runtime import WebRuntime


def _credentials(model: LLMProviderConfig) -> tuple[str, ...]:
    values = [model.api_key]
    for name, value in model.headers.items():
        if is_credential_header(name):
            values.append(value)
            scheme, _, token = value.partition(" ")
            if scheme.lower() in ("basic", "bearer"):
                values.append(token.strip())
    return tuple(sorted({value for value in values if value}, key=len, reverse=True))


def _mask(text: str, secrets: tuple[str, ...]) -> str:
    for secret in secrets:
        text = text.replace(secret, "[REDACTED]")
    return text


def output_credentials(ctx: ChatContext | None, config: ConfigCenter) -> tuple[str, ...]:
    return ctx.secrets if ctx is not None else _credentials(active_model(config))


def protect_answer(result: dict[str, Any], secrets: tuple[str, ...]) -> None:
    if (
        isinstance(result.get("output"), str) and not result.get("plugin")
        and result.get("action") in (None, "llm.chat")
    ):
        result["output"] = _mask(clean_text(visible_text(result["output"])), secrets)


def protect_progress(
    callback: Callable[[dict[str, Any]], None], secrets: tuple[str, ...], ctx: ChatContext | None,
) -> Callable[[dict[str, Any]], None]:
    # Redact on complete lines. The public callback never sees a credential
    # split across transport chunks, private reasoning, or a plugin payload.
    stream = ChatProgress()

    def publish(info: dict[str, Any]) -> None:
        if ctx and ctx.cancelled and ctx.cancelled():
            raise APIError(499, "cancelled", "请求已取消。")
        event = stream.take(info)
        if event is not None and (ctx is None or ctx.current()):
            if event["kind"] == "assistant_delta":
                event["message"] = _mask(event["message"], secrets)
            callback(event)

    return publish


def current_model(config: ConfigCenter) -> dict[str, Any]:
    model = active_model(config)
    if config.load_error or not model.provider:
        raise APIError(400, "missing_provider", "请先配置可用的模型提供方。")
    try:
        endpoint = validate_base_url(model.base_url, model.api_format)
    except ValueError as exc:
        raise APIError(400, "invalid_base_url", "请检查模型服务地址。") from exc
    if model.validation_error():
        raise APIError(400, "missing_provider", "请先配置可用的模型提供方。")
    label = endpoint.replace(model.api_key, "[REDACTED]") if model.api_key else endpoint
    return {
        "provider": clean_text(model.provider), "model": clean_text(model.model),
        "base_url": clean_text(label), "revision": model_revision(config),
        "remote": not is_local_endpoint(endpoint),
    }


def _expired() -> APIError:
    return APIError(409, "context_expired", "对话上下文已失效，请开始新对话。")


@dataclass(slots=True)
class ChatContext:
    runtime: WebRuntime
    state: ContextState
    cursor: str
    budget: int
    auto: bool
    use_model: bool
    secrets: tuple[str, ...] = field(repr=False)
    cancelled: Callable[[], bool] | None = field(default=None, repr=False)

    @classmethod
    def open(
        cls, runtime: WebRuntime, conversation: dict[str, Any],
        workspace: dict[str, Any] | None, *, paper_id: str | None = None,
        instance: str | None = None, expected_revision: str | None = None,
        allow_remote: bool = False, action: str = "chat",
    ) -> ChatContext:
        invalid = APIError(400, "invalid_context", "请检查对话上下文参数。")
        if not isinstance(conversation, dict) or conversation.keys() - {"cursor", "budget", "auto"}:
            raise invalid
        cursor = conversation.get("cursor", "")
        auto = conversation.get("auto", True)
        budget = conversation.get("budget", 4096)
        if (
            not isinstance(cursor, str) or len(cursor) > 128 or not cursor.isascii()
            or type(budget) is not int or not 1024 <= budget <= 8192
            or type(auto) is not bool or type(allow_remote) is not bool
            or (expected_revision is not None and not isinstance(expected_revision, str))
            or (instance is not None and not isinstance(instance, str))
            or (paper_id is not None and (not isinstance(paper_id, str) or not paper_id or not workspace))
        ):
            raise invalid
        workspace_id = workspace["id"] if workspace else ""
        actual = workspace["metadata"].get("instance_id", "") if workspace else ""
        if instance is not None and instance != actual:
            raise APIError(409, "stale_workspace", "工作区已更换，请重新打开。")
        imported_at = ""
        updated_at = ""
        if paper_id:
            paper = runtime.service("paper_rag").show_paper(workspace_id, paper_id, instance=actual)
            if not paper.ok:
                raise _expired()
            imported_at = paper.data.get("imported_at") or ""
            updated_at = paper.data.get("updated_at") or ""
        config = runtime.chat_config()
        revision = model_revision(config)
        model = active_model(config)
        local = bool(model.provider and is_local_endpoint(model.base_url))
        use_model = bool(model.provider and (allow_remote or local))
        if action == "chat" and model.provider and not use_model:
            raise APIError(403, "remote_consent_required", "请先确认向当前模型发送对话。")
        if action != "clear" and (use_model or expected_revision is not None) and expected_revision != revision:
            raise APIError(409, "model_changed", "模型配置已更改，请重新确认。")
        scope = ContextScope(revision, workspace_id, actual, paper_id or "", imported_at, updated_at)
        state = runtime.context_store.export(cursor) if cursor else ContextState(scope)
        if state is None or state.scope != scope:
            raise _expired()
        ctx = cls(runtime, state, cursor, budget, auto, use_model, _credentials(model))
        if action == "chat" and state.used >= budget and not auto:
            raise APIError(409, "context_full", "上下文已满，请压缩或开始新对话。")
        return ctx

    def _clean(self, text: str) -> str:
        return _mask(clean_text(text), self.secrets)

    def current(self) -> bool:
        if self.cancelled and self.cancelled():
            return False
        return not self.cursor or self.runtime.context_store.export(self.cursor) is not None

    def prompt(self) -> PromptHistory:
        return PromptHistory(self.state.for_prompt(self.budget), self.current)

    def compress(self) -> None:
        if not self.state.recent:
            raise APIError(409, "context_empty", "暂无可压缩的对话。")

        def summarize(history: ContextState, limit: int) -> str:
            grant = PromptHistory(history, self.current)
            return self._clean(self.runtime.get_kernel().summarize_conversation(grant, limit))

        self.state = self.state.compact(self.budget, summarize if self.use_model else None)

    def save(self) -> ContextView:
        try:
            self.state.scope.verify(
                self.runtime.chat_config().config_path, self.runtime.project_root or Path.cwd(), None,
            )
        except (OSError, ValueError, PaperImportError) as exc:
            raise _expired() from exc
        if self.cancelled and self.cancelled():
            raise APIError(499, "cancelled", "请求已取消。")
        context = self.runtime.context_store.save(self.state, self.budget, self.cursor)
        if context is None:
            raise _expired()
        return context

    def complete(self, message: str, result: dict[str, Any], progress: Any = None) -> None:
        public = public_chat_result(result)
        if public["status"] != "success":
            return
        self.state = self.state.append(self._clean(message), self._clean(public["output"]))
        if self.auto and self.state.used * 5 >= self.budget * 4:
            if progress is not None:
                progress({"kind": "status", "stage": "compacting", "message": "正在压缩对话上下文…"})
            self.compress()
        result["context"] = self.save()
