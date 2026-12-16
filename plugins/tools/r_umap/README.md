# R · UMAP

`r-umap` requires R with `umap`, `ggplot2`, `readr` and `jsonlite`.

```sh
Rscript runner.R --check-deps
Rscript runner.R --input matrix.tsv --n-neighbors 10 --n-components 2 --seed 42 --output map.json
```

Run in this directory. Use finite numeric features without missing entries. Omit input for 20 demo rows. With no output file the runner reports the embedding shape.

- `--n-neighbors` defaults to 15; use at least 2 and fewer than the number of rows.
- `--n-components` defaults to 2; use at least 1 and fewer than the row count minus one.
- `--seed` defaults to 42. Use a nonnegative signed 32-bit integer.
- JSON preserves coordinates. PNG, JPG and SVG show the first two dimensions and require a compatible R graphics device.

Keep the seed, package versions and input order with the result. R and Python embeddings need not coincide.
