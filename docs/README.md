# abdm-rs 文档索引

本目录下的文档均基于源码静态阅读，按最新源码复核更新（2026-12-28，已同步本地 HTTP 桥 `Host`/`Origin` 防护与可选 token、`open_url`/来源页/更新链接严格 `http(s)` 校验、HLS 跨源凭据剥离、发布签名依赖哈希锁定、HTTP 256 KiB 分片缓冲写与 5s 增量元数据持久化、HLS 异步缓冲写与原生批量下载入库、托盘/工具栏批量暂停与恢复、队列项列表重排与自然顺序排序、桌面气泡通知合并与 Win32 音频播放、批量添加行内编辑校验与校验和自动算法/不匹配提示、模态焦点捕获与键盘无障碍菜单/提示气泡及 WCAG 2.2 AA 对比度修复）。项目为 5-crate workspace（`abdm-core` / `abdm-win` / `abdm-bridge` / `abdm-engine` / `abdm-app`），各文档对应如下。

| 文档 | 对应 crate | 主题简介 |
|---|---|---|
| [abdm-app.md](abdm-app.md) | `crates/abdm-app` | 最终可执行文件 `abdm-rs.exe`：CLI 全部参数与子命令、egui GUI 结构（添加/批量行内编辑/校验和自动算法/编辑/每主机规则/电源倒计时/设置含通知声音/队列重排/分类/扩展托盘与通知气泡等）、模态焦点捕获与键盘无障碍、i18n、WCAG 2.2 AA 主题、GitHub Releases 自动更新、与 bridge 的接线、headless 下载模式 |
| [abdm-core.md](abdm-core.md) | `crates/abdm-core` | 核心模型与存储层：DownloadItem 两种形态与状态机、credentials、原子 JSON 存储与批量目录同步写入（TransactionalFileSaver / `add_batch`）、队列与批量入队/电源动作/分类、settings/per-host rules/proxy 配置、checksum 流式校验与 `ChecksumComparison`、可移植路径变量（`$DOWNLOAD`/`$HOME`）与 utils 工具函数 |
| [abdm-bridge.md](abdm-bridge.md) | `crates/abdm-bridge` | 浏览器集成层：HTTP REST 端点（默认监听 127.0.0.1:15151，`Host`/`Origin` 防护、受限 CORS、`application/json` 校验与可选 `api_token`）、Chrome/Firefox Native Messaging stdio 协议、manifest 安装、Chrome/Edge 外部扩展 HKCU 注册与 Kotlin parity 对照 |
| [abdm-engine.md](abdm-engine.md) | `crates/abdm-engine` | 下载引擎：HTTP 多连接分段下载（256 KiB 写缓冲、无锁定位写与动态分片）、HLS M3U8 跨源凭据剥离与 64 KiB 异步分段写、原生批量入库（`add_downloads_batch` / `boot_new`）、批量恢复（`resume_all`）、全局并发上限与等待队列、后台 Tokio 队列调度器、每主机规则应用、job 生命周期、5s 增量元数据持久化、事件驱动进度监控 monitor 与缓存 |
| [abdm-win.md](abdm-win.md) | `crates/abdm-win` | Windows 平台能力封装：注册表、开机自启、深链协议、系统代理与 WinHTTP PAC、深浅色/区域、稀疏文件、剪贴板、控制台附着（含重定向检测）、防休眠、系统电源动作（关机/睡眠/休眠）、严格 `http(s)` `open_url`、异步音频播放（`PlaySoundW`/`MessageBeep`）、单实例、任务栏与扩展托盘菜单/气球通知等，以及测试钩子与跨平台回退约定 |
