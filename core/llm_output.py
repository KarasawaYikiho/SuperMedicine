"""Separate public model text from inline private reasoning across stream chunks."""

from __future__ import annotations

from collections import Counter
import re


_FENCE = re.compile(r" {0,3}(`{3,}|~{3,})")
_TICKS = re.compile(r"`+")
_TOKEN = re.compile(
    r"(?P<code>`+)"
    r"|<(?P<close>/)?(?P<tag>think(?:ing)?|thoughts?|analysis|reasoning(?:_content)?|chain_of_thought)"
    r"(?=[\s/>]|$)[^<>]*(?:>|$)"
    r"|<\|channel\|>(?P<channel>analysis|commentary|final)\b"
    r"|<\|(?:start\|>assistant|end\|>|return\|>|message\|>)",
    re.IGNORECASE,
)


class VisibleText:
    """Keep split tags pending, and preserve literal examples in Markdown code."""

    def __init__(self) -> None:
        self._hidden: list[str] = []
        self._private_channel = False
        self._fence = ""
        self._pending: list[str] = []
        self._start = True

    @property
    def _visible(self) -> bool:
        return not self._hidden and not self._private_channel

    def feed(self, text: str, *, final: bool = False) -> str:
        output: list[str] = []
        lines = text.split("\n")
        for index, part in enumerate(lines):
            end = index < len(lines) - 1
            # Ordinary model tokens can be forwarded without waiting for a line.
            if not end and not final and (self._pending or any(c in part for c in "<`~")):
                if part:
                    self._pending.append(part)
                break
            if self._pending:
                part = "".join(self._pending) + part
                self._pending.clear()
            if part:
                output.append(self._line(part))
                self._start = self._start and not part.strip(" ")
            if end:
                if self._visible:
                    output.append("\n")
                self._start = True
        return "".join(output)

    def _line(self, line: str) -> str:
        fence = _FENCE.match(line) if self._start else None
        if self._fence:
            if fence and fence[1].startswith(self._fence) and not line[fence.end():].strip():
                self._fence = ""
            return line if self._visible else ""
        if fence and (fence[1][0] == "~" or "`" not in line[fence.end():]):
            self._fence = fence[1]
            return line if self._visible else ""
        if "<" not in line:
            return line if self._visible else ""

        # A stray backtick must not exempt the rest of the line from filtering.
        remaining = Counter(len(m[0]) for m in _TICKS.finditer(line))
        ticks = start = 0
        output: list[str] = []
        for match in _TOKEN.finditer(line):
            if match["code"]:
                width = len(match[0])
                remaining[width] -= 1
                if width == ticks:
                    ticks = 0
                elif not ticks and remaining[width]:
                    ticks = width
                continue
            if ticks:
                continue
            if self._visible:
                output.append(line[start:match.start()])
            start = match.end()
            if match["tag"]:
                tag = match["tag"].lower()
                if match["close"]:
                    if self._hidden and self._hidden[-1] == tag:
                        self._hidden.pop()
                    elif not self._hidden:
                        output.clear()
                elif not match[0].endswith("/>"):
                    self._hidden.append(tag)
            elif match["channel"]:
                self._private_channel = match["channel"].lower() != "final"
        if self._visible:
            output.append(line[start:])
        return "".join(output)


def visible_text(text: str) -> str:
    """Apply exactly the same visibility rules before storage and display."""
    if "<" not in text:
        return text
    return VisibleText().feed(text, final=True)
