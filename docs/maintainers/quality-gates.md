# 验证与依赖维护

在独立源码副本中使用 `rust-toolchain.toml` 指定的工具链。测试资料放入临时目录。记录操作系统、提交和实际执行的命令。

## 本地检查

```sh
cargo fetch --locked
cargo fmt --all --check
cargo clippy --locked --workspace --all-features --all-targets -- -D warnings
cargo clippy --locked -p supermedicine-ui --target wasm32-unknown-unknown -- -D warnings
cargo test --locked --workspace --all-features --all-targets
cargo test --locked -p supermedicine --lib external::tests::preflight_distinguishes_adjacent_float_parameters -- --exact
cargo check --locked -p supermedicine --no-default-features --all-targets
cargo run --locked -p supermedicine-xtask -- verify
cargo run --locked -p supermedicine-xtask -- notices --check
cargo deny --workspace --all-features --locked check advisories sources
```

安装 `cargo-deny` 后执行最后一项。设置 `SM_TEST_INTERPRETERS=1` 并把 Python 3 与 Rscript 放入 PATH，可启用真实脚本往返验证。需要第三方包的工具按各自清单准备独立环境。

单独测试原生包时，核对相邻小数产生不同的参数与确认值，等价科学计数法产生相同确认值。工作区测试会合并依赖特性。CI 还会通过独立编译的服务和 WebAssembly 界面，直接核对预检结果中的两个参数字符串。

Windows 测试通过系统 ConPTY 在后台运行真实终端工作台。可用 `cargo test --locked -p supermedicine --test tui_conpty` 单独复测。按宿主输出选择带边界标记或普通文本的粘贴方式。两者都要验证换行不会提交，另查组合字符、F4 写入和退出状态。退出时检查宿主转发的终端模式是否已恢复。两个伪终端依赖只参与 Windows 测试。

存档场景通过隔离的本机服务保存合成问答，再在终端检查选题、取消、切换对话和斜杠命令保护。退出后核对原存档和问答历史。

摘录场景从终端打开同页第二处相同引文，Esc 返回后检查列表与写入次数。另用 `experience list --linked` 和 `experience source` 检查工作区、修订和字节偏移。分别改动来源页、已翻到的页面和原件，验证从帮助页返回时拒绝失效内容。

终端按 N 摘录，核对软换行、CRLF、组合字符、扩选、窗口缩放和取消批注。Windows 使用 F4 写入后，从 CLI 读取原文。另用两条日志检查终端分行、重定向字符串与 `--json` 的结构化输出。

四个程序入口逐层核对命令帮助、退出码和参数说明。参数错误只显示错误类型，避免回显私有输入。

完成七个工具的环境准备后，加上 `SM_TEST_PLOTS=1` 验证热图、UMAP 图片和坐标。使用不含绘图依赖的独立解释器时，设置 `SM_TEST_PLOTS=missing` 检查缺包提示。两种环境分开运行。

Windows x64 可直接运行 `cargo run --locked -p supermedicine-xtask -- plot-check`。先将工作流指定的 Python 和 R 放入 PATH。此命令并行准备 Python 虚拟环境与 R 副本，检查缺包提示后并行下载固定版本的 Python 二进制包和指定日期的 R 仓库快照。两侧使用独立的缓存和临时目录。依赖检查全部通过后依次验证正常绘图和依赖损坏。

缺包、正常绘图和依赖损坏三个阶段依次执行。每个阶段内 Python 和 R 并行检查，同一解释器逐项执行。两个任务都结束后再报告失败。

CI 在任务临时目录设置 `SM_WASM_BUILD_DIR`。同一源码路径的不同原生配置复用浏览器目标目录。多份源码共用 `CARGO_TARGET_DIR` 时，Cargo 按检出路径重新执行构建脚本，脚本按路径分别缓存 WebAssembly。生成的绑定写入各配置自己的 `OUT_DIR`。交替构建同版本的两份源码时，应分别检查页面与内嵌模块。

## 无头浏览器

```sh
cargo build --locked -p supermedicine --bin supermedicine -p supermedicine-xtask --bin supermedicine-xtask
cargo run --locked -p supermedicine-xtask -- browser --scenario diagnostics
cargo run --locked -p supermedicine-xtask -- browser --scenario access
cargo run --locked -p supermedicine-xtask -- browser
```

自定义目标目录时，传入 `--bin` 和可执行文件路径。可用 `--chrome` 指定浏览器。回归使用独立浏览器配置、临时工作区和回环模型，检查真实表单、流式响应、文件下载、快捷键与退出。浏览器和 CLI 共同访问临时库，验证旧配置提交不会覆盖并发修改。对话用例覆盖论文选文、独立草稿、切换模型后的失效恢复，以及 OpenAI 兼容和原生 Ollama 两条路径。

单独复测笔记可用 `browser --scenario notes`。开始拦截前，用当前标签页的本地图标请求确认浏览器已就绪。只有图标请求可以重试。测试在 Ctrl+Enter 后跟踪同一条保存请求，等服务端完成写入再暂停回执。切换工作区、继续编辑并取消刷新后，核对两边的内容和修订。

通过 CLI 并发删除正在编辑的笔记，再测试取消、转为私有草稿和另存。保存后暂停列表读取，立即查看最新内容。分别中断保存和删除后的刷新，检查可见记录及数据库修订。重复选文场景检查第二处中文摘录的精确位置、无批注时的标签建议、删除论文后的草稿恢复和模型请求次数。

从笔记返回原文时核对网络请求，确认只读取一次已核验的摘录及其页面。重新生成回答后，用模拟模型的实际请求验证草稿仍跟随所选分支，失效的上下文仍需手动处理。

删除功能的回归还会在服务端完成写入后暂停创建回执。重新打开列表并删除新笔记，再放行回执，检查已删除的条目不会重新出现。

在 320 × 450 的问答页和 320 × 360 的阅读器里触发错误。检查输入框和发送按钮可用，通过键盘展开、返回和关闭通知。

页面跳转和退出登录后，等待新的主文档触发 `DOMContentLoaded` 再检查界面。论文列表测试会暂停刷新响应，在按下鼠标后放行，等列表更新完再松开，检查一次点击能打开原文。

统计回归覆盖工作区切换、未分配的草稿、延迟回执和图幅设置。核对接近 1 的 Welch 概率。下载 CSV 后重新导入，逐字对照 JSON 和图表规格中的大整数。重绘后核对相邻的双精度横坐标和缺失观测的位置。

工具草稿回归检查无效 JSON、取消、手动恢复、还原示例、质量检查失败和工作区同名重建。核对预检与计算次数，确保载入草稿不提交输入。模板回归在提交后暂缓回执或阻断列表读取，检查后续修改和已完成操作的提示。

模型列表测试使用临时端口和带路径前缀的模拟服务。检查实际请求次数、凭据隔离、模型过滤和确认保存。默认地址测试只核对生成的请求，避免访问开发机正在运行的 Ollama。

配置诊断场景使用独立的临时配置、模拟密钥和环境限制，检查来源优先级、密钥隐藏、键盘展开、刷新和窄屏布局。存档场景比较浏览器与 CLI 导出的 Markdown，并检查取消、切换工作区、拒绝覆盖和删除确认。

离线迁移测试在临时目录中逐次启动 CLI。检查缺库时不会补建，错误摘要和已存在的目标会被拒绝。恢复后比较论文原件和证据集，确认带密钥的服务处于锁定状态。Unix 浏览器测试单独生成一次性模型密钥文件，浏览器进程不接收该设置。

访问认证场景使用 OpenSSL 创建临时回环证书，仅为本次无头浏览器进程指定证书公钥指纹。场景验证错误密钥、登录失效后保留草稿与手动重试、原件下载、PDF 预览、退出和独立统计页。测试不改系统信任库。

浏览器密钥输入通过合成的粘贴事件检查，不读取系统剪贴板。输入法回归用组合事件检查选词、高亮和焦点，并拦截意外的联网检索。论文导入检查切换工作区、取消、确认放弃和同名重建。重定向启动的 `tui` 会在读取配置和初始化数据库前退出，`tui --dry-run` 保留原来的状态检查。

阅读器用带扫描页的 PDF 检查原版面、缩放、横竖屏切换和文字查找。浏览器会核对实际解码的像素，并确认没有文字的页面无法直接发起问答。两个可执行入口的管道测试使用临时目录，不打开桌面窗口。

流式回归暂停模拟服务的首个数据块，确认界面先显示接收进度，复核后才显示正文。检查数学公式的实际 MathML 节点、无法解析时的原文、行内代码及 Markdown 导出。

## 更新依赖

先运行 `cargo update --dry-run` 查看可兼容更新，审阅直接依赖的版本与功能开关。修改清单后刷新锁文件，核对新增来源、平台依赖和授权要求。WebAssembly 的绑定生成器与运行时必须使用匹配版本。

执行 `cargo fetch --locked`，再运行 `cargo run --locked -p supermedicine-xtask -- notices`。生成器检查本机归档与锁文件中的校验值，合并各平台运行和构建依赖。若补充许可的上游版本改变，重新核对原文、来源和摘要后再更新固定值。

## 版本与归档

用 `cargo run --locked -p supermedicine-xtask -- version X.Y.Z` 同步版本。更新变更记录并在干净的 Git 提交上运行 `cargo run --locked -p supermedicine-xtask -- release validate`。该命令核对提交、版本和发行说明。

[Windows 构建与独立复验](../architecture/release-architecture.md)由 CI 接续完成。
