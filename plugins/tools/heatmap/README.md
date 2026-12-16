# Python · heatmap

`heatmap` draws numeric CSV or TSV columns with pandas, Matplotlib and seaborn.

```sh
python runner.py --check-deps
python runner.py --input matrix.csv --output heatmap.png
```

Run in this directory. Omit `--input` to try the demo; omit `--output` to inspect shape and columns without rendering.

Use a header and finite values. Remove numeric IDs that should not be plotted. Matrices above 400 cells omit value labels. Check units and the color scale before comparing panels.
