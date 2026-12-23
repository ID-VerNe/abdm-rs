# AGENTS.md — `abdm-rs`

Engineering guide for AI coding agents working in `D:\projects\download_manager\abdm-rs`.

## Workspace Layout & Crate Boundaries

Keep dependencies flowing strictly downward and respect each crate's responsibility:

- `crates/abdm-core`: pure domain models, atomic JSON storage, queues, categories, settings, proxy data, filename/range/duplicate/throttler helpers. No HTTP client, no `axum`, no Win32 APIs, no UI.
- `crates/abdm-win`: Windows OS APIs (`registry`, `sparse_file`, `startup`, `deeplink`, `paths`, `proxy`, `appearance`, `clipboard`, `keep_awake`, `idle_time`, `shell`, `single_instance`). Non-Windows builds must keep compiling cleanly via `#[cfg(windows)]` fallbacks.
- `crates/abdm-bridge`: ABDownloadManager-compatible browser bridge (loopback HTTP REST server on `127.0.0.1:15151`, Native Messaging stdio framing/router/host, manifest & HKCU installer). Preserve exact JSON field names (`camelCase`), status codes, content types, and auth rules matching Kotlin source.
- `crates/abdm-engine`: async downloader (`reqwest` + `tokio`), destinations, M3U8 parser, HTTP/HLS jobs, `DownloadManager`, and `DownloadMonitor`.
- `crates/abdm-app`: `abdm-rs.exe` binary (`clap` CLI, `eframe`/`egui` GUI, `IntegrationBackend` adapter, `theme`, `i18n`).

The upstream Kotlin repository at `D:\projects\download_manager\ab-download-manager` is **read-only reference**. Do not modify it.

## Modularity (SRP & DRY)

- Keep production `.rs` files small and single-purpose (target roughly `<= 400` lines; split into submodules when a file grows multiple concerns).
- Extract shared boilerplate into focused helpers (examples already in place: `storage/json_store.rs` `JsonFileStore`, `abdm-engine/src/job_common.rs`, `gui/widgets.rs`).
- Do not duplicate logic across HTTP/HLS jobs, storage implementations, or dialog tabs.

## Key Invariants & Gotchas

1. **`tokio::sync::watch` dropped receivers**: `watch::Sender::send()` returns `Err` and **does not update** the stored value when there are 0 active receivers. Always keep a `watch::Receiver` alive (e.g., on `DownloadMonitor`) or use `send_replace()` so `snapshot()` never freezes on stale data.
2. **Tokio runtime required during GUI startup**: `DownloadManager::from_config`, `manager.boot()`, and `DownloadMonitor::start` call `tokio::spawn`. Invoke them inside an active Tokio runtime (`rt.block_on(...)` or `rt.enter()`), never outside it.
3. **UI mutations and error reporting**: After `add`, `remove`, `reset`, `pause`, `resume`, or `probe` actions, refresh the monitor snapshot (plus optimistic local removal where needed), call `ctx.request_repaint()`, and surface errors via toast/inline banner rather than discarding them with `let _ =`.
4. **Isolated Windows registry tests**: Tests covering `startup`, `deeplink`, `proxy`, or Native Messaging manifests MUST write under unique temporary subkeys (`HKCU\Software\ABDM-rs-Test-<uuid>`) with `Drop` cleanup and `tempfile` directories. Never touch real user `Run`, `Classes`, or `NativeMessagingHosts` keys in automated tests.
5. **Native Messaging stdout hygiene**: In `abdm-rs native-messaging run`, `stdout` carries strict 4-byte little-endian length-prefixed JSON frames. Direct all `tracing`/diagnostic logs to `stderr` only.
6. **i18n and theme contrast**: Route all user-facing GUI text through `crates/abdm-app/src/i18n/` (keep both `en.rs` and `zh_cn.rs` in sync). Keep `crates/abdm-app/src/theme.rs` palette tokens passing the built-in WCAG 2.1 contrast tests (`>= 4.5:1`).
7. **Default proxy mode**: `abdm_core::ProxyData::default()` stays `ProxyMode::Direct` to match upstream Kotlin defaults.
8. **Proxy resolution boundary**: all engine proxy decisions go through `abdm-engine/src/proxy_resolver.rs` (`ProxyResolver`), while Windows registry reading and WinHTTP PAC evaluation live in `abdm-win/src/proxy.rs`. Keep `Direct` on `.no_proxy()`, honor manual `exclude_url_patterns`, and clear the resolver cache from `HttpDownloaderClient::update_config`. Windows WinHTTP PAC evaluation supports `DIRECT`/`PROXY` results only (`SOCKS` is treated as direct), and system/PAC resolutions are cached per URL until settings change.

## Verification Commands

Run after code changes (in `D:\projects\download_manager\abdm-rs`):

```powershell
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo build --release --workspace
```

For single-crate iteration during development, use `-p <crate>` (with `--no-deps` on `clippy` when peers are mid-edit). When editing `abdm-win` or `abdm-bridge` registry code, verify zero leftover `HKCU\Software\ABDM-rs-Test-*` keys.

## Reporting Rules

- Report exact command results (pass/fail/ignored counts, warning counts, and output paths).
- Distinguish verified behavior from untested manual items (such as live Chrome extension UI or external proxies).
- Keep swarm board messages concise and tag only the next agent who needs to act.
