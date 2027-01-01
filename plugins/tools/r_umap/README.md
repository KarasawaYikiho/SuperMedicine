# UMAP coordinates and plots in R

`r-umap` takes one observation per row and returns a lower-dimensional representation. Run the commands below in this directory with `umap`, `ggplot2`, `readr` and `jsonlite` installed.

```sh
Rscript runner.R --check-deps
Rscript runner.R
Rscript runner.R --input matrix.tsv --n-neighbors 10 --n-components 2 --seed 42 --output map.png
```

The second command runs a 20-row, five-feature demo and prints the embedding shape. For your own table, include a CSV or TSV header and remove numeric identifier columns. The runner uses all numeric features and rejects missing or infinite entries in the selected matrix.

## Set the dimensions

| Option | Default | Allowed range |
| --- | --- | --- |
| `--n-neighbors` | 15 | Integer from 2 to the row count minus 1 |
| `--n-components` | 2 | Integer from 1 to the row count minus 2 |
| `--seed` | 42 | Integer from 0 to 2147483647 |

The default neighborhood requires at least 16 observations. For a smaller table, lower `--n-neighbors`.

## Select an output

Choose a separate `--output` path. Use `.json` for one or more dimensions. The file contains an array of records in input order, with fields named `UMAP1`, `UMAP2` and so on. Keep the row identifiers alongside the file.

PNG, JPG and SVG display the first two components and require a compatible R graphics device. Save the package versions, seed and feature order with the figure. The [Python runner](../umap/README.md) uses a different JSON layout.
