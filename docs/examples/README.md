# Local CLI examples

These examples use a fresh `reading-demo` workspace and require no model key. Follow the section for your [installed edition](../guides/INSTALL.md). Each edition creates its own workspace.

## Rust on Windows

Open PowerShell alongside `SuperMedicineNative.exe`. Create a workspace, check its ID and enable the descriptive statistics tool for this project.

```powershell
.\SuperMedicineNative.exe workspace init -w reading-demo --name "Reading demo"
.\SuperMedicineNative.exe workspace show -w reading-demo
.\SuperMedicineNative.exe tool add -w reading-demo stats.descriptive
.\SuperMedicineNative.exe tool list -w reading-demo
```

### Preview and run a calculation

The CLI reads a JSON object from standard input. Start with three observations.

```powershell
'{"data":[2,4,6]}' | .\SuperMedicineNative.exe tool prepare stats.descriptive -w reading-demo
```

Check for `"status": "prepared"` and `"executed": false`. To calculate with the same data, run the following command.

```powershell
'{"data":[2,4,6]}' | .\SuperMedicineNative.exe tool run stats.descriptive -w reading-demo
```

In `output`, expect `count` 3, `mean` 4, `median` 4 and sample standard deviation `std` 2. If the command asks you to enable the tool, check the workspace ID. Enabling a tool affects only the selected workspace.

### Save a reading note

Preview suggested tags with `.\SuperMedicineNative.exe experience suggest "Record the page beside each citation." -w reading-demo`. Review the text before saving it to this workspace.

```powershell
'{"scope":"workspace","title":"Reading notes","summary":"Record the page beside each citation.","confirm":true}' | .\SuperMedicineNative.exe experience add -w reading-demo
.\SuperMedicineNative.exe experience list -w reading-demo
```

## Python compatibility edition

Use `supermedicine` from the active environment or `.\dist\SuperMedicine.exe` in the Windows installation directory.

```sh
supermedicine workspace init --workspace reading-demo --name "Reading demo"
supermedicine workspace show --workspace reading-demo
supermedicine paper list --workspace reading-demo
```

A new workspace has an empty paper list. To add a source, follow the [import walkthrough](../guides/getting-started.md).

### Prepare a Python command

```sh
supermedicine tool scan --language python
supermedicine tool add --workspace reading-demo --select python/python-data-analysis
supermedicine tool list --workspace reading-demo
supermedicine tool run --workspace reading-demo --language python --tool python-data-analysis --tool-kind correlation --columns x1,x2 --dry-run
```

In the compatibility edition, `tool run` prepares a command for review. Check that the preview contains the expected tool, operation and columns. Before running the script separately, verify its dependencies and specify an input file and a separate output location. The bundled runner uses sample data when the input is omitted.

### Review and save a note

The first command suggests a classification. Run the second after checking the wording and workspace scope.

```sh
supermedicine experience suggest --workspace reading-demo --summary "Record the page beside each citation."
supermedicine experience add --workspace reading-demo --scope workspace --title "Reading notes" --summary "Record the page beside each citation." --confirm
```

## Diagnose a problem

| Task | Rust | Python |
| --- | --- | --- |
| Check the active configuration | `.\SuperMedicineNative.exe diagnose` | `supermedicine diagnose` |
| Locate logs | `.\SuperMedicineNative.exe log location` | `supermedicine log location` |
| Read a snapshot | `.\SuperMedicineNative.exe log view` | `supermedicine log follow --once` |

Remove credentials and private details before sharing diagnostics.

[Desktop and terminal guide](../guides/WEB.md) · [HTTP API](../api/README.md)
