# Python 表格分析

示例以 x 预测 y。第二行缺少 y，回归使用其余 3 行，斜率为 2，截距为 3。选择 `output_format: "json"` 可获得 JSON 文件。省略时，`stdout` 是可解析的 JSON 文本。

## 选择分析方法

`parameters.tool_kind` 默认使用 `all-light`，逐项执行下表中的常规分析。某项不适用时会在该项标记 `unavailable`，请逐项查看。若只需一种分析，指定相应方法并用 `parameters.columns` 按顺序给出列名，例如 `"x,y"`。

| 方法 | 选列和结果 |
| --- | --- |
| `descriptive`、`missing` | 数值列的描述统计，或任意列的缺失数和比例 |
| `scale` | 对每列的有效值计算 z 分数和最小最大归一化，结果会略过缺失位置 |
| `correlation` | 至少两列，使用所选数值列均完整的行计算 Pearson 和 Spearman 相关系数 |
| `linear-regression`、`logistic-regression` | 依次给出预测变量和响应变量。逻辑回归需要同时包含 0、1 两类，完全分离或无法收敛时会报错 |
| `pca` | 两列，使用原始尺度的协方差矩阵，返回方差和方差占比 |
| `kmeans` | 两列数值特征。仅此方法接受整数 `clusters`，默认 2，范围 2 至 256，且不能超过互异的完整观测数 |
| `hierarchical-clustering` | 按 1 − 相关系数绝对值列出最接近的至多五对列，不生成树状图 |
| `time-series` | 一列，使用原顺序中相邻且均有效的观测计算差分和一阶自相关 |
| `t-test` | 一列，剔除缺失后至少 4 个观测，按顺序分为前后两半。返回 Welch t 统计量和正态近似的双侧概率 `p_value_approx` |
| `chi-square` | 两列分类变量，返回 Pearson 卡方统计量、自由度和频数 |
| `anova` | 数值列在前，分组列在后，返回单因素方差分析的 F 统计量和自由度 |

`t-test` 的前后拆分适合演示。已有真实分组时，请使用能明确指定组别的检验。`chi-square` 和 `anova` 不计算 p 值。

## 可选包

`random-forest` 检查 `scikit-learn` 的 `sklearn` 模块，`gradient-boosting` 检查 `sklearn`、`xgboost` 和 `lightgbm`。这两项只报告包是否可用，不训练模型，也不接受 `columns`。

## 导入并试用

使用 Python 3.10 及以上版本的标准库即可完成常规计算。按[导入与运行说明](../README.md)检查并导入下列目录。请先审阅 `runner.py`。脚本以当前用户权限运行。

```powershell
$dir = './external-tools/python_data_analysis'
$lang = 'python'
$id = 'python-data-analysis'
$request = '{"input":"group,x,y\nA,1,5\nB,2,NA\nA,3,9\nB,4,11\n","parameters":{"tool_kind":"linear-regression","columns":"x,y"},"output_format":"json"}'
```

在已有工作区中，用上面的 `$request` 依次执行 `external prepare` 和 `external run`。若需检查环境，单独预检并运行 `{"check_dependencies":true}`。省略 `input` 会使用内置示例。
