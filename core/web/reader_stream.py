"""Reader progress is live. Only reviewed, committed answers produce text frames."""

from __future__ import annotations

import asyncio
from collections.abc import AsyncIterator, Callable, Iterator
import json
from threading import Event
from typing import Any

from fastapi.responses import StreamingResponse

from core.conversation import ContextView
from core.web.errors import APIError
from core.web.presentation import ChatProgress, public_chat_result

NDJSON = "application/x-ndjson"
Progress = Callable[[dict[str, Any]], None]
Work = Callable[[Progress, Callable[[], bool]], dict[str, Any]]


def _frame(**fields: Any) -> bytes:
    return (json.dumps(fields, ensure_ascii=False, allow_nan=False, separators=(",", ":")) + "\n").encode("utf-8")


def _answer(result: dict[str, Any]) -> Iterator[bytes]:
    if result.get("status") != "success" or result.get("error"):
        yield _frame(type="error", error=public_chat_result(result)["error"])
        return
    text = result.get("output")
    if not isinstance(text, str) or not text.strip() or not isinstance(result.get("context"), ContextView):
        raise APIError(500, "incomplete_response", "未收到完整回答，请重试。")
    # Serialize the final metadata before exposing the first byte of an answer.
    done = _frame(type="done", result={
        key: result[key] for key in ("status", "context", "metadata", "usage", "agent", "run_id", "task_id")
        if key in result
    })
    raw = text.encode("utf-8")
    start = 0
    while start < len(raw):
        end = min(start + 256, len(raw))
        while end < len(raw) and raw[end] & 0xC0 == 0x80:
            end -= 1
        yield _frame(type="delta", text=raw[start:end].decode("utf-8"))
        start = end
    yield done


async def reader_events(work: Work) -> AsyncIterator[bytes]:
    loop = asyncio.get_running_loop()
    stopped = Event()
    phases: asyncio.Queue[str | None] = asyncio.Queue(maxsize=33)
    progress = ChatProgress()
    sent = 0

    def report(info: dict[str, Any]) -> None:
        nonlocal sent
        if stopped.is_set():
            raise APIError(499, "cancelled", "请求已取消。")
        if info.get("kind") != "status" or sent >= 32:
            return
        event = progress.take(info)
        if event is not None:
            sent += 1
            loop.call_soon_threadsafe(phases.put_nowait, event["stage"])

    # One bounded queue carries phase names and one completion sentinel.
    # Text is sliced lazily on the consumer side, never queued by the worker.
    worker = loop.run_in_executor(None, work, report, stopped.is_set)
    worker.add_done_callback(lambda _: phases.put_nowait(None))
    try:
        while (phase := await phases.get()) is not None:
            yield _frame(type="phase", phase=phase)
        for frame in _answer(worker.result()):
            yield frame
    except APIError as exc:
        yield _frame(type="error", error={"code": exc.code, "message": exc.message})
    except Exception:
        yield _frame(type="error", error={"code": "chat_unavailable", "message": "暂时无法回答，请稍后重试。"})
    finally:
        stopped.set()
        if not worker.cancel() and not worker.cancelled():
            worker.exception()  # Consume failures if a client left between phase frames.


def stream_reader(work: Work) -> StreamingResponse:
    return StreamingResponse(
        reader_events(work), media_type=NDJSON,
        headers={"Cache-Control": "no-store", "X-Accel-Buffering": "no", "Vary": "Accept"},
    )
