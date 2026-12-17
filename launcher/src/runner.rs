//! Launch applications detached from the shell process.

use std::{
    path::PathBuf,
    process::{Command, Stdio},
};

use anyhow::{Context, Result};
use tracing::info;

use crate::desktop::{expand_exec, AppEntry};

#[derive(Clone, Debug)]
pub struct LaunchOptions {
    /// Command prefix used for `Terminal=true` entries or forced terminal launches.
    pub terminal_command: String,
    /// When true, launch through Hyprland (`hl.dsp.exec_cmd`) so it opens on the current workspace.
    pub via_hyprland: bool,
    pub force_terminal: bool,
    /// Run on the discrete GPU (NVIDIA PRIME render offload).
    pub dgpu: bool,
}

impl Default for LaunchOptions {
    fn default() -> Self {
        Self {
            terminal_command: "kitty -e".into(),
            via_hyprland: false,
            force_terminal: false,
            dgpu: false,
        }
    }
}

/// Environment that makes an app render on the NVIDIA GPU (what `prime-run` sets).
pub const PRIME_OFFLOAD_ENV: &str =
    "__NV_PRIME_RENDER_OFFLOAD=1 __VK_LAYER_NV_optimus=NVIDIA_only __GLX_VENDOR_LIBRARY_NAME=nvidia";

/// True when `app` is in the per-app discrete GPU list (desktop id, its last dotted part, or the
/// executable name, case-insensitive).
pub fn wants_dgpu(app: &AppEntry, list: &[String]) -> bool {
    let id = app.id.to_ascii_lowercase();
    let short = id.rsplit('.').next().unwrap_or(&id).to_string();
    let exe = app
        .exec
        .split_whitespace()
        .find(|w| !w.contains('='))
        .map(|w| w.rsplit('/').next().unwrap_or(w).to_ascii_lowercase())
        .unwrap_or_default();
    list.iter().any(|e| {
        let e = e.trim().trim_end_matches(".desktop").to_ascii_lowercase();
        !e.is_empty() && (e == id || e == short || e == exe)
    })
}

/// Build the shell command line for an entry.
pub fn command_line(app: &AppEntry, opts: &LaunchOptions) -> String {
    let exec = expand_exec(app);
    let exec = if opts.dgpu {
        format!("env {PRIME_OFFLOAD_ENV} {exec}")
    } else {
        exec
    };
    let mut cmd = if app.terminal || opts.force_terminal {
        format!("{} {}", opts.terminal_command, exec)
    } else {
        exec
    };
    if let Some(path) = &app.path {
        cmd = format!("cd {} && {}", crate::desktop::shell_quote(path), cmd);
    }
    cmd
}

/// Launch an entry. Never blocks and never leaves a zombie: the child is double-forked via
/// `setsid` so it is reparented to init.
pub fn launch(app: &AppEntry, opts: &LaunchOptions) -> Result<()> {
    let cmd = command_line(app, opts);
    info!(app = %app.id, %cmd, "launching");
    spawn_detached(&cmd, opts.via_hyprland)
}

/// Spawn an arbitrary shell command detached from the shell.
pub fn spawn_detached(cmd: &str, via_hyprland: bool) -> Result<()> {
    if via_hyprland {
        if let Some(socket) = hypr::HyprSocket::from_env() {
            match socket.exec(cmd) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    tracing::warn!("launching through Hyprland failed, spawning directly: {e:#}")
                }
            }
        }
    }
    // In its own transient scope when systemd is around: otherwise the app lives in the shell's
    // service cgroup and a shell restart (or crash + Restart=on-failure) would kill it.
    let mut launcher = Command::new("setsid");
    launcher.arg("-f");
    if in_systemd_user_session() {
        launcher.args([
            "systemd-run",
            "--user",
            "--scope",
            "--quiet",
            "--collect",
            "--",
        ]);
    }
    let mut child = launcher
        .arg("sh")
        .arg("-c")
        .arg(cmd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("spawning `{cmd}`"))?;
    // `setsid -f` forks and exits immediately; reap it so it never becomes a zombie.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

fn in_systemd_user_session() -> bool {
    let bus = std::env::var_os("XDG_RUNTIME_DIR")
        .map(|d| PathBuf::from(d).join("systemd/private"))
        .is_some_and(|p| p.exists());
    bus && std::path::Path::new("/usr/bin/systemd-run").exists()
}

/// Path of the launch history file.
pub fn history_path() -> PathBuf {
    let state = std::env::var("XDG_STATE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into()))
                .join(".local/state")
        });
    state.join("edex-de").join("launcher-history.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_entries_get_wrapped() {
        let app = AppEntry {
            id: "htop".into(),
            name: "htop".into(),
            generic_name: None,
            exec: "htop %F".into(),
            icon: None,
            categories: vec![],
            keywords: vec![],
            comment: None,
            terminal: true,
            path: Some("/tmp".into()),
            startup_wm_class: None,
            file: PathBuf::from("/usr/share/applications/htop.desktop"),
        };
        assert_eq!(
            command_line(&app, &LaunchOptions::default()),
            "cd '/tmp' && kitty -e htop"
        );
    }

    #[test]
    fn dgpu_list_and_offload_env() {
        let mut app = AppEntry {
            id: "steam".into(),
            name: "Steam".into(),
            generic_name: None,
            exec: "/usr/bin/steam %U".into(),
            icon: None,
            categories: vec![],
            keywords: vec![],
            comment: None,
            terminal: false,
            path: None,
            startup_wm_class: None,
            file: PathBuf::from("/usr/share/applications/steam.desktop"),
        };
        assert!(wants_dgpu(&app, &["Steam.desktop".into()]));
        assert!(!wants_dgpu(&app, &["brave".into()]));
        app.id = "com.valvesoftware.Steam".into();
        app.exec = "flatpak run com.valvesoftware.Steam".into();
        assert!(wants_dgpu(&app, &["steam".into()]));
        let opts = LaunchOptions {
            dgpu: true,
            ..Default::default()
        };
        assert!(command_line(&app, &opts).starts_with("env __NV_PRIME_RENDER_OFFLOAD=1 "));
    }

    #[test]
    fn detached_spawn_returns_immediately() {
        let start = std::time::Instant::now();
        spawn_detached("sleep 2", false).unwrap();
        assert!(start.elapsed().as_millis() < 1000);
    }
}
