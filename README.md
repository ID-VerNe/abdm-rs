# abdm-rs

Windows-only Rust port of ABDownloadManager, built as a 5-crate Cargo workspace (`edition = "2021"`, `resolver = "2"`). The read-only Kotlin reference lives at `..\ab-download-manager`.

## Workspace Crates

| Crate | Role | Key Modules |
| --- | --- | --- |
| `crates/abdm-core` | Domain models, atomic JSON storage, queues, categories, settings, proxy config, and utilities (no networking or UI) | `download_item/` (`status`, `credentials`, `item`, `settings`), `part`, `storage/` (`transactional`, `paths`, `json_store`, `download_store`, `part_store`, `queue_store`, `config_stores`), `queue/` (`mod`, `schedule`), `category`, `settings`, `proxy`, `utils/` (`file_name_extractor`, `range_header_extractor`, `on_duplicate_strategy`, `duplicate_filter`, `speed_limiter`, `wildcard`) |
| `crates/abdm-win` | Windows OS integration with isolated test hooks and `UnsupportedPlatform` fallbacks on non-Windows targets | `registry`, `sparse_file`, `startup`, `deeplink`, `paths`, `proxy`, `appearance`, `clipboard`, `console`, `keep_awake`, `idle_time`, `shell`, `single_instance`, `taskbar`, `tray`, `window_icon` |
| `crates/abdm-bridge` | Browser extension compatibility bridge (local HTTP REST server + Chrome/Firefox Native Messaging stdio host & manifest/extension installer) | `models`, `backend`, `http_server`, `client`, `native_messaging/` (`messages`, `stdio`, `router`, `host`, `manifest`, `extension_install`, `registry`) |
| `crates/abdm-engine` | Async download engine (HTTP multi-connection + dynamic part splitting, HLS M3U8), persistence lifecycle, proxy resolution, and progress monitor | `http_client`, `proxy_resolver`, `destination`, `hls_parser`, `job`, `job_common`, `http_downloader/` (`mod`, `prepare`, `pool`, `part_worker`), `hls_downloader/` (`mod`, `prepare`, `segment_worker`), `manager`, `monitor` |
| `crates/abdm-app` | Runnable Windows desktop binary (`abdm-rs.exe`): `clap` CLI, `eframe`/`egui` GUI, themes, EN/zh-CN i18n, auto-updater, and bridge wiring | `main`, `cli`, `autostart`, `logging`, `backend`, `headless`, `native_host`, `theme`, `updater/` (`feed`, `download`, `engine_job`, `service`, `state`, `types`), `view_model`, `i18n/` (`locale`, `catalog`, `en`, `zh_cn`, `format`), `gui/` (`mod`, `state`, `selection`, `delete_confirm`, `tray`, `toolbar`, `sidebar`, `download_table/` (`mod`, `row`), `status_bar`, `update_banner`, `add_download_dialog`, `progress_dialog`, `settings_dialog/` (6 tabs), `queue_dialog`, `category_dialog`, `widgets`) and `build.rs` + `resources/` (`app.ico`, `icon.png`, `generate_icon.py`) |

## Quick Start & CLI Usage

Build and run the GUI:

```powershell
cargo run --release -p abdm-app
```

Exact CLI flags and subcommands from [`crates/abdm-app/src/cli.rs`](crates/abdm-app/src/cli.rs):

```text
abdm-rs [OPTIONS] [COMMAND]

Options:
  --minimized           Launch minimized to the system tray
  --background          Launch silently in the background (minimized to the system tray)
  --add <URL>           Pre-fill the Add Download dialog with this URL on launch
  --port <PORT>         Override the browser integration HTTP server port
  --debug               Enable verbose debug logging
  --data-dir <DIR>      Override application data directory (default: %LOCALAPPDATA%\ABDM-rs)

Commands:
  native-messaging install [--browser all|chrome|edge|brave|opera|vivaldi|chromium|firefox] [--extension-id <ID>]
  native-messaging uninstall [--browser all|chrome|edge|brave|opera|vivaldi|chromium|firefox]
  native-messaging run
  integration port [--port <PORT>]
  download <URL> [-o|--output-dir <DIR>] [-n|--name <FILENAME>] [-t|--threads <N>] [-H|--header <HEADER>]... [--referer <URL>] [--speed-limit <BYTES_PER_SEC>]
```

Default persistent data directory is `%LOCALAPPDATA%\ABDM-rs` (containing `downloads/`, `parts/`, `queues/`, `logs/abdm-rs.log`, `categories.json`, `per_host_settings.json`, `settings.json`, and `proxy.json`).

Release binaries are linked as a Windows GUI subsystem executable, so launching the app never opens a console window. GUI diagnostics go to `%LOCALAPPDATA%\ABDM-rs\logs\abdm-rs.log` and roll in place to keep the latest 1000 lines (legacy `.old` file is removed on open; if the log cannot be opened, diagnostics fall back to `%TEMP%\abdm-rs-last-resort.log`); CLI subcommands re-attach to the parent terminal when started from `cmd`/PowerShell. The log records application startup/shutdown, download lifecycle and retries, persistence/cleanup failures, updater milestones, corrupt-storage fallbacks, and GUI action failures.

## Browser Extension Bridge Compatibility

See [`crates/abdm-bridge/README.md`](crates/abdm-bridge/README.md) for full protocol and manual browser verification details. Summary:

- **HTTP server**: binds to loopback `127.0.0.1:15151` (not LAN broadcast).
- **Endpoints**:
  - `POST /add` — no API key, deduplicates `requestId` (5-min TTL), returns `text/plain` `"OK"`.
  - `GET /queues` — returns `application/json` array of `{ "id", "name" }`.
  - `POST /ping` — returns `text/plain` `"pong"`.
  - `POST /start-headless-download` — no API key (loopback-only bridge), returns `text/plain` `"OK"`.
- **Native Messaging host**:
  - Host name: `com.abdownloadmanager` (4-byte little-endian `u32` length prefix + UTF-8 JSON; 4 MiB read limit, 1 MiB write limit).
  - Manifests live under `%USERPROFILE%\.abdm\native_messaging\{chrome,firefox}\com.abdownloadmanager.json`.
  - HKCU registry keys under `HKCU\SOFTWARE\{Google\Chrome,Microsoft\Edge,BraveSoftware\Brave-Browser,Opera Software\Opera Stable,Vivaldi,Chromium,Mozilla}\NativeMessagingHosts\com.abdownloadmanager`.
  - Registration only writes the HKCU Native Messaging host entry and manifest file; it does not detect whether the browser extension itself is enabled.
- **One-click Chrome/Edge extension setup (Settings → Browser)**:
  - `Install Chrome Extension` / `Install Edge Extension` registers the Native Messaging host and writes the HKCU external-extension entry `HKCU\SOFTWARE\{Google\Chrome,Microsoft\Edge}\Extensions\bbobopahenonfdgjgaleledndnnfhooj` with `update_url=https://clients2.google.com/service/update2/crx`.
  - Chrome/Edge picks the store URL up immediately (or on next launch) and prompts the user to enable the official published extension; no local CRX/unpacked bundle or enterprise policy is used, so the browser is not marked as managed and the registration can be removed from the same tab.
  - `Open Chrome Web Store` opens the official listing as a fallback; the Settings tab shows the HKCU external-registration status for Chrome and Edge.
  - Removing the registration deletes only entries whose `update_url` matches the Chrome Web Store; browsers may uninstall extensions that were installed through that external registration on next restart (the UI hover text and result banner warn about this).

## Themes, Localization, and Keyboard Shortcuts

- **Themes** (`crates/abdm-app/src/theme.rs`): `System`, `Dark`, `Light`, `Obsidian`, and `DeepOcean`. Light primary uses the brand `#14517a` (white label 8.44:1, hover `#0f415f` 10.82:1). Dark uses a neutral `#1f1f1f` canvas with a same-hue lifted primary `#4a9bd0` and deep ink label `#0b1a24` (5.80:1 text, hover `#6bb6e3` 7.94:1; 5.41:1 / 4.97:1 / 4.52:1 against canvas / surface / elevated surfaces). Text/surface, muted, `on_primary`, semantic badge and brand-primary contrast pairs are unit-tested for WCAG 2.1.
- **Localization** (`crates/abdm-app/src/i18n/`): English (`en`) and Simplified Chinese (`zh-CN`).
- **Status bar chips**: the right side of the status bar pairs the browser bridge badge (`本地监听 :15151`, green when online / red when offline, click opens Browser Integration settings) directly left of the speed-limit chip; both use the same compact 20px chip geometry (`status_badge_button` / `status_chip_button`). All UI indicators, badges, buttons, sort markers, and warnings use plain text rather than emoji or glyph icons. Theme and language are switched from Settings → General (the former toolbar quick toggles were removed).
- **Settings dialog**: six tabs (General, Download, Network, Browser, Windows, About) with the tab bar and footer pinned around a scrollable body. `Apply` saves changes and keeps the dialog open; `Save` applies and closes; `Cancel` (or `Esc` / window close) discards the draft and closes. The read-only **About** tab shows the current version, GitHub repository and issue-tracker links, the log-folder shortcut, author/upstream attribution, and the Apache-2.0 license; its footer offers a single `Close` button.
- **Main table selection**: clicking a row selects it without scrolling the list back to that row. Dragging across rows (more than 5 px, outside column-resize grips) draws a marquee and selects the intersected visible rows (`Ctrl`/`Shift` while dragging adds them to the existing selection); `Ctrl`+click toggles individual rows, `Shift`+click selects the visible range from the anchor (`Ctrl+Shift` adds that range), `Shift+Arrow` extends from the anchor, `Ctrl+A` selects all visible rows, and `Esc` clears the selection. Multi-selection drives batch pause/resume/delete, and the toolbar exposes selection-aware actions.
- **Clipboard pre-fill**: opening `Add URL` without an explicit prefill reads the Windows clipboard and fills the first HTTP(S) URL it contains.
- **Delete default**: Settings → Download → "Delete local file by default" pre-checks "Also delete file from disk" for finished downloads.
- **Close to tray** (`crates/abdm-app/src/gui/tray.rs`, `crates/abdm-win/src/tray.rs`, `crates/abdm-win/src/taskbar.rs`): clicking the main window's close button does not exit the app. The window is minimized while its taskbar button is removed (`ITaskbarList`), and a notification-area icon (left click restores the main window, right click opens "Show main window" / "Exit", tooltip and menu follow the UI language) keeps the app reachable. The tray icon adopts the running app's title-bar icon once the window is realized (`WM_GETICON` -> `NIM_MODIFY`) instead of the generic fallback. Browser wake-ups still open only the standalone Add Download window while the main window stays in the tray. Only tray "Exit" and the updater's "Restart and install" (which call the same internal quit path) terminate the process. `--minimized` / `--background` start directly in the tray.
- **Application icon** (`crates/abdm-app/resources/`, `crates/abdm-app/build.rs`, `crates/abdm-app/src/gui/mod.rs`): a branded rounded-tile download-arrow icon (`#14517a` tile, white glyph) shipped as `app.ico` (16-256 px) and `icon.png` (256 px). `build.rs` compiles both an `RT_GROUP_ICON` and a `VERSIONINFO` resource (`FileDescription`/`ProductName` = `ABDM-rs`) into `abdm-rs.exe` with the Windows SDK's `rc.exe` (skipped with a warning if the tool is unavailable); the installer wizard uses the same icon. At runtime `ViewportBuilder::with_icon` sets it on the main window so the tray, taskbar, dialog title bars and Windows toast notifications all show it instead of the generic/egui default icon.
- **Window sizing**: OS window geometry is not persisted (`persist_window: false` plus a `window_builder` override that ignores any stale `"window"` entry in `%APPDATA%\abdm-rs\data\app.ron`). The main window always starts at 1160×700 (minimum 820×500), so the minimized-to-tray window state can no longer be restored as a tiny ~64 px window on the next launch.
- **Standalone download dialogs** (`crates/abdm-app/src/gui/add_download_dialog.rs`, `progress_dialog.rs`, `widgets/mod.rs`, `crates/abdm-win/src/window_icon.rs`): the Add Download, active-progress and completed windows are native top-level windows with the app icon copied onto their title bars (`WM_SETICON` from the root window's `WM_GETICON` icon). Every dialog pins its action bar to the bottom edge above the scrollable body (`dialog_footer_frame` / `dialog_footer_divider`), so primary actions (`立即开始`, `暂停`/`继续`, `打开文件`, `关闭`) are always directly clickable. Long download URLs, names and save paths are single-line truncated with the full text on hover; default sizes (Add 600x430, progress 600x460, completed 500x240) fit the standard content without scrolling; Add Download validation errors stay pinned above the footer; each dialog has one accent primary action.
- **Keyboard shortcuts** (`crates/abdm-app/src/gui/state.rs`):
  - `Ctrl+N` — open Add Download dialog
  - `Ctrl+F` — focus search box
  - `Ctrl+A` — select all visible downloads
  - `↑` / `↓` — move the single-row selection (when no dialog or text input is focused)
  - `Shift+↑` / `Shift+↓` — extend the row selection from the anchor
  - `Space` — batch pause/resume selected downloads (when no dialog or text input is focused)
  - `Delete` — open delete confirmation for all selected downloads (when no dialog or text input is focused)
  - `Esc` — close the topmost open dialog (`delete_confirm` -> `add` -> `category` -> `queue` -> `settings`), otherwise clear a non-empty search filter, otherwise clear the row selection

## Proxy Configuration

Settings → Network → Proxy mode configures how the download engine (`http_client` / HLS probe and segment requests) and the in-app auto-updater route traffic. The browser bridge client stays direct.

- **Use system** (fresh-install default): reads `HKCU\...\Internet Settings` (`ProxyEnable`, `ProxyServer`, `ProxyOverride`, `AutoConfigURL`). The live registry configuration is re-read for every new resolution, so new downloads follow Windows system proxy changes (enable/disable or server/override edits) without restarting ABDM or saving settings; existing saved `proxy.json` choices are preserved. When `AutoConfigURL` is present, the PAC script is evaluated through Windows WinHTTP; on evaluation failure it logs a warning and falls back to the manual registry proxy fields. Bypass matching supports leading-dot domains, implicit default ports (http/ws 80, https/wss 443, ftp 21), wildcard ports (`host:*`), bracketed/bare IPv6 hosts, and `<local>`.
- **Direct**: explicitly disables proxy discovery (`.no_proxy()`), so `HTTP_PROXY`/system proxy settings cannot affect downloads.
- **Manual**: HTTP or SOCKS5 (`socks5h://`, remote DNS) host and port, optional username/password (HTTP Basic or SOCKS5 authentication), and whitespace-separated bypass patterns (wildcards such as `*.example.com 192.168.1.*`). A URL matching a bypass rule connects directly.
- **PAC**: an `http://` or `https://` script URL without embedded credentials. `ByScript` requests are evaluated per target URL via Windows WinHTTP (`abdm-win::proxy::resolve_pac_proxy_for_url`).
- **WinHTTP / PAC limits**: the Windows WinHTTP PAC evaluator honors `DIRECT`, `PROXY host:port`, and `SOCKS`/`SOCKS4`/`SOCKS5` results (mapped to `http`/`socks4`/`socks5` proxy URLs); system proxy credentials are not supported. Only PAC evaluation results (including `AutoConfigURL` evaluations used by `UseSystem` and explicit `PAC` scripts) are cached per script + target URL in `ProxyResolver` (`pac|{script}|{target_url}`) and cleared whenever HTTP proxy settings are saved or applied; system registry/manual proxy lookups are never cached.
- Validation rejects invalid host/port combinations, malformed PAC URLs, and non-HTTP(S) PAC URLs at save time before persisting `proxy.json`.

## Releases & Auto-Update

- **CI release** ([`.github/workflows/release.yml`](.github/workflows/release.yml)): every push to `main` (or manual `workflow_dispatch`) builds the Windows binaries on `windows-latest`, compiles the Inno Setup installer (`installer/abdm-rs.iss`), packages a portable zip, signs the release checksums with an Ed25519 key from the `UPDATE_SIGNING_KEY` repository secret (`scripts/generate_update_manifest.py`), and publishes a GitHub Release with:
  - `abdm-rs-<version>-setup.exe` — per-user installer (`%LOCALAPPDATA%\Programs\ABDM-rs`, no admin required, Start Menu shortcut, optional desktop icon, uninstaller)
  - `abdm-rs-<version>-portable-x64.zip` — `abdm-rs.exe` + `README.md` + `LICENSE`
  - `SHA256SUMS`, `SHA256SUMS.sig` (base64 Ed25519 signature over `abdm-rs release <version>\n<sums>`), and `update.json` (schema, version, release page URL, notes, installer name/size/SHA-256/URL, plus the signed checksum payload)
  - Release notes are generated from commits since the previous tag.
- **Versioning**: releases are named by build timestamp in China Standard Time (UTC+8), formatted `yyyy.MMdd.HHmmss` (e.g. `2026.1222.201635`), with tag `v<version>`. CI computes the timestamp on every push to `main`, advances by one second if that tag already exists, and injects it via `ABDM_RELEASE_VERSION` into the binary, installer filename, and release tag. `Cargo.toml`'s workspace version is a baseline timestamp for local dev builds.
- **In-app updater** (`crates/abdm-app/src/updater/`):
  - **Signed feed with fallback**: reads `releases/latest/download/update.json` first and verifies its Ed25519 signature with the embedded public key (`uGN+jxFwUENcJMV7DzEZBEpdLCO/nF/Dt9hn4F9CSLY=`). Parse/version ordering accepts `year.MMdd.HHmmss` (and legacy `x.y.z`). Only when the manifest is unavailable (network error/404) does it fall back to the GitHub API, where it still downloads and verifies `SHA256SUMS` + `SHA256SUMS.sig` before trusting the installer hash. Signature or checksum verification failures abort the check instead of silently falling back.
  - **Engine-backed download**: runs installer downloads through the shared `abdm-engine` `HttpDownloadJob` (multi-connection HTTP Range parts, dynamic splitting, engine retries/backoff, persisted parts under `updates/.engine`, and app download settings for thread count, retry count, sparse allocation, and global speed limit). Requires both download URL and SHA-256 from the signed manifest, reuses a verified existing installer, stages to `<asset>.part`, verifies file size and SHA-256 before renaming into `%LOCALAPPDATA%\ABDM-rs\updates\`, and cleans up engine job metadata afterwards.
  - **Proxy-aware**: feed checks and installer downloads reuse the same `HttpDownloaderClient` as the download manager (`Direct` uses `.no_proxy()`), `UseSystem` re-reads the live Windows system proxy on each new resolution, and saving/applying proxy settings in Settings updates the proxy and clears the shared resolver's PAC-result cache immediately.
  - **Scheduling & persisted state** (`update-state.json`): when "Check for updates automatically" is enabled, checks run ~8 s after launch and every configured interval (default 6 hours, configurable 1–168 hours). Background auto-downloads are throttled to at least the configured interval apart (default 24 hours, configurable 1–720 hours); manual checks and retries bypass the throttle. A failed download schedules one retry after 30 minutes. Dismissing a banner hides that version for 72 hours. Old `.part` files, stale installer engine metadata, and installers not newer than the current version are cleaned up at startup and after staging, while the newly staged installer is kept.
  - **Banner & settings**: the banner shows update size, download progress/bytes/speed, a short release-notes preview, and a Retry button on failure. Settings → General exposes "Download updates automatically" (default on), "Restart and install automatically when idle" (default off; only fires when an update is `Ready`, no downloads are active, and no dialog is open), and the numeric hours controls for "Check interval" and "Background auto-download interval". All updater strings are localized in English and Simplified Chinese.
  - **Install**: "Restart and install" launches the staged installer silently (`/VERYSILENT /SP- /CLOSEAPPLICATIONS /RESTARTAPPLICATIONS /NORESTART`) and closes the app; the installer relaunches the updated app. Without an installer asset, the banner falls back to opening the GitHub Release page.

## Build & Verification

```powershell
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo build --release --workspace
```

## Verification Status & Caveats

- Automated tests cover all 5 crates: `abdm-core` (17 unit + 19 integration, including fresh-install `proxy.json` default preserving explicit saved choices and portable `$DOWNLOAD`/`$HOME` path tokens), `abdm-win` (37, including isolated registry proxy parsing, bypass matching, and local WinHTTP PAC evaluation tests), `abdm-bridge` (17 unit + 5 integration, including isolated HKCU external-extension registration round-trip tests), `abdm-engine` (23 unit + 17 integration, including local embedded `axum` HTTP/HLS/redirect/retry/ETag/monitor tests, manual proxy bypass/auth mock-proxy tests, PAC-only resolution caching, and local PAC end-to-end resolution/cache tests), and `abdm-app` (120, including settings validation/apply-rollback tests, shared control-height tests, updater signed-manifest/API-fallback/engine-download/Range-resume/checksum tests, persisted throttle/dismiss/retry state, custom check/throttle intervals, installer cleanup, service auto-download/retry/local-proxy routing, update banner helper tests, bundled icon decoding, brand palette contrast, dialog size invariants, i18n catalog completeness, download-table row-click regression tests, and `SelectionState` marquee/multi-select unit tests). Total: 255 tests.
- `cargo test --workspace --locked`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, and `cargo build --release --workspace --locked` pass with 0 warnings.
- Verified against a live GitHub Releases redirect (`ABDownloadManager_1.12.0_windows_x64.exe`, 78,746,114 bytes) with matching SHA-256 across two downloaded copies.
- Not auto-tested in CI/unit tests: live browser extension popup/capture UI (the HKCU external-extension registration was verified manually against real Chrome 159: Chrome live-watched the registry key, showed the "added by another program" prompt with "Enable extension", and installed `AB Download Manager Browser Integration 1.6.0`), real mouse clicks on the notification-area icon / its context menu (the Win32 callback path, restore, close-to-tray state and quit flow were verified manually with synthetic window messages), real mouse interaction with the standalone dialogs (layouts, pinned footers, icon propagation and truncation were verified with `PrintWindow` captures of live windows), Explorer/ShellExecute GUI launch calls (`reveal_in_explorer`, `open_path`, `open_folder`, `open_url`), real remote/corporate HTTP or SOCKS5 proxy servers and live OS-wide proxy toggles (forwarding, exclusion headers, auth, and PAC evaluation are covered against local loopback mock proxy/PAC servers), end-to-end CI release signing (manifest generation/signature verification is covered by local fixtures and the Python script), real GUI mouse interaction with the update banner/settings auto-restart flow (including real-mouse drag marquee selection on the main table, which is covered by headless egui row-click and `SelectionState` unit tests), real wall-clock scheduling (covered by state transition/unit tests), and disk-full `NoSpaceInStorage` fault injection.

## Acknowledgements

This project is an independent Rust reimplementation inspired by, and protocol-compatible with, [ABDownloadManager](https://github.com/amir1376/ab-download-manager) by [amir1376](https://github.com/amir1376). The original Kotlin application was used as the read-only reference for the domain model, browser extension bridge protocol, and UI behavior. Many thanks to the upstream author and all contributors for their work.

Upstream ABDownloadManager is distributed under the Apache License 2.0; this repository is likewise licensed under Apache-2.0 (see [`LICENSE`](LICENSE)). All trademarks and original project assets belong to their respective owners.
