"""Read and search a checked archive snapshot and validate reader turns."""

from __future__ import annotations

from collections.abc import Callable
from dataclasses import dataclass
from functools import lru_cache
from hashlib import sha256
from io import BytesIO
from pathlib import Path
import re
from typing import Any

from core.paper_import.contracts import MissingPaperSourceError, UnsupportedPaperFormatError
from core.secure_files import read_snapshot_bytes


class StaleWorkspaceError(ValueError):
    """The workspace name now refers to a different library."""


@dataclass(frozen=True, slots=True)
class PaperPage:
    workspace_id: str
    instance_id: str
    paper_id: str
    title: str
    page: int
    pages: int
    text: str


def _verified(path: Path, paper_id: str) -> bytes:
    if path.stat().st_size > 64 * 1024 * 1024:
        raise UnsupportedPaperFormatError("原文超过阅读器的 64 MiB 限制。")
    content = read_snapshot_bytes(path)
    if sha256(content).hexdigest() != paper_id:
        raise MissingPaperSourceError("论文原件已更改，请重新导入。")
    return content


def _pdf(content: bytes) -> Any:
    try:
        from pypdf import PdfReader

        reader = PdfReader(BytesIO(content))
        if not 1 <= len(reader.pages) <= 2000:
            raise ValueError()
        return reader
    except Exception as exc:
        raise UnsupportedPaperFormatError("无法读取 PDF，请检查文件或加密状态。") from exc


def readable_text(content: bytes) -> str:
    """Recognize the importer’s Markdown envelope from its bytes, never editable tags."""
    text = content.decode("utf-8-sig").replace("\r\n", "\n").replace("\r", "\n")
    header, marker, abstract = text.partition("\n\n## 摘要\n\n")
    if not marker:
        return text
    lines = header.split("\n")
    if len(lines) != 10 or not lines[0].startswith("# ") or lines[1]:
        return text
    prefix = "- " if lines[2].startswith("- ") else ""
    if lines[2] not in (prefix + "来源：pubmed", prefix + "来源：crossref"):
        return text
    labels = ("标识", "作者", "期刊", "发表时间", "DOI", "PMID", "链接")
    if not all(line.startswith(prefix + label + "：") for line, label in zip(lines[3:], labels)):
        return text
    body = abstract.strip()
    return "" if body == "该数据源未提供摘要。" else body


@lru_cache(maxsize=128)
def legacy_pages(path: Path, paper_id: str, modified_ns: int, size: int) -> int:
    """Cache counts, never text. Old archives predate the page count field."""
    content = _verified(path, paper_id)
    if path.suffix == ".pdf":
        return len(_pdf(content).pages)
    return int(bool(readable_text(content).strip()))


def _open_document(path: Path, paper_id: str) -> tuple[int, Callable[[int], str]]:
    """Verify and parse once per operation, including multi-page searches."""
    content = _verified(path, paper_id)
    if path.suffix == ".pdf":
        reader = _pdf(content)

        def extract(page: int) -> str:
            try:
                text = reader.pages[page - 1].extract_text() or ""
            except Exception as exc:
                raise UnsupportedPaperFormatError("无法提取本页文字。") from exc
            return _display_text(text)

        return len(reader.pages), extract
    try:
        text = _display_text(readable_text(content))
    except UnicodeError as exc:
        raise UnsupportedPaperFormatError("请以 UTF-8 编码重新导入文档。") from exc
    return 1, lambda page: text


def _display_text(text: str) -> str:
    if "\x00" in text or len(text.encode("utf-8")) > 16 * 1024 * 1024:
        raise UnsupportedPaperFormatError("本页文字无法显示。")
    return text.replace("\r\n", "\n").replace("\r", "\n")


def page_text(path: Path, paper_id: str, page: int) -> tuple[str, int]:
    if type(page) is not int or page < 1:
        raise ValueError("请输入有效页码。")
    pages, read = _open_document(path, paper_id)
    if page > pages:
        raise ValueError("页码超出论文范围。")
    return read(page), pages


@dataclass(frozen=True, slots=True)
class PaperMatches:
    paper_id: str
    pages: int
    hits: list[tuple[int, int, int]]
    truncated: bool


def find_text(
    path: Path, paper_id: str, query: str, cancelled: Callable[[], bool] | None = None,
) -> PaperMatches:
    """Return page numbers and half-open UTF-16 offsets, never excerpts."""
    query = query.strip()
    if not query or len(query) > 160 or any(
        ord(c) < 32 or 127 <= ord(c) <= 159 or 0xD800 <= ord(c) <= 0xDFFF for c in query
    ):
        raise ValueError("请输入 1 至 160 字的查找内容。")
    pattern = re.compile(re.escape(query), re.IGNORECASE)
    pages, read = _open_document(path, paper_id)
    hits: list[tuple[int, int, int]] = []
    remaining = 64 * 1024 * 1024
    for page in range(1, pages + 1):
        if cancelled and cancelled():
            raise InterruptedError("查找已取消。")
        text = read(page)
        remaining -= len(text.encode("utf-8"))
        if remaining < 0:
            raise UnsupportedPaperFormatError("原文过长，请改用页内查找。")
        previous = offset = 0
        for match in pattern.finditer(text):
            if len(hits) == 10_000:
                return PaperMatches(paper_id, pages, hits, True)
            start = offset + len(text[previous:match.start()].encode("utf-16-le")) // 2
            offset = start + len(match[0].encode("utf-16-le")) // 2
            previous = match.end()
            hits.append((page, start, offset))
    return PaperMatches(paper_id, pages, hits, False)


def _text(value: Any, limit: int) -> str:
    if (
        not isinstance(value, str)
        or not value.strip()
        or len(value) > limit
        or any(ord(c) < 32 and c not in "\t\r\n" or 0xD800 <= ord(c) <= 0xDFFF for c in value)
    ):
        raise ValueError("请检查问题、所选原文或历史消息的内容与长度。")
    return value


@dataclass(frozen=True, slots=True)
class PaperQuestion:
    message: str
    page: int
    selection: str
    history: tuple[tuple[str, str], ...]

    @classmethod
    def parse(cls, data: dict[str, Any]) -> PaperQuestion:
        page = data.get("page")
        if set(data) - {"message", "page", "selection", "history"} or type(page) is not int or page < 1:
            raise ValueError("请检查阅读页码与提问参数。")
        turns = data.get("history", [])
        if not isinstance(turns, list) or len(turns) > 6 or len(turns) % 2:
            raise ValueError("历史消息最多保留三轮完整对话。")
        history = []
        for index, turn in enumerate(turns):
            role = "assistant" if index % 2 else "user"
            if (
                not isinstance(turn, dict) or set(turn) != {"role", "content"}
                or turn["role"] != role
            ):
                raise ValueError("历史消息需按用户和助手的顺序排列。")
            history.append((role, _text(turn["content"], 4000 if index % 2 else 2000).strip()))
        selected = data.get("selection", "")
        return cls(
            _text(data.get("message"), 2000).strip(), page,
            "" if selected in ("", None) else _text(selected, 4000),
            tuple(history),
        )
