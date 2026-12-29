# `abdm-bridge` crate 文档

> 本文档基于对 `crates/abdm-bridge/src` 全部 14 个源码文件的静态阅读（`lib.rs`、`backend.rs`、`client.rs`、`error.rs`、`http_server.rs`、`models.rs`、`native_messaging/{mod,messages,stdio,router,host,manifest,extension_install,registry}.rs`），2026-12-28 按最新源码复核更新。Kotlin 侧文件名引用来自源码注释与 `crates/abdm-bridge/README.md`，未对照 Kotlin 仓库源码逐行核实。

## 1. Crate 职责

`abdm-bridge` 是 ABDM-rs 的浏览器扩展集成桥，目标是与 AB Download Manager 官方 Kotlin 实现（Chrome/Firefox 扩展）保持完全一致的线路协议（wire protocol）。提供两条传输通道：

1. **本地 HTTP REST 服务器**（`axum`），默认绑定 `127.0.0.1:15151`，供扩展的 content script / 页面代码调用。
2. **Chrome/Firefox Native Messaging 主机**：stdio 上的 4 字节小端长度前缀 + UTF-8 JSON 帧，供扩展的 background script 通过原生消息调用。

同时包含 Windows 下 Native Messaging manifest 文件生成与 `HKCU` 注册表安装/卸载/查询能力（仅 Windows 生效，其他平台返回 `BridgeError::UnsupportedPlatform`）。

模块结构：

| 模块 | 文件 | 职责 |
| --- | --- | --- |
| `models` | `src/models.rs` | 与 Kotlin `integration/core/.../model/*.kt` 对齐的 JSON 模型 |
| `backend` | `src/backend.rs` | `IntegrationBackend` trait（由桌面端实现）+ `RequestDeduplicator` |
| `http_server` | `src/http_server.rs` | `axum` REST 服务器，对齐 Kotlin `integration/server/.../Endpoints.kt` |
| `client` | `src/client.rs` | `BridgeClient`（HTTP 客户端）与 `HttpBackendAdapter` |
| `error` | `src/error.rs` | `BridgeError` 错误枚举 |
| `native_messaging` | `src/native_messaging/*` | stdio 帧协议、消息信封、路由、主机循环、manifest 安装、Chrome/Edge 外部扩展 HKCU 注册（`extension_install.rs`）与注册表封装（`registry.rs`） |

顶层常量（`lib.rs`）：

| 常量 | 值 |
| --- | --- |
| `DEFAULT_HOST` | `127.0.0.1` |
| `DEFAULT_PORT` | `15151` |
| `API_KEY_HEADER` | `x-api-key`（axum `HeaderMap` 查找本身不区分大小写） |
| `REQUEST_ID_TTL` | 5 分钟 |
| `NATIVE_MESSAGING_HOST_NAME` | `com.abdownloadmanager` |
| `NATIVE_MESSAGING_DESCRIPTION` | `AB Download Manager` |
| `DEFAULT_CHROME_EXTENSION_ORIGIN` | `chrome-extension://bbobopahenonfdgjgaleledndnnfhooj/` |
| `DEFAULT_FIREFOX_EXTENSION_ID` | `firefox-integration@abdownloadmanager.com` |

## 2. 数据模型（`models.rs`）

JSON 字段一律 camelCase（`#[serde(rename_all = "camelCase")]`）。

### 2.1 `DownloadCredentialsFromIntegration`（多态）

对应 Kotlin `IDownloadCredentialsFromIntegration`，使用 serde tag `type` 作为判别字段（对应 kotlinx.serialization 的类判别器）：

- `"http"` → `HttpDownloadCredentialsFromIntegration`
- `"hls"` → `HlsDownloadCredentialsFromIntegration`

两个变体字段完全相同：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `link` | `string` | 必填，下载链接 |
| `headers` | `map<string,string> \| null` | 可选（`#[serde(default)]`），用 `BTreeMap` 保证序列化有序 |
| `downloadPage` | `string \| null` | 可选，来源页面 |
| `suggestedName` | `string \| null` | 可选，建议文件名 |

未知字段被 serde 默认忽略（单元测试验证了 `futureField` 不导致失败）。

### 2.2 `AddDownloadsFromIntegration`（`POST /add` 请求体、Native Messaging `add` 载荷）

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `items` | `DownloadCredentialsFromIntegration[]` | 必填 |
| `options` | `AddDownloadOptionsFromIntegration` | 默认值对象 |
| `requestId` | `string \| null` | 可选，跨传输通道重试去重 ID |

`AddDownloadOptionsFromIntegration`：`silentAdd: bool`（默认 `false`）、`silentStart: bool`（默认 `false`）。

辅助方法 `from_json_str` 对应 Kotlin `AddDownloadsFromIntegration.createFromRequest`。

### 2.3 `ApiQueueModel`（`GET /queues` 元素）

`{ "id": i64, "name": string }`，字段名本身即小写，不做 camelCase 转换。

### 2.4 `NewDownloadTask`（`POST /start-headless-download` 请求体）

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `downloadSource` | `DownloadCredentialsFromIntegration` | 必填 |
| `folder` | `string \| null` | 可选 |
| `name` | `string \| null` | 可选 |
| `queueId` | `i64 \| null` | 可选 |
| `categoryId` | `i64 \| null` | 可选 |
| `startDownload` | `bool` | 默认 `false` |
| `startQueue` | `bool` | 默认 `false` |

## 3. HTTP REST 协议（`http_server.rs`）

### 3.1 服务器配置与生命周期

`IntegrationSettings`：`host`（固定默认 `127.0.0.1`，仅回环）、`port` 与可选 `api_token: Option<String>`（桌面端默认 `None`）。

- `IntegrationSettings::new(port)`：绑定 `127.0.0.1:<port>`，`api_token = None`。
- `IntegrationSettings::with_api_token(token)`：设置可选 API token（空串归一化为 `None`）。
- `IntegrationServer::start()`：绑定 TCP 监听后将实际绑定端口写入 `settings.port` 再传入 `build_router` 并 spawn `axum::serve`，返回 `IntegrationServerHandle`（可取 `local_addr()`/`port()`，port 传 0 时拿实际端口；`trigger_shutdown()` 或 `await shutdown()` 优雅退出）。
- `serve_until(cancel)`：同样把实际绑定端口传给 `build_router`，不 spawn，直接在当前任务运行到取消信号。

### 3.2 `Host` / `Origin` 防护与 CORS

`build_router` 在最外层挂载 `host_and_origin_guard` Axum 中间件（先于 CORS、JSON 解析与 `IntegrationBackend` 调用，防止 DNS 重绑定与跨站请求伪造）：

- **`Host` 校验**（`is_valid_loopback_host`）：要求存在且仅存在一个合法 `Host` 头，主机仅允许 `127.0.0.1`、`localhost` 或 `[::1]`（大小写不敏感），且有效端口必须与实际绑定端口一致（省略端口时按 80 处理；拒绝重复/缺失/空白/逗号/非回环/0 端口/非数字端口）。不通过返回 `403 Forbidden`（`Forbidden: invalid Host header`）。
- **`Origin` 校验**（`has_valid_optional_origin`）：对非 `OPTIONS` 请求，若存在 `Origin` 头，不允许重复且必须命中允许集合；无 `Origin` 头（如 `curl`、Native Messaging 转发客户端）放行。不通过返回 `403 Forbidden`（`Forbidden: disallowed Origin header`）。
- **允许的 `Origin` 集合**（`is_allowed_origin_value`）：浏览器扩展协议（`chrome-extension://`、`moz-extension://`、`safari-web-extension://`、`extension://`，主机非空且不含 `/`）或回环 HTTP 源（`http://127.0.0.1[:port]`、`http://localhost[:port]`、`http://[::1][:port]`）。
- **CORS**（`tower_http::cors`）：`allow_origin(AllowOrigin::predicate(is_allowed_origin))`（非通配 `*`），允许方法 `GET`/`POST`/`OPTIONS`，允许请求头 `Content-Type`、`Authorization` 与 `x-api-key`。

### 3.3 鉴权与 `Content-Type`

- **可选 `api_token`**：当 `IntegrationSettings::api_token` 非空时，所有端点通过 `is_authorized` 检查 `X-Api-Key` 或 `Authorization: Bearer <token>`（常数时间比较 `constant_time_eq`），未通过返回 `401 Unauthorized`（`Unauthorized`）。当 `api_token` 为 `None`（桌面端默认）时不做鉴权，旧扩展携带的 `X-Api-Key` 被接受并忽略。
- **`Content-Type` 校验**：`POST /add` 与 `POST /start-headless-download` 通过 `is_json_content_type` 要求请求头媒体类型为 `application/json`（允许带 `; charset=utf-8` 等参数），否则返回 `415 Unsupported Media Type`（`Content-Type must be application/json`）。

### 3.4 端点全量清单

| 方法 | 路径 | 鉴权 | 请求体 | 成功响应 | 失败响应 |
| --- | --- | --- | --- | --- | --- |
| `POST` | `/add` | 可选（`api_token`） | `AddDownloadsFromIntegration`（`application/json`） | `200 OK`，`text/plain; charset=utf-8`，body `"OK"` | `Host`/`Origin` 非法 `403`；未授权 `401`；非 JSON `Content-Type` `415`；JSON 非法 `400`（`Invalid JSON: <err>`）；后端失败 `500` |
| `GET` | `/queues` | 可选（`api_token`） | — | `200 OK`，`application/json; charset=utf-8`，JSON 数组 `[{"id":…,"name":…}]` | `Host`/`Origin` 非法 `403`；未授权 `401`；后端/序列化失败 `500` |
| `POST` | `/ping` | 可选（`api_token`） | — | `200 OK`，`text/plain; charset=utf-8`，body `"pong"` | `Host`/`Origin` 非法 `403`；未授权 `401`；后端失败 `500` |
| `POST` | `/start-headless-download` | 可选（`api_token`） | `NewDownloadTask`（`application/json`） | `200 OK`，`text/plain; charset=utf-8`，body `"OK"`（不返回任务 ID） | `Host`/`Origin` 非法 `403`；未授权 `401`；非 JSON `Content-Type` `415`；JSON 非法 `400`；后端失败 `500` |

### 3.5 请求去重（`/add`）

`RequestDeduplicator`（`backend.rs`，对齐 Kotlin `IntegrationHandlerImp.kt`）：

- 以 `requestId` 为键记录 `Instant`，TTL 为 `REQUEST_ID_TTL`（5 分钟）。
- `is_duplicate`：`requestId` 为 `None` 时永远返回 `false`（不去重）；每次调用先用 `retain` 清理过期条目，再查表。
- 命中重复时 `/add` 直接返回 `200 OK` `"OK"`，不再调用 `backend.add_download_ui`。
- 锁中毒（`PoisonError`）通过 `into_inner()` 恢复，不中断服务。

## 4. 后端抽象与客户端（`backend.rs`、`client.rs`）

### 4.1 `IntegrationBackend` trait

由桌面应用（或测试替身、HTTP 适配器）实现：

| 方法 | 对应 Kotlin | 默认实现 |
| --- | --- | --- |
| `add_download_ui(AddDownloadsFromIntegration) -> Result<()>` | `IntegrationHandler.addDownloadByGui`（打开 GUI 添加对话框） | 无 |
| `add_download_headless(NewDownloadTask) -> Result<i64>` | `IntegrationHandler.addDownload`（静默建任务，返回 ID） | 无 |
| `list_queues() -> Result<Vec<ApiQueueModel>>` | `IntegrationHandler.listQueues` | 无 |
| `ping()` | `/ping` 与 Native Messaging `ping` | 默认 `Ok(())` |
| `focus_window()` | 主窗口置前 | 默认 `Ok(())` |
| `get_integration_port() -> Result<Option<u16>>` | 活动集成端口 | 默认 `Ok(None)` |

### 4.2 `BridgeClient`

面向运行中的本地 HTTP 桥的轻量客户端（供 Native Messaging 主机进程和 CLI 使用）：

- `Client::builder().no_proxy().timeout(10s)` —— 显式禁用系统代理，避免本机回环请求走代理。
- 构造：`new(port)`（默认 host）、`default_local()`（15151）、`with_host(host, port)`；不发送鉴权头，所有请求直接访问仅回环桥接。
- 方法：`check_server()`（`POST /ping`，静默返回 bool，响应体 == `"pong"`）、`ping()`（`POST /ping`，传播错误）、`send_add()`、`list_queues()`、`start_headless_download()`。
- 状态处理：2xx 返回 body；其他非 2xx（含 `401`/`403`/`415`/`400`/`500`）映射为 `BridgeError::HttpStatus{status, body}`。

### 4.3 `HttpBackendAdapter`

把 `BridgeClient` 适配为 `IntegrationBackend`，供 Native Messaging 主机把浏览器请求转发给运行中的 GUI 进程：

- `add_download_ui` → `POST /add`。
- `add_download_headless` → `POST /start-headless-download`；由于该端点只返回 `"OK"` 不含 ID，返回值固定为 `0`。
- `list_queues` → `GET /queues`；`ping` → `POST /ping`。
- `get_integration_port`：`check_server()` 成功则返回端口，否则 `None`。
- `focus_window` 未覆写，使用 trait 默认空实现（即经 HTTP 适配无法置前窗口）。

## 5. Native Messaging 协议（`native_messaging/`）

### 5.1 帧协议（`stdio.rs`）

每帧 = **4 字节小端无符号整数（u32）长度前缀** + 恰好该长度的 **UTF-8 JSON** 字节。与 Chrome/Firefox Native Messaging 规范一致。

尺寸限制：

| 方向 | 限制 | 常量 | 依据 |
| --- | --- | --- | --- |
| 浏览器 → 主机（读） | `1 ..= 4 MiB`（长度 0 或 > 4 MiB 报 `InvalidMessageSize`） | `MAX_BROWSER_TO_HOST_SIZE` | 对齐 Kotlin `StdioProtocol.kt` |
| 主机 → 浏览器（写） | `<= 1 MiB`（超出报 `MessageTooLarge`） | `MAX_HOST_TO_BROWSER_SIZE` | Chrome 强制上限 |

读取语义：

- 长度前缀读到 0 字节且一字节未收（消息边界处干净 EOF）→ `Ok(None)`，对齐 Kotlin `NativeMessagingFinished`。
- 长度前缀或 payload 截断 → `BridgeError::UnexpectedEof`（带 `context`/`expected`/`got`）。
- 非法 UTF-8 → `BridgeError::InvalidUtf8`。
- `ErrorKind::Interrupted` 重试续读。

`with_limits(...)` 可自定义双向限制（测试用）。`TypeSafeStdioProtocol` 在其上封装 `receive()`/`send()` 直接收发 `NativeMessagingMessage`。

### 5.2 消息信封（`messages.rs`）

顶层 `NativeMessagingMessage`（对齐 Kotlin `BrowserMessageRequest.kt`）：

```json
{
  "id": "B_...",
  "content": {
    "action": "add",
    "isError": false,
    "payload": "{\"items\":[{\"type\":\"http\",\"link\":\"https://example.com/a.zip\"}]}"
  }
}
```

- `id`：浏览器发起的消息以 `B_` 开头（`BROWSER_ID_PREFIX`），主机发起的以 `N_` 开头（`NATIVE_ID_PREFIX`，`generate_id()` 生成 `N_<uuid v4>`）。主机只按前缀判别方向（`is_from_browser`/`is_from_native`），回复时沿用请求的 `id`。
- `content`（camelCase）：
  - `action`: `string | null`（默认 `null`）；
  - `isError`: `bool`；
  - `payload`: **JSON 编码后的字符串**（不是内联 JSON 对象），对齐 kotlinx.serialization 的 `encodeToString(payload)`。
- 便捷构造：`MessageContent::create`（任意可序列化载荷）、`boolean(true/false)`（payload 为字面量 `"true"`/`"false"` 字符串）、`error(error_type, message)`（payload 为 `ErrorPayload` 序列化）。
- 错误载荷 `ErrorPayload`（camelCase）：`{ "errorType": string|null, "message": string|null }`。

### 5.3 路由（`router.rs`）

`NativeMessagingMessageHandler` trait：`accept(&MessageContent) -> bool` + `async handle(&MessageContent) -> Result<MessageContent>`。路由按注册顺序取第一个 `accept` 为真的处理器。

内置处理器（`defined_handlers`，对齐 Kotlin `DefinedNativeMessagingHandlers.getAll`）：

| action | 处理器 | 行为 |
| --- | --- | --- |
| `"add"` | `AddDownloadNativeRequestHandler` | 用 `AddDownloadsFromIntegration::from_json_str` 解析 `payload`，转发 `backend.add_download_ui`，成功回复 `payload: "true"`（`isError: false`） |
| `"ping"` | `PingNativeRequestHandler` | 回复 `payload: "true"` |

错误路径：

- 无处理器匹配 `content.action` → `router.handle` 返回 `Err(BridgeError::HandlerNotFound(action))`；由主机循环（`host.rs::dispatch_request`）转成错误信封：沿用请求 `id`，`isError: true`，payload 为 `{"errorType":"NativeMessagingRouterNotFound","message":"handler for native messaging action '<action>' not found"}`。
- 处理器执行失败 → 同样在路由内转为 `isError: true` 信封（沿用请求 `id`），`errorType` 取自 `BridgeError` 变体名映射（见 §5.5）。

### 5.4 主机消息循环（`host.rs`）

`NativeMessagingHost` 两种运行方式：

- `run_stdio()`：绑定真实进程 stdin/stdout。每次读/写都在 `tokio::task::spawn_blocking` 内持锁完成，锁不跨 `.await` 持有，因此返回 future 是 `Send`（有 `assert_send` 单测保证）。
- `run_streams(input, output)`：任意 `Read`/`Write` 流，便于测试与嵌入。

循环语义：

- 干净 EOF → 结束并返回 `NativeMessagingHostStats { messages_handled, errors_replied }`。
- 接收错误分两类（`build_receive_error_reply`）：
  - **可恢复**（`Json`、`InvalidMessageSize`、`InvalidUtf8`）：回一个 `N_<新uuid>` 的错误信封后继续循环；
  - **不可恢复**（如 `UnexpectedEof`、I/O 错误）：回错误信封后直接终止并返回错误。
- 派发结果计入统计：`isError == true` 计 `errors_replied`，否则计 `messages_handled`。回复写失败（如 stdout 关闭）→ 终止返回错误。

### 5.5 `BridgeError` → `errorType` 映射（`router.rs::error_type_name`）

| `BridgeError` 变体 | errorType |
| --- | --- |
| `Io` | `IoError` |
| `Json` | `SerializationException` |
| `Http` / `HttpStatus` | `HttpError` |
| `InvalidMessageSize` / `MessageTooLarge` / `BadRequest` | `IllegalArgumentException` |
| `UnexpectedEof` | `EOFException` |
| `InvalidUtf8` | `CharacterCodingException` |
| `HandlerNotFound` | `NativeMessagingRouterNotFound` |
| `Backend` | `BackendException` |
| `Config` | `ConfigurationException` |
| `Registry`（仅 Windows） | `RegistryException` |
| `UnsupportedPlatform`（非 Windows） | `UnsupportedPlatformException` |

## 6. Manifest 生成与安装（`manifest.rs`，仅 Windows 写注册表）

### 6.1 关键标识

- 主机名 `com.abdownloadmanager`；描述 `AB Download Manager`。
- 默认 Chrome 扩展 origin：`chrome-extension://bbobopahenonfdgjgaleledndnnfhooj/`；可用 `ManifestConfig::add_chrome_extension_id` 追加（裸 ID 或完整 origin 均可，`normalize_chrome_origin` 归一为 `chrome-extension://<id>/`）。
- 默认 Firefox 扩展 ID：`firefox-integration@abdownloadmanager.com`。
- manifest `type` 固定为 `"stdio"`。

### 6.2 manifest 文件布局

默认基目录 `default_manifest_base_dir()` = `%USERPROFILE%\.abdm\native_messaging`（`dirs::home_dir()`；取不到时回退相对路径 `.abdm/native_messaging`）：

- Chromium 系（Chrome/Edge/Brave/Opera/Vivaldi/Chromium）共用：`<base_dir>\chrome\com.abdownloadmanager.json`，字段 `name/description/path/type/allowed_origins`。
- Firefox：`<base_dir>\firefox\com.abdownloadmanager.json`，字段 `name/description/path/type/allowed_extensions`。

`base_dir` 与 `registry_root`（默认 `"SOFTWARE"`）均可覆盖，供隔离测试。

### 6.3 HKCU 注册表键（默认值 `""` = manifest 文件路径）

| 浏览器 | 相对子键 |
| --- | --- |
| Chrome | `SOFTWARE\Google\Chrome\NativeMessagingHosts\com.abdownloadmanager` |
| Edge | `SOFTWARE\Microsoft\Edge\NativeMessagingHosts\com.abdownloadmanager` |
| Brave | `SOFTWARE\BraveSoftware\Brave-Browser\NativeMessagingHosts\com.abdownloadmanager` |
| Opera | `SOFTWARE\Opera Software\Opera Stable\NativeMessagingHosts\com.abdownloadmanager` |
| Vivaldi | `SOFTWARE\Vivaldi\NativeMessagingHosts\com.abdownloadmanager` |
| Chromium | `SOFTWARE\Chromium\NativeMessagingHosts\com.abdownloadmanager` |
| Firefox | `SOFTWARE\Mozilla\NativeMessagingHosts\com.abdownloadmanager` |

完整键为 `HKCU\<registry_root>\<上表 vendor 路径>\com.abdownloadmanager`。

### 6.4 安装 / 卸载 / 查询

- `install_manifests(&config)`：按需写 chrome/firefox manifest 文件（仅写被选中浏览器需要的），然后对每个浏览器创建注册表子键并设置默认值，最后返回 `Vec<ManifestStatus>`。浏览器列表为空报 `Config` 错误。
- `uninstall_manifests(&config)`：删除各浏览器注册表子键；Chromium 系 manifest 文件仅在没有其他浏览器注册表键仍指向它时删除（遍历 `Browser::ALL` 核对默认值）；Firefox manifest 文件直接删除。
- `query_manifest_status(&config)`：返回每个浏览器的 `ManifestStatus { browser, manifest_path, manifest_exists, registry_key, registry_value }`；`is_installed()` 当且仅当文件存在且注册表默认值与该文件路径一致。注册表读写不存在时按 `None`/幂等处理，不报错。
- 非 Windows 平台三个注册表函数均返回 `BridgeError::UnsupportedPlatform`。

### 6.5 Chrome/Edge 外部扩展 HKCU 注册（`extension_install.rs`、`registry.rs`）

- 官方扩展 ID：`bbobopahenonfdgjgaleledndnnfhooj`，Chrome 应用商店更新地址：`https://clients2.google.com/service/update2/crx`。
- 针对 Chrome 与 Edge，在 `HKCU\SOFTWARE\{Google\Chrome,Microsoft\Edge}\Extensions\bbobopahenonfdgjgaleledndnnfhooj` 下写入 `REG_SZ update_url`，不使用企业策略也不把浏览器标记为受管理；浏览器实时监听该注册表键并提示用户启用官方商店扩展。
- 卸载时仅删除 `update_url` 匹配 Chrome Web Store 的外部注册项，避免误删其他来源配置；同时提供状态查询 API 供设置页展示当前注册状态。
- 同样支持 `registry_root` 覆盖（`Software\ABDM-rs-Test-<uuid>`）以隔离自动化测试；非 Windows 平台返回 `BridgeError::UnsupportedPlatform`。

## 7. 错误类型（`error.rs`）

`BridgeError`（thiserror）变体：`Io`、`Json`、`Http`、`HttpStatus{status,body}`、`InvalidMessageSize{size,max}`、`MessageTooLarge{size,max}`、`UnexpectedEof{context,expected,got}`、`InvalidUtf8`、`HandlerNotFound(action)`、`BadRequest(String)`、`Backend(String)`、`Config(String)`、`Registry{path,source}`（仅 Windows）、`UnsupportedPlatform`（非 Windows）。`Result<T> = std::result::Result<T, BridgeError>`。

## 8. 与 Kotlin 实现的 parity 对照

源码文件对照（沿用 README 映射，源码 doc 注释逐处引用 Kotlin 类名）：

| Rust（abdm-bridge） | Kotlin（AB Download Manager） |
| --- | --- |
| `src/models.rs` | `integration/core/.../model/*.kt` |
| `src/http_server.rs` | `integration/server/.../Endpoints.kt`、`Integration.kt`、`IntegrationSettings.kt` |
| `src/backend.rs`（`RequestDeduplicator`） | `desktop/.../integration/IntegrationHandlerImp.kt` |
| `src/native_messaging/manifest.rs` | `desktop/.../nativemessaging/NativeMessaging.kt`、`NativeMessagingManifestApplier.kt` |
| `src/native_messaging/{messages,stdio,router,host}.rs` | `desktop/.../nativemessaging/host/**`（`BrowserMessageRequest.kt`、`StdioProtocol.kt`、`NativeMessagingRouter.kt`、`DefinedHandlers.kt`、`NativeMessagingHost.kt`） |

行为要点对照：

| 行为 | Kotlin | abdm-bridge 实现 |
| --- | --- | --- |
| API key 头 | Ktor `apiKey()` 插件，`X-Api-Key` | 支持可选 `IntegrationSettings::api_token`（`X-Api-Key` 或 `Authorization: Bearer`，常数时间比较）；桌面端默认未启用，未启用时忽略旧 `X-Api-Key` 头 |
| `/start-headless-download` | `AuthRequired` | 受 `host_and_origin_guard`、`application/json` 校验及可选 `api_token` 保护（桌面端默认无 token） |
| `Host`/`Origin` 防护 | 无独立中间件 | 外层 `host_and_origin_guard` 校验回环 `Host`+端口与允许的扩展/回环 `Origin`（失败返 `403`），CORS 使用同源白名单谓词 |
| 请求去重 | `IntegrationHandlerImp.kt`，5 分钟 TTL | `RequestDeduplicator`（`Mutex<HashMap>` + retain 过期） |
| 帧尺寸上限 | `StdioProtocol.kt`：入 4 MiB；Chrome 出 1 MiB | 同值常量 |
| 干净 EOF | `NativeMessagingFinished` | `Ok(None)` |
| `payload` 字符串化 | kotlinx `encodeToString(payload)` | `MessageContent::payload: String` |
| 错误 errorType | Kotlin 异常类名 | §5.5 映射表 |

## 9. README.md 核实结果

README 与源码总体一致（端点、无鉴权本地桥、TTL、尺寸限制、manifest 布局、注册表键均与源码相符）；差异说明见下。

1. **未知 action 的错误信封产生位置**：README 写在「Defined handlers」小节、表述为路由器直接「replies error envelope」。源码中 `NativeMessagingRouter::handle` 对未匹配 action 返回 `Err(BridgeError::HandlerNotFound)`，实际信封由 `host.rs::dispatch_request` 构造（沿用请求 `id`，`errorType: "NativeMessagingRouterNotFound"`）。最终线上行为与 README 描述一致，但机制归属不同。
2. **接收错误的恢复语义 README 未提及**：`host.rs` 区分可恢复错误（JSON 非法/尺寸非法/UTF-8 非法 → 回 `N_` 错误信封后继续循环）与不可恢复错误（截断帧、I/O 错误 → 回信封后终止）。README 只写了截断报 `UnexpectedEof`，未说明循环是否继续。

另有一处 README 已自行标注、本文确认成立的历史差异：`GET /queues` 用 `application/json; charset=utf-8`（Kotlin 用 `text/plain; charset=UTF-8`）；上游 `REST-API.yml` 的 `/add` 数组旧格式与现行代码不符，abdm-bridge 与现行 Kotlin `Endpoints.kt` 的对象格式一致。