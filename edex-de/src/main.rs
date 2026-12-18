//! eDEX-DE: the shell process. `edex-de run` draws the panels on Hyprland's layer shell;
//! `edex-de ipc …` talks to a running shell.

mod aetheris;
mod aetheris_ui;
mod app;
mod desktop;
mod events;
mod forms;
mod icons;
mod input;
mod ipc_handler;
mod overlays;
mod panels;
mod preview;
mod status;
mod textedit;
mod toolkits;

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
        /// Overlay drawn on top: none|left|right|launcher|terminal|cheatsheet|settings.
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
}

fn main() {
    let cli = Cli::parse();
    let code = match cli.cmd {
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

fn init_logging() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .init();
}

fn ipc_cli(args: &[String]) -> i32 {
    let request = match ipc::proto::parse_args(args) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("edex-de ipc: {e}");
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
