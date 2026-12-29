# `abdm-bridge`

Browser extension integration bridge for `abdm-rs`, targeting wire-protocol parity with AB Download Manager's Kotlin implementation on Windows.

## Source Parity Reference

- `integration/core/.../model/*.kt` -> `src/models.rs`
- `integration/server/.../Endpoints.kt`, `Integration.kt`, `IntegrationSettings.kt` -> `src/http_server.rs`
- `desktop/.../integration/IntegrationHandlerImp.kt` -> `src/backend.rs` (`RequestDeduplicator`)
- `desktop/.../nativemessaging/NativeMessaging.kt`, `NativeMessagingManifestApplier.kt` -> `src/native_messaging/manifest.rs`
- `desktop/.../nativemessaging/host/**` -> `src/native_messaging/{messages,stdio,router,host}.rs`

## HTTP REST API

Default bind address: `127.0.0.1:15151` (`DEFAULT_HOST`, `DEFAULT_PORT`). The bridge is loopback-only and protected by an outer `host_and_origin_guard` middleware (DNS rebinding / CSRF defense) before CORS, JSON parsing, or backend dispatch:

- **`Host` validation**: rejects missing, duplicate, malformed, wrong-port, or non-loopback `Host` headers with `403 Forbidden` (`text/plain`). Only `127.0.0.1`, `localhost`, and `[::1]` matching the bound port are accepted.
- **`Origin` validation**: on non-`OPTIONS` requests, rejects duplicate or disallowed `Origin` headers with `403 Forbidden` (`text/plain`). Requests with no `Origin` header (e.g. `curl`, Native Messaging host) are allowed; browser `Origin` values must match an allowed browser-extension scheme (`chrome-extension://`, `moz-extension://`, `safari-web-extension://`, `extension://`) or a loopback HTTP origin (`http://127.0.0.1[:port]`, `http://localhost[:port]`, `http://[::1][:port]`).
- **CORS**: uses the same allowed-origin predicate (not wildcard `*`), allowing methods `GET`, `POST`, `OPTIONS` and headers `Content-Type`, `Authorization`, and `X-Api-Key`.
- **Optional API token**: `IntegrationSettings::api_token` (disabled by default in the desktop app) can be configured via `IntegrationSettings::with_api_token(...)`. When set, all endpoints require a matching token in `X-Api-Key` or `Authorization: Bearer <token>` (constant-time comparison), returning `401 Unauthorized` otherwise. When unset, legacy `X-Api-Key` headers are accepted and ignored.
- **`Content-Type`**: `POST /add` and `POST /start-headless-download` require `Content-Type: application/json` (parameters such as `; charset=utf-8` allowed), returning `415 Unsupported Media Type` otherwise.

| Method | Path | Auth | Request Body | Response |
| --- | --- | --- | --- | --- |
| `POST` | `/add` | Optional (`api_token`) | `AddDownloadsFromIntegration` (`camelCase`, polymorphic `items[].type`: `"http"` / `"hls"`, `application/json`) | `200 OK`, `text/plain; charset=utf-8`, body `"OK"` |
| `GET` | `/queues` | Optional (`api_token`) | — | `200 OK`, `application/json; charset=utf-8`, JSON array of `{ "id": i64, "name": string }` |
| `POST` | `/ping` | Optional (`api_token`) | — | `200 OK`, `text/plain; charset=utf-8`, body `"pong"` |
| `POST` | `/start-headless-download` | Optional (`api_token`) | `NewDownloadTask` (`camelCase`, `application/json`) | `200 OK`, `text/plain; charset=utf-8`, body `"OK"` |

### Payload Details

- `AddDownloadsFromIntegration`:
  ```json
  {
    "items": [
      {
        "type": "http",
        "link": "https://example.com/file.zip",
        "headers": { "Referer": "https://example.com/" },
        "downloadPage": "https://example.com/download",
        "suggestedName": "file.zip"
      }
    ],
    "options": { "silentAdd": false, "silentStart": false },
    "requestId": "optional-dedup-id"
  }
  ```
- Duplicate `requestId` values received within 5 minutes (`REQUEST_ID_TTL`) return `200 OK` (`"OK"`) without invoking `IntegrationBackend::add_download_ui` again.
- `REST-API.yml` in the upstream Kotlin repo documents an older `/add` array format; the actual Kotlin `Endpoints.kt` parses `AddDownloadsFromIntegration`, which `abdm-bridge` matches.
- `GET /queues` sets `Content-Type: application/json; charset=utf-8` (matching `REST-API.yml` while remaining compatible with JS `response.json()` and `reqwest`). Kotlin's `call.respondText(json)` used `text/plain; charset=UTF-8`.
- Invalid JSON bodies return `400 Bad Request` (`text/plain`).

## Native Messaging Host

- **Framing**: 4-byte little-endian unsigned integer (`u32`) length prefix + UTF-8 JSON bytes (`StdioProtocol`).
- **Limits**:
  - Incoming (browser -> host): 1 ..= 4 MiB (`MAX_BROWSER_TO_HOST_SIZE`, matching Kotlin `StdioProtocol.kt`).
  - Outgoing (host -> browser): <= 1 MiB (`MAX_HOST_TO_BROWSER_SIZE`, Chrome's enforced limit).
- **Clean EOF**: 0 bytes read for the 4-byte prefix returns `Ok(None)`. Truncated headers/payloads return `BridgeError::UnexpectedEof`.
- **Envelope** (`NativeMessagingMessage`):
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
  `content.payload` is a JSON-encoded **string**, matching kotlinx.serialization.
- **Defined handlers** (`DefinedHandlers.kt`):
  - `"add"` -> decodes `AddDownloadsFromIntegration`, forwards to `IntegrationBackend::add_download_ui`, replies `payload: "true"`.
  - `"ping"` -> replies `payload: "true"`.
  - Unknown action -> replies error envelope (`isError: true`, `payload: "{\"errorType\":\"NativeMessagingRouterNotFound\",\"message\":\"...\"}"`).

### Manifest & Windows Registry Keys

- **Host name**: `com.abdownloadmanager`
- **Description**: `AB Download Manager`
- **Default Chrome extension origin**: `chrome-extension://bbobopahenonfdgjgaleledndnnfhooj/`
- **Official Chrome extension ID / store update URL**: `bbobopahenonfdgjgaleledndnnfhooj` / `https://clients2.google.com/service/update2/crx`
- **Windows external extension registration**: `HKCU\SOFTWARE\{Google\Chrome,Microsoft\Edge}\Extensions\bbobopahenonfdgjgaleledndnnfhooj` with `REG_SZ update_url=https://clients2.google.com/service/update2/crx` (live-watched by Chrome/Edge; the browser prompts the user to enable the store extension)
- **Default Firefox extension ID**: `firefox-integration@abdownloadmanager.com`
- **Default manifest dir**: `%USERPROFILE%\.abdm\native_messaging`
  - Chromium manifest: `<base_dir>\chrome\com.abdownloadmanager.json`
  - Firefox manifest: `<base_dir>\firefox\com.abdownloadmanager.json`
- **HKCU Registry Keys** (default value `""` set to the manifest JSON file path):
  - Chrome: `HKCU\SOFTWARE\Google\Chrome\NativeMessagingHosts\com.abdownloadmanager`
  - Edge: `HKCU\SOFTWARE\Microsoft\Edge\NativeMessagingHosts\com.abdownloadmanager`
  - Brave: `HKCU\SOFTWARE\BraveSoftware\Brave-Browser\NativeMessagingHosts\com.abdownloadmanager`
  - Opera: `HKCU\SOFTWARE\Opera Software\Opera Stable\NativeMessagingHosts\com.abdownloadmanager`
  - Vivaldi: `HKCU\SOFTWARE\Vivaldi\NativeMessagingHosts\com.abdownloadmanager`
  - Chromium: `HKCU\SOFTWARE\Chromium\NativeMessagingHosts\com.abdownloadmanager`
  - Firefox: `HKCU\SOFTWARE\Mozilla\NativeMessagingHosts\com.abdownloadmanager`

Unit tests override `base_dir` (`tempfile::tempdir()`) and `registry_root` (`Software\ABDM-rs-Test-<uuid>`) so real user browser registry entries are never modified during testing.

## Verifying With the Real Chrome Extension

1. Install the AB Download Manager Chrome extension (`bbobopahenonfdgjgaleledndnnfhooj`).
2. Run `abdm-rs.exe` so the HTTP bridge listens on `127.0.0.1:15151` (verify with `curl -X POST http://127.0.0.1:15151/ping`).
3. To test Native Messaging from Chrome, ensure the manifest `path` points to an executable that accepts Chrome's stdio protocol directly without CLI arguments (e.g., a small `.cmd` wrapper invoking `abdm-rs.exe native-messaging run`, or a dedicated host binary), then register via `abdm-rs.exe native-messaging install --browser chrome`.
4. Trigger a download in Chrome and confirm the Add Download dialog opens with the URL, `Referer`/`Cookie` headers, `downloadPage`, and `suggestedName`.
