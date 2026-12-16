# Entrypoints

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
