# abdm-rs 文档索引

本目录下的文档均基于源码静态阅读，按最新源码复核更新（2026-12-26，已同步每主机下载规则与编辑器、独立校验和验证窗口、下载完成电源动作与可取消倒计时、编辑下载对话框与浏览器凭据捕获、多 URL/通配符添加与批量撤销、破坏性操作确认守卫、后台 Tokio 队列调度器、全局并发上限、事件驱动监控缓存、重定向 stdio 检测与最新 CI/发布流程）。项目为 5-crate workspace（`abdm-core` / `abdm-win` / `abdm-bridge` / `abdm-engine` / `abdm-app`），各文档对应如下。

| 文档 | 对应 crate | 主题简介 |
|---|---|---|
| [abdm-app.md](abdm-app.md) | `crates/abdm-app` | 最终可执行文件 `abdm-rs.exe`：CLI 全部参数与子命令、egui GUI 结构（添加/编辑/校验和/每主机规则/电源倒计时/设置/队列/分类/托盘等）、i18n、主题、GitHub Releases 自动更新、与 bridge 的接线、headless 下载模式 |
| [abdm-core.md](abdm-core.md) | `crates/abdm-core` | 核心模型与存储层：DownloadItem 两种形态与状态机、credentials、原子 JSON 存储（TransactionalFileSaver）、队列与电源动作/分类、settings/per-host rules/proxy 配置、checksum 流式校验、可移植路径变量（`$DOWNLOAD`/`$HOME`）与 utils 工具函数 |
| [abdm-bridge.md](abdm-bridge.md) | `crates/abdm-bridge` | 浏览器集成层：HTTP REST 端点（默认监听 127.0.0.1:15151，仅回环无鉴权）、Chrome/Firefox Native Messaging stdio 协议、manifest 安装、Chrome/Edge 外部扩展 HKCU 注册与 Kotlin parity 对照 |
| [abdm-engine.md](abdm-engine.md) | `crates/abdm-engine` | 下载引擎：HTTP 多连接分段下载与动态分片、HLS M3U8 下载流程、全局并发上限与等待队列、后台 Tokio 队列调度器、每主机规则应用、job 生命周期、持久化时机、事件驱动进度监控 monitor 与缓存 |
| [abdm-win.md](abdm-win.md) | `crates/abdm-win` | Windows 平台能力封装：注册表、开机自启、深链协议、系统代理与 WinHTTP PAC、深浅色/区域、稀疏文件、剪贴板、控制台附着（含重定向检测）、防休眠、系统电源动作（关机/睡眠/休眠）、单实例、任务栏与托盘等，以及测试钩子与跨平台回退约定 |
