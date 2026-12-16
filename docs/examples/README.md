# Local examples without a model key

Run these after [installation](../guides/INSTALL.md) in a disposable project. The examples use a workspace named `reading-demo`.

## Check the workspace

```sh
supermedicine workspace init --workspace reading-demo --name "Reading demo"
supermedicine workspace show --workspace reading-demo
supermedicine paper list --workspace reading-demo
```

The paper list should start empty in a new workspace. To populate it, follow the [paper import walkthrough](../guides/getting-started.md).

## Preview a calculation

```sh
supermedicine tool scan --language python
supermedicine tool add --workspace reading-demo --select python/python-data-analysis
supermedicine tool list --workspace reading-demo
supermedicine tool run --workspace reading-demo --language python --tool python-data-analysis --tool-kind correlation --columns x1,x2 --dry-run
```

Check the prepared arguments. `tool run` prepares a command; it does **not** execute arbitrary workspace scripts. A reviewed runner invoked directly without input uses demo data. For real work, specify an existing workspace input and a separate output.

## Save a reviewed note

Preview the summary first. Run the second command only if the note is suitable for storage.

```sh
supermedicine experience suggest --workspace reading-demo --summary "Record the page beside each excerpt."
supermedicine experience add --workspace reading-demo --scope workspace --title "Reading notes" --summary "Record the page beside each excerpt." --confirm
```

## Diagnose a problem

Run `supermedicine diagnose` and `supermedicine log location`. Use `supermedicine log follow --once` for one snapshot. Remove private details before sharing logs.

[Desktop and OpenTUI](../guides/WEB.md) · [Web API](../api/README.md)
