# Python · table analysis

`python-data-analysis` uses the standard library for exploratory summaries. From this directory:

```sh
python runner.py --check-deps
python runner.py --tool-kind correlation --columns x1,x2
python runner.py --tool-kind kmeans --columns x1,x2 --clusters 3
python runner.py --input table.csv --tool-kind linear-regression --columns x,y --output fit.json
```

Omitting `--input` uses demo data. Use a CSV or TSV header with unique names. Results are JSON; inspect individual statuses in the default `all-light` report.

| Action | Interpretation |
| --- | --- |
| `descriptive`, `missing`, `scale` | Column summaries, missing counts and normalization |
| `correlation` | Pearson and Spearman on complete rows across selected columns |
| `linear-regression`, `logistic-regression` | Predictor then response; logistic requires both 0 and 1 and a converged fit |
| `pca`, `kmeans` | Two numeric columns. KMeans takes `--clusters` (2–256, default 2), at most the number of distinct complete rows |
| `hierarchical-clustering` | Nearest column pairs by correlation distance, **not** a dendrogram |
| `time-series`, `t-test` | One column. Only adjacent observed rows contribute to differences and lag; undefined values are `null`. The t-test splits nonmissing values into halves and uses a normal approximation |
| `chi-square`, `anova` | Two categorical columns, or value then group |
| `random-forest`, `gradient-boosting` | Optional dependency checks only; no fitted model |

These are not validated inferential results. Review grouping, excluded rows, assumptions and uncertainty independently.
