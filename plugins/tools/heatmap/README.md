# Python heatmap in input order

Use `heatmap` to keep observations and features in the order they appear in the table. Run these commands from this directory with pandas, Matplotlib and seaborn available.

```sh
python runner.py --check-deps
python runner.py --input matrix.csv
python runner.py --input matrix.csv --output heatmap.png
```

## Check the matrix

Supply a CSV or TSV with a header. The runner keeps numeric columns and requires finite values in every selected cell. Remove numeric identifiers and check that all intended features appear in `columns`. A text entry can cause an entire column to drop out.

Omit `--input` to use the demo. Without `--output`, the runner prints the numeric matrix shape and column names without drawing an image.

## Read the image

Use a separate PNG path for `--output`. The image uses a yellow-to-red scale (`YlOrRd`) at 150 dpi. Up to 400 cells, each value appears to two decimal places. Larger matrices show color alone. Check the color bar and units when comparing files.

For an ordering based on similarity, use the [R heatmap](../r_heatmap/README.md).
