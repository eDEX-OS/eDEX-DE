//! eDEX-DE: the shell process. `edex-de run` draws the panels on Hyprland's layer shell;
//! `edex-de ipc …` talks to a running shell.

mod aetheris;
mod aetheris_control;
mod aetheris_ui;
mod aetheris_view;
mod app;
mod brave;
mod bt_agent;
mod desktop;
mod dnd;
mod events;
mod forms;
mod hotkeys;
mod icons;
mod input;
mod ipc_handler;
mod link;
mod link_logic;
mod notes;
mod notif_image;
mod overlays;
mod panels;
mod popover;
mod preview;
mod status;
mod textedit;
mod toolkits;
mod updater;
mod wispr;

use std::{path::PathBuf, time::Duration};

use anyhow::Result;
use clap::{Parser, Subcommand};
use tracing_subscriber::EnvFilter;

#[derive(Parser, Debug)]
#[command(
    name = "edex-de",
    version,
    about = "eDEX-DE desktop shell for Hyprland"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Option<Cmd>,
    /// Configuration file (default: $XDG_CONFIG_HOME/edex-de/config.toml).
    #[arg(long, global = true)]
    config: Option<PathBuf>,
    /// Do not connect to the Hyprland sockets (for running under another compositor).
    #[arg(long, global = true)]
    no_hypr: bool,
    /// Run for N seconds, print a JSON report and exit (CI).
    #[arg(long, global = true, value_name = "SECS")]
    smoke_test: Option<u64>,
}

#[derive(Subcommand, Debug)]
enum Cmd {
    /// Run the shell (default).
    Run,
    /// Send a command to the running shell: `toggle launcher`, `audio volume +5`, `state`, …
    #[command(after_help = ipc::proto::USAGE)]
    Ipc {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Write the generated Hyprland files (hypr/generated.lua, hypr/hypridle.conf, session.env)
    /// from the config without starting the shell. edex-session runs this before Hyprland.
    ExportHypr {
        /// Target directory (default: $XDG_CONFIG_HOME/edex-de).
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Render a look preset with demo data to a PNG, offscreen (no Wayland needed).
    RenderPreview {
        /// Preset id (classic, hybrid, modern, minimal or a user preset).
        #[arg(long)]
        preset: String,
        /// Overlay drawn on top: none|left|right|launcher|terminal|cheatsheet|settings|link.
        #[arg(long, default_value = "none", value_parser = preview::parse_overlay)]
        overlay: ::std::option::Option<ui::state::OverlayKind>,
        /// Output size in physical pixels.
        #[arg(long, default_value = "1920x1200", value_parser = preview::parse_size)]
        size: (u32, u32),
        /// Output scale (logical size = size / scale).
        #[arg(long, default_value_t = 1.0)]
        scale: f32,
        /// PNG file to write.
        #[arg(long)]
        out: PathBuf,
        /// Classic left panel tabs, e.g. `filesystem,aetheris` (last or `*`-marked is active).
        #[arg(long)]
        left_panels: Option<String>,
        /// Classic right panel tabs, e.g. `system,agents`.
        #[arg(long)]
        right_panels: Option<String>,
        /// System panel sections in order, e.g. `cpu,memory,processes`.
        #[arg(long)]
        system_widgets: Option<String>,
        /// Draw a side panel's "+" menu open: left|right.
        #[arg(long)]
        panel_menu: Option<String>,
    },
    /// Native messaging host for the "eDEX for Brave" extension (Brave starts it; it speaks
    /// the length-prefixed JSON protocol on stdin/stdout and serves the live eDEX theme).
    BraveHost {
        /// Ignored: the caller's origin, as Chromium passes it.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, hide = true)]
        args: Vec<String>,
    },
    /// Make Brave follow the eDEX theme for this user: pack and install the eDEX Theme and
    /// "eDEX for Brave" new tab extensions and the native host (idempotent; restart Brave).
    BraveSetup {
        /// Brave user data directory (repeatable); default: every ~/.config/BraveSoftware/Brave-*.
        #[arg(long = "user-data-dir")]
        dirs: Vec<PathBuf>,
        /// The unpacked new tab extension (default: /usr/share/edex-de/brave/extension).
        #[arg(long)]
        extension_dir: Option<PathBuf>,
        /// Remove the extensions and the host again.
        #[arg(long)]
        remove: bool,
    },
    /// Root side of the optional Brave theme-colour policy (run by edex-brave-policy.service):
    /// copy a validated #rrggbb from the accent file into Brave's managed policy.
    BravePolicy {
        #[arg(long, default_value = brave::policy::ACCENT_FILE)]
        accent_file: PathBuf,
        #[arg(long, default_value = brave::policy::POLICY_DIR)]
        policy_dir: PathBuf,
    },
}

fn main() {
    // Brave starts native hosts as `<path> chrome-extension://<id>/`.
    if std::env::args()
        .nth(1)
        .is_some_and(|a| a.starts_with("chrome-extension://"))
    {
        std::process::exit(brave::host_main());
    }
    let cli = Cli::parse();
    let code = match cli.cmd {
        Some(Cmd::BraveHost { .. }) => brave::host_main(),
        Some(Cmd::BraveSetup {
            dirs,
            extension_dir,
            remove,
        }) => {
            let info = brave::current_info();
            let opts = brave::SetupOptions {
                dirs,
                extension_dir: extension_dir.unwrap_or_else(brave::extension_source),
                remove,
            };
            match brave::setup(&opts, &info) {
                Ok(report) => {
                    for line in report {
                        println!("{line}");
                    }
                    0
                }
                Err(e) => {
                    eprintln!("edex-de brave-setup: {e:#}");
                    1
                }
            }
        }
        Some(Cmd::BravePolicy {
            accent_file,
            policy_dir,
        }) => match brave::policy::apply(&accent_file, &policy_dir) {
            Ok(msg) => {
                println!("{msg}");
                0
            }
            Err(e) => {
                eprintln!("edex-de brave-policy: {e:#}");
                1
            }
        },
        Some(Cmd::Ipc { args }) => ipc_cli(&args),
        Some(Cmd::ExportHypr { dir }) => {
            let mut config = settings::load(&cli.config.unwrap_or_else(settings::config_path));
            config.sanitize();
            let dir = dir.unwrap_or_else(settings::paths::config_dir);
            let lock = format!(
                "hyprlock --config {}",
                settings::paths::hyprlock_config().display()
            );
            let preset = settings::preset::PresetStore::default()
                .resolve_or_default(&config.appearance.preset);
            config.apply_preset(&preset);
            let look = settings::hypr_export::LookExport::from_preset(
                &preset,
                "rgba(00d4ffee)",
                "rgba(00d4ff33)",
            );
            match settings::hypr_export::export(&config, &look, &dir, &lock) {
                Ok(changed) => {
                    println!("{changed:?}");
                    0
                }
                Err(e) => {
                    eprintln!("edex-de export-hypr: {e:#}");
                    1
                }
            }
        }
        Some(Cmd::RenderPreview {
            preset,
            overlay,
            size,
            scale,
            out,
            left_panels,
            right_panels,
            system_widgets,
            panel_menu,
        }) => {
            init_logging();
            let opts = preview::PreviewOptions {
                preset,
                overlay,
                width: size.0,
                height: size.1,
                scale,
                out,
                left_panels,
                right_panels,
                system_widgets,
                panel_menu,
            };
            match preview::run(&opts) {
                Ok(()) => {
                    println!("{}", opts.out.display());
                    0
                }
                Err(e) => {
                    eprintln!("edex-de render-preview: {e:#}");
                    1
                }
            }
        }
        _ => {
            init_logging();
            install_term_handler();
            match app::run(app::RunOptions {
                config_path: cli.config.unwrap_or_else(settings::config_path),
                no_hypr: cli.no_hypr,
                smoke: cli.smoke_test.map(Duration::from_secs),
            }) {
                Ok(code) => code,
                Err(e) => {
                    tracing::error!("fatal: {e:#}");
                    eprintln!("edex-de: {e:#}");
                    1
                }
            }
        }
    };
    std::process::exit(code);
}

static TERM_REQUESTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

extern "C" fn on_term_signal(_: libc::c_int) {
    // A second signal while the shell is still saving ends it at once.
    if TERM_REQUESTED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        unsafe { libc::_exit(1) };
    }
}

/// SIGTERM (`systemctl --user stop edex-de` at logout) and SIGINT end the main loop cleanly,
/// so notes and launcher history are saved instead of the process dying mid-way. A handler
/// (not a blocked mask + signalfd) because handlers reset on exec: launched apps and the
/// terminal's shell must keep the default signal behaviour.
fn install_term_handler() {
    for sig in [libc::SIGTERM, libc::SIGINT] {
        // SAFETY: plain sigaction with an async-signal-safe handler (atomic swap, _exit).
        unsafe {
            let mut sa: libc::sigaction = std::mem::zeroed();
            sa.sa_sigaction = on_term_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
            sa.sa_flags = libc::SA_RESTART;
            libc::sigemptyset(&mut sa.sa_mask);
            libc::sigaction(sig, &sa, std::ptr::null_mut());
        }
    }
}

/// Whether SIGTERM/SIGINT asked the shell to exit.
pub fn term_requested() -> bool {
    TERM_REQUESTED.load(std::sync::atomic::Ordering::SeqCst)
}

fn init_logging() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .init();
}

fn ipc_cli(args: &[String]) -> i32 {
    if matches!(
        args.first().map(String::as_str),
        Some("help" | "-h" | "--help")
    ) {
        println!("{}", ipc::proto::USAGE);
        return 0;
    }
    let request = match ipc::proto::parse_args(args) {
        Ok(r) => r,
        Err(e) => {
            if args.is_empty() {
                eprintln!("edex-de ipc: {e}\n\n{}", ipc::proto::USAGE);
            } else {
                eprintln!("edex-de ipc: {e} (see `edex-de ipc help`)");
            }
            return 2;
        }
    };
    match ipc::send(&ipc::socket_path(), &request) {
        Ok(resp) => {
            println!("{}", serde_json::to_string(&resp).unwrap_or_default());
            if resp.ok {
                0
            } else {
                1
            }
        }
        Err(e) => {
            // Outside an eDEX session (e.g. a folder opened from another desktop) `files` still
            // opens ranger, in kitty.
            if let ipc::proto::Request::Files { path } = &request {
                let mut cmd = std::process::Command::new("kitty");
                cmd.args(["--class", "ranger", "-e", "ranger"]);
                cmd.args(path.iter());
                if cmd.spawn().is_ok() {
                    return 0;
                }
            }
            eprintln!("edex-de ipc: {e:#}");
            3
        }
    }
}

pub fn app_terminal_config(app: &app::App) -> terminal::TerminalConfig {
    app::terminal_config(&app.config)
}

#[allow(dead_code)]
fn _assert_result(_: Result<()>) {}

#[cfg(test)]
mod term_tests {
    #[test]
    fn sigterm_requests_a_clean_exit() {
        super::install_term_handler();
        assert!(!super::term_requested());
        // SAFETY: raising a signal whose handler was just installed.
        unsafe { libc::raise(libc::SIGTERM) };
        assert!(super::term_requested());
    }

    /// Every variable the session imports into the systemd user manager is unset at logout.
    #[test]
    fn session_unsets_every_imported_variable() {
        let autostart = include_str!("../../share/hypr/edex/autostart.lua");
        let session = include_str!("../../packaging/session/edex-session");
        let imported: Vec<&str> = autostart
            .lines()
            .take_while(|l| !l.contains("hl.on("))
            .filter(|l| l.contains("vars =") || l.trim_start().starts_with(".. \""))
            .flat_map(|l| l.split('"').nth(1).unwrap_or("").split_whitespace())
            .collect();
        assert!(imported.contains(&"WAYLAND_DISPLAY") && imported.contains(&"TERMINAL"));
        let unset: Vec<&str> = session
            .lines()
            .find_map(|l| l.strip_prefix("SESSION_VARS=\""))
            .expect("SESSION_VARS")
            .trim_end_matches('"')
            .split_whitespace()
            .collect();
        for v in imported {
            assert!(
                unset.contains(&v),
                "{v} is imported but not unset at logout"
            );
        }
    }
}
