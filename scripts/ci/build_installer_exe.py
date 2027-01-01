"""Build ``dist/SuperMedicineInstaller.exe`` from the preserved GUI installer."""

from __future__ import annotations

import subprocess
import sys
import tempfile
from pathlib import Path

_REPO_ROOT = Path(__file__).resolve().parents[2]
if str(_REPO_ROOT) not in sys.path:
    sys.path.insert(0, str(_REPO_ROOT))

from scripts.ci._pyinstaller_builder import PyInstallerTarget, build_executable  # noqa: E402
from scripts.ci.build_installer_payload import main as build_installer_payload  # noqa: E402

ENTRY_SCRIPT = "installer/gui_installer.py"
OUTPUT_NAME = "SuperMedicineInstaller"
DIST_DIR = "dist"


def main() -> None:
    root = _REPO_ROOT
    build_installer_payload()
    target = PyInstallerTarget(
        entry_script=ENTRY_SCRIPT,
        output_name=OUTPUT_NAME,
        data_items=(
            (".installer-payload-stage/release_payload", "release_payload"),
            "install.json", "installer", "core", "permission", "agents",
            "plugins", "adapters", "assets",
        ),
        hidden_imports=(
            "installer", "installer.gui_installer", "installer.component_installer",
            "core", "permission", "tkinter", "tkinter.ttk", "tkinter.filedialog",
            "tkinter.messagebox", "uninstall_entry",
        ),
        icon=root / 'assets' / 'logo.ico',
    )
    output = build_executable(root, target)
    if output is None:
        raise SystemExit("Installer build did not produce SuperMedicineInstaller.exe")
    # Windowed binaries must be awaited; never let the source checkout supply
    # a missing embedded manifest or payload.
    with tempfile.TemporaryDirectory(prefix="supermedicine-installer-self-test-") as cwd:
        def check(*args: str) -> None:
            subprocess.run([str(output), *args], cwd=cwd, timeout=120, check=True)

        check("--self-test")
        target_dir = Path(cwd).resolve(strict=True) / "Installed 应用"
        check("--install-dir", str(target_dir))
        note = target_dir / "workspaces" / "keep.txt"
        note.parent.mkdir(exist_ok=True)
        note.write_bytes(b"keep")
        check("--install-dir", str(target_dir))
        binaries = (target_dir / "dist/SuperMedicine.exe", target_dir / "SuperMedicineGUI.exe")
        if not all(p.is_file() for p in binaries) or not (target_dir / "docs/guides/WEB.md").is_file():
            raise SystemExit("Incomplete Windows installation")
        check("--uninstall-dir", str(target_dir), "--yes")
        if any(p.exists() for p in binaries) or note.read_bytes() != b"keep":
            raise SystemExit("Installer cleanup did not preserve the expected files")


if __name__ == "__main__":
    main()
