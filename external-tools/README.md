# 导入和运行 Python、R 工具

每个工具目录包含一份 `tool.yaml` 和一个独立脚本。可在本机命令行或终端工作台的工具清单中核对并导入。运行脚本需在本机命令行单独授权，无需配置模型。

| 需要做的事 | 选择工具 | 结果文件格式 |
| --- | --- | --- |
| 统计行列数和各列缺失数 | [R 示例](r_template/README.md) | txt |
| 描述统计、相关、回归和聚类 | [Python 表格分析](python_data_analysis/README.md)、[R 表格分析](r_data_analysis/README.md) | Python 用 json，R 用 txt |
| 热图 | [Python 原序热图](heatmap/README.md)、[R 聚类热图](r_heatmap/README.md) | png |
| UMAP 降维 | [Python UMAP](umap/README.md)、[R UMAP](r_umap/README.md) | json、png、jpg、svg |

## 准备解释器和依赖

将受信任的 Python 3 或 Rscript 所在目录放在当前终端的 `PATH` 前面。Python 推荐使用独立虚拟环境，进入环境后再启动 SuperMedicine。R 需要使用选定 Rscript 能在 `--vanilla` 模式下访问的软件包库。Python 的 `-I` 隔离模式会忽略用户级安装目录和 `PYTHONPATH`。运行器会为每次调用创建临时主目录，清空大部分环境变量，包括 `R_LIBS_USER`。

按工具说明准备依赖。应用不会自动安装包。预检只查找解释器，不启动脚本。**运行脚本和检查依赖都需要明确授权。脚本拥有当前用户的文件和网络访问权限。** 请先阅读入口脚本，只导入可信版本。

## 第一次使用

下面在仓库根目录用 PowerShell 7 演示 R 缺失统计。已有工作区时，把 `demo` 替换成自己的工作区 ID，跳过初始化。也可把 `$dir` 改为该工具目录的绝对路径。

```powershell
supermedicine -w demo workspace init --name 示例
$dir = './external-tools/r_template'
$lang = 'r'
$id = 'r-template'
$info = supermedicine external inspect $dir | ConvertFrom-Json
$info.manifest
$info.digest
```

核对名称、依赖、脚本与摘要后，再导入到选定工作区。

```powershell
supermedicine -w demo external import $dir --digest $info.digest
supermedicine -w demo external list
supermedicine -w demo external show $lang $id
```

准备一个请求。示例包含一行缺失数据。若先检查依赖，改用单独的 `$request = '{"check_dependencies":true}'`。不要在同一个请求中加入数据或其他参数。

```powershell
$request = '{"input":"sample,score\nA,12\nB,NA\nC,7\n","output_format":"txt"}'
$plan = $request | supermedicine -w demo external prepare $lang $id | ConvertFrom-Json
$plan
```

检查工作区、工具摘要、参数和 `timeout_seconds`。如果出现 `missing_runtime`，先修正当前终端的 `PATH` 再预检。确认后使用同一份请求运行。

```powershell
$result = $request | supermedicine -w demo external run $lang $id --approval $plan.approval --allow-user-code | ConvertFrom-Json
$result.status
$result.dependency_message
$result.stdout
```

`completed` 表示进程成功结束。有文件时可将返回的 `output.base64` 解码到新文件。下面的写法遇到同名文件会停止，保留原文件。

```powershell
if ($result.status -eq 'completed' -and $result.output) {
    $file = [IO.File]::Open("result.$($result.output.format)", [IO.FileMode]::CreateNew)
    try {
        $bytes = [Convert]::FromBase64String($result.output.base64)
        $file.Write($bytes, 0, $bytes.Length)
    } finally {
        $file.Dispose()
    }
}
```

## 换成自己的数据

各工具页面给出 `$dir`、`$lang`、`$id` 和请求示例。传入 CSV 或 TSV **文本**，第一行是表头。用 `input_format` 指定 `csv` 或 `tsv`，默认 CSV。省略 `input` 会使用内置样例。传给工具的临时文件名由应用生成，请勿在请求中填写本机路径。可在预检前用以下方式读取 UTF-8 表格。

```powershell
$request = @{
    input = Get-Content -LiteralPath './table.tsv' -Raw -Encoding utf8
    input_format = 'tsv'
    output_format = 'txt'
} | ConvertTo-Json -Compress
```

修改参数、输入、工作区、解释器或脚本后重新预检。绘图工具检查依赖或运行失败时，查看 `dependency_message` 和 `dependency_status`。

- `missing` 表示找不到包。按 `missing_dependencies` 核对所选解释器的包库。Python UMAP 需要 `umap-learn`，R UMAP 需要 `umap`。
- `unusable` 表示能找到包，但它无法加载或缺少所需功能。按 `unusable_dependencies` 核对包版本、关联依赖和解释器兼容性。修复环境后，用 `{"check_dependencies":true}` 单独预检并运行一次。

单次输入正文上限为 1 MiB，整个请求 JSON 上限为 2 MiB。标准输出和错误输出各限 1 MiB，单个结果文件限 8 MiB。一般运行限 30 秒，Python UMAP 计算限 180 秒。超时或超限时，先减少数据量或仅运行所需的分析。

## 更新和移除

工作区保存清单和脚本的快照。修改原目录后，先查看当前快照，再检查新目录。核对工具编号、版本和内容摘要后，执行替换。

```powershell
$old = supermedicine -w demo external show $lang $id | ConvertFrom-Json
$new = supermedicine external inspect $dir | ConvertFrom-Json
$old.manifest
$new.manifest
supermedicine -w demo external replace $lang $id $dir --expected-digest $old.digest --revision $old.revision --digest $new.digest
```

替换保持原来的启停状态。更换失败时旧快照仍然可用。停用、启用和移除也要同时核对摘要和修订号。

```powershell
$tool = supermedicine -w demo external show $lang $id | ConvertFrom-Json
supermedicine -w demo external disable $lang $id --digest $tool.digest --revision $tool.revision
```

重新读取当前快照后，将 `disable` 换成 `enable` 可启用，换成 `remove` 可移除。移除会保留原目录和已保存的结果。已启动的任务继续使用原快照。工具内容或启停状态发生变化后，原确认值失效，请重新预检。
