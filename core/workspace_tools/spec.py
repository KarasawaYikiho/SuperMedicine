"""Workspace tool authoring specification and LLM context builder.

This module contains the canonical tool authoring specification constant
and the builder function that produces LLM chat context for tool creation.
"""

from __future__ import annotations

from collections.abc import Iterator, Mapping
from pathlib import Path
from typing import Any

import yaml

from core.workspace_tools.models import (
    MANIFEST_FILE,
    PYTHON_TOOL_STORAGE,
    R_TOOL_STORAGE,
    TOOL_SOURCE_ROOT,
    ToolLanguage,
)


TOOL_AUTHORING_SPEC: dict[str, Any] = {
    "purpose": "Author Python/R workspace tools that SuperMedicine can scan, validate, import, and prepare for guarded execution.",
    "source_directory": TOOL_SOURCE_ROOT,
    "storage": {
        "python": PYTHON_TOOL_STORAGE,
        "r": R_TOOL_STORAGE,
    },
    "tool_folder_format": {
        "source": "plugins/tools/<tool-directory>/",
        "required_manifest": MANIFEST_FILE,
        "required_entrypoint": "A relative script path inside the tool folder; .py for python, .R for r.",
        "recommended_files": [MANIFEST_FILE, "README.md", "runner.py or runner.R"],
    },
    "manifest_fields": {
        "id": "Required lowercase slug matching ^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?$.",
        "language": "Required; one of: python, r.",
        "name": "Required human-readable name.",
        "description": "Required concise research-use description.",
        "entrypoint": "Required relative path inside the folder; no absolute paths and no '..'.",
        "dependencies": "Required list of package names as strings. Python uses pip/import package names; R uses CRAN/Bioconductor package names.",
        "inputs": "Required list of mappings. Each mapping should describe name, description, type/path expectation, and whether required.",
        "outputs": "Required list of mappings. Each mapping should describe name, description, type/path expectation, and whether required.",
        "version": "Required semantic or project version string.",
    },
    "input_output_conventions": {
        "cli_flags": [
            "--input <workspace-relative-path>",
            "--output <workspace-relative-path>",
            "--check-deps optional",
        ],
        "paths": "Runtime input/output paths must stay inside the selected workspace; entrypoints must stay inside the tool folder.",
        "stdout": "Print concise progress and dependency/error messages; avoid secrets and raw sensitive data.",
        "exit_codes": "Return 0 for success, 2 for missing optional dependencies or invalid user input, non-zero for execution failures.",
    },
    "dependency_declaration": "Declare every non-stdlib Python package or R package in tool.yaml dependencies as a list of strings; scripts should check availability before heavy imports when practical.",
    "error_handling": [
        "Validate required input files and report the missing path/package/field explicitly.",
        "Fail with a clear non-zero exit status instead of silently producing partial outputs.",
        "Do not hide scanner/validator reasons; import errors surface candidate warnings and error text.",
    ],
    "security_limits": [
        "Do not use absolute entrypoint paths or '..' traversal.",
        "Do not read or write outside the workspace-provided input/output paths.",
        "Do not embed secrets, API keys, credentials, or unapproved network access.",
        "Do not execute shell commands unless the permission policy and user explicitly allow it.",
        "Treat prompt text as advisory only; runtime permission checks still gate execution.",
    ],
    "scan_validate_import_flow": [
        "Scanner reads plugins/tools/* directories and ignores non-directories/__pycache__.",
        "Scanner prefers tool.yaml; plugin.yaml is only fallback metadata and produces a warning.",
        "Language is validated as python/r or inferred from an r_ directory prefix when metadata is missing.",
        "Entrypoint is checked to be relative, inside the source folder, present on disk, and language-matched by suffix.",
        "Manifest dependencies/inputs/outputs must be lists; invalid candidate metadata is surfaced as warnings or import errors.",
        "Import copies a ready candidate into workspaces/<id>/tools/<language>/<tool-id>/ and rewrites a normalized tool.yaml.",
        "Workspace load requires the normalized manifest fields and an existing entrypoint before invocation can be prepared.",
    ],
    "llm_authoring_rule": "When asked to create a tool, generate the folder under plugins/tools/<tool-directory>/ with tool.yaml plus the matching runner.py/runner.R; never save Python/R tools outside the documented source directory or workspace import directories.",
}


def build_tool_authoring_llm_context() -> dict[str, Any]:
    """Return the canonical Python/R tool authoring rules injected into LLM chat."""

    return dict(TOOL_AUTHORING_SPEC)


class _BuiltinTemplates(Mapping[tuple[ToolLanguage, str], dict[str, str]]):
    """Materialize the shipped tools on demand, not a second set of placeholders."""

    _sources: dict[tuple[ToolLanguage, str], str] = {
        ("python", "heatmap"): "heatmap",
        ("python", "umap"): "umap",
        ("r", "heatmap"): "r_heatmap",
        ("r", "umap"): "r_umap",
    }

    def __iter__(self) -> Iterator[tuple[ToolLanguage, str]]:
        return iter(self._sources)

    def __len__(self) -> int:
        return len(self._sources)

    def __contains__(self, key: object) -> bool:
        return key in self._sources

    def __getitem__(self, key: tuple[ToolLanguage, str]) -> dict[str, str]:
        root = Path(__file__).resolve().parents[2] / "plugins" / "tools" / self._sources[key]
        manifest = yaml.safe_load((root / MANIFEST_FILE).read_text(encoding="utf-8"))
        # Keep the historical short R IDs for existing add_builtin_tool callers.
        manifest["id"] = key[1]
        runner = "runner.py" if key[0] == "python" else "runner.R"
        return {
            MANIFEST_FILE: yaml.safe_dump(manifest, sort_keys=False, allow_unicode=True),
            "README.md": (root / "README.md").read_text(encoding="utf-8"),
            runner: (root / runner).read_text(encoding="utf-8"),
        }


BUILTIN_TEMPLATES = _BuiltinTemplates()
