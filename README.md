# SessionHelper

macOS 菜单栏上的编程代理看板：现在开着几个会话，跑着多少个代理，各自用的是什么模型和 effort，占用多少内存，一共用了多少。

*A macOS menu bar app for people who run many coding agents at once. It lists Claude Code, Codex and Antigravity sessions with every workflow agent and subagent, their models and effort, watches CPU, memory and GPU per session, warns about leaks, and tracks token usage and cost. The UI is in Simplified Chinese.*

![会话](docs/sessions.png)

## 功能

### 会话

- 菜单栏显示等待处理的会话、运行中的会话与代理的数量，也可加上 CPU、内存、GPU、今日费用等
- 按“模型 × effort”合计正在运行的代理
- 逐个列出会话：运行中、后台运行中、等待处理或空闲，以及当前的模型与 effort；点按可在对应应用中打开
- Claude Code 的 workflow 可以展开，按阶段查看每个代理的模型、effort 与已运行时长；子代理按层级显示
- 标明长时间没有新输出的代理

模型与 effort 取自代理实际发出的请求，而不是启动时的参数。

| 工具 | 会话 | 子代理 | workflow | 自动干预 |
| --- | --- | --- | --- | --- |
| Claude Code（终端、桌面版、IDE） | ✓ | ✓ | ✓ | ✓ |
| Codex | ✓ | ✓ | — | 仅提醒 |
| Antigravity（`agy`、桌面版、IDE） | ✓ | ✓ | — | 仅提醒 |

云端会话不在本机运行，只能列出由本机会话派出的云端会话名称与链接，无法得知其状态。

### 提醒

会话提问、请求授权、运行结束时发送系统通知，点按即可打开该会话。也可在 workflow 结束、代理受限停下或长时间没有输出时提醒。提示音、免打扰时段、静音的会话均可设置。

### 性能与干预

![性能](docs/performance.png)

按会话统计 CPU、内存与 GPU 占用，并持续检查：内存持续增长（疑似泄漏）、闲置的残留进程、内存超过上限、系统内存告急、处理器或图形处理器持续占满。

**默认只提醒，不操作任何进程。** 可在设置中选用“自动暂停”或“全自动”，也可逐项设定阈值与处理方式：

- 只处理 Claude Code 会话执行的命令，不涉及会话自身、MCP 服务和其他应用
- 结束前先暂停片刻，其间可选择继续运行；期满时内存已不再吃紧的，不结束
- 正在监听端口的服务至多暂停，除非其自身的内存持续增长
- 系统内存告急时，一次只处理占用最多的一条命令；处理后没有好转的，不再牵连其他没有增长的命令
- 半小时内的暂停与结束次数有上限；可指定不干预的进程与会话
- 已暂停的进程在菜单栏与性能页标明，退出应用时自动恢复运行

结束进程会丢失其未保存的结果，选用前请了解这一点。

### 用量统计

![用量](docs/usage.png)

Token、费用、请求数、缓存命中率、TPS、TTFT 与单次耗时的合计与走势，按模型与 effort、工具或会话列出明细，并可查看逐条请求。统计核心移植自 [cc-switch](https://github.com/farion1231/cc-switch)，覆盖 16 种工具的会话日志；可设置币种、汇率与模型定价，也可从 CC Switch 导入历史数据。费用按各模型的 API 单价估算，不等于订阅的实际扣费。

### 手机访问

<img src="docs/phone.png" alt="手机页面" width="760">

在“设置 › 手机访问”中开启后，同一局域网内的手机可用浏览器查看会话、性能与用量。默认关闭；只能查看，不能操作。

- 以 HTTPS 加密，用通行密钥（面容、指纹或锁屏密码）登录，没有密码可供猜测
- 添加手机须在 Mac 上发起：先让手机信任本机的证书（可隔空投送；扫码下载时须核对指纹），再扫码登记通行密钥。二维码只能使用一次，十分钟内有效
- 证书在本机生成，限定只对这台 Mac 的名称有效；签发所用的私钥随即丢弃，因此手机信任它不影响其他网站
- 只接受来自局域网地址的连接；移除手机后，其登录立即失效；每次添加成功都会发送通知
- 不在 Mac 前时，可用 `SessionHelper --add-phone <文件夹> [分钟]` 开启并生成证书与二维码
- 通行密钥要求以名称访问，因此须使用 `https://<Mac 的名称>.local:8443`，不能使用 IP 地址。Mac 的名称改变后，原有的通行密钥暂时不能使用，改回原名即可恢复

### 主题与备份

- 侧栏、顶栏与菜单栏面板采用液态玻璃（macOS 26 及以上），可调整底色浓度或关闭
- 内置数套主题，可更换强调色，或复制后逐项修改颜色与圆角；正文、说明与合计数值的字号，以及面板宽度与显示的内容均可分别调整
- 可定期将设置、用量数据与干预记录备份到 iCloud 云盘或其他文件夹，并从备份恢复；多台 Mac 的备份分开存放
- 设置可导出、导入

## 安装

需要 macOS 15 及以上、Xcode 与 [Rust](https://rustup.rs) 1.89 及以上。

```sh
git clone https://github.com/SnowGlow-aww/SessionHelper.git
cd SessionHelper
./build.sh
```

`build.sh` 编译、签名，安装到 `/Applications/SessionHelper.app` 并打开。`./build.sh --test` 运行测试，`./build.sh --package` 只打包、不安装。

登录时自动启动默认关闭，可在“设置 › 通用”中开启。

## 数据与隐私

- 会话与用量只读取各工具写在本机的记录，不修改其中任何文件，也不需要安装钩子
- 判断进程归属时会读取进程的环境变量，只取其中的会话标识，不保存、不输出其他内容
- 数据保存在 `~/Library/Application Support/SessionHelper`
- 本应用不向任何服务器发送数据。手机访问只在局域网内进行，且默认关闭。仅在你启用自动汇率或价格同步、或手动更新时，才会访问汇率与模型价格网站
- 备份默认关闭。启用并存放于 iCloud 云盘时，由系统上传。用量数据库含有会话标识与日志文件的完整路径，路径中可能有项目文件夹的名称

## 说明

各工具的记录格式并非公开接口，版本更新后可能需要适配。以下命令输出一次扫描结果，便于排查：

```sh
/Applications/SessionHelper.app/Contents/MacOS/SessionHelper --json
```

其中含有会话名称等信息，公开之前请先检查。

## 许可

[MIT](LICENSE)。第三方代码与素材的来源及许可见 [THIRD-PARTY.md](THIRD-PARTY.md)。
