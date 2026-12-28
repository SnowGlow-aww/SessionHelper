# Sessions Helper 桌面版（Windows 与 Linux）实施方案

本文供各部分同时开工使用。代码中的类型以下列文件为准，本文不重复抄写：

| 文件 | 内容 |
| --- | --- |
| `src-tauri/src/contract.rs` | 两端共用的全部类型，唯一的定义 |
| `src/api/types.ts` | 由上一文件生成的 TypeScript（`npm run types`），不可手改 |
| `src/api/commands.ts`、`events.ts` | 每个命令与事件的参数、返回值 |
| `src-tauri/commands.txt` | 命令名单，`build.rs` 据此登记权限 |
| `src-tauri/src/sys/mod.rs` | 与操作系统打交道的接口（trait） |
| `src-tauri/src/*/mod.rs` | 各部分对内公开的函数，签名与说明以代码中的为准；`cargo doc --no-deps` 可查看 |

标记：**〔测〕** 为依据文档或源码得出、须在真机上核对的；没有标记的平台细节取自官方文档或公开源码。各部分已经合入，见第 6.5 节；目前没有在 Windows 或 Linux 上运行过任何代码，只在 macOS 上编译与测试，另以两个系统为目标通过了类型检查（C 依赖以空的编译器代替）。“原版”指仓库中的 macOS 版，路径从仓库根目录算起。

---

## 1. 目标与取舍

### 1.1 目标

- 功能与原版对等：会话、提醒、性能与干预、用量与定价、手机访问、主题、备份、中英文。
- 界面沿用同一套排版、主题色、圆角与文字，只在各平台另有习惯之处不同。
- 数据留在本机；对各工具的记录只读；除检查更新、汇率、价格目录与手机推送外不联网。
- 做不到的如实隐藏或说明，不假装支持。**识别命令、暂停、核对启动时间三项在某个系统上没有通过真实进程的测试之前，该系统不提供自动暂停与结束。**

最低系统：Windows 10 22H2；Linux 须有 WebKitGTK 4.1（2.44 以上）与 5.3 以上的内核。首版只做 x86_64；ARM 待有机器可测时再加。

### 1.2 与原版不同之处

| 原版 | Windows | Linux |
| --- | --- | --- |
| 菜单栏图标旁并排多个数值 | 小方图标：以颜色区分正常、有等待、有暂停，图标上画一个数（等待处理，其次运行中），其余写入悬停提示 | 同左；GNOME 的扩展可在图标旁显示文字，与原版相近 |
| 点按图标打开面板 | 相同，面板贴近图标 | KDE 可点按。GNOME 单击只出现菜单，由菜单打开面板；没有托盘时关闭主窗口改为最小化 |
| 菜单栏各项可换 SF Symbols 图标 | 不提供。导入原版设置时保留其值 | 同左 |
| 暂停进程 | Windows 11：`NtCreateProcessStateChange`，应用崩溃时系统自动恢复进程。Windows 10 没有可靠做法，不提供暂停，因而也不提供自动干预，只有提醒与手动结束 | SIGSTOP，另有守护子进程，崩溃后立即恢复 |
| 结束进程先请求退出，15 秒后强制 | 没有等同的请求，直接结束；界面写明“直接结束，不会保存” | 相同 |
| 整组 CPU 含短命的编译进程 | 系统不把已结束子进程的时间计入上级，编译一类任务会低估；性能页的问号中说明 | 相同 |
| 备份默认存入 iCloud 云盘 | 没有默认位置，须先选文件夹（可选同步盘中的） | 同左 |
| 隔空投送证书 | 扫码下载，或保存证书文件 | 同左 |
| 本机名称 `<主机名>.local` | 首次开启时生成固定的 `sessions-xxxx.local`，由应用自己应答（第 8.5 节） | 同左 |
| 对应应用在前台时不提醒 | 相同 | X11 可行；Wayland 取不到，隐藏该项 |
| 派出的云端会话 | 相同〔测〕 | 有 Claude 桌面应用时才显示 |
| WSL 中的会话 | 首版不支持，会话设置页写明。第二阶段随附扫描器在发行版内运行 | — |
| 系统提示音列表 | 系统通知音：默认、即时消息、邮件、提醒、短信 | 声音主题中的 `message-new-instant`、`complete`、`dialog-warning`、`bell` |
| 离屏截图 `--render` | `--demo --shot`，由网页引擎截取（第 5.3 节） | 同左 |

设置页中的“菜单栏”改称“托盘”，单位“点”改为“像素”，“在访达中显示”改为“在文件管理器中显示”，手机页面与接口文字中的“Mac”改为设备名称。

### 1.3 平台习惯

- 使用系统标题栏（不自绘），颜色随主题：Windows 11 以 DWM 设定标题栏底色，其余按明暗切换。侧栏顶部因此不留空白。
- 主窗口关闭即释放页面，应用留在托盘；`Ctrl+W` 关闭窗口，`Ctrl+,` 打开设置，`Esc` 收起面板与弹窗。
- 滚动条用系统样式；字体依次为 Windows `Segoe UI Variable Text, Segoe UI, Microsoft YaHei UI`，Linux `system-ui, Noto Sans CJK SC`。
- 对话框中主要按钮在 Windows 上居左、Linux 上居右；其余次序相同。
- 不使用 Mica 与 Acrylic：液态玻璃画的是页面内容，看不到窗口之后的材质，两者叠用会露出一块实色。窗口一律不透明。

### 1.4 液态玻璃

一律使用 [bilalgursen/liquid-glass](https://github.com/bilalgursen/liquid-glass)（MIT），固定在提交 `eb79ea775ff7f099145a2731c4468dc756337fbf`（3.4.26）。它不是 npm 包，按其规则把所需文件**原样**复制到 `src/glass/kit/`，由 `scripts/kit.py` 与测试核对摘要；样式只通过属性调整，不改源文件。文件已在契约阶段复制。npm 上名称相近的包都不是它。

所需文件（已用本方案的依赖版本通过类型检查与打包）：

```
engine.ts  dom-snapshot.ts  glass-layer.tsx  glass-lens.tsx  glass-popup.tsx  glass-button.tsx
glass-card.tsx  glass-dialog.tsx  glass-menu.tsx  glass-popover.tsx
controls/Switch.tsx  controls/shared.ts  controls/glass/{draw,physics,refractionMap,runtime,tokens,useGlassCanvas}.ts
```

它依赖 `@ui-sdk/core` 与 `@ui-sdk/react`（Apache-2.0，负责键盘、焦点与读屏），两者固定为 `0.1.0-beta.13`，即该提交所用的版本；仍在测试阶段，不随意升级。

**用在哪里**（内容卡片、表格、图表一律实底，不用玻璃）：

| 部件 | 做法 | 主要参数 |
| --- | --- | --- |
| 侧栏 | `GlassLayer`，整块 | `swell={false} pull={false}`，底色浓度取设置 |
| 顶栏 | 不是整条玻璃，而是其中的各个控件；内容自其下经过时以遮罩渐隐 | — |
| 分段选择 | UI SDK 的 `SegmentedControl` 加 `GlassLens`。在顶栏时整条另加 `GlassLayer`，选中块为浅底，不以玻璃叠玻璃 | 切换时透镜滑动 |
| 圆形、胶囊按钮 | 自己的 `<button>` 加 `GlassLayer` | `pull={false}` |
| 主要按钮 | 同上，`material="tinted"`，颜色取 `--accent-text` | `inner: 0, reflection: 0, shadow: 0.5` |
| 开关 | `controls/Switch` | 颜色传入换算后的 rgb，不能传 CSS 变量；`label=""`，外层另加 `<label>` 供读屏 |
| 下拉 | UI SDK 的 `Select` 加 `GlassPopupAnchor`、`GlassPopupSurface`，两者共用 `useGlassPopup()` 的结果。框平时为平面的浅底，只在打开与收起的途中成为玻璃：设置页上有十余个，常驻会拖慢滚动，边缘的明暗也显得灰 | `useGlassPopup({ matchWidth: true })` |
| 菜单、日期选择 | 由玻璃按钮打开的，按钮的玻璃长成浮层（`opening: "grow"`）；由没有底色的按钮打开的，为就地淡入的板 | — |
| 弹出说明、对话框 | UI SDK 的 `Popover`、`Dialog`、`AlertDialog` 加一层板：`GlassLayer`，参数同组件的 `GlassCard` | 浓度 0.72 至 0.92，随“底色浓度” |
| 标签 | 与原版相同，为平面的浅底。实测玻璃画在 20 像素高的标签上只剩一圈灰边 | — |
| 面板 | 底为 `--ground` 实色，其上的按钮与分段用玻璃 | — |

不用 `GlassButton`、`GlassMenu`、`GlassPopover`、`GlassDialog`、`GlassTabs` 与 `GlassSelect` 成品：它们不能传 `optics` 与 `disabled`，或尺寸固定。

外观参数集中在 `src/glass/look.ts`：

```ts
// 浅色：近于白的薄层，边缘有折射而不发灰
light = { bendMode: "bezel", bendDepth: 0.3, refraction: 2.4, dispersion: 0.3, rimShine: 0.9, zoom: 1.08, clearBlur: 0.1, mirror: 0, inner: 0.12, reflection: 0.2, shadow: 0.5 }
// 深色：边缘少受光，否则像描了白边
dark  = { bendMode: "bezel", bendDepth: 0.55, refraction: 2.4, dispersion: 0.35, rimShine: 0.3, rim: 0.55, zoom: 1.08, clearBlur: 0.1, dark: { tint: 0.62 } }
// 两者的 tintColor 都取 --surface 的 rgb，tint 取设置中的“底色浓度” ÷ 100
```

以上为起点，实际的取值与逐项的理由见该文件。启动时调用 `setGlassTempo("quick")`，并减弱按下时透入的光（`GLOW`）：原来的强度在深色下刺眼。`GlassLayer` 必须是宿主的第一个子元素，宿主加 `data-glass-host`。

### 1.5 玻璃的退路

三档，由 `src/glass/level.ts` 统一判断，各部件只读结果：

| 档 | 条件 | 表现 |
| --- | --- | --- |
| `full` | 默认 | 折射其下的全部内容 |
| `calm` | 测得绘制偏慢 | 以 `except` 略去窗口底色（`[data-ambient]`）以外的全部，只映照底色，取图几乎不费时。`backdrop` 只能指定宿主的上级，因此不用。取页面图像是最大的开销 |
| `off` | 设置中关闭；系统要求降低透明度或使用高对比度；没有 WebGL2；`calm` 仍然过慢 | 全部为下列 CSS。`GlassLayer`、`GlassLens` 传 `disabled`；`Switch` 等没有此参数的，换成 `src/ui/` 中的普通实现 |

- **测量**：启动三秒后，页面可见且玻璃正在运动（滚动、切换分段）时记录相邻帧的间隔，每满 40 帧取中位数；连续两次超过 22 毫秒，且超过静止时间隔的 1.4 倍，即降一档。只在本次运行中有效。降到 `off` 时以 `glass_block("slow")` 告知 Rust，另一窗口随之关闭，主题页写明原因。
- WebKitGTK 的显卡名称是固定的，不能凭名称判断软件渲染，只能测。
- `off` 的样式与原版不支持液态玻璃时相同：

```css
.glass-off { background: var(--surface); border: 1px solid var(--hairline); box-shadow: 0 2px 6px rgb(0 0 0 / .08); }
```

  不用 `backdrop-filter` 作退路：最需要退路的机器上它同样慢。
- 组件自身在 WebGL 上下文丢失时会回到其 CSS 外观，因此 `.glass-off` 的样式始终写在宿主上，玻璃画出后由组件盖过。

---

## 2. 分层与目录

### 2.1 目录

括号中为负责的部分（第 6 节）。每个目录只由一个部分改动。

```
desktop/
  package.json vite.config.ts tsconfig.json index.html          (contract)
  locales/en.json recorded.json  由原版的 English*.swift 生成；后者为会存盘的文字     (contract)
  locales/<部分>.en.json         桌面版另有的文字，各部分一份，优先于上述文件；desktop.en.json 属 contract
  fixtures/                      演示与测试数据，两端共用         (contract；各部分可在自己的子目录中增加)
  scripts/                       生成词典、图标与 fixtures，核对复制的文件   (contract；phone.mjs 属 phone)
  src-tauri/
    Cargo.toml build.rs commands.txt tauri*.conf.json capabilities/ permissions/   (contract)
    src/lib.rs main.rs contract.rs                              (contract)
    src/context.rs               各部分的实例与状态通道           (contract)
    src/i18n.rs                  词典与 t!、tc!、recorded!        (contract)
    src/files.rs                 数据文件夹的位置、原子替换       (contract)
    src/demo.rs                  读取 fixtures/demo/，--demo 与测试由此取得内容   (contract)
    src/settings/                读写、合并、限制、界面记忆       (contract)
    src/sys/mod.rs sys/demo.rs   接口与演示实现                   (contract)
    src/sys/linux/                                              (linux)
    src/sys/windows/                                            (windows)
    src/sources/                 claude codex antigravity names desktop_cache transcript scanner   (sources)
    src/watch/                   attribution watchdog pauses control monitor log   (watch)
    src/alerts/                  tracker notes tokens            (watch)
    src/usage/                   store model buckets axis format rates catalog pricing cc_switch   (usage)
    src/form/ themes/ icons/     设置清单、主题、工具图标         (phone；内置主题、颜色换算与 theme_state 已由 contract 完成)
    src/phone/                   access api server certificate passkeys push mdns data pages record vault   (phone)
    src/backup/                                                 (shell)
    src/updates/                 自动更新：核对、下载、安装与守护，见 8.9   (shell)
    src/shell/                   生命周期、窗口、面板定位、托盘内容、演示与截图、命令行   (shell)
    src/commands/                每个部分一个文件                 (见 3.1 的“负责”)
  src/
    main.tsx api/ i18n/ lib/     入口、命令、演示数据、词典、写法  (contract)
    glass/kit/                   原样复制的玻璃源文件             (contract)
    glass/ ui/ styles/ app/      玻璃、部件、样式、状态与设置清单的绘制   (ui-base)
    panel/                       面板                            (ui-base)
    main/ usage/                 主窗口、用量、定价、设置中的专用部件     (ui-main)
```

### 2.2 原版文件的去向

| 原版 | 桌面版 |
| --- | --- |
| `Live/{ClaudeSource,ClaudeRecords,CodexSource,AntigravitySource,DesktopCache,SessionNames,SQLite*,Files,Scanner}.swift` | `sources/` |
| `Live/{ProcessUsage,OpenFiles,Intervention}.swift` 的系统部分 | `sys/linux`、`sys/windows` |
| `Live/{ProcessUsage}.swift` 的归属、`Watchdog`、`PauseList`、`Performance.swift` 的 `PerformanceModel` | `watch/` |
| `Live/Alerts.swift`、`Notifier.swift` | `alerts/`（文字与规则），`sys/*/`（发送） |
| `Live/AppSettings.swift`、`SettingsStore.swift`、`Usage/UsageSettings.swift` | `settings/` |
| `Live/ThemeModel.swift`、`ToolIcons.swift`、`Web/PhoneForm.swift` | `themes/`、`icons/`、`form/` |
| `Web/{WebServer,DER,Passkeys,PhoneAccess,PhoneData,WebPush}.swift` | `phone/` |
| `Usage/{UsageStore,UsageCore,UsageFormat}.swift`、`Usage/Window/UsageModel.swift`、`Usage/Settings/{ExchangeRates,WebFetch,ModelCatalog,CatalogSync,PricingRules,CCSwitchSettings,UsageBackgroundTasks}.swift` | `usage/` |
| `Live/Backup.swift`、`BackupModel.swift` | `backup/` |
| `App.swift`、`MenuBar.swift`、`Windows.swift`、`CommandTools.swift` | `shell/` |
| `Views.swift`、`Parts.swift`、`Theme.swift`、`Performance.swift` 的视图 | `src/panel/`、`src/ui/`、`src/styles/` |
| `Usage/Window/*`、`Usage/Settings/*View.swift`、`SettingsView.swift`、`ThemeSettings.swift`、`Web/PhoneSettings.swift` | `src/usage/`、`src/main/` |

原版的规则（阈值、次序、措辞）一律照搬，除非本文另有说明；原版注释中写明的原因也一并保留。

### 2.3 Rust 端的结构

- **`context.rs`**：`App` 持有各部分的实例并把它们连接起来，由 Tauri 以 `State<'_, App>` 传给命令；复制它只增加引用计数。它不含窗口，因此测试以 `App::demo(sys::demo::system())` 建立，不需要 Tauri。
- **状态通道**：每一份状态由 `context::State<T>` 持有，以 `watch::Receiver<Arc<T>>` 订阅，`T` 即 `events.ts` 中的类型。拥有者以 `set` 或 `change` 更新，内容与上次相同时不发出，`revision` 由它维护；`shell/forward.rs` 统一转发到窗口，其他部分（手机、托盘）直接订阅同一通道。
- **演示的系统**：`sys/demo.rs` 的 `Machine` 是一台虚构的电脑，其中的进程由测试自行增减，暂停、结束等只改变这份清单；各部分的单元测试都以它代替真实系统。
- **线程**：

| 工作 | 所在 |
| --- | --- |
| 窗口、托盘 | 主线程。任何命令与回调都不得在此阻塞 |
| 会话扫描 | 单独一条线程，每 `panel.refreshSeconds` 秒一次 |
| 采样与看护 | 单独一条线程，间隔见原版 `PerformanceModel.step` |
| 用量扫描、维护、导入、重建、备份 | 单独一条低优先级线程，依次进行 |
| 用量查询 | `spawn_blocking` |
| 手机服务 | Tauri 的 tokio 运行时 |

- 命令一律 `async`；阻塞的工作放入 `spawn_blocking`（非 `async` 的命令会占用主线程）。
- **启动次序不可变**：单实例 → 取得数据文件夹的使用权（文件锁 `lock`）→ 换入待恢复的备份 → 读设置 → 打开用量数据库 → 恢复上次留下的暂停清单 → 托盘 → 扫描与采样 → 手机服务。
- **退出次序**：停止看护 → 恢复全部已暂停的进程 → 停止手机服务 → 退出。`ShellEvent::Ending`（关机、注销、SIGTERM）同样如此，且须在返回系统之前完成：发出者随即以 `Ending::wait` 等待，时限短于系统给出的时间。所有窗口都关闭不等于退出（在 `ExitRequested` 中阻止）。

各部分对 Rust 内部公开的接口，主要的几处：

```rust
// settings（已完成）：唯一可以改动设置的入口；保存前限制取值，写入为原子替换
impl Store {
    fn get(&self) -> Arc<SettingsState>;   fn watch(&self) -> watch::Receiver<Arc<SettingsState>>;
    fn update(&self, change: impl FnOnce(&mut AppSettings, &mut UsageSettings)) -> Reply<()>;
    fn export(&self) -> String;            fn import(&self, data: &[u8], home: &Path) -> Option<Reply<Vec<String>>>;   fn reset(&self) -> Reply<()>;
}
fn merge(given: &Value) -> Option<AppSettings>;   fn clamp(settings: &mut AppSettings);   fn preset(watch: &Watch) -> Option<Preset>;
fn matches(name: &str, patterns: &[String]) -> bool;   fn in_quiet_hours(alerts: &Alerts, at: Millis) -> bool;   // 名称一律传 raw_name

// sources：Sessions 建立扫描线程，每次扫描后调用 each（先提醒、后采样，由 App 接好）
impl Sessions { fn start(system: &System, settings: Arc<Store>, each: impl FnMut(Arc<Snapshot>) + Send + 'static) -> Arc<Self>;
                fn state(&self) -> …SessionsState;   fn snapshot(&self) -> …Snapshot;   fn link(&self, id) -> Option<String>;   fn cloud_link(&self, id) -> Option<String>; }
fn summary(sessions: &[Session]) -> SessionsSummary;   fn model_name(raw: Option<&str>) -> String;   fn color(model_name: &str) -> u32;   // 三者已完成

// watch
impl Monitor {
    fn start(system: &System, settings: Arc<Store>, alerts: Arc<Alerts>, paths: &Paths) -> Arc<Self>;
    fn receive(&self, snapshot: Arc<Snapshot>);   fn state(&self) -> …PerformanceState;   fn sample(&self) -> …Sample;   // Sample 列出全部进程，供手机与托盘
    fn set_visible(&self, visible: bool);         fn watch_remotely(&self);          // 手机取数后 12 秒内视同可见
    fn control(&self, action: ProcessAction, target: ProcessTarget) -> Reply<ControlResult>;   fn act(…);        // 前者来自页面，后者来自通知
    fn shutdown(&self);                           // 恢复全部，返回后才可退出
}
// alerts：点按通知的含义由 shell 执行，发往手机经由 Relay（phone::Phone 实现），因此各部分不互相引用
trait Relay { fn reaches(&self) -> bool;   fn send(&self, message: PushMessage); }
enum Meaning { Link(String), Performance, Control { action, keys, session, process } }
impl Alerts { fn receive(&self, &Snapshot);   fn notice(&self, &Notice);   fn intervention(&self, &Record);   fn remind(…);   fn slipped(…);
              fn plain(&self, id: &str, title: String, body: String, always: bool);   fn activated(&self, token: &str) -> Option<Meaning>;   fn test(&self); }

// usage：另有定价、目录、导入等，见 usage/store.rs
impl Usage {
    fn status(&self) -> …UsageStatus;   fn catalog(&self) -> …CatalogState;   fn today(&self) -> Option<Today>;   fn set_viewer(&self, window: &str, visible: bool);
    async fn report(&self, query: UsageQuery) -> Reply<UsageReport>;   async fn requests(&self, query: UsageQuery, page: u32, size: u32) -> Reply<RequestPage>;
    async fn exclusive<T>(&self, work: impl FnOnce() -> T + Send) -> T;   // 备份在扫描之外的时间进行
}
mod format { tokens full compact short rate speed seconds first_token metric percent memory elapsed ago day moment … }   // 已完成

// form、themes、icons
fn form(app: &App, audience: Audience, section: Option<&str>) -> Form;   // Audience::{Desktop, Phone}
fn change(app: &App, audience: Audience, path: &str, value: FormValue) -> Reply<()>;
fn theme_state(appearance: &Appearance, fonts: &Fonts, block: Option<GlassBlock>) -> ThemeState;   // 已完成
impl Themes { fn state(&self);   fn block(&self, Option<GlassBlock>);   fn css(&self) -> String;   fn mark(&self) -> String; }        // css、mark 供手机
impl Icons { fn state(&self);   fn look(&self, app: &str) -> IconLook;   fn has_application(&self, app: &str) -> bool;   fn mark(&self) -> String;   fn file(&self, app: &str) -> Option<(&'static str, Vec<u8>)>; }

// phone、backup
impl Phone { fn open(paths: &Paths);   fn run(self: &Arc<Self>, app: WeakApp);   fn stop(&self);   fn state(&self);   … }   // 各部分建立之后才 run
impl Backups { fn start(system, paths, settings, usage, alerts);   fn state(&self);   async fn prepare_restore(&self, id: &str);   … }   fn finish_restore(paths: &Paths);
```

### 2.4 React 端的结构

- **`src/api/`**：`call(名称, 参数)` 与 `listen(名称, 回调)`，全部带类型；没有参数的命令只写名称。在浏览器中打开时改用 `demo.ts`，读取 `fixtures/`，因此界面不依赖 Rust 即可开发与截图：`npm run dev`，地址写作 `?window=panel` 或 `?window=main&page=usage&lang=en&mode=dark&theme=paper&set=panel.fonts.body:20`，全部参数见该文件开头。正式构建不含演示数据，需要时以 `VITE_DEMO=1` 构建。
- **`src/app/store.ts`**：每个事件一份状态。先监听、再取初值，保留 `revision` 较大者；以 `useSyncExternalStore` 提供 `useSettings()`、`useSessions()`、`useUsageStatus()` 等。`main.tsx` 等 `start()` 载入本窗口的全部状态之后才绘制，因此各 `use…` 总有内容，不必处理尚未载入的情形。不引入状态管理库。
- **`app_ready`**：由 `main.tsx` 在首次提交后调用，各窗口不必再调用。窗口此时还没有显示，`requestAnimationFrame` 不会执行，不能以它判断首次绘制。
- **`useNow()`**：页面可见时每秒更新一次，供时长使用；隐藏时停止。
- **用量**：`useReport(query)` 以 `query` 与 `UsageStatus.revision` 为键取数，新结果到达之前保留旧内容；较早的结果一律丢弃。
- **图表**：自己以 SVG 绘制，不引入图表库（只有堆叠柱、曲线面积与单线三种，规则须与原版一致）。
- 不用路由库：页由 `state/navigation` 决定。不写 ESLint 配置：`typescript-eslint` 尚不支持 TypeScript 7，以严格的类型检查代替。

### 2.5 设置清单：桌面与手机共用一份

原版的 `Web/PhoneForm.swift` 把约九十项设置写成清单（路径、范围、步长、单位、依赖、核对规则）。桌面版只在 Rust 中写这一份，桌面的设置页与手机的设置页都由它绘制。

- 结构为 `Form`，手机的 `GET /api/settings` 返回的就是它（`Audience::Phone`，不含 `folder`、`slot`、`pinned`；由 `fixtures/phone/settings.json` 核对）。手机页面忽略不认识的字段，不认识的种类只显示其值、不可更改，因此以后可以增加。
- 工具图标一项另有 `look`（`picture`、`mono`、`color`），手机据此决定预览的画法。
- 桌面的清单另有：文件夹、手机访问的设置、通用页，以及 `slot`——在清单中占一个位置，由 React 放入专用部件。这样每页的次序与分组也由清单决定。
- 桌面的节与主窗口的页对应：`theme→appearance`、`menuBar`、`panel`、`sessions`、`alerts`、`performance→watch`、`usageSettings→usage`、`phone`、`backup→backups`、`general`。

| slot | 内容 | 所在 |
| --- | --- | --- |
| `themeActions` | 复制、删除，紧随主题之后 | appearance |
| `themeEditor` | 自定义主题的名称、圆角与各色；选用内置主题时没有内容 | appearance |
| `notifyStatus` | 系统未允许通知的提示、试发 | alerts、watch |
| `usageActions` | 同步、重建、从 CC Switch 导入 | usage |
| `rateStatus` | 汇率的时间、来源署名、立即更新 | usage |
| `phoneStatus`、`phoneDevices` | 地址、防火墙；设备与添加手机 | phone |
| `backupActions`、`backupItems` | 立即备份；已有的备份与恢复 | backups |
| `loginItem`、`settingsFile`、`dataFolder`、`about` | 通用页各项 | general |
| `updates` | 检查更新、立即更新与更新内容，紧随“自动更新”之后 | general |

- 本机做不到的（`Abilities`）不列出：不能自动干预时，处理方式只有“不处理”与“仅提醒”；设置中已有的值原样保留，只显示实际生效的。`form` 与 `change` 会询问系统、写入磁盘，只在后台线程调用。
- 浏览器演示所用的 `fixtures/demo/form.json` 由 Rust 的清单写出，`form/tests.rs` 核对；清单改变后以 `UPDATE_FIXTURES=1 cargo test --lib current` 重新写出。
- 写回 `settings_change(path, value)`：在清单中找到该项，核对是否可改、类型与范围，再写入。JSON 的真假与数字不互相代替。清单之外的路径一律拒绝。
- 名称列表与目录在停止输入一秒、移开焦点或离开页面时才提交（原版 `SettledText`）。
- 手机页面用到的样式变量由同一个 `theme_state` 得出（7.1）；格式化、模型名称、分段图的数据同样只有 Rust 一份。`phone/` 的文件原样随附，不另写一份。

### 2.6 文字

- 键为中文原文，插入处写作 `{0}`、`{1}`；译文可调换次序，单复数写作 `{0|agent|agents}`（`{0}` 恰为 1 时取前者）；没有译文的显示原文。规则与原版 `Live/Language.swift` 相同，Rust 的 `t!("{0} 个 workflow", n)` 与 TypeScript 的 `t("{0} 个 workflow", n)` 用同一组测试（`fixtures/phrases.json`）。
- 同一个词在不同场合译法不同时另写明场合：`tc!("关闭", "状态")`、`tc("关闭", "状态")`，词典中的键为 `关闭#状态`，与原版的 `L("关闭", "状态")` 相同。
- `locales/en.json` 由 `scripts/locales.py` 从原版的 `English*.swift` 生成并入库，CI 重新生成后比对；其中的“this Mac”一律改为“this computer”。桌面版另有的文字写入各部分自己的 `<部分>.en.json`。
- `scripts/locales.py --check` 列出 `.ts`、`.tsx`、`.rs` 中未经 `t` 的中文、缺少的译文与没有用到的译文；行尾写有“不译”的与文件末尾的测试略过。
- 会存盘或参与匹配的文字（干预原因、“已关闭的会话”“未命名会话”）一律存填好后的中文原文，以 `recorded!` 写成；显示时由 `i18n::recorded` 据其中的数字与工具名称找回译文，因此也能读原版写下的记录。桌面版新增的这类文字写入 `watch.en.json`，键以“记录:”开头。`Session` 的 `name` 供显示，`raw_name` 为原文：匹配隐藏、静音与不干预的名单，以及写入记录，都用后者。
- 发给页面的错误与说明在 Rust 端已译好。切换语言后，各状态重新发出。应答手机时语言随请求而定（`Accept-Language`，设置中指定了语言的除外）：以 `i18n::answer_in` 执行，其中凡会改动应用自身的放在 `i18n::as_application` 中，由此发出的通知仍用应用的语言。
- 用量核心的错误信息另有英文，`i18n::set_application` 会一并告知。

### 2.7 命令行

`shell/cli.rs`。只处理一件事便退出的在建立窗口之前执行；除 `--json` 外不需要图形环境，远程登录时同样可用。

| 参数 | 作用 |
| --- | --- |
| `--background` | 开机启动：不打开窗口。刚换入备份的除外，此时打开主窗口 |
| `--quit` | 请正在运行的应用退出，等到确已退出 |
| `--add-phone <文件夹> [分钟]` | 开启手机访问，存入证书、两个二维码与一页说明（HTML，不引用其他文件） |
| `--import-cc-switch`、`--json` | 与原版相同；前者须先退出应用 |
| `--demo`、`--shot`、`--scenes`、`--language` | 演示与截图，见 5.3 |
| `--minimized` | 与 `--background` 一并由自动更新给出：没有托盘时，恢复先前已最小化的主窗口（8.9） |
| `--guard <清单>`、`--firewall <端口> <端口>`、`--after-update <数据文件夹> <程序> <秒>` | 由应用自己启动，不供用户使用 |

`--quit` 与 `--add-phone` 须由正在运行的应用完成。请求与应答是数据文件夹中的小文件（`request.json`、`answer-<编号>.json`，仅本用户可读，取走即删），应用每一秒半看一次有无请求。没有采用单实例插件转交参数：它不能回传结果，且需要图形环境与 D-Bus。应用是否在运行，以能否取得 `lock` 判断。

- 参数中有 `sessionshelper:` 链接时只看链接，其余一概略去：Windows 把链接原样写进命令行，其中的引号可以夹带 `--add-phone` 等命令，而任何程序都能打开这样的链接。
- `--add-phone` 存入的说明与二维码含有登记所用的口令：Unix 上新建的文件夹为 0700，文件为 0600。

---

## 3. 命令与事件

### 3.1 命令

写法：`#[tauri::command] pub async fn usage_report(app: State<'_, App>, query: UsageQuery) -> Reply<UsageReport>`，其中 `type Reply<T> = Result<T, ErrorInfo>`；页面一侧为 `await call("usage_report", { query })`，没有参数的写作 `await call("usage_status")`，失败时抛出 `ErrorInfo { code, message }`，`message` 可直接显示。

- 类型对应：`string`↔`String`，`boolean`↔`bool`，`number`↔ 整数或 `f64`（以 `contract.rs` 为准），`X | null`↔`Option<X>`，`X[]`↔`Vec<X>`，`null`↔`()`。参数名在页面中为 camelCase，在 Rust 中为 snake_case。
- 时刻为自 1970 年起的毫秒数。金额为美元；**只有** `UsageBar.values` 与 `Tick.value` 在指标为费用时已换算为显示币种。
- `ProcessKey.started` 是字符串：Windows 的 FILETIME 超出 JavaScript 能准确表示的整数。
- “窗口”一栏：主＝主窗口，面＝面板，两＝两者。权限见 `permissions/windows.toml`，窗口调用未列明的命令会被拒绝。
- “负责”一栏为实现该命令的部分，代码在 `src-tauri/src/commands/<组>.rs`：`app`、`backup`、`general` 属 shell，`settings`、`theme`、`phone` 属 phone，`sessions` 属 sources，`performance` 属 watch，`usage`、`pricing` 属 usage。
- 更改了状态的命令不返回新状态，由对应的事件送达；例外已在返回值中写明。

**应用与窗口**

| 命令 | TypeScript：参数 → 返回 | Rust：参数 → 返回 | 窗口 | 负责 | 说明 |
| --- | --- | --- | --- | --- | --- |
| `app_info` | `AppInfo` | `AppInfo` | 两 | shell | 版本、平台、设备名称与本机能力 |
| `app_ready` | `null` | `()` | 两 | shell | 首次绘制完成。Rust 收到后才显示窗口，避免白屏；截图也以此为准 |
| `app_quit` | `null` | `()` | 两 | shell | 恢复已暂停的进程后退出 |
| `link_open` | `target: LinkTarget → null` | `target: LinkTarget → ()` | 主 | shell | 打开固定的外部地址；页面不能打开其他地址 |
| `main_open` | `page: MainPage \| null; session: string \| null → null` | `page: Option<MainPage>, session: Option<String> → ()` | 两 | shell | 打开主窗口。`page` 为 null 时打开上次所在的设置页。另见 3.3 的“换页” |
| `navigation_get` | `Navigation` | `Navigation` | 主 | shell | 当前页 |
| `panel_get` | `PanelState` | `PanelState` | 面 | shell | 面板是否可见、应显示的页、高度上限 |
| `panel_resize` | `height: number → null` | `height: u32 → ()` | 面 | shell | 内容的高度（CSS 像素）；宽度由 Rust 按设置决定 |
| `panel_hide` | `null` | `()` | 面 | shell | 收起面板 |
| `ui_get` | `UiState` | `UiState` | 两 | shell | 界面记住的选择 |
| `ui_set` | `patch: UiPatch → null` | `patch: UiPatch → ()` | 两 | shell | 只写要改的项。自定义时间范围不保存 |

**设置**

| 命令 | TypeScript：参数 → 返回 | Rust：参数 → 返回 | 窗口 | 负责 | 说明 |
| --- | --- | --- | --- | --- | --- |
| `settings_get` | `SettingsState` | `SettingsState` | 两 | phone | 全部设置与界面语言 |
| `settings_form` | `section: string → Form` | `section: String → Form` | 主 | phone | 一节的清单（2.5）。`state/settings` 发出后重新取 |
| `settings_change` | `path: string; value: FormValue → null` | `path: String, value: FormValue → ()` | 主 | phone | 按清单核对后写入一项 |
| `settings_choose` | `path: string → Outcome` | `path: String → Outcome` | 主 | phone | 在系统对话框中选取并写入：`tools.claudeFolder`、`backups.folder` 选文件夹，`appearance.icons.*` 选图片（后者尚未实现） |
| `settings_export` | `Outcome` | `Outcome` | 主 | phone | 导出到所选文件 |
| `settings_import` | `ImportResult` | `ImportResult` | 主 | phone | 从所选文件导入；不是设置文件时为 `invalid` |
| `settings_reset` | `null` | `()` | 主 | phone | 恢复默认，保留天数除外 |

**主题与图标**

| 命令 | TypeScript：参数 → 返回 | Rust：参数 → 返回 | 窗口 | 负责 | 说明 |
| --- | --- | --- | --- | --- | --- |
| `theme_get` | `ThemeState` | `ThemeState` | 两 | phone | 当前外观的全部样式变量 |
| `theme_edit` | `id: string → ThemeEditor` | `id: String → ThemeEditor` | 主 | phone | 自定义主题的各色与对比度提示；内置主题为 `disabled` |
| `theme_duplicate` | `ThemeEditor` | `ThemeEditor` | 主 | phone | 复制当前主题（含强调色）并选用 |
| `theme_change` | `id: string; change: ThemeChange → ThemeEditor` | `id: String, change: ThemeChange → ThemeEditor` | 主 | phone | 改名称、圆角或一种颜色 |
| `theme_delete` | `id: string → null` | `id: String → ()` | 主 | phone | 删除自定义主题，改用默认主题 |
| `glass_block` | `reason: GlassBlock \| null → null` | `reason: Option<GlassBlock> → ()` | 两 | phone | 告知玻璃绘制过慢或没有 WebGL2；null 为解除 |
| `icons_get` | `ToolIcon[]` | `Vec<ToolIcon>` | 两 | phone | 各工具的图标，已按设置选定 |

**会话与性能**

| 命令 | TypeScript：参数 → 返回 | Rust：参数 → 返回 | 窗口 | 负责 | 说明 |
| --- | --- | --- | --- | --- | --- |
| `sessions_get` | `SessionsState` | `SessionsState` | 两 | sources | 会话与概览 |
| `session_open` | `id: string → null` | `id: String → ()` | 两 | sources | 在对应应用中打开；没有链接时为 `disabled` |
| `cloud_open` | `id: string → null` | `id: String → ()` | 面 | sources | 在浏览器中打开云端会话 |
| `performance_get` | `PerformanceState` | `PerformanceState` | 面 | watch | 占用、已暂停的进程与干预记录 |
| `performance_watch` | `visible: boolean → null` | `visible: bool → ()` | 面 | watch | 性能页是否可见，决定采样间隔 |
| `process_control` | `action: ProcessAction; target: ProcessTarget → ControlResult` | `action: ProcessAction, target: ProcessTarget → ControlResult` | 面 | watch | 暂停、继续、结束。只接受最近一次采样中属于命令的进程，或暂停清单中的项 |

**用量**

| 命令 | TypeScript：参数 → 返回 | Rust：参数 → 返回 | 窗口 | 负责 | 说明 |
| --- | --- | --- | --- | --- | --- |
| `usage_status` | `UsageStatus` | `UsageStatus` | 两 | usage | 扫描、币种、今日用量与正在进行的操作 |
| `usage_watch` | `visible: boolean → null` | `visible: bool → ()` | 两 | usage | 用量页是否可见，决定扫描间隔 |
| `usage_report` | `query: UsageQuery → UsageReport` | `query: UsageQuery → UsageReport` | 两 | usage | 所选范围的合计、分段图与各表 |
| `usage_requests` | `query: UsageQuery; page: number; pageSize: number → RequestPage` | `query: UsageQuery, page: u32, page_size: u32 → RequestPage` | 主 | usage | 请求明细的一页，`page` 从 0 起 |
| `usage_sync` | `SyncReport` | `SyncReport` | 主 | usage | 立即扫描；正在扫描时为 `busy` |
| `usage_rebuild_codex` | `SyncReport` | `SyncReport` | 主 | usage | 备份后重建 Codex 用量 |
| `usage_import_cc_switch` | `CcSwitchResult` | `CcSwitchResult` | 主 | usage | 导入本机 CC Switch 的数据，路径固定 |
| `usage_adopt_cc_switch` | `null` | `()` | 主 | usage | 沿用上一命令所列的显示设置 |
| `usage_refresh_rates` | `null` | `()` | 主 | usage | 立即更新汇率 |

**定价**

| 命令 | TypeScript：参数 → 返回 | Rust：参数 → 返回 | 窗口 | 负责 | 说明 |
| --- | --- | --- | --- | --- | --- |
| `pricing_list` | `PricingTable` | `PricingTable` | 主 | usage | 价格表、有用量而没有价格的模型，与 `model-pricing.json` 的位置 |
| `pricing_save` | `row: PricingRow → null` | `row: PricingRow → ()` | 主 | usage | 新增或覆盖一行；单价须为普通的非负小数 |
| `pricing_delete` | `id: string → null` | `id: String → ()` | 主 | usage | 删除一行 |
| `pricing_reload` | `null` | `()` | 主 | usage | 重新读入 `model-pricing.json` |
| `pricing_reveal` | `null` | `()` | 主 | usage | 在文件管理器中显示该文件 |
| `catalog_get` | `CatalogState` | `CatalogState` | 主 | usage | 目录的来源、同步范围与状态 |
| `catalog_load` | `force: boolean → null` | `force: bool → ()` | 主 | usage | 载入目录；`force` 为假时一小时内不重复。失败时抛出，状态中的 `problem` 只用于自动同步 |
| `catalog_search` | `query: CatalogQuery → CatalogPage` | `query: CatalogQuery → CatalogPage` | 主 | usage | 筛选目录。没有条件时列 50 条（选择时 80），有条件时至多 200 条（选择时 300）。选择时以 `draft` 传入尚未保存的勾选 |
| `catalog_pick` | `draft: CatalogConfig; pick: CatalogPick → CatalogConfig` | `draft: CatalogConfig, pick: CatalogPick → CatalogConfig` | 主 | usage | 在选择对话框中勾选一个、全选或清空筛选结果，返回新的勾选，不保存。规则与原版 `CatalogSelection` 相同，因此页面不必自己计算 |
| `catalog_import` | `keys: string[] → number` | `keys: Vec<String> → u32` | 主 | usage | 写入所选模型的价格，返回条数 |
| `catalog_configure` | `config: CatalogConfig → CatalogState` | `config: CatalogConfig → CatalogState` | 主 | usage | 保存来源、自动同步与所选的模型 |
| `catalog_sync` | `CatalogSyncResult` | `CatalogSyncResult` | 主 | usage | 按所选范围立即同步，返回检查与更新的模型数 |

**手机访问**

| 命令 | TypeScript：参数 → 返回 | Rust：参数 → 返回 | 窗口 | 负责 | 说明 |
| --- | --- | --- | --- | --- | --- |
| `phone_get` | `PhoneState` | `PhoneState` | 主 | phone | 服务状态、设备、二维码与防火墙 |
| `phone_pair` | `null` | `()` | 主 | phone | 开始添加手机，口令十分钟内有效 |
| `phone_pair_end` | `null` | `()` | 主 | phone | 结束添加，一并停止证书下载 |
| `phone_offer` | `on: boolean → null` | `on: bool → ()` | 主 | phone | 开始或停止以网页提供证书 |
| `phone_save_certificate` | `Outcome` | `Outcome` | 主 | phone | 把根证书存为文件 |
| `phone_rename` | `id: string; name: string → null` | `id: String, name: String → ()` | 主 | phone | 名称至多 60 个字符 |
| `phone_remove` | `id: string → null` | `id: String → ()` | 主 | phone | 移除手机，其登录立即失效 |
| `phone_sign_out` | `null` | `()` | 主 | phone | 退出全部登录与推送 |
| `phone_firewall` | `null` | `()` | 主 | phone | Windows：请求管理员权限后，只为本程序放行专用网络 |

**备份、通知与通用**

| 命令 | TypeScript：参数 → 返回 | Rust：参数 → 返回 | 窗口 | 负责 | 说明 |
| --- | --- | --- | --- | --- | --- |
| `backup_get` | `BackupState` | `BackupState` | 主 | shell | 备份的状态与已有的备份 |
| `backup_refresh` | `null` | `()` | 主 | shell | 重新列出 |
| `backup_create` | `null` | `()` | 主 | shell | 立即备份；结果见 `state/backup` |
| `backup_restore` | `id: string → null` | `id: String → ()` | 主 | shell | 准备恢复并重新启动应用 |
| `backup_reveal` | `null` | `()` | 主 | shell | 打开备份文件夹 |
| `notify_get` | `NotifyState` | `NotifyState` | 主 | shell | 通知是否获准、可选的提示音 |
| `notify_settings` | `null` | `()` | 主 | shell | 打开系统的通知设置 |
| `notify_test` | `null` | `()` | 主 | shell | 试发一条通知 |
| `sound_play` | `name: string → null` | `name: String → ()` | 主 | shell | 试听提示音 |
| `login_item_get` | `LoginItemState` | `LoginItemState` | 主 | shell | 是否登录时打开 |
| `login_item_set` | `enabled: boolean → LoginItemState` | `enabled: bool → LoginItemState` | 主 | shell | 更改并返回实际结果 |
| `data_folder_open` | `null` | `()` | 主 | shell | 打开数据文件夹 |
| `updates_get` | `UpdateState` | `UpdateState` | 主 | shell | 检查的结果、进展与更新内容 |
| `updates_check` | `null` | `()` | 主 | shell | 立即检查，结果见 `state/updates`；正在检查或安装时为 `busy` |
| `updates_install` | `force: boolean → number` | `force: bool → u32` | 主 | shell | 立即更新，不等候窗口关闭；已经装好、尚待重新启动的（`ready`）只重新启动。开始时返回 0；有已暂停的进程而 `force` 为假的不进行，返回其数量，由页面确认 |

### 3.2 事件

内容都是完整的当前状态，不是增量。`shell` 以 `emit_to(窗口, 名称, 内容)` 发出。

| 事件 | 内容 | 发往 | 何时 |
| --- | --- | --- | --- |
| `state/app` | `AppInfo` | 两 | 托盘出现或消失、能力改变（`ShellEvent::Changed`） |
| `state/navigation` | `Navigation` | 主 | 由面板、托盘或通知要求换页 |
| `state/panel` | `PanelState` | 面 | 显示、隐藏，或所在屏幕改变 |
| `state/settings` | `SettingsState` | 两 | 任何设置改变，含手机所作的 |
| `state/theme` | `ThemeState` | 两 | 主题、强调色、字号、玻璃或系统的透明度改变 |
| `state/icons` | `ToolIcon[]` | 两 | 图标改变 |
| `state/sessions` | `SessionsState` | 两 | 内容有变；窗口隐藏时不发，重新显示时先补发 |
| `state/performance` | `PerformanceState` | 面 | 每次采样；仅在性能页可见时 |
| `state/usage` | `UsageStatus` | 两 | 扫描开始与结束、币种、汇率、今日用量改变 |
| `state/catalog` | `CatalogState` | 主 | 目录载入、同步 |
| `state/phone` | `PhoneState` | 主 | 服务、设备、二维码、防火墙改变 |
| `state/backup` | `BackupState` | 主 | 备份开始、完成、列表改变 |
| `state/updates` | `UpdateState` | 主 | 检查、下载的进展，有新版本或失败 |

用量页以会话的 `id` 对照 `state/sessions` 标明哪些正在运行，不为此重新查询用量。

### 3.3 约定

- **先后**：页面先监听、再取初值；凡有 `revision` 的，较小的丢弃。
- **换页**：在主窗口中点按侧栏，由页面自己换页，并以 `ui_set({ windowPage })` 记住；`state/navigation` 只用于面板、托盘与通知要求换页，页面依 `request` 的变化处理。有弹窗打开时不换页，以免丢失未保存的内容。
- **面板**：`TogglePanel` → Rust 定位但不显示 → 发 `state/panel { visible: true }` 并补发各状态 → 页面绘制后调用 `panel_resize` → 首次调用后显示。此后内容高度改变时再次调用；高度不变不调用。隐藏时发 `visible: false`，页面停止时钟与玻璃。
  页面没有告知高度的（与上次相同），250 毫秒后以上次的高度显示；首次载入时为 `app_ready` 之后 600 毫秒。隐藏期间调用 `panel_resize` 只调整大小，不显示。
- **面板与焦点**：失去焦点即隐藏；显示之后没有取得过焦点的不算。点按托盘图标会先使面板失去焦点、再触发一次点按，因此隐藏后 200 毫秒内的 `TogglePanel` 不再打开。
- **补发**：`state/sessions`、`state/usage`、`state/performance` 只发往可见的窗口，隐藏或最小化期间积下的在重新显示时补发最新的一次；其余随时发出。
- **唤出主窗口**：`ShellEvent::OpenMain(None)`（托盘的“打开主窗口”、第二次启动）只唤出，不换页；`main_open` 的 `page` 为 null 时才是上次所在的设置页。
- **确认**：结束进程、恢复备份、重建、导入、删除价格与主题、恢复默认设置，都由页面先以对话框确认；Rust 端不再询问。面板中的“结束进程”与原版一致，不另询问。
- **通知**：系统接口中只出现一次性的 token（`alerts/tokens.rs` 保存其含义，24 小时内有效，存于内存）。任何程序都能打开 `sessionshelper://`，因此链接中不放进程号、会话编号与地址；token 不认识的只打开主窗口。只打开下载页的，Windows 上由系统直接打开网址（`Note::page`）：链接由安装后的程序转交，而更新失败时可能正是它不能启动。

---

## 4. 设置文件与 macOS 版互通

### 4.1 文件

数据目录为 Tauri 的 `app_local_data_dir()` 之下的 `data/`：Windows `%LOCALAPPDATA%\org.sessionshelper.desktop\data`，Linux `$XDG_DATA_HOME/org.sessionshelper.desktop/data`（默认 `~/.local/share/…`）。网页引擎自己的数据也在上一级，因此另设子目录。不使用 Roaming：数据库较大且有 WAL。

| 文件 | 内容 | 与原版互通 |
| --- | --- | --- |
| `settings.json` | 全部设置，格式与原版的**导出文件**相同 | 可直接相互导入 |
| `ui.json` | `UiState`；窗口位置由 `window-state` 插件另存 | 否 |
| `usage.db`、`model-pricing.json`、`backups/` | 用量核心 | 随备份互通 |
| `interventions.jsonl` | 干预记录，格式与原版相同 | 随备份互通，只供查看 |
| `paused.json`、`phone.json` | 暂停清单、手机记录 | 否，只在本机有意义 |
| `backup.json`、`shell.json` | 上次备份的时刻与失败的原因；只需说明一次的事 | 否 |
| `update.json`、`update/` | 更新的记录；下载的安装包与原来的程序，更新之后删去（8.9） | 否 |
| `lock`、`request.json`、`answer-*.json` | 使用权与命令行的往来（2.7） | 否 |
| `log.txt`、`log.old.txt` | 日志（`journal.rs`）：警告、错误与 panic，各至多 512 KB；同时写到标准错误 | 否 |
| `restore-pending/`、`restore-unconfirmed`、`恢复前 <时间>/` | 恢复备份用，与原版相同 | — |

数据文件夹在 Linux 上只有本用户可以进入（0700）。`phone.json` 含私钥：Linux 以 0600 新建后改名；Windows 设 ACL 仅限本用户，私钥另以 DPAPI 加密。

### 4.2 格式

```json
{ "app": { "alerts": { … }, "appearance": { … }, … }, "usage": { … }, "version": 1 }
```

- 键按字母排序，两格缩进，不转义斜杠；字段与 `AppSettings`、`UsageSettings` 一致（由 `fixtures/settings/` 逐字段核对，两边各有测试）。
- 整数写作整数，不写 `5.0`；没有值的键省略，不写 `null`：`accent`、`openingPage`、`rateFetchedAt`、`rateProvider`。
- `usage.rateFetchedAt` 是**自 2001-01-01（UTC）起的秒数**，这是 Swift 的默认写法；与 Unix 秒相差 978307200。
- `interventions.jsonl` 的 `date` 同样如此；`id` 为大写 UUID；`starts` 为各系统启动时间的原始值（数字）。

### 4.3 读取

与原版 `AppSettings.merge` 相同：以默认值为底，按“节.键”逐项覆盖，某项类型不符只丢弃该项；顶层不是对象则拒绝。`menuBar.items` 与 `panel.pages` 略去不认识的元素并去重，其余列表有一个元素类型不符即丢弃整项；`pages` 为空改为 `[sessions]`；主题缺少的颜色取默认主题的，没有 `id` 或 `name` 的略去；旧版的 `panel.textSize` 换算为 `fonts`。不认识的键丢弃。最后限制取值范围。

`usage` 的各项互不影响，`todayItems` 至多取前两项。其中没有写明 `retainDays` 时沿用现有的：缩短它会清除较早的明细。

`settings.json` 无法识别时改名为 `settings.json.damaged` 保留，从默认值开始。写入失败时，更改在本次运行中仍然有效，并把原因返回页面。

### 4.4 换到另一系统时

| 项 | 处理 |
| --- | --- |
| `tools.claudeFolder`、`backups.folder` | 不是本系统的绝对路径，或文件夹不存在：置空，并列入 `ImportResult.notes` |
| 由本应用导入原版 | 原版同样核对这两项：数据文件夹改用默认位置，备份文件夹仍用现在的，并列在“已导入”之下 |
| 开头的字节顺序标记 | Windows 的记事本与 PowerShell 可能加上，读取 `settings.json`、`model-pricing.json` 与导入时去掉 |
| `backups.folder` 为空 | 原版表示 iCloud；桌面版表示尚未选择，自动备份待选定后才进行 |
| 提示音 | 名称不认识的按系统默认播放，值原样保留 |
| `menuBar.symbols` | 不使用，原样保留并导出 |
| `menuBar.style` | 仅 GNOME 的文字标签使用；其他情形隐藏该项，保留其值 |

测试数据：`fixtures/settings/macos.json`（由原版导出，另含一个自定义主题与一个自选图标）导入后除本机没有的文件夹外原样导出；`fixtures/settings/desktop.json` 由原版的 `tests/settings.swift` 读取并核对。

### 4.5 备份

格式与原版相同（每台电脑一个子文件夹，zip 的顶层为 `SessionHelper/`），可互相恢复。与原版不同之处：

- 所选的文件夹不存在时只建立这一层；上级也不存在的多半是磁盘没有接上，报错而不另建一份。旧备份清理失败不算作备份失败。
- 恢复时不信任压缩文件中的任何内容，它可能来自同步盘，或被改动过：
  - 写入的位置与名称由程序决定，压缩文件中的路径只作核对；含 `..`、绝对路径、盘符、反斜杠、链接、加密、重名或互相重叠的条目时整份拒绝。
  - 先看末尾记录中的条目数与目录大小（至多 64 条、1 MB），再读取目录。
  - 各文件的大小有上限，以实际写出的为准；数据库的上限另按压缩后的大小推算（64 MB 加其 200 倍）。
  - 数据库须通过完整性检查，版本不高于现有的，且不含触发器、视图与虚拟表：其中的语句会在应用写入时执行。
- 核对过的文件连同设置放入 `restore-pending/`，整个文件夹一次就位，下次启动时才换入，此前不作任何更改（原版的设置立即生效）。换入时逐个移动，任何一步失败即全部移回；中途断电的，下次启动时接着完成，原有的文件都在同一个“恢复前”文件夹中。
- 备份的位置一律沿用现在的，不由备份文件决定今后把数据写往何处；数据文件夹写作网络位置的不予采用。
- 恢复之前没有数据库的电脑，恢复的一份不能使用时同样移开，由此新建。

---

## 5. 测试与 CI

### 5.1 单元测试

Rust（`cargo test`，不需要真实系统，可在 macOS 上以 `sys/demo.rs` 运行）：

| 原版的测试 | 移到 | 范围 |
| --- | --- | --- |
| `tests/watchdog.swift` | `watch/` | 全部约九十项。先移植按脚本推进时间的 `Scene`，再逐条照搬 |
| `tests/alerts.swift`、`settings.swift` | `alerts/`、`settings/`、`backup/` | 全部；备份另加越界路径与 Windows 文件名 |
| `tests/buckets.swift`、`usage/main.swift` | `usage/`、`themes/` | 全部，含内置主题的对比度 |
| `tests/phoneform.swift`、`phone.swift`、`push.swift` | `form/`、`phone/` | 全部；推送以 RFC 8291 附录的示例核对 |
| `tests/main.swift`、`codex.swift`、`antigravity.swift` | `sources/` | 全部；“由进程持有的文件判断”改以演示的 `Processes` |
| `tests/performance.swift`、`intervention.swift` | `tests/processes.rs` | 按平台重写，见 5.2 |

另须新增：压力分级与回差；休眠唤醒；进程号重用（含核对与操作之间）；应用被强制结束后恢复已暂停的进程；没有 PSI、GPU 数据、托盘、通知按钮时的退路；两端的数字与文字写法一致（`fixtures/format.json`，Rust 与 TypeScript 各跑一遍）；`commands.txt`、`commands.ts` 与 `generate_handler!` 三者一致。

TypeScript（`vitest`，jsdom）：设置清单每一种 `kind` 的绘制与写回；状态的先后与丢弃；`t()`；玻璃各档的切换；图表的刻度、断开与提示位置；键盘操作。复制来的玻璃源文件核对 SHA-256。

### 5.2 真实进程的测试

`cargo test --features process-tests --test processes -- --test-threads=1`，在 CI 的两个系统上运行，只操作测试自己启动的进程：归属（父子链断开、环境变量标记、另一会话嵌套）；识别命令；监听端口；暂停 → 确认停住 → 恢复；强制结束本应用后进程恢复；启动时间不符时不操作；结束。**这一组没有通过的系统不提供暂停与自动干预**：由 `sys/mod.rs` 的 `VERIFIED` 控制；2026-12-23 起两个系统都已通过，因此开放，默认仍只提醒。

### 5.3 截图

`sessions-helper --shot <文件夹> [--scenes desktop/scripts/scenes.json]`：以演示数据依次打开各场景，等到 `app_ready` 且相邻两次截取的结果相同（容许肉眼看不出的差别：没有显卡时，文字的边缘每次重绘都略有不同），存为 PNG，全部完成即退出；任何一个场景失败时返回非零。没有写明清单时用编入的一份。演示模式不读写数据目录、不扫描、不监听端口、不发通知，窗口不取得焦点，网页引擎的数据放在临时文件夹。

- 由网页引擎自己截取：Windows 用 `ICoreWebView2::CapturePreview`（`scale` 大于 1 时改用开发者协议的 `Page.captureScreenshot`，以更高的像素密度重新绘制），Linux 用 `webkit_web_view_get_snapshot`。结果与窗口是否被遮挡无关，但窗口须显示，否则引擎不绘制。在 macOS 上不截图、不显示窗口，改为写出页面的文字，供核对场景与流程。
- 清单中每个场景写明 `page`（主窗口）或 `panel`（面板）之一，另可写 `language`、`set`（任意设置，“节.键”）、`ui`（界面记住的选择）、`size`、`scale`（画面的倍数，只在 Windows 上有效）。写错的键即报错，不会拍下与名称不符的画面。没有写明明暗的一律为浅色。
- 虚构的内容在建立各部分时即按语言写好，因此每种语言各用一个进程，由不带 `--language` 的进程依次启动。
- 场景：面板三页、主窗口十二页；另取深色、英文、特大字号、窄窗口、玻璃关闭各一组代表页，以及 README 配图所用的中英文各两张（`readme-*`，2 倍），共 47 张。页面地址中的 `?glass=full` 跳过帧率测量（`src/glass/level.ts`）。
- 另以系统方式截一张全屏（Linux 用 `import -window root`，Windows 用 `CopyFromScreen`），供查看标题栏与托盘。
- CI 中没有显卡，玻璃由软件渲染〔测：WebView2 可能须加 `--enable-unsafe-swiftshader`，只在演示模式中使用〕。**截图可以看排版，不能据此判断玻璃的效果与流畅度。**

### 5.4 工作流

`.github/workflows/desktop.yml`。`build` 在 Windows 与 Ubuntu 上依次进行：核心库测试 → 界面的类型检查、测试与构建 → Rust 的检查、测试与真实进程的测试 → 核对生成的文件（词典、类型、许可）→ 打包 → 截图与启动检查 → 上传截图、安装包与 SHA-256。`linux-packages` 在 Ubuntu 22.04 上另行打包：在新系统上建立的包只能用于同样新的系统，发给用户的取自此处。

- 只有读取权限，不使用任何密钥；不自动发布，发布由维护者手动上传。第三方 action 只有四个，都固定到提交号，升级时连同注释一起改。Rust 用机器自带的 `rustup`，不引入 action。
- `update-test.mjs` 是自动更新的端到端测试（8.9），在上传安装包之后进行：以刚建立的安装包为新版本，用同一构建目录另建立一份带有特性 `update-test` 的旧版本，因此只重新编译本应用。
- `shots.sh`、`shots.ps1` 另做一次启动检查：安装（Windows 以 `/S` 静默安装）→ 不带参数启动 → 20 秒后仍在运行且没有崩溃 → 以 `--quit` 退出 → 卸载。两者会安装与卸载软件包，只应在用后即弃的机器上运行。
- 临时目录的路径中不能有名为 `sessions` 的文件夹，核心库的测试以此判断日志位置。
- 需要把分支推送到公开仓库才能运行，由维护者决定何时推送。

### 5.5 没有签名时用户会看到的警告

已写入 `desktop/` 与根目录的两种说明，发布时另写入发布说明，不建议用户关闭系统的保护：

> 安装包没有代码签名，系统会提示来源未知：
>
> - **Windows**：浏览器可能提示“不常下载”。首次运行时 SmartScreen 显示“Windows 已保护你的电脑”，点按“更多信息”后才有“仍要运行”。使用 `.msi` 时，管理员授权窗口显示“未知发布者”。开启了“智能应用控制”的电脑会直接阻止，且不能单独放行，此时无法使用本应用。
> - 本应用会读取其他进程的信息并可暂停进程，安全软件可能误报。请只从本仓库的 Releases 下载，并核对页面所列的 SHA-256。
> - **Linux**：`.AppImage` 须先设为可执行（`chmod +x`）；部分系统另需 FUSE 2。以图形界面安装 `.deb` 时，软件中心会提示来自第三方。
> - 需要自行核实的，可按说明从源码构建。

---

## 6. 分工

### 6.1 之前

三项均已完成：

1. 英文界面、手机推送、手机页面、手机玻璃与测试已合入 `main`。本文引用的 `Web/WebPush.swift`、`tests/push.swift` 与 `phone.notify` 都在主线。
2. 手机页面与接口中不再写明是什么电脑。对本机的称呼由 `/strings.js` 给出（`window.DEVICE`，先于页面的脚本载入，因此首个请求失败时也能使用），页面文字中以 `{device}` 引用；证书页中为 `@device@`，由提供该页的一方替换，**桌面版填入设备名称时须转义 HTML**。英文的称呼连同冠词，可直接填入句中：macOS 版为“Mac”与“the Mac”，桌面版两种语言都填设备名称。设备名称改变时，页面的版本（`X-Page`）须随之改变。
3. `scripts/fixtures.py` 以原版的源码写出 `fixtures/settings/`（默认值与导出文件）、`fixtures/phone/`（手机各接口的应答，中英文各一份）、`fixtures/format.json`（数字与时间的写法）、`fixtures/themes.json`（主题与强调色的推算）、`fixtures/certificate.json`（供逐字段对照的证书，不含私钥）与 `fixtures/demo/`（其中 `form.json`、`themes.json` 由 Rust 写出，`updates.json` 为手写）。原版的规则改变后重新运行；其中的时刻为生成时的，电脑的配置是假设的。

### 6.2 次序

```
contract ──┬─ usage ─────┐
           ├─ sources ───┤
           ├─ linux ─────┤
           ├─ windows ───┤
           ├─ watch ─────┼── shell 汇总、CI
           ├─ phone ─────┤
           ├─ ui-base ───┤
           └─ ui-main ───┘
```

`contract` 先行并定稿，其余九个部分同时进行，只改动各自的文件。`lib.rs`、`context.rs`、`Cargo.toml`、`package.json`、`commands.txt`、`permissions/`、`contract.rs`、`src/api/`、`sys/mod.rs` 在 `contract` 完成后**冻结**：确需更改的，在自己的提交说明中写明，由 `shell` 在汇总时统一改动。`shell` 自己的模块可以同时开工，最后负责把各部分接起来。

各部分通用的验收：`cargo clippy -- -D warnings`、`tsc --noEmit` 与自己的测试通过；没有未经 `t` 的中文；没有写入 `desktop/` 以外的文件（`usage` 改 `core/`、`shell` 加工作流除外）；如实列出没有验证的部分。编译一律 `nice -n 15`，界面截图用无头浏览器。

### 6.3 各部分

**1. contract：契约与骨架**（已完成）

- 文件：`desktop/` 根目录的配置、`locales/{en,recorded}.json`、`locales/desktop.en.json`、`fixtures/`、`scripts/{locales,icons,kit,fixtures}.py`；`src-tauri/` 的配置与 `src/{main,lib,context,i18n,files,demo,contract}.rs`、`src/settings/`、`src/sys/{mod,demo}.rs`；`src/{main.tsx,api/,i18n/,lib/}`、`src/glass/kit/`；以及其他各部分每个模块的空实现。
- 状态：
  - 可启动的应用：全部 73 个命令已登记并返回演示数据，权限按窗口区分，状态改变时发出事件。`sys/demo.rs` 用于 Windows、Linux 以外的系统与 `--demo`；演示时窗口建立而不显示，页面就绪后在标准错误中写明。
  - 已完成而不只是空实现的：`settings/`、`i18n.rs`、`files.rs`、`sys/demo.rs`、`themes/` 的内置主题与颜色换算、`usage/format.rs`、`sources` 的 `summary`、`tally`、`model_name`、`icons/` 的内置图标、`src/i18n/`、`src/lib/format.ts`、`src/api/demo.ts`。
  - `src/app/store.ts` 的各状态、`useNow`、`useReport`、`useUi` 可直接使用。`src/ui/index.tsx` 有 6.4 的全部部件与 `src/app/index.tsx` 的 `FormView`，为没有样式的朴素实现，使 `ui-main` 不必等待；由 `ui-base` 整个替换，签名保留。
- `fixtures/demo/` 中的时刻以 `clock.json` 的 `now` 为准整体平移到现在；用量的时段按整天平移，其日期文字不随之改变。英文时按 `en.json` 逐条替换。

**2. usage：用量核心与用量**

- 文件：`core/**`；`src-tauri/src/usage/`、`src/commands/{usage,pricing}.rs`；`locales/usage.en.json`。
- 输入：第 8.8 节；原版 `Sources/Usage/`；`contract` 的类型。
- 输出：核心库在三个系统上编译并通过测试，增加 `open`、`call` 两个 Rust 函数（C 接口与原版行为不变）；`Usage` 的全部方法；汇率、目录、价格、CC Switch 导入。演示时由移植的 `DemoBackend` 得出。
- 要点：`UsageReport` 是 `UsageModel` 与 `UsageBuckets`、`UsageAxis` 的移植，手机的 `/api/usage` 也由它得出；联网只有原版所列的几处，15 秒没有进展即放弃，总计 60 秒，至多 32 MB。
- 验收：原版 `buckets.swift`、`usage/main.swift` 的各项全部移植并通过；重跑原版的 `core/build.sh` 与核心库测试；以同一份数据库，`UsageReport` 与原版手机接口的数值一致。
- 依赖：contract。

**3. sources：会话来源**

- 文件：`src-tauri/src/sources/`、`src/commands/sessions.rs`；`fixtures/sources/`；`locales/sources.en.json`。
- 输入：第 8.4 节；原版 `Sources/Live/` 的各来源与 `tests/{main,codex,antigravity}.swift`；`Processes`。
- 输出：`Scanner`、`SessionNames`、`summary`、`model_name`；不直接调用任何系统接口。
- 验收：三个测试文件全部移植；以虚构的记录目录加演示的 `Processes` 覆盖三种 `procStart`、`pidDomain` 不符、残留锁文件、写到一半的行、进程号重用；数百 MB 的记录只读开头与末尾（测试核对读取的字节数）。
- 依赖：contract。

**4. linux：Linux 系统层**

- 文件：`src-tauri/src/sys/linux/`；`tests/processes.rs` 中 `cfg(target_os = "linux")` 所引用的 `tests/linux/`；`locales/linux.en.json`。
- 输入：第 8.1 至 8.7 节的 Linux 各项。
- 输出：`System` 的五个 trait；`--guard` 子进程的入口 `sys::linux::guard::run()`；KDE Wayland 的面板定位 `sys::linux::layer::attach(&window)`。
- 验收：5.2 的测试在 CI 的 Ubuntu 上通过；没有 PSI、DRM、StatusNotifierWatcher、通知服务时逐一退回而不报错；一次 `list()` 在 500 个进程时不超过 20 毫秒。
- 依赖：contract。

**5. windows：Windows 系统层**

- 文件：`src-tauri/src/sys/windows/`；`tests/windows/`；`locales/windows.en.json`。
- 输入：第 8.1 至 8.7 节的 Windows 各项。
- 输出：`System` 的五个 trait；`--firewall` 的入口 `sys::windows::firewall::run()`；托盘使用 Tauri 自带的 `TrayIconBuilder`；标题栏颜色 `sys::windows::frame::paint(&window, &ThemeState)`。
- 验收：在 macOS 上以 `x86_64-pc-windows-msvc` 通过类型检查（C 部分用空的编译器代替，另设 `CARGO_TARGET_DIR`）；5.2 的测试在 CI 的 Windows 上通过，含“强制结束本应用后进程恢复”；`list()` 不启动 PowerShell 或 WMI。
- 依赖：contract。

**6. watch：性能、干预与提醒**

- 文件：`src-tauri/src/{watch,alerts}/`、`src/commands/performance.rs`；`tests/processes.rs`；`locales/watch.en.json`。
- 输入：第 8.1、8.2 节的归属规则；原版 `ProcessUsage`（归属）、`Watchdog`、`PauseList`、`Performance`（`PerformanceModel`）、`Intervention`（记录）、`Alerts`、`Notifier`（文字）。
- 输出：`Monitor`、`Alerts`、token 表。规则、措辞与原版一致；判断增长、残留与上限用 `committed`，显示用 `memory`。
- 验收：`watchdog.swift`、`alerts.swift` 全部移植并通过；能力为假时不产生相应的操作；不干预名单、手动暂停、用户选择继续运行三者在重新启动后仍然有效；5.2 的测试。
- 依赖：contract。真实进程的测试另需 linux、windows，先以演示实现完成其余部分。

**7. phone：设置清单、主题与手机访问**

- 文件：`src-tauri/src/{form,themes,icons,phone}/`、`src/commands/{settings,theme,phone}.rs`；`locales/phone.en.json`。
- 输入：第 2.5、7.1、8.5 节；原版 `PhoneForm`、`ThemeModel`、`ToolIcons`、`Sources/Web/`；`phone/`。
- 输出：两种 `Audience` 的清单；主题的编辑与 `/theme.css`；图标；HTTPS 服务、证书、通行密钥、推送、名称应答。
- 验收：`phoneform.swift`、`phone.swift`、`push.swift` 全部移植；与 `fixtures/phone/*.json` 的结构一致；用 `phone/` 现有的页面在无头浏览器中走完登记、登录、三页与设置（虚拟认证器）；证书与原版逐字段对照；测试只监听 127.0.0.1。
- 依赖：contract。用量与会话的数据取自状态通道，先以演示数据完成。

**8. ui-base：界面基础与面板**

- 文件：`src/{glass,ui,styles,app,panel}/`；`locales/ui.en.json`。
- 输入：第 1.4、1.5、2.4、7 节；原版 `Parts`、`Theme`、`Views`、`Performance` 的视图。
- 输出：
  - `glass/`：`look.ts`、`level.ts`（原样复制的源文件与摘要已在 `glass/kit/`）。
  - `ui/`：`Card Stats Stat Roll Segments GlassButton Button PrimaryButton QuietButton Switch Select Menu Popover HelpTip Dialog Chip Badge SearchField NumberField TextField Pager DataTable ToolIcon StateDot Page Toast`，每个都有玻璃与普通两种外观。
  - `app/`：`FormView`（绘制清单，`slots` 由使用者传入）、把主题写入样式变量；状态与各 `use…` 已由 contract 写好，由本部分接手。
  - 面板的框架与会话、性能两页；用量页引用 `src/usage/PanelUsage.tsx`。
- 验收：演示数据下的面板与原版截图并排比较，排版一致；玻璃三档各截一组；只用键盘可完成全部操作；会话 0、1、100 个，单会话 300 个代理，名称 200 字时不错位；面板隐藏后不再重绘。
- 依赖：contract。

**9. ui-main：主窗口界面**

- 文件：`src/{main,usage}/`；`locales/main.en.json`。
- 输入：第 2.5、7 节；`ui-base` 的部件（先按 6.4 的签名使用）；原版 `Windows`、`Usage/Window/`、`Usage/Settings/`、`SettingsView`、`ThemeSettings`、`PhoneSettings`。
- 输出：导航与各页；走势图与四张表；`PanelUsage`；定价与目录对话框；2.5 所列的全部 `slot`。
- 验收：十二页的演示截图与原版并排比较；自定义时间范围的起止、截至当前时间；图表 1000 段、缺数据的段、单一模型、窄窗口；窗口 900 像素宽时不溢出；对话框中的 `Esc`、回车与未保存的提示。
- 依赖：contract；部件来自 ui-base。

**10. shell：外壳、备份与汇总**

- 文件：`src-tauri/src/{shell,backup}/`、`src/commands/{app,backup,general}.rs`；`scripts/{scenes.json,shots.sh,shots.ps1,licenses.py}`、`LICENSES.txt`；`.github/workflows/desktop.yml`；`desktop/README.md`、`README.en.md`；`locales/shell.en.json`。
- 输入：第 2.3、3.3、5.3 至 5.5、8.6 节；原版 `App`、`MenuBar`、`Windows`、`CommandTools`、`Backup`、`BackupModel`。
- 输出：生命周期、窗口、面板定位、托盘内容、状态转发、命令行（2.7）；备份与恢复；截图；CI；随附的许可文件（`licenses.py` 由 `cargo metadata` 与 `node_modules` 汇总）。
- 汇总时：合入各部分，处理对冻结文件的更改请求，CI 两个系统全部通过，逐张看过截图后再报告。
- 依赖：contract；汇总须等其余各部分。

### 6.4 ui-base 提供给 ui-main 的签名

部件由 `@/ui` 引入，状态与 `FormView` 由 `@/app` 引入，文字与写法由 `@/i18n`、`@/lib/format` 引入。以代码中的为准：

```ts
Segments<T extends string>({ label, items: { value: T; title: string; icon?: ReactNode; iconOnly?: boolean; count?: number }[], value, onChange, floating?, compact?, fills? })
GlassButton({ icon?, label, children?, busy?, disabled?, onClick })            // 只有图标时为圆形，label 供提示与读屏
Button({ small?, danger?, busy?, … })   PrimaryButton({ … })   QuietButton({ label, … })
Switch({ checked, onChange, label, disabled? })   Select<T extends string>({ label, value, options: Choice[], onChange, width?, disabled? })
NumberField({ label, value, min, max, step, unit, zero?, onChange, disabled? })   SearchField({ prompt, value, onChange, onSubmit?, floating? })
Popover({ trigger, label, look?, width?, children: ReactNode | ((close) => ReactNode) })   HelpTip({ title?, children })   Dialog({ open, onClose, title, children, actions, alert?, width?, tall? })
Page({ title, bar?, tools?, children })   Card({ children })   Stats({ columns?, children })   Stat({ title, value, unit?, detail?, warns?, detailWarns?, share?, help?, chosen?, onPick? })   Roll({ children })   Badge({ children })   Chip({ checked, onChange, children })
DataTable<R>({ columns: { id; title; width; help?; sorts?; cell: (row: R) => ReactNode }[], rows, rowKey, order, onOrder, isChild?, onOpen?, onDelete?, menu?, below? })
Pager({ total, unit, page, size, sizes, onPage, onSize })   ToolIcon({ app, size })
FormView({ section, slots?: Partial<Record<FormSlot, ReactNode>>, lead?, tail? })
Menu({ trigger, label, items: MenuItem[] })   TextField({ … })   StateDot({ state, label })   useToast(): [提示区, 显示提示的函数]
useApp() useSettings() useTheme() useIcons() useSessions() useUsageStatus() useNavigation() usePhone() useBackup() useCatalog()        // 面板另有 usePanel() usePerformance()
useReport(query): { report, problem, loading }   useNow()   useClock(write: (now) => string)   useUi(): [UiState, (patch: UiPatch) => void]
```

另有：`Icon({ name, size? })`（全部界面图标）、`Group({ title?, note?, children })` 与 `Row({ title, icon?, note?, pinned?, disabled?, wide?, children })`（设置的一节与一行，`slot` 的内容以 `Row` 写成，直接成为卡片的行）、`Notice Empty Loading Spinner Labeled TimeField ColorField DecimalField NamesField useSettled useToast`、`Ambient`（窗口的底，放在窗口内容之前）与 `Glass`（宿主加 `data-glass-host` 与 `ui-float`，侧栏用 `<Glass still />`）。在 `Page` 的 `bar` 中，分段、搜索与弹出按钮默认为玻璃，不必写 `floating`。`npm run dev` 后打开 `/src/ui/gallery/index.html` 可查看全部部件，`?section=alerts` 等为一节设置；网址加 `glass=full|calm|off` 固定玻璃的档并跳过测量。

### 6.5 汇总之后

以上各部分已合入，替身与空实现都已删除。第 6.1 至 6.4 节留作各部分来历与接口的说明。发布之前依次进行：

1. 推送分支，由工作流在两个系统上运行测试、打包并截图；逐张看过截图。
2. （已完成）`tests/processes.rs` 在两个系统上通过，`sys/mod.rs` 的 `VERIFIED` 已改为真。
3. 按第 10.1 节在真机上核对。

重新生成 `fixtures/` 时，`demo/` 与 `phone/` 须一并更新：两者依据同一时刻。随后运行 `UPDATE_FIXTURES=1 cargo test --lib current`。

---

## 7. 界面

尺寸、次序与措辞以原版源码为准，以下只列需要统一的部分。

### 7.1 样式变量

`ThemeState.light`、`dark` 的键即变量名；`ui-base` 写到 `<html>`，并按明暗设定 `data-theme="light|dark"`（`system` 时依 `prefers-color-scheme`）。前十三项与手机的 `/theme.css` 相同。

| 变量 | 来源 |
| --- | --- |
| `ground surface text secondary tertiary line selection accent accent-text running background waiting idle` | 主题的同名颜色 |
| `track` | 主题的同名颜色 |
| `raised` | 浅色为 `surface`，深色为 `text` 的 17% |
| `fill` | `text` 的 6%（浅）、10%（深） |
| `hairline` | `text` 的 5%（浅）、8%（深） |

另由页面设定：`--series-0…n`、`--corner`、`--card: var(--corner)`、`--panel-card`（面板中的卡片，`corner` 的三分之二）、`--inner`（按钮、输入框与可点按的行，0.45 倍）、`--tag`（计数与短标签，0.28 倍）、`--pill`（只用于浮在内容之上的玻璃控件，以及分段选择的槽与其中滑动的一块；圆角不小于 10 时为 999px，否则为其 0.7 倍）、`--scale`（正文字号 ÷ 13）、`--body --note --figure`。

字号按原版 `Layout.points`：11 及以下为 `note + n − 11`，12 为 `max(note, body − 1)`，13 及以上为 `body + n − 13`；写成 `--f8` 至 `--f20` 供各处使用。列宽与行高乘以 `--scale`。

主题可自由填写，写入样式之前在 Rust 端一律重新生成为 `#rrggbb[aa]`。以上颜色由 `themes::theme_state` 给出（`fixtures/themes.json` 与原版核对）；手机的 `/theme.css` 只写前十三项，另有 `--dark`、`color-scheme` 与 `--corner`。

### 7.2 排版要点

- 主窗口：默认 1240×880，最小 900×560，均不超出屏幕。侧栏宽 `160 × scale`，四周留 8，圆角为 `corner + 4`；底为单一的平色，元素标 `data-ambient`。
- 间距取 4、8、12、16、24、32：组内小于组间。各页的标题与其下的卡片左对齐，左右各 24。
- 顶栏：标题 20 半粗，左右各 24，上下各 12；放不下时控件（`bar`）另起一行，`tools` 仍与标题同在一行。渐隐的位置由 `Page` 算成像素写入，不用 `calc()`：玻璃取图时认不出。
- 设置页：最宽 `760 × scale`，靠左，节距 24，行内上下 8、左右 16，名称在左、控件在右；次序以把手拖动（`@dnd-kit/react`），也可在把手上按上、下方向键；`note` 收进标题旁的问号，`pinned` 的直接显示。没有标题的节，说明写在卡片之下。
- 面板：宽 `max(panel.width, ceil(340 × scale + 100))`，边距 12，卡片内再缩进 16；合计的几项并列于一张卡片，不各占一张；会话之下的各行以连线表明从属；列表高不超过设置与屏幕，不小于 120。
- 表格：表头 28，行 34，次级行 26，左右与列距均为 16；文字左对齐，数值右对齐，只有名称与排序所依的一列加粗；放不下时横向滚动。

### 7.3 无障碍与边界

- 状态的形状与颜色都不同，不只靠颜色区分。
- 图标按钮都有名称；展开、排序、选中都有读屏状态；图表附同内容的隐藏表格。
- 按下后随即停用的按钮（移到首位、翻到末页、开始等待）留住焦点，以 `aria-disabled` 表示，移开后才真正停用。
- 设置写入失败的原因写在出错的一项之下，不写在页首：页面往往已经滚动。
- 性能页中进程的操作在原版只在右键菜单中，键盘无法触达；桌面版每行另有一个可聚焦的“…”按钮。
- 减少动态效果时停掉滑动与展开，玻璃由其自行处理。
- 高对比度模式关闭玻璃，并保留 `forced-colors` 下的边框与焦点。
- 系统缩放 125%、150%、200%；名称中有表情、从右到左的文字、无空格的长串。

---

## 8. 平台细则

### 8.1 进程信息（`Processes`）

| 项 | Linux | Windows |
| --- | --- | --- |
| 列表 | `/proc/<pid>/stat`、`status`，只取本用户 | 一次 `NtQuerySystemInformation(SystemProcessInformation)` 取得全部，含启动时间、CPU、私有工作集、提交量、各线程状态 |
| `started` | `stat` 第 22 项的滴答数 | `CreateTime`（FILETIME） |
| `cpu`、`cpu_total` | utime+stime；另加 cutime+cstime | UserTime+KernelTime；两者相同 |
| `memory` | `RssAnon + VmSwap` | 私有工作集 `WorkingSetPrivateSize` |
| `committed` | 同上 | 私有提交量 `PrivatePageCount` |
| `paused` | 状态为 `T`（`t` 是被调试，不算） | 全部线程为 Waiting 且原因为 Suspended，或由本应用持有状态对象 |
| `written` | `/proc/<pid>/io` 的 `wchar`；读不到的为 `None`，视为一直在写入 | `WriteTransferCount`（0xF0） |
| `parent`、`orphaned` | 上级为 1 号、用户级 `systemd` 或其他 subreaper 即为脱离；也可与先前记录的上级比较 | 上级退出后其编号不变，且可能被重用：只有上级确实更早启动才采信，否则为脱离 |
| `group` | `stat` 第 6 项 | 没有 |
| `arguments` | `cmdline` | `ProcessCommandLineInformation`（60），以 `CommandLineToArgvW` 拆分 |
| `environment` | `environ`（启动时的内容） | 读 PEB 的 `RTL_USER_PROCESS_PARAMETERS`；管理员或其他用户的进程为 `Denied` |
| `folder`、`executable` | `cwd`、`exe` | PEB 的 `CurrentDirectory`；`QueryFullProcessImageNameW` |
| `application` | `/proc/<pid>/cgroup` 中的 `app-*.scope` | `GetPackageFamilyName` |
| `writable` | `/proc/<pid>/fd` 的链接加 `fdinfo` 的 `flags`（八进制，末两位为 1 或 2）；略去以 ` (deleted)` 结尾的 | `Missing` |
| `holders` | `/proc/locks` 的 inode 与进程号，或逐个核对 `fd` | 以 `FILE_READ_ATTRIBUTES` 打开锁文件，`NtQueryInformationFile` 的 `FileProcessIdsUsingFileInformation`（47）〔测〕；不行则用 Restart Manager，一次登记全部文件，至多每 30 秒一次，绝不调用 `RmShutdown` |
| `listening` | `/proc/net/tcp`、`tcp6` 中状态 `0A` 的 inode，与 `fd` 的 `socket:[…]` 对照 | `GetExtendedTcpTable(TCP_TABLE_OWNER_PID_LISTENER)`，IPv4、IPv6 各一次 |
| `windowed` | `sock_diag` 列出已连接的 UNIX 套接字，名称为 `wayland-…` 或 `DISPLAY` 所指的 X 服务器的，取其对方，再与 `fd` 对照〔测〕；内核没有 `unix_diag` 时无从得知 | `EnumWindows` 中可见、有大小、不是工具窗口的顶层窗口所属的进程〔测〕 |
| `gpu` | Intel、AMD：`/proc/<pid>/fdinfo` 的 `drm-engine-*`，按 `drm-pdev` 与 `drm-client-id` 去重，除以 `drm-engine-capacity-*`；先以 `readlink` 筛出 `/dev/dri/`。NVIDIA：`nvml-wrapper` 的 `process_utilization_stats` | PDH 的 `\GPU Engine(*)\Utilization Percentage`，以 `PdhAddEnglishCounterW` 加入、`PdhGetFormattedCounterArrayW` 读取，按实例名中的 `pid_` 归并，取最忙的引擎类型 |

- 不使用 `sysinfo`：其启动时间只精确到秒，而暂停与结束都要靠启动时间认定进程。
- 不得启动 PowerShell 或查询 WMI：每次约一秒，还会残留进程。Windows 也不枚举全系统句柄。
- `OpenProcess` 成功不代表进程仍在运行，须看退出时间是否为零。
- 环境变量只取 `CLAUDE_CODE_SESSION_ID`、`CLAUDE_CODE_CHILD_SESSION`、`CLAUDE_PID`、`CLAUDE_CONFIG_DIR`、`CODEX_THREAD_ID`、`CODEX_HOME`、`JETSKI_APP_DATA_DIR`。

**归属（`watch/attribution.rs`）**，依次为：会话进程的下级；此前记住的归属（以会话进程为准）；命令的进程会话号（仅 Linux）；环境变量 `CLAUDE_CODE_SESSION_ID`，不符时看 `CLAUDE_PID` 并核对启动时间。Git Bash 的 `exec` 会换新进程、断开父子链〔测〕，因此归属须逐次记住，不能每次从头推断。

**识别命令**：只有 Claude Code 的进程可以是命令。满足其一：参数中有 `shell-snapshots/snapshot-`（`/` 与 `\` 都接受）或 `__CLAUDE_CC_RETURN_TO`；环境中有 `CLAUDE_CODE_CHILD_SESSION`。Windows 的 PowerShell 工具没有前者，以后者为准；钩子也带有该标记但很短，要求已运行三秒以上。读不到环境的一律不算命令。

**有窗口的不算命令**：命令以 `start`、`xdg-open` 打开的图形应用由它直接启动，同样带有标记，其中可能有尚未保存的内容。凡显示过窗口的进程及其下级只计入、不干预，窗口此后隐藏的也是如此；无从得知时一律视为有窗口。由测试工具驱动的浏览器除外。

**不归入会话**：`application` 与会话不同的独立应用；会话的上级终端；终端复用器；Windows 上的 `WindowsTerminal.exe`、`Code.exe`、`explorer.exe` 等宿主及其下级——由会话打开、后来由用户继续使用的终端同样带有这些变量。

### 8.2 操作进程（`Control`）

**Linux**

- `pidfd_open` → 核对启动时间与所有者 → `pidfd_send_signal`，消除核对与操作之间进程号被重用的可能。
- 暂停沿用原版：先停下正在等待它的各级 shell，再停进程；恢复时相反；进程恰在此时退出的，立即恢复为它停下的 shell。
- 守护：首次暂停前以 `--guard <清单>` 启动自身，用管道相连。管道断开而 `paused.json` 仍在，即核对启动时间后全部恢复并删除清单。正常退出时主进程先自行恢复。

**Windows**

- 打开句柄 → `GetProcessTimes` 核对 → 在同一句柄上操作。
- 暂停：`NtCreateProcessStateChange`、`NtChangeProcessState(…, ProcessStateChangeSuspend)`，由 `GetProcAddress` 从 `ntdll` 取得，取不到（Windows 10）即 `pause: false`、`intervene: false`。状态对象保留到恢复为止；句柄关闭时系统撤销暂停，因此崩溃后无须守护，`guard()` 直接返回真。上级 shell 察觉不到，不必先停。
- 结束：`TerminateProcess`，`force_quit` 为空操作。**不得使用 `GenerateConsoleCtrlEvent`**，它会波及同一控制台中的 Claude Code。

### 8.3 内存压力（`Host::load`）

原版直接取系统的判定，这里须自行换算，以下为初值，集中写在一处，须以实际负载校准〔测〕：

| | Linux | Windows |
| --- | --- | --- |
| 输入 | `/proc/pressure/memory` 的 `some`、`full` 的 avg10；`MemAvailable`、`SwapFree` | `GlobalMemoryStatusEx` 的占用率；`CommitTotal ÷ CommitLimit`；低内存通知 |
| `percent` | `max(100 − 可用%, some > 0 ? min(100, 60 + 2·some + 2·full) : 0)` | `max(占用率, 提交率)` |
| 告急 | `full ≥ 10`，或可用 < 5% 且交换空间余下 < 10% | 低内存通知；提交率 ≥ 95；占用率 ≥ 95 且提交率 ≥ 85 |
| 偏高 | `some ≥ 10`，或可用 < 10% 且交换空间余下 < 50% | 占用率 ≥ 90 或提交率 ≥ 85 |
| `available` | `MemAvailable + SwapFree` | `CommitLimit − CommitTotal` |

降级须低于阈值五个百分点；持续时间由看护逻辑判断。没有 PSI 时只看可用内存；没有交换空间时视其余下为零。Linux 上必须早于 `systemd-oomd`（默认压力 60% 持续 30 秒）与 `earlyoom`（可用与交换都低于 10%）动作，它们会结束整个控制组，可能连同终端与会话。

`uptime()` 不计休眠：Linux `CLOCK_MONOTONIC`，Windows `QueryUnbiasedInterruptTime`。不能直接用 `std::time::Instant` 代替。

### 8.4 各工具的记录

文件格式与家目录下的相对路径在各系统上相同（`~/.claude`、`~/.codex`、`~/.gemini`），解析照搬。不同之处：

**Claude Code**

- 配置目录依次为：设置中指定的；本应用的 `CLAUDE_CONFIG_DIR`；默认目录。首版与原版一样只读一个目录。
- 核对进程（`matches_record`）：
  1. `pidDomain` 存在且与本机不同（容器、WSL、共用家目录的另一台电脑）：不是本机的会话，不列出。Linux 本机为 `linux:<machine-id>:<readlink /proc/self/ns/pid>`。
  2. `procStart` 存在：Linux 为滴答数的文字，须相等；Windows 为十进制文字，有两种写法——FILETIME（UTC），或 .NET Ticks（大于 5×10¹⁷，减去 504911232000000000 得到本地时间的 FILETIME，再按时区换算）——相差一秒以内即可〔测〕。
  3. 都没有：启动时间不晚于 `startedAt` 五秒（Linux 为十秒，`btime` 有约一秒误差）。
- 同目录的 `<pid>.*.key` 是通信密钥，**不得读取**；只读 `.json`。
- 桌面版的数据目录，列出全部存在的，都查询；同一会话有多份时取较新的：
  - Linux：`$XDG_CONFIG_HOME/Claude`、`Claude-3p`（默认 `~/.config`）。
  - Windows：`%LOCALAPPDATA%\Claude-Data\<包家族名小写>`；`%LOCALAPPDATA%\Packages\<包家族名>\LocalCache\Roaming\Claude`；`%APPDATA%\Claude`；`%LOCALAPPDATA%\Claude-3p`；`%LOCALAPPDATA%\Packages\Claude_pzs8sxrjxfjjc\LocalCache\Local\Claude-3p`。包家族名有 `Claude_pzs8sxrjxfjjc` 与 `AnthropicPBC.Claude_fnn82j28hfe8t`。
  - 带 `wslConfig`、`sshConfig` 的不在本机，略过。
- 云端会话：各数据目录下的 `IndexedDB/https_claude.ai_0.indexeddb.leveldb`。不得打开其中的 `LOCK`；遇到共享冲突沿用上次的结果。
- Windows 上桌面版主程序也叫 `Claude.exe`，须以完整路径或记录区分。

**Codex**

- 主目录为进程的 `CODEX_HOME`，否则 `~/.codex`。
- Linux 与原版相同，由可写的文件得出；Windows 由 `thread-writer-locks/*.lock` 反查持有者。锁文件存在不等于会话打开；**不得以尝试加锁来探测**，否则对方会打不开会话。没有锁文件的旧版本在 Windows 上不列出。
- 判断是否属于桌面版：Windows 看路径是否在 `\WindowsApps\OpenAI.` 之下〔测〕，Linux 看上级进程；不确定的不提供链接。
- 命令：Linux 为 `bash`、`zsh`、`sh` 加 `-c`、`-lc`，或 `bwrap`、`codex-linux-sandbox`；Windows 为 `powershell.exe`、`pwsh.exe`、`cmd.exe /c`、`codex-command-runner.exe`。后两个沙盒程序须先于“以 codex 开头的是辅助进程”判断。归属优先看环境中的 `CODEX_THREAD_ID`。
- 较早的记录会压缩为 `.jsonl.zst`，打开着的会话不受影响。

**Antigravity**

- 数据目录为 `~/.gemini` 下的 `antigravity-cli`、`antigravity`、`antigravity-ide`，另看进程参数 `--gemini_dir`、`--app_data_dir`。
- 程序名去掉 `.exe`、忽略大小写后按原版匹配。
- `presence/<对话>.lock` 退出后会残留，须看持有者〔测：Windows 是否同样建立〕。不能以打开着的 `.db` 判断。

**读取文件**（Windows 尤其注意）：打开、读完、立即关闭；允许对方读、写与删除；有无新内容以大小判断，“最近活动”取末行的时刻——写入方关闭文件之前，修改时间可能没有更新；文件身份用卷序列号加文件编号；交给 SQLite 的长路径自行加 `\\?\`；取末段名称时同时识别 `/` 与 `\`。

### 8.5 手机访问

- **名称**：首次开启时生成 `sessions-<四位>.local`，存入 `phone.json`，此后不变。通行密钥与证书都绑定名称，而 Windows 与 Linux 的主机名可能含中文、可能更改，也不一定有系统服务应答。以 `mdns-sd` 自行应答，排除虚拟网卡（WSL、Hyper-V、Docker）与点对点的专用网。收到 `NameChange`（重名）时停止服务并说明，用户关闭后再开启即换用新的名称；不自行更换，因为已添加的手机都须重新添加。`mdns-sd` 对要求单播应答的询问仍以组播应答（标准允许），iPhone 能否解析须在真机确认〔测〕；不能时改为自行实现应答，不改用地址访问——通行密钥不能用于 IP 地址。
- **页面**：文件清单以原版 `PhoneAccess.load` 为准，其中 `en.json` 与两个证书页不直接提供；`/strings.js` 由程序给出（见 6.1）。证书的名称随证书而定，说明文字以 `@name@` 代入。
- **记录**：`phone.json` 逐项读取，某一项无法识别时其余的仍保留；私钥在 Windows 上以 DPAPI 加密，换了用户或电脑而解不开时，留下 `.damaged` 副本并重新签发证书（`phone/vault.rs`、`record.rs`）。
- **服务**：`hyper` 的 http1 加 `tokio-rustls`，时限由收发的进展统一掌握（`Link`），逐项实现原版 `WebServer` 的限制：只接受私有网段的 IPv4；连接 48 条、每地址 12 条，已满时让出空闲最久的；请求头 16 KB、正文 64 KB、80 行；首个请求 10 秒、处理 30 秒、闲置 40 秒；每地址每秒约 40 次；登录类每分钟 20 次；拒绝分块传输与重复的 `Host`、`Content-Length`。TLS 1.2 以上，ALPN 只有 `http/1.1`。
- **证书**：`rcgen` 0.14.12，与 `DER.swift` 相同（测试以 `fixtures/certificate.json` 逐字段对照；另以 macOS 的 `SecTrust` 核对过十年内各时刻都受信任，与 iPhone 所用的规则相同）：根证书以名称限制只对本机名称有效，签发五张前后衔接的证书（各 800 天，重叠 40 天）后丢弃私钥。
- **通行密钥**：移植 `Passkeys.swift`，验签用 `ring::signature::ECDSA_P256_SHA256_ASN1`；CBOR 沿用原版限制深度与长度的小解析器，不引入库。
- **推送**：移植 `WebPush.swift`，所需算法 `ring` 都有；以 `ureq` 发送，禁止重定向，保留推送服务的域名名单。“离开”指已锁定，或五分钟没有键盘与鼠标操作；得不到这两项时视为离开，宁可多发。
- 启动时安装 `rustls::crypto::ring::default_provider()`，`ureq` 也用它。rustls 0.23.49 把它标为弃用（不含抗量子算法），仍可使用；换用 `aws-lc-rs` 的条件见第 9 节。
- **防火墙**：Windows 首次监听时系统会询问，点“取消”会生成阻止规则且不再询问。开启之前先在页面上说明；之后检查规则，被阻止时提供“修复”（以管理员权限运行一次 `--firewall`，只为本程序放行专用网络）。Linux 检测到 `firewalld` 或 `ufw` 时显示须执行的命令，不代为更改。能否连通以手机曾成功访问为准。
- **语言**：应答随手机，`PhoneState` 中的说明随应用；失败的原因以类别保存，切换语言后重新写出。
- **全程的核对**：`scripts/phone.mjs` 以无头浏览器与虚拟认证器走完登记、登录、四页、设置、通知、移除与证书页，服务为真正的实现（测试 `phone::tests::serve`）。
- 与原版相同：证书下载用下一个端口，只在添加期间开放；`phone.json` 损坏时改名保留；每次添加都发通知。

### 8.6 托盘、面板与窗口

**Windows**：`TrayIconBuilder`，`show_menu_on_left_click(false)`，由 `Click { rect, .. }` 得到位置。面板右下角对齐图标，限制在显示器的**工作区**之内（不能用整块屏幕，否则会压住任务栏）。图标为 `16 × 缩放` 像素，至多清楚显示两位数，超过写 `99`。图标深浅看注册表 `Themes\Personalize` 的 `SystemUsesLightTheme`，它与应用的明暗是两项。悬停提示至多 127 个字符。首次运行说明可把图标拖出溢出区。

**Linux**：直接用 `ksni`，不用 Tauri 自带的托盘（它不设置图标旁的文字，也不提供图标位置）。

| 环境 | 行为 |
| --- | --- |
| KDE | `activate(x, y)` 打开面板；Wayland 下以 `gtk-layer-shell` 定位（用 `libloading` 调用 C 库，没有时按普通窗口打开） |
| GNOME 加 AppIndicator 扩展 | 单击为菜单；`x_ayatana_label` 显示在图标旁（须开启 `ksni` 的 `ayatana` 特性）。Wayland 不允许应用自行定位，面板当作普通小窗口打开 |
| 没有托盘（总线上没有 `org.kde.StatusNotifierWatcher`） | 关闭主窗口改为最小化；再次启动应用时唤出窗口；首次运行说明可安装扩展 |

`ksni` 以 `assume_sni_available(true)` 启动，扩展稍后启用时图标随即出现。菜单本身要有用：列出等待处理与运行中的会话（至多八个）、代理数量，其后为“打开面板”“打开主窗口”“退出”。

**窗口**：`main` 首次需要时建立，关闭即销毁；`panel` 首次打开时建立，此后只隐藏。两者 `visible: false`，等 `app_ready` 后显示。位置由 `window-state` 记住，只用于 `main`。面板不出现在任务栏，`resizable: false`，Windows 11 由系统加圆角与阴影。

**其他**：单实例插件须最先注册，后启动的唤出主窗口并转交参数；`--background`（开机启动时）不显示窗口。`tauri-plugin-autostart` 在以管理员运行时会写成全体用户，因此 Windows 上由 `commands/general.rs` 自行写入当前用户的一项，停用与查询仍由插件进行。首次关闭主窗口时以通知说明应用仍在运行，以及从哪里打开面板。

**托盘内容**（`shell/tray.rs`）：图标上的数与颜色受 `menuBar.items` 影响，未选“等待处理的会话”的不以颜色标明；有进程被暂停时始终标明。`TrayContent::label` 在“图标与数值”时以简称代替图标。`lines` 中的 `&`、`_` 等由各系统层转义。

**GTK**：不可调整大小的窗口也不能由程序改变大小，因此面板以上下限相同的尺寸约束固定。

### 8.7 通知、锁定与图标

- **Windows**：直接用 WinRT `ToastNotificationManager`，不用 Tauri 的通知插件（按钮只支持移动端）。点按与按钮都用 `activationType="protocol"`，地址为 `sessionshelper://<token>`，由 `deep-link` 与单实例转交，因此通知进入通知中心后仍可点按〔测〕。以 `Tag`、`Group` 取代，`History.Remove` 撤回。AUMID 由安装包写入开始菜单的快捷方式；从源码运行时没有，此时不发通知并说明。提示音用 `<audio src="ms-winsoundevent:…"/>`，试听用 `PlaySoundW`。
- **Linux**：以 `zbus` 调用 `org.freedesktop.Notifications`，连接须一直保持，否则 GNOME 会收回通知。动作 `default` 为点按正文；收到 `ActivationToken` 后用它激活窗口；以 `replaces_id` 取代，`CloseNotification` 撤回。先查 `GetCapabilities`，不支持按钮时点按通知打开性能页。提示音用 `sound-name`，由服务播放。
- **锁定与空闲**：Windows 用 `WTSRegisterSessionNotification`（启动时查 `WTSINFOEX`）与 `GetLastInputInfo`。Linux 锁定看 logind 的 `LockedHint`，KDE 另看 `org.freedesktop.ScreenSaver.GetActive`；空闲在 GNOME 用 `org.gnome.Mutter.IdleMonitor.GetIdletime`，KDE 的 X11 用 `GetSessionIdleTime`，其他 Wayland 环境首版视为无法得知。
- **降低透明度与高对比度**：Windows 看 `UISettings.AdvancedEffectsEnabled` 与高对比度设置；Linux 看门户的 `contrast`，没有降低透明度这一项。WebKit 没有 `prefers-reduced-transparency`，因此一律由 Rust 判断。
- **桌面应用的图标**：Windows 用 `IShellItemImageFactory`（商店应用用 `AppListEntry.DisplayInfo.GetLogo`）；Linux 解析 `.desktop` 的 `Icon=` 后在 `hicolor` 中查找（不随用户的图标主题），另加 Flatpak 与 Snap 的导出目录，SVG 以 `resvg` 转为 PNG。裁去透明边、缩至 160 像素见方由 `icons/` 统一处理。

### 8.8 用量核心的改动（`core/`）

以下四项不改则 Windows 无法编译、Linux 无法链接，已在契约阶段改好（macOS 上的测试照常通过）；在两个系统上的核对由工作流进行：

| 位置 | 改法 |
| --- | --- |
| `services/session_usage.rs` 的 QoS（约 225–257 行） | 声明与两处调用加 `cfg(target_os = "macos")`。`cargo check` 查不出来，链接时才失败。Windows 的线程不继承优先级：读取调用线程的值再设到工作线程；Linux 的新线程会继承，不必改 |
| `database/mod.rs` 的 `PermissionsExt` | 加 `cfg(unix)` |
| `database/mod.rs` 的 `sqlite_uri` | 先换成正斜杠，再处理前缀：`\\?\C:\x.db` → `file:///C:/x.db`；`\\?\UNC\主机\…` → `file:////主机/…`（四个斜杠）。冒号不转义。涉及 CC Switch、OpenCode、ZCode、MiniMax Code、Antigravity 五处 |
| `services/session_usage_codex.rs` | `Cargo.toml` 补 `[target.'cfg(windows)'.dependencies] windows-sys = { version = "0.61", features = ["Win32_Foundation", "Win32_Storage_FileSystem", "Win32_System_Threading"] }` |

能编译但结果不对的，也已改好：

- `database/mod.rs`：SQLite 的 `'localtime'` 由 C 库换算，glibc 与 UCRT 只在首次使用时读取时区。每次取得查询用的连接、汇总与导入之前以 `tzset` 重新读取，否则运行期间更改时区后，时段与 chrono 得出的起止不符。
- `session_manager/providers/agy.rs` 原先把 Orca 的目录写死为 `Library/Application Support`，现按系统取 `%APPDATA%`、`$XDG_CONFIG_HOME`（或 `~/.config`）。
- `omp_config.rs`：Windows 上不看 `XDG_DATA_HOME`。`pi_config`：接受以 `~\` 开头的路径。
- `config.rs`：替换文件遇 `PermissionDenied` 时稍候重试三次。

供 Rust 直接调用的函数，`ffi.rs` 也调用它们，`catch_unwind` 在这一层：

```rust
pub fn open(db_path: &Path) -> Result<(), String>;
pub fn call(command: &str, args: serde_json::Value) -> Result<serde_json::Value, String>;
```

另有三处容易遗漏：`.cargo/config.toml` 的 `LIBSQLITE3_FLAGS`（缺少时扫描与查询争用全局锁，只变慢、不报错）；`panic = "unwind"`（profile 只认最外层工程）；`rusqlite` 与核心库同为 0.31（两份 `libsqlite3-sys` 不能共存）。

`maintain` 没有与扫描互斥，由 `usage` 保证先后。用量与会话统一只认设置中指定的目录与默认目录，暂不增加对 `CLAUDE_CONFIG_DIR`、`CODEX_HOME` 的用量统计，与原版一致。各工具日志的默认位置沿用 cc-switch 的规则，没有在装有这些工具的 Windows 或 Linux 上核对过。

### 8.9 自动更新（`updates/`）

规则、措辞与原版的 `Sources/Update/` 相同：启动两分钟后首次检查，此后每六小时一次，失败时半小时后再试；`updates.mode` 为 `install`（默认）、`notify`、`off`；自动安装只在没有打开的面板与主窗口、没有已暂停的进程、没有进行中的备份、恢复、导入、重建与添加手机时进行，不满足的每分钟再看一次，等候超过一天的另提醒一次。最小化的主窗口也算打开；没有托盘时除外，此时关闭窗口只是最小化，更新之后仍以最小化恢复（`--minimized`）。手动更新只受已暂停的进程（须确认）与进行中的备份、恢复、导入、重建限制。

同一版本至多自动尝试三次，相隔一小时与十二小时，此后改为提醒，并给出下载页。没有连上服务器的不计入，半小时后再试；下载到一半而中断的计入，否则会不停地从头下载。下载的时限随大小而定，每秒 10 KB 的网络也能完成。自动安装的设置在下载期间与安装之前都再看一次，改变后随即停止；已下载完的留待下次。检查所得的版本存入 `update.json`，重新启动之后据此显示。

**清单**：`https://sakimizuki.accr.cc/web/updates/desktop.json`，为 Tauri 插件的静态格式，各平台另有 `sha256`、`size`、`proof`，顶层另有 `changes`（键为界面语言）。由 `site/updates.py` 写出。

| 安装方式（打包工具写入可执行文件） | 平台键 | 如何更新 |
| --- | --- | --- |
| `.exe`（NSIS，只为当前用户安装） | `windows-x86_64-nsis` | 自动：安装程序不显示窗口，装好后启动应用 |
| `.AppImage` | `linux-x86_64-appimage` | 自动：替换该文件。文件或其所在的文件夹不可写的，只提醒 |
| `.msi` | `windows-x86_64-msi` | 须管理员权限：自动安装时也只提醒，点按“立即更新”后由系统请求授权 |
| `.deb` | `linux-x86_64-deb` | 同上，由 `pkexec` 请求授权 |
| 得不出（由源码构建、以其他方式打包） | — | 只提醒，由下载页取得 |

没有与安装方式相符的一项时，看通用的 `windows-x86_64`、`linux-x86_64`，但文件须是同一种，否则当作没有更新：以 `.exe` 更新由 `.msi` 安装的应用，会装出两份。

**核对**，任何一步不符即停止：

1. 只取自 `sakimizuki.accr.cc`，只用 HTTPS，跳转之后亦然；清单至多 256 KB，安装包不超过清单所写的大小与 300 MB，边收边限制。不存在的地址会转到网页，因此内容不是清单的视为出错，定时检查时不作声。
2. 版本号为三段数字，高于现有的；实际选中的那一项的 `proof` 有效（Ed25519，公钥在 `manifest.rs`）。它把平台键、版本、SHA-256 与大小绑在一起，先于下载核对。
3. 下载之后核对大小、SHA-256 与文件的开头，安装之前对将要安装的内容再核对一次。
4. 插件核对 minisign 签名与其中所写的版本。因此发布时须以 `tauri signer sign --app-version <版本>` 签名，**没有写明版本的一律拒绝**。

插件只用于第 4 项、启动 Windows 的安装程序与以 `dpkg` 安装：它的 `check` 与 `download` 不限制大小，也不核对跳转之后的地址，因此由 `fetch.rs` 取数，再以 `restore_update` 交给它。页面没有插件的任何权限，全部经由 `updates_*` 三个命令。

**安装与退回**：

- 安装之前把原来的程序复制到 `data/update/` 并落盘，在 `update.json` 中记下 `pending`，再以该副本启动守护进程（`--after-update`，`guard.rs`），然后才替换：其后在任何一步中断，都由它使应用重新运行。`.deb` 由 `dpkg` 安装，重新启动时才需要守护，因此装好之后才启动它。
- AppImage 由 `package::place` 替换，不用插件的：新的文件先写在旁边（`.partial`），落盘之后才改名，因此原处总有完整的一份，或旧或新。插件则先移走原来的，再直接写在原处。
- 应用退出之前与平常退出时相同（`Shell::end`：恢复已暂停的进程、停止手机服务）。Windows 上在安装程序启动之前执行，Linux 上在替换之后。用户恰在此时退出的，以用户为准（`Course`）：不再替换，也不重新运行。
- 守护进程等原来的应用退出，Linux 上由它启动新版本，Windows 上由安装程序启动（至多等三分钟，`.msi` 为五分钟；安装程序与新版本都已不在运行的，如用户没有授权，五秒之后不再等，使原来的版本重新运行）。新版本运行十秒、且主线程有应答，才清除 `pending`，守护进程随即离开。
- 新版本两次没有起来的（各等一分钟），或运行五分钟仍未确认的，守护进程结束它的进程，换回原来的程序并启动。换不回的（`.deb`、`.msi` 没有权限，或磁盘已满），直接以留下的一份运行，说明一次并给出下载页；其间不更新，也不登记开机启动。原来的版本启动时看到 `pending`，记下原因。
- 留下的一份占着单实例的登记与数据文件夹，重新安装的程序因此不能自行启动，须由它让出：安装后的程序改变（大小、修改时间，Linux 上另看 ctime）之后，用户再次打开应用时随即换用，否则连续两次所见相同、且到了空闲时换用，做法与装好的 `.deb` 相同，仍有守护。换用后即删去留下的一份；仍不能启动的，回到留下的一份。
- `.deb` 等候授权可能很久，其间有进程被暂停或开始了备份等的，装好之后不随即退出（`ready`），等到空闲或用户确认时再重新启动。
- 应用是否在运行以数据文件夹的锁判断，文件系统不支持加锁的不更新。
- 自动安装之后，以及等到空闲才重新启动的，以 `--background` 启动，不打开窗口；手动更新的照常打开。传给安装程序的参数另行写明，不用插件附上的：其中可能有通知的链接。
- 没有 FUSE 时，AppImage 解开到由内容决定的位置，退出时删去；守护进程与原来的应用内容相同，因此另设 `TMPDIR`，以免被先退出的一方删去。

**测试**：核对、下载、时机、次数、替换与守护都有单元测试，签名以没有窗口的运行时连同插件一起核对。`scripts/update-test.mjs` 在 CI 的两个系统上走完全程：`proof` 不符、内容不符、新版本不能运行时都留在原来的版本，此后换成刚建立的安装包，在后台重新启动。特性 `update-test` 使应用改用环境变量所给的本机地址与临时密钥，发布的构建不含它，脚本也核对这一点。

---

## 9. 依赖版本

取 2026-12-23 时的最新稳定版。前端的版本写死；Rust 写最低版本，由 `Cargo.lock` 固定。两个锁文件已入库：前端按此安装后通过了类型检查、测试与打包；Rust 的各依赖在 macOS 上编译并运行过，另以 `x86_64-pc-windows-msvc` 与 `x86_64-unknown-linux-gnu` 为目标通过了 `cargo clippy`（C 依赖以空的编译器代替，未链接），均不含 OpenSSL 与 aws-lc。

不取最新版的，及其理由：

| 依赖 | 版本 | 理由 |
| --- | --- | --- |
| `@ui-sdk/*` | 0.1.0-beta.13（最新 beta.26） | 与所固定的玻璃源文件配套；接口仍在变 |
| `rusqlite` | 0.31（最新 0.44） | 须与核心库同一份 SQLite |
| `windows` | 0.62（最新 0.101） | 与 Tauri 相同，窗口与 COM 对象才能互传 |
| `zbus` | 5.19（最新 6.8） | 与 `ksni`、单实例、opener 共用一份 |
| `if-addrs` | 0.15（最新 0.16） | 与 `mdns-sd` 共用 |
| `@types/node` | 24.x | 与所用的 Node 一致 |

选用与不选用：

- Tauri 2.13.1、React 19.3.1、TypeScript 7.1.2、Vite 8.4.5、Tailwind CSS 4.3.5（只供玻璃组件）、Vitest 5.1.2。
- 加密一律用 `ring`；`aws-lc-rs` 在 Windows 上另需 C 与汇编工具。rustls 日后去掉 `ring` 时再换。`rcgen` 锁定 0.14.12，其下一版接口不同。
- 类型由 `ts-rs` 12 生成；`tauri-specta` 的 2.x 仍是预发布版。
- 联网用 `ureq` 3.6，只有几处简单请求。`reqwest` 由更新插件带入，不经由它联网（8.9）。
- 不用 `tauri-plugin-notification`（桌面没有按钮）、`tauri-plugin-sql`（会带来第二份 SQLite）、`sysinfo`、`axum`、`webauthn-rs`。

新增依赖的许可证为 MIT、Apache-2.0、BSD、ISC、Unlicense 或 MPL-2.0（Tauri 的间接依赖）；随附的 `LICENSES.txt` 由 `scripts/licenses.py` 汇总（含两个系统的 Rust 依赖与编入页面的 npm 包，CI 核对是否过时），玻璃组件与其中出自 Glisse 的折射另写入 `THIRD-PARTY.md`。

---

## 10. 尚未确定

### 10.1 须在真机上确认，按此次序

1. Windows 11：状态对象的暂停、结束本应用后是否恢复、安全软件的反应。不成立则 Windows 不提供暂停与自动干预。
2. Windows：Claude Code 的 PowerShell 与 Git Bash 命令的参数、环境变量与父子关系；`sessions/<pid>.json` 的 `pidDomain` 与 `procStart`。
3. Windows：由锁文件反查持有者是否可行、耗时多少；Antigravity 是否建立 `presence`。
4. iPhone：能否解析自行应答的名称 → 信任证书 → 登记通行密钥。
5. WebKitGTK（Intel、AMD、NVIDIA 各一）与 WebView2：玻璃的帧间隔。NVIDIA 上常见的 `WEBKIT_DISABLE_DMABUF_RENDERER=1` 会使绘制变慢，此时应落到 `off`。
6. KDE Wayland 的面板定位；GNOME 有无扩展两种情形。
7. Windows：通知中心内的点按，应用已退出时亦然。
8. 内存压力的阈值，尤其是否早于 `systemd-oomd`。
9. 各桌面应用的数据目录、链接协议与安装位置。
10. 由命令打开的图形应用（Blender、GIMP、LibreOffice 等）是否认得出有窗口，GNOME、KDE 的 Wayland 与 X11 各一。
11. 自动更新：`.msi` 与 `.deb` 的授权窗口，取消授权之后应用是否随即重新运行；以留下的一份运行时重新安装，安装的一份能否接替；没有签名的安装程序是否被 SmartScreen 或“智能应用控制”拦下。

1、2、3、8、10 可部分在 CI 中验证，其余需要真实的电脑与手机。

### 10.2 本方案中的取舍，可以更改

- WSL 放到第二阶段。
- Windows 10 只提供查看、提醒与手动结束。
- 液态玻璃在 Linux 上同样默认开启，过慢时自动降档。
- 备份须先选文件夹。
- 手机访问使用随机的固定名称，与原版的主机名不同。

