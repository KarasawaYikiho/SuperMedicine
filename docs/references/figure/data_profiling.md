# Read a data profile

A profile describes the table, not the study design. Check what **one row** represents before interpreting a count or choosing an axis.

| Inspect | Verify |
| --- | --- |
| Types | Numeric IDs are not measurements. Small integers may be ordered scores, categories or flags. Parse dates before sorting. |
| Groups | Count independent observations per group. Show individual points when counts are small. |
| Missing values | Compare total rows with rows actually plotted. Keep paired values on their original rows. |
| Shape | Check skew, repeated values and outliers in the raw data. Record any exclusion and its reason. |
| Relationships | Check units, ranges, outlying pairs and group structure before interpreting correlation. |

Treat 5% and 20% missingness as prompts to report and investigate, not automatic deletion thresholds. Even a small amount can matter if concentrated in one group.

[Select a chart](chart_selection.md) · [Common mistakes](viz_pitfalls.md)
