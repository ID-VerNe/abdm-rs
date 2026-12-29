# abdm-engine 引擎文档

> 本文档基于源码静态阅读写成，覆盖 `crates/abdm-engine/src` 下全部 18 个 `.rs` 文件（crate 内另有 `tests/engine_integration.rs`、`tests/concurrency_limit.rs`、`tests/queue_scheduler_tests.rs`，不计入）。2026-12-28 按最新源码复核更新。

## 1. Crate 职责

`abdm-engine` 是 abdm-rs 的异步下载引擎层，负责：

- 发起并管理 HTTP(S) 请求（探测、下载、断点续传、每主机规则应用）
- 实现多连接分片下载（HTTP 多线程下载 + 动态分片）
- 实现 HLS（M3U8）流媒体分片下载与组装
- 管理下载任务生命周期（添加/启动/等待队列/暂停/重置/删除）、全局并发上限与持久化
- 运行后台 Tokio 队列调度器（定时启停窗口、队列空停、防休眠）
- 提供事件驱动的下载进度监控（速度、平均速度、ETA、已完成索引缓存、UI 快照）

它依赖 `abdm-core`（数据模型、存储、限速器、每主机规则、队列）与 `abdm-win`（Windows 平台能力：稀疏文件、磁盘空间、系统代理、防休眠）。核心依赖：tokio、reqwest、parking_lot、async-trait、tokio-util（`CancellationToken`）。

模块结构（见 [lib.rs](../crates/abdm-engine/src/lib.rs)）：

| 模块 | 职责 |
|---|---|
| `error` | `EngineError` / `EngineResult`，含错误分类（可重试 / 关键校验失败 / 正常取消） |
| `http_client` | reqwest 客户端构建、响应元数据提取、URL 探测（代理决策委托 `proxy_resolver`） |
| `proxy_resolver` | 统一代理解析与 PAC 结果缓存：Direct / Manual（排除规则、认证）/ UseSystem（每次动态读取注册表 + 可选系统 PAC）/ ByScript（PAC），以及各策略校验 |
| `destination` | 下载落盘目标：`.part` 临时文件、稀疏文件预分配、HLS 分段临时目录、原子改名 |
| `hls_parser` | 纯 Rust M3U8 解析（master / media playlist） |
| `job` | `DownloadJob` trait、事件类型、`JobContext` |
| `job_common`（私有） | 两种下载器共享的重试退避、限速消费、原子持久化辅助 |
| `http_downloader` | 多连接 HTTP 下载任务（`mod` / `prepare` / `pool` / `part_worker`） |
| `hls_downloader` | HLS 下载任务（`mod` / `prepare` / `segment_worker`） |
| `manager` | `DownloadManager` 总协调器、`DownloaderRegistry`、全局并发限制与每主机规则应用 |
| `queue_scheduler` | 后台 Tokio 队列调度器：`SchedulerClock`/`SystemClock`、`SchedulerConfig`、`plan_queue_starts`/`QueueTickPlan` |
| `monitor` | 速度跟踪、ETA、UI 快照、事件驱动 `DownloadMonitor` 与已完成列表缓存 |

源码注释表明整个 crate 是从一个 Kotlin 实现移植而来（对应 `DownloadManager.kt`、`HttpDownloadJob.kt`、`HLSPartDownloader.kt` 等）。

## 2. HTTP 客户端（http_client.rs）

`HttpDownloaderClient` 是对 reqwest 的可复用封装，可克隆（内部为 `Arc<RwLock<...>>`）：

- **`HttpClientConfig` 默认值**：connect_timeout 30s、read_timeout 60s、max_redirects 10、`enable_cookies: true`、`danger_accept_invalid_certs: false`、user_agent None、代理 Direct（http_client.rs:79-101）。
- **客户端实例管理**：一个直连 `direct_client`，加上按解析结果（代理 URL + 用户名 + 密码）为 key 的 `proxy_cache`，并持有 `ProxyResolver`。`client_for_url(target_url)` 对 Direct 直接返回直连客户端，其他策略调用 `resolver.resolve(&strategy, target_url)`——命中 PAC 结果缓存或 `proxy_cache` 则复用客户端，否则用 `apply_proxy` 构建并缓存；`None` 分支显式调用 `.no_proxy()`，确保 Direct 与绕过代理的请求不受环境变量影响。`UseSystem` 不做系统代理结果缓存，每个新下载的新解析都会重新读取 Windows 系统代理，因此系统代理开关/服务器变更无需保存设置或重启即可生效。`update_config()` 校验代理策略、重建直连客户端、清空 `proxy_cache`，同时调用 `resolver.clear()`。
- **请求头构建与跨源凭据剥离**（`build_headers`、`RequestCredentials::for_target_url`）：User-Agent 默认 `DEFAULT_USER_AGENT`（Chrome 120 UA），凭据可覆盖；自定义头会跳过 `Host`（保证重定向正确）；插入 `Accept-Encoding: identity`（使 `Content-Length` 与字节范围对应原始字节）；gzip/deflate/brotli 压缩禁用发生在客户端构建层（`no_gzip()/no_deflate()/no_brotli()`）；用户名/密码走 Basic 认证 base64 头；可选 `Range` 头。`RequestCredentials::for_target_url(target_url)` 在目标 URL 与初始 `self.link` 不同源（或任一 URL 无法解析）时自动剥离 `Authorization`、`Proxy-Authorization`、`Cookie`、`Cookie2` 头及 HTTP Basic `username`/`password`，同时保留 `User-Agent`、`Referer` 与其他非敏感自定义头，防止 HLS 跨源变体/分段请求泄露凭据。
- **`HttpResponseInfo`**：从响应提取状态码、最终 URL（重定向后）、全部头（键小写化）、`content_length`、`content_range`、`total_length`（206 时优先取 Content-Range 的 full size）、`is_partial`、`resume_support`（206 且带 full_size，或 200 且 `accept-ranges: bytes` 且有 content-length）、`is_web_page`、mime 类型、文件名（`Content-Disposition` 优先，否则从 URL 提取；HTML 目标强制 `.html` 扩展名）、etag、last-modified、401 与 Basic 认证标记。
- **`probe()` 探测策略**：先 HEAD —— 若 2xx 且 `accept-ranges: bytes` 带长度则采信；`accept-ranges: none` 采信不可续传；无 accept-ranges 头时用 `GET Range: bytes=0-0` 确认（并把 HEAD 的元数据补进结果）。HEAD 失败（400/403/405/501）时退化到 1 字节 Range GET；Range GET 返回 416 且 full_size=0 时视作 0 字节空文件；最后兜底普通 GET（拿到头即丢弃 body）。
- 另有 `parse_last_modified_ms`（RFC2822 → 毫秒时间戳）。
- **代理解析（proxy_resolver.rs）**：
  - `ProxyResolver::validate` 检查策略本身：Manual 校验主机/端口、类型与用户名密码组合；PAC 只接受 `http://`/`https://` 且不允许嵌入凭据的脚本 URL；Direct/UseSystem 始终合法。
  - `Manual` 直接用配置的主机/端口、类型和可选凭据构造代理 URL；目标 URL 命中 `manual.rules.is_excluded(target_url)`（`exclude_url_patterns` 以空白分隔，使用 `abdm_core` 的 `wildcard_match` 大小写不敏感匹配）时返回直连。
  - `UseSystem` 每次解析都经 `abdm_win::proxy::read_system_proxy()` 重新读取 `ProxyEnable`/`ProxyServer`/`ProxyOverride`/`AutoConfigURL`（不缓存系统代理解析结果）：存在 `AutoConfigURL` 时先调用 `abdm_win::proxy::resolve_pac_proxy_for_url(target_url, auto_config)`（结果按 `pac|{script}|{url}` 缓存）；PAC 评估失败仅记 warn 并回退注册表手工代理字段；无 AutoConfigURL 时用最新 `proxy_for_url()` 按协议/绕过规则选择。
  - `ByScript { script_path }` 规范化 PAC URL 后调用同一个 `resolve_pac_proxy_for_url`（结果按 `pac|{script}|{url}` 缓存）；URL 非法或 WinHTTP 评估失败记 warn 并直连，`Ok(None)`（DIRECT）也直连。
  - **缓存**：`ProxyResolver` 仅缓存 PAC 评估结果（key 为 `pac|{normalized_script}|{target_url}`，包括 `UseSystem` 的 `AutoConfigURL` 评估与 `ByScript`）；系统注册表/手工系统代理解析、Manual 与 Direct 均不缓存。`HttpDownloaderClient::update_config` 与 `UpdateService::update_proxy` 在代理设置保存/应用时清空缓存。

## 3. 落盘目标（destination.rs）

### 路径与临时文件

- `incomplete_file_path()`：在目标文件名后追加 `.dl-{id}.abdm.part`，对应 Kotlin `IncompleteFileUtil`。
- `assembling_temp_path()`：HLS 组装用的 `.assembling.tmp`。
- 两者都经过 `temp_path_with_suffix()`，按 UTF-16 单元截断文件名，遵守 Windows 单文件组件 255、全路径 259 的限制。
- `atomic_replace()`：rename 失败（目标存在，Windows 旧语义）时删除目标重试，最多 5 次、递增退避。
- `check_disk_space()`：通过 `abdm_win::shell::disk_free_space` 校验剩余空间，不足则 `NoSpaceInStorage`。

### SimpleDownloadDestination（HTTP 单文件多分片写入）

- 写入文件通常是 `.part` 临时文件（由 settings 的 `append_extension_to_incomplete_downloads` 决定），完成后原子改名为最终文件。
- `prepare_file()`：目录创建、磁盘空间检查、预分配目标长度——若 settings 开启稀疏文件且 NTFS 支持，用 `abdm_win::sparse_file` 创建稀疏文件，否则 `set_len` 常规预分配。特例：`expected_size < 0`（长度未知）时直接以 `truncate(true)` 打开并 `set_len(0)`，随后立即返回，不做长度比对（destination.rs:210-233）。文件已存在且长度不符时裁剪/截断；长度相等则直接复用（这是断点续传判断的基础，配合 `is_existing_file_valid()`）。
- **并发写入的关键点**：Windows 下 `write_at(offset, data)` 用 `FileExt::seek_write`、Unix 下用 `std::os::unix::fs::FileExt::write_all_at` 做 OS 级无锁定位写入，双平台均无需共享 `write_lock` 互斥锁，多个分片 worker 可并发写入互不重叠的字节区间。
- `finalize()`：flush → `sync_data` → 关句柄 → `.part` 原子改名为最终输出。Windows 上必须先关句柄才能 rename/删除。
- `move_output()`（改保存路径）、`cleanup_junk()`（删 `.part`）、`delete_output()`。

### SegmentedDownloadDestination（HLS 分段）

- 每个分段写入 `temp_dir/{segment_index}`（temp_dir 为引擎数据目录下的 `{id}` 子目录）；`append_mode()` 决定分段写入器是追加还是截断（引擎内 HLS 任务用 `append_mode=false`，因每次重试都整段重下）。
- 提供异步 I/O 辅助：`ensure_temp_dir_async`、`open_segment_writer_async`、`remove_segment_async`，供 HLS worker 在释放 `RwLock` 守卫后异步读写与清理分段文件，避免阻塞 Tokio 运行时线程。
- `assemble(ordered_ids)`：按序把分段文件拷贝进 `.assembling.tmp`（64KB 缓冲、按百分比回调进度），`sync_all()` 后原子改名到最终输出，删除整个临时目录。

## 4. Job 抽象与事件（job.rs / job_common.rs）

### `DownloadJob` trait

`HttpDownloadJob` 与 `HlsDownloadJob` 共同实现的接口：

```
id()              // 任务 ID
download_item()   // 当前 item 克隆
status()          // 运行时状态 DownloadJobStatus
downloaded_bytes()// 已下载字节合计（各分片/分段进度求和）
progress_snapshot() // 供监控使用的 JobProgressSnapshot 快照
output_file()     // 最终输出路径
boot()            // 幂等初始化：重建目标、从 part_storage 恢复持久化的分片/分段状态
boot_new()        // 轻量初始化：用于刚新建的任务，跳过磁盘 part_storage 读取（默认委托 boot()，Http/Hls 均覆写）
resume()          // 启动/续传（内部 spawn 协调器任务）
pause()           // 取消 token、等协调器退出、持久化
reset()           // 清临时文件与进度，回到 Added
on_removed()      // 清理临时文件，可选删最终文件
reload_settings() // 应用全局设置变化（如每任务限速）
update_item()     // 安全修改目录/文件名/线程数/限速/凭据
apply_extra_config()
current_parts()   // 返回持久化分片表示（供检查/测试）
save_state()      // 立即 flush 并持久化 item + parts
```

### `JobContext`

注入每个 job 的共享依赖：`download_storage`（下载列表存储）、`part_storage`（分片存储）、`global_speed_limiter`（全局限速器）、`download_data_folder`（HLS 临时目录根）、`settings`（可热更的 `RwLock<DownloadSettings>`）、`retry_base_delay`、`event_tx`（发回 manager 的 mpsc 通道）。

### 事件

- `JobEvent`（job → manager，mpsc）：Starting / Started / Paused / Failed / Completed / Changed。
- `DownloadManagerEvent`（manager → 外部订阅者，broadcast，容量 128）：JobAdded / JobStarting / JobStarted / JobPaused / JobError / JobCompleted / JobRemoved / JobChanged。manager 内部有一个 pump 任务把 `JobEvent` 转成 `DownloadManagerEvent`，并在 JobCompleted 时把 job 从活跃 map 移除。

### job_common 共享辅助

- `compute_retry_backoff()`：指数退避 `base_delay << (attempt-1)`，上限 `MAX_RETRY_BACKOFF = 5s`。
- `sleep_with_cancel()`：可被 CancellationToken 提前打断的 sleep。
- `consume_speed_limiters()`：对字节数同时向全局限速器与任务限速器申请额度，取两者较小额度，循环消费直到配额或额度耗尽。
- `persist_item_and_parts()`：在 `save_lock`（AsyncMutex）下先写 item 再写 parts，保证一次持久化的原子顺序。
- `mark_job_paused` / `mark_job_failed`：统一设置 `DownloadJobStatus::Canceled`（paused 为 `is_normal: true`）、清 `is_active`、持久化、发事件。
- `validate_folder_path()`：目录非空且可创建，否则 `InvalidPath`；`mark_completed()`：置 Completed 并写完成时间戳（job.rs:140-156）。
- `classify_worker_error()`：worker 尝试次数达到上限映射为 `TooManyError`；否则按 `is_retryable()` 决定是否重试。

### 错误分类（error.rs）

`EngineError` 的三个判定方法决定重试策略：

- `is_normal_cancellation()`：仅 `Cancelled`（用户主动暂停/取消）。
- `is_critical_validation()`：`LengthChanged`、`EtagChanged`、`GotWebPage`、`ServerResumeSupportChange`、`NoSpaceInStorage`、`UnsupportedHls` —— 校验性失败，**不重试**，直接失败。
- `is_retryable()`：reqwest 侧超时/连接/body/解码/request 类错误，HTTP 状态码仅 `408|429|500|502|503|504`（不是全部 5xx），`Io`，`ServerPartMismatch`。

## 5. HTTP 多连接下载与动态分片（http_downloader/）

### 5.1 协调器主循环（mod.rs `run_coordinator`）

每次 `resume()` spawn 一个协调器任务，循环结构：

1. 取消检查 → 已取消则走 `finish_paused`。
2. 所有分片已完成 → `finish_completed`。
3. `client.probe()` 探测 URL（可被取消）。失败进入重试判定。
4. `validate_probe_response()`：校验 ETag / 文件长度是否变化、是否返回 HTML 网页、续传能力是否变化；支持 HTML 目标特例（目标名本身是 .html/.htm 时允许网页，退化为单连接盲下载）。
5. `create_initial_parts_if_empty()`：首次划分分片（见 5.2）。
6. `prepare_destination_file()`：校验磁盘上已有 `.part` 文件、必要时重置未完成分片进度、预分配目标文件（状态 `PreparingFile`）。
7. `content_length == 0` 直接完成。
8. 置 `Downloading` 状态、持久化、发 `JobEvent::Started`，**并 spawn 一个每 5 秒（`AUTO_SAVE_INTERVAL`）周期的增量自动保存任务**（见第 7 节持久化）。
9. `run_part_pool()` 并发执行分片 worker。
10. 完成后按设置用服务器 `Last-Modified` 回写文件修改时间；根据结果走 paused / failed / completed。

重试判定 `handle_retry_or_fail`（prepare.rs）：本轮若比上次重试前多下载了字节，则失败计数清零（有进展就不算失败）；否则计数 +1；超过 `max_download_retry_count` 停止；否则进入 `Retrying` 状态并退避 sleep。

### 5.2 初始分片（prepare.rs `create_initial_parts_if_empty`）

按探测结果：

- 长度未知（`LENGTH_UNKNOWN` 或 <0）→ 单个盲分片 `RangedPart::new(0, None)`。
- 长度 0 → 单个已完成分片。
- 支持 Range（`concurrent_ok`）→ 用 `abdm_core::split_to_range(content_length, min_part_size, max_threads)` 切成多个区间分片。线程数取 item 的 `preferred_connection_count`，否则 settings 的 `default_thread_count`。
- 不支持 Range → 单个 `[0, len-1]` 分片。

### 5.3 分片池与动态分片（pool.rs）

`run_part_pool()` 维持并发度不超过目标线程数：

- `pick_next_or_split()`：优先取「未激活且未完成」的现成分片；若没有，且开启动态分片（`supports_concurrent && settings.dynamic_part_creation_mode`），则把**剩余量最大且可再分**的分片对半切开（`PartSplitSupport::split_part()`，最小粒度 `min_part_size`），新分片插回列表并按 `from` 排序，`split_count` 计数 +1。
- 动态分片的意义：某个大分片下载慢或失败时，把它拆小让空闲线程能接管剩余部分，避免长尾。
- 任一 worker 报非取消错误 → 记录 `first_error` 并取消整个子池（所有在跑的 worker 一起停），池退出后由协调器做整体重试判定。
- 全部完成后检查所有分片 `is_completed()`。

### 5.4 单分片 worker（part_worker.rs）

`run_single_part_worker`，每个分片最多尝试 `PART_MAX_TRIES = 8` 次：

- 支持并发时用 `Range: bytes={current}-{to}` 续传请求；不支持并发时发普通 GET（盲下载，写完即标完成）。
- 严格模式（`strict_download`，默认 true）下校验响应：非 206 → `ServerResumeSupportChange`；`Content-Range` 起点与分片起点不符 → `ServerPartMismatch`。
- 流式写入 `stream_part_body`：每个分片维护一个可复用的 **256 KiB 写缓冲区**，逐 chunk 读取时将已缓冲字节一并计入 `PartSplitSupport::how_much_can_read`（保证动态分片边界精确），过双限速器（全局 + 任务）后追加到缓冲；在缓冲满、距上次刷盘达 **250 ms** 空闲/陈旧截止时间、EOF、取消或出错时统一调用 `destination.write_at(write_offset, &write_buf)`，**仅在 `write_at` 成功后才推进 `part.current`**；首个 chunk 到达时 `tries` 归零（收到数据即认为连接健康）。
- 服务端提前断流：若 `is_blind() || !supports_concurrent || !strict_mode`（盲分片，或非并发/非严格模式）直接标完成；否则报 UnexpectedEof 触发重试。
- 失败分类同 `classify_worker_error`；最终失败把分片状态置 `Canceled`。

### 5.5 HttpDownloadJob 生命周期实现

- `boot()`：幂等（`booted` 原子交换）；重建 destination；从 `part_storage.get_parts()` 恢复 `Parts::Ranged` 列表，恢复到 ≥2 分片时直接认定支持并发。
- `resume()`：`is_active` 原子交换防重复启动；新建 `CancellationToken` 存起来，spawn 协调器。
- `pause()`：取消 token → await 协调器句柄 → 置 `is_active=false`；**仅当原状态为 `Downloading` 或 `Added` 时**才把 item 状态置 Paused（http_downloader/mod.rs:534-551），再关文件句柄、`save_state()`。
- `update_item()`：若输出路径变化且任务活跃，先 pause，`move_output()` 搬运已有文件，再重建 destination；若链接变化且活跃，pause 后重新 resume。
- `set_max_retries()` / `set_retry_base_delay()`：每任务级覆盖重试参数；`effective_max_retries()` 无覆盖时回落到 `settings.max_download_retry_count`，`effective_retry_base_delay()` 回落到 `ctx.retry_base_delay`（http_downloader/mod.rs:97-118）。

## 6. HLS M3U8 下载流程（hls_parser.rs / hls_downloader/）

### 6.1 M3U8 解析（hls_parser.rs）

纯函数解析，`parse_m3u8()` 依据是否含 `#EXT-X-STREAM-INF` 判定 master / media：

- **Master**：`VariantStream`（BANDWIDTH / AVERAGE-BANDWIDTH / RESOLUTION / CODECS / uri）；`best_variant()` 选带宽最高者。
- **Media**：`media_sequence`、`target_duration`、`end_list`、`segments`（`#EXTINF` 时长 + 标题 + index）、`#EXT-X-KEY` 加密信息、`#EXT-X-MAP` 初始化段、`#EXT-X-BYTERANGE`（省略 offset 时自动接上一段的结尾）。
- 加密检测：`is_encrypted()` / `first_encryption_method()`（METHOD 非 NONE）；`MediaPlaylist::total_duration()` 返回所有分段时长之和。
- 解析错误 `M3u8ParseError` 四个变体：`MissingHeader`（缺 #EXTM3U）、`InvalidLine`（属性语法非法）、`EmptyMasterPlaylist`（无变体）、`EmptyMediaPlaylist`（无分段）（hls_parser.rs:124-133）。
- `resolve_hls_url()`：相对 URI 相对播放列表最终 URL（重定向后）解析；`is_hls_content_type()` 识别 4 种 m3u8 MIME。

### 6.2 播放列表获取（hls_downloader/prepare.rs）

`fetch_media_playlist()`：

- 循环最多 `MAX_MASTER_REDIRECT_DEPTH = 4` 层：GET 播放列表 → 若 Content-Type 非 HLS 且 body 可能超大则拒绝（防误把视频文件当播放列表）；body 上限 `MAX_HLS_PLAYLIST_BYTES = 4MB`；必须为合法 UTF-8。
- 解析为 Master → 取 `best_variant()` 解析相对 URL 并通过 `RequestCredentials::for_target_url` 按目标源裁剪凭据后继续下一轮；解析为 Media → **加密播放列表直接报 `UnsupportedHls`（不做解密）**，返回 `(final_url, media)`。

`build_segments_from_playlist()`：把 Media 播放列表转为运行时 `SegmentRuntime` 列表；若含 `#EXT-X-MAP`，init 段作为第 0 个「分段」排在最前（id 从 `media_sequence - 1` 起）；每个 URI 都解析为绝对地址。分段 id 即 `segment_index`，用于临时文件命名。

`revalidate_existing_segments()`（异步）：续传时将单次 `std::fs::read_dir` 目录扫描放入 `tokio::task::spawn_blocking`，批量核验持久化中标记为已完成的分段临时文件是否仍在磁盘上，缺失则重置进度（防残留状态导致组装缺文件）。

### 6.3 并发分段下载（hls_downloader/mod.rs + segment_worker.rs）

`HlsDownloadJob` 的协调器与 HTTP 下载器结构类似，但池逻辑更简单（无动态分片）：

1. segments 为空 → `fetch_media_playlist` + `build_segments_from_playlist`，同时把播放列表总时长写入 `item.duration`；segments 非空（续传）→ `revalidate_existing_segments().await`。
2. 全部完成 → 直接组装。
3. 置 Downloading、持久化、发 Started，进入 `run_segment_pool`：并发度为 `preferred_connection_count` 或默认线程数，按序取未激活未完成分段 spawn `download_single_segment`，每段均经 `base_creds.for_target_url(&seg_url)` 按源作用域构造凭据（跨源自动剥离认证头与 Cookie）；任一失败取消整个池。
4. `download_single_segment`：每段最多 `SEGMENT_MAX_TRIES = 6` 次尝试。每次尝试在释放 `RwLock` 守卫后异步打开分段文件（truncate），经 **64 KiB `tokio::io::BufWriter<tokio::fs::File>`** 流式写盘并过双限速器，实时更新 `seg.current`；成功则异步 `flush()`（不做逐段 `sync_data()`，由最终组装 `assemble` 统一 `sync_all()` 保证持久性）并标 `is_completed`；失败/取消先 drop 写入句柄再调用 `remove_segment_async` 清理分段临时文件并重试。

### 6.4 组装与完成

所有分段完成后 `finish_completed` 在 `spawn_blocking` 中执行 `SegmentedDownloadDestination::assemble()`：按 `segment_index` 升序拼接到 `.assembling.tmp`（init 段 id 最小，天然排在最前），sync 后原子改名为最终文件，删除临时目录。成功后写入 `content_length`（实际字节数）、置 Completed、持久化、发 Completed 事件。

HLS 与 HTTP 的关键差异：HLS 分段是「整段文件」粒度，无跨段断点续传（未完成段重来），也不做 ETag/长度校验；断点粒度就是「哪些分段已下载完」。

## 7. 持久化时机

持久化统一走 `persist_item_and_parts()`（`save_lock` 串行化）：先 `download_storage.update(item)`，再 `part_storage.set_parts(id, parts)`。HTTP 任务在生命周期边界（`start`、`pause`、`fail`、`complete`、`retry`、`save_state`）持久化前会先 `destination.flush()`（`sync_data`），把已下载字节落盘，保证「持久化记录的进度 ≤ 磁盘上真实进度」；而下载期间的定时自动保存走 `persist_periodic_if_changed`，**跳过文件 `sync_data()`**，并在 `(item, parts)` 与上次保存一致时跳过冗余元数据重写。

触发持久化的时机：

| 时机 | HTTP | HLS |
|---|---|---|
| 进入 Downloading 前 | ✅（含文件 flush） | ✅ |
| 下载期间定时自动保存 | ✅ 每 5 秒增量保存（`AUTO_SAVE_INTERVAL`，跳过 `sync_data` 与未变化快照，随取消停止） | ❌ 无定时保存 |
| 整体重试判定后 | ✅（含文件 flush） | —（HLS 无任务级重试） |
| 暂停（pause / finish_paused） | ✅（含文件 flush） | ✅ |
| 失败（finish_failed） | ✅（含文件 flush） | ✅ |
| 完成（finish_completed） | ✅（含文件 flush） | ✅（`assemble` 含 `sync_all`） |
| reset / update_item / save_state | ✅（含文件 flush） | ✅ |

HLS 任务在 `update_item` 之外的下载期间不周期落盘，进程崩溃时其分段进度以最后一次持久化为准；未完成分段本就整段重来，因此安全。HTTP 任务每 5 秒增量落盘元数据且生命周期边界完整刷盘，既减少高频 fsync 开销，又保证崩溃后 `.part` 与持久化进度接近实时。

`manager.boot()` 时从 `download_storage` 加载所有非 Completed 的 item 并逐个 `job.boot()`（幂等恢复分片/分段状态），实现重启续传。

## 8. 任务生命周期总览

```mermaid
stateDiagram-v2
    [*] --> Added: add_download (查重/改名/入库)
    Added --> Resuming: resume()
    Resuming --> Downloading: probe+校验+prepare 通过
    Downloading --> Paused: pause() / cancel token
    Paused --> Resuming: resume() (从持久化分片续传)
    Downloading --> Retrying: 可重试错误 (退避 sleep)
    Retrying --> Downloading: 重试成功
    Retrying --> Error: 超过 max_retries 或关键校验失败
    Downloading --> PreparingFile: finalize/组装
    PreparingFile --> Finished: 原子改名成功
    Finished --> Added: reset()
    Error --> Resuming: resume()
    Finished --> [*]: remove(also_remove_file)
```

`DownloadJobStatus`（core 定义）与 `DownloadStatus`（item 持久化状态）两层并行：前者是运行时细粒度状态（Idle/Resuming/Downloading/Retrying/PreparingFile/Finished/Canceled），后者是 UI/存储粗粒度状态（Added/Downloading/Paused/Completed/Error）。job 在状态切换时同步维护两者，如 pause 时 item 状态置 Paused、job 状态置 `Canceled{reason:"paused", is_normal:true}`。

## 9. DownloadManager（manager.rs）

`DownloadManager` 是引擎的门面，持有：download_storage 与 part_storage 两种文件存储（`FileDownloadListStorage` / `FilePartListStorage`，均基于 `TransactionalFileSaver`；queue_storage 由 `QueueManager` 内部持有，manager 不直接持有，manager.rs:77-91）、`QueueManager`、全局限速器、settings（`RwLock`，可热更）、`DownloaderRegistry`（按 `DownloadItem::Http` / `::Hls` 变体创建对应 job）、活跃 job map、item 上下文 map（来源队列等附加信息）、broadcast 事件发送器 + mpsc job 事件泵。

主要 API 行为：

- **`from_config` / `new_with_scheduler_config`**：确保存储目录、构造文件存储（含 `per_host_settings.json` 加载）、HTTP 客户端、data 目录与后台 `QueueScheduler` 后组装。`DownloadManagerConfig` 默认：`StoragePaths::default_paths()`、`DownloadSettings::default()`、`HttpClientConfig::default()`、`retry_base_delay` **250ms**。
- **`boot()`**：队列 boot + 恢复所有非 Completed 任务的 job + 启动后台队列调度器。
- **`add_download(props)` / `add_downloads_batch(props_list)`**：
  - 单条 `add_download` 校验 item、目录可建、文件名合法（Windows 非法字符自动 sanitize），并按匹配到的每主机规则补齐未显式设置的字段（`apply_host_rule_to_download_item`）；`add_lock` 串行化下做查重（按目标路径），按 `OnDuplicateStrategy` 处理：`AddNumber`（`pick_unique_name` 生成 `stem_N.ext`，同时避开磁盘文件与库内名字）、`Override`（删旧任务与磁盘文件）、`Abort`（报 `DuplicateAbort`）。分配 id、入库、创建并 boot job、可选入队、发 `JobAdded`。
  - 批量 `add_downloads_batch` 借助惰性填充的内存查重索引，在单次 `reserve_id_range` + `add_batch`（目录级 `sync_dir`）内完成整批校验、批内重复路径消解（支持 `AddNumber`/`Override`/`Abort` 及单条错误隔离）、轻量 `job.boot_new()` 与 `QueueManager::add_batch_to_queue` 批量入队，大幅降低大批量导入时的磁盘 fsync 与枚举开销。
- **全局并发上限、批量恢复与等待队列**：`start` / `resume` / `resume_all` 均强制遵守 `max_concurrent_downloads`；`resume_all()` 恢复全部未完成的可恢复（暂停/出错/已添加）任务并跳过已完成项；当前活跃数已达上限时把任务加入 FIFO 等待队列（`is_waiting`、`waiting_ids`、`active_or_waiting_count`），待有活跃任务暂停/完成/出错/移除或上调并发上限时自动提拔等待任务启动。
- **每主机下载规则**：`per_host_settings` / `set_per_host_settings` / `reload_per_host_settings` / `match_per_host_settings` 管理 `per_host_settings.json` 内存副本；`probe_url` 与新加/启动任务均自动应用匹配规则（精确主机优先于通配符，不覆盖显式凭据/头/线程数/限速）。
- **队列控制与调度事件**：`start_queue`、`stop_queue`、`is_queue_running`、`running_queues`、`has_unfinished_work_in_running_queues`、`subscribe_queue_events`。
- **校验和与凭据更新**：`change_config`、`update_credentials`、`update_credentials_and_checksum`、`update_file_checksum`；HTTP 任务改链接时会自动 pause→resume。
- **睡眠前准备与关闭**：`pause` / `pause_all` / `prepare_for_sleep`（暂停活跃任务、刷盘并释放防休眠守卫，供系统睡眠/休眠电源动作调用）/ `shutdown`（停止调度器并对全部 job 依次 pause + save_state）。
- **其余公共方法**：`probe_url`、`list_downloads` / `get_download`、`get_job` / `get_job_status` / `get_active_count`、`reset`、`update_settings` / `limit_global_speed` / `reload_settings`、`active_job_snapshots`、`remove(id, also_remove_file)`、`wait_for_download(id)`。
- **事件泵**：pump 任务把 job 的 `JobEvent` 映射为 `DownloadManagerEvent`，补上 context，在终态时推进等待队列并在 `JobCompleted` 时从活跃 map 移除 job（存储中 item 保留）；manager Drop 时 abort 泵任务。

## 10. 后台队列调度器（queue_scheduler.rs）

由 `DownloadManager` 拥有的后台 Tokio 调度器，脱离 GUI 帧率限制，即使主窗口最小化到托盘仍能准时启停队列：

- **`SchedulerClock` / `SystemClock`**：抽象壁钟时间与本地调度时间计算，生产环境基于 `chrono::Local`，测试可注入可控虚拟时钟。
- **`SchedulerConfig`**：默认 `max_sleep_chunk = 30s`（分段休眠以检测时钟漂移）、`clock_jump_threshold_ms = 5_000`（识别系统休眠唤醒/DST/手动改时钟）、`stale_boundary_grace_ms = 60_000`（超过宽限期的陈旧边界直接跳过而非误触发）。
- **纯规划函数 `plan_queue_starts` → `QueueTickPlan`**：按队列 `max_concurrent` 计算待启动任务列表，并在 `stop_queue_on_empty || queue.power_action.is_active()` 且无剩余未完成项时标记 `stop_queue = true`。
- **跨午夜窗口与防休眠**：正确处理 `start_time > end_time` 的跨午夜停止边界（对应 `ScheduleTimes::is_within_window`），监听 `QueueManager::subscribe_changes()` 实时重算边界，并在有运行中队列时持有 `KeepAwakeGuard`。

## 11. 进度监控（monitor.rs）

- **`SpeedTracker`**：每 id 记录上一次 `(bytes, Instant)`，算瞬时速度；维护最近 5 次（`SPEED_HISTORY_WINDOW`）滑窗算平均速度。字节计数回退（任务重置）时按当前值/时长重算。`retain_ids` 清理已消失任务。
- **`compute_eta_seconds`**：`(content_length - progress) / speed`；长度未知或速度 0 时 None。
- **`compute_percent`**：0..=100；total 为 `LENGTH_UNKNOWN` 时 None。
- **`UiPart`**：单个分片/分段的 UI 表示；`part_space` 为该分片占总量的比例（HTTP 按长度占比，HLS 按 1/总分段数），供分段进度条布局。`from_ranged`（HTTP 分片）与 `from_segment`（HLS 分段）两种构造。
- **`build_processing_state`**：把 job 的 `JobProgressSnapshot` 组装为 `ProcessingDownloadItemState`（含速度/平均速度/ETA/percent/是否 HLS/分段计数）。HLS 且总长未知时 percent 退化为「已完成分段数/总分段数」。非活跃任务速度显示为 0。
- **`DownloadMonitor::start(manager, poll_interval)`**：事件驱动 + 按需轮询 + **已完成列表缓存（`completed_cache`）**。仅当存在活跃/等待中下载（`should_poll_snapshot`）时才启用周期 ticker（`MissedTickBehavior::Skip`），空闲时不空转；收到 `DownloadManagerEvent` 时立即刷新，仅当事件可能影响已完成列表（完成/删除/重置/lagged）时才重读磁盘重建 `completed_cache`。产出 `MonitorSnapshot{active, completed, total_speed, active_count}` 经 `watch` 通道发布。UI 侧 `subscribe()` 拿 `watch::Receiver`，`snapshot()` 取当前值，`refresh_now()` 强制刷新，`set_use_average_speed()` 切换 ETA 算法。Drop/`stop()` 取消监控任务。

## 12. 与 abdm-core 的接口关系

`abdm-engine` 不含数据模型与存储实现，全部来自 `abdm-core`（引擎是其消费方）：

| 来自 abdm-core 的内容 | 引擎中的用途 |
|---|---|
| `DownloadItem`（`Http` / `Hls` 变体）、`HttpDownloadItem`、`HlsDownloadItem` | 任务配置与状态载体；job 内部持 `RwLock` 副本 |
| `DownloadId`、`DownloadStatus`、`DownloadJobStatus` | 任务标识与状态机 |
| `RangedPart`、`PartSplitSupport`、`FixedMinPartSize`、`MediaSegment`、`Parts`、`PartDownloadStatus` | HTTP 分片状态与动态对半切分（`split_to_range`、`split_part`、`how_much_can_read`、`advance_current`）；HLS 分段状态 |
| `DownloadListStorage` / `PartListStorage` / `QueueStorage`（trait）+ `File*` 实现、`TransactionalFileSaver` | 持久化后端；manager 注入 job 的 `JobContext` |
| `SpeedLimiter` | 全局与每任务限速（令牌额度式 `acquire`） |
| `DownloadSettings` | 线程数、最小分片、动态分片开关、稀疏文件、`.part` 后缀、重试次数等热配置 |
| `QueueManager` / `QueueStorage` | 队列管理（manager 持有并暴露） |
| `ProxyStrategy` / `ProxyConfig`、`StoragePaths`、`NewDownloadItemProps`、`DownloadJobExtraConfig`、`OnDuplicateStrategy`、`DuplicateDownloadFilter` | 代理、路径、添加任务参数、查重策略 |
| 工具函数：`parse_content_range`、`extract_file_name_from_content_disposition`、`sanitize_windows_filename`、`is_valid_windows_filename`、`numbered_path`、`LENGTH_UNKNOWN` | 响应解析与文件名处理 |

反向依赖方向单一：engine → core / win，core 不感知 engine。engine 对外暴露的稳定接口是 `DownloadManager`（命令 + 事件订阅）与 `DownloadMonitor`（状态订阅），上层（GUI/CLI）只通过这两个入口操作下载。

## 章节清单

1. Crate 职责
2. HTTP 客户端（http_client.rs）
3. 落盘目标（destination.rs）
4. Job 抽象与事件（job.rs / job_common.rs / error.rs）
5. HTTP 多连接下载与动态分片（http_downloader/）
6. HLS M3U8 下载流程（hls_parser.rs / hls_downloader/）
7. 持久化时机
8. 任务生命周期总览
9. DownloadManager（manager.rs）
10. 后台队列调度器（queue_scheduler.rs）
11. 进度监控（monitor.rs）
12. 与 abdm-core 的接口关系