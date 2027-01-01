# Install, update or remove SuperMedicine

SuperMedicine **Beta0.6.2**.

[中文操作指南](WEB.md) · [First paper](getting-started.md) · [Troubleshooting](#troubleshooting)

| If you need… | Choose |
| --- | --- |
| A portable Windows app with built-in analysis and a local library | [Rust edition](#native) |
| An existing Python workspace, OpenTUI or Python/R tool integrations | [Windows compatibility installer](#windows-archive) |
| A Python environment for development or automation | [Source or Wheel](#source-or-wheel) |

<a id="verify"></a>
## Check a Windows download

Download the application ZIP and its matching `.zip.sha256` file from the same [release](https://github.com/KarasawaYikiho/SuperMedicine/releases). GitHub's **Source code** archives contain source files. For a ready-to-use Windows app, choose the ZIP named for SuperMedicine.

In PowerShell, open the download folder and enter the actual ZIP filename when prompted.

```powershell
$zip = Read-Host "ZIP filename"
$expected = ((Get-Content -LiteralPath "$zip.sha256" -Raw).Trim() -split '\s+')[0]
$actual = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash
if ($actual -ne $expected) { throw "Checksum mismatch" }
Expand-Archive -LiteralPath $zip -DestinationPath .\SuperMedicineDownload
```

Use a fresh extraction folder for each version. Open the folder inside `SuperMedicineDownload` containing the executables. Both desktop apps use Microsoft Edge WebView2. Keep the extracted folder separate from the installation and your data.

<a id="native"></a>
## Rust edition for Windows

Open `SuperMedicineNative.exe` directly. The portable app stores data in your Windows profile. The desktop, Web, terminal and command-line interfaces all read the same native storage directory.

```powershell
.\SuperMedicineNative.exe --version
.\SuperMedicineNative.exe status
.\SuperMedicineNative.exe web --port 8000
```

Open <http://127.0.0.1:8000>. Stop the server with Ctrl+C. For the terminal, run `.\SuperMedicineNative.exe tui`. To use a different data directory, set `SM_DATA_DIR` or pass `--data-dir` consistently to each launch.

### Import an existing library

Stop both editions and back up your project. If the original workspace lives at `D:\Research\LegacyProject\workspaces\review\workspace.yaml`, pass the project root and the original workspace ID. The ID must be unused in the native library.

```powershell
.\SuperMedicineNative.exe workspace migrate "D:\Research\LegacyProject" -w review
.\SuperMedicineNative.exe paper list -w review
```

Migration copies the papers and their metadata, checks the originals and rebuilds the search index locally. If a file is missing or an ID conflicts, resolve the conflict and repeat the import. Check the paper count, open a page and search for a known phrase before switching.

Keep the original project for your notes, conversations, credentials, tools and checkpoints. After import, changes remain in the edition where you made them.

### Models and privacy

In **设置 → 模型服务**, check the destination and model before saving. On Windows, the native app encrypts saved keys for the current user using DPAPI. It upgrades older plaintext keys when the native database opens. After moving a database between accounts or computers, re-enter or clear any unavailable credentials. Existing backups and external configuration files still require protection.

For a process-specific configuration, set `SM_LLM_PROVIDER`, `SM_LLM_MODEL`, `SM_LLM_BASE_URL`, `SM_LLM_API_FORMAT` and `SM_LLM_API_KEY` before launching. Use `SM_CONFIG` for a compatible configuration file. On other operating systems, restrict access to the local SQLite store, which saves keys without additional encryption.

### Study records

Choose **实验** and search by name, category or abbreviation. Both editions can open and export JSON. The Rust edition also saves records in the selected workspace. A file reference stores its location as text. Archive the original file separately.

For a list of templates, run `.\SuperMedicineNative.exe experiment-record templates`. In a workspace named `demo`, use `experiment-record list -w demo` to find a record ID and `experiment-record export ID -w demo` to print its JSON.

### Install, update or remove the native app

You can keep using the portable copy or install a managed copy in a dedicated folder. Close the installed app and run these commands from the extracted ZIP. Check the preview before proceeding.

```powershell
$target = Join-Path $env:LOCALAPPDATA "SuperMedicineNativeApp"
.\SuperMedicineNative.exe install $target --dry-run
.\SuperMedicineNative.exe install $target
```

The installed app is `SuperMedicine.exe` in the chosen folder. Keep its `.supermedicine-install.json` receipt. Read the bundled dependency notices with `.\SuperMedicineNative.exe license --third-party`.

**Update** — Close all instances and copy the entire native data directory, including both databases. Repeat the install commands with the new executable and the same target. Opening a version 1 library upgrades it to schema 2. To return to an older version, restore the matching backup in a separate directory.

**Remove** — From the extracted copy, set `$target` to the installation directory and preview the removal. The command checks ownership and preserves your data.

```powershell
.\SuperMedicineNative.exe uninstall $target --dry-run
.\SuperMedicineNative.exe uninstall $target --confirm
```

If the app reports a rollback conflict or pending cleanup, retain the backup directory it identifies until you have checked the installed files.

## Windows archive

For the Python compatibility edition, start with the [verified ZIP](#verify).

1. Run `SuperMedicineInstaller.exe`. Choose a separate writable folder such as `%LOCALAPPDATA%\SuperMedicine`. Keep the default components for the desktop app, which needs Web and CLI.
2. Open `SuperMedicineGUI.exe` **in the installation folder**. The packaged apps include Python.
3. For the compatibility CLI, open PowerShell in that folder and run `.\dist\SuperMedicine.exe status`. The installer leaves PATH unchanged. Use `.\dist\SuperMedicine.exe` in place of `supermedicine` in the Python examples.

Keep the installer for [updates and removal](#update-or-remove).

## Default install and automation

### Source or Wheel

Use Python 3.10–3.13. From a new working directory, prepare a virtual environment.

```sh
git clone https://github.com/KarasawaYikiho/SuperMedicine.git
cd SuperMedicine
python -m venv .venv
```

Activate it with `.\.venv\Scripts\Activate.ps1` in PowerShell or `source .venv/bin/activate` in Bash. For an editable source install, run the following commands.

```sh
python -m pip install -e .
supermedicine status
supermedicine permission status
```

For desktop support, install `python -m pip install -e ".[desktop]"` and run `supermedicine-gui`. If you already have a Wheel, use `python -m pip install` with its `.whl` path instead. This installs the Python package and entrypoints.

Ordinary users who need a separate program copy can run `python install.py` with no flags. The only question is the installation directory. Existing installs are updated while preserving workspaces and configuration. Choosing the checkout keeps files in place. The copy uses your existing Python environment. Run `python cli_entry.py status` from the copied directory.

### OpenTUI

The Windows compatibility CLI bundles `@opentui/core@0.9.19`. Install Bun 1.3.14+ and run `.\dist\SuperMedicine.exe tui`. The Rust terminal has its own renderer.

For source or Wheel installs, add Node.js 26.4.0+ with npm and Bun 1.3.14+. Run the following commands in the folder containing `package-lock.json`. This is the project root for source installs and the installed `core/tui` directory for Wheels.

```sh
npm ci --ignore-scripts
npm run opentui:smoke
supermedicine tui --dry-run
supermedicine tui
```

The smoke command checks the renderer. The dry run describes the launcher. If Bun is outside PATH, set `SUPERMEDICINE_OPENTUI_JS_RUNTIME` to its executable for the Python launcher. npm scripts use `bun` from PATH.

### Advanced automation / CI

The Windows installer accepts an absolute target directory. Wait for the process and check its exit code before using the installed copy.

```powershell
$dir = Join-Path $env:LOCALAPPDATA "SuperMedicine"
$setupArgs = '--install-dir "{0}"' -f $dir
$p = Start-Process .\SuperMedicineInstaller.exe -ArgumentList $setupArgs -Wait -PassThru
if ($p.ExitCode -ne 0) { throw "Installer exited with code $($p.ExitCode)" }
```

Use Python's `install.py` to preview extraction from a staged release payload or to preview desktop copies. Supply the absolute path of your staged payload and run these commands from the extracted release folder.

```powershell
python install.py --extract-release-to C:\Temp\SM --release-payload-root C:\Temp\Payload --exe-dry-run
python install.py --release-exe dist/SuperMedicine.exe --exe-dry-run
python install.py --release-gui-exe SuperMedicineGUI.exe --exe-dry-run
```

- `--exe-dry-run` previews copies. Adding `--init` still writes configuration and may save credentials from `SM_LLM_*`. To keep the key in the environment, [configure a key reference](getting-started.md#model).
- `--if-installed update` refreshes recorded files. A conflicting unregistered file stops the update. Check the destination before using `--exe-overwrite` to replace a different desktop file.
- With a separate `--project-dir`, program files remain registered at `--extract-release-to`. Manage those directories and any external desktop copies separately.

## Update or remove

For the Python edition, close the app and back up `workspaces`, `.supermedicine` and any external configuration directory selected by `SM_CONFIG`.

| Installation | Update | Remove |
| --- | --- | --- |
| Windows components | Run the new installer against the original target. Unselected components stay installed. | Run `.\SuperMedicineInstaller.exe --uninstall-dir "C:\Path To\SuperMedicine"` from the extracted ZIP. Check the file count and confirm. |
| Python program copy | Run `python install.py` from the new source and select the existing target. | In the installed copy, run `python uninstall_entry.py --dry-run`, review the list, then run `python uninstall_entry.py` and confirm. |
| Python environment | Install the new Wheel or update the source and reinstall the editable package. | Run `python -m pip uninstall supermedicine` in the active environment. |

Normal removal preserves workspaces and configuration. For unattended Windows removal, `--yes` confirms deletion. For selected components, preview `python uninstall_entry.py --components gui,web --dry-run`. Remove dependent components together. GUI requires Web, and Web and TUI require CLI. The separate `--purge-user-data` option permanently deletes user data.

## Troubleshooting

| Symptom | What to check |
| --- | --- |
| `ModuleNotFoundError: No module named 'installer'` | Extract the complete ZIP. Keep the entry scripts beside `installer/`. |
| `Exe source does not exist` | Look for `dist/SuperMedicine.exe` and `SuperMedicineGUI.exe` in the extracted folder. |
| `supermedicine` is unknown | Activate the Python environment, use `python -m cli` from source or specify the Windows executable path. |
| File in use or ownership conflict | Close the running copy. Check the target directory, receipt and manifest. For a new install, choose an empty folder. |
| Library appears empty | Check the edition, active workspace and data directory. See [migration](#import-an-existing-library). |
| No model configured | [Add a provider](getting-started.md#model) after checking local import and search. |
