use std::path::PathBuf;

use clap::{Parser, Subcommand, ValueEnum};

#[derive(Debug, Clone, Parser)]
#[command(
    name = "abdm-rs",
    version,
    about = "ABDownloadManager (Rust / Windows port)",
    long_about = "Windows desktop download manager with multi-connection segmented downloads, HLS support, queues, categories, and Chrome/Edge browser extension bridge compatibility."
)]
pub struct Cli {
    /// Launch minimized to the system tray
    #[arg(long)]
    pub minimized: bool,

    /// Launch silently in the background (minimized to the system tray)
    #[arg(long)]
    pub background: bool,

    /// Pre-fill the Add Download dialog with this URL on launch
    #[arg(long, value_name = "URL")]
    pub add: Option<String>,

    /// Override the browser integration HTTP server port
    #[arg(long, value_name = "PORT")]
    pub port: Option<u16>,

    /// Enable verbose debug logging
    #[arg(long)]
    pub debug: bool,

    /// Override application data directory (default: %LOCALAPPDATA%\ABDM-rs)
    #[arg(long, value_name = "DIR")]
    pub data_dir: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(Debug, Clone, Subcommand)]
pub enum Commands {
    /// Manage or run the browser Native Messaging host
    NativeMessaging {
        #[command(subcommand)]
        command: NativeMessagingCmd,
    },
    /// Inspect browser HTTP integration server
    Integration {
        #[command(subcommand)]
        command: IntegrationCmd,
    },
    /// Run a headless download directly from the CLI
    Download(DownloadArgs),
}

#[derive(Debug, Clone, Subcommand)]
pub enum NativeMessagingCmd {
    /// Install Native Messaging host manifest & Windows HKCU registry entries
    Install {
        /// Target browser(s)
        #[arg(long, value_enum, default_value_t = BrowserTarget::All)]
        browser: BrowserTarget,

        /// Optional custom Chromium extension ID (32-char [a-p])
        #[arg(long, value_name = "ID")]
        extension_id: Option<String>,
    },
    /// Remove Native Messaging host manifest & Windows HKCU registry entries
    Uninstall {
        /// Target browser(s)
        #[arg(long, value_enum, default_value_t = BrowserTarget::All)]
        browser: BrowserTarget,
    },
    /// Run the Chrome Native Messaging stdio host (invoked by the browser)
    Run,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum BrowserTarget {
    All,
    Chrome,
    Edge,
    Brave,
    Opera,
    Vivaldi,
    Chromium,
    Firefox,
}

#[derive(Debug, Clone, Subcommand)]
pub enum IntegrationCmd {
    /// Print the active integration HTTP server port (or 0 if unreachable)
    Port {
        /// Port to probe (defaults to configured integration port)
        #[arg(long, value_name = "PORT")]
        port: Option<u16>,
    },
}

#[derive(Debug, Clone, Parser)]
pub struct DownloadArgs {
    /// HTTP/HTTPS/M3U8 URL to download
    #[arg(value_name = "URL")]
    pub url: String,

    /// Output directory (defaults to user Downloads folder)
    #[arg(short = 'o', long = "output-dir", value_name = "DIR")]
    pub output_dir: Option<PathBuf>,

    /// Output filename override
    #[arg(short = 'n', long = "name", value_name = "FILENAME")]
    pub name: Option<String>,

    /// Number of parallel connections/threads
    #[arg(short = 't', long = "threads", value_name = "N")]
    pub threads: Option<u32>,

    /// Custom HTTP headers in "Key: Value" format (repeatable)
    #[arg(short = 'H', long = "header", value_name = "HEADER")]
    pub headers: Vec<String>,

    /// Referer URL / download page
    #[arg(long, value_name = "URL")]
    pub referer: Option<String>,

    /// Speed limit in bytes per second (0 = unlimited)
    #[arg(long, value_name = "BYTES_PER_SEC")]
    pub speed_limit: Option<u64>,
}

/// Returns `true` when the arguments describe a plain GUI launch that clap
/// parses successfully with no subcommand.
///
/// Release binaries are Windows GUI-subsystem apps; they only re-attach to a
/// parent terminal when the invocation is *not* GUI-only, so launching the GUI
/// from a terminal never ties its lifetime to that console. Malformed
/// invocations (`--port abc`, missing option values, unknown flags, `--help`,
/// `--version`) return `false` so clap's diagnostics remain visible.
#[cfg_attr(not(all(windows, not(debug_assertions))), allow(dead_code))]
pub fn is_gui_only_invocation<I, T>(args: I) -> bool
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString> + Clone,
{
    match Cli::try_parse_from(args) {
        Ok(cli) => cli.command.is_none(),
        Err(_) => false,
    }
}

/// Returns `true` when the arguments invoke the browser-owned Native Messaging
/// stdio host (`abdm-rs native-messaging run`).
///
/// Its stdin/stdout are binary pipe frames from the browser and must never be
/// rebound to a console.
#[cfg_attr(not(all(windows, not(debug_assertions))), allow(dead_code))]
pub fn is_native_messaging_run<I, T>(args: I) -> bool
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString> + Clone,
{
    matches!(
        Cli::try_parse_from(args),
        Ok(Cli {
            command: Some(Commands::NativeMessaging {
                command: NativeMessagingCmd::Run
            }),
            ..
        })
    )
}

/// Parse `"Key: Value"` or `"Key=Value"` header CLI arguments.
pub fn parse_header_arg(raw: &str) -> Option<(String, String)> {
    let idx = raw.find(':').or_else(|| raw.find('='))?;
    let key = raw[..idx].trim();
    let val = raw[idx + 1..].trim();
    if key.is_empty() {
        return None;
    }
    Some((key.to_string(), val.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_default_gui_flags() {
        let cli = Cli::try_parse_from([
            "abdm-rs",
            "--minimized",
            "--background",
            "--add",
            "https://example.com/file.zip",
            "--port",
            "15152",
            "--debug",
        ])
        .unwrap();
        assert!(cli.minimized);
        assert!(cli.background);
        assert_eq!(cli.add.as_deref(), Some("https://example.com/file.zip"));
        assert_eq!(cli.port, Some(15152));
        assert!(cli.debug);
        assert!(cli.command.is_none());
    }

    #[test]
    fn cli_native_messaging_install_uninstall_run() {
        let install = Cli::try_parse_from([
            "abdm-rs",
            "native-messaging",
            "install",
            "--browser",
            "edge",
            "--extension-id",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        ])
        .unwrap();
        match install.command {
            Some(Commands::NativeMessaging {
                command:
                    NativeMessagingCmd::Install {
                        browser,
                        extension_id,
                    },
            }) => {
                assert_eq!(browser, BrowserTarget::Edge);
                assert_eq!(
                    extension_id.as_deref(),
                    Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
                );
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let uninstall = Cli::try_parse_from([
            "abdm-rs",
            "native-messaging",
            "uninstall",
            "--browser",
            "firefox",
        ])
        .unwrap();
        match uninstall.command {
            Some(Commands::NativeMessaging {
                command: NativeMessagingCmd::Uninstall { browser },
            }) => assert_eq!(browser, BrowserTarget::Firefox),
            other => panic!("unexpected command: {other:?}"),
        }

        let run = Cli::try_parse_from(["abdm-rs", "native-messaging", "run"]).unwrap();
        assert!(matches!(
            run.command,
            Some(Commands::NativeMessaging {
                command: NativeMessagingCmd::Run
            })
        ));
    }

    #[test]
    fn cli_integration_port() {
        let cli = Cli::try_parse_from(["abdm-rs", "integration", "port"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Commands::Integration {
                command: IntegrationCmd::Port { port: None }
            })
        ));

        let cli_port =
            Cli::try_parse_from(["abdm-rs", "integration", "port", "--port", "19999"]).unwrap();
        assert!(matches!(
            cli_port.command,
            Some(Commands::Integration {
                command: IntegrationCmd::Port { port: Some(19999) }
            })
        ));
    }

    #[test]
    fn cli_headless_download() {
        let cli = Cli::try_parse_from([
            "abdm-rs",
            "download",
            "https://example.com/archive.tar.gz",
            "-o",
            "C:\\Temp",
            "-n",
            "out.tar.gz",
            "--threads",
            "8",
            "-H",
            "User-Agent: TestBot/1.0",
            "--referer",
            "https://example.com/",
        ])
        .unwrap();
        match cli.command {
            Some(Commands::Download(args)) => {
                assert_eq!(args.url, "https://example.com/archive.tar.gz");
                assert_eq!(args.output_dir, Some(PathBuf::from("C:\\Temp")));
                assert_eq!(args.name.as_deref(), Some("out.tar.gz"));
                assert_eq!(args.threads, Some(8));
                assert_eq!(args.headers, vec!["User-Agent: TestBot/1.0"]);
                assert_eq!(args.referer.as_deref(), Some("https://example.com/"));
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn gui_only_invocation_detection() {
        let gui = [
            "abdm-rs",
            "--minimized",
            "--port",
            "15152",
            "--data-dir",
            r"C:\Temp",
        ];
        assert!(is_gui_only_invocation(gui));
        assert!(is_gui_only_invocation(["abdm-rs"]));
        assert!(is_gui_only_invocation([
            "abdm-rs",
            "--background",
            "--debug"
        ]));
        assert!(is_gui_only_invocation([
            "abdm-rs",
            "--add=https://example.com/a.zip"
        ]));

        assert!(!is_gui_only_invocation(["abdm-rs", "integration", "port"]));
        assert!(!is_gui_only_invocation([
            "abdm-rs",
            "download",
            "https://example.com/a"
        ]));
        assert!(!is_gui_only_invocation(["abdm-rs", "--help"]));
        assert!(!is_gui_only_invocation(["abdm-rs", "--version"]));
        assert!(!is_gui_only_invocation(["abdm-rs", "--port"]));
        assert!(!is_gui_only_invocation(["abdm-rs", "--port", "abc"]));
        assert!(!is_gui_only_invocation(["abdm-rs", "--port=abc"]));
        assert!(!is_gui_only_invocation(["abdm-rs", "--port=70000"]));
        assert!(!is_gui_only_invocation(["abdm-rs", "--add"]));
        assert!(!is_gui_only_invocation([
            "abdm-rs",
            "--add",
            "--background"
        ]));
        assert!(!is_gui_only_invocation(["abdm-rs", "--unknown"]));
        assert!(!is_gui_only_invocation([
            "abdm-rs",
            "--minimized",
            "download",
            "x"
        ]));
    }

    #[test]
    fn native_messaging_run_detection() {
        assert!(is_native_messaging_run([
            "abdm-rs",
            "native-messaging",
            "run"
        ]));
        assert!(!is_native_messaging_run([
            "abdm-rs",
            "native-messaging",
            "install"
        ]));
        assert!(!is_native_messaging_run(["abdm-rs", "native-messaging"]));
        assert!(!is_native_messaging_run(["abdm-rs"]));
        assert!(!is_native_messaging_run(["abdm-rs", "--unknown"]));
    }

    #[test]
    fn parse_headers() {
        assert_eq!(
            parse_header_arg("Authorization: Bearer abc"),
            Some(("Authorization".into(), "Bearer abc".into()))
        );
        assert_eq!(
            parse_header_arg("Cookie=a=1; b=2"),
            Some(("Cookie".into(), "a=1; b=2".into()))
        );
        assert_eq!(parse_header_arg(": missing"), None);
        assert_eq!(parse_header_arg("no-separator"), None);
    }
}
