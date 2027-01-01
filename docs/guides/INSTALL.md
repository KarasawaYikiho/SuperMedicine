# Install, update or remove

SuperMedicine **v0.6.0**.

[简体中文操作指南](WEB.md) · [First workspace](getting-started.md) · [Troubleshooting](#troubleshooting)

<a id="native"></a>
## Rust edition for Windows

Download the ZIP and its `.sha256` file from the [Releases page](https://github.com/KarasawaYikiho/SuperMedicine/releases). Compare the SHA-256 digest with `Get-FileHash`, then extract the entire ZIP. Open `SuperMedicineNative.exe` for the Rust desktop app, which uses Microsoft Edge WebView2. The compatibility installer and Python Wheel manage separate installations. Run these commands from the extracted folder.

```powershell
.\SuperMedicineNative.exe --version
.\SuperMedicineNative.exe status
.\SuperMedicineNative.exe workspace init -w demo --name "Literature review"
.\SuperMedicineNative.exe paper import .\article.pdf -w demo
.\SuperMedicineNative.exe paper search "follow-up" -w demo
.\SuperMedicineNative.exe web --port 8000
```

Visit <http://127.0.0.1:8000> and press Ctrl+C in the terminal to stop the server. Use `desktop` for the Windows window or `tui -w demo` for a terminal. Set `SM_DATA_DIR` or pass `--data-dir` consistently to choose a private data directory. Otherwise data lives under the current user's local SuperMedicine data directory in `native`. Stop all instances before copying the whole directory for backup.

### Study records

Back up the native data directory before upgrading. Opening a version 1 library upgrades it to schema 2 in one transaction. To return to an older application, restore the matching backup in a separate directory.

Open **实验** to find a template by category, name or abbreviation. Both editions can open and export JSON records. The native app also saves records to the selected workspace. File references are text, so archive the original files separately. For the native CLI, use `experiment-record templates`, `experiment-record list -w demo` and `experiment-record export ID -w demo`.

### Import an existing library

Back up the original project first. For a project containing `workspaces/review/workspace.yaml`, run the following with the **project root** and an ID that does not yet exist in the native library.

```powershell
.\SuperMedicineNative.exe workspace migrate "D:\Research\LegacyProject" -w review
.\SuperMedicineNative.exe paper list -w review
```

Import reads originals and paper metadata, verifies file identities and rebuilds the index locally. A conflict or an incomplete archive aborts the transaction. Check paper counts, page text and search results before switching. Keep the original project for separate experience notes, previous conversations, credentials, tools and checkpoints. Changes do not sync in either direction.

### Models and privacy

Local search does not require a model. Prefer process-scoped `SM_LLM_PROVIDER`, `SM_LLM_MODEL`, `SM_LLM_BASE_URL`, `SM_LLM_API_FORMAT` and `SM_LLM_API_KEY` for a model profile. An explicit `SM_CONFIG` can supply compatible settings. On Windows, keys saved through the native UI or `llm add --key-stdin` are encrypted with Windows DPAPI for the current user. On first open, older native plaintext keys are upgraded in a transaction. After moving a native database to another account or computer, replace or explicitly clear any unavailable key. Old backups and external configuration files are unchanged. Other platforms store saved keys in local SQLite without additional encryption. Restrict access to the data directory and backups.

Review the destination before consenting to a remote answer. The question and matching evidence leave this computer. Online literature searches and metadata updates send the query or identifiers to the selected service. Do not submit identifying patient information.

### Install, update or remove the native app

Close installed copies first. Run these commands from a separate copy. Preview the target and check the reported action before continuing. For an update, repeat the install steps with the new executable and the same target.

```powershell
$target = Join-Path $env:LOCALAPPDATA "SuperMedicineNativeApp"
.\SuperMedicineNative.exe install $target --dry-run
.\SuperMedicineNative.exe install $target
```

The installed executable is named `SuperMedicine.exe` in the selected folder. Run `license --third-party` to read its dependency notices. Keep the installation receipt. Removal checks ownership and leaves research data and other files intact.

```powershell
.\SuperMedicineNative.exe uninstall $target --dry-run
.\SuperMedicineNative.exe uninstall $target --confirm
```

If the application reports a rollback conflict or pending cleanup, preserve the indicated backup directory until you have checked the installed files.

## Windows archive

Use these steps for the Python compatibility edition.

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

The Windows CLI EXE bundles the renderer. Install **Bun 1.3.14 or later** and put it on PATH, then run `.\dist\SuperMedicine.exe tui` from the installed folder.

For source or Wheel use, install **Node.js 26.4.0 or later** with npm and **Bun 1.3.14 or later**. CI uses Node.js 26 LTS and Bun 1.5.0. Use the directory containing `package-lock.json`. In a Wheel this is `core/tui` inside the installed package. The locked renderer is `@opentui/core@0.9.19`.

```sh
npm ci --ignore-scripts
npm run opentui:smoke
supermedicine tui --dry-run
supermedicine tui
```

The dry run describes the launcher. The smoke command starts the renderer. If Bun is outside PATH, set `SUPERMEDICINE_OPENTUI_JS_RUNTIME` to its executable for the Python launcher. The npm scripts call `bun` directly and require it on PATH.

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

`--exe-dry-run` previews file copies. Combining it with `--init` still writes configuration. Use `--if-installed update` to refresh recorded program files. A conflict with a file outside the inventory stops the update. If a separate `--project-dir` holds the configuration, the extracted program files remain registered under `--extract-release-to`. Manage removal of those two directories separately. Desktop copies outside the project must be removed separately. An existing desktop file requires an explicit installation policy. Only a previous copy recorded for this project can be updated automatically. Use `--exe-overwrite` only if you intend to replace a different file.

The `init` commands save provider settings supplied through `SM_LLM_*`, including the API key, to the local configuration. To keep the key in the environment, [configure a provider with `--api-key-env`](getting-started.md) instead. See `python install.py --help`.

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
