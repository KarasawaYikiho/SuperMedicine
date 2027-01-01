"""Desktop setup and removal for the packaged SuperMedicine application.

The shared installer owns copying, rollback and inventory. This module only
previews and confirms an operation, then delegates it to the same services as
the command line. Importing it does not require a display.
"""

from __future__ import annotations

import json
import logging
import os
import sys
from collections.abc import Callable
from concurrent.futures import Future, ThreadPoolExecutor
from dataclasses import dataclass
from functools import partial
from pathlib import Path
from typing import Any

from core.logs.formatting import configure_console
from installer.component_installer import (
    ComponentDef,
    ComponentError,
    InstallService,
    checked_target,
    load_install_manifest,
    manifest_for_root,
)
from installer.entrypoint import (
    INSTALL_RECORD_NAME,
    INSTALL_RECORD_RELATIVE,
    install_selected_payload,
)

logger = logging.getLogger(__name__)

try:
    import tkinter as tk
    from tkinter import filedialog, messagebox, ttk

    _tkinter_available = True
except ImportError:
    _tkinter_available = False


_TITLES = {
    "cli": "核心与命令行",
    "web": "浏览器工作台",
    "tui": "终端界面",
    "gui": "桌面应用",
}
_HINTS = {
    "cli": "程序运行和命令行工具所需的文件。",
    "web": "在本机浏览器中管理文献、对话和设置。",
    "tui": "使用键盘在终端中工作。另需 Bun 和前端依赖。",
    "gui": "从独立窗口打开工作台，同时需要浏览器组件。",
}


def _find_install_json() -> Path | None:
    """Only use the payload assembled for installation inside a frozen bundle."""
    bundle_root = getattr(sys, "_MEIPASS", None)
    if bundle_root:
        root = Path(bundle_root)
        if (root / "release_payload").is_dir():
            root = root / "release_payload"
    else:
        root = Path(__file__).resolve().parents[1]
    manifest = manifest_for_root(root)
    return manifest if manifest.is_file() else None


def _service_for_manifest(manifest: Path) -> InstallService:
    root = manifest.parent
    if root.name == "resources" and root.parent.name == "installer":
        root = root.parents[1]
    if getattr(sys, "frozen", False):
        from installer.exe_release import validate_release_payload_root

        validate_release_payload_root(root)
    return InstallService.from_manifest(manifest, source_root=root)


def _default_install_path() -> str:
    """Keep persistent files separate from a checkout or temporary bundle."""
    if sys.platform == "win32" or getattr(sys, "frozen", False):
        base = Path(os.environ.get("LOCALAPPDATA") or Path.home() / "AppData" / "Local")
    else:
        base = Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local" / "share")
    return str(base / "SuperMedicine")


class _SetupError(ValueError):
    """Only messages written here are shown verbatim in the graphical interface."""


def _expand_short_names(path: Path) -> Path:
    """Expand Windows 8.3 components without following links or junctions."""
    if sys.platform != "win32" or "~" not in str(path):
        return path
    import ctypes

    # GetLongPathNameW requires an existing prefix. A new installation may
    # create several levels below a short %TEMP% or user profile path.
    prefix = path
    while not prefix.exists() and prefix != prefix.parent:
        prefix = prefix.parent
    expand = ctypes.WinDLL("kernel32", use_last_error=True).GetLongPathNameW
    expand.argtypes = (ctypes.c_wchar_p, ctypes.c_wchar_p, ctypes.c_uint32)
    expand.restype = ctypes.c_uint32
    buffer = ctypes.create_unicode_buffer(32768)
    length = expand(str(prefix), buffer, len(buffer))
    if not 0 < length < len(buffer):
        raise _SetupError("无法确认安装目录的完整路径。")
    return Path(buffer.value) / path.relative_to(prefix)


def _destination(path: Path, source: Path | None = None) -> Path:
    if not path.is_absolute() or path == path.parent or ".." in path.parts:
        raise _SetupError("请指定完整的子目录路径，不能选择磁盘根目录。")
    root = path.resolve()
    if root != _expand_short_names(path) or path.is_symlink() or (root.exists() and not root.is_dir()):
        raise _SetupError("请选择实际目录，不能使用文件、链接或目录联接。")
    bundle = getattr(sys, "_MEIPASS", None)
    if (source and root.is_relative_to(source.resolve())) or (
        bundle and root.is_relative_to(Path(bundle).resolve())
    ):
        raise _SetupError("请在安装包或源码目录之外选择独立的安装目录。")
    return root


def _toggle(
    components: dict[str, ComponentDef], selected: set[str], changed: str
) -> set[str]:
    """Reconcile dependencies after a click. The service still validates the result."""
    selected = selected | {name for name, item in components.items() if item.required}
    if changed in selected:
        pending = [changed]
        while pending:
            for dep in components[pending.pop()].dependencies:
                if dep not in components:
                    raise _SetupError("安装包中的组件依赖缺失，请重新获取完整安装包。")
                if dep not in selected:
                    selected.add(dep)
                    pending.append(dep)
    else:
        pending = [changed]
        while pending:
            removed = pending.pop()
            for name, item in components.items():
                if name in selected and removed in item.dependencies:
                    if item.required:
                        raise _SetupError("必选组件依赖此项，不能取消选择。")
                    selected.remove(name)
                    pending.append(name)
    return selected


def _names(selected: tuple[str, ...]) -> str:
    return "、".join(_TITLES.get(key, key) for key in selected)


@dataclass(frozen=True)
class _Plan:
    root: Path
    selected: tuple[str, ...]
    count: int
    removal: tuple[str, ...] = ()

    @property
    def confirmation(self) -> str:
        if self.removal:
            summary = f"将移除 {self.count} 个已登记的程序及缓存文件。"
            note = "工作区和配置将保留。请先关闭正在运行的程序。"
        else:
            summary = f"安装或更新所选组件，共核对 {self.count} 个文件。"
            note = "仅更新已登记的程序文件，保留工作区和配置。"
        return f"{self.root}\n\n{_names(self.selected)}\n{summary}\n\n{note}"


def _install_plan(
    service: InstallService, target: Path, selected: tuple[str, ...]
) -> _Plan:
    root = _destination(target, service.source_root)
    if not selected:
        raise _SetupError("请至少选择一个组件。")
    checked_target(root, INSTALL_RECORD_RELATIVE)
    result = service.install(list(selected), root, dry_run=True, overwrite=True)
    if result["status"] != "dry-run" or not result["file_count"]:
        raise _SetupError("没有可安装的文件，请使用完整的安装包。")
    return _Plan(root, selected, result["file_count"])


def _removal_plan(target: Path) -> _Plan:
    """Validate ownership before asking the user or touching any files."""
    from uninstall_entry import uninstall

    root = _destination(target)
    record_path = checked_target(root, INSTALL_RECORD_RELATIVE)
    manifest = load_install_manifest(checked_target(root, Path("install.json")))
    invalid = "未找到匹配的安装记录和组件清单，请选择原安装目录。"
    if not record_path.is_file() or manifest.get("name") != INSTALL_RECORD_NAME:
        raise _SetupError(invalid)
    record = json.loads(record_path.read_text(encoding="utf-8"))
    if (
        not isinstance(record, dict)
        or record.get("name") != INSTALL_RECORD_NAME
        or record.get("install_dir") != str(root)
    ):
        raise _SetupError(invalid)
    components = record.get("installed_components")
    inventory = record.get("payload_files")
    if (
        not isinstance(components, list)
        or not components
        or any(not isinstance(key, str) or key not in _TITLES for key in components)
        or not isinstance(inventory, list)
        or not inventory
        or any(not isinstance(name, str) or not name.strip() for name in inventory)
    ):
        raise _SetupError(invalid)
    selected = tuple(dict.fromkeys(components))
    preview = uninstall(
        root, components=selected, dry_run=True, preserve_user_data=True
    )
    planned = preview["planned"]
    if (
        preview["status"] != "dry-run"
        or not planned
        or preview.get("residuals")
        or any(
            reason.startswith(("outside-project:", "preserved-user-data-overlap:"))
            for reason in preview["skipped"]
        )
    ):
        raise _SetupError("无法安全移除已登记的程序文件，请检查原安装目录和文件类型。")
    owned = set(inventory)
    if any(
        item["reason"] != "recorded-installer-cache" and item["path"] not in owned
        for item in planned
    ):
        raise _SetupError("待移除的文件与安装记录不符，已停止操作。")
    paths = tuple(item["path"] for item in planned)
    # Do not delete the manifest and retire component ownership when selectors
    # are incomplete. Missing files are fine, existing files must be accounted for.
    for entry in owned.difference(paths):
        relative = Path(entry)
        if (
            relative.anchor
            or ".." in relative.parts
            or checked_target(root, relative).exists()
        ):
            raise _SetupError("文件清单与组件定义不一致，已停止卸载。")
    return _Plan(root, selected, len(planned), paths)


def _execute(plan: _Plan, service: InstallService | None = None) -> dict[str, Any]:
    if plan.removal:
        from uninstall_entry import uninstall

        if _removal_plan(plan.root) != plan:
            raise _SetupError("卸载清单已变化，请重新确认要移除的组件。")
        return uninstall(
            plan.root, components=plan.selected, yes=True, preserve_user_data=True
        )
    if service is None:
        raise _SetupError("组件清单不可用，请使用完整安装包。")
    root = _destination(plan.root, service.source_root)
    return install_selected_payload(service, list(plan.selected), root)


def _summary(result: dict[str, Any]) -> tuple[str, str]:
    if result["status"] == "removed":
        if not result["removed"]:
            raise _SetupError("没有移除任何文件，请重新核对安装目录。")
        return (
            "卸载完成",
            f"已移除 {len(result['removed'])} 个文件，工作区和配置已保留。",
        )
    if result["status"] == "removed-with-residuals":
        raise _SetupError(
            f"已移除 {len(result['removed'])} 个文件，仍有 {len(result['residuals'])} 项未清理。"
            "请关闭程序，保留原安装目录和安装记录后重试。"
        )
    if result["status"] != "copied":
        raise _SetupError("操作未完成，请检查安装包和目录后重试。")
    files = result.get("payload_files", [])
    if "SuperMedicineGUI.exe" in files:
        launch = "打开安装目录中的 SuperMedicineGUI.exe 即可启动。"
    elif "dist/SuperMedicine.exe" in files:
        launch = r"在安装目录中运行 dist\SuperMedicine.exe status 检查状态。"
    else:
        launch = "在安装目录中运行 python cli_entry.py status 检查状态。"
    return (
        "安装完成",
        f"已写入 {result['changed_count']} 个文件，跳过 {result['unchanged_count']} 个相同文件。\n{launch}",
    )


class _InstallerGUI:
    """Keep the path, selected components and operation visible throughout setup."""

    def __init__(self, root: tk.Tk) -> None:
        self._root = root
        self._busy = False
        self._controls: list[ttk.Widget] = []
        self._check_vars: dict[str, tk.BooleanVar] = {}
        self._selection: set[str] = set()
        self._service: InstallService | None = None
        self._workers = ThreadPoolExecutor(max_workers=1, thread_name_prefix="setup")
        self._path_var = tk.StringVar(root, value=_default_install_path())
        self._status = tk.StringVar(root, value="准备就绪")
        self._total = tk.StringVar(root)
        try:
            config = _find_install_json()
            if config:
                service = _service_for_manifest(config)
                defaults = service.default_selection()
                service.validate(defaults)
                if defaults:
                    self._selection = set(defaults)
                    self._service = service
        except (OSError, KeyError, ValueError, RuntimeError) as exc:
            logger.warning("组件清单不可用 (%s)", type(exc).__name__)

        root.title("SuperMedicine · 安装与维护")
        root.geometry(
            f"{min(760, root.winfo_screenwidth() - 40)}x{min(690, root.winfo_screenheight() - 100)}"
        )
        root.minsize(550, 380)
        root.protocol("WM_DELETE_WINDOW", self._close)
        root.bind("<Escape>", lambda event: self._close())
        self._build_ui()
        self._sync_selection()
        if self._service is None:
            self._status.set("安装包不可用")
            self._install_btn.state(["disabled"])

    def _build_ui(self) -> None:
        root = self._root
        style = ttk.Style(root)
        if "clam" in style.theme_names():
            style.theme_use("clam")
        paper, ink, muted, pine = "#ffffff", "#172828", "#516466", "#10685e"
        family = "Microsoft YaHei UI" if sys.platform == "win32" else "sans-serif"
        self._font = (family, 10)
        bold = (family, 11, "bold")
        style.configure(".", font=self._font, background=paper, foreground=ink)
        style.configure("TCheckbutton", font=bold, padding=(0, 3))
        style.map(
            "TCheckbutton",
            background=[("active", "#e5f3ef")],
            foreground=[("disabled", muted)],
        )
        style.configure("TEntry", padding=9, fieldbackground=paper)
        style.configure(
            "TButton", padding=(16, 9), width=0, background="#eff3f3", borderwidth=0
        )
        style.map("TButton", background=[("active", "#deefeb")])
        style.configure("Action.TButton", background=pine, foreground=paper, font=bold)
        style.map(
            "Action.TButton",
            background=[("disabled", "#d8e3e2"), ("active", "#075449")],
            foreground=[("disabled", muted)],
        )
        style.configure("Remove.TButton", foreground="#a03830", background=paper)
        style.configure(
            "Horizontal.TProgressbar",
            troughcolor="#deefeb",
            background=pine,
            thickness=4,
            borderwidth=0,
        )
        banner = tk.Frame(root, bg="#113e39", padx=26, pady=17)
        banner.pack(fill="x")
        tk.Label(
            banner,
            text="SuperMedicine",
            bg="#113e39",
            fg=paper,
            font=(family, 17, "bold"),
        ).pack(side="left")
        tk.Label(banner, text="安装与维护", bg="#113e39", fg="#c8e8de", font=bold).pack(
            side="right"
        )
        footer = ttk.Frame(root, padding=(26, 15))
        footer.pack(side="bottom", fill="x")
        track = tk.Frame(root, height=5, bg="#deefeb")
        track.pack(side="bottom", fill="x")
        self._progress = ttk.Progressbar(track, mode="indeterminate")
        self._progress.place(relwidth=1, relheight=1)
        self._install_btn = ttk.Button(
            footer, text="安装或更新", style="Action.TButton", command=self._install
        )
        self._install_btn.pack(side="right")
        close = ttk.Button(footer, text="关闭", command=self._close)
        close.pack(side="right", padx=12)
        remove = ttk.Button(
            footer, text="卸载…", style="Remove.TButton", command=self._remove
        )
        remove.pack(side="left")
        ttk.Label(footer, textvariable=self._status, foreground=muted).pack(
            side="left", padx=9
        )
        self._controls.extend((self._install_btn, remove, close))

        # Keep actions reachable at high DPI and on short displays.
        viewport = tk.Canvas(root, bg=paper, highlightthickness=0)
        scroll = ttk.Scrollbar(root, orient="vertical", command=viewport.yview)
        scroll.pack(side="right", fill="y")
        viewport.configure(yscrollcommand=scroll.set)
        viewport.pack(fill="both", expand=True)
        body = ttk.Frame(viewport, padding=(26, 18))
        window = viewport.create_window(0, 0, window=body, anchor="nw")

        def fit(event: tk.Event) -> None:
            width = viewport.winfo_width()
            viewport.itemconfigure(window, width=width)
            viewport.configure(
                scrollregion=(
                    0,
                    0,
                    width,
                    max(viewport.winfo_height(), body.winfo_reqheight()),
                )
            )

        viewport.bind("<Configure>", fit)
        body.bind("<Configure>", fit)
        root.bind(
            "<MouseWheel>",
            lambda e: viewport.yview_scroll(-1 if e.delta > 0 else 1, "units"),
        )
        root.bind("<Button-4>", lambda e: viewport.yview_scroll(-1, "units"))
        root.bind("<Button-5>", lambda e: viewport.yview_scroll(1, "units"))
        root.bind(
            "<FocusIn>", lambda e: self._reveal(viewport, body, e.widget), add="+"
        )

        ttk.Label(body, text="安装目录", font=bold).pack(anchor="w")
        row = ttk.Frame(body)
        row.pack(fill="x", pady=(8, 6))
        path = ttk.Entry(row, textvariable=self._path_var, font=self._font)
        browse = ttk.Button(row, text="浏览…", command=self._browse)
        browse.pack(side="right", padx=(10, 0))
        path.pack(side="left", fill="x", expand=True)
        self._controls.extend((path, browse))
        ttk.Label(
            body,
            text="新安装请选择空目录。更新或卸载时，选择原安装目录。",
            foreground=muted,
            wraplength=440,
        ).pack(anchor="w")
        row = ttk.Frame(body)
        row.pack(fill="x", pady=(22, 8))
        ttk.Label(row, text="安装组件", font=bold).pack(side="left")
        ttk.Label(row, textvariable=self._total, foreground=pine).pack(side="right")
        if self._service is None:
            ttk.Label(
                body,
                text="缺少有效的组件清单。请完整解压安装包后重试。\n仍可选择已安装的目录进行卸载。",
                foreground="#a03830",
                wraplength=440,
            ).pack(anchor="w", pady=14)
        else:
            for name, item in self._service.components.items():
                ttk.Separator(body).pack(fill="x")
                row = ttk.Frame(body)
                row.pack(fill="x", pady=6)
                var = self._check_vars[name] = tk.BooleanVar(root)
                check = ttk.Checkbutton(
                    row,
                    text=_TITLES.get(name, name),
                    variable=var,
                    command=partial(self._changed, name),
                )
                check.pack(anchor="w")
                if item.required:
                    check.state(["disabled"])
                    ttk.Label(row, text="必选", foreground=pine).place(
                        relx=1, rely=0, anchor="ne"
                    )
                else:
                    self._controls.append(check)
                hint = ttk.Label(
                    row,
                    text=_HINTS.get(name, item.description),
                    foreground=muted,
                    wraplength=440,
                )
                hint.pack(anchor="w", padx=(22, 0))
        ttk.Label(
            body,
            text="更新只处理所选组件。取消勾选会保留原有组件。\n卸载会移除全部已登记的程序组件，保留工作区和配置。",
            foreground=pine,
            background="#e5f3ef",
            padding=(12, 10),
            wraplength=440,
        ).pack(fill="x", pady=(12, 0))

    @staticmethod
    def _reveal(viewport: tk.Canvas, body: ttk.Frame, widget: tk.Misc) -> None:
        if not str(widget).startswith(str(body) + "."):
            return
        top = widget.winfo_rooty() - viewport.winfo_rooty()
        if top < 0 or top + widget.winfo_height() > viewport.winfo_height():
            viewport.yview_moveto(
                (widget.winfo_rooty() - body.winfo_rooty())
                / max(1, body.winfo_height())
            )

    def _sync_selection(self) -> None:
        for name, var in self._check_vars.items():
            var.set(name in self._selection)
        self._total.set(
            f"已选 {len(self._selection)} / {len(self._check_vars)}"
            if self._check_vars
            else ""
        )

    def _changed(self, name: str) -> None:
        if self._service is None or self._busy:
            return
        before = self._selection
        try:
            selected = _toggle(
                self._service.components,
                {k for k, v in self._check_vars.items() if v.get()},
                name,
            )
            self._service.validate(sorted(selected))
            self._selection = selected
            if len(before ^ selected) > 1:
                self._status.set("已联动依赖组件")
        except (ValueError, KeyError) as exc:
            self._error(exc)
        self._sync_selection()

    def _browse(self) -> None:
        chosen = filedialog.askdirectory(
            parent=self._root, title="选择安装目录", mustexist=False
        )
        if chosen:
            self._path_var.set(str(Path(chosen)))

    def _install(self) -> None:
        if not self._busy and self._service:
            self._start(
                "正在核对组件",
                partial(
                    _install_plan,
                    self._service,
                    Path(self._path_var.get().strip()),
                    tuple(sorted(self._selection)),
                ),
                self._confirm,
            )

    def _remove(self) -> None:
        if not self._busy:
            self._start(
                "正在核对记录",
                partial(_removal_plan, Path(self._path_var.get().strip())),
                self._confirm,
            )

    def _confirm(self, plan: _Plan) -> None:
        title = "确认卸载全部组件" if plan.removal else "确认安装或更新"
        if not messagebox.askyesno(
            title, plan.confirmation, default="no", parent=self._root
        ):
            self._idle("操作已取消")
            return
        self._start(
            "正在卸载" if plan.removal else "正在安装",
            partial(_execute, plan, self._service),
            self._finish,
        )

    def _start(
        self, text: str, work: Callable[[], Any], done: Callable[[Any], None]
    ) -> None:
        if not self._busy:
            for control in self._controls:
                control.state(["disabled"])
            self._progress.start(12)
        self._busy = True
        self._status.set(text)
        self._poll(self._workers.submit(work), done)

    def _poll(self, future: Future[Any], done: Callable[[Any], None]) -> None:
        # Even root.after() is a Tcl call. The worker never touches a widget.
        if not future.done():
            self._root.after(50, self._poll, future, done)
            return
        try:
            done(future.result())
        except Exception as exc:
            self._error(exc)

    def _idle(self, status: str) -> None:
        self._progress.stop()
        self._busy = False
        for control in self._controls:
            control.state(["!disabled"])
        if self._service is None:
            self._install_btn.state(["disabled"])
        self._status.set(status)

    def _finish(self, result: dict[str, Any]) -> None:
        title, detail = _summary(result)
        self._idle(title)
        messagebox.showinfo(title, detail, parent=self._root)

    def _error(self, exc: Exception) -> None:
        self._idle("操作未完成")
        if isinstance(exc, _SetupError):
            detail = str(exc)
        elif isinstance(exc, PermissionError):
            detail = "文件被占用或目录不可写。请先关闭程序并检查目录权限。"
        elif isinstance(exc, ComponentError) and "Unmanaged" in str(exc):
            detail = "目录中已有同名的个人文件。请选择空目录，或核对原安装记录。"
        else:
            detail = "请核对安装包、原安装记录、可用空间和目录权限后重试。"
        logger.warning("安装维护操作未完成 (%s)", type(exc).__name__)
        messagebox.showerror("操作未完成", detail, parent=self._root)

    def _close(self) -> None:
        if self._busy:
            self._status.set("请等待操作结束")
            return
        self._workers.shutdown(wait=False)
        self._root.destroy()


def launch_gui_installer() -> None:
    """Start the graphical interface, or report the non-graphical fallback."""
    fallback = "无法打开图形界面，请在完整安装目录中运行 python install.py。"
    if not _tkinter_available:
        raise RuntimeError(fallback)
    try:
        root = tk.Tk()
    except tk.TclError as exc:
        raise RuntimeError(fallback) from exc
    _InstallerGUI(root)
    root.mainloop()


def installer_self_test() -> dict[str, Any]:
    """Validate frozen resources and storage without opening a window."""

    manifest = _find_install_json()
    service: InstallService | None = None
    if manifest is not None:
        try:
            service = _service_for_manifest(manifest)
        except (OSError, KeyError, ValueError):
            service = None
    complete = False
    if service is not None:
        try:
            preview = service.install(
                service.default_selection(),
                service.source_root / ".preview",
                dry_run=True,
            )
            complete = preview["status"] == "dry-run" and preview["file_count"] > 0
        except (OSError, ValueError):
            pass
    persistent_path = Path(_default_install_path()).expanduser().resolve()
    raw_bundle_root = getattr(sys, "_MEIPASS", None)
    bundle_root = Path(raw_bundle_root).resolve() if raw_bundle_root else None
    checks = {
        "tkinter": _tkinter_available,
        "manifest": manifest is not None and manifest.is_file(),
        "install_service": service is not None,
        "components": service is not None and bool(service.components),
        "complete_payload": complete,
        "persistent_path_outside_bundle": (
            bundle_root is None or not persistent_path.is_relative_to(bundle_root)
        ),
    }
    return {
        "ok": all(checks.values()),
        "checks": checks,
        "manifest": str(manifest) if manifest else None,
        "persistent_path": str(persistent_path),
        "bundle_root": str(bundle_root) if bundle_root else None,
    }


def _remove_installed_components(target: Path, *, confirmed: bool) -> int:
    plan = _removal_plan(target)
    if not confirmed:
        if not _tkinter_available:
            return 2
        try:
            accepted = messagebox.askyesno(
                "确认卸载全部组件", plan.confirmation, default="no"
            )
        except tk.TclError:
            return 2
        if not accepted:
            return 2
    result = _execute(plan)
    return 0 if result["status"] == "removed" and result["removed"] else 1


def main(argv: list[str] | None = None) -> int:
    """CLI entry-point for python -m installer.gui_installer."""
    configure_console()
    args = list(sys.argv[1:] if argv is None else argv)
    if args == ["--self-test"]:
        report = installer_self_test()
        print(json.dumps(report, ensure_ascii=False))
        return 0 if report["ok"] else 1

    install = len(args) == 2 and args[0] == "--install-dir"
    remove = (
        len(args) >= 2 and args[0] == "--uninstall-dir" and args[2:] in ([], ["--yes"])
    )
    if (install or remove) and args[1].strip():
        destination = Path(args[1])
        if (
            not destination.is_absolute()
            or destination == destination.parent
            or ".." in destination.parts
        ):
            return 2
        try:
            if remove:
                return _remove_installed_components(
                    destination, confirmed=len(args) == 3
                )
            manifest = _find_install_json()
            if manifest is None:
                return 1
            service = _service_for_manifest(manifest)
            target = _destination(destination, service.source_root)
            result = install_selected_payload(
                service, service.default_selection(), target
            )
        except (OSError, KeyError, ValueError, RuntimeError):
            logger.error("操作未完成，请检查安装包、安装记录和目录权限。")
            return 1
        return 0 if result["status"] == "copied" else 1
    if args:
        logger.error(
            "用法：gui_installer.py [--self-test | --install-dir PATH | --uninstall-dir PATH [--yes]]",
            extra={"event": "INSTALLER_INVALID_ARGUMENTS"},
        )
        return 2
    try:
        launch_gui_installer()
    except RuntimeError as exc:
        logger.error("%s", exc, extra={"event": "INSTALLER_GUI_FAILED"})
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
