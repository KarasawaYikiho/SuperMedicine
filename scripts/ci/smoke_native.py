"""Offline acceptance checks for an explicitly supplied, trusted SuperMedicine binary.

No build, package manager, online service or installed SuperMedicine configuration is
used. Only a private copy and its temporary installation are executed. The temporary
profile isolates application state, but is not a sandbox for untrusted executables.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import Any

APP = "SuperMedicine.exe" if os.name == "nt" else "supermedicine"
RECEIPT = ".supermedicine-install.json"
FIRST, SECOND = "smoke-a", "smoke-b"
TEXT = "离线验收样本。\nThe unique marker is quartzprobe.\n"
TOOL = "stats.descriptive"


class SmokeError(RuntimeError):
    """A command or a postcondition failed."""


def require(condition: bool, description: str) -> None:
    # Remain effective under python -O.
    if not condition:
        raise SmokeError(description)


def project_version() -> str:
    """Read the literal package version, including on Python 3.10 without tomllib."""
    manifest = Path(__file__).resolve().parents[2] / "Cargo.toml"
    package = False
    for line in manifest.read_text(encoding="utf-8").splitlines():
        if line.strip().startswith("["):
            package = line.strip() == "[package]"
        elif package:
            match = re.fullmatch(r'\s*version\s*=\s*"([^"]+)"\s*(?:#.*)?', line)
            if match:
                return match[1]
    raise SmokeError(
        "No literal [package] version in Cargo.toml. Use --expected-version."
    )


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def validate_binary(path: Path) -> None:
    require(path.is_file() and os.access(path, os.X_OK), "Expected an executable file")
    with path.open("rb") as stream:
        header = stream.read(4)
    if os.name == "nt":
        native = path.suffix.lower() == ".exe" and header.startswith(b"MZ")
    elif sys.platform == "darwin":
        native = header.hex() in {
            "cffaedfe",
            "feedfacf",
            "cafebabe",
            "bebafeca",
            "cafebabf",
            "bfbafeca",
        }
    else:
        native = header == b"\x7fELF"
    require(
        native,
        "Supply the native executable for this host, not a launcher script or archive",
    )


def environment(root: Path) -> dict[str, str]:
    # An allowlist also excludes mixed-case SM_* variables, provider keys,
    # proxy settings, loader overrides and inherited package search paths.
    env = {k: v for k, v in os.environ.items() if k.upper() in {"SYSTEMROOT", "WINDIR"}}
    for folder, keys in (
        ("profile", ("HOME", "USERPROFILE")),
        ("config", ("XDG_CONFIG_HOME", "APPDATA")),
        ("data", ("XDG_DATA_HOME", "LOCALAPPDATA")),
        ("state", ("XDG_STATE_HOME",)),
        ("cache", ("XDG_CACHE_HOME",)),
        ("tmp", ("TMP", "TEMP", "TMPDIR")),
    ):
        location = root / folder
        location.mkdir(mode=0o700)
        env.update(dict.fromkeys(keys, str(location)))
    env["LANG"] = "C.UTF-8"
    return env


class Runner:
    def __init__(self, root: Path, binary: Path) -> None:
        self.root = root
        self.binary = binary
        self.database = root / "native data"
        self.env = environment(root)
        self.commands = 0

    def run(
        self,
        *args: str,
        ws: str | None = None,
        payload: dict[str, Any] | None = None,
        reject: bool = False,
        installed: bool = False,
    ) -> Any:
        exe = self.root / "installed copy" / APP if installed else self.binary
        command = [str(exe), "--data-dir", str(self.database)]
        if ws is not None:
            command.extend(["--workspace", ws])
        command.extend(args)
        self.commands += 1
        label = " ".join(args[:2])
        try:
            result = subprocess.run(
                command,
                cwd=self.root,
                env=self.env,
                input=b"" if payload is None else json.dumps(payload).encode("utf-8"),
                capture_output=True,
                timeout=45,
                shell=False,
                check=False,
            )
        except subprocess.TimeoutExpired as exc:
            raise SmokeError(f"{label} exceeded 45 seconds") from exc
        if reject:
            # Clap argument errors (2), crashes and timeouts cannot satisfy a
            # negative test. Runtime refusals use main.rs's ExitCode::FAILURE.
            require(
                result.returncode == 1
                and bool(result.stderr.strip())
                and not result.stdout.strip(),
                f"{label} did not produce a clean refusal (exit {result.returncode})",
            )
            return None
        if result.returncode:
            detail = result.stderr.decode("utf-8", errors="replace").strip()[:500]
            raise SmokeError(f"{label} failed (exit {result.returncode}) {detail}")
        text = result.stdout.decode("utf-8")
        if args and args[0] == "license":
            return text
        if args == ("--version",):
            return text.strip()
        try:
            return json.loads(text)
        except json.JSONDecodeError as exc:
            raise SmokeError(f"{label} did not return JSON") from exc


def check_status(cli: Runner, version: str, *, installed: bool = False) -> None:
    banner = cli.run("--version", installed=installed)
    require(
        banner == f"supermedicine {version}", f"Unexpected version banner {banner!r}"
    )
    status = cli.run("status", installed=installed)
    require(
        status["version"] == version and status["runtime"] == "rust", "Wrong runtime"
    )
    require(status["model"]["configured"] is False, "Unexpected model configuration")
    for name in ("harness", "rag"):
        require(
            status["required_runtime"][name]["healthy"] is True, f"Unhealthy {name}"
        )
    expected = (2, 1) if installed else (0, 0)
    require(
        (status["workspace_count"], status["paper_count"]) == expected,
        "Unexpected library state",
    )
    for name in ("library.sqlite3", "research.sqlite3"):
        require((cli.database / name).is_file(), f"Missing isolated database {name}")


def check_library(cli: Runner) -> str:
    for ws in (FIRST, SECOND):
        created = cli.run("workspace", "init", "--name", f"验收 {ws}", ws=ws)
        require(
            created["id"] == ws and bool(created["instance_id"]), "Invalid workspace"
        )
    source = cli.root / "样本 paper.md"
    raw = TEXT.encode("utf-8")
    source.write_bytes(raw)
    key = hashlib.sha256(raw).hexdigest()
    result = cli.run("paper", "import", str(source), "--title", "离线样本", ws=FIRST)
    paper = result["paper"]
    require(
        result["duplicate"] is False and paper["id"] == key, "Invalid import identity"
    )
    require(
        paper["status"] == "imported" and paper["pages"] == 1, "Import was not indexed"
    )
    again = cli.run("paper", "import", str(source), ws=FIRST)
    require(
        again["duplicate"] is True and again["paper"] == paper,
        "Duplicate changed the paper",
    )
    require(
        cli.run("paper", "list", ws=FIRST) == [paper], "Duplicate created another row"
    )
    require(
        cli.run("paper", "list", ws=SECOND) == [], "Paper leaked into another workspace"
    )
    for query in ("quartzprobe", "验收样本"):
        hits = cli.run("paper", "search", query, "--limit", "2", ws=FIRST)
        require(len(hits) == 1, "Expected exactly one evidence passage")
        hit = hits[0]
        require(
            hit["paper_id"] == key
            and hit["page"] == 1
            and hit["text"] == TEXT
            and hit["score"] > 0,
            "Evidence does not match the stored page",
        )
        require(
            cli.run("paper", "search", query, ws=SECOND) == [],
            "Evidence crossed workspaces",
        )
    cli.run("paper", "page", key, "1", ws=SECOND, reject=True)
    cli.run("paper", "delete", key, "--confirm", "wrong", ws=FIRST, reject=True)
    cli.run("workspace", "delete", "--confirm", SECOND, ws=FIRST, reject=True)
    require(
        cli.run("paper", "page", key, "1", ws=FIRST) == TEXT, "Refusal lost the page"
    )
    exported = cli.root / "export.md"
    cli.run("paper", "export", key, str(exported), ws=FIRST)
    require(exported.read_bytes() == raw, "Exported bytes differ")
    exported.write_bytes(b"unrelated")
    cli.run("paper", "export", key, str(exported), ws=FIRST, reject=True)
    require(exported.read_bytes() == b"unrelated", "Export overwrote an unrelated file")
    return key


def check_tools(cli: Runner) -> None:
    tools = cli.run("tool", "scan")["rust"]
    require(
        any(item["id"] == TOOL for item in tools), "Missing built-in statistics tool"
    )
    require(
        cli.run("tool", "init", ws=FIRST)["enabled"] == 0, "A tool was auto-enabled"
    )
    data = {"data": [2, 4, 6]}
    cli.run("tool", "run", TOOL, ws=FIRST, payload=data, reject=True)
    for expected in (1, 0):
        added = cli.run("tool", "add", TOOL, ws=FIRST)
        require(added["added_count"] == expected, "Tool activation was not idempotent")
    require(cli.run("tool", "list", ws=SECOND)["rust"] == [], "Tool crossed workspaces")
    preview = cli.run("tool", "prepare", TOOL, ws=FIRST, payload=data)
    require(
        preview["dry_run"] is True and preview["executed"] is False,
        "Preview executed a tool",
    )
    cli.run("tool", "run", TOOL, ws=SECOND, payload=data, reject=True)
    result = cli.run("tool", "run", TOOL, ws=FIRST, payload=data)
    require(result["tool_id"] == TOOL and result["backend"] == "rust", "Wrong tool")
    output = result["output"]
    require(
        (output["count"], output["mean"], output["std"]) == (3, 4, 2),
        "Wrong statistics",
    )


def check_install(cli: Runner, version: str, digest: str) -> None:
    # A matching filename alone must confer no right to replace or remove it.
    foreign = cli.root / "unmanaged"
    foreign.mkdir()
    collision = foreign / APP
    collision.write_bytes(b"unregistered user file")
    cli.run("install", str(foreign), reject=True)
    cli.run("uninstall", str(foreign), "--confirm", reject=True)
    require(
        list(foreign.iterdir()) == [collision]
        and collision.read_bytes() == b"unregistered user file",
        "An unregistered file was replaced or removed",
    )

    folder = cli.root / "installed copy"
    preview = cli.run("install", str(folder), "--dry-run")
    require(
        preview["action"] == "install" and preview["dry_run"] is True,
        "Invalid install preview",
    )
    require(not folder.exists(), "Install preview created its target")
    folder.mkdir()
    marker = folder / "unrelated.txt"
    marker.write_bytes(b"preserve this")
    installed = folder / APP
    receipt = folder / RECEIPT

    def verify_files() -> None:
        require(marker.read_bytes() == b"preserve this", "Unrelated file changed")
        require(
            installed.is_file() and not installed.is_symlink(), "Missing installed copy"
        )
        require(
            receipt.is_file() and not receipt.is_symlink(), "Missing install receipt"
        )
        require(sha256(installed) == digest, "Installed bytes do not match the source")
        record = json.loads(receipt.read_text(encoding="utf-8"))
        require(
            record["sha256"] == digest
            and record["version"] == version
            and record["executable"] == APP
            and record["product"] == "supermedicine-native",
            "Invalid install receipt",
        )

    done = cli.run("install", str(folder))
    require(done["action"] == "install" and done["dry_run"] is False, "Install failed")
    verify_files()
    require(
        cli.run("install", str(folder))["action"] == "unchanged",
        "Reinstall was not idempotent",
    )
    verify_files()
    check_status(cli, version, installed=True)
    preview = cli.run("uninstall", str(folder), "--dry-run")
    require(
        preview["action"] == "uninstall" and preview["dry_run"] is True,
        "Invalid removal preview",
    )
    verify_files()
    cli.run("uninstall", str(folder), reject=True)
    verify_files()
    done = cli.run("uninstall", str(folder), "--confirm")
    require(
        done["action"] == "uninstall" and done["cleanup_pending"] is False,
        "Incomplete removal",
    )
    require(
        list(folder.iterdir()) == [marker] and marker.read_bytes() == b"preserve this",
        "Unexpected files after removal",
    )


def smoke(binary: Path, version: str) -> dict[str, Any]:
    validate_binary(binary)
    digest = sha256(binary)
    with tempfile.TemporaryDirectory(prefix="supermedicine-native-") as tmp:
        root = Path(tmp).resolve(strict=True)
        copy = root / APP
        shutil.copyfile(binary, copy)
        copy.chmod(0o700)
        require(sha256(copy) == digest, "Source changed while copying")
        cli = Runner(root, copy)
        repository = Path(__file__).resolve().parents[2]
        for options, filename in [((), "LICENSE"), (("--third-party",), "NATIVE_NOTICES.txt")]:
            require(
                cli.run("license", *options).encode("utf-8") == (repository / filename).read_bytes(),
                f"Embedded {filename} differs from the source",
            )
        test = cli.run("test")
        require(
            test["status"] == "ok"
            and test["isolated"] is True
            and test["maintainer_suite"]["status"] == "unavailable"
            and not cli.database.exists(),
            "Portable self-test touched the configured database or misreported coverage",
        )
        check_status(cli, version)
        key = check_library(cli)
        check_tools(cli)
        check_install(cli, version, digest)
        require(
            cli.run("paper", "page", key, "1", ws=FIRST) == TEXT,
            "Uninstall lost the workspace",
        )
        cli.run("paper", "delete", key, "--confirm", key, ws=FIRST)
        require(cli.run("paper", "list", ws=FIRST) == [], "Paper survived deletion")
        require(
            cli.run("paper", "search", "quartzprobe", ws=FIRST) == [],
            "Stale evidence survived deletion",
        )
        require(
            (root / "样本 paper.md").read_bytes() == TEXT.encode("utf-8"),
            "Source file changed",
        )
        cli.run("workspace", "delete", "--confirm", FIRST, ws=FIRST)
        require(
            [w["id"] for w in cli.run("workspace", "list")] == [SECOND],
            "Wrong workspace removed",
        )
        require(sha256(copy) == digest, "Portable executable changed")
        return {
            "ok": True,
            "version": version,
            "sha256": digest,
            "commands": cli.commands,
        }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument(
        "--binary",
        type=Path,
        required=True,
        help="Path to an existing trusted native executable",
    )
    parser.add_argument(
        "--expected-version", help="Exact Rust package version (defaults to Cargo.toml)"
    )
    args = parser.parse_args(argv)
    try:
        version = (
            project_version()
            if args.expected_version is None
            else args.expected_version
        )
        report = smoke(args.binary.resolve(strict=True), version)
    except (SmokeError, OSError, ValueError, KeyError, IndexError, TypeError) as exc:
        print(f"Native smoke check failed: {exc}", file=sys.stderr)
        return 1
    print(json.dumps(report, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
