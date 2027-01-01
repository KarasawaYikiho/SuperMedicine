# Entrypoints

Identify the executable first. Both editions can install a command named `SuperMedicine.exe`. Check the installation folder and `--version` before reproducing a report.

## Native entrypoints

The portable Windows entry is `SuperMedicineNative.exe`. `src/main.rs` reports failures and `src/cli.rs` parses arguments. The application opens its native stores under `--data-dir` or `SM_DATA_DIR`, falling back to the current user's application data directory.

| Command | Implementation and behavior |
| --- | --- |
| `desktop` or no arguments | `src/desktop.rs` starts a loopback server and the Windows WebView |
| `web` | `src/web.rs` serves the embedded frontend and HTTP API |
| `tui` | `src/terminal.rs` runs the Ratatui event loop |
| `status`, `diagnose` | `src/app.rs` exposes workspace, model and store health |
| `test` | Runs a small application check with synthetic data in a temporary directory |

Pass `-w ID` for workspace commands. For example, `tool scan` lists actions and `tool add -w demo stats.descriptive` enables an action in an existing workspace. Both `tool prepare` and `tool run` accept a JSON object on standard input. Use `prepare` to validate the parameters and `run` to compute. Inspect activity with `history -w demo --runs` or `history -w demo --monitor`.

Native HTTP clients send `X-SuperMedicine: 1` on API requests and `X-Workspace-Instance` for scoped operations. A managed process can use `web --port 0 --allow-shutdown` to select a free port and enable `POST /api/v1/shutdown` for local clients. By default, the parent process controls shutdown and the endpoint returns `503 shutdown_unavailable`.

## Interactive and scripted use

The Python compatibility edition registers two console scripts in `pyproject.toml`.

| Command | Implementation and behavior |
| --- | --- |
| `supermedicine --help` or `python -m cli --help` | `cli/__main__.py` loads the parser, facade and command modules |
| `supermedicine status`, `supermedicine diagnose` | Shared services check runtime readiness |
| `supermedicine tui --dry-run` | `core/tui/app.py` checks the terminal launch path |
| `supermedicine tui` | `core/tui/opentui_runtime.mjs` starts the TypeScript renderer through Bun |
| `supermedicine web` | `core/web/server.py` hosts the routes and shared frontend |
| `supermedicine-gui` or `python -m desktop` | `desktop/__main__.py` manages the desktop session |

## Distribution wrappers

The compatibility package uses `cli_entry.py`, `gui_entry.py` and `gui_standalone.py` for its launchers. Keep their arguments and exit codes aligned with the intended entrypoint.

`install.py` delegates to `install_entry.py`. The Windows installer starts from `installer/gui_installer.py`. Both use the component definitions in `install.json`. Preview source removal with `python uninstall_entry.py --dry-run`. For an installed Windows component, use the installer's removal flow.

When changing an option, check the parser, the service call, the failure message and the packaged launcher. See [installation and migration](../guides/INSTALL.md) for the user-facing commands.
