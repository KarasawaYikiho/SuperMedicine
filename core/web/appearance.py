"""Local desktop appearance. A normal Web server never registers these routes."""

import base64
import json
import re
from pathlib import Path
from typing import Any

from fastapi import Request
from fastapi.responses import JSONResponse
from starlette.concurrency import run_in_threadpool

from core.web.errors import APIError
from permission.state_files import atomic_write, exclusive_writer, read_snapshot, state_path

_LIMIT = 1_501_024
_PREFIX = "data:image/jpeg;base64,"


def _validate(value: Any) -> dict[str, Any]:
    if (not isinstance(value, dict)
            or value.keys() - {"mode", "accent", "background", "opacity", "image", "glass", "motion", "fold"}
            or any(type(value.get(key, True)) is not bool for key in ("glass", "motion", "fold"))
            or value.get("mode") not in ("dark", "light", "system")
            or type(value.get("opacity")) is not int or not 0 <= value["opacity"] <= 100):
        raise ValueError
    for key in ("accent", "background"):
        color = value.get(key)
        if not isinstance(color, str) or (color and not re.fullmatch(r"#[0-9a-fA-F]{6}", color)):
            raise ValueError
    image = value.get("image", "")
    if not isinstance(image, str) or len(image) > 1_500_000:
        raise ValueError
    if image:
        if not image.startswith(_PREFIX):
            raise ValueError
        raw = base64.b64decode(image[len(_PREFIX):], validate=True)
        if not raw.startswith(b"\xff\xd8\xff") or not raw.endswith(b"\xff\xd9"):
            raise ValueError
    return value


def _read(path: Path) -> dict[str, Any]:
    if not path.exists():
        return {}
    if path.stat().st_size > _LIMIT:
        raise ValueError
    return _validate(json.loads(read_snapshot(path)))


def _access(root: Path, body: bytes | None) -> dict[str, Any]:
    path = state_path(root, "appearance.json")
    if body is None:
        return _read(path)
    value = _validate(json.loads(body))
    root.mkdir(parents=True, exist_ok=True)
    with exclusive_writer(state_path(root, "appearance.lock")):
        if "image" not in value:
            value["image"] = _read(path).get("image", "")
        atomic_write(path, json.dumps(value, separators=(",", ":")).encode())
    return {"ok": True}


def register_desktop_appearance(app: Any, url: str) -> None:
    app.state.desktop_appearance = True

    @app.api_route("/api/v1/settings/appearance", methods=["GET", "POST"], include_in_schema=False)
    async def appearance(request: Request) -> JSONResponse:
        headers = request.headers
        if (headers.getlist("host") != [url.removeprefix("http://")]
                or headers.getlist("x-supermedicine") != ["1"]
                or headers.getlist("origin") not in ([], [url])
                or headers.get("sec-fetch-site", "same-origin") not in ("none", "same-origin")):
            raise APIError(403, "forbidden", "请从桌面工作台访问外观设置。")
        body = None
        if request.method == "POST":
            if headers.get("content-type", "").split(";")[0].strip() != "application/json":
                raise APIError(415, "invalid_request", "请使用 JSON。")
            buf = bytearray()
            async for chunk in request.stream():
                if len(buf) + len(chunk) > _LIMIT:
                    raise APIError(413, "payload_too_large", "请缩小背景图片。")
                buf.extend(chunk)
            body = bytes(buf)
        try:
            data = await run_in_threadpool(_access, app.state.paths.data_root, body)
        except (ValueError, RecursionError) as exc:
            raise APIError(422, "invalid_appearance", "请检查外观设置或背景图片。") from exc
        return JSONResponse(data, headers={"Cache-Control": "no-store"})
