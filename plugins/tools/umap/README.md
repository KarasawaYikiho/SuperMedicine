# Python · UMAP

`umap` uses `umap-learn` (import name `umap`), NumPy, pandas and Matplotlib.

```sh
python runner.py --check-deps
python runner.py --input matrix.csv --n-neighbors 10 --n-components 2 --seed 42 --output map.png
```

Run in this directory. Use complete, finite numeric features in CSV or TSV. Without input, the runner uses 20 demo rows. Without output, it prints a preview.

| Option | Default | Constraint |
| --- | --- | --- |
| `--n-neighbors` | 15 | At least 2 and below the row count |
| `--n-components` | 2 | At least 1 and below the row count minus one |
| `--seed` | 42 | Integer from 0 to 2147483647 |

Use JSON for all dimensions, including 1D. PNG, JPG and SVG show the first two dimensions. Preserve row order, package versions and seed. A visible cluster is not a statistical test.
