# From table to plot

Use the same filtered table for each panel that claims to describe the same population. Save the selection rules with the figure.

## Paired change

1. Keep one observation per participant and time point. Resolve duplicates before drawing lines.
2. Join the two visits by the participant key. Count unmatched visits separately.
3. Draw a line for each complete pair. Label the axis with the measurement unit and report the number of pairs.

## Two numeric variables

Plot x and y from the same row. Show overlapping points with transparency. If you add a trend line, name the model and explain the band in the caption. For a time series, sort by time and preserve gaps between observations.

## Matrix or projection

| Output | Input | Caption detail |
| --- | --- | --- |
| Heatmap of measurements | Numeric matrix stripped of identifier columns | Units, scaling direction and row order |
| Heatmap of correlations | Correlations computed from paired observations | Coefficient, missing-data rule and color limits |
| UMAP scatter plot | Finite numeric feature columns | Preprocessing, neighbor count, seed and dimensions shown |

The compatibility CLI lists script tools with `supermedicine tool scan --language python` and `supermedicine tool scan --language r`. The heatmap runners draw supplied values directly. For correlations, calculate the matrix first and choose a display with a diverging scale centered on zero.

[Workspace examples](../../examples/README.md) · [Review the exported figure](visual_review.md)
