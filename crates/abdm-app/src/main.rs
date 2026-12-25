// Release builds are linked as Windows GUI-subsystem binaries so launching
// the app from Explorer / the installer / Windows Run never opens a console
// window. CLI subcommands re-attach to the parent console in `main()`.
// (`not(test)` keeps `cargo test --release` output visible.)
#![cfg_attr(
    all(not(debug_assertions), not(test), target_os = "windows"),
    windows_subsystem = "windows"
)]

mod autostart;
mod backend;
mod cli;
mod gui;
mod headless;
mod i18n;
mod logging;
mod native_host;
mod power;
mod theme;
mod updater;
mod view_model;

use std::sync::Arc;

use abdm_bridge::client::BridgeClient;
use abdm_core::{AppSettingsStorage, FileAppSettingsStorage, StoragePaths, TransactionalFileSaver};
use anyhow::Result;
use clap::Parser;

use crate::cli::{Cli, Commands, IntegrationCmd, NativeMessagingCmd};

fn load_configured_port(data_dir: Option<&std::path::Path>, override_port: Option<u16>) -> u16 {
    if let Some(p) = override_port {
        return p;
    }
    let paths = match data_dir {
        Some(d) => StoragePaths::new(d),
        None => StoragePaths::default_paths(),
    };
    let storage =
        FileAppSettingsStorage::new(paths.app_settings_file(), TransactionalFileSaver::new());
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    match rt {
        Ok(r) => r
            .block_on(storage.load())
            .map(|s| s.api_port)
            .unwrap_or(abdm_bridge::DEFAULT_PORT),
        Err(_) => abdm_bridge::DEFAULT_PORT,
    }
}

fn main() -> Result<()> {
    // GUI-subsystem release binaries have no console of their own. When a CLI
    // subcommand is invoked from a terminal, re-attach to that terminal before
    // clap parses (so `--help`, errors and command output remain visible).
    // Launch from Explorer has no parent console and stays silent.
    // The Native Messaging stdio host is owned by the browser (through the
    // `.cmd` wrapper's hidden console); AttachConsole would replace its
    // stdin/stdout pipes, so it must never re-attach.
    #[cfg(all(windows, not(debug_assertions)))]
    if !cli::is_gui_only_invocation(std::env::args_os())
        && !cli::is_native_messaging_run(std::env::args_os())
    {
        let _ = abdm_win::console::attach_parent_console();
    }

    let cli = Cli::parse();

    let is_native_run = matches!(
        cli.command,
        Some(Commands::NativeMessaging {
            command: NativeMessagingCmd::Run
        })
    );
    // Keep stdout completely clean for Native Messaging binary stdio framing.
    if cli.command.is_some() {
        logging::init_cli_logging(cli.debug, is_native_run);
    } else {
        let storage = match cli.data_dir.as_deref() {
            Some(dir) => StoragePaths::new(dir),
            None => StoragePaths::default_paths(),
        };
        logging::init_gui_logging(cli.debug, &storage.log_file());
    }

    match cli.command {
        Some(Commands::NativeMessaging { command }) => match command {
            NativeMessagingCmd::Install {
                browser,
                extension_id,
            } => {
                let browsers = native_host::resolve_browsers(browser);
                let statuses =
                    native_host::install_native_messaging(browsers, extension_id.as_deref())?;
                for st in statuses {
                    println!(
                        "{}: {} ({})",
                        st.browser.display_name(),
                        if st.is_installed() {
                            "installed"
                        } else {
                            "failed"
                        },
                        st.manifest_path.display()
                    );
                }
                Ok(())
            }
            NativeMessagingCmd::Uninstall { browser } => {
                let browsers = native_host::resolve_browsers(browser);
                native_host::uninstall_native_messaging(browsers)?;
                println!("Native Messaging host uninstalled.");
                Ok(())
            }
            NativeMessagingCmd::Run => {
                let port = load_configured_port(cli.data_dir.as_deref(), cli.port);
                let rt = tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build()?;
                rt.block_on(native_host::run_native_messaging_host(port))
            }
        },
        Some(Commands::Integration {
            command: IntegrationCmd::Port { port },
        }) => {
            let target_port =
                port.unwrap_or_else(|| load_configured_port(cli.data_dir.as_deref(), cli.port));
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?;
            let client = Arc::new(BridgeClient::new(target_port)?);
            let active = rt.block_on(client.check_server());
            if active {
                println!("{target_port}");
            } else {
                println!("0");
            }
            Ok(())
        }
        Some(Commands::Download(args)) => {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?;
            rt.block_on(headless::run_headless_download_with_data_dir(
                args,
                cli.data_dir.as_deref(),
            ))
        }
        None => {
            let result = gui::run_gui(gui::GuiLaunchOptions {
                minimized: cli.minimized,
                background: cli.background,
                initial_add_url: cli.add,
                port_override: cli.port,
                data_dir: cli.data_dir,
            });
            if let Err(err) = &result {
                tracing::error!("GUI exited with error: {err:#}");
            }
            result
        }
    }
}
