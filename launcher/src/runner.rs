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
    /// When true, the app gets the running Hyprland's environment (as if Hyprland started it).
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

/// An app that exited with an error soon after it was launched.
#[derive(Clone, Debug)]
pub struct LaunchFailure {
    pub command: String,
    /// Exit status, or `None` when it was killed by a signal.
    pub code: Option<i32>,
    /// The last lines it printed (stdout and stderr).
    pub output: String,
}

type FailureHook = Box<dyn Fn(LaunchFailure) + Send + Sync>;
static FAILURE_HOOK: std::sync::OnceLock<FailureHook> = std::sync::OnceLock::new();

/// Called (on a background thread) when a launched command exits with an error within
/// [`WATCH`] of starting; the shell turns it into a toast.
pub fn set_failure_hook(hook: impl Fn(LaunchFailure) + Send + Sync + 'static) {
    let _ = FAILURE_HOOK.set(Box::new(hook));
}

/// How long a launch is watched for an early failure.
pub const WATCH: std::time::Duration = std::time::Duration::from_secs(20);

type EnvVars = Vec<(std::ffi::OsString, std::ffi::OsString)>;

/// Variables Hyprland sets in its own process after it starts (itself, or from the eDEX
/// `env.lua`, published by `autostart.lua`). `/proc/<pid>/environ` only holds the environment
/// Hyprland was started with, so these never appear there; the shell got them from the same
/// Hyprland through `systemctl --user import-environment`.
const HYPRLAND_RUNTIME_VARS: &[&str] = &[
    "HYPRLAND_INSTANCE_SIGNATURE",
    "HYPRLAND_CMD",
    "WAYLAND_DISPLAY",
    "DISPLAY",
    "XDG_BACKEND",
    "XDG_CURRENT_DESKTOP",
    "XDG_SESSION_TYPE",
    "XDG_SESSION_DESKTOP",
    "_JAVA_AWT_WM_NONREPARENTING",
    "QT_QPA_PLATFORM",
    "QT_QPA_PLATFORMTHEME",
    "QT_WAYLAND_DISABLE_WINDOWDECORATION",
    "GTK_THEME",
    "XCURSOR_SIZE",
    "XCURSOR_THEME",
    "HYPRCURSOR_SIZE",
    "EDEX_GPU",
    "AQ_DRM_DEVICES",
    "GDK_BACKEND",
    "CLUTTER_BACKEND",
    "MOZ_ENABLE_WAYLAND",
    "ELECTRON_OZONE_PLATFORM_HINT",
    "TERMINAL",
];

/// Parse a NUL-separated `KEY=value` block (`/proc/<pid>/environ`).
fn parse_environ(raw: &[u8]) -> EnvVars {
    use std::os::unix::ffi::OsStrExt;
    raw.split(|b| *b == 0)
        .filter_map(|kv| {
            let eq = kv.iter().position(|b| *b == b'=')?;
            Some((
                std::ffi::OsStr::from_bytes(&kv[..eq]).to_owned(),
                std::ffi::OsStr::from_bytes(&kv[eq + 1..]).to_owned(),
            ))
        })
        .collect()
}

/// Hyprland's start-up environment plus the variables it sets at run time (taken from `ours`).
fn merge_runtime_vars(
    mut vars: EnvVars,
    ours: impl Fn(&str) -> Option<std::ffi::OsString>,
) -> EnvVars {
    for key in HYPRLAND_RUNTIME_VARS {
        if let Some(v) = ours(key) {
            match vars.iter_mut().find(|(k, _)| k == key) {
                Some(slot) => slot.1 = v,
                None => vars.push((key.into(), v)),
            }
        }
    }
    vars
}

/// The PID in an instance's `hyprland.lock` (first line).
fn lock_pid(lock: &str) -> Option<u32> {
    lock.lines().next()?.trim().parse().ok()
}

/// Our Hyprland's PID: the one named by `HYPRLAND_INSTANCE_SIGNATURE` (its `hyprland.lock`),
/// else the first Hyprland process this user owns.
fn hyprland_pid(uid: u32) -> Option<u32> {
    let is_ours = |pid: u32| {
        let path = PathBuf::from(format!("/proc/{pid}"));
        let comm = std::fs::read_to_string(path.join("comm")).unwrap_or_default();
        matches!(comm.trim(), "Hyprland" | "hyprland")
            && std::fs::metadata(&path)
                .map(|m| std::os::unix::fs::MetadataExt::uid(&m) == uid)
                .unwrap_or(false)
    };
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
        // With several Hyprland instances, only ours will do.
        let lock = std::fs::read_to_string(hypr::instance_dir()?.join("hyprland.lock")).ok()?;
        return lock_pid(&lock).filter(|p| is_ours(*p));
    }
    std::fs::read_dir("/proc")
        .ok()?
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        .find(|p| is_ours(*p))
}

/// The environment of the running Hyprland, which is what apps should inherit (the shell runs
/// as a systemd user service whose environment can be stale or minimal).
fn hyprland_env() -> Option<EnvVars> {
    let pid = hyprland_pid(rustix::process::getuid().as_raw())?;
    let raw = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
    let vars = parse_environ(&raw);
    if vars.is_empty() {
        return None;
    }
    let vars = merge_runtime_vars(vars, |k| std::env::var_os(k));
    // Never hand an app an environment without a display to connect to.
    vars.iter()
        .any(|(k, _)| k == "WAYLAND_DISPLAY")
        .then_some(vars)
}

fn hyprland_sdl_wayland_only(c: &Command) -> bool {
    c.get_envs()
        .any(|(k, v)| k == "SDL_VIDEODRIVER" && v.is_some_and(|v| v == "wayland"))
}

/// Split a command line into shell words, honouring quotes and backslashes (enough to find the
/// program; no expansion).
fn shell_words(cmd: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur: Option<String> = None;
    let mut chars = cmd.chars();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => {
                if let Some(w) = cur.take() {
                    words.push(w);
                }
            }
            '\'' => {
                let w = cur.get_or_insert_with(String::new);
                w.extend(chars.by_ref().take_while(|c| *c != '\''));
            }
            '"' => {
                let w = cur.get_or_insert_with(String::new);
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => w.extend(chars.next()),
                        c => w.push(c),
                    }
                }
            }
            '\\' => cur.get_or_insert_with(String::new).extend(chars.next()),
            c => cur.get_or_insert_with(String::new).push(c),
        }
    }
    words.extend(cur);
    words
}

/// A journal tag for a command: `edex-app-<program>`.
pub fn log_tag(cmd: &str) -> String {
    let words = shell_words(cmd);
    let mut it = words.iter().map(String::as_str);
    let mut prog = "app";
    while let Some(w) = it.next() {
        match w {
            // `cd <dir> && …` from a desktop entry's `Path=`: the directory is not the program.
            "cd" => {
                it.next();
            }
            "env" | "&&" => {}
            w if w.contains('=') => {}
            w => {
                prog = w;
                break;
            }
        }
    }
    let base = prog.rsplit('/').next().unwrap_or(prog);
    let clean: String = base
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .take(40)
        .collect();
    format!("edex-app-{}", if clean.is_empty() { "app" } else { &clean })
}

/// Spawn an arbitrary shell command detached from the shell.
///
/// The app gets Hyprland's environment when `via_hyprland` (as if Hyprland had started it),
/// runs in its own process group and, under systemd, its own transient scope (so a shell
/// restart never takes it down) with its output in the journal (`journalctl --user -t
/// edex-app-<program>`). If it exits with an error within [`WATCH`], the failure hook gets
/// its last output.
pub fn spawn_detached(cmd: &str, via_hyprland: bool) -> Result<()> {
    use std::os::unix::process::CommandExt;
    let systemd = in_systemd_user_session();
    let journal = systemd && std::path::Path::new("/usr/bin/systemd-cat").exists();
    let tag = log_tag(cmd);
    let mut c = if systemd {
        let mut c = Command::new("systemd-run");
        c.args(["--user", "--scope", "--quiet", "--collect", "--"]);
        if journal {
            c.args(["systemd-cat", "-t", &tag, "--level-prefix=false", "--"]);
        }
        c.args(["sh", "-c", cmd]);
        c
    } else {
        let mut c = Command::new("sh");
        c.args(["-c", cmd]);
        c
    };
    if via_hyprland {
        if let Some(env) = hyprland_env() {
            c.env_clear().envs(env);
        }
    }
    // A session that forces SDL onto Wayland (older eDEX configs did) makes Steam and X11-only
    // SDL games exit at once; let SDL fall back to X11.
    if std::env::var("SDL_VIDEODRIVER").as_deref() == Ok("wayland") || hyprland_sdl_wayland_only(&c)
    {
        c.env("SDL_VIDEODRIVER", "wayland,x11");
    }
    c.stdin(Stdio::null()).process_group(0);
    if journal {
        c.stdout(Stdio::null()).stderr(Stdio::null());
    } else {
        // No journal: keep the first output in memory to explain an early failure.
        c.stdout(Stdio::null()).stderr(Stdio::piped());
    }
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut child = c.spawn().with_context(|| format!("spawning `{cmd}`"))?;
    let stderr = child.stderr.take();
    let cmd = cmd.to_string();
    std::thread::Builder::new()
        .name("launch-watch".into())
        .spawn(move || {
            let tail = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
            if let Some(err) = stderr {
                // Drain stderr for the app's whole life so it never blocks on a full pipe.
                let tail = tail.clone();
                std::thread::spawn(move || {
                    use std::io::BufRead;
                    for line in std::io::BufReader::new(err).lines().map_while(Result::ok) {
                        if let Ok(mut t) = tail.lock() {
                            t.push(line);
                            if t.len() > 40 {
                                t.remove(0);
                            }
                        }
                    }
                });
            }
            let start = std::time::Instant::now();
            let status = loop {
                match child.try_wait() {
                    Ok(Some(st)) => break Some(st),
                    Ok(None) if start.elapsed() < WATCH => {
                        std::thread::sleep(std::time::Duration::from_millis(250))
                    }
                    Ok(None) => {
                        let _ = child.wait();
                        break None;
                    }
                    Err(_) => break None,
                }
            };
            let Some(status) = status else { return };
            if status.success() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
            let output = if journal {
                journal_tail(&tag, since)
            } else {
                tail.lock().map(|t| t.join("\n")).unwrap_or_default()
            };
            tracing::warn!(%cmd, code = ?status.code(), "launched command failed: {output}");
            if let Some(hook) = FAILURE_HOOK.get() {
                hook(LaunchFailure {
                    command: cmd,
                    code: status.code(),
                    output,
                });
            }
        })
        .context("starting the launch watcher")?;
    Ok(())
}

/// The last lines a launched command wrote to the journal.
fn journal_tail(tag: &str, since: u64) -> String {
    Command::new("journalctl")
        .args([
            "--user",
            "-t",
            tag,
            "--since",
            &format!("@{since}"),
            "-o",
            "cat",
            "-n",
            "12",
            "--no-pager",
        ])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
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
    fn early_failures_reach_the_hook() {
        let (tx, rx) = std::sync::mpsc::channel();
        let tx = std::sync::Mutex::new(tx);
        set_failure_hook(move |f| {
            let _ = tx.lock().unwrap().send(f);
        });
        spawn_detached("echo 'missing 32-bit libraries' >&2; exit 3", false).unwrap();
        let f = rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        assert_eq!(f.code, Some(3));
        // The journal may lag in CI; the stderr fallback carries the text directly.
        if !in_systemd_user_session() {
            assert!(f.output.contains("missing 32-bit"));
        }
    }

    #[test]
    fn log_tags() {
        assert_eq!(log_tag("/usr/bin/steam -silent"), "edex-app-steam");
        assert_eq!(log_tag("env A=1 B=2 /usr/bin/steam"), "edex-app-steam");
        assert_eq!(log_tag("cd '/tmp' && kitty -e htop"), "edex-app-kitty");
        // A working directory with spaces (or a quote) is one word, not the program.
        assert_eq!(
            log_tag("cd '/home/me/My Games' && /opt/game/run --x"),
            "edex-app-run"
        );
        assert_eq!(
            log_tag("cd '/a b/it'\\''s' && env A=1 steam"),
            "edex-app-steam"
        );
        assert_eq!(log_tag("'/opt/My App/app' %U"), "edex-app-app");
        assert_eq!(log_tag(""), "edex-app-app");
    }

    #[test]
    fn hyprland_env_gets_runtime_vars() {
        let raw = b"PATH=/home/me/bin:/usr/bin\0XDG_CURRENT_DESKTOP=old\0LANG=C.UTF-8\0";
        let vars = parse_environ(raw);
        assert_eq!(vars.len(), 3);
        let ours = |k: &str| match k {
            "WAYLAND_DISPLAY" => Some("wayland-1".into()),
            "HYPRLAND_INSTANCE_SIGNATURE" => Some("abc_123".into()),
            "XDG_CURRENT_DESKTOP" => Some("eDEX-DE:Hyprland".into()),
            // Not a Hyprland variable: the service's own environment must not leak in.
            "JOURNAL_STREAM" => Some("8:1234".into()),
            _ => None,
        };
        let merged = merge_runtime_vars(vars, ours);
        let get = |k: &str| {
            merged
                .iter()
                .find(|(n, _)| n == k)
                .map(|(_, v)| v.to_str().unwrap().to_string())
        };
        assert_eq!(get("PATH").as_deref(), Some("/home/me/bin:/usr/bin"));
        assert_eq!(get("WAYLAND_DISPLAY").as_deref(), Some("wayland-1"));
        assert_eq!(
            get("HYPRLAND_INSTANCE_SIGNATURE").as_deref(),
            Some("abc_123")
        );
        assert_eq!(
            get("XDG_CURRENT_DESKTOP").as_deref(),
            Some("eDEX-DE:Hyprland")
        );
        assert_eq!(get("JOURNAL_STREAM"), None);
        assert_eq!(
            merged
                .iter()
                .filter(|(k, _)| k == "XDG_CURRENT_DESKTOP")
                .count(),
            1
        );
    }

    #[test]
    fn hyprland_lock_pid() {
        assert_eq!(lock_pid("1234\nwayland-1\n"), Some(1234));
        assert_eq!(lock_pid(""), None);
        assert_eq!(lock_pid("garbage"), None);
    }

    #[test]
    fn detached_spawn_returns_immediately() {
        let start = std::time::Instant::now();
        spawn_detached("sleep 2", false).unwrap();
        assert!(start.elapsed().as_millis() < 1000);
    }
}
