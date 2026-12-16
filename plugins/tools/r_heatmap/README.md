# R · clustered heatmap

`r-heatmap` requires R with `readr`, `pheatmap` and `jsonlite`.

```sh
Rscript runner.R --check-deps
Rscript runner.R --input matrix.tsv --output heatmap.png
```

Run in this directory. Use a complete numeric matrix with a header; nonnumeric columns are ignored. Omit input for the demo or output for a shape and column check.

The output is PNG. Rows and columns can be reordered by clustering when there is more than one item on that axis. Verify labels and units against the original table.
