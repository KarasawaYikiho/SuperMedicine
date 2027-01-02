# Python UMAP 降维

将数值特征投影到低维空间，每行对应一个样本。下方示例使用内置的 20 行 5 列数据，输出每行的两个坐标。换用自己的数据时，传入带表头的 CSV 或 TSV 文本。请去掉数值编号、检查缺失和无穷值，另存一份原始行顺序以便对应样本。

| 参数 | 默认值 | 可选整数 |
| --- | --- | --- |
| `n_neighbors` | 15 | 至少 2，小于样本行数 |
| `n_components` | 2 | 至少 1，至多为行数减 2 |
| `seed` | 42 | 0 至 2147483647 |

例如 12 行数据需要把 `n_neighbors` 调至 11 或更小。省略 `output_format` 仍会执行计算，`stdout` 返回投影形状和最多五行坐标示例。

- `json` 返回所有维度的坐标，文件以行索引为键。导入表格时索引从 0 开始。坐标列依次为 `UMAP1`、`UMAP2` 等。
- `png`、`jpg`、`svg` 返回前两维的散点图，要求 `n_components` 至少为 2。

安装提供 `umap` 模块的 `umap-learn`。每次运行都使用独立的临时缓存，Numba 需要重新编译计算内核，计算限时 180 秒。依赖检查限时 30 秒，只验证导入和 API。请同时保存列名、行顺序、参数及依赖版本，便于重复分析。

## 导入并试用

请在选定 Python 虚拟环境中准备 `numpy`、`pandas`、`matplotlib`、`umap-learn`。按[导入与运行说明](../README.md)检查并导入下列目录。请先审阅 `runner.py`。脚本以当前用户权限运行。

```powershell
$dir = './external-tools/umap'
$lang = 'python'
$id = 'umap'
$request = '{"parameters":{"n_neighbors":5,"n_components":2,"seed":17},"output_format":"json"}'
```

在已有工作区中，用上面的 `$request` 依次执行 `external prepare` 和 `external run`。若需检查环境，单独预检并运行 `{"check_dependencies":true}`。省略 `input` 会使用内置示例。
