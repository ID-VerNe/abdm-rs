# AGENTS.md — `abdm-rs`

Engineering guide for AI coding agents working in `D:\projects\download_manager\abdm-rs`.

## Workspace Layout & Crate Boundaries

Keep dependencies flowing strictly downward and respect each crate's responsibility:

- `crates/abdm-core`: pure domain models, atomic JSON storage, queues, categories, settings, per-host rules, checksums, portable path variables, proxy data, filename/range/duplicate/throttler helpers. No HTTP client, no `axum`, no Win32 APIs, no UI.
- `crates/abdm-win`: Windows OS APIs (`registry`, `sparse_file`, `startup`, `deeplink`, `proxy`, `appearance`, `audio`, `clipboard`, `console`, `keep_awake`, `power`, `shell`, `single_instance`, `taskbar`, `tray`, `window_icon`). Non-Windows builds must keep compiling cleanly via `#[cfg(windows)]` fallbacks.
- `crates/abdm-bridge`: ABDownloadManager-compatible browser bridge (loopback HTTP REST server on `127.0.0.1:15151` with `Host`/`Origin` guard, restricted CORS, `application/json` checks, and optional `api_token`; Native Messaging stdio framing/router/host; manifest & HKCU installer). Preserve exact JSON field names (`camelCase`), status codes, content types, and security guards matching Kotlin source and hardening requirements.
- `crates/abdm-engine`: async downloader (`reqwest` + `tokio`), destinations, M3U8 parser, HTTP/HLS jobs, `DownloadManager`, background `QueueScheduler`, and event-driven `DownloadMonitor`.
- `crates/abdm-app`: `abdm-rs.exe` binary (`clap` CLI, `eframe`/`egui` GUI, `IntegrationBackend` adapter, `updater`, `power`, `headless`, `native_host`, `theme`, `i18n`).

The upstream Kotlin repository at `D:\projects\download_manager\ab-download-manager` is **read-only reference**. Do not modify it.

## Modularity (SRP & DRY)

- Keep production `.rs` files small and single-purpose (target roughly `<= 400` lines; split into submodules when a file grows multiple concerns).
- Extract shared boilerplate into focused helpers (examples already in place: `storage/json_store.rs` `JsonFileStore`, `abdm-engine/src/job_common.rs`, `gui/widgets/` (`mod`, `buttons`, `modal`, `menus`, `disclosure`)).
- Do not duplicate logic across HTTP/HLS jobs, storage implementations, or dialog tabs.

## Key Invariants & Gotchas

1. **`tokio::sync::watch` dropped receivers**: `watch::Sender::send()` returns `Err` and **does not update** the stored value when there are 0 active receivers. Always keep a `watch::Receiver` alive (e.g., on `DownloadMonitor`) or use `send_replace()` so `snapshot()` never freezes on stale data.
2. **Tokio runtime required during GUI startup**: `DownloadManager::from_config`, `manager.boot()`, and `DownloadMonitor::start` call `tokio::spawn`. Invoke them inside an active Tokio runtime (`rt.block_on(...)` or `rt.enter()`), never outside it.
3. **UI mutations and error reporting**: After `add`, `remove`, `reset`, `pause`, `resume`, or `probe` actions, refresh the monitor snapshot (plus optimistic local removal where needed), call `ctx.request_repaint()`, and surface errors via toast/inline banner rather than discarding them with `let _ =`.
4. **Isolated Windows registry tests**: Tests covering `startup`, `deeplink`, `proxy`, or Native Messaging manifests MUST write under unique temporary subkeys (`HKCU\Software\ABDM-rs-Test-<uuid>`) with `Drop` cleanup and `tempfile` directories. Never touch real user `Run`, `Classes`, or `NativeMessagingHosts` keys in automated tests.
5. **Native Messaging stdout hygiene**: In `abdm-rs native-messaging run`, `stdout` carries strict 4-byte little-endian length-prefixed JSON frames. Direct all `tracing`/diagnostic logs to `stderr` only.
6. **i18n, accessibility, and WCAG 2.2 AA contrast**: Route all user-facing GUI text through `crates/abdm-app/src/i18n/` (keep both `en.rs` and `zh_cn.rs` in sync). Keep `crates/abdm-app/src/theme.rs` palette tokens passing the built-in WCAG 2.2 AA text (`>= 4.5:1`) and non-text (`>= 3.0:1`) contrast tests across all 4 themes. Route all in-window modals through `ModalFocusHost` / `show_modal_window` (`gui/widgets/modal.rs`) so background panels are disabled and keyboard focus is saved/trapped/restored, and use `focus_hover_disclosure` (`gui/widgets/disclosure.rs`, SC 1.4.13) for truncated-text or detail popups so they are accessible on keyboard focus and dismissible on `Escape` without moving focus.
7. **Default proxy mode**: `abdm_core::ProxyData::default()` stays `ProxyMode::Direct` to match upstream Kotlin defaults, while fresh installs / a missing `proxy.json` use `ProxyData::install_default()` (`ProxyMode::UseSystem`) via `FileProxyStorage::load` and the GUI fallback. Explicitly saved `proxy.json` values (including `Direct`) must be preserved.
8. **Proxy resolution boundary**: all engine proxy decisions go through `abdm-engine/src/proxy_resolver.rs` (`ProxyResolver`), while Windows registry reading and WinHTTP PAC evaluation live in `abdm-win/src/proxy.rs`. Keep `Direct` on `.no_proxy()`, honor manual `exclude_url_patterns`, and clear the resolver cache from `HttpDownloaderClient::update_config` (and `UpdateService::update_proxy` after proxy settings apply). Windows WinHTTP PAC evaluation supports `DIRECT`, `PROXY`, and `SOCKS`/`SOCKS4`/`SOCKS5` results (mapped to `http`/`socks4`/`socks5` proxy URLs). `UseSystem` must re-read live system registry proxy settings on every resolution (no cached system result) so new downloads follow OS proxy changes; only PAC evaluation results are cached, per script + target URL (`pac|{normalized_script}|{target_url}`), until settings change.
9. **Updater trust boundary**: `crates/abdm-app/src/updater/feed.rs` must verify the Ed25519 signature of `update.json` (message `abdm-rs release {version}\n{sums}`) with the embedded public key before trusting any installer URL/SHA-256. Only an unavailable manifest (network/404) may fall back to the GitHub API, and that fallback must still verify downloaded `SHA256SUMS` + `SHA256SUMS.sig`; signature/security failures never fall back. Downloads require both URL and checksum, verify SHA-256 before renaming, and keep asset names sanitized. The updater reuses the download manager's shared `HttpDownloaderClient` and downloads via `abdm-engine`'s `HttpDownloadJob` (persisted parts in `updates/.engine`, forced `append_extension_to_incomplete_downloads = false`, staging as `<asset>.part` then SHA-256 verify + rename + job metadata cleanup).
10. **Updater persistence & cleanup**: state lives in `%LOCALAPPDATA%\ABDM-rs\update-state.json` (atomic temp+rename, corrupt/missing file falls back to defaults). Background `Startup`/`Scheduled` auto-downloads obey the configurable throttle (`AppSettings::update_download_throttle_hours`, default 24h) and periodic checks obey `update_check_interval_hours` (default 6h); `Manual`/`Retry` bypass the throttle. Download failures schedule one 30m retry; dismissed banners last 72h. Cleanup may only delete `.part` files and `abdm-rs-<version>-setup.exe` at or below the current version, plus the `updates/.engine` job cache, and must keep the just-staged installer.
11. **Release signing & pinned tooling**: `scripts/generate_update_manifest.py` signs `SHA256SUMS` with the `UPDATE_SIGNING_KEY` GitHub secret (Ed25519 PKCS#8 PEM). Never commit the private key or weaken signature verification; keep `update.json` schema/field names aligned between the script and `updater/feed.rs`, and keep release signing Python dependencies hash-pinned in `scripts/requirements-release.txt` (installed with `--require-hashes --only-binary=:all:` in a secret-free CI step).
12. **Auto restart safety**: optional auto-restart (default off) only fires when the updater state is `Ready`, `snapshot.active_count == 0`, no power countdown is active, and no settings/add/edit/checksum/per-host-rules/queue/category/delete/confirm dialog is open; it runs at most once per session.
13. **Security boundaries (bridge, `open_url`, HLS credentials, updater `html_url`)**:
    - `abdm-bridge`'s `build_router` wraps all endpoints in `host_and_origin_guard` (`403 Forbidden` on missing/duplicate/non-loopback/wrong-port `Host` or disallowed/duplicate non-`OPTIONS` `Origin`), restricts CORS to browser-extension and loopback HTTP origins, enforces `Content-Type: application/json` (`415`) on JSON POST endpoints, and supports optional constant-time `api_token` validation (`401`).
    - `abdm_win::shell::open_url` strictly permits `http://` and `https://` URLs with a non-empty host and no control characters (`WinError::InvalidArgument` otherwise); `download_page` is similarly validated at bridge ingestion and in `EditDownloadDialog`; updater `html_url` is restricted to `https://github.com/ID-VerNe/abdm-rs/...` with fallback to `UpdateEndpoints::default().releases_page`.
    - HLS playlist/init-map/segment requests MUST scope credentials via `RequestCredentials::for_target_url` so `Authorization`, `Proxy-Authorization`, `Cookie`, `Cookie2`, and HTTP Basic credentials are never sent cross-origin.

## Pre-Commit Hooks

Enable the native `.githooks/pre-commit` hook once per clone (idempotent; skips without overwriting if `core.hooksPath` already points elsewhere):

```powershell
pwsh -File scripts/enable-hooks.ps1
```

Disable hooks and restore Git's default `.git/hooks` directory:

```powershell
pwsh -File scripts/enable-hooks.ps1 -Disable
```

What `.githooks/pre-commit` checks on staged files:
- Exits cleanly on empty commits (no staged files).
- Verifies Rust formatting on staged `.rs` files (`cargo fmt --check` / `rustfmt --edition 2021`).
- Runs `scripts/check-staged.ps1 -Staged` to block PEM private keys (such as `UPDATE_SIGNING_KEY`), disallowed build outputs (`.exe`, `.dll`, `.pdb`, `.log`, `target/`, `dist/`), and oversized binary assets (`> 512 KiB`).

Emergency bypass: `git commit --no-verify` skips only the local hook for that commit and **must not** be used routinely. Fix reported formatting or `POLICY:` violations before committing; GitHub Actions CI still enforces full checks on pull requests.

## Verification Commands

Run after code changes (in `D:\projects\download_manager\abdm-rs`):

```powershell
cargo fmt --check
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo build --release --workspace
```

For single-crate iteration during development, use `-p <crate>` (with `--no-deps` on `clippy` when peers are mid-edit). When editing `abdm-win` or `abdm-bridge` registry code, verify zero leftover `HKCU\Software\ABDM-rs-Test-*` keys.

## Reporting Rules

- Report exact command results (pass/fail/ignored counts, warning counts, and output paths).
- Distinguish verified behavior from untested manual items (such as live Chrome extension UI or external proxies).
- Keep swarm board messages concise and tag only the next agent who needs to act.
