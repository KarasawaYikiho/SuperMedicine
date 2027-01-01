#!/usr/bin/env python3
"""Application facade and command-line entrypoint."""

from __future__ import annotations

import json
import logging
import multiprocessing
import os
import sys
from importlib import import_module
from pathlib import Path
from typing import Any

logger = logging.getLogger(__name__)
PROJECT_ROOT = Path(__file__).resolve().parents[1]


def required_runtime_snapshot(project_dir: Path) -> dict[str, Any]:
    """Load runtime diagnostics lazily so lightweight CLI commands stay usable."""
    from core.runtime_capabilities import required_runtime_snapshot as snapshot

    return snapshot(project_dir)

# Source and frozen entrypoints resolve imports from the repository/package root.
sys.path.insert(0, str(PROJECT_ROOT))

from cli.logging_setup import (  # noqa: E402
    _log_json,
)


def _load_release_exe_to_desktop():
    """Lazily load optional Exe release support only when explicitly requested."""

    entrypoint_dir = PROJECT_ROOT
    installer_dir = PROJECT_ROOT / "installer"
    release_module = installer_dir / "exe_release.py"
    if not installer_dir.is_dir() or not release_module.is_file():
        raise ValueError(
            "桌面 Exe 释放功能不可用: --release-exe requires a complete release package "
            "with installer/exe_release.py. "
            "请重新下载完整发布包，或从包含 installer/ 目录的完整源码/发布目录运行。"
        ) from None

    entrypoint_path = str(entrypoint_dir)
    if entrypoint_path not in sys.path:
        sys.path.insert(0, entrypoint_path)

    try:
        from installer.exe_release import release_exe_to_desktop
    except ModuleNotFoundError as exc:
        missing_module = exc.name or "installer.exe_release"
        raise ValueError(
            "桌面 Exe 释放功能不可用: release package is incomplete "
            f"(missing Python module: {missing_module}). "
            "请重新下载完整发布包，或从包含 installer/ 目录的完整源码/发布目录运行。"
        ) from None
    return release_exe_to_desktop


_FORWARDED_COMMAND_GROUPS = {
    "cli.commands.research": (
        "workspace_init",
        "workspace_list",
        "workspace_show",
        "workspace_delete",
        "paper_import",
        "paper_search",
        "paper_import_online",
        "paper_list",
        "paper_show",
        "paper_delete",
        "paper_edit",
        "paper_enrich",
        "experience_suggest",
        "experience_add",
        "experience_list",
        "experience_view",
        "experience_edit",
        "experience_delete",
        "experience_export",
    ),
    "cli.commands.tools": (
        "tool_init",
        "tool_list",
        "tool_scan",
        "tool_add",
        "tool_show",
        "tool_run",
        "experiment_start",
        "experiment_list",
        "experiment_context",
        "experiment_add_config",
        "experiment_show",
        "experiment_submit",
        "log_write",
        "log_list",
        "log_show",
        "log_location",
        "log_follow",
    ),
    "cli.commands.execution": ("llm_add", "llm_list", "llm_show", "llm_switch"),
    "cli.commands.system": (
        "settings_show",
        "settings_log_limit",
        "permission_status",
        "permission_set_mode",
        "permission_authorize",
        "permission_revoke",
        "multi_agent_status",
        "multi_agent_set",
        "self_evolve",
    ),
}

_FORWARDED_COMMANDS = {
    command: (module, command)
    for module, commands in _FORWARDED_COMMAND_GROUPS.items()
    for command in commands
}


def _show_task_result(result: dict[str, Any], *, full: bool) -> None:
    """Show a readable response on a terminal. Preserve redirected result envelopes."""
    if not full and sys.stderr.isatty():
        action = result.get("action")
        if action == "llm.chat" or result.get("status") in {"llm_error", "llm_configuration_error"}:
            from core.web.presentation import public_chat_result

            view = public_chat_result(result)
            if view["status"] == "success":
                logger.info("%s", view["display"], extra={"data_output": True})
            else:
                logger.error("%s", view["error"]["message"], extra={"event": "CLI_CHAT_FAILED"})
            return
        output = result.get("output")
        if action == "rag.query" and result.get("status") == "success" and isinstance(output, dict):
            if output.get("status") == "success" and output.get("items") == [] and not output.get("errors"):
                logger.info("未检索到匹配的文献。", extra={"event": "CLI_SEARCH_EMPTY"})
            else:
                _log_json(output)
            return
    _log_json(result)


class CLI:
    """SuperMedicine CLI"""

    def __init__(self, *, paths=None, application=None) -> None:
        self._paths = paths
        self._application = application

    @property
    def paths(self):
        if self._paths is None:
            from core.runtime_paths import RuntimePaths

            self._paths = RuntimePaths.resolve_for_command()
        return self._paths

    @property
    def application(self):
        if self._application is None:
            from core.application import ApplicationFacade

            self._application = ApplicationFacade(self.paths)
        return self._application

    def service(self, factory, **kwargs):
        """Construct a command service against the same paths as the application."""
        return factory(
            self.paths.project_root, config_path=self.paths.config_path, **kwargs
        )

    def __getattr__(self, name: str):
        try:
            module_name, function_name = _FORWARDED_COMMANDS[name]
        except KeyError as exc:
            raise AttributeError(name) from exc

        def forwarded(*args, **kwargs):
            return getattr(import_module(module_name), function_name)(
                self, *args, **kwargs
            )

        return forwarded

    def init(
        self,
        project_dir: Path,
        *,
        provider: str | None = None,
        base_url: str | None = None,
        api_key: str | None = None,
        model: str | None = None,
        release_exe: Path | None = None,
        desktop_dir: Path | None = None,
        exe_target_name: str | None = None,
        exe_overwrite: bool = False,
        exe_dry_run: bool = False,
    ) -> None:
        """初始化项目"""
        try:
            from installer.entrypoint import init_config
        except ModuleNotFoundError as exc:
            if exc.name not in {"installer", "installer.entrypoint"}:
                raise
            from install_entry import init_config

        init_config(
            project_dir,
            provider=provider,
            base_url=base_url,
            api_key=api_key,
            model=model,
        )
        logger.info("项目已初始化: %s", project_dir / ".supermedicine")
        override = os.environ.get("SM_CONFIG")
        if override and Path(override).expanduser().resolve() != (
            project_dir / ".supermedicine" / "config.yaml"
        ).resolve():
            logger.warning(
                "SM_CONFIG 仍指向其他配置；init 仅初始化项目配置，未覆盖外部文件。"
            )
        if release_exe is not None:
            release_exe_to_desktop = _load_release_exe_to_desktop()
            result = release_exe_to_desktop(
                exe_path=release_exe,
                desktop_dir=desktop_dir,
                target_filename=exe_target_name,
                overwrite=exe_overwrite,
                dry_run=exe_dry_run,
            )
            logger.info(
                "桌面 Exe 释放结果: status=%s target=%s",
                result["status"],
                result["target_path"],
            )

    def status(self, *, verbose: bool = False) -> None:
        """显示项目状态"""
        from core import PUBLIC_VERSION
        from core.services import PermissionLogSystemService

        service = self.service(PermissionLogSystemService, resource_root=self.paths.resource_root)
        snapshot = service.require_data(service.application_status())
        runtime = snapshot["required_runtime"]
        config = service.config
        config_path = self.paths.config_path
        logger.info(
            "SuperMedicine %s · Harness %s · RAG %s · Agents %s",
            PUBLIC_VERSION,
            "OK" if runtime["harness"]["healthy"] else "FAIL",
            "OK" if runtime["rag"]["healthy"] else "FAIL",
            runtime["agents"]["mode"],
            extra={"event": "CLI_RUNTIME_STATUS"},
        )

        if config.load_error:
            logger.error("配置读取异常，请修复配置后重试", extra={"event": "CLI_CONFIG_READ_FAILED"})
        elif not config_path.is_file():
            logger.warning("项目配置未初始化 (运行 'supermedicine init')", extra={"event": "CLI_CONFIG_MISSING"})
        elif verbose:
            logger.info(
                "配置 %s · 权限 %s (%s)",
                config_path,
                config.get_permission_mode_label(),
                config.get_file_access_config().get("mode"),
                extra={"event": "CLI_CONFIG_READY"},
            )
        if verbose:
            logger.info("发现 %s 个插件", snapshot["plugin_count"], extra={"event": "CLI_PLUGINS_DISCOVERED"})

    def test(self) -> dict[str, Any]:
        """Run maintainer tests when source assets exist; degrade cleanly in Wheels."""
        import subprocess
        from importlib.util import find_spec

        source_root = Path(__file__).resolve().parent
        if source_root.name == "cli":
            source_root = source_root.parent
        tests_dir = source_root / "tests"
        has_source_suite = (source_root / "pyproject.toml").is_file() and (
            tests_dir / "test_cli.py"
        ).is_file()
        if not has_source_suite or find_spec("pytest") is None:
            result: dict[str, Any] = {
                "status": "unavailable",
                "reason": (
                    "source_tests_not_installed"
                    if not has_source_suite
                    else "pytest_not_installed"
                ),
                "message": "The test command is for source maintainers.",
                "self_check_command": "supermedicine diagnose",
            }
            _log_json(result)
            return result
        if os.environ.get("PYTEST_CURRENT_TEST"):
            result = {
                "status": "unavailable",
                "reason": "source_test_run_already_active",
                "message": "Refusing to start a recursive pytest run.",
                "self_check_command": "supermedicine diagnose",
            }
            _log_json(result)
            return result

        completed = subprocess.run(
            [sys.executable, "-m", "pytest", str(tests_dir), "-v"],
            cwd=source_root,
            check=False,
        )
        result = {
            "status": "passed" if completed.returncode == 0 else "failed",
            "returncode": completed.returncode,
            "tests_dir": str(tests_dir),
        }
        _log_json(result)
        if completed.returncode:
            raise SystemExit(completed.returncode)
        return result

    def run(
        self,
        task: str,
        verbose: bool = False,
        plugin: str | None = None,
        action: str | None = None,
        params: dict | None = None,
        workspace: str | None = None,
        agents: str | None = None,
        *,
        json_output: bool = False,
    ) -> dict:
        """执行任务 — 真实执行用户任务与医疗插件"""
        from core.kernel import Kernel
        from permission.policy import ensure_default_policy_in
        from core.workspace import WorkspaceManager

        project_dir = self.paths.project_root
        execution_params = params
        if workspace is not None:
            workspace_info = WorkspaceManager(project_dir).get_workspace(workspace)
            workspace_context = {
                "id": workspace_info.id,
                "path": str(workspace_info.path),
                "metadata": workspace_info.metadata.to_dict(),
            }
            execution_params = dict(params or {})
            execution_params["_workspace"] = workspace_context
            if verbose:
                logger.info("工作区 %s", workspace_info.id, extra={"event": "CLI_WORKSPACE_SELECTED"})

        # 初始化 Kernel（集成 PermissionEngine）
        policies_dir = self.paths.data_root / "policies"
        ensure_default_policy_in(policies_dir, source_root=self.paths.resource_root)

        kernel = Kernel(
            config_path=self.paths.config_path,
            plugins_dir=self.paths.resource_root / "plugins",
            policies_dir=policies_dir,
            project_root=project_dir,
        )

        try:
            if verbose:
                logger.info(
                    "配置 %s · 权限策略 %s",
                    self.paths.config_path,
                    policies_dir,
                    extra={"event": "CLI_KERNEL_READY"},
                )

            execute_kwargs: dict[str, Any] = {
                "plugin_name": plugin,
                "action": action,
                "params": execution_params,
            }
            if agents is not None:
                execute_kwargs["use_agent_chain"] = agents == "multi"
            result = kernel.execute_task(task, **execute_kwargs)
        finally:
            close = getattr(kernel, "close", None)
            if close is not None:
                close()
        if verbose:
            logger.info(
                "agent=%s plugin=%s action=%s status=%s",
                result.get("agent", "alpha"),
                result.get("plugin"),
                result.get("action"),
                result.get("status"),
                extra={"event": "CLI_TASK_STATE"},
            )
        _show_task_result(result, full=verbose or json_output)
        return result

    def diagnose(self) -> dict:
        """Print secret-safe diagnostics for config, LLM, install artifacts, and audit log."""
        from core.services import PermissionLogSystemService

        service = self.service(
            PermissionLogSystemService, resource_root=self.paths.resource_root
        )
        result = service.require_data(service.system_diagnostics())
        _log_json(result)
        return result

    def tui(self, dry_run: bool = False):
        """启动中文 TUI 工作台；不会改变 CLI 默认工作区行为。"""
        from core.tui.app import launch_tui

        return launch_tui(dry_run=dry_run, project_root=self.paths.project_root)

    def web(
        self,
        host: str = "127.0.0.1",
        port: int = 8000,
        reload: bool = False,
        auth_token_file: str | Path | None = None,
    ):
        """Start web interface.

        Requires optional web dependencies: ``pip install supermedicine[web]``
        """
        from core.web.server import start_server

        start_server(
            host,
            port,
            reload=reload,
            auth_token_file=auth_token_file,
        )


from cli.parser import main as _cli_main  # noqa: E402


def main(argv: list[str] | None = None) -> None:
    """Run the CLI or the packaged bridge worker lifecycle self-test."""

    multiprocessing.freeze_support()
    arguments = list(sys.argv[1:] if argv is None else argv)
    if arguments == ["--bridge-self-test"]:
        from core.tui.bridge import bridge_worker_self_test

        report = bridge_worker_self_test()
        print(json.dumps(report, sort_keys=True))
        if not report["ok"]:
            raise SystemExit(1)
        return
    if arguments == ["--opentui-self-test"]:
        from core.tui.opentui_runtime import (
            automated_nav_opentui_runtime,
            full_page_interactions_opentui_runtime,
        )

        checks = (
            automated_nav_opentui_runtime(),
            full_page_interactions_opentui_runtime(),
        )
        for check in checks:
            sys.stdout.write(check.stdout)
            sys.stderr.write(check.stderr)
            if check.returncode:
                raise SystemExit(check.returncode)
        return
    _cli_main(arguments)

if __name__ == "__main__":
    main()
