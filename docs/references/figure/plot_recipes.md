# 可复现的绘图示例

`supermedicine figure` 接收一个 JSON 对象。`series` 中各列必须等长。保存输入、筛选条件和导出结果，便于复核。

## 有序观测

```json
{
  "kind": "line",
  "x": [1, 2, 4, 5],
  "x_label": "Week",
  "y_label": "Score",
  "series": [{"name": "GroupA", "values": [3, 5, null, 6]}],
  "formats": ["svg", "png"]
}
```

将 JSON 保存为 `trend.json` 后，执行 `Get-Content -Raw trend.json | supermedicine figure`。检查横轴间距和缺失位置，确认图注中写明观测单位。

## 相关性散点图

```json
{
  "kind": "scatter",
  "x": [1, 3, 4, 8],
  "series": [{"name": "Score", "values": [2, 5, 4, 9]}],
  "formats": "svg"
}
```

每对坐标来自同一行。出现重叠时，核对原表中的重复数值和实际样本量。需要回归估计时单独运行 `stats.regression`。

## 矩阵

使用 `heatmap` 表示有明确行列标签的矩阵。先确认颜色表示原值、标准化值还是其他变换。需要保留原始顺序或聚类重排时，可选择对应的[外部工具](../../../external-tools/README.md)。

[输出尺寸](journal_specs.md) · [视觉复核](visual_review.md)
