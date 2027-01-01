# Pick a chart by question

Write the comparison as a question before selecting a chart. A column called `score` could support a distribution, a between-group comparison or a change over time. Each needs a different display.

| Reader’s question | Start with | Check before plotting |
| --- | --- | --- |
| How do individual values vary? | Stacked dots for small samples or a histogram for larger sets | Bin width and repeated values |
| How common is each category? | Horizontal bars with a shared zero | Counts versus percentages and the denominator |
| How do independent groups differ? | Points by group with a clearly defined summary | Sample size, skew and hidden outliers |
| How did the same people change? | Paired dots or individual trajectories | Stable participant IDs and missing visits |
| How large is the estimated effect? | Point estimates and intervals on a common axis | Reference value of 0 for differences or 1 for ratios |
| Are two measurements related? | Scatter plot of complete pairs | Units, overplotting and influential observations |
| Which features vary together? | Heatmap of a precomputed correlation matrix | Shared limits on either side of zero |
| Which records have similar profiles? | Matrix heatmap or a PCA or UMAP projection | Scaling, missing values and sensitivity to settings |

When observations fit comfortably on the page, show them. If marks overlap, use transparency, separate panels or summarize the distribution. Keep any grouping visible in the legend.

[Check the source table](data_profiling.md) · [Prepare a plot](plot_recipes.md)
