# abdm-core 文档

> 基于源码静态阅读（`crates/abdm-core/src` 全部 31 个 `.rs` 文件，不含 tests/），2026-12-28 按最新源码复核更新。文中所有行为描述均来自代码本身；与根 `README.md` 的差异在文末第 8 节说明。

## 1. Crate 职责总览

`abdm-core` 是 abdm-rs workspace（5 crate，edition 2021）中的纯领域层 crate：**下载任务模型、原子 JSON 持久化、队列管理、分类、应用设置、每主机下载规则、文件校验和、可移植路径变量、代理配置与通用工具**。它不做任何网络请求、不碰 UI，也不直接操作下载文件本身（落盘由 abdm-engine 负责）。

外部依赖（`Cargo.toml`）：`tokio`、`serde`/`serde_json`、`thiserror`、`uuid`、`url`、`chrono`、`tracing`、`dirs`、`parking_lot`、`async-trait`、`base64`、`hex`、`md-5`、`regex`、`sha1`、`sha2`。设计上大量类型标注「mirrors Kotlin …」，即对齐只读参考实现 `ab-download-manager`（Kotlin）的对应类型。

## 2. 模块清单与依赖关系

```mermaid
flowchart TD
    lib["lib.rs（re-export 全部公共 API）"]
    error["error.rs（CoreError / Result）"]
    di["download_item/（item, status, credentials, settings）"]
    part["part.rs（RangedPart, MediaSegment, Parts, PartSplitSupport）"]
    storage["storage/（transactional, paths, json_store, download_store, part_store, queue_store, config_stores）"]
    queue["queue/（mod, schedule）"]
    category["category.rs"]
    settings["settings.rs"]
    proxy["proxy.rs"]
    utils["utils/（6 个工具模块）"]

    di --> error
    part --> error
    settings --> di
    category --> utils
    proxy --> utils
    storage --> di
    storage --> part
    storage --> queue
    storage --> category
    storage --> settings
    storage --> proxy
    storage --> error
    queue --> di
    queue --> storage
    queue --> error
    utils --> error
    lib --> di & part & storage & queue & category & settings & proxy & utils & error
```

模块清单（`lib.rs` 全部 `pub mod`）：

| 模块 | 文件 | 职责 |
| --- | --- | --- |
| `error` | `error.rs` | `CoreError` 枚举 + `Result<T>` 别名 |
| `download_item` | `download_item/{mod,item,status,credentials,settings}.rs` | 下载任务及其状态、凭据、运行时设置 |
| `part` | `part.rs` | 分片/媒体分段模型与动态分片支持 |
| `storage` | `storage/`（7 文件） | 原子 JSON 持久化层 |
| `queue` | `queue/{mod,schedule}.rs` | 队列模型（含 `PowerAction`）、队列管理器（含 `QueueChange` 广播）、定时调度 |
| `category` | `category.rs` | 下载分类、自动归类与路径重定位（`rebase_*`） |
| `checksum` | `checksum.rs` | 文件校验和解析、规范化、比对与流式计算（SHA-256 / SHA-512 / SHA-1 / MD5） |
| `path_vars` | `path_vars.rs` | 可移植路径变量展开与收缩（`$DOWNLOAD` / `$HOME` / `~` / `%USERPROFILE%`） |
| `per_host_settings` | `per_host_settings.rs` | 按主机下载规则匹配（精确优先于通配符）、校验与非破坏性应用到 `DownloadItem` |
| `settings` | `settings.rs` | 全局应用设置、`PerHostSettingsItem` 数据结构、默认路径 |
| `proxy` | `proxy.rs` | 代理配置模型 |
| `utils` | `utils/`（6 文件） | 文件名提取、重复处理、限速器、通配符等 |

`error.rs` 定义 `CoreError`：`Io`、`Json`（均由 `#[from]` 自动转换）、`InvalidUrl`、`InvalidArgument`、`NotFound`、`DuplicateTarget`、`Encoding`、`Queue`、`Storage`，用 `thiserror` 生成错误消息；`Result<T> = std::result::Result<T, CoreError>`。

## 3. 核心数据结构

### 3.1 DownloadItem（`download_item/item.rs`）

`DownloadId = i64`；`LENGTH_UNKNOWN = -1`（对齐 Kotlin `IDownloadItem.LENGTH_UNKNOWN`）。

两个具体任务结构 `HttpDownloadItem` 与 `HlsDownloadItem`，加上多态枚举：

```rust
#[serde(tag = "type")]
pub enum DownloadItem {
    #[serde(rename = "http")] Http(HttpDownloadItem),
    #[serde(rename = "hls")]  Hls(HlsDownloadItem),
}
```

JSON 字段名用 camelCase rename（`contentLength`、`dateAdded`、`startTime`、`completeTime`、`serverETag`、`preferredConnectionCount`、`speedLimit`、`fileChecksum`、`downloadPage`、`userAgent`），可选项 `skip_serializing_if`，与 Kotlin 持久化格式兼容。

**HttpDownloadItem 字段**：`id`、`folder`、`name`、`link`、`headers`、`username`、`password`、`download_page`、`user_agent`、`server_etag`、`content_length`（默认 -1）、`date_added`、`start_time`、`complete_time`、`status`、`preferred_connection_count`、`speed_limit`、`file_checksum`。

**HlsDownloadItem 字段**：与 HTTP 版基本相同，但无 `server_etag`，另有 `duration: Option<f64>`（媒体总时长）。

两者都提供 `from_credentials`（初始状态 `Added`、`date_added` 取当前 UTC 毫秒）、`validate()`（校验 link 为合法 HTTP/HTTPS URL）、`apply_credentials()`/`credentials()` 互转。

`DownloadItem` 枚举通过 `delegate_item!` 宏把全部公共字段访问器（`id`、`folder`、`name`、`file_path`、`link`、状态与时间字段、`speed_limit`、`file_checksum` 等）委托到两个变体；`file_path()` 返回 `folder/name` 拼接。`apply_credentials` 只在变体类型匹配时生效，类型不匹配时静默忽略。

### 3.2 状态机（`download_item/status.rs`）

持久化状态 `DownloadStatus`（serde 序列化，`Default = Added`）：

```
Error / Added(默认) / Paused / Downloading / Completed
```

运行时任务状态 `DownloadJobStatus`（不序列化，对齐 Kotlin `DownloadJobStatus`）：

- `Downloading`
- `Retrying { time_until_retry_ms }`
- `Resuming`
- `PreparingFile { percent: Option<i32> }`
- `Canceled { reason, is_normal }`
- `Idle`
- `Finished`

`DownloadJobStatus` 的方法：

- `order()`：活跃类（Downloading/Retrying/Resuming）= 0，PreparingFile = 1，Canceled/Idle = 2，Finished = 3 —— 用于排序/优先级。
- `as_download_status()`：持久化映射 —— Downloading/Resuming/PreparingFile → `Downloading`；Retrying → `Paused`；Canceled 且 `is_normal` → `Paused`，否则 → `Error`；Idle → `Added`；Finished → `Completed`。
- `is_active()`：Downloading/Retrying/Resuming/PreparingFile 为活跃。
- `can_be_resumed()`：仅 `Canceled` 与 `Idle`。

`DownloadJobExtraConfig`（tag = "type"）：`None`（默认）或 `Hls { variant_url, duration }`，供引擎侧按类型携带额外配置。

`DownloadItemContext`：创建时的任意上下文标记 —— `added_by`/`resumed_by`/`stopped_by`（来源标识字符串）、`queue_id`、`extra: HashMap<String,String>`。全部可序列化、均有默认值。

### 3.3 凭据（`download_item/credentials.rs`）

`validate_http_url(link)`：用 `url::Url` 解析，仅接受 `http`/`https` 且有 host，否则 `CoreError::InvalidUrl`。

`HttpDownloadCredentials` 与 `HlsDownloadCredentials` 字段完全同构：`link`、`headers`、`username`、`password`、`download_page`、`user_agent`，各带 `new()` 与 `validate()`。

`DownloadCredentials` 为 tag = "type"（`http`/`hls`）的多态枚举，用 `delegate_cred!` 宏委托所有 getter 与 `validate()`，并提供两个 `From` 实现。

### 3.4 运行时设置（`download_item/settings.rs`）

`DownloadSettings`（对齐 Kotlin `DownloadSettings`，引擎消费的裁剪版）：`default_thread_count`（默认 8）、`dynamic_part_creation_mode`（默认 true）、`use_server_last_modified_time`、`global_speed_limit`（0 = 不限速）、`use_sparse_file_allocation`（默认 true）、`min_part_size`（默认 512 KiB）、`max_download_retry_count`、`append_extension_to_incomplete_downloads`。常量：`MIN_ALLOWED_MIN_PART_SIZE = 1024`、`MAX_ALLOWED_MIN_PART_SIZE = 2 GiB`。

`NewDownloadItemProps`（不序列化）：向管理器添加任务时的入参包 —— `download_item`、`extra_config`、`on_duplicate_strategy`、`context`。

### 3.5 分片模型（`part.rs`）

- `PartDownloadStatus`：`Idle`（默认）/ `Canceled { reason, is_normal }` / `Completed` / `Connecting` / `ReceivingData`；`is_active()` = Connecting 或 ReceivingData。
- `RangedPart`：HTTP 字节范围分片，`from`/`to`（闭区间，`to = None` 表示 blind 未知上界）/`current`。方法：`how_much_proceed()`（current - from）、`remaining_length()`、`part_length()`、`percent()`、`is_completed()`（current > to）、`set_blind_as_completed()`（把 blind 分片的 to 设为 current - 1）、`range()`、`get_id()`（= from）。
- `MediaSegment`：HLS 单个分段，`segment_index`、`link`、`duration`、`is_completed`、`length`、`current`（`#[serde(skip)]` 不持久化）。
- `Parts`（tag = "type"）：`Ranged { list: Vec<RangedPart> }`（JSON tag `ranges`）或 `MediaSegments { list }`（tag `mediaSegments`）；`downloaded_bytes()` 汇总两种形态的已下载字节。
- `MinPartSizeProvider` trait + `FixedMinPartSize`：热循环中取最小分片大小，注释要求实现必须快且不阻塞；任意 `Fn() -> i64` 也实现了该 trait。
- `PartSplitSupport`：线程安全（`parking_lot::Mutex`）的动态分片协调器，对齐 Kotlin `PartSplitSupport`：
  - `safe_zone` 表示当前读线程可安全读取的最高偏移，初始为 `current - 1`；
  - `SAFE_ZONE_SIZE = 128 * 8192`（1 MiB）为每次安全区扩展步长；
  - `how_much_can_read(expand_to_buffer_size, try_to_extend_safe_zone)`：剩余安全区不足时先尝试扩展再返回；
  - `split_part()`：当 `(safe_zone..=to)` 的上半段 ≥ `min_part_size` 时切出新 `RangedPart`（`divide_delta` 向上取整对半），原分片 `to` 收缩到 safe_zone 侧；blind 分片不可分。
- `split_to_range(size, min_part_size, max_part_count)`：把总长切成至多 `max_part_count` 个连续闭区间，每段尽量 ≥ `min_part_size`（实际段数 = min(max_part_count, ceil(size/min_part_size))，余数摊到前几段）；参数 < 1 时返回 `InvalidArgument`。

## 4. 原子 JSON 存储层（`storage/`）

### 4.1 TransactionalFileSaver（`transactional.rs`）

所有持久化的底座。写入流程（`write_text`）：

1. `create_dir_all` 父目录；
2. 在同目录创建 `<name>.<uuid>.tmp` 临时文件；
3. 写入 → `flush` → `sync_all`（fsync）→ 关闭；
4. `fs::rename` 原子替换目标文件，**共 4 次尝试**（1 次初始 + 最多 3 次重试），重试间隔依次 10/20/30 ms —— 注释说明这是为应对 Windows 上杀软/索引器造成的短暂 sharing violation（`transactional.rs` 的 `rename_atomic_with_retry`）；
5. 失败则删除临时文件。

`new()` 为 pretty JSON，`compact()` 为紧凑 JSON。`write_object`/`read_object` 走 serde_json；`read_object` 反序列化失败时先 `tracing::warn!` 再返回 `CoreError::Json`。`read_text` 对 NotFound 返回 `Ok(None)`。

批量写入原语（用于同一目录内批量原子写入，避免逐文件 fsync 放大延迟）：
- `write_text_unsynced` / `write_object_unsynced`：同样走临时文件 + `flush` + 原子重命名，但跳过单文件 `sync_all()`；单条 `write_text`/`write_object` 仍保留完整 `sync_all()`；
- `sync_dir(dir)`：Unix 上打开目录并 `sync_all()` 刷新目录项元数据，Windows 等不支持目录 `sync_all` 的平台为 no-op，供批量写入结束后统一同步一次。

### 4.2 StoragePaths（`paths.rs`）

以 `base_dir`（默认 `%LOCALAPPDATA%\ABDM-rs`，来自 `settings::default_app_data_dir`）为根的目录布局：

| 路径 | 用途 |
| --- | --- |
| `downloads/` | 每个任务一个 `<id>.json` + `last_id.txt` |
| `parts/` | 每个任务一个 `<id>.json`（分片列表） |
| `queues/` | 每个队列一个 `<id>.json` |
| `categories.json` | 全部分类（单个数组） |
| `per_host_settings.json` | 按主机设置数组 |
| `settings.json` | 应用设置 |
| `proxy.json` | 代理配置 |

`ensure_dirs()` 创建 base 与三个子目录。

### 4.3 json_store.rs 公共机制（`pub(super)`）

- `spawn_storage_io(f)`：用 `tokio::task::spawn_blocking` 执行阻塞 IO，join 错误映射为 `CoreError::Storage`。所有存储方法都经它把同步文件操作包装成 async。
- `remove_file_if_exists`：忽略 NotFound 的删除。
- `list_numeric_json_ids(folder)`：列出目录内 `<数字>.json` 文件名并排序返回 id（目录不存在返回空）。
- `JsonFileStore`：单文件配置存储的复用骨架（`tokio::sync::Mutex` 串行写 + spawn_blocking），提供 `exists`/`read_text_opt`/`read_opt`/`read_or_default`/`write`。

### 4.4 download_store.rs（`FileDownloadListStorage`）

实现 trait `DownloadListStorage`：`get_all`/`get_by_id`/`add`/`update`/`remove_by_id`/`get_last_id`/`next_id`，以及批量方法 `reserve_id_range(count)` 与 `add_batch(items)`（trait 提供逐条默认实现，`FileDownloadListStorage` 覆盖为批量优化实现）。

- 每任务一文件 `downloads/<id>.json`；`last_id.txt` 记录最大 id。
- 锁设计：全局 `add_lock`（tokio Mutex，保护 id 分配、单条/批量 add）+ 每 id 一把 `Arc<Mutex<()>>`（`parking_lot` 保护的 HashMap，按 id 惰性创建），`get_by_id`/`update`/`remove_by_id` 只锁对应任务。
- `get_last_id`：`last_id.txt` 读不到时回退为目录内最大数字 id，并把该值写回文件（自修复）。
- `next_id`：持 `add_lock`，读 last_id + 1 并写回 —— id 分配串行化。
- `reserve_id_range(count)`：在单次 `add_lock` + `spawn_storage_io` 内连续预留 `count` 个递增 id，仅持久化一次 `last_id.txt`。
- `add_batch(items)`：在单次 `add_lock` + `spawn_storage_io` 内用 `write_object_unsynced` 写入每个 `<id>.json`，随后调用一次 `sync_dir(&folder)` 完成目录级持久同步。
- `get_all` 跳过损坏文件（warn 后忽略），按 id 排序返回。

### 4.5 part_store.rs（`FilePartListStorage`）

trait `PartListStorage`：`get_parts`/`set_parts`/`remove_parts`/`clear`。每任务 `parts/<id>.json`；`clear` 删除目录内全部文件（目录不存在视为空）。无额外锁（依赖 TransactionalFileSaver 的单文件原子替换）。

### 4.6 queue_store.rs（`FileQueueStorage`）

trait `QueueStorage`：8 个方法（ids/queues 全量读写、单队列增删改查）。每队列 `queues/<id>.json`，一把 tokio Mutex 串行化所有写操作。`get_queue` 不存在时返回 `CoreError::NotFound`；`add_queue` 直接委托 `update_queue`（原子替换语义下新增即覆写）；`set_all_queues` 先删目录内全部 `.json` 再逐个写入；`get_all_queues` 跳过读不了的队列（warn）。

### 4.7 config_stores.rs（四个单文件配置存储）

都基于 `JsonFileStore`，读不到文件时回退 `Default`（`FileProxyStorage` 读不到 `proxy.json` 时回退 `ProxyData::install_default()`，即 `ProxyMode::UseSystem`；已显式保存的代理模式原样加载）：

| trait | 实现 | 文件 | 内容 |
| --- | --- | --- | --- |
| `CategoryStorage` | `FileCategoryStorage` | `categories.json` | `Vec<Category>`，另有 `is_categories_set()`（文件是否存在） |
| `PerHostSettingsStorage` | `FilePerHostSettingsStorage` | `per_host_settings.json` | `Vec<PerHostSettingsItem>` |
| `AppSettingsStorage` | `FileAppSettingsStorage` | `settings.json` | `AppSettings` |
| `ProxyStorage` | `FileProxyStorage` | `proxy.json` | `ProxyData` |

每个实现都有 `default_storage()`（用 `StoragePaths::default_paths()` + pretty saver）。

## 5. 队列调度（`queue/`）

### 5.1 QueueModel 与常量（`queue/mod.rs`）

- `DEFAULT_QUEUE_ID = 0`，`DEFAULT_QUEUE_NAME = "Main"`，`RESERVED_UNTIL_QUEUE_ID = 10`。
- `PowerAction`（`#[serde(rename_all = "camelCase")]`）：`None`（默认）/ `Shutdown` / `Sleep` / `Hibernate`；提供 `is_active()` 与 `severity()`（`Shutdown > Hibernate > Sleep > None`，用于并发触发时的去重升级）。
- `QueueModel`：`id`、`name`、`max_concurrent`（默认 2，serde `maxConcurrent`）、`queue_items: Vec<DownloadId>`（有序的任务 id 列表）、`scheduled_times: ScheduleTimes`、`stop_queue_on_empty`、`power_action: PowerAction`（serde `onCompletionPowerAction`）。`is_main()` = id == 0。
- `QueueEvent`（运行时事件，不序列化）：`QueueEndTimeReached`、`OnQueueBecomesEmpty`、`OnQueueStartTimeReached` —— 供上层（engine/app）按事件驱动定时启停与下载完成电源动作。
- `QueueChange`（广播变更通知，容量 64）：`Reloaded`、`Added { queue_id }`、`Updated { queue_id }`、`Deleted { queue_id }`，由 `QueueManager::subscribe_changes()` 订阅，驱动后台队列调度器实时重建定时边界。

### 5.2 QueueManager

内存态 `Vec<QueueModel>`（`parking_lot::RwLock`）+ `Arc<dyn QueueStorage>` 持久化；写路径统一为「改内存 → 落盘」（`update_queue` 闭包模式）。

- `boot()`：从存储加载并按 id 排序；若不存在 id=0 的 Main 队列则创建并持久化。
- `add_queue(name)`：新 id = max(现有最大 id, 10) + 1 —— **id ≥ 11**，为保留区留出空间。
- `delete_queue`：Main 队列不可删（`can_delete`）；先改内存再删文件。
- `add_to_queue` / `add_batch_to_queue`：任务只属于一个队列 —— 先在旧队列移除再追加到目标队列尾部；目标队列不存在返回 `NotFound`。`add_batch_to_queue(queue_id, ids)` 对批内 id 去重、一次性完成跨队列移出与目标队列追加，每个受影响队列仅持久化一次并广播一次 `QueueChange::Updated`。
- `remove_from_queue` / `remove_item_from_all_queues` / `clear_queue`：按 id 过滤或清空。
- `move_items(ids, diff)`：批量上下移（-1 上移，+1 下移）；`swap_items(idx_a, idx_b)` 交换两个位置。
- `set_max_concurrent` 强制 ≥ 1；`set_scheduled_times` 先 `validate()`（至少一天）。

### 5.3 move_queue_items（纯函数，对齐 Kotlin `DownloadQueue.move`）

对多个 id 按 `diff` 移动：移动目标索引排序去重；向下移动时逆序处理避免相互覆盖；用 `BTreeSet` 记录被「冻结」的索引 —— 目标越界或目标已被其他移动占用时该 id 保持原位；其余执行 `swap(index, new_pos)`。

### 5.4 ScheduleTimes（`schedule.rs`，对齐 Kotlin `ScheduleTimes`）

- `DayOfWeek`：七天枚举，serde 大写序列化并带 `Mon`/`Monday` 等 alias（兼容 Kotlin `kotlinx.datetime.DayOfWeek`）；`next()` 循环取下一天。
- `ScheduleTimes`：`days_of_week: BTreeSet<DayOfWeek>`、`start_time`/`end_time`（`NaiveTime`）、`enabled_start_time`/`enabled_end_time`。默认：全周七天、开始 02:30、结束 07:30、两个开关都关。
- `validate()`：至少选中一天，否则 `InvalidArgument`。
- `nearest_day_offset(now, target_time)`：从今天起（含今天，条件是当前时刻已过 target 则跳过今天）向后最多 7 天找到下一个启用日。
- `next_occurrence_ms(now, target_time)`：算出下次触发的 epoch 毫秒；用 `earliest().or(latest())` 处理 DST 歧义/不存在时间，无法解析返回 `Queue` 错误。`get_nearest_time_to_start/stop` 用本地时间 `Local::now()` 包装。
- `is_within_window(now)`：判断当前是否在配置的窗口内，三种情形（`schedule.rs`）：`start_time < end_time` 时要求今天是启用日且 `start ≤ t < end`；`start_time > end_time`（跨午夜窗口）时，`t ≥ start` 要求今天是启用日，`t < end` 则要求**昨天**是启用日，其余情况 false；`start_time == end_time` 时只要求今天是启用日（时刻不限）。

## 6. 分类、设置与代理

### 6.1 category.rs

- `Category`：`id`、`name`、`icon`、`path`、`use_path`（默认 true）、`accepted_file_types`（扩展名列表）、`accepted_url_patterns`（通配符列表）、`items: Vec<DownloadId>`。
- 匹配规则：`accept_file_name` 按扩展名后缀匹配（大小写不敏感，自动去前导 `.`）；无过滤器时一律通过。`accept_url` 用 `wildcard_match`。
- `default_categories(folder)`：6 个默认分类（Compressed / Programs / Videos / Music / Pictures / Documents，id 0-5），路径为默认下载目录下的同名子目录，各自带扩展名白名单（对齐 Kotlin `DefaultCategories`）。
- `auto_categorize(categories, file_name, url)`：筛选条件为 `has_filters() && accept_file_name(file_name) && url.map_or(!has_url_patterns(), |u| accept_url(u))` —— 分类必须至少配置一种过滤器且文件名匹配；**未提供 URL 时分类不得配置 URL 规则**，提供 URL 时按通配符匹配（分类没有 URL 规则时该条件自动通过）。返回第一个命中的分类，无匹配返回 None（不做兜底）。

### 6.2 settings.rs

- 常量：`DEFAULT_API_PORT = 15151`、`APP_DATA_FOLDER_NAME = "ABDM-rs"`。
- `SpeedLimitMode`：`Disabled`（默认）/ `Enabled` / `EnabledWhenBusy`；`SupportedSizeUnits`：二进制/十进制 × bits/bytes 四种（默认 `BinaryBytes`）。
- `PerHostSettingsItem`：按 host 覆盖 `username`/`password`/`user_agent`/`thread_count`/`speed_limit`（全部 Option，serde 时省略 None）。
- `AppSettings`（对齐 Kotlin `IAppSettingsModel`）约 40 个字段，涵盖：主题/语言/字体/UI 缩放、下载参数（`thread_count` 默认 8、`max_concurrent_downloads` 默认 3、重试 3、动态分片、稀疏文件、`min_part_size`）、限速（`use_speed_limit` + `speed_limit` 默认 256 KiB）、通知声音、`default_download_folder`（默认 用户下载目录/ABDM）、开机自启（`auto_start_on_boot` 默认 **true**，对齐原版）、API（默认启用、端口 15151、不做鉴权）、删除相关三项（取消时删部分文件、删除确认对话框「同时删除本地文件」预选项 `delete_local_file_by_default`，默认 **false**、磁盘已删除文件追踪）、单位、忽略 SSL 证书、默认使用分类、user_agent、加载时阻止添加、`request_timeout_secs`（30）、更新相关：`check_updates_on_startup` 与 `auto_download_updates`（默认都开）、`update_check_interval_hours`（默认 6，范围 1–168）、`update_download_throttle_hours`（默认 24，范围 1–720）、`auto_restart_after_update`（默认 **false**）。
- `AppSettings` 自定义 `Deserialize` 按字段容错（`from_json_value_lenient`）：缺失/类型错误/未知值只把该字段退回默认值，保留其余有效字段，对齐 Kotlin schema 的逐属性 `catch(default)`；随后 `sanitized()` 校正线程数（1..=256）、并发/重试上限 1024、限速不能为 0、`min_part_size` 夹在 [1 KiB, 2 GiB]、`api_port` ≤ 65000。`FileAppSettingsStorage::load` 对语法损坏的 JSON 记录 warn 后返回默认设置，而不是让整份配置错误上抛。
- 方法：`effective_global_speed_limit()`（Disabled → 0，否则 `speed_limit`）；`to_download_settings()` 把 AppSettings 投影为引擎用的 `DownloadSettings`（thread_count 至少 1，min_part_size clamp 到 [1 KiB, 2 GiB]）。
- `default_app_data_dir()`：`dirs::data_local_dir()/ABDM-rs`（失败回退当前目录）；`default_download_dir()`：系统下载目录（多级回退到 home/Downloads）。

### 6.3 proxy.rs

- `ProxyType`：`Http`（默认）/ `Socks`。
- `ProxyConfig`：type/host/port/username/password，默认 `127.0.0.1:2080` HTTP；`to_url_string()` 生成 `http://` 或 `socks5h://` 前缀 URL。
- `ProxyRules`：`excludeURLPatterns` 排除列表，`is_excluded(url)` 用通配符匹配（跳过空 pattern）。
- `ProxyWithRules` = `ProxyConfig` + `ProxyRules`。
- `PacProxy`：单个 `uri`，默认 `http://localhost/some.pac`。
- `ProxyMode`：`Direct`（enum 默认）/ `UseSystem` / `Manual` / `Pac`（serde 带首字母大写 alias）。
- `ProxyStrategy`（tag = "strategy"）：`Direct` / `UseSystem` / `Manual(ProxyConfig)` / `ByScript { script_path }` —— 供实际网络层消费的最终形态。
- `ProxyData`：持久化形态（`proxyMode` + `proxyWithRules` + `pac`），`to_strategy()` 按当前 mode 投影为 `ProxyStrategy`。`ProxyData::default()` 保持 `Direct`（对齐上游 Kotlin）；`ProxyData::install_default()` 使用 `ProxyMode::UseSystem`，作为全新安装/缺失 `proxy.json` 时的应用默认值。

### 6.4 checksum.rs（文件校验和）

- `ChecksumAlgorithm`：`Sha256`（默认）/ `Sha512` / `Sha1` / `Md5`；提供 `ALL`、`prefix()`、`display_name()`、`hex_len()`（64/128/40/32）、`from_prefix()`、`detect_from_hex_len()`。
- `FileChecksum`：`parse(raw)` 支持带前缀（如 `sha256:<hex>`、`SHA-512: <hex>`）或按长度自动识别算法的纯十六进制串，规范化输出 `to_storage_string()`（`"<prefix>:<lowercase_hex>"`）。
- `normalize_checksum_input(raw)`：空串返回 `Ok(None)`（清除已保存校验和），非空校验并规范化，供 `DownloadItem::file_checksum` 持久化使用。
- `ChecksumComparison`：结构化比对结果枚举，含 `NoExpected`（预期为空）、`Matches`（算法一致且摘要一致）、`DoesNotMatch`（算法一致但摘要不同）、`AlgorithmMismatch { expected, computed }`（预期合法但与计算所用算法不同）、`InvalidExpected`（预期串无法解析，不再误判为不匹配）。
- `compare_checksum_expected(expected_input, computed_hex, computed_algorithm) -> ChecksumComparison`：大小写/空白不敏感比对预期值与计算摘要，返回上述五态结果。
- `compute_file_checksum(path, algorithm, cancel, on_progress)`：以固定 `CHECKSUM_BUFFER_SIZE`（64 KiB）异步流式读取文件并上报 `ChecksumProgress { bytes_read, total_bytes, percent }`，支持 `AtomicBool` 随时取消；缺失文件返回 `ChecksumError::FileMissing`。

### 6.5 path_vars.rs（可移植路径变量）

- 规范占位符常量：`DOWNLOADS_PATH_TOKEN = "$DOWNLOAD"`、`HOME_PATH_TOKEN = "$HOME"`。
- `expand_path_vars(raw)`：展开前导 `$HOME`/`${HOME}`/`~`/`$USERPROFILE`/`%USERPROFILE%` 及 `$DOWNLOAD`/`${DOWNLOAD}`/`$DOWNLOADS`/`${DOWNLOADS}` 到绝对路径。
- `contract_downloads_path` / `contract_home_path` / `normalize_portable_path`：把位于系统默认下载目录或用户主目录下的路径收缩为 `$DOWNLOAD\...` / `$HOME\...` 以便配置跨机器移植，外部路径保持不变。

### 6.6 per_host_settings.rs（按主机下载规则）

- `normalize_host_pattern` / `extract_url_host` / `host_wildcard_match`：大小写不敏感的整主机名匹配（`*` 匹配主机名内任意字符序列）。
- `match_host_rule(rules, url)`：**精确主机规则优先于含 `*` 的通配符规则**，大小写不敏感匹配。
- `validate_host_rule` / `validate_host_rules`：返回 `PerHostRuleValidationError`（`EmptyHost`、`DuplicateHost`、`ZeroThreadCount`、`InvalidSpeedLimit`）。
- `apply_host_rule_to_download_item(item, rule)`：仅填充任务未显式设置的字段，**不覆盖**已有凭据、自定义 `Authorization`/`User-Agent` 头或显式线程数/限速值。

## 7. utils 工具函数（`utils/`）

### 7.1 file_name_extractor.rs

- `decode_rfc5987_percent_encoding`：手写 RFC 5987 百分号解码（`%XX` → 字节，最后要求 UTF-8），**不**把 `+` 转空格。
- `extract_file_name_from_content_disposition`：优先匹配 `filename*=UTF-8''…`（RFC 5987），回退 `filename=`（引号/单引号/裸值三种形式），并支持 RFC 2047 MIME encoded-word（`=?charset?B|Q?text?=`，B=base64、Q=quoted-printable，`_` 转空格），charset 支持 utf-8/us-ascii/iso-8859-1，全部失败返回 None。
- `extract_file_name_from_url`：取 URL 最后一段 path 做候选文件名（百分号解码失败则原样）。
- `sanitize_windows_filename`：Windows 文件名清洗 —— 去路径前缀取 basename；`<>:"/\|?*` 与控制字符替换为 `_`；trim 首尾空白与尾部点/空格；保留字（CON/PRN/AUX/NUL/COM1-9/LPT1-9）前缀 `_`；超长按 UTF-16 计数截断到 255 单位且尽量保留扩展名；空结果回退 `"download"`。
- `is_valid_windows_filename`：名字**非空**且 `sanitize(x) == x` 才视为已合法。
- `get_extension` / `replace_extension`：取/换扩展名（`append_if_not_exists` 控制无扩展名时是否追加）。
- `numbered_path`：路径已存在时生成 `stem_1.ext`、`stem_2.ext`… 直到不冲突。

### 7.2 range_header_extractor.rs

`parse_content_range` 解析 `Content-Range` 头：支持 `bytes 0-99/1000`、`bytes 0-99/*`、`bytes */1000`，以及省略 `bytes ` 前缀的形式；`*` 表示未知。返回 `ContentRangeValue { range: Option<(start,end)>, full_size: Option<i64> }`。非法格式（负数、end < start、解析失败）返回 None。

### 7.3 on_duplicate_strategy.rs

`OnDuplicateStrategy`：`AddNumber`（默认，兼容 alias `AddNumbered`）/ `Override`（alias `OverrideDownload`）/ `Abort`。`resolve_duplicate_path(path, strategy)`：目标不存在直接返回；存在时 AddNumber → `numbered_path`，Override → 原路径，Abort → `CoreError::DuplicateTarget`。

### 7.4 duplicate_filter.rs

trait `DuplicateDownloadFilter`（`is_duplicate(&DownloadItem) -> bool`）+ `DuplicateFilterByPath`：按目标文件路径判重；Windows 下（`cfg!(windows)`）路径统一转 `\` 并小写比较（大小写不敏感），其他平台直接 `==`。

### 7.5 speed_limiter.rs

`SpeedLimiter`：克隆友好的异步令牌桶限速器（对齐 Kotlin `OkioCustomizedThrottler`），多个 worker 共享一个实例时总吞吐不超过 `bytes_per_second`；设为 0 不限速并立即放行。

- 内部状态：`epoch`（`Instant` 起点）、`allocated_until_ns`（额度已分配到哪个时刻）、`wait_byte_count`（默认 8 KiB）、`max_byte_count`（默认 256 KiB）。
- `evaluate_at(now_ns, byte_count)`：纯调度函数（`parking_lot::Mutex` + 传入时刻，便于确定性单测），按顺序四个分支：① 空闲额度 ≥ 请求量 → 整批放行并推进 `allocated_until`；② 空闲额度 ≥ `wait_byte_count` → 放行空闲部分；③ 否则若算出的 `min_wait_ns <= 0` → 放行 `min(wait_bc, req)` 并推进 `allocated_until`；④ 其余返回 `WaitNanos`。
- `acquire(n)`：异步循环 —— 评估后放行或 `tokio::select!`（sleep 与 `Notify` 唤醒二选一）等待；`set_bytes_per_second` 可即时改速率并唤醒所有等待者。
- `consume(total)`：分块等待直到消耗完全部字节。
- `ThrottleDecision`：`Allow(u64)` / `WaitNanos(u64)`。

### 7.6 wildcard.rs

`wildcard_match(pattern, input)`：大小写不敏感通配符匹配，`*` 匹配任意序列；实现为把 pattern 按 `*` 切分、逐段 regex 转义后用 `.*` 拼接，构造 `(?i)` 正则做 `is_match`（正则编译失败视为不匹配）。被 `category` 与 `proxy` 复用。

## 8. 与根 README 的核对结果

README 的 `abdm-core` 行（模块清单与「no networking or UI」定位）与源码一致，未发现实质性不符。补充说明：

- **队列 id 保留区**：`RESERVED_UNTIL_QUEUE_ID = 10`，`QueueManager::add_queue` 分配的新队列 id 从 ≥ 11 开始（`max(max_id, 10) + 1`），Main 队列为 id 0 且不可删除。
- 其余模块细节（原子写入重试、每 id 锁、`last_id.txt` 自修复、跨午夜调度窗口、流式校验和、每主机规则优先级、可移植路径变量等）均以上文源码描述为准。