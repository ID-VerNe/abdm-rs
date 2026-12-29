# abdm-app 文档

> 本文档基于源码静态阅读（`crates/abdm-app/src` 全部 82 个 `.rs` 文件及 `Cargo.toml`、`build.rs`、`resources/`），2026-12-28 按最新源码复核更新。

## 1. crate 职责总览

`abdm-app` 是 workspace 中的最终可执行 crate，产出二进制 **`abdm-rs.exe`**（`[[bin]] name = "abdm-rs"`）。它是 Windows 桌面下载管理器（ABDownloadManager 的 Rust/Windows 移植），职责是：

- 解析 CLI，分发到四种运行模式：**GUI**（默认）、**headless 单次下载**、**Native Messaging 主机**、**集成探测**。
- 组装 `abdm-engine`（DownloadManager）、`abdm-bridge`（浏览器集成 HTTP 服务 + Native Messaging）、`abdm-core`（模型/存储）、`abdm-win`（托盘、任务栏、自启、深链、防休眠等 Windows 能力）与 `eframe`/`egui` GUI。
- 提供 i18n（英/简中）、主题、自动更新检查（GitHub Releases 签名 feed + API 兜底）等应用级功能。

关键依赖：`abdm-core`、`abdm-win`、`abdm-bridge`、`abdm-engine`、`clap`、`eframe`/`egui`/`egui_extras`、`tokio`、`reqwest`、`rfd`（文件选择）、`chrono`、`parking_lot`、`raw-window-handle`。

### 模块清单

| 文件 | 职责 |
|---|---|
| `main.rs` | 入口：解析 CLI、初始化日志、按子命令分发四种运行模式；release 构建声明 `windows_subsystem = "windows"`，CLI 调用先附着父控制台 |
| `cli.rs` | clap 定义：全局参数 + 子命令 + `DownloadArgs` + header 解析 + `is_gui_only_invocation` / `is_native_messaging_run`（判断是否需要附着父控制台） |
| `autostart.rs` | 开机自启动：以 `AppSettings::auto_start_on_boot` 为单一事实源，启动时对账并在保存/应用时同步 HKCU `Run` 项（`abdm-rs.exe --background`） |
| `logging.rs` | 日志初始化：CLI 写控制台（Native Messaging run 仅写 stderr）；release GUI 写 `<data_dir>\logs\abdm-rs.log`（原地滚动保留最近 1000 行，打开时清理旧 `.old`） |
| `backend.rs` | `AppIntegrationBackend`：实现 bridge 的 `IntegrationBackend` trait，直连 DownloadManager/队列/分类与 GUI 事件队列 |
| `power.rs` | 下载完成电源动作协调器 `PowerActionCoordinator`（每任务/全局一次性/队列完成触发、严重度去重升级与 30 秒可取消倒计时状态机） |
| `gui/mod.rs` | `AbdmApp`（eframe::App）：应用状态、初始化、每帧渲染与关闭/退出流程 |
| `gui/state.rs` | 行数据构建、队列与电源事件消费、键盘快捷键、行操作执行、批量启停失败上报与删除 |
| `gui/selection.rs`（+ `tests.rs`） | 主表选择状态机：`SelectionState`（单选、`Ctrl`/`Shift` 点选、跨帧拖拽框选、空白区点击清空、Shift+方向键扩展、可见行裁剪）与 `PointerSelectionInput` |
| `gui/notifications.rs` | 桌面托盘气泡通知调度器 `NotificationDispatcher`（2 秒突发合并、单任务完成点击定位文件 / 其余恢复主窗口、自定义 `.wav` 静音协同） |
| `gui/toolbar.rs` / `gui/sidebar.rs` / `gui/status_bar.rs` | 主界面工具栏（含「全部暂停」「全部恢复」「操作（Actions）」键盘菜单、每主机规则入口）、侧栏（含紧凑 `⋯` 键盘菜单触发器与截断提示气泡）、状态栏（含全局电源动作胶囊、桥接状态胶囊、限速胶囊与错误 Toast 关闭按钮） |
| `gui/download_table/`（`mod.rs` / `row.rs` / `tests.rs`） | 主下载表格：`TableBuilder` 列布局、单元格响应与焦点/悬停提示气泡、跨帧框选与空白区清空、行内动作（含编辑、校验和验证、队列内上移/下移）与回归测试 |
| `gui/delete_confirm.rs` | 批量删除确认 `DeleteConfirmState` 与破坏性操作确认守卫 `ConfirmActionState`（重置下载/删除队列/删除分类），均接入 `ModalFocusHost` 并将初始焦点置于 `Cancel` |
| `gui/add_download_dialog/`（12 个子模块：`mod`/`model`/`state`/`view`/`single_view`/`multi_view`/`wildcard_view`/`batch`/`batch_row`/`build`/`submit`/`tests`） | 独立「添加下载」原生窗口：单链接/多 URL 审阅表（行内分类与目录编辑、单行删除+撤销、共享线程/限速覆盖、结构化 `BatchValidation` 路径冲突提示）/通配符批量生成、列表导入、批量清空撤销、与打开窗口合并浏览器捕获，批量提交走 `add_downloads_batch` |
| `gui/edit_download_dialog/`（`mod`/`state`/`view`/`tests`） | 独立「编辑下载」原生窗口：修改未完成任务的 URL/凭据/头/来源页（严格 `http(s)` 校验）/路径/线程/限速/校验和、浏览器凭据捕获、一键保存为每主机规则 |
| `gui/checksum_dialog/`（`mod`/`state`/`view`/`tests`） | 独立「校验和验证」原生窗口：默认 `Auto` 按每项预期值自动解析算法（兜底 SHA-256）及固定算法模式，对已完成文件异步流式计算 SHA-256/SHA-512/SHA-1/MD5，内联显示 `Computed (<算法>)`，对 `AlgorithmMismatch` 提供琥珀色提示条与一键 `Re-check with <算法>` |
| `gui/per_host_rules_dialog/`（`mod`/`state`/`view`/`tests`） | 模态「每主机下载规则」编辑器：按主机/通配符配置默认凭据、User-Agent、线程数与限速并持久化到 `per_host_settings.json` |
| `gui/power_countdown_dialog.rs` | 独立置顶「电源动作倒计时」原生窗口（30 秒可取消，托盘隐藏时仍可见） |
| `gui/progress_dialog.rs` | 独立下载进度/完成/准备中窗口（含完成后电源动作选择、焦点/悬停可访问路径提示、带图例分段进度条与完成态校验和入口） |
| `gui/settings_dialog/`（`mod.rs` / `about.rs` / `transaction.rs` / `validation.rs`，`tabs/{general,download,network,browser,windows}.rs`） | 设置对话框（6 个 tab：常规（含通知与声音 `.wav` 选择/校验/试听）/下载/网络/浏览器/Windows/关于；固定 tab 栏与 footer + 可滚动内容区） |
| `gui/queue_dialog.rs` / `gui/category_dialog.rs` | 队列（含「设置 / 队列项」双标签页、队列项上移/下移/移除、完成电源动作配置与定时调度）与分类管理 |
| `gui/tray.rs` | 「关闭到托盘」、扩展托盘菜单（显示/剪贴板添加/全部暂停/全部恢复/限速开关/设置/退出，状态同步至 `TrayMenuState`）与托盘通知点击路由 |
| `gui/update_banner.rs` | 更新检查/下载/安装重启的 UI 接线（包含自动重启空闲与电源倒计时保护检查） |
| `gui/widgets/`（`mod.rs` / `buttons.rs` / `modal.rs` / `menus.rs` / `disclosure.rs`） | 共享控件、`RowAction` 枚举、HTTP 配置构建、`ModalFocusHost` 窗口内模态焦点宿主、共享指针/键盘操作菜单构建器、焦点/悬停可访问 `Escape` 可关闭提示气泡（WCAG 2.2 SC 1.4.13） |
| `i18n/` | 编译期字符串目录（en/zh-CN）、locale/语言偏好、格式化器 |
| `theme.rs` | 主题偏好与调色板（Dark/Light/Obsidian/DeepOcean + 跟随系统） |
| `updater.rs` + `updater/`（`feed.rs` / `download.rs` / `engine_job.rs` / `service.rs` / `state.rs` / `types.rs` + `tests.rs` / `p1_tests.rs`） | 签名更新 feed 拉取与校验、GitHub API 兜底、引擎下载复用、调度/节流/持久化状态与静默安装 |
| `view_model.rs` | `RowSummary`、过滤/排序、字节/时间格式化 |
| `headless.rs` | CLI headless 单次下载流程 |
| `native_host.rs` | Native Messaging 主机安装/卸载/运行，以及 Chrome/Edge 官方扩展一键外部注册（HKCU）与状态查询 |
| `build.rs` | Windows 下用 `rc.exe` 把 `resources/app.ico` 与 VERSIONINFO 嵌入 exe |

## 2. 可执行文件与入口分发（main.rs）

`main()` 解析 CLI 后按 `cli.command` 分发：

1. **`native-messaging`**：
   - `install` → `native_host::install_native_messaging`，逐浏览器打印 manifest 安装结果；
   - `uninstall` → `native_host::uninstall_native_messaging`；
   - `run` → 从配置文件（或 `--port` 覆盖）读出集成端口，起多线程 tokio runtime 运行 stdio Native Messaging 主机。
2. **`integration port`**：构造 `BridgeClient`，`check_server()` 探测端口是否存活，存活打印端口号，否则打印 `0`（单线程 runtime）。
3. **`download <URL>`**：多线程 runtime 中执行 `headless::run_headless_download`。
4. **无子命令**：`gui::run_gui(GuiLaunchOptions { minimized, background, initial_add_url, port_override, data_dir })`。

日志：`logging.rs` 按 `--debug` 选择级别，默认 filter 为 `abdm_rs=abdm_engine=abdm_bridge=abdm_win=<level>,warn`（即 `info` 或 `debug`）。

- **控制台窗口**：`main.rs` 顶部对非测试的 release Windows 构建声明 `#![cfg_attr(all(not(debug_assertions), not(test), target_os = "windows"), windows_subsystem = "windows")]`，使 `abdm-rs.exe` 的 PE 子系统为 GUI（2）而不是 console（3），从资源管理器 / 安装器 / 开机启动拉起时不再创建命令行窗口。
- **GUI 日志**：release GUI 无控制台，`init_gui_logging` 写入 `<data_dir>\logs\abdm-rs.log`（无 ANSI 转义、追加写；每次追加超过 1000 行时原地裁剪为最新 1000 行，启动时同样裁剪历史超限文件并清理旧版 `.old`）；主日志文件无法打开时回退到 `<TEMP>\abdm-rs-last-resort.log` 并写入一条 warn 记录失败原因，两者都失败才退化为丢弃输出；debug 构建仍写控制台。
- **日志覆盖范围**：启动/关闭里程碑（版本、数据目录、日志路径、关闭清理）；下载生命周期（添加、starting/started/paused/completed 记 info，failed/重试耗尽/HTTP 与 HLS worker 重试与落盘失败记 warn）；持久化与清理失败（下载项/分片/队列/分类/更新状态、原子重命名重试、旧安装包与 `.engine` 清理）；GUI 交互失败（添加下载、目录创建、队列增删改、移入/移出队列、打开文件/文件夹、设置事务应用及失败回滚、打开设置时的系统查询、更新检查/下载/启动安装器）；存储损坏（下载项/设置/队列/分类/代理配置读取失败或回退默认值）与 Windows 系统代理/PAC 解析失败。正常状态变更（`JobChanged`）与原子重命名瞬时重试记 debug，可能反复触发的探测/空操作仅在 debug 下记录以避免刷屏。
- **CLI 日志**：`init_cli_logging` 写 stdout；`native-messaging run` 强制只写 stderr，保证 stdout 专用于 Native Messaging 的二进制 stdio 帧协议。
- **CLI 附着控制台**：release GUI 子系统进程启动时，若 `cli::is_gui_only_invocation`（内部用 `Cli::try_parse_from` 完整校验参数，而非手写扫描）判定不是纯 GUI 启动且不是 `cli::is_native_messaging_run`（含其他子命令、`--help`/`--version`、未知参数或 `--port=abc` 这类非法值/缺值），先调用 `abdm_win::console::attach_parent_console()`（其内部也会检测重定向的 stdio 句柄并跳过附着）附着父终端，再交给 clap 解析；纯 GUI 启动与 `native-messaging run` 均不附着，避免窗口生命周期受终端影响或破坏 Native Messaging 二进制管道。使用 `args_os()` 避免非 UTF-8 参数触发 panic。

端口回退：`load_configured_port` 用单线程 runtime 从 `FileAppSettingsStorage` 读 `api_port`，读不到回退 `abdm_bridge::DEFAULT_PORT`。

## 3. CLI 全部参数与子命令（cli.rs）

### 全局参数（GUI 模式使用）

| 参数 | 类型 | 说明 |
|---|---|---|
| `--minimized` | bool | 启动即最小化到系统托盘 |
| `--background` | bool | 后台静默启动（同样最小化到托盘） |
| `--add <URL>` | Option\<String\> | 启动时用该 URL 预填「添加下载」对话框 |
| `--port <PORT>` | Option\<u16\> | 覆盖浏览器集成 HTTP 服务端口 |
| `--debug` | bool | 详细 debug 日志 |
| `--data-dir <DIR>` | Option\<PathBuf\> | 覆盖应用数据目录（默认 `%LOCALAPPDATA%\ABDM-rs`） |

### 子命令

**`native-messaging`**（管理或运行浏览器 Native Messaging 主机）：

- `install [--browser <BROWSER>] [--extension-id <ID>]` — 写 manifest 与 Windows HKCU 注册表项。`--browser` 取 `BrowserTarget` 枚举（`all`（默认）/`chrome`/`edge`/`brave`/`opera`/`vivaldi`/`chromium`/`firefox`）；`--extension-id` 为可选 Chromium 扩展 ID（CLI 注释约定 32 位 `[a-p]`，但代码不校验，仅 trim 后规范化为 `chrome-extension://<id>/` 写入 manifest）。
- `uninstall [--browser <BROWSER>]` — 移除 manifest 与注册表项。
- `run` — 运行 Chrome Native Messaging stdio 主机（由浏览器调用）。

**`integration`**（检查浏览器 HTTP 集成服务）：

- `port [--port <PORT>]` — 打印当前集成的 HTTP 服务端口（不可达打印 `0`）；`--port` 缺省用配置端口。

**`download <URL>`**（headless 直接下载，见 §8）：

| 参数 | 说明 |
|---|---|
| `<URL>`（位置参数） | 要下载的 HTTP/HTTPS/M3U8 地址 |
| `-o, --output-dir <DIR>` | 输出目录（默认用户 Downloads 文件夹） |
| `-n, --name <FILENAME>` | 覆盖输出文件名 |
| `-t, --threads <N>` | 并行连接/线程数 |
| `-H, --header <HEADER>` | 自定义 HTTP 头，`"Key: Value"` 格式，可重复；`parse_header_arg` 同时支持 `Key=Value` |
| `--referer <URL>` | Referer / 下载来源页 |
| `--speed-limit <BYTES_PER_SEC>` | 限速（字节/秒，0 = 不限速） |

## 4. egui GUI 结构（gui/）

### 启动与初始化

`run_gui` 在创建 Tokio runtime 和窗口**之前**先做单实例检查（按数据目录区分：默认数据目录使用历史名 `ABDM-rs-SingleInstance` / 唤醒事件 `ABDM-rs-Wake`，`--data-dir` 指向自定义目录时追加路径哈希后缀，允许多套数据目录并行）：

- 获取互斥量成功：立即创建命名唤醒事件并启动唤醒监听线程（`abdm-win::single_instance::WakeEvent/WakeListener`），随后建多线程 tokio runtime，`eframe::run_native` 起主窗口（标题 `ABDM-rs`，默认 1160×700，最小 820×500，内嵌 `resources/icon.png` 作为窗口图标；`persist_window: false` 防止托盘最小化时保存 0 尺寸窗口几何）。
- 互斥量已被占用：**不再启动第二个进程、runtime、引擎或 bridge**，直接返回退出码 0：
  - 普通启动：`AllowSetForegroundWindow(ASFW_ANY)` 后通过 `SetEvent` 唤醒已有实例；已有实例监听线程置 `wake_pending` + `request_repaint`，在 `update` 中调用 `restore_main_window`（恢复任务栏按钮、取消最小化、`focus_window` 前台显示），实现「再次双击只唤醒已有窗口」；
  - `--minimized` / `--background` 启动：静默退出，不弹出已有窗口（适合开机自启/安装器重复触发场景）。

`AbdmApp::new` 依次完成：

1. Windows 字体配置、启动唤醒事件监听回调；
2. 存储：`StoragePaths`（`--data-dir` 覆盖），加载 `FileAppSettingsStorage`/`FileCategoryStorage`/`FileProxyStorage`（均基于 `TransactionalFileSaver` 原子写；缺失 `proxy.json` 或加载失败时回退 `ProxyData::install_default()`，即全新安装默认 `UseSystem`，已保存的代理模式原样保留）；分类不存在时落盘 `default_categories`；加载设置后调用 `autostart::reconcile(settings.auto_start_on_boot)` 对齐 HKCU `Run` 项（默认 `auto_start_on_boot=true`，修复便携版移动后的路径、清除旧构建遗留项）；
3. `init_engine`：由 `AppSettings`/`ProxyData` 构建 `HttpClientConfig` 与 `DownloadSettings`，创建并 `boot` `DownloadManager`，启动 `DownloadMonitor`（350ms 刷新周期）；
4. 构建 `UiEventQueue`（repaint 回调接到 egui ctx）、队列启动通道 `mpsc`、`active_bridge_port: AtomicU16`、`AppIntegrationBackend`（注入分类映射、分类存储、队列启动发送端）；
5. 主题/语言解析（见 §6）；
6. 若 `settings.api_enabled` 则启动 bridge HTTP 服务（§7）；若 `check_updates_on_startup` 则后台检查更新（§5）；`--add` URL 直接打开添加对话框；`--minimized/--background` 最小化并预备隐藏到托盘。

### 每帧流程（eframe::App::update）

取主窗口 HWND → 确保托盘图标 → 给所有原生对话框窗口同步应用图标（`abdm_win::window_icon`）→ 处理托盘命令 → 拦截关闭请求 → 同步托盘隐藏状态 → 处理 `wake_pending`（二次启动唤醒，恢复并前台显示主窗口）→ 取 monitor 快照 → 处理 bridge 入站事件 → 队列调度 tick → 防休眠守卫更新 → 构建 `RowSummary` 行 → 快捷键 → 依次渲染工具栏、状态栏、侧栏、下载表格、各对话框。有活动下载或添加对话框需要快速刷新时以 120ms 间隔重绘，否则 750ms。

### 主界面区块

- **工具栏（toolbar.rs，顶部 50px）**：应用标题、「添加 URL」（悬停提示 Ctrl+N）、恢复/暂停/删除（支持当前多选，按钮文案和可用态随选择数量变化）、**全部暂停（Pause All）**与**全部恢复（Resume All）**、键盘可访问的**操作（Actions）**菜单按钮（与行右键菜单共用 `gui/widgets/menus.rs` 构建器）、移入队列/移出队列、每主机规则入口、搜索框（Ctrl+F 聚焦）、设置按钮。
- **侧栏（sidebar.rs，左侧 220px，可调 175–320）**：下载分区（全部/下载中/已完成/已暂停/出错，带计数）、队列分区（列表 + 新建/管理队列、启动/停止队列）、分类分区（新建/编辑/删除分类）。队列与分类条目旁提供紧凑 `⋯` 键盘可聚焦菜单触发器（与右键菜单共用构建器），截断标签附带焦点/悬停可访问提示气泡。选择项映射为 `SidebarFilter`。
- **无障碍与模态焦点捕获（`gui/widgets/{modal,menus,disclosure}.rs`）**：
  - 6 个窗口内模态对话框（`DeleteConfirm`、`ConfirmAction`、`CategoryDialog`、`QueueDialog`、`SettingsDialog`、`PerHostRulesDialog`）统一接入 `ModalFocusHost` / `show_modal_window`：任一模态打开时禁用背景面板（工具栏/状态栏/侧栏/主表），将 `Tab`/`Shift+Tab` 严格限制在模态内，打开时记录前焦点并设置安全初始焦点（破坏性确认对话框默认聚焦 `Cancel`），关闭时恢复原焦点。
  - `focus_hover_disclosure` / `dismiss_active_disclosure_on_escape`（WCAG 2.2 SC 1.4.13）用于表格截断单元格、侧栏截断标签、分段进度条、进度窗口路径/名称/链接以及设置 → 浏览器诊断信息：键盘聚焦或指针悬停均可展开，悬停弹出层时保持可见，按 `Escape` 关闭且不移动键盘焦点。
- **纯文本交互原则**：前端所有状态、按钮、表头排序标记、空状态、队列运行标记、警告与提示均使用纯文本（含英文/中文文案），不使用 emoji、图标字形或装饰符号；例如状态徽章只显示状态文字加语义色背景与不透明边框，排序表头显示“(ascending)/(descending)”或“（升序）/（降序）”，侧栏运行队列显示“运行中/Running”文字，搜索清除按钮显示“清除/Clear”。
- **按钮光学对齐**：所有统一按钮（`styled_button`、`sort_header_button`）、原生工具栏/右键菜单按钮与 `menu_button`、`ComboBox` 触发与可选项、状态徽章和侧栏项，都通过 `widgets::buttons::optical_button_text` / `optical_galley` 按真实字体 cap-height 中点垂直居中（Apple HIG optical alignment #3/#7）。该 helper 只按物理像素整体平移已栅格化字形与 mesh，不改变逻辑 galley 尺寸，因此按钮高度、内边距、圆角、命中区域、焦点环、无障碍文本和纯文本化行为均保持不变；单测覆盖 Segoe UI 13.5/11.5、中文与等宽字体在 1.0/1.25/1.5/2.0 缩放下的残余偏移（≤0.5px）及按钮高度不变。
- **下载表格（download_table/）**：`egui_extras::TableBuilder`，列为名称/大小/进度/速度/剩余时间/状态/添加时间/分类（带列宽预算常量，默认窗口 1160 宽），表头可排序（`SortColumn` × `SortOrder`）。选中队列过滤时默认按自然队列顺序展示（`RowSummary::queue_position` + `RowsCache.explicit_sort`），直到显式点击列头切换排序。全局主题在各样式槽关闭静态文本选中（`interaction.selectable_labels = false`，可编辑 `TextEdit` 不受影响），表格行内 `Label` 也显式关闭文本选择避免吞掉点击，表格与横向 `ScrollArea` 关闭 `drag_to_scroll`；鼠标点选只更新选择，不再滚动定位到该行；点击结果表空白画布区域会清空当前选择。`selection.rs` 的 `SelectionState` 接入跨帧指针输入（拖拽超过 5 px 启动框选，`other_drag_active` 避开列宽拖拽），支持 `Ctrl`+点击切换单行、`Shift`+点击从锚点选中可见连续区间、`Ctrl+Shift`+点击把该区间追加到现有选择、`Shift+↑/↓` 从锚点扩展、`Ctrl+A` 全选可见行与 `Esc` 清空；普通拖拽框选替换选择，按住 `Ctrl`/`Shift` 拖拽则把命中行并入原有选择，结果限制在当前可见行集合内。行内动作产生 `RowAction`（打开进度窗、恢复/暂停、编辑下载、验证校验和、打开文件、在文件夹中显示、复制链接、队列内上移/下移 `MoveInQueue`、重置、请求删除）；底部内联的 `DeleteConfirmState` 可一次确认多个删除目标（`targets: Vec<DeleteTarget>`），并可统一勾选「同时删除本地文件」。
- **状态栏（status_bar.rs，底部 32px）**：总速度、活动任务数、条目数、Toast 消息区（Info/Success 显示 4 秒，Error 显示 10 秒并带手动关闭 `×` 按钮）；右侧从左到右依次为：全局一次性电源动作胶囊（点击弹出 `None`/`Shutdown`/`Sleep`/`Hibernate` 菜单，不持久化）、bridge 状态胶囊（在线显示监听端口，离线显示「桥接未启动」，点击打开设置的 Browser tab）、全局限速徽章（点击在 Disabled/Enabled 间切换并立即生效，持久化）。

### 对话框/独立窗口

- **添加下载对话框（`add_download_dialog/`）**：独立原生窗口（单链接模式默认 620×455，多链接模式默认 840×580，最小 500×360）。支持三种模式：
  - **单链接模式**：URL 输入 + 探测（probe）结果、文件名、保存文件夹（`rfd` 选择）、分类/队列、线程数（`1..=32`）、可展开的「高级」区（HTTP 头、下载来源页、限速 `0..=1_000_000` 附 `0 = unlimited` 提示、重复策略、可选预期校验和），支持 HLS 标记；
  - **多链接审阅表（Multi）**：支持批量预填、从文本/剪贴板/文件导入 URL 列表、逐行勾选与**行内编辑分类（`ComboBox`，同步联动未手动修改的目录）与目录（`TextEdit` + 浏览按钮）**、单行移除（`×`）并提供**单行撤销（`removed_row_backup`）**、批量清空后提供**一键撤销（Undo）**；共用单链接模式的线程数与限速覆盖控件（未编辑时保持 `None` 以继承每主机规则与全局默认）；内置结构化 `BatchValidation` 高亮非法 URL/空目录（阻断提交）并检测选中行间的目标路径碰撞（给出当前 `OnDuplicateStrategy` 行为的预警横幅但不阻断提交）；
  - **通配符生成器（Wildcard）**：按数字/字母范围展开序列 URL 并导入批量列表；
  - **浏览器捕获合并**：当添加对话框已打开时收到新的浏览器捕获，直接将新条目合并进当前打开窗口，同时保留用户已编辑的保存目录、队列、分类、线程与高级选项。单条提交走 `DownloadManager::add_download`，批量提交走 `DownloadManager::add_downloads_batch`（并在批尾一次性合并持久化 `category_storage.set_categories`），可选立即开始/加入队列/暂停添加，并准确汇总批量启动失败或排队等待结果。
- **编辑下载对话框（`edit_download_dialog/`）**：独立原生窗口（默认 620×500，最小 480×380），用于编辑未完成下载的 URL、HTTP 头、Basic 认证凭据、User-Agent、下载来源页（仅接受合法 `http://`/`https://` 且无控制字符的 URL）、保存目录/文件名、线程数、限速与预期校验和，支持重新探测、接收浏览器凭据捕获以及一键「保存为每主机规则」，提供「保存」与「保存并继续」。
- **校验和验证窗口（`checksum_dialog/`）**：独立原生窗口（默认 680×480，最小 520×340），支持 `ChecksumAlgorithmMode::Auto`（默认，按每项预期校验和自动解析算法并兜底 SHA-256，适配混合批量校验）与固定算法（SHA-256 / SHA-512 / SHA-1 / MD5）异步流式哈希计算（带进度与取消），自动加载任务已保存的 `file_checksum`，摘要行内联展示 `Computed (<算法>)`，支持即时输入/粘贴预期摘要比对与复制结果；非法/不完整预期输入不再误判为 `DoesNotMatch`，预期算法与计算算法不一致时进入 `AlgorithmMismatch` 琥珀色警告态并提供一键 `Re-check with <算法>`（仅重算该项）。
- **每主机下载规则编辑器（`per_host_rules_dialog/`）**：模态对话框，可从工具栏、设置 → 网络或编辑下载对话框打开；按精确主机名或 `*` 通配符配置默认认证凭据、User-Agent、线程数与限速，校验重复主机与非法数值，原子保存到 `per_host_settings.json` 并立即同步至 `DownloadManager`。
- **电源动作倒计时窗口（`power_countdown_dialog.rs`）**：独立置顶原生窗口（默认 450×230，含警告时 450×285，最小 380×210），在单任务/队列/全部下载完成触发 `Shutdown`/`Sleep`/`Hibernate` 时启动 30 秒可取消倒计时（主窗口隐藏在托盘时仍可见），提供「立即执行」与「取消」；到期前先释放防休眠守卫并刷盘/调用 `prepare_for_sleep` 再执行系统电源动作。倒计时期间自动更新的「空闲自动重启」会被阻止。
- **进度窗口（progress_dialog.rs）**：每个活动下载可开独立进度窗口（默认 600×460），显示状态、已下载/总大小、速度、ETA/已用时长、断点续传支持、保存路径、错误信息与修复提示、带本地化内联状态图例与提示气泡的分段（part）进度条以及单任务完成后电源动作选择；完成后切换为完成视图（500×240，含校验和验证入口），准备中为紧凑窗口（380×140）；多窗口级联定位。
- **设置对话框（settings_dialog/，模态，默认 700×500）**：6 个 tab（General/Download/Network/Browser/Windows/About），顶部 tab 栏与底部 footer 固定、中间内容区滚动；tab、footer 按钮与状态徽章统一使用 28px 控件高度和 6px 圆角；每个编辑 tab 用分组标题按「高频/基础 → 低频/高级 → 危险项」排序——
  - **常规（General）**：外观与语言（界面语言、外观主题）→ 保存位置（所有分类的根前缀，修改后同步把旧根目录下的分类路径重定位到新根目录；支持以 `$DOWNLOAD` 表示系统默认下载目录、`$HOME` 表示当前用户主目录的可移植路径，新安装默认 `$DOWNLOAD/ABDM`，界面与配置保存 `$DOWNLOAD/...`/`$HOME/...` 模板、运行时在文件系统边界展开，启动时自动归一化旧绝对路径；启动时按默认分类子目录名通配推断旧根目录并迁移，不依赖固定的 `...\Downloads\ABDM` 路径；未命中分类时直接保存到该目录）→ 启动（开机自动启动，仅 Windows；勾选后随保存/应用同步 HKCU Run，取消不会残留注册表项）→ 下载显示（开始下载时打开进度窗口、用平均速度计算剩余时间）→ **通知与声音（Notifications & Sound）**（下载完成/出错通知与声音开关、自定义 `.wav` 音频文件选择、路径校验 `SoundValidationErrors` / `is_valid_sound_path` 与「试听（Test）」按钮）→ 软件更新（当前版本 + 检查更新按钮、启动时检查更新、检查间隔 1–168 小时默认 6、自动下载更新、后台自动下载节流间隔 1–720 小时默认 24、空闲时自动重启并安装默认关闭）；
  - **下载（Download）**：并发与分片（最大同时下载数、单任务默认线程数、动态拆分分片）→ 文件处理（NTFS 稀疏文件、`.incomplete` 后缀）→ 删除（删除任务默认同时删本地文件）；
  - **网络（Network）**：代理（直连/系统/手动/PAC，全新安装默认「使用 Windows 系统代理」；手动时展开 HTTP/SOCKS5 类型、主机端口、可选认证、以空白分隔的排除 URL 模式；PAC 填 http/https 脚本 URL；系统模式检测到 AutoConfigURL 时给出提示；校验错误就近显示在代理区下方）→ 速度与容错（全局限速、最大重试次数、超时时间）→ 高级（User-Agent、忽略 SSL 证书错误并带警告）；
  - **浏览器（Browser）**：本地 HTTP 桥接（启用 + 监听状态、HTTP 端口，仅监听 `127.0.0.1` 且不做鉴权，附一行说明）→ 浏览器扩展（推荐的一键流程：`一键安装 Chrome 扩展` / `一键安装 Edge 扩展` 在不提权的情况下注册原生消息宿主，并写入 HKCU 外部扩展注册 `HKCU\SOFTWARE\{Google\Chrome,Microsoft\Edge}\Extensions\bbobopahenonfdgjgaleledndnnfhooj` 的 `update_url=https://clients2.google.com/service/update2/crx`，由浏览器自动从 Chrome 应用商店拉取原版扩展并弹出“启用扩展程序”确认；不写入企业策略、不把浏览器标记为受管理；`打开 Chrome 应用商店` 作为兜底；`移除扩展安装注册` 仅删除指向该商店地址的外部注册项（按钮悬停提示会说明：若扩展是通过该注册安装的，浏览器下次启动可能一并移除它）；下方展示 Chrome/Edge 扩展注册状态）→ 原生消息宿主（高级：额外扩展 ID、Chrome/Edge/全部注册、全部注销、结果横幅、manifest 状态查询）；额外扩展 ID 仅被原生宿主注册使用，因此与注册按钮放在同一分组；
  - **Windows**：Windows 系统集成——`abdm://` 深链协议注册/注销（`abdm_win::deeplink`）；
  - **关于（About，只读）**：当前版本、GitHub 仓库与 issue 链接、日志目录快捷入口、作者/上游署名与 Apache-2.0 许可；footer 仅保留 `Close`。
  `SettingsTab` 提交/校验/事务逻辑分在 `settings_dialog/{mod,transaction,validation,about}.rs` 与 `tabs/` 下各 tab 文件。草稿式编辑（`SettingsDraft`，校验逻辑在 `settings_dialog/validation.rs`），有脏检查与就近显示的表单校验：默认目录（最近已存在祖先必须是目录，对齐 Kotlin `FileUtils.canWriteInThisFolder`）、手动代理（非空/裸主机格式/端口 1..65535，拒绝 `http://` 前缀与裸 IPv6）、PAC URL（仅 http/https 且不能嵌入凭据）、全局限速（启用时至少 1 KB/s）；任一错误会禁用保存/应用并在对应控件下方显示。更新检查/节流小时数由控件 `DragValue` 限制在各自范围内。`apply_settings_draft` 分步执行：先纯校验 + `HttpDownloaderClient::validate_config`（进而调用 `ProxyResolver::validate` 并预解析手动代理 URL），再同步开机自启动、原子保存 `settings.json`/`proxy.json`、更新活客户端与代理解析缓存；任一步失败会回滚已做副作用并在页脚提示，不再把保存失败误报为成功。`Apply` 保存但保持窗口打开，`Save` 保存并关闭，`Cancel`/`Esc`/关闭窗口丢弃草稿；开机自启动走同一草稿语义。若新端口无法绑定，已保存的设置保留，但对话框保持打开并提示换端口重试。
- **队列对话框（queue_dialog.rs）**：队列列表、新建队列；右侧采用「设置 / 队列项（Items）」标签页切换——「设置」编辑名称/最大并发/队列空时自动停止/完成后电源动作（`None`/`Shutdown`/`Sleep`/`Hibernate`）/定时启停（起止时间 + 星期勾选），「队列项」按队列顺序展示任务并支持**上移（Move Up）**、**下移（Move Down）**、**移除（Remove）**及失效 ID 兜底显示；主队列（Main）不可删除。
- **分类对话框（category_dialog.rs）**：新建/编辑分类：名称、扩展名 CSV、URL 模式 CSV、是否使用独立路径及路径选择。
- **删除确认与破坏性操作守卫（delete_confirm.rs）**：`DeleteConfirmState { targets: Vec<DeleteTarget>, also_delete_file }` 支持单选与多选批量删除，默认是否勾选「同时删除本地文件」读取 `delete_local_file_by_default`，但仅对已完成的下载目标显示/生效；`ConfirmActionState` 为**重置下载**、**删除队列**、**删除分类**提供二次确认与影响说明，防止误触丢失进度或配置。
- **Toast**：Info/Success（4 秒）/Error（10 秒，带 `×` 按钮）三类短时提示；异步任务结果经 `UiIncomingEvent` 投递并由 `i18n` 本地化格式化，批量启动失败会明确上报。

### 系统托盘、桌面通知与音频（tray.rs / notifications.rs）

关闭主窗口默认**不退出**：拦截 close 请求 → 最小化窗口 → 移除任务栏按钮 → 首次弹一次气泡提示（本地化文案）；托盘右键菜单提供「显示主窗口」「从剪贴板添加」「全部暂停」「全部恢复」「限速开关」「设置」「退出」，启用/勾选状态通过 `TrayMenuState` 实时同步；再次从外部启动程序会通过命名唤醒事件触发现有实例恢复主窗口并调用 `focus_window` 唤起前台。下载完成与出错事件经 `NotificationDispatcher`（2 秒突发合并）派发托盘气球通知并结合 `abdm_win::audio::play_notification_sound` 异步播放自定义 `.wav` 或系统提示音（自播音频时向气球传 `NIIF_NOSOUND` 避免双重发声）；点击气球通知按 `TrayNotificationTarget` 路由（单任务完成打开资源管理器定位文件 `RevealFile`，合并/错误通知恢复主窗口 `RestoreWindow`）。仅托盘 Exit 或更新器重启时 `allow_close = true` 放行真正退出。退出时 `perform_shutdown`：丢弃托盘图标、停 bridge、停 monitor、`manager.shutdown()`、释放防休眠；字段析构顺序保证先关闭唤醒事件监听线程、再释放单实例互斥量。

### 快捷键与主表选择（state.rs / selection.rs / download_table/）

- **全局 / 模态守卫**：`Esc` 优先关闭活动的焦点/悬停提示气泡（不移动焦点）或打开的弹出菜单，其次按优先级关闭最上层窗口内模态对话框（每主机规则 → 删除确认 → 破坏性操作确认 → 分类 → 队列 → 设置）并恢复关闭前焦点，随后才是清空搜索/清空行选择（添加/编辑/校验和/电源倒计时为独立原生视口，各自响应窗口关闭）。无窗口内模态打开时，`Ctrl+N` 打开添加对话框、`Ctrl+F` 聚焦搜索。
- **无模态、无弹出菜单且不在输入框中时**：`↑/↓` 移动单选，`Shift+↑/↓` 从锚点扩展连续选择，`Ctrl+A` 全选当前可见行，`Shift+F10` 打开当前聚焦侧栏项菜单或选中下载行的 `Actions` 菜单，`Enter`（无控件获焦时）打开已完成文件或进度窗口，`Space`（无控件获焦时）批量暂停/恢复所有选中项，`Ctrl+E` 编辑选中未完成下载，`Ctrl+C` 复制链接，`Ctrl+O` 打开所在目录，`Delete` 为所有选中项打开删除确认；`Ctrl`+鼠标点击切换单行，`Shift`+点击选择锚点区间，`Ctrl+Shift`+点击追加区间；点击表格空白结果区清空选择；按住主键拖拽超过 5 px 画框批量选中与框相交的可见行（按住 `Ctrl`/`Shift` 时追加到原选择，避开表头列宽拖拽手柄）。

### 队列调度

定时队列调度与队列并发执行已下沉至 `abdm-engine` 的后台 Tokio `QueueScheduler`（通过 `manager.start_queue` / `stop_queue` / `is_queue_running` / `subscribe_queue_events` 交互），主窗口最小化到托盘时仍由后台独立驱动；GUI 消费 `QueueEvent`（如 `OnQueueBecomesEmpty`、`QueueEndTimeReached`）以衔接队列完成后的电源动作倒计时与界面刷新。

### 主题（theme.rs）

`ThemePreference`（system/dark/light/obsidian/deep_ocean，持久化到 `AppSettings.theme`，含旧值兼容解析）→ `AppThemeKind` → `ThemePalette`（各控件颜色 token），`apply_theme` 应用到 egui `Visuals`；统一 6px 控件圆角、8px 容器圆角；另负责 Windows 字体配置。4 套主题均通过内置 WCAG 2.2 AA 文本（`>= 4.5:1`，含 About 链接使用 `primary_variant`）与非文本（`>= 3.0:1`，含 `control_border`、不透明状态徽章边框、`neutral_bg` 轨道上的进度条与分段条填充、不透明 `muted` 空闲段）对比度单测。

## 5. 自动更新（updater.rs + updater/ + gui/update_banner.rs）

- **版本**：`current_version()` 取编译期 `ABDM_RELEASE_VERSION`（发布流水线注入的时间戳版本，如 `2026.1222.201635`），本地构建回退 `CARGO_PKG_VERSION`。`Version` 为三段 u64，零填充使 `Ord` 与时间顺序一致，兼容时间戳版与传统 `x.y.z`。
- **签名 feed 与兜底（feed.rs）**：优先请求 `https://github.com/ID-VerNe/abdm-rs/releases/latest/download/update.json`，用内置 Ed25519 公钥验签并核对清单中的安装包 SHA-256 与签名 `SHA256SUMS` 一致；仅当 manifest 不可用（网络错误/404）才回退 GitHub API，回退路径仍必须下载并验证 `SHA256SUMS` + `SHA256SUMS.sig` 后才信任安装包哈希。签名或校验失败直接中止检查，不会静默回退。版本严格新于当前版本才视为有更新；资产优先选文件名含 `setup` 的 `.exe`（Inno Setup 安装包），其次任意 `.exe`；资产名经 `sanitize_asset_name` 过滤为单段安全名（阻断路径穿越）；发布页 `html_url` 经 `validate_release_html_url` 严格限定为 `https://github.com/ID-VerNe/abdm-rs/...`（非法时回退到 `UpdateEndpoints::default().releases_page`）。
- **状态机（types.rs / state.rs）**：`UpdateState = Idle / Checking / UpToDate / Available(info) / Downloading{downloaded,total} / Ready{installer} / Failed(err)`，经共享状态在 UI 与后台任务间同步，每次变更 `request_repaint`。`update-state.json`（`%LOCALAPPDATA%\ABDM-rs\`）持久化上次检查/下载时间、忽略版本与失败重试时刻。
- **引擎下载（download.rs / engine_job.rs）**：复用 `abdm-engine` 的 `HttpDownloadJob`（多连接 Range 分段、动态拆分、引擎重试/退避、持久化分片于 `updates/.engine`，并沿用应用下载设置中的线程数、重试次数、稀疏分配与全局限速）；要求签名清单同时给出下载 URL 与 SHA-256，复用已校验的现有安装包，先写 `<asset>.part`，校验文件大小与 SHA-256 后再重命名到 `%LOCALAPPDATA%\ABDM-rs\updates\`，随后清理引擎 job 元数据。进度上报按约 120ms 节流。
- **代理一致**：feed 检查与安装包下载复用与下载管理器相同的 `HttpDownloaderClient`（`Direct` 走 `.no_proxy()`）；`UseSystem` 每次新解析动态读取当前 Windows 系统代理（不缓存系统代理结果），保存/应用代理设置会更新客户端并清空共享 `ProxyResolver` 的 PAC 结果缓存。
- **调度、节流与清理（service.rs / state.rs）**：启用「启动时检查更新」时，启动约 8 秒后首次检查，之后按设置的检查间隔（默认 6 小时，范围 1–168）周期检查；后台自动下载受节流间隔限制（默认 24 小时，范围 1–720），手动检查与手动重试绕过节流。下载失败安排 30 分钟后自动重试一次。忽略某版本后在 72 小时内不再提示该版本。启动时及暂存后清理旧 `.part`、过期引擎元数据与不新于当前版本的安装包，但保留刚暂存的新安装包。
- **UI 接线（update_banner.rs）**：横幅展示大小、下载进度/字节/速度、简短 release notes 与失败时的重试按钮；手动「下载」立即触发下载；「重启并安装」放行窗口关闭并拉起安装器；无安装包资产时回退打开 GitHub Release 页面。设置 → General 提供「自动下载更新」「空闲时自动重启并安装」（默认关）及检查/节流小时数；自动重启仅在一次会话内触发一次，且要求更新已 `Ready`、无活动下载、无进行中的电源倒计时，且无任何设置/添加/编辑/校验和/每主机规则/队列/分类/删除/确认对话框打开。
- **安装（updater.rs）**：`launch_installer` 以 Inno Setup 静默参数启动（`/VERYSILENT /SP- /CLOSEAPPLICATIONS /RESTARTAPPLICATIONS /NORESTART`，`CREATE_NO_WINDOW`），仅 Windows 支持。

## 6. i18n 机制（i18n/）

- **编译期目录**：`Strings`（catalog.rs）是 `const` 结构体，除 `locale` 外分 20 组字符串字段（common/toolbar/sidebar/table/status_bar/empty/add_dialog/edit_dialog/progress/checksum/settings/queue/category/per_host_rules/delete_confirm/update/about/toast/tray/power）；`en.rs` 与 `zh_cn.rs` 各自完整实现 `EN`/`ZH_CN`，漏字段即编译失败，配合 mod.rs 的测试逐字段断言非空，保证零缺键。
- **两层解析**：`LanguagePref`（system/en/zh-CN，持久化到 `AppSettings.language`，`from_option` 宽松解析各种 BCP-47 变体）+ `Locale`（En/ZhCn，最终 UI 语言）。`System` 偏好按 `abdm_win::appearance::system_locale()` 的 OS 区域解析：zh/zh-CN/zh-SG/zh-Hans* → 简中，其余 → 英文。`get(locale)` 返回 `&'static Strings`。
- **格式化器（format.rs）**：带参数的本地化消息（如 `fmt_bridge_listening(port)`、`fmt_update_downloading(pct)` 等），按 locale 分支生成，避免手工拼接。
- **动态切换**：设置中改语言 → `apply_language_pref` 重解析 locale、刷新 `strings` 引用、更新托盘文案，并持久化。
- 数字/时间格式化（`format_bytes`、`format_speed`、`format_duration_secs`、`format_elapsed_ms`、`format_timestamp_ms`）在 `view_model.rs`，与 locale 无关的部分保持统一（IEC 单位 `12.34 MB`）；剩余时间与已用时间在所有语言下都使用 `MM:SS`/`HH:MM:SS` 时钟格式（如 `02:15`、`01:05:00`）。

## 7. 与 abdm-bridge 的接线（backend.rs + gui/mod.rs）

**HTTP 集成服务**：GUI 启动时若 `api_enabled`，以 `settings.api_port`（`--port` 可覆盖）构建 `IntegrationSettings::new(port)`（仅监听 `127.0.0.1`，外层挂载 `host_and_origin_guard` 做回环 `Host`+端口与 `Origin` 校验，桌面端默认不启用 `api_token`），`IntegrationServer::new(backend, settings).start()` 起服务；实际绑定端口写入 `active_bridge_port`（状态栏胶囊与 `get_integration_port` 都读它），失败置 0 并 toast 报错。设置里改端口会 stop+start 重建。

**`AppIntegrationBackend`** 实现 bridge 的 `IntegrationBackend` trait：

- `add_download_ui(AddDownloadsFromIntegration)`：先按 `request_id` 用 `RequestDeduplicator` 去重，并在桥接入站边界过滤非法 `download_page`（仅保留合法 `http://`/`https://` 且无控制字符的 URL）；`silent_add` 时通过 `DownloadManager::add_downloads_batch` 静默批量建任务（合并持久化分类一次，可选 `silent_start`）并推 `StatusMessage`；否则把每个 item 转成 `AddDownloadPrefill`，向 GUI 推 `OpenAddDialog` + `FocusWindow` 事件。
- `add_download_headless(NewDownloadTask)`：无 UI 路径，按任务参数建任务（folder/name/queue_id/category_id 覆盖，同样校验 `download_page`），可选立即启动或启动队列。
- `list_queues`、`ping`、`focus_window`、`get_integration_port`：直接转发到 manager 或共享状态。
- 建任务统一走 `create_download_from_prefill` / 批量构造路径：解析文件名（建议名 → URL 提取 → `download.bin`，Windows 文件名净化）、分类（显式指定或 `auto_categorize` 按扩展名/URL 自动归类）、目录（显式 → 分类路径 → 默认目录），重复策略 `AddNumber`，context 标记 `added_by = "browser_bridge"`，同步维护 `item_categories` 映射与分类 `items` 并持久化分类文件。

**线程模型**：bridge 服务运行在 tokio 线程，GUI 在 eframe 线程；跨线程只经 `UiEventQueue`（`Mutex<VecDeque<UiIncomingEvent>>` + repaint 回调）单向投递 `OpenAddDialog`、`FocusWindow`、`StatusMessage`、`DownloadCompleted`（携带 `folder`）、`DownloadError`、`RefreshSnapshot` 等事件，GUI 每帧 `drain()` 消费，避免锁跨 UI。

**Native Messaging 路径**（native_host.rs）：安装时先写 `abdm-rs-native-host.cmd` 包装脚本（内容即调用 `abdm-rs.exe native-messaging run`），manifest 的 `path` 指向该包装；卸载后若无任何 manifest 引用则删除包装。`run` 子命令由浏览器拉起，用 `BridgeClient(port)` + `HttpBackendAdapter` 适配到与 GUI 相同的 `IntegrationBackend`，`run_stdio()` 进入 stdio 帧循环——即浏览器扩展的消息最终也落到同一个 `AppIntegrationBackend`。一键安装扩展复用同一原生宿主注册，并额外写入 `abdm-bridge`（`native_messaging::extension_install`）维护的 HKCU 外部扩展注册（`update_url` 指向 Chrome Web Store）；Chrome/Edge 启动或监听注册表变化后会用商店地址提交官方扩展并提示用户启用，注册状态可在设置页查询/移除。

## 8. headless 模式（headless.rs）

`abdm-rs download <URL>` 完全脱离 GUI 与 bridge 服务：

1. 解析 `-H` 头（格式非法即报错退出），`--referer` 兜底填 Referer，从 headers 提取 User-Agent；
2. 输出目录默认用户 Downloads，`--threads/--speed-limit` 写入 `DownloadSettings`（并逐项 set 到任务上）；
3. 在系统临时目录建一次性状态目录 `abdm-rs-cli-<uuid>`（RAII 守卫 Drop 时删除），`DownloadManager::from_config + boot`，重试基准延迟 250ms；
4. `probe_url` 探测：URL 含 `.m3u8` 或探测 MIME 为 HLS 类型 → 走 HLS 下载项，否则 HTTP 项；文件名优先级 `-n` > 探测出的文件名 > URL 提取 > `stream.ts`/`download.bin` 兜底，最后 Windows 文件名净化；
5. `add_download`（重复策略 `AddNumber`，`added_by = "cli"`）→ 打印 URL、保存路径、大小与断点续传支持 → `start` → `wait_for_download` 等终态事件：`JobCompleted` 打印完成与文件大小，`JobError/JobPaused/JobRemoved` 报错退出。

## 9. 视图模型（view_model.rs）

- `RowSummary`：表格行的投影字段（id/名称/链接/目录/大小/百分比/速度/ETA/添加时间/分类/队列/`queue_position`/错误信息）。
- `RowStatusKind`：9 种状态桶（Downloading/Resuming/Preparing/Retrying/Waiting/Paused/Added/Error/Finished），带本地化标签与分组判定（active/finished/paused-or-idle/error）。
- `SidebarFilter`：All/Downloading/Finished/Paused/Error/Queue(id)/Category(id)。
- `filter_and_sort_rows` / `filter_and_sort_rows_with_order`：过滤（含名称/链接/分类名的搜索子串）+ 排序（支持队列视图自然队列序或按 8 列排序，id 作稳定次序 tiebreak），GUI 与单测共用。
- 格式化函数：`format_bytes`（IEC）、`format_speed`、`format_duration_secs`、`format_eta`、`format_elapsed_ms`、`format_timestamp_ms`（本地时区 `YYYY-MM-DD HH:MM`）。

## 10. 构建期资源（build.rs 与 resources/）

- `resources/icon.png`：`include_bytes!` 嵌入为 egui 窗口图标（256×256 圆角 PNG，有单测校验）。
- `resources/app.ico` + `generate_icon.py`：Windows 下 `build.rs` 生成 `.rc`（ICON + VERSIONINFO，含 FileDescription/ProductVersion 等字段）并用 Windows SDK 的 `rc.exe` 编译进 exe，使 Explorer、任务栏与旧式托盘气泡显示应用图标与版本信息；`rc.exe` 缺失时仅告警不中断构建。非 Windows 平台直接跳过。