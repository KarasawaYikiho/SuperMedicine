# Read a data profile

First complete this sentence in your notes. “Each row represents one ___.” A table of 60 visits from 20 people has 60 rows and 20 participants. Use the count that answers the question in your caption.

## Check the table

| Inspect | What can go wrong | What to record |
| --- | --- | --- |
| Key and time | A join duplicates visits or attaches outcomes to the wrong person | Unique record key, repeated observations and sort order |
| Type and unit | An ID looks numeric or visits sort alphabetically | Measurement units, category order and date format |
| Group size | One group has fewer observed values than the others | Total and plotted counts by group |
| Missingness | Dropping missing values separately changes the pairs | Required columns and complete rows for each panel |
| Range and shape | Rounding, mixed units or a few extremes dominate the summary | Raw extremes, transformations and reasons for exclusions |

## Reconcile the counts

For a scatter plot with 40 rows, suppose 3 rows lack x, 4 lack y and 1 lacks both. The plot should contain **34 complete pairs**. Count the shared missing row once. If fewer marks appear, check for overlapping points and additional filters.

[Choose a chart](chart_selection.md) · [Diagnose a plot](viz_pitfalls.md)
