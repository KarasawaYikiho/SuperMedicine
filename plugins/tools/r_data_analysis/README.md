# Analyze a table with R

`r-data-analysis` uses base and recommended R packages. It prints an R list to the console or saves that same text to `--output`. Use a separate `.txt` path. Changing the extension to `.json` leaves the format unchanged.

```sh
Rscript runner.R --check-deps
Rscript runner.R --tool-kind correlation --columns x1,x2
Rscript runner.R --tool-kind anova --columns x1,group
Rscript runner.R --input table.tsv --tool-kind linear-regression --columns x,y --output fit.txt
```

Run from this directory. The middle commands omit `--input` to use the built-in table. Supply a CSV or TSV with unique, nonempty column names for your own analysis. The default `all-light` report captures individual failures as `unavailable`. Read the associated errors in `result`.

## Match the action to the data

Use `--tool-kind` to choose an action and `--columns` to pass names in the order shown.

| Action | Column selection and calculation |
| --- | --- |
| `descriptive`, `scale` | Numeric columns for summaries, z-scores and min–max scaling |
| `missing` | Any selected columns for missing counts and rates |
| `correlation` | At least two numeric columns. Pearson and Spearman use the same complete rows across the selection |
| `linear-regression`, `logistic-regression` | Predictor followed by response. The logistic fit needs both binary classes 0 and 1, convergence and no complete separation |
| `pca` | Two or more numeric features. Scaled `prcomp` returns component variances and loadings |
| `kmeans` | Numeric features on complete rows. Returns centers and cluster membership |
| `hierarchical-clustering` | Numeric columns. Complete linkage on Euclidean distances between columns returns their order and labels |
| `time-series` | One ordered column. Differences and lag use adjacent observed pairs. Undefined values appear as `NA` |
| `t-test` | One column. With at least four observed values, the runner splits them into halves and applies Welch’s `t.test` |
| `chi-square` | Two categorical columns for `chisq.test` on their contingency table |
| `anova` | Numeric value followed by group for a one-way `aov` summary |

Only `kmeans` accepts `--clusters`. It defaults to 2 and allows integers from 2 to 256, capped by the number of distinct complete rows.

## Check optional packages

Run `random-forest` to check for `randomForest` or `gradient-boosting` to check for `xgboost` and `lightgbm`. Omit `--columns` for these package reports.

For JSON output and a comparison of statistical methods, see the [Python analysis runner](../python_data_analysis/README.md).
