# abdm-win 模块文档

> 本文档基于对 `crates/abdm-win/src` 全部 18 个 `.rs` 文件的源码静态阅读编写，2026-12-28 按最新源码复核更新。

`abdm-win` 是 ABDM-rs 的 Windows 平台能力层：注册表读写、开机自启、URL 协议注册、系统代理读取与 WinHTTP PAC 评估、稀疏文件、异步通知音频播放、剪贴板、控制台附着、防休眠、系统电源动作（关机/睡眠/休眠）、单实例锁、任务栏与托盘图标/气球通知等，全部封装为安全 Rust API，供上层 crate（如 UI 层、`abdm-bridge`、`abdm-engine`）调用。

## 章节清单

1. [crate 结构与导出](#1-crate-结构与导出)
2. [error.rs — 统一错误类型](#2-errorrs--统一错误类型)
3. [registry.rs — 注册表安全封装](#3-registryrs--注册表安全封装)
4. [startup.rs — 开机自启注册](#4-startuprs--开机自启注册)
5. [deeplink.rs — 自定义 URL 协议注册](#5-deeplinkrs--自定义-url-协议注册)
6. [proxy.rs — 系统代理设置读取与解析](#6-proxyrs--系统代理设置读取与解析)
7. [appearance.rs — 深浅色模式与区域设置](#7-appearancers--深浅色模式与区域设置)
8. [audio.rs — 异步通知音频播放](#8-audiors--异步通知音频播放)
9. [sparse_file.rs — NTFS/ReFS 稀疏文件](#9-sparse_filers--ntfsrefs-稀疏文件)
10. [clipboard.rs — 剪贴板文本读取](#10-clipboardrs--剪贴板文本读取)
11. [keep_awake.rs — 防休眠 RAII 守卫](#11-keep_awakers--防休眠-raii-守卫)
12. [power.rs — 系统电源动作（关机/睡眠/休眠）](#12-powerrs--系统电源动作关机睡眠休眠)
13. [shell.rs — 资源管理器操作与磁盘空间](#13-shellrs--资源管理器操作与磁盘空间)
14. [single_instance.rs — 命名 Mutex 单实例锁与唤醒事件](#14-single_instancers--命名-mutex-单实例锁与唤醒事件)
15. [taskbar.rs — 任务栏按钮显隐与窗口前台唤起](#15-taskbarrs--任务栏按钮显隐与窗口前台唤起)
16. [tray.rs — 系统托盘图标](#16-trayrs--系统托盘图标)
17. [window_icon.rs — 进程内窗口图标同步](#17-window_iconrs--进程内窗口图标同步)
18. [测试钩子约定](#18-测试钩子约定)
19. [跨平台回退约定（UnsupportedPlatform）](#19-跨平台回退约定unsupportedplatform)
20. [Windows API 汇总表](#20-windows-api-汇总表)

---

## 1. crate 结构与导出

`lib.rs` 声明 17 个公开模块（`appearance`、`audio`、`clipboard`、`console`、`deeplink`、`error`、`keep_awake`、`power`、`proxy`、`registry`、`shell`、`single_instance`、`sparse_file`、`startup`、`taskbar`、`tray`、`window_icon`），并通过 `pub use` 再导出核心类型：

- `SoundEvent`（audio）
- `WinError` / `WinResult`（error）
- `KeepAwakeGuard`（keep_awake）
- `SystemPowerAction`（power）
- `SystemProxySettings`（proxy）
- `RegRoot`（registry）
- `DiskSpaceInfo`（shell）
- `SingleInstanceGuard`（single_instance）
- `TrayCommand` / `TrayIcon` / `TrayLabels` / `TrayMenuState` / `TrayNotificationOptions` / `TrayNotificationSeverity`（tray）

### console.rs — 父控制台附着（GUI 子系统 release 构建）

**职责**：release 二进制以 Windows GUI 子系统（`windows_subsystem = "windows"`）链接，自身没有控制台。当用户从终端调用 CLI 子命令或 `--help` 时，`attach_parent_console()` 调用 `AttachConsole(ATTACH_PARENT_PROCESS)` 重新附着到父控制台，保证 `println!` / clap 输出可见；从资源管理器启动（没有父控制台）时调用失败并返回 `false`，不会创建新的控制台窗口。在附着前，先通过 `GetStdHandle` + `GetConsoleMode` 检测 `stdin`/`stdout`/`stderr` 是否已重定向到管道、文件或 `NUL`（例如经 `.cmd` 包装启动的 Native Messaging 主机或 `> file`）；若任一标准句柄已重定向，则跳过 `AttachConsole` 并直接返回 `false`，避免覆盖重定向句柄。调试构建本身是 console 子系统，无需调用。非 Windows 回退固定返回 `false`。测试 `attach_parent_console_is_safe_to_call` 只验证重复调用不会崩溃。

## 2. error.rs — 统一错误类型

**职责**：定义全 crate 统一的错误枚举 `WinError`（`thiserror`）与类型别名 `WinResult<T>`。

变体：

| 变体 | 场景 |
|---|---|
| `Io(#[from] io::Error)` | std I/O 错误自动转换 |
| `Win32 { api, code, message }` | Win32 API 返回失败码，`api` 为调用点静态字符串，message 由 `io::Error::from_raw_os_error` 生成 |
| `Registry { path, source }` | 注册表操作失败，携带完整路径 |
| `InvalidArgument(String)` | 参数校验失败（scheme、mutex 名、URL 等） |
| `PathNotFound(String)` | 路径不存在 |
| `UnsupportedPlatform` | 非 Windows 平台回退 |
| `AlreadyRunning` | 单实例锁已被占用 |
| `PowerActionUnavailable { action, reason }` | 系统固件或电源策略禁用了睡眠/休眠等电源动作 |

构造辅助：
- `WinError::from_code(api, code)` — 显式错误码；
- `WinError::from_hresult(api, hr)` — COM `HRESULT`；
- `WinError::from_last_error(api)`（仅 Windows）— 读 `GetLastError`。

内部工具（`pub(crate)`，`#[cfg(windows)]`）：`to_wide_null(&str)` 和 `path_to_wide_null(&Path)` 把 UTF-8 转成 NUL 结尾 UTF-16 向量，供所有 Win32 `*W` API 使用。

## 3. registry.rs — 注册表安全封装

**职责**：基于 `winreg` crate 的注册表读写封装，可被其他 workspace crate（如 `abdm-bridge` 的浏览器 NativeMessagingHosts 注册）复用。

**机制**：`winreg` 库最终调用 `RegCreateKeyEx` / `RegOpenKeyEx` / `RegSetValueEx` / `RegQueryValueEx` / `RegDeleteValue` / `RegDeleteTree` 等 advapi32 API。

核心类型与函数：

- `RegRoot` 枚举：`CurrentUser` / `LocalMachine` / `ClassesRoot` / `Users` / `CurrentConfig`；`RegRoot::parse` 大小写不敏感解析别名（`HKCU`、`HKEY_CURRENT_USER` 等，命名对齐 Kotlin 版 `WindowsRegistry.kt`）。
- `split_registry_path` — 把 `HKCU\Software\MyApp`（或斜杠写法）拆为 `(RegRoot, subkey)`，校验根键存在、子键非空。
- 值操作：`set_string` / `get_string`（`REG_SZ`，`name=None` 表示默认值；写时自动创建中间键），`set_u32` / `get_u32`（`REG_DWORD`）。读取时键或值不存在返回 `Ok(None)`。
- 删除：`delete_value`（返回是否删除成功）、`delete_key_tree`（递归删除，用 `delete_subkey_all`）。
- 查询：`key_exists`（返回 bool，非 Result）、`list_subkeys`（枚举直接子键，键不存在返回空 Vec）。
- 全路径便捷函数：`set_value_at_path`、`get_value_at_path`、`remove_value_at_path`、`remove_path`。

**测试钩子**：函数均以 `(root, subkey, ...)` 显式传参，测试可用 UUID 命名的隔离子键（`Software\ABDM-rs-Test-<uuid>`）做往返测试，配合 `Drop` 清理守卫删除测试键，不污染真实注册表。

**测试**：`parse_registry_paths`（跨平台纯逻辑）；`isolated_registry_round_trip`（仅 Windows，写读删往返）。

## 4. startup.rs — 开机自启注册

**职责**：在 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 下注册/注销开机自启项（每用户，不需要管理员权限）。

**机制**：写 `REG_SZ` 值，值名为条目名，值为 `"<exe路径>" <args>` 命令行。格式由 `format_startup_command` 生成：exe 路径始终加引号，参数仅在含空白且未被引号包裹时加引号（对齐 Kotlin `AbstractDesktopStartupManager.getExecutableWithArgs`）。

API：
- `register(name, exe_path, args)` / `unregister(name)` / `is_enabled(name)` / `get_command(name)` — 作用于标准 `RUN_KEY_PATH`；
- `register_in_key` / `unregister_in_key` / `is_enabled_in_key` / `get_command_in_key` — 作用于任意 HKCU 子键（**测试钩子**，与 registry 模块的隔离测试模式一致）。

校验：条目名非空、exe 路径非空，否则 `InvalidArgument`。

**测试**：`command_formatting`（跨平台，验证引号规则）；`isolated_startup_round_trip`（仅 Windows，UUID 隔离子键往返 + Drop 清理）。

## 5. deeplink.rs — 自定义 URL 协议注册

**职责**：在 `HKCU\Software\Classes\<scheme>` 下注册自定义 URL 协议深链，对齐 Kotlin `WindowsDeepLinkRegistration.kt`。

**机制**（全部走 registry 模块）：
- `<scheme>` 键默认值写 `URL:<display_name>`；
- `URL Protocol` 值写空字符串（Windows 识别协议处理器的标记）；
- `<scheme>\shell\open\command` 默认值写 `"<exe>" "%1"`。

`is_registered` 要求同时存在 `URL Protocol` 标记和 open command 才算已注册。注销用 `delete_key_tree` 递归删除整个 scheme 键树。

scheme 校验 `validate_scheme`：首字符必须 ASCII 字母，其余允许字母数字与 `+ - .`（拒绝 `abdm://`、反斜杠等注入内容）。

API：`register` / `unregister` / `is_registered` / `get_command` 作用于 `CLASSES_KEY_PATH`（`Software\Classes`）；对应的 `*_in_root` 版本接受任意 Classes 根（**测试钩子**）。

**测试**：`scheme_validation`（跨平台纯逻辑）；`isolated_deeplink_round_trip`（仅 Windows，隔离子键往返）。

## 6. proxy.rs — 系统代理设置读取与解析

**职责**：读取当前用户 WinINET 系统代理配置并解析成结构化设置，同时对外提供 Windows WinHTTP PAC 脚本评估，供下载引擎统一复用。

**机制**：读 `HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings`（常量 `INTERNET_SETTINGS_KEY`）下的值：`ProxyEnable`（u32）、`ProxyServer`、`ProxyOverride`、`AutoConfigURL`，经 registry 模块访问。

`SystemProxySettings` 字段：`enabled`、`proxy_server`、`proxy_override`、`auto_config_url`、`http`/`https`/`ftp`/`socks`（规范化后的代理 URL）、`bypass_patterns`。

解析逻辑：
- `apply_proxy_server`：`ProxyServer` 支持两种 Windows 格式——单代理 `host:port`（同时填 http/https/ftp）和按协议 `http=...;https=...;socks=...`；`socks4` 映射为 `socks4://`，其余 socks 映射 `socks5://`；地址无 scheme 时补默认 scheme。
- `parse_proxy_override`：分号拆分的绕过列表。
- `proxy_for_url`：按目标 URL 的 scheme 选代理（https/wss → https→http→socks 兜底，http/ws → http→socks，ftp → ftp→socks），先做绕过检查；系统代理禁用时返回 `None`。
- 绕过匹配：`<local>` 特殊项匹配无点主机名、`localhost`、`127.0.0.1`、`::1`；其余用自实现的 `*`/`?` 大小写不敏感 glob（`wildcard_match`，带星号回溯的双指针算法）；`host:port` 形式的 pattern 按含端口匹配。IPv6 `[::1]:port` 有专门拆分逻辑。

API：`read_system_proxy()`（真实键）与 `read_system_proxy_from_key(subkey)`（**测试钩子**）。

**PAC 评估 API**（Windows 构建使用 WinHTTP，非 Windows 返回 `UnsupportedPlatform`）：
- `resolve_pac_proxy_for_url(url, pac_url) -> WinResult<Option<String>>` 调用 `WinHttpGetProxyForUrl`（`WINHTTP_AUTOPROXY_CONFIG_URL` 指向给定 PAC），返回 `Ok(Some(proxy_url))` 或 `Ok(None)` 表示 `DIRECT`（也用于空结果），错误向上返回。
- WinHTTP 结果先经 `proxy_from_winhttp_result(raw, target_url)` 解析：支持纯 `host:port`、`PROXY host:port`、`SOCKS`/`SOCKS4`/`SOCKS5 host:port`、`http=...;https=...` 分协议列表以及 `DIRECT`/多候选；规范化后转成 `http://`、`socks4://`、`socks5://` 等代理 URL，并按目标 URL 协议选择（例如 `https=` 优先于 `http=`）；`DIRECT` 或空串返回 `None`。
- 系统代理路径（`ProxyStrategy::UseSystem`）每次解析都会重新读取系统代理注册表，若 `AutoConfigURL` 存在先走上述评估（仅 PAC 评估结果由 `abdm-engine::proxy_resolver` 按脚本+URL 缓存），失败才回退注册表手工代理；`ByScript`（应用设置的 PAC URL）直接调用此 API，URL 规范化和缓存由 `abdm-engine::proxy_resolver` 负责。

**测试**（代理相关，Windows）：`winhttp_result_parser_accepts_plain_and_pac_styles`（跨平台解析器测试，覆盖 `PROXY`/`SOCKS5`/分协议/`DIRECT`）、`winhttp_evaluates_local_pac_script`（仅 Windows，本地回环 HTTP 提供 PAC 脚本并由 WinHTTP 实际评估）、`isolated_proxy_registry_read`、`real_system_proxy_key_reads_without_error`、`parse_single_and_per_protocol_proxy`。

## 7. appearance.rs — 深浅色模式与区域设置

**职责**：检测系统 Light/Dark 主题与用户区域语言，供 UI 主题切换与界面本地化。

**机制**：
- `is_system_dark_mode()`：读 `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize` 的 `AppsUseLightTheme` DWORD（常量 `PERSONALIZE_KEY_PATH` / `APPS_USE_LIGHT_THEME_VALUE`），`0` → 深色（`Some(true)`），非 0 → 浅色，值缺失或不可读 → `None`。此函数刻意不返回错误（`.ok().flatten()`），调用方按 `None` 兜底。
- `system_locale()`：调 `GetUserDefaultLocaleName`（.win32 globalization，缓冲区上限 85 UTF-16 单元）取 BCP-47 tag；返回空时回退到 `LC_ALL`/`LC_MESSAGES`/`LANG` 环境变量，经 `normalize_locale_tag` 规范化（`zh_CN.UTF-8` → `zh-CN`，剔除 `C`/`POSIX`）。

**测试钩子**：`is_system_dark_mode_in_key(subkey)` 接受任意 HKCU 子键。

**测试**：`normalize_locale_env_values`（跨平台）；`isolated_dark_mode_registry_read`、`system_locale_returns_non_empty_bcp47_tag`、`real_dark_mode_key_does_not_panic`（仅 Windows）。

## 8. audio.rs — 异步通知音频播放

**职责**：异步播放下载完成/错误/常规通知音效，不阻塞 GUI 线程。

**核心类型与 API**：
- `SoundEvent`：`General` / `Success` / `Error`，决定回退的系统提示音类型。
- `resolve_custom_wav_path(raw) -> Option<PathBuf>`：trim 后检查路径指向已存在的 `.wav` 文件（扩展名大小写不敏感）。
- `play_notification_sound(custom_path: Option<&str>, event: SoundEvent)`：
  - Windows 上若 `custom_path` 解析为有效 `.wav` 文件，调用 `PlaySoundW(path, NULL, SND_FILENAME | SND_ASYNC | SND_NODEFAULT)` 异步播放；
  - 未配置自定义文件、文件缺失或 `PlaySoundW` 失败时，回退到 `MessageBeep`（`Error` → `MB_ICONHAND`、`Success` → `MB_OK`、`General` → `MB_ICONASTERISK`）。

**跨平台回退**：非 Windows 为 no-op stub，保证调用方无需 `#[cfg(windows)]`。

**测试**：`resolve_custom_wav_path_accepts_existing_wav_case_insensitively`、`play_notification_sound_stub_never_panics`。

## 9. sparse_file.rs — NTFS/ReFS 稀疏文件

**职责**：为大文件下载创建稀疏文件，避免预分配实际占用磁盘空间（对齐 `SparseFile.desktop.kt`）。

**机制**：
- `enable_sparse(file)`：对已打开句柄调 `DeviceIoControl(FSCTL_SET_SPARSE)`；
- `is_sparse(file)`：读文件属性中的 `FILE_ATTRIBUTE_SPARSE_FILE` 位；
- `set_file_length`：`std::fs::File::set_len`，在稀疏文件上是干净的逻辑长度扩展；
- `create_sparse_file(path, initial_len)`：`create_new` 语义（已存在则失败），强制标记稀疏；
- `create_sparse_file_if_supported`：先探测文件系统再尽力开启，返回 `(File, sparse_enabled)`；
- `can_create_sparse_file(path)`：沿最近存在的祖先目录找卷根（`find_volume_root` 处理 `\\?\` verbatim 前缀），用 `GetVolumeInformationW` 取文件系统名，匹配 `ntfs`/`refs`（常量 `SPARSE_CAPABLE_FS`）。

**测试钩子**：`can_create_sparse_file` 让调用方在非 NTFS/ReFS 卷上降级而不是失败；所有函数显式接受路径/句柄参数，测试用 `tempfile::tempdir`。

**测试**：`sparse_file_flag_and_length`（仅 Windows，tempdir 中创建 16MB 稀疏文件并再扩展到 32MB）；`sparse_file_refuses_overwrite`（`create_new` 语义）。

## 10. clipboard.rs — 剪贴板文本读取

**职责**：读取剪贴板 Unicode 文本，用于「新建下载」对话框预填链接。

**机制**：标准 Win32 剪贴板序列：`IsClipboardFormatAvailable(CF_UNICODETEXT)` → `OpenClipboard` → `GetClipboardData` → `GlobalLock`/`GlobalSize`/`GlobalUnlock`（windows_sys 的 DataExchange / Memory / Ole 模块）。`ClipboardGuard` 在 `Drop` 中保证 `CloseClipboard`。

容错设计：剪贴板被其他进程占用（`OpenClipboard` 失败）、无文本、`GlobalLock` 失败一律返回 `Ok(None)` 而非错误——预填功能不应打扰用户。

**跨平台回退**：非 Windows 返回 `Err(UnsupportedPlatform)`。

**测试**：`read_text_never_panics`（双平台断言：Windows 上必须 Ok，非 Windows 必须是 `UnsupportedPlatform`）。

## 11. keep_awake.rs — 防休眠 RAII 守卫

**职责**：下载期间阻止系统进入睡眠（可选同时保持屏幕常亮）。

**机制**：`SetThreadExecutionState`，标志 `ES_CONTINUOUS | ES_SYSTEM_REQUIRED`（可选 `| ES_DISPLAY_REQUIRED`）。

**线程设计（本模块的核心点）**：`SetThreadExecutionState` 作用于调用线程，而守卫需要 `Send + Sync` 且可能在任意线程被 drop。因此 `KeepAwakeGuard` 内部启动专用线程 `abdm-keep-awake`：该线程调用 set 后阻塞在 `stop_rx.recv()`，收到停止信号后调 `SetThreadExecutionState(ES_CONTINUOUS)` 清除标志再退出。`new()` 通过 `ready_tx` 同步等待线程完成初始化，失败时 join 线程并回传错误。`Drop`/`release()` 发送停止信号并 join，保证释放顺序。

**跨平台回退**：非 Windows 返回 `Err(UnsupportedPlatform)`。

**测试**：`keep_awake_guard_acquires_and_drops_cleanly`（仅 Windows，move 到另一线程 drop 验证 `Send` 安全性）。

## 12. power.rs — 系统电源动作（关机/睡眠/休眠）

**职责**：在下载或队列完成后的可取消倒计时到期时，检测并执行 Windows 系统电源动作（关机、睡眠、休眠）。

**核心类型与 API**：
- `SystemPowerAction`：`Shutdown` / `Sleep` / `Hibernate`（含 `as_str()`）。
- `check_available(action) -> WinResult<()>`：在销毁应用状态前提前校验目标电源动作是否受硬件/电源策略支持（`Shutdown` 始终返回 `Ok(())`；`Sleep` 查 `IsPwrSuspendAllowed`；`Hibernate` 查 `IsPwrHibernateAllowed`；不可用返回 `WinError::PowerActionUnavailable`）。
- `execute(action) -> WinResult<()>`：先做可用性校验，再执行动作——调用方必须先释放全部 `KeepAwakeGuard` 并刷新持久化状态到磁盘：
  - `Sleep` / `Hibernate`：调用 `SetSuspendState(hibernate, 0, 0)`；
  - `Shutdown`：以 `CREATE_NO_WINDOW` 标志调用 `%SystemRoot%\System32\shutdown.exe /s /t 0`，不弹出控制台窗口。

**测试钩子**：内部抽象私有 trait `PowerBackend` 与 `check_available_with`/`execute_with`，单元测试注入 `FakePowerBackend` 验证所有分支而不触发真实主机电源切换。

**跨平台回退**：非 Windows 平台返回 `Err(WinError::UnsupportedPlatform)`。

## 13. shell.rs — 资源管理器操作与磁盘空间

**职责**：下载完成后的「在资源管理器中显示」「打开文件/文件夹/URL」，以及下载前磁盘空间检查。

**机制与函数**：
- `reveal_in_explorer(path)`：`Command::new("explorer.exe")` + `raw_arg("/select,\"<path>\"")`（绕过标准参数拆分的引号问题）。路径先 `canonicalize` 再用 `strip_verbatim_prefix` 去掉 `\\?\` / 还原 `\\?\UNC\` 前缀（explorer 不识别 verbatim 前缀）。注意：explorer.exe 退出码非 0 是常态，代码只做 `spawn` 不检查退出状态。
- `open_path` / `open_folder` / `open_url`：统一走 `ShellExecuteW`（verb 分别为 `open`/`explore`/`open`），返回值 ≤ 32 视为失败。`open_path`/`open_folder` 先检查路径存在，否则 `PathNotFound`。`open_url` 使用 `url::Url` 严格校验：仅允许非空、无控制字符、带非空 host 的 `http://` 或 `https://` URL，在调用 `ShellExecuteW` 前直接拒绝 `file://`、UNC 路径、本地可执行路径、`javascript:`、`ms-msdt:`、`ftp://` 等非 HTTP(S) 输入并返回 `WinError::InvalidArgument`。
- `disk_free_space(path)`：`GetDiskFreeSpaceExW`，目标路径不存在时向上找最近存在的祖先目录。返回 `DiskSpaceInfo { free_bytes_available, total_bytes, total_free_bytes }`（`free_bytes_available` 尊重磁盘配额）。
- `has_enough_space(path, required)`：基于 `free_bytes_available` 比较。
- `is_removable_storage(path)`：`GetDriveTypeW` 判断 `DRIVE_REMOVABLE`（值 2）；非盘符路径返回 `false`。

**跨平台回退**：全部返回 `Err(UnsupportedPlatform)`（`open_url` 的 URL 校验在跨平台路径前执行，非法 URL 在所有平台都返回 `InvalidArgument`）。

**测试**：`open_url_rejects_non_http_and_allows_http_https`、`explorer_select_arg_formatting_and_prefix_stripping`（跨平台纯逻辑）；`normalize_explorer_path_canonicalizes_and_strips_verbatim`、`disk_space_query_works_for_existing_and_nonexistent_child`（仅 Windows，tempdir 实测，含不存在子路径场景）。

## 14. single_instance.rs — 命名 Mutex 单实例锁与唤醒事件

**职责**：防止应用多开并唤醒已有实例；通过命名事件把次启动请求送达主实例 UI 线程。

**单实例 Mutex**：`CreateMutexW` 创建/打开命名 Mutex，`GetLastError == ERROR_ALREADY_EXISTS` 判定已有实例并返回 `AlreadyRunning`。

- `normalize_mutex_name`：裸名补 `Local\` 前缀（会话命名空间）；显式 `Local\`/`Global\` 前缀保留但校验合法性；含反斜杠的裸名拒绝。
- `SingleInstanceGuard`：RAII，`Drop` 中 `CloseHandle`。因未持有 ownership 的 Mutex 句柄可从任意线程关闭，声明了 `unsafe impl Send`。
- `acquire(name)`：冲突时返回 `Err(AlreadyRunning)`；`try_acquire(name)`：冲突时返回 `Ok(None)`。
- `is_another_instance_running(name)`：`OpenMutexW(SYNCHRONIZE)` 探测，`ERROR_FILE_NOT_FOUND` → `false`。

**唤醒事件（`WakeEvent` / `WakeListener` / `signal_wake`）**：

- 主实例持有 Mutex 后立刻 `WakeEvent::create(name)` 创建命名自动重置事件（`CreateEventW`，默认权限当前用户；名称同样补 `Local\`）；再通过 `start_listener(on_wake)` 起 `abdm-wake-listener` 后台线程，`WaitForMultipleObjects([wake, stop])` 循环，每次信号回调 `on_wake`；`WakeListener::drop` 置 `stop`、join 线程并 `CloseHandle` 两个句柄。
- 次实例 `signal_wake(name, timeout)` 以 `OpenEventW(SYNCHRONIZE | EVENT_MODIFY_STATE)` 打开事件并 `SetEvent`；主实例尚未就绪时按 25ms 重试直到超时，返回 `Ok(false)` 表示未等到监听者（上层仍退出，不开第二实例）。
- `WakeEvent::open` 遇 `ERROR_FILE_NOT_FOUND` 返回 `Ok(None)`；`notify`/`wait_timeout` 在失败时返回 `WinError`。测试覆盖 create/open/自动重置/signal 重试及监听线程回调。

**跨平台回退**：非 Windows 返回 `Err(UnsupportedPlatform)`。

**测试**：`mutex_name_normalization`（跨平台纯逻辑）；`single_instance_mutex_lifecycle`、`wake_event_roundtrip_and_auto_reset`、`wake_listener_invokes_callback_and_stops_cleanly`（仅 Windows，UUID 命名对象完整生命周期）。

## 15. taskbar.rs — 任务栏按钮显隐与窗口前台唤起

**职责**：「关闭到托盘」流程——主窗口关闭时保持最小化（iconic）而非隐藏，因为 iconic 窗口仍收 `WM_PAINT`，egui 事件循环得以继续运行，浏览器唤醒仍能弹出新建下载窗口；任务栏按钮通过 COM 单独移除，使窗口只存在于通知区。另提供二次启动唤醒时恢复并聚焦已有窗口的辅助函数。

**机制**（`#[cfg(windows)] mod imp`）：
- `is_minimized(hwnd)`：`IsIconic`。
- `remove_taskbar_button` / `restore_taskbar_button` → `set_skip_taskbar(hwnd, skip)`，做两件事：
  1. `WS_EX_TOOLWINDOW` 扩展样式切换（`GetWindowLongPtrW`/`SetWindowLongPtrW` + `SetWindowPos(SWP_FRAMECHANGED|...)`），使窗口同时从 Alt+Tab 消失；
  2. 手写 `ITaskbarList` COM 封装：`CoInitializeEx(COINIT_APARTMENTTHREADED)` + `CoCreateInstance`（CLSID/IID 硬编码），经 vtable 调 `HrInit`/`AddTab`/`DeleteTab`。`ComGuard` 处理 `RPC_E_CHANGED_MODE`（其他库已用不同套间模型初始化过线程，COM 仍可用，此时不做 `CoUninitialize`）；`TaskbarList` 在 `Drop` 中 `Release`。
- 失败以 `WinError::from_hresult` 报告（区分 `CoInitializeEx` / `CoCreateInstance(ITaskbarList)` / `ITaskbarList::DeleteTab/AddTab`）。
- `focus_window(hwnd)`：`IsIconic` 为真则 `ShowWindow(SW_RESTORE)`，否则 `ShowWindow(SW_SHOW)`，再 `SetForegroundWindow`；失败返回 `WinError`。
- `allow_foreground()`：次实例在发唤醒信号前调用 `AllowSetForegroundWindow(ASFW_ANY)`，把前台权限交给已有实例。

**跨平台回退**：`is_minimized` 返回 `false`；其余函数返回 `Err(UnsupportedPlatform)`，`allow_foreground` 为 no-op。

**测试**：`null_window_is_not_minimized`（双平台）；`taskbar_helpers_report_unsupported_platform`（仅非 Windows 跑，验证回退）。

## 16. tray.rs — 系统托盘图标

**职责**：通知区图标与桌面气球通知。左键/双击 → `ShowMainWindow`；右键 → 扩展上下文菜单（显示主窗口 / 从剪贴板添加 / 全部暂停 / 全部恢复 / 限速开关 / 设置 / 退出）；点击气球通知 → `NotificationClicked`。drop `TrayIcon` 时移除图标并销毁宿主窗口。

**核心类型**：
- `TrayCommand`：`ShowMainWindow`、`AddFromClipboard`、`PauseAll`、`ResumeAll`、`ToggleSpeedLimit`、`OpenSettings`、`NotificationClicked`、`Exit`。
- `TrayLabels`：本地化 tooltip 与全部菜单项文案。
- `TrayMenuState { can_pause_all, can_resume_all, speed_limit_enabled }`：通过 `TrayIcon::set_menu_state` 动态同步菜单项的禁用（`MF_GRAYED`）与勾选（`MF_CHECKED`）状态。
- `TrayNotificationSeverity`（`Info` / `Error`）与 `TrayNotificationOptions { severity, no_sound }`：通过 `TrayIcon::notify_with_options` 发送带 `NIIF_INFO`/`NIIF_ERROR` 及可选 `NIIF_NOSOUND`（用于应用自播自定义 `.wav` 时抑制系统默认气球音）的气球通知。

**机制**（Windows 实现全部在 `#[cfg(windows)] mod imp`）：
- 图标由调用线程上一个隐藏顶层窗口承载，回调经宿主事件循环的消息泵分发，不另起线程；**因此 `TrayIcon` 必须在同一线程创建和销毁**。
- `RegisterClassW`（容忍 `ERROR_CLASS_ALREADY_EXISTS`）+ `CreateWindowExW` 创建类为 `AbdmRsTrayIconHost` 的窗口；自定义消息 `WM_USER + 1` 作为托盘回调消息，处理 `WM_LBUTTONUP`/`WM_LBUTTONDBLCLK`、`WM_RBUTTONUP`/`WM_CONTEXTMENU` 以及 `NIN_BALLOONUSERCLICK`（转发 `TrayCommand::NotificationClicked`）。
- 状态 `TrayState`（图标句柄、标签、菜单状态、`Box<dyn Fn(TrayCommand)>` 回调、`TaskbarCreated` 消息 id）以 `Box::into_raw` 存入 `GWLP_USERDATA`，窗口过程 `tray_wnd_proc` 中取回。
- `Shell_NotifyIconW`：`NIM_ADD` 注册、`NIM_MODIFY` 更新（`set_icon_from_window` 换图标、`set_labels` 更新标签与 tooltip、`notify` / `notify_with_options` 发气球通知 5 秒）、`NIM_DELETE`（`Drop` 中）。
- **Explorer 重启恢复**：`RegisterWindowMessageW("TaskbarCreated")`，收到该消息时重新 `NIM_ADD` 注册图标。
- 右键菜单：`CreatePopupMenu` + `AppendMenuW`（按 `TrayMenuState` 组合 `MF_STRING`/`MF_GRAYED`/`MF_CHECKED` 与 `MF_SEPARATOR`）+ `TrackPopupMenu(TPM_RETURNCMD|TPM_RIGHTBUTTON|TPM_NONOTIFY)`，菜单前 `SetForegroundWindow`（否则点击别处菜单不关闭）、后 `PostMessageW(WM_NULL)`；选中 id 经 `command_for_menu_id` 映射到命令。
- `write_wide_fixed`：向定宽 UTF-16 缓冲区按字符边界截断拷贝并 NUL 结尾，绝不拆散代理对。
- 初始化失败路径（如 `Shell_NotifyIconW(NIM_ADD)` 失败）会清理窗口和 state 再返回错误。

`window_icon::icon_from_window`（`pub(crate)`）为托盘提供从主窗口取图标的内部通道；取不到图标时 `set_icon_from_window` 返回 `false`，调用方可后续帧重试或保留默认图标（`IDI_APPLICATION`）。

**跨平台回退**：非 Windows 下 `TrayIcon::new` 返回 `Err(UnsupportedPlatform)`，其余方法（含 `set_menu_state`、`notify_with_options`）为 no-op（`false`/空实现），保证上层代码无需 cfg 分支。

**测试**：`menu_ids_map_to_expected_commands`、`notification_info_flags_*`、`menu_item_flags_*`、`write_wide_fixed_nul_terminates_and_truncates_on_char_boundary`（双平台纯逻辑，覆盖 emoji 代理对截断）。

## 17. window_icon.rs — 进程内窗口图标同步

**职责**：eframe/winit 只给根窗口分配应用图标，独立视口（新建下载对话框、进度窗口）标题栏图标为空。本模块把根窗口图标复制到本进程所有其他可见顶层窗口，跳过已有图标的窗口——每帧调用一次开销极低，可捕获后出现的窗口。

**机制**（`#[cfg(windows)] mod imp`）：
- `icon_set_from_window`：从源窗口取 small/big 两个图标——先 `WM_GETICON`（`ICON_SMALL2`/`ICON_SMALL`/`ICON_BIG`），再回退到窗口类的 `GCLP_HICONSM`/`GCLP_HICON`。
- `EnumWindows` 遍历，回调 `apply_proc` 中：跳过源窗口与不可见窗口；`GetWindowThreadProcessId` + `GetCurrentProcessId` 过滤非本进程窗口；`WM_GETICON` 检查 target 是否已有 small+big；缺则 `WM_SETICON` 补齐并计数。
- `apply_icon_to_process_windows(source_hwnd)` 返回更新窗口数（源为 0 句柄或无图标、非 Windows 均为 0）。
- `icon_from_window`（`pub(crate)`）：单窗口版图标查询，供 tray 模块复用。

**跨平台回退**：返回 `0`。

**测试**：`apply_icon_returns_zero_for_null_source`（双平台）；`icon_from_window_returns_none_for_null_hwnd`、`icon_from_window_reads_icon_assigned_to_window`、`apply_icon_copies_icon_to_visible_sibling_window`（仅 Windows，用 `STATIC` 类真实创建探针窗口验证图标复制与幂等性）。

## 18. 测试钩子约定

crate 内所有需要注册表交互的模块遵循同一套可测试性设计：

1. **`*_in_key` / `*_from_key` / `*_in_root` 变体**：正式函数（`register`、`read_system_proxy`、`is_system_dark_mode` 等）绑定标准注册表常量路径；每个模块同时暴露接受任意 HKCU 子键/Classes 根的 `*_in_*` 版本。
2. **UUID 隔离子键**：仅 Windows 的测试用 `format!(r"Software\ABDM-rs-Test-{}", uuid::Uuid::new_v4())` 生成唯一子键，避免与真实配置或并行测试冲突。
3. **Drop 清理守卫**：测试内定义 `struct Cleanup(String)`，`Drop` 中 `delete_key_tree`，即使断言 panic 也能清掉测试键。
4. **往返断言模式**：不存在 → 写入 → 读回一致 → 删除 → 再删返回 `false`，验证幂等语义。
5. **纯逻辑测试跨平台运行**：命令格式化（startup）、scheme 校验（deeplink）、mutex 名规范化（single_instance）、代理解析与 glob（proxy）、UTF-16 截断（tray）等在 `#[cfg(test)]` 无平台条件，Linux/macOS 上也能跑。
6. **真实环境冒烟测试**：`real_system_proxy_key_reads_without_error`、`real_dark_mode_key_does_not_panic` 等只断言「不报错/不 panic」，不假设具体配置值。
7. **平台分支断言**：如 clipboard 测试同时断言 Windows 返回 Ok、非 Windows 返回 `UnsupportedPlatform`。

## 19. 跨平台回退约定（UnsupportedPlatform）

crate 保证在非 Windows 平台可编译，回退策略分两类：

| 类别 | 行为 | 例子 |
|---|---|---|
| 返回 `Err(WinError::UnsupportedPlatform)` | 大多数无等价物或无意义的操作 | registry 全部函数、startup、deeplink、keep_awake、power、shell、single_instance、clipboard、taskbar、tray::new |
| 返回「空/否」值 | 查询类且调用方只需兜底的函数 | `key_exists` → `false`、`is_sparse` → `false`、`is_minimized` → `false`、`system_locale` 走环境变量、`audio::play_notification_sound` 为 no-op、tray 的 `set_labels`/`set_menu_state`/`notify`/`notify_with_options` 为 no-op、`window_icon` 返回 0 |

调用方模式：上层只需匹配 `UnsupportedPlatform` 做功能降级，无需 `#[cfg(windows)]` 分支（tray 与 audio 模块甚至为此专门提供了非 Windows 的 no-op impl）。

## 20. Windows API 汇总表

| 模块 | API / 机制 |
|---|---|
| registry | `winreg` crate（advapi32: RegCreateKeyEx / RegSetValueEx / RegQueryValueEx / RegDeleteValue / RegDeleteTree） |
| startup | 注册表 `HKCU\...\CurrentVersion\Run` |
| deeplink | 注册表 `HKCU\Software\Classes\<scheme>` |
| proxy | 注册表 `HKCU\...\Internet Settings`；WinHTTP `WinHttpGetProxyForUrl`（PAC 评估） |
| appearance | 注册表 `...\Themes\Personalize`；`GetUserDefaultLocaleName` |
| audio | `PlaySoundW`（`SND_FILENAME \| SND_ASYNC \| SND_NODEFAULT`）、`MessageBeep`（`MB_OK`/`MB_ICONHAND`/`MB_ICONASTERISK`） |
| sparse_file | `DeviceIoControl(FSCTL_SET_SPARSE)`、`GetVolumeInformationW`、`FILE_ATTRIBUTE_SPARSE_FILE` |
| clipboard | `IsClipboardFormatAvailable` / `OpenClipboard` / `GetClipboardData` / `GlobalLock` / `GlobalSize` / `GlobalUnlock` / `CloseClipboard`（`CF_UNICODETEXT`） |
| console | `GetStdHandle`、`GetConsoleMode`（重定向检测）、`AttachConsole(ATTACH_PARENT_PROCESS)` |
| keep_awake | `SetThreadExecutionState`（专用线程持有） |
| power | `IsPwrSuspendAllowed`、`IsPwrHibernateAllowed`、`SetSuspendState`、`shutdown.exe /s /t 0`（`CREATE_NO_WINDOW`） |
| shell | `explorer.exe /select,`（`raw_arg`）、`ShellExecuteW`（`open_url` 严格限定 `http`/`https`）、`GetDiskFreeSpaceExW`、`GetDriveTypeW` |
| single_instance | `CreateMutexW` / `OpenMutexW` / `CreateEventW` / `OpenEventW` / `SetEvent` / `WaitForSingleObject` / `WaitForMultipleObjects` / `CloseHandle` |
| taskbar | `IsIconic`、`ShowWindow`、`SetForegroundWindow`、`AllowSetForegroundWindow`、`GetWindowLongPtrW`/`SetWindowLongPtrW`（`WS_EX_TOOLWINDOW`）、`SetWindowPos`、手写 `ITaskbarList` COM（`CoInitializeEx`/`CoCreateInstance`/`AddTab`/`DeleteTab`） |
| tray | `Shell_NotifyIconW`（NIM_ADD/MODIFY/DELETE、`NIIF_INFO`/`NIIF_ERROR`/`NIIF_NOSOUND`、`NIN_BALLOONUSERCLICK`）、`RegisterClassW`/`CreateWindowExW`/窗口过程、`TrackPopupMenu`（`MF_GRAYED`/`MF_CHECKED`）、`RegisterWindowMessageW("TaskbarCreated")` |
| window_icon | `EnumWindows`、`WM_GETICON`/`WM_SETICON`、`GetClassLongPtrW`、`GetWindowThreadProcessId` |
| error | `GetLastError`、UTF-16 NUL 结尾转换工具 |