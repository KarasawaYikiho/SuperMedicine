# R UMAP 降维

将数值特征投影到低维空间，每行对应一个样本。下方示例使用内置的 20 行 5 列数据，输出每行的两个坐标。换用自己的数据时，传入带表头的 CSV 或 TSV 文本。请去掉数值编号、检查缺失和无穷值，另存一份原始行顺序以便对应样本。

| 参数 | 默认值 | 可选整数 |
| --- | --- | --- |
| `n_neighbors` | 15 | 至少 2，小于样本行数 |
| `n_components` | 2 | 至少 1，至多为行数减 2 |
| `seed` | 42 | 0 至 2147483647 |

例如 12 行数据需要把 `n_neighbors` 调至 11 或更小。省略 `output_format` 仍会执行计算，`stdout` 返回投影形状和参数摘要。

- `json` 返回所有维度的坐标，文件按行存为对象数组。坐标列依次为 `UMAP1`、`UMAP2` 等。
- `png`、`jpg`、`svg` 返回前两维的散点图，要求 `n_components` 至少为 2。SVG 需要 R 支持 Cairo。

使用 R 的 `umap` 包进行计算。运行限时 30 秒，请先在小表格上检查数据和参数。请同时保存列名、行顺序、参数及依赖版本，便于重复分析。

## 导入并试用

请在选定 Rscript 可访问的包库中准备 `jsonlite`、`ggplot2`、`readr`、`umap`。按[导入与运行说明](../README.md)检查并导入下列目录。请先审阅 `runner.R`。脚本以当前用户权限运行。

```powershell
$dir = './external-tools/r_umap'
$lang = 'r'
$id = 'r-umap'
$request = '{"parameters":{"n_neighbors":5,"n_components":2,"seed":17},"output_format":"json"}'
```

在已有工作区中，用上面的 `$request` 依次执行 `external prepare` 和 `external run`。若需检查环境，单独预检并运行 `{"check_dependencies":true}`。省略 `input` 会使用内置示例。
