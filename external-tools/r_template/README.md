# R 缺失值统计示例

读取带表头的 UTF-8 CSV 或 TSV，报告行数、列数、缺失单元格总数和每列缺失数。下方示例应得到 `rows=3`、`columns=2`、`missing=1`，缺失值位于 `score` 列。

表头必须非空且不重复，每条记录的列数要一致。忽略完全空白的行。去除单元格两端的空白后，空字符串、`NA`、`N/A`、`NaN`、`None`、`null` 和单独的句点都计为缺失，英文大小写不限。如果某个标记是有效分类，请先重新编码。

`output_format` 只接受 `txt`。省略时在 `stdout` 查看文本。处理制表符分隔的数据时设置 `"input_format":"tsv"`。

## 导入并试用

使用 R 自带的函数，无需额外安装包。按[导入与运行说明](../README.md)检查并导入下列目录。请先审阅 `runner.R`。脚本以当前用户权限运行。

```powershell
$dir = './external-tools/r_template'
$lang = 'r'
$id = 'r-template'
$request = '{"input":"sample,score\nA,12\nB,NA\nC,7\n","output_format":"txt"}'
```

在已有工作区中，用上面的 `$request` 依次执行 `external prepare` 和 `external run`。若需检查环境，单独预检并运行 `{"check_dependencies":true}`。省略 `input` 会使用内置示例。
