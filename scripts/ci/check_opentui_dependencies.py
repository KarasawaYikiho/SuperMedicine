"""Check locked npm packages and their redistributable notices without building."""

from __future__ import annotations

import argparse
import json
from pathlib import Path


NATIVE_NOTICES = (
    "AUTHORS-LIBWEBP", "FFMPEG-SOURCE.md", "LICENSE", "LICENSE-FFMPEG",
    "LICENSE-GDTOA", "LICENSE-GHOSTTY", "LICENSE-LCMS2", "LICENSE-LIBWEBP",
    "LICENSE-LLVM", "LICENSE-MINGW-W64", "LICENSE-STB", "LICENSE-WUFFS",
    "LICENSE-YOGA", "LICENSE-ZIG", "LICENSE-ZLIB", "PATENTS-LIBWEBP",
)
NOTICES = {
    "opentui": NATIVE_NOTICES,
    "ansi-regex": ("license",),
    "bun-ffi-structs": ("LICENSE",),
    "diff": ("LICENSE",),
    "emoji-regex": ("LICENSE-MIT.txt",),
    "get-east-asian-width": ("license",),
    "string-width": ("license",),
    "strip-ansi": ("license",),
    "typescript": ("LICENSE.txt", "ThirdPartyNoticeText.txt"),
    "web-tree-sitter": ("LICENSE",),
}
NOTICE_FILES = tuple(
    f"core/tui/notices/{package}/{file}"
    for package, files in NOTICES.items() for file in files
)


def _require_file(path: Path) -> Path:
    if not path.is_file() or path.resolve() != path or not path.stat().st_size:
        raise ValueError(f"Missing, redirected or empty npm resource: {path}")
    return path


def check_dependencies(root: Path, *, wheel: bool = False) -> None:
    """Compare each installed package with the lock and each notice with npm's copy."""
    root = root.resolve()
    runtime = root / "core/tui" if wheel else root
    manifest = json.loads(_require_file(runtime / "package.json").read_bytes())
    packages = json.loads(_require_file(runtime / "package-lock.json").read_bytes())["packages"]
    if any(manifest[key] != packages[""][key] for key in ("name", "dependencies", "engines", "license")):
        raise ValueError("npm manifest and lock disagree")
    _require_file(runtime / "LICENSE")
    version = manifest["dependencies"]["@opentui/core"]
    native_count = 0
    for relative, metadata in packages.items():
        if not relative:
            continue
        name = relative.removeprefix("node_modules/")
        directory = runtime / relative
        native = name.startswith("@opentui/core-")
        if native and not directory.exists():
            continue  # npm selects the native package for this OS, CPU and libc.
        installed = json.loads(_require_file(directory / "package.json").read_bytes())
        if installed["name"] != name or any(
            installed[key] != metadata[key] for key in ("version", "license")
        ):
            raise ValueError(f"Installed npm package disagrees with lock: {name}")
        if native or name == "@opentui/core":
            if installed["version"] != version:
                raise ValueError(f"Incompatible OpenTUI version: {name}")
            _require_file(directory / "index.bun.js")
            if native:
                native_count += 1
                library = {"win32": "opentui.dll", "darwin": "libopentui.dylib", "linux": "libopentui.so"}
                _require_file(directory / library[metadata["os"][0]])
            group = "opentui"
        else:
            group = name
        expected = ("LICENSE",) if name == "@opentui/core" else NOTICES[group]
        for filename in expected:
            source = _require_file(directory / filename)
            shipped = _require_file(root / "core/tui/notices" / group / filename)
            if source.read_bytes() != shipped.read_bytes():
                raise ValueError(f"Upstream notice differs: {name}/{filename}")
    if not native_count:
        raise ValueError("No native OpenTUI package installed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--wheel-root", type=Path, help="Check a wheel's installed core/tui directory")
    args = parser.parse_args()
    check_dependencies(args.wheel_root or Path.cwd(), wheel=args.wheel_root is not None)
    print("OpenTUI dependencies and third-party notices verified")
