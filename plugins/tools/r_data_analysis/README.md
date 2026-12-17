# R · table analysis

`r-data-analysis` uses base and recommended R packages. Run in this directory:

```sh
Rscript runner.R --check-deps
Rscript runner.R --tool-kind correlation --columns x1,x2
Rscript runner.R --input table.tsv --tool-kind linear-regression --columns x,y --output fit.txt
```

- Use a CSV or TSV with a header. No input selects demo data. Output is **printed R text**, not JSON.
- `all-light` runs several summaries; inspect each entry for errors. `descriptive`, `missing` and `scale` describe the table.
- `correlation`, `linear-regression` and `logistic-regression` preserve row pairing. For regression specify predictor then response; logistic requires both binary classes.
- `pca`, `kmeans` and `hierarchical-clustering` use numeric data. KMeans accepts `--clusters` (2–256, default 2), at most the number of distinct complete rows.
- `time-series` counts only adjacent nonmissing pairs in one column. An undefined lag is `NA`.
- `t-test` compares halves of the first nonmissing series. `chi-square` uses two categorical columns; `anova` expects a value and a group.
- `random-forest` and `gradient-boosting` report package availability only.

Review exclusions, model warnings and grouping before interpreting results. The Python and R implementations are not interchangeable statistical estimators.
