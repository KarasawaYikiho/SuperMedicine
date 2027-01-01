# Analyze a table with Python

`python-data-analysis` produces JSON with the Python standard library. From this directory, start with the demo or point `--input` at a UTF-8 CSV or TSV with unique column names.

```sh
python runner.py --check-deps
python runner.py --tool-kind correlation --columns x1,x2
python runner.py --tool-kind kmeans --columns x1,x2 --clusters 3
python runner.py --input table.csv --tool-kind linear-regression --columns x,y --output fit.json
```

The two middle commands use demo data. Choose a separate `--output` path to save the report, or omit it to print JSON. The default `--tool-kind all-light` runs multiple analyses. Check each result for `status` set to `unavailable` and read its `error` before using the report.

## Select columns in analysis order

Pass a comma-separated list to `--columns`. Row order matters for the time series and the split used by the t-test.

| Action | Input and result |
| --- | --- |
| `descriptive`, `scale` | Numeric columns for summary statistics, z-scores and min–max scaling |
| `missing` | Counts and rates of missing entries by column |
| `correlation` | Pearson and Spearman coefficients on rows complete across all selected columns |
| `linear-regression`, `logistic-regression` | Predictor followed by response. Logistic regression requires both 0 and 1 and a converged fit |
| `pca` | Two numeric columns. Reports covariance eigenvalues and proportions of variance explained |
| `kmeans` | Two numeric columns. Returns cluster centers and labels for complete rows |
| `hierarchical-clustering` | Up to five closest column pairs ranked by one minus the absolute Pearson correlation |
| `time-series` | One column in time order. Differences and lag use adjacent observed pairs. Undefined results appear as `null` |
| `t-test` | One column with at least four observations. Splits nonmissing values into halves and uses a normal approximation for the p-value |
| `chi-square` | Two categorical columns. Returns observed counts, the Pearson statistic and degrees of freedom |
| `anova` | Numeric value followed by group. Returns the F statistic and degrees of freedom |

Use `--clusters` with `kmeans` only. The default is 2. Choose an integer from 2 to 256, up to the number of distinct complete rows.

## Optional packages

`random-forest` checks for `sklearn`. `gradient-boosting` checks for `sklearn`, `xgboost` and `lightgbm`. Both actions report package availability and take no `--columns` argument.

See the [R analysis runner](../r_data_analysis/README.md) for scaled PCA, complete-linkage clustering and R test output.
