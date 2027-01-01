"""One display contract for HTTP, WebSocket and the OpenTUI bridge.

Only expose answer text and public evidence fields, never provider envelopes,
workspace metadata, absolute paths, exception strings or internal traces.
"""

from __future__ import annotations

import re
from typing import Any

from core.conversation import ContextView
from core.llm_output import VisibleText, visible_text
from permission.redaction import redact_sensitive


_ESCAPE = re.compile(r"\x1b(?:\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\))")
_CONTROL = re.compile(r"[\x00-\x08\x0b-\x1f\x7f-\x9f\u202a-\u202e\u2066-\u2069]")
_FAILURES = {
    "denied": ("permission_denied", "权限不足，操作未执行。"),
    "cancelled": ("cancelled", "操作已取消。"),
    "llm_configuration_error": ("llm_configuration_error", "请先配置可用的模型提供方。"),
    "llm_error": ("llm_error", "模型请求失败，请检查模型配置后重试。"),
    "incomplete_response": ("incomplete_response", "回复中断或长度超限，请检查生成上限后重试。"),
    "harness_unavailable": ("harness_unavailable", "审计服务不可用，任务未完成。"),
    "runtime_invariant_error": ("runtime_invariant_error", "运行检查未通过，请先查看诊断。"),
    "empty_response": ("empty_response", "没有收到可显示的回答，请重试。"),
}


def _plain_text(value: Any) -> str:
    if not isinstance(value, str):
        return ""
    text = value.replace("\r\n", "\n").replace("\r", "\n")
    return _CONTROL.sub("", _ESCAPE.sub("", text))


def clean_text(value: Any) -> str:
    """Preserve paragraph breaks; strip terminal escapes before redaction."""
    return str(redact_sensitive(_plain_text(value)))


class AssistantLines:
    """Expose only complete redacted lines, even when a credential spans chunks."""

    def __init__(self) -> None:
        self._pending: list[str] = []
        self._visible = VisibleText()

    def take(self, info: dict[str, Any]) -> str:
        if info.get("kind") != "assistant_delta":
            return ""
        chunk = info.get("content") or info.get("message")
        if not isinstance(chunk, str):
            return ""
        line, separator, tail = chunk.rpartition("\n")
        if not separator:
            self._pending.append(chunk)
            return ""
        self._pending.append(line + separator)
        text = clean_text(self._visible.feed(_plain_text("".join(self._pending))))
        self._pending = [tail] if tail else []
        return text


_STAGE_LABELS = {
    "retrieving": "正在检索来源…",
    "reviewing": "正在复核…",
    "generating": "正在生成回答…",
    "compacting": "正在压缩对话上下文…",
}


class ChatProgress:
    """Project only public text and known execution stages for one request."""

    def __init__(self) -> None:
        self._lines = AssistantLines()
        self._stage = ""

    def take(self, info: dict[str, Any]) -> dict[str, str] | None:
        if not isinstance(info, dict):
            return None
        kind = info.get("kind")
        agent = info.get("agent")
        if agent not in ("alpha", "beta", "gamma", "delta"):
            agent = ""
        if kind == "assistant_delta":
            text = self._lines.take(info)
            return {"kind": kind, "message": text, "agent": agent} if text else None
        stage = info.get("stage")
        if kind != "status" or not isinstance(stage, str) or stage not in _STAGE_LABELS or stage == self._stage:
            return None
        self._stage = stage
        return {"kind": "status", "stage": stage, "message": _STAGE_LABELS[stage], "agent": agent}


def _source_view(item: Any) -> dict[str, Any]:
    if isinstance(item, str):
        return {"id": clean_text(item).strip()} if item.strip() else {}
    if not isinstance(item, dict):
        return {}
    source: dict[str, Any] = {}
    nested = item.get("metadata")
    nested = nested if isinstance(nested, dict) else {}
    for key in ("id", "paper_id", "source_id", "title", "chunk_id", "page", "doi", "pmid", "snippet"):
        value = item.get(key)
        if value in (None, ""):
            value = nested.get(key)
        if isinstance(value, (int, str)) and not isinstance(value, bool):
            if key == "page" and isinstance(value, int):
                source[key] = value
                continue
            text = clean_text(str(value)).strip()
            if text:
                source[key] = text if key == "snippet" else " ".join(text.split())
    return source


def _source_label(source: dict[str, Any]) -> str:
    parts = [
        source.get("id") or source.get("source_id"),
        source.get("title"),
        source.get("chunk_id"),
        f"第 {source['page']} 页" if "page" in source else "",
        "DOI: " + source["doi"] if "doi" in source else "",
        "PMID: " + source["pmid"] if "pmid" in source else "",
    ]
    label = " · ".join(dict.fromkeys(part for part in parts if part))
    if source.get("snippet"):
        label += "\n" + source["snippet"]
    return label


def _failure(status: str) -> dict[str, Any]:
    code, message = _FAILURES.get(status, ("chat_failed", "对话未完成，请检查配置后重试。"))
    return {
        "status": status if status in _FAILURES else "failed",
        "output": None,
        "error": {"code": code, "message": message},
    }


def public_chat_result(result: Any) -> dict[str, Any]:
    """Project a kernel result onto the shared, fail-closed display contract."""
    if not isinstance(result, dict):
        return _failure("failed")
    status = str(result.get("status") or "failed")
    if status != "success" or result.get("error"):
        error = result.get("error")
        if status == "llm_error" and isinstance(error, dict) and error.get("code") == "incomplete_response":
            return _failure("incomplete_response")
        return _failure(status)
    output = result.get("output")
    metadata = result.get("metadata")
    metadata = metadata if isinstance(metadata, dict) else {}
    rag = metadata.get("rag")
    rag = rag if isinstance(rag, dict) else {}
    # Empty evidence is authoritative. Do not replace it with generated
    # claims or renumber citations when a private-only source is filtered.
    candidates = metadata.get("sources", rag.get("sources", result.get("sources")))
    if isinstance(output, dict):
        if result.get("action") == "rag.query" and "sources" not in metadata and "sources" not in rag:
            candidates = result.get("sources", output.get("items"))
        text = _plain_text(output.get("message") or output.get("text") or output.get("content") or output.get("citation"))
        if not text.strip() and isinstance(output.get("items"), list):
            text = "检索结果" if output["items"] else "未检索到匹配的文献。"
    else:
        text = _plain_text(output)
    if not result.get("plugin") and result.get("action") in (None, "llm.chat"):
        text = visible_text(text).strip()
    text = clean_text(text)
    if not text.strip():
        return _failure("empty_response")
    sources = [
        _source_view(item) for item in (candidates if isinstance(candidates, (list, tuple)) else ())
    ]
    paragraphs = [text.strip()]
    rag_status = rag.get("status")
    if rag_status == "degraded":
        paragraphs.append("部分检索服务不可用。")
    if any(sources):
        paragraphs.append("检索来源\n" + "\n".join(
            f"[{index}] {_source_label(source)}" for index, source in enumerate(sources, 1) if source
        ))
    elif rag_status in ("empty", "degraded", "used"):
        paragraphs.append("未检索到可用来源。")
    review = metadata.get("citation_review")
    review_status = review.get("status") if isinstance(review, dict) else review
    if review_status == "unknown_reference":
        paragraphs.append("部分引用未在检索来源中找到。")
    elif review_status == "unverified":
        paragraphs.append("引用待核实。")
    public: dict[str, Any] = {
        "status": "success",
        "output": text,
        "display": "\n\n".join(paragraphs),
        "metadata": {"sources": sources},
    }
    if isinstance(result.get("context"), ContextView):
        public["context"] = result["context"]
        response = result.get("llm_response")
        usage = response.get("usage") if isinstance(response, dict) else None
        if isinstance(usage, dict):
            counts = {
                "input_tokens": usage.get("input_tokens", usage.get("prompt_tokens")),
                "output_tokens": usage.get("output_tokens", usage.get("completion_tokens")),
            }
            if all(type(n) is int and 0 <= n < 2**53 for n in counts.values()):
                public["usage"] = counts
    harness = metadata.get("harness")
    if isinstance(harness, dict):
        public["metadata"]["harness"] = {
            key: harness[key] for key in ("enabled", "participated", "finalized")
            if isinstance(harness.get(key), bool)
        }
    if rag_status in ("used", "empty", "skipped", "degraded"):
        public["metadata"]["rag"] = {"status": rag_status}
    if review_status in ("unknown_reference", "unverified"):
        public["metadata"]["citation_review"] = {"status": review_status}
    for key in ("agent", "task_id", "run_id"):
        if isinstance(result.get(key), str):
            public[key] = clean_text(result[key])
    return public
