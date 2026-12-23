# Sessions Helper 桌面版

[macOS 菜单栏应用 Sessions Helper](../README.md) 的 Windows 与 Linux 版：查看本机各编程代理的会话、性能与用量，在会话需要处理时提醒，并可在手机上查看。

[English](README.en.md)

## 系统要求

- Windows 10 22H2 及以上，x86_64。需要 WebView2，多数电脑已有，没有时由安装程序下载
- Linux，x86_64，内核 5.3 及以上，WebKitGTK 4.1（2.44 及以上）：Ubuntu 22.04、Debian 12、Fedora 38 及以上等
- GNOME 须安装 [AppIndicator 扩展](https://extensions.gnome.org/extension/615/appindicator-support/)才能显示顶栏图标。没有图标时，关闭主窗口改为最小化

## 安装

在[下载页](https://sakimizuki.accr.cc/web/index.html)或 [GitHub](https://github.com/SnowGlow-aww/SessionHelper/releases/latest) 取得：Windows 用 `.exe`（只为当前用户安装，不需要管理员权限）或 `.msi`，Debian 与 Ubuntu 用 `.deb`，其他发行版用 `.AppImage`。

安装包没有代码签名，系统会提示来源未知：

- **Windows**：浏览器可能提示“不常下载”。首次运行时 SmartScreen 显示“Windows 已保护你的电脑”，点按“更多信息”后才有“仍要运行”。使用 `.msi` 时，管理员授权窗口显示“未知发布者”。开启了“智能应用控制”的电脑会直接阻止，且不能单独放行，此时无法使用本应用
- 本应用会读取其他进程的信息，安全软件可能误报。请只从以上两处下载，并核对其中所列的 SHA-256
- **Linux**：`.AppImage` 须先设为可执行（`chmod +x`）；部分系统另需 FUSE 2。以图形界面安装 `.deb` 时，软件中心会提示来自第三方
- 需要自行核实的，可按下文从源码构建

不建议为此关闭系统的保护。

## 更新

应用在启动两分钟后检查更新，此后每六小时一次。可在“设置 › 通用”中选择自动安装（默认）、仅提醒或关闭，也可手动检查，并查看更新内容。

| 安装方式 | 自动安装时 |
| --- | --- |
| `.exe` | 在后台更新，不需要管理员权限 |
| `.AppImage` | 在后台替换该文件；文件或其所在的文件夹不可写的，只提醒 |
| `.msi`、`.deb` | 只提醒。点按“立即更新”后，由系统请求管理员权限 |
| 直接运行构建出的程序，没有打包 | 无法得知安装方式，只提醒 |

自动安装等到没有打开的面板与窗口、没有已暂停的进程时进行，完成后在后台重新启动。下载的内容须通过签名与 SHA-256 的核对。新版本不能启动时，以 `.exe` 安装的与 `.AppImage` 自动恢复原来的版本；同一版本三次没有成功的，不再自动尝试，改为提醒。

检查更新只访问 `sakimizuki.accr.cc`，不附带任何内容。自行打包并安装的，同样会更新为下载页的版本；不需要时请改为仅提醒或关闭。

## 与 macOS 版的不同

- 系统托盘的图标只画一个数（等待处理的会话，其次为运行中的），其余写在悬停提示中；GNOME 可在图标旁显示文字
- 结束进程在 Windows 上没有“先请求退出”的做法，会直接结束，未保存的内容将丢失
- 默认只提醒；也可在设置中选用自动暂停或自动干预，需要 Windows 11 或 Linux，Windows 10 只提醒，可手动结束进程。这部分已在 GitHub 的测试机器上以真实进程核对，日常使用中的表现还有待验证
- 备份没有默认位置，须先选择文件夹。选用同步盘中的文件夹时，备份与 macOS 版的格式相同，可以互相恢复
- 手机访问使用固定的名称 `sessions-xxxx.local`，与电脑名称无关
- 暂不支持 WSL 中的会话

设置可与 macOS 版互相导入。

## 命令行

| 命令 | 作用 |
| --- | --- |
| `sessions-helper --background` | 启动而不打开窗口，登录时自动启动即用此项 |
| `sessions-helper --quit` | 退出正在运行的应用，恢复已暂停的进程；等到退出后才返回 |
| `sessions-helper --add-phone <文件夹> [分钟]` | 开启手机访问，把证书、二维码与说明存入该文件夹。供不在电脑前时使用 |
| `sessions-helper --import-cc-switch` | 导入 CC Switch 的用量记录、价格与显示设置，须先退出应用 |
| `sessions-helper --json` | 输出一次扫描结果，便于排查；其中含有会话名称，公开之前请先检查 |

Windows 上程序位于 `%LOCALAPPDATA%\Sessions Helper\sessions-helper.exe`。它是图形程序，终端不会等它结束；需要等待时写作 `start /wait "" "%LOCALAPPDATA%\Sessions Helper\sessions-helper.exe" --quit`。

## 数据

保存在 Windows 的 `%LOCALAPPDATA%\org.sessionshelper.desktop\data`，Linux 的 `~/.local/share/org.sessionshelper.desktop/data`。卸载时默认保留。更新期间，其中的 `update` 文件夹存放下载的安装包与原来的程序，完成后删去。各工具的记录只读取、不修改；联网与隐私的说明与 macOS 版相同。

从备份恢复时，原有的数据移到其中的“恢复前 <时间>”文件夹，确认无误后可自行删除。

运行中的警告与错误写在其中的 `log.txt`，供排查问题；含有文件的位置，公开之前请先检查。

## 从源码构建

需要 [Rust](https://rustup.rs) 1.94 及以上与 Node.js 24.15 及以上；Windows 另需 Visual Studio 的 C++ 生成工具，Linux 另需 `libwebkit2gtk-4.1-dev`、`librsvg2-dev` 与 `patchelf`。

```sh
cd desktop
npm ci --ignore-scripts
npm run tauri -- build        # 安装包在 src-tauri/target/release/bundle/
```

开发时：

```sh
npm run dev                   # 在浏览器中以虚构的数据查看界面，参数见 src/api/demo.ts 开头
npm run tauri -- dev          # 运行应用
npm test && npm run check
cargo test --manifest-path src-tauri/Cargo.toml
```

`scripts/update-test.mjs` 是自动更新的端到端测试，会安装与卸载应用，只在 CI 中运行。`sessions-helper --demo` 使用虚构的数据，不读写任何文件。`sessions-helper --shot <文件夹>` 依次拍下 [scripts/scenes.json](scripts/scenes.json) 所列的各页，只在 Windows 与 Linux 上可用。

模块的划分与约定见 [DESIGN.md](DESIGN.md)。

## 许可

[Apache License 2.0](../LICENSE)。第三方代码与素材见 [THIRD-PARTY.md](../THIRD-PARTY.md)，编入的依赖见 [LICENSES.txt](LICENSES.txt)。
