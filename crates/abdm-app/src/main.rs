mod backend;
mod cli;
mod gui;
mod headless;
mod i18n;
mod native_host;
mod theme;
mod updater;
mod view_model;

use std::sync::Arc;

use abdm_bridge::client::BridgeClient;
use abdm_core::{AppSettingsStorage, FileAppSettingsStorage, StoragePaths, TransactionalFileSaver};
use anyhow::Result;
use clap::Parser;
use tracing_subscriber::EnvFilter;

use crate::cli::{Cli, Commands, IntegrationCmd, NativeMessagingCmd};

fn init_logging(debug: bool, to_stderr_only: bool) {
    let level = if debug { "debug" } else { "info" };
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new(format!("abdm_app={level},abdm_engine={level},abdm_bridge={level},abdm_win={level},warn")));
    if to_stderr_only {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_writer(std::io::stderr)
            .try_init();
    } else {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(filter)
            .try_init();
    }
}

fn load_configured_port(data_dir: Option<&std::path::Path>, override_port: Option<u16>) -> u16 {
    if let Some(p) = override_port {
        return p;
    }
    let paths = match data_dir {
        Some(d) => StoragePaths::new(d),
        None => StoragePaths::default_paths(),
    };
    let storage = FileAppSettingsStorage::new(paths.app_settings_file(), TransactionalFileSaver::new());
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
    let cli = Cli::parse();

    let is_native_run = matches!(
        cli.command,
        Some(Commands::NativeMessaging {
            command: NativeMessagingCmd::Run
        })
    );
    // Keep stdout completely clean for Native Messaging binary stdio framing.
    init_logging(cli.debug, is_native_run);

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
            let target_port = port.unwrap_or_else(|| load_configured_port(cli.data_dir.as_deref(), cli.port));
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
            rt.block_on(headless::run_headless_download(args))
        }
        None => gui::run_gui(gui::GuiLaunchOptions {
            minimized: cli.minimized,
            background: cli.background,
            initial_add_url: cli.add,
            port_override: cli.port,
            data_dir: cli.data_dir,
        }),
    }
}
