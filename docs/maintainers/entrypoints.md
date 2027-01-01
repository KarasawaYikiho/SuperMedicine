# Entrypoints

## Native entrypoints

`src/main.rs` reports failures and `src/cli.rs` parses arguments. `desktop` owns a loopback server and a Windows WebView. `web` serves the same assets. `tui` owns a Ratatui event loop. All three use `src/app.rs`. See [native usage](../guides/INSTALL.md#native) for installation and migration.

Use `tool scan`, then `tool add -w demo stats.descriptive`. Both `tool prepare` and `tool run` read a JSON object from stdin. Only the latter computes results. `history --runs` and `history --monitor` take a workspace ID. The native HTTP client sends `X-SuperMedicine: 1` on every API call and `X-Workspace-Instance` on scoped calls.

The standalone `test` command uses synthetic records in a disposable database. The source suite is separate. For a managed subprocess, `web --port 0 --allow-shutdown` opts into `POST /api/v1/shutdown`. This lets other local processes stop that server. By default, desktop and Web return `503 shutdown_unavailable` and the launching process owns shutdown. The health probe checks both stores.

## Interactive and scripted use

| Goal | Command | Implementation |
| --- | --- | --- |
| Explore commands | `supermedicine --help` or `python -m cli` | `cli/__main__.py` → parser, facade and command modules |
| Check readiness | `supermedicine status`, `supermedicine diagnose` | Shared runtime and diagnostic services |
| Check the terminal launcher | `supermedicine tui --dry-run` | `core/tui/app.py` |
| Render the terminal | `supermedicine tui` | `core/tui/opentui_runtime.mjs` and TypeScript renderer |
| Start the local server | `supermedicine web` | `core/web/server.py`, routes and frontend |
| Start the desktop window | `supermedicine-gui` or `python -m desktop` | `desktop/__main__.py` |

## Distribution wrappers

- `pyproject.toml` declares console scripts. Keep `cli_entry.py`, `gui_entry.py` and `gui_standalone.py` compatible with packaged launchers.
- `install.py` delegates to the source installer. `installer/gui_installer.py` is the frozen installer entry. Both consume `install.json`.
- `uninstall_entry.py --dry-run` previews Python removal. The Windows installer offers a separate, component-only removal path.

When adding an option, test the parser, service call, returned error and corresponding packaged entry. [Installation details](../guides/INSTALL.md)
