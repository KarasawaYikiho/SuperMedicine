# Python 热图

用 seaborn 和 Matplotlib 按输入顺序绘制热图。矩阵不超过 400 个单元格时会显示数值。下方示例会生成 3 行 2 列的 PNG 热图，文本列 `label` 不参与计算。

使用带表头的 CSV 或 TSV。请先去除数值编号，确保目标列都被识别为数值并且没有缺失和无穷值。建议先省略 `output_format` 运行一次，在 `stdout` 的 JSON 摘要中核对矩阵形状和列名，再加上 `"output_format":"png"` 重新预检并生成图片。

需要按数值相似性重排行列时，可选 [R 聚类热图](../r_heatmap/README.md)。

## 导入并试用

请在选定 Python 虚拟环境中准备 `pandas`、`matplotlib`、`seaborn`。按[导入与运行说明](../README.md)检查并导入下列目录。请先审阅 `runner.py`。脚本以当前用户权限运行。

```powershell
$dir = './external-tools/heatmap'
$lang = 'python'
$id = 'heatmap'
$request = '{"input":"label,a,b\nA,1,3\nB,2,4\nC,5,7\n","output_format":"png"}'
```

在已有工作区中，用上面的 `$request` 依次执行 `external prepare` 和 `external run`。若需检查环境，单独预检并运行 `{"check_dependencies":true}`。省略 `input` 会使用内置示例。
