# Pick a chart by question

Decide what the reader should compare. Then check the [data profile](data_profiling.md) and choose a display.

| Question | Starting point | Watch for |
| --- | --- | --- |
| How are values distributed? | Histogram; raw points for small samples | Smoothing can invent structure |
| How many per category? | Sorted horizontal bars | Pie angles are hard to compare |
| How do groups differ? | Dot plot, box or violin with observations | Means can hide skew |
| Are two quantities related? | Scatter plot | A fitted line needs justification |
| How does a series change? | Ordered line with uncertainty | Never connect unrelated categories |
| Which variables move together? | Correlation heatmap centered at zero | Color must preserve sign |
| Is there high-dimensional structure? | Clustered heatmap, PCA or UMAP | A projection is exploratory |

For very small groups, show every point. As a working guide: fewer than 3 observations, avoid boxes and error bars; 3–9, use dots; 10–29, consider overlaying points on a distribution; 30 or more, consider summaries if they preserve the pattern.

Split crowded labels, long legends or unrelated claims into panels. These are design suggestions, not statistical rules. [Plot examples](plot_recipes.md)
