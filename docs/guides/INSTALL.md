# Install, update or remove

SuperMedicine **Beta0.5.0**.

[简体中文操作指南](WEB.md) · [First workspace](getting-started.md) · [Troubleshooting](#troubleshooting)

## Windows archive

1. Download the ZIP and its `.sha256` file together. Run `Get-FileHash .\download.zip` with the actual archive name. Compare the SHA-256 digest with the checksum file. Stop if they differ.
2. Extract the entire ZIP. Run `SuperMedicineInstaller.exe`, keep the default components and choose a **separate**, writable folder. The suggested location is `%LOCALAPPDATA%\SuperMedicine`. The GUI needs the Web component.
3. In the installed folder, start `SuperMedicineGUI.exe`. The Windows binaries include Python. To use the command line, open PowerShell there:

```powershell
.\dist\SuperMedicine.exe status
.\dist\SuperMedicine.exe diagnose
```

The installer does not add `supermedicine` to PATH. It does not need model credentials. Keep the original installer for updates or removal.

## Default install and automation

### Source or Wheel

Use an isolated Python environment. The test matrix covers Python 3.10–3.13.

```sh
git clone https://github.com/KarasawaYikiho/SuperMedicine.git
cd SuperMedicine
python -m venv .venv
```

Activate with `.\.venv\Scripts\Activate.ps1` in PowerShell or `source .venv/bin/activate` in Bash. Then run:

```sh
python -m pip install -e .
supermedicine status
supermedicine permission status
```

For the Python desktop launcher, install `python -m pip install -e ".[desktop]"` and run `supermedicine-gui`. For a Wheel, replace `-e .` with the downloaded `.whl` path. A Wheel installs packages, not Windows EXEs.

Ordinary users who want a **separate program copy** run `python install.py` with no flags. The only
question is the installation directory. Existing installs are updated without replacing user configuration or workspaces. Selecting the checkout itself keeps the source in place. Copying files does not install Python dependencies: run `python cli_entry.py status` from the copy using the prepared environment.

### OpenTUI

The Windows CLI EXE bundles the renderer, but still needs **Bun**. With Bun on PATH, run `.\dist\SuperMedicine.exe tui` from the installed folder.

For source or Wheel use, install npm and Bun, then use the directory containing `package-lock.json`. In a Wheel this is `core/tui` inside the installed package. The locked renderer is `@opentui/core@0.4.3`.

```sh
npm ci
npm run opentui:smoke
supermedicine tui --dry-run
supermedicine tui
```

The dry run describes the launcher; only the smoke command starts the renderer. If Bun is not on PATH, set `SUPERMEDICINE_OPENTUI_JS_RUNTIME` to its executable. Node alone cannot host this renderer.

### Advanced automation / CI

For unattended Windows setup, pass an absolute directory. Wait for the windowed installer and check its exit code:

```powershell
$dir = Join-Path $env:LOCALAPPDATA "SuperMedicine"
$argsForSetup = '--install-dir "{0}"' -f $dir
$p = Start-Process .\SuperMedicineInstaller.exe -ArgumentList $argsForSetup -Wait -PassThru
if ($p.ExitCode -ne 0) { throw "Installation failed: $($p.ExitCode)" }
```

These switches belong to **Python** `install.py`, not the GUI installer. Use a staged release payload, not a live checkout, for extraction.

```powershell
python install.py --extract-release-to C:\Temp\SM --release-payload-root C:\Temp\Payload --exe-dry-run
python install.py --release-exe dist/SuperMedicine.exe --exe-dry-run
python install.py --release-gui-exe SuperMedicineGUI.exe --exe-dry-run
```

`--exe-dry-run` previews file copies, **not** configuration changes from `--init`. For scripted setup with an existing installation choose an explicit `--if-installed` policy. See `python install.py --help`.

## Update or remove

Close the apps first. Back up `workspaces` and `.supermedicine`, including external state configured through `SM_CONFIG`. For an update, rerun the new installer against the same folder. Unselected components are not implicitly uninstalled.

- **Without Python:** from the original extraction directory run `.\SuperMedicineInstaller.exe --uninstall-dir "C:\Path To\SuperMedicine"` and confirm the program-file count. Supply `--yes` only for an intentional unattended removal.
- **With Python:** in the installed directory, preview `python uninstall_entry.py --dry-run`, then run `python uninstall_entry.py` and confirm. The separate `--purge-user-data` option is irreversible; preview with `--dry-run` first.
- **Python package:** `python -m pip uninstall supermedicine` removes the package from the active environment, not your checkout or research data.

Normal removal keeps workspaces and configuration. To remove selected components, preview the exact list first: `python uninstall_entry.py --components gui,web --dry-run`. Use only installed names. Remove dependents together (GUI needs Web; Web and TUI need CLI). If a file is in use, close the app and retry; keep the installation record and manifest in place.

## Troubleshooting

| Symptom | Next step |
| --- | --- |
| `ModuleNotFoundError: No module named 'installer'` | Extract the entire ZIP again. Keep entry scripts beside `installer/`. |
| `Exe source does not exist` | Verify `dist/SuperMedicine.exe` and `SuperMedicineGUI.exe` in the extracted folder. |
| Unknown `supermedicine` command | Activate the environment, use `python -m cli` from source, or use the installed EXE. |
| File conflict | Close the app. Choose the recorded installation directory or an empty folder, not the extracted archive. |
| No model configured | [Add a provider](getting-started.md) after installation. Import and status need no key. |
