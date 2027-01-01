"""Fetch matching OpenTUI and FFmpeg sources for the Windows ZIP without executing them."""

from __future__ import annotations

import hashlib
import http.client
import time
import urllib.request
from pathlib import Path


PREFIX = "third-party/sources/"
# OpenTUI 0.9.19 links zlib 1.4. Include the older version named by its notice too.
SOURCES = {
    PREFIX + "opentui-0.9.19.tar.gz": (
        "6adee6f3303ed61a967eef9e1774d6227c91fcbe9fe994c85f0236d4b5e16162",
        "https://codeload.github.com/anomalyco/opentui/tar.gz/56d37916b2f37f72271c2b557e18b9221ef5dabd",
    ),
    PREFIX + "ffmpeg-9.0.2.tar.xz": (
        "8c3850283eb25fa026482078a04051e0be17347b09ef81a0849bec15a96e002e",
        "https://ffmpeg.org/releases/ffmpeg-9.0.2.tar.xz",
    ),
    PREFIX + "zlib-1.4.tar.gz": (
        "02dd159783677a749c04adbdd02b55b8a2bcc7e054f51b76b549199a916ad584",
        "https://github.com/madler/zlib/releases/download/v1.4/zlib-1.4.tar.gz",
        "https://zlib.net/fossils/zlib-1.4.tar.gz",
    ),
    PREFIX + "zlib-1.3.2.tar.gz": (
        "bb329a0a2cd0274d05519d61c667c062e06990d72e125ee2dfa8de64f0119d16",
        "https://github.com/madler/zlib/releases/download/v1.3.2/zlib-1.3.2.tar.gz",
        "https://zlib.net/fossils/zlib-1.3.2.tar.gz",
    ),
}


def fetch_sources(stage: Path) -> None:
    for name, (digest, *urls) in SOURCES.items():
        for attempt in range(4):
            url = urls[attempt % len(urls)]
            try:
                with urllib.request.urlopen(url, timeout=60) as response:
                    data = response.read(64 * 1024 * 1024)
            except (OSError, http.client.HTTPException):
                if attempt == 3:
                    raise
                time.sleep(2 ** attempt)
                continue
            if hashlib.sha256(data).hexdigest() != digest:
                raise ValueError(f"Third-party source checksum mismatch: {name}")
            target = stage / name
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(data)
            break
