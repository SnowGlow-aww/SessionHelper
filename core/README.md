# 用量统计核心库

读取各编程工具的本地会话日志，计算 Token 用量与费用，保存在一个 SQLite 数据库里，供应用查询。接口是 `include/usage_core.h` 声明的 C 函数，参数和返回值都是 JSON；桌面版（`desktop/`）以 Rust 直接调用 `usage_core::open` 与 `usage_core::call`，命令相同。

在 macOS、Windows 与 Linux 上使用。各工具日志的默认位置沿用上游的规则，随系统而不同。

代码移植自 [cc-switch](https://github.com/farion1231/cc-switch) 4.0.60（提交 6c5f88a，MIT）。命令的名称、参数与返回值和它的 Tauri 命令（`src-tauri/src/commands/usage.rs`）一致，文件位置也与上游对应，每个移植的文件第一行注明出处。会话日志的供应商同样返回占位名（如 `Claude (Session)`），它是筛选的取值，由界面在显示时翻译。

## 支持的工具

Claude Code、Codex、Gemini CLI、OpenCode、Grok Build、Pi、Oh My Pi、MiniMax Code、Antigravity、Kimi Code、ZCode、Qoder CLI、GitHub Copilot CLI、WorkBuddy、CodeBuddy（CLI 与 IDE）、DeepSeek Harness、FtAi。日志只读取，不修改。

## 与上游的差别

去掉的部分：

- 供应商管理、本地路由、切换配置、账号、Tauri 界面，以及所有联网功能。价格目录与汇率由应用自己获取，目录的结果用 `record_models_dev_sync_result` 写入。
- 在 cc-switch 里指定的各工具目录。这里使用默认位置，以及各工具自己的环境变量。
- 按供应商配置判断的 DeepSeek 峰谷计价。这里不保存供应商配置，只有能从日志确认是 DeepSeek 账号登录的请求分峰谷；导入的记录沿用原来的档位。

改动的部分：

- 数据库只有用量相关的表，结构与 cc-switch 相同；`providers` 只有 `id`、`app_type`、`name` 三列。自定义价格保存在数据库旁边的 `model-pricing.json`。
- 统计查询使用单独的只读连接，扫描期间不必等待。
- 重建 Codex 用量之前的备份保留 3 份，放在数据库旁边的 `backups` 目录。
- 读取其他工具的数据库时，不在对方的文件夹里留下 `-wal` 与 `-shm`。
- 扫描的各线程沿用调用方的优先级。
- Windows 上替换文件遇到拒绝访问时稍候再试；Oh My Pi 在 Windows 上不看 `XDG_DATA_HOME`。
- 价格目录的自动同步默认关闭；内置价格增补了 Claude Opus 5.6 与 Sonnet 5.6。
- 每日维护时补算此前因缺少价格而按 0 计入的明细。
- DeepSeek Harness 的导入拆为共用的 `session_usage_dsh_like` 与它自己的 `session_usage_dsh`，另增格式相同的 FtAi；没有核对过的格式版本不导入。同步上游时须分别对应。

新增的命令：

| 命令 | 参数 | 说明 |
| --- | --- | --- |
| `maintain` | `retainDays`（可省略，默认 30） | 把超过保留天数的明细汇总后删除，回收空间。上游在启动时和每天自动执行，固定保留 30 天 |
| `import_cc_switch` | `path` | 从 cc-switch.db 导入历史用量，只读打开。返回新增的 `requests`、`dailyRollups`、`pricing`、`syncedFiles`；重复导入不会重复计数，规则见 `src/import.rs` |
| `get_session_stats` | `startDate`、`endDate`、`appType`（均可省略） | 各会话的费用、请求数、Token 与最近使用时间 |
| `get_usage_slices` | 同上，另有 `sessionId`、`hourly` | 按时段、工具、模型与 effort 细分的用量 |
| `get_usage_timing` | 同上 | 速度、首字延迟与耗时，按合计、时段、工具、模型、effort 与会话分组 |
| `get_session_usage_summary` | `appType`、`sessionId` | 一个会话的用量，上游用于会话阅读页 |

## 编译与测试

```sh
./build.sh <输出目录> [<目标三元组>]     # 得到 libusage_core.a
cargo test --features test-hooks        # 上游的单元测试，加上导入与 C 接口的测试
```

需要 Rust 1.89 以上。中间产物的位置由环境变量 `CARGO_TARGET_DIR` 指定。测试的临时目录（`TMPDIR`）路径里不能有名为 `sessions` 的文件夹，否则 Codex 的一项测试会认错文件。

核对数据时可以直接执行命令：

```sh
cargo run --release --example usage -- /tmp/usage.db sync_session_usage get_usage_summary
```

在 Swift 里链接：

```sh
swiftc -import-objc-header core/include/usage_core.h -L <输出目录> -lusage_core …
```
