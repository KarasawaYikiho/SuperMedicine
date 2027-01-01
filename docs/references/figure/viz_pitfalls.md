# Figure problems and fixes

Use the source table to distinguish a data problem from a rendering problem.

| Symptom | Check | Correction |
| --- | --- | --- |
| Points disappear | Missing pairs, duplicate coordinates or axis limits | Report exclusions, show overlapping points and restore the intended range |
| A small group looks uniform | Summary bars conceal spread | Plot every observation and label the group count |
| Bars exaggerate a small difference | A truncated baseline changes the apparent ratio | Start bars at zero or use dots for precise differences |
| A smooth curve suggests two peaks | The density estimate depends on bandwidth | Compare with raw values and a histogram |
| A line crosses unobserved periods | Missing dates disappeared during filtering | Leave a visible gap and show observed times |
| Similar colors imply similar magnitudes across panels | Each panel uses a different color range | Share limits across panels or label each scale prominently |
| Negative correlations look like small positive ones | The color map has no neutral midpoint | Use a diverging palette with zero at its center |
| Asterisks or intervals are ambiguous | Caption omits the comparison or uncertainty measure | Name the contrast, test, adjustment and interval definition |
| Labels become illegible after export | A large canvas was scaled down | Design at final size and split crowded panels |

[Chart selection](chart_selection.md) · [Export settings](journal_specs.md)
