# R 表格分析

示例以 x 预测 y。第二行缺少 y，回归使用其余 3 行，斜率为 2，截距为 3。选择 `output_format: "txt"` 可获得格式化的 R 文本。省略时在 `stdout` 查看同一份 R 列表。

## 选择分析方法

`parameters.tool_kind` 默认使用 `all-light`，逐项执行下表中的常规分析。某项不适用时会在该项标记 `unavailable`，请逐项查看。若只需一种分析，指定相应方法并用 `parameters.columns` 按顺序给出列名，例如 `"x,y"`。

| 方法 | 选列和结果 |
| --- | --- |
| `descriptive`、`missing` | 数值列的描述统计，或任意列的缺失数和比例 |
| `scale` | 对每列计算 z 分数和最小最大归一化，缺失位置保留 NA |
| `correlation` | 至少两列，使用所选数值列均完整的行计算 Pearson 和 Spearman 相关系数 |
| `linear-regression`、`logistic-regression` | 依次给出预测变量和响应变量。逻辑回归需要同时包含 0、1 两类，完全分离或无法收敛时会报错 |
| `pca` | 至少两列，标准化后执行 `prcomp`，返回主成分方差和载荷 |
| `kmeans` | 一列或多列数值特征。仅此方法接受整数 `clusters`，默认 2，范围 2 至 256，且不能超过互异的完整观测数 |
| `hierarchical-clustering` | 对列间欧氏距离做完全链接层次聚类，返回列顺序和标签 |
| `time-series` | 一列，使用原顺序中相邻且均有效的观测计算差分和一阶自相关 |
| `t-test` | 一列，剔除缺失后至少 4 个观测，按顺序分为前后两半。使用 R 的 Welch 双样本 `t.test` |
| `chi-square` | 两列分类变量，使用 `chisq.test`，2×2 表默认做连续性校正 |
| `anova` | 数值列在前，分组列在后，返回单因素 `aov` 摘要 |

`t-test` 的前后拆分适合演示。已有真实分组时，请使用能明确指定组别的检验。

## 可选包

`random-forest` 检查 `randomForest`，`gradient-boosting` 检查 `xgboost` 和 `lightgbm`。这两项只报告包是否可用，不训练模型，也不接受 `columns`。

## 导入并试用

使用 R 自带的函数，无需额外安装包。按[导入与运行说明](../README.md)检查并导入下列目录。请先审阅 `runner.R`。脚本以当前用户权限运行。

```powershell
$dir = './external-tools/r_data_analysis'
$lang = 'r'
$id = 'r-data-analysis'
$request = '{"input":"group,x,y\nA,1,5\nB,2,NA\nA,3,9\nB,4,11\n","parameters":{"tool_kind":"linear-regression","columns":"x,y"},"output_format":"txt"}'
```

在已有工作区中，用上面的 `$request` 依次执行 `external prepare` 和 `external run`。若需检查环境，单独预检并运行 `{"check_dependencies":true}`。省略 `input` 会使用内置示例。
