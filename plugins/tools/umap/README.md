# UMAP coordinates and plots in Python

`umap` projects rows of a numeric table into fewer dimensions. Install `umap-learn`, which provides the `umap` import, alongside NumPy, pandas and Matplotlib. Run from this directory.

```sh
python runner.py --check-deps
python runner.py
python runner.py --input matrix.csv --n-neighbors 10 --n-components 2 --seed 42 --output map.json
```

## Choose the features

Without `--input` the runner uses 20 rows and five demo features. For your own data, use a CSV or TSV with a header. Remove numeric IDs, retain the row order separately and check that all selected numeric features are finite and complete.

| Option | Default | Valid integers for a table with *n* rows |
| --- | --- | --- |
| `--n-neighbors` | 15 | 2 through *n* − 1 |
| `--n-components` | 2 | 1 through *n* − 2 |
| `--seed` | 42 | 0 through 2147483647 |

For 12 rows, for example, reduce `--n-neighbors` to 11 or less.

## Save the result

- Omit `--output` to see the shape and up to five rows of coordinates.
- Use a separate `.json` file for all dimensions. Keys are zero-based row indices. Each value contains `UMAP1`, `UMAP2` and any further coordinates.
- Use `.png`, `.jpg` or `.svg` to plot the first two dimensions. This requires at least two components.

Keep the feature list, row order, package versions and parameters with the output. The [R runner](../r_umap/README.md) writes coordinates as an array of records.
