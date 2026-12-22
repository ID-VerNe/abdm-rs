# abdm-rs

Windows-only Rust port of ABDownloadManager, built as a 5-crate Cargo workspace (`edition = "2021"`, `resolver = "2"`). The read-only Kotlin reference lives at `..\ab-download-manager`.

## Workspace Crates

| Crate | Role | Key Modules |
| --- | --- | --- |
| `crates/abdm-core` | Domain models, atomic JSON storage, queues, categories, settings, proxy config, and utilities (no networking or UI) | `download_item/` (`status`, `credentials`, `item`, `settings`), `part`, `storage/` (`transactional`, `paths`, `json_store`, `download_store`, `part_store`, `queue_store`, `config_stores`), `queue/` (`mod`, `schedule`), `category`, `settings`, `proxy`, `utils/` (`file_name_extractor`, `range_header_extractor`, `on_duplicate_strategy`, `duplicate_filter`, `speed_limiter`, `wildcard`) |
| `crates/abdm-win` | Windows OS integration with isolated test hooks and `UnsupportedPlatform` fallbacks on non-Windows targets | `registry`, `sparse_file`, `startup`, `deeplink`, `paths`, `proxy`, `appearance`, `clipboard`, `keep_awake`, `idle_time`, `shell`, `single_instance` |
| `crates/abdm-bridge` | Browser extension compatibility bridge (local HTTP REST server + Chrome/Firefox Native Messaging stdio host & manifest installer) | `models`, `backend`, `http_server`, `client`, `native_messaging/` (`messages`, `stdio`, `router`, `host`, `manifest`) |
| `crates/abdm-engine` | Async download engine (HTTP multi-connection + dynamic part splitting, HLS M3U8), persistence lifecycle, and progress monitor | `http_client`, `destination`, `hls_parser`, `job`, `job_common`, `http_downloader/` (`mod`, `prepare`, `pool`, `part_worker`), `hls_downloader/` (`mod`, `prepare`, `segment_worker`), `manager`, `monitor` |
| `crates/abdm-app` | Runnable Windows desktop binary (`abdm-rs.exe`): `clap` CLI, `eframe`/`egui` GUI, themes, EN/zh-CN i18n, and bridge wiring | `main`, `cli`, `backend`, `headless`, `native_host`, `theme`, `view_model`, `i18n/` (`locale`, `catalog`, `en`, `zh_cn`, `format`), `gui/` (`mod`, `state`, `toolbar`, `sidebar`, `download_table`, `status_bar`, `add_download_dialog`, `progress_dialog`, `settings_dialog/`, `queue_dialog`, `category_dialog`, `widgets`) |

## Quick Start & CLI Usage

Build and run the GUI:

```powershell
cargo run --release -p abdm-app
```

Exact CLI flags and subcommands from [`crates/abdm-app/src/cli.rs`](crates/abdm-app/src/cli.rs):

```text
abdm-rs [OPTIONS] [COMMAND]

Options:
  --minimized           Launch minimized to taskbar/tray
  --background          Launch in background mode (silent startup)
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

Default persistent data directory is `%LOCALAPPDATA%\ABDM-rs` (containing `downloads/`, `parts/`, `queues/`, `categories.json`, `per_host_settings.json`, `settings.json`, and `proxy.json`).

## Browser Extension Bridge Compatibility

See [`crates/abdm-bridge/README.md`](crates/abdm-bridge/README.md) for full protocol and manual browser verification details. Summary:

- **HTTP server**: binds to loopback `127.0.0.1:15151` (not LAN broadcast).
- **Endpoints**:
  - `POST /add` — optional `X-Api-Key`, deduplicates `requestId` (5-min TTL), returns `text/plain` `"OK"`.
  - `GET /queues` — optional `X-Api-Key`, returns `application/json` array of `{ "id", "name" }`.
  - `POST /ping` — optional `X-Api-Key`, returns `text/plain` `"pong"`.
  - `POST /start-headless-download` — requires matching `X-Api-Key`, returns `text/plain` `"OK"`.
- **Native Messaging host**:
  - Host name: `com.abdownloadmanager` (4-byte little-endian `u32` length prefix + UTF-8 JSON; 4 MiB read limit, 1 MiB write limit).
  - Manifests live under `%USERPROFILE%\.abdm\native_messaging\{chrome,firefox}\com.abdownloadmanager.json`.
  - HKCU registry keys under `HKCU\SOFTWARE\{Google\Chrome,Microsoft\Edge,BraveSoftware\Brave-Browser,Opera Software\Opera Stable,Vivaldi,Chromium,Mozilla}\NativeMessagingHosts\com.abdownloadmanager`.
  - Registration only writes the HKCU Native Messaging host entry and manifest file; it does not detect whether the browser extension itself is installed.

## Themes, Localization, and Keyboard Shortcuts

- **Themes** (`crates/abdm-app/src/theme.rs`): `System`, `Dark`, `Light`, `Obsidian`, and `DeepOcean`. Text/surface, muted, `on_primary`, and semantic badge pairs are unit-tested for WCAG 2.1 contrast ratio `>= 4.5:1`.
- **Localization** (`crates/abdm-app/src/i18n/`): English (`en`) and Simplified Chinese (`zh-CN`).
- **Settings dialog**: `Apply` saves changes and keeps the dialog open; `Save` applies and closes; `Cancel` (or `Esc` / window close) discards the draft and closes.
- **Clipboard pre-fill**: opening `Add URL` without an explicit prefill reads the Windows clipboard and fills the first HTTP(S) URL it contains.
- **Delete default**: Settings → Download → "Delete local file by default" pre-checks "Also delete file from disk" for finished downloads.
- **Keyboard shortcuts** (`crates/abdm-app/src/gui/state.rs`):
  - `Ctrl+N` — open Add Download dialog
  - `Ctrl+F` — focus search box
  - `Space` — pause/resume selected download (when no dialog or text input is focused)
  - `Delete` — open delete confirmation for selected download (when no dialog or text input is focused)
  - `Esc` — close the topmost open dialog (`delete_confirm` -> `add` -> `category` -> `queue` -> `settings`) or clear the search filter

## Build & Verification

```powershell
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo build --release --workspace
```

## Verification Status & Caveats

- Automated tests cover all 5 crates: `abdm-core` (16), `abdm-win` (24), `abdm-bridge` (14 unit + 5 integration), `abdm-engine` (11 unit + 15 integration, including local embedded `axum` HTTP/HLS/redirect/retry/ETag/monitor tests), and `abdm-app` (26).
- `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo build --release --workspace` pass with 0 warnings.
- Verified against a live GitHub Releases redirect (`ABDownloadManager_1.12.0_windows_x64.exe`, 78,746,114 bytes) with matching SHA-256 across two downloaded copies.
- Not auto-tested in CI/unit tests: live Chrome/Edge extension popup & capture UI, Explorer/ShellExecute GUI launch calls (`reveal_in_explorer`, `open_path`, `open_folder`, `open_url`), external real HTTP/SOCKS proxy forwarding, and disk-full `NoSpaceInStorage` fault injection.

## Acknowledgements

This project is an independent Rust reimplementation inspired by, and protocol-compatible with, [ABDownloadManager](https://github.com/amir1376/ab-download-manager) by [amir1376](https://github.com/amir1376). The original Kotlin application was used as the read-only reference for the domain model, browser extension bridge protocol, and UI behavior. Many thanks to the upstream author and all contributors for their work.

Upstream ABDownloadManager is distributed under the Apache License 2.0; this repository is likewise licensed under Apache-2.0 (see [`LICENSE`](LICENSE)). All trademarks and original project assets belong to their respective owners.
