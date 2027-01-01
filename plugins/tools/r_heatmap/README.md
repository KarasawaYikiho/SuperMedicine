# Clustered heatmap in R

`r-heatmap` groups similar rows and columns with `pheatmap`. It also requires `readr` and `jsonlite`. Run the following commands in this directory.

```sh
Rscript runner.R --check-deps
Rscript runner.R --input matrix.tsv
Rscript runner.R --input matrix.tsv --output clustered.png
```

## Inspect the input

Use a CSV or TSV with column names. The runner selects numeric columns, so remove numeric identifiers first. Each retained value must be finite. Omit `--input` to use the five-row demo.

Without `--output`, inspect `shape` and `columns` in the response. If a feature is missing, check its entries and the file delimiter.

## Check the order

Choose a separate PNG file for `--output`. The runner writes an 800 × 600 pixel image at 150 dpi. Each axis with more than one item is clustered independently. Read the labels in display order and check whether the original units make distances comparable.

Use the [Python heatmap](../heatmap/README.md) to preserve input order.
