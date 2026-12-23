# abdm-rs 文档索引

本目录下的文档均基于源码静态阅读（未在运行环境实测），生成日期：2026-12-23，并于同日按最新源码复核更新（主表多选/框选、6-tab 设置页、签名更新器、WinHTTP PAC 结果解析、UseSystem 动态系统代理与全新安装默认代理均已同步）。项目为 5-crate workspace（`abdm-core` / `abdm-win` / `abdm-bridge` / `abdm-engine` / `abdm-app`），各文档对应如下。

| 文档 | 对应 crate | 主题简介 |
|---|---|---|
| [abdm-app.md](abdm-app.md) | `crates/abdm-app` | 最终可执行文件 `abdm-rs.exe`：CLI 全部参数与子命令、egui GUI 结构（各对话框/面板/托盘）、i18n、主题、GitHub Releases 自动更新、与 bridge 的接线、headless 下载模式 |
| [abdm-core.md](abdm-core.md) | `crates/abdm-core` | 核心模型与存储层：DownloadItem 两种形态与状态机、credentials、原子 JSON 存储（TransactionalFileSaver）、队列调度数据与分类、settings/proxy 配置、utils 工具函数 |
| [abdm-bridge.md](abdm-bridge.md) | `crates/abdm-bridge` | 浏览器集成层：HTTP REST 端点（默认监听 127.0.0.1:15151，仅回环无鉴权）、Chrome/Firefox Native Messaging stdio 协议、manifest 安装与 HKCU 注册表、与 Kotlin 实现的 parity 对照 |
| [abdm-engine.md](abdm-engine.md) | `crates/abdm-engine` | 下载引擎：HTTP 多连接分段下载与动态分片、HLS M3U8 下载流程、job 生命周期、持久化时机、进度监控 monitor、与 abdm-core 的接口 |
| [abdm-win.md](abdm-win.md) | `crates/abdm-win` | Windows 平台能力封装：注册表、开机自启、深链协议、系统代理、深浅色/区域、稀疏文件、剪贴板、防休眠、单实例、任务栏与托盘等，以及测试钩子与跨平台回退约定 |
