# From table to plot

Use these as design examples. Not every chart below has a dedicated workspace runner.

| Task | Prepare | Review |
| --- | --- | --- |
| Distribution | Select one numeric column and report missing count | Try different bin widths; show small samples directly |
| Group comparison | Separate group labels from measured values | Overlay observations; define any summary or interval |
| Relationship | Retain complete x–y pairs | Use scatter points; show a fitted line only if justified |
| Ordered series | Sort by the real time or sequence variable | Keep gaps visible and label uncertainty |
| Correlation | Check variables and complete-case counts | Use a diverging scale with a clear zero |
| Matrix | Remove identifiers; decide whether to standardize or cluster | State the transformation, units and ordering |

## Try a workspace tool

Scan with `supermedicine tool scan --language python` or `--language r`. Choose a heatmap for the numeric matrix itself, or UMAP for a low-dimensional view. The heatmap runner does **not** automatically calculate correlations. Preview the command and review inputs before running a script.

[Local examples](../../examples/README.md) · [Visual review](visual_review.md)
