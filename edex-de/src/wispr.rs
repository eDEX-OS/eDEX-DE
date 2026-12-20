//! Wispr Flow integration: Caps Lock (tap, double tap or hold) drives Wispr's dictation over
//! its D-Bus interface (`ai.wispr.Flow.Dictation` at /ai/wispr/Flow: Start, Stop, Toggle and the
//! `Dictating` property), and eDEX shows its own bubble while Wispr listens and the text it
//! typed when it is done (from Wispr's history database).

use std::sync::{Arc, Mutex};

use calloop::channel;
use std::time::{Duration, Instant};

use platform::Platform;

use crate::{app::App, events::AppEvent};

const DEST: &str = "ai.wispr.Flow";
const PATH: &str = "/ai/wispr/Flow";
const IFACE: &str = "ai.wispr.Flow.Dictation";
/// Two taps closer than this make a double tap.
const DOUBLE_TAP: Duration = Duration::from_millis(420);
/// Held longer than this, Caps Lock is push to talk.
const HOLD: Duration = Duration::from_millis(320);
/// How long the result stays in the bubble.
pub const RESULT_SHOWN: Duration = Duration::from_secs(5);

#[derive(Debug)]
pub enum WisprEvent {
    /// Wispr reports dictation started or stopped (`None`: Wispr isn't running).
    Dictating(Option<bool>),
    /// The text of the dictation that just finished, and whether the focused window is an
    /// XWayland one (`Some(true)`: Wispr's own paste reaches it; it can't reach Wayland windows).
    Result(String, Option<bool>),
    Error(String),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Command {
    Start,
    Stop,
    Toggle,
}

/// Key and session state kept by the app.
#[derive(Debug, Default)]
pub struct Wispr {
    down_at: Option<Instant>,
    holding: bool,
    last_tap: Option<Instant>,
    /// Commands for the D-Bus worker.
    tx: Option<std::sync::mpsc::Sender<Command>>,
    dictating: bool,
    started_at: Option<std::time::SystemTime>,
}

/// Start the D-Bus worker (polls `Dictating`, runs commands, fetches results).
pub fn start(app: &mut App) {
    if app.wispr.tx.is_some() || !app.config.wispr.enabled || !settings::config::Wispr::installed()
    {
        return;
    }
    let (tx, rx) = std::sync::mpsc::channel::<Command>();
    app.wispr.tx = Some(tx);
    let events = app.tx.clone();
    std::thread::spawn(move || worker(rx, events));
}

fn send(events: &Arc<Mutex<channel::Sender<AppEvent>>>, ev: WisprEvent) {
    if let Ok(t) = events.lock() {
        let _ = t.send(AppEvent::Wispr(ev));
    }
}

fn worker(rx: std::sync::mpsc::Receiver<Command>, events: Arc<Mutex<channel::Sender<AppEvent>>>) {
    let mut last: Option<bool> = Some(false);
    let mut started: Option<std::time::SystemTime> = None;
    let mut waiting_result: Option<(std::time::SystemTime, Instant)> = None;
    loop {
        // Commands first (fast path), then a poll of the property.
        let timeout = if last == Some(true) || waiting_result.is_some() {
            Duration::from_millis(250)
        } else if last.is_none() {
            Duration::from_secs(4)
        } else {
            Duration::from_millis(700)
        };
        match rx.recv_timeout(timeout) {
            Ok(cmd) => {
                if let Err(e) = call(cmd) {
                    // Not running: Wispr's own fallback starts it and toggles.
                    if cmd != Command::Stop && launch_toggle().is_ok() {
                        tracing::info!("wispr: not on D-Bus, started it with --toggle-dictation");
                    } else {
                        send(&events, WisprEvent::Error(format!("Wispr Flow: {e}")));
                    }
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => return,
        }
        let now = dictating();
        if now != last {
            if now == Some(true) {
                started = Some(std::time::SystemTime::now());
            }
            if last == Some(true) && now != Some(true) {
                if let Some(s) = started.take() {
                    waiting_result = Some((s, Instant::now()));
                }
            }
            last = now;
            send(&events, WisprEvent::Dictating(now));
        }
        if let Some((since, asked)) = waiting_result {
            if let Some(text) = latest_text(since) {
                waiting_result = None;
                send(&events, WisprEvent::Result(text, front_is_xwayland()));
            } else if asked.elapsed() > Duration::from_secs(20) {
                waiting_result = None;
                send(&events, WisprEvent::Result(String::new(), None));
            }
        }
    }
}

fn proxy() -> zbus::Result<zbus::blocking::Proxy<'static>> {
    let conn = zbus::blocking::Connection::session()?;
    zbus::blocking::Proxy::new(&conn, DEST, PATH, IFACE)
}

fn call(cmd: Command) -> zbus::Result<()> {
    let method = match cmd {
        Command::Start => "Start",
        Command::Stop => "Stop",
        Command::Toggle => "Toggle",
    };
    proxy()?.call_method(method, &())?;
    Ok(())
}

/// Wispr's `Dictating` property; `None` when Wispr isn't on the bus.
fn dictating() -> Option<bool> {
    proxy().ok()?.get_property::<bool>("Dictating").ok()
}

/// Start Wispr (its AppImage from the desktop entry) asking it to toggle dictation.
fn launch_toggle() -> std::io::Result<()> {
    let home = std::env::var("HOME").unwrap_or_default();
    let entry = std::fs::read_to_string(format!(
        "{home}/.local/share/applications/ai.wispr.Flow.desktop"
    ))
    .or_else(|_| std::fs::read_to_string("/usr/share/applications/ai.wispr.Flow.desktop"))?;
    let exec = entry
        .lines()
        .find_map(|l| l.strip_prefix("Exec="))
        .ok_or_else(|| std::io::Error::other("no Exec line"))?;
    let program = exec
        .split('"')
        .find(|s| !s.trim().is_empty())
        .unwrap_or(exec)
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_string();
    std::process::Command::new(program)
        .arg("--toggle-dictation")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
}

/// Whether Hyprland's focused window is an XWayland client (`None`: no window or no Hyprland).
fn front_is_xwayland() -> Option<bool> {
    let out = std::process::Command::new("hyprctl")
        .args(["activewindow", "-j"])
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    v.get("xwayland").and_then(serde_json::Value::as_bool)
}

/// The newest transcript Wispr stored after `since` (read-only, through the sqlite3 tool).
fn latest_text(since: std::time::SystemTime) -> Option<String> {
    let home = std::env::var("HOME").ok()?;
    let db = format!("{home}/.config/Wispr Flow/flow.sqlite");
    if !std::path::Path::new(&db).exists() {
        return None;
    }
    let out = std::process::Command::new("sqlite3")
        .args([
            "-readonly",
            "-separator",
            "\u{1f}",
            &format!("file:{db}?mode=ro"),
            "SELECT strftime('%s', timestamp), coalesce(nullif(pastedText,''), nullif(formattedText,''), asrText, '') FROM History ORDER BY timestamp DESC LIMIT 1;",
        ])
        .output()
        .ok()?;
    let line = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let (ts, text) = line.split_once('\u{1f}')?;
    let ts: u64 = ts.trim().parse().ok()?;
    let since = since.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    // Wispr writes the row when dictation starts and fills the text in once transcribed.
    let text = text.trim();
    (ts + 1 >= since && !text.is_empty()).then(|| text.to_string())
}

/// Caps Lock went down (Hyprland bind → `edex-de ipc action wispr-down`).
pub fn key_down(app: &mut App) {
    if app.wispr.down_at.is_none() {
        app.wispr.down_at = Some(Instant::now());
    }
}

/// Caps Lock came up.
pub fn key_up(app: &mut App, platform: &mut Platform<AppEvent>) {
    let Some(down) = app.wispr.down_at.take() else {
        return;
    };
    if app.wispr.holding {
        app.wispr.holding = false;
        command(app, platform, Command::Stop);
        return;
    }
    let _ = down;
    match app.config.wispr.trigger.as_str() {
        "single" => command(app, platform, Command::Toggle),
        "double" => {
            let now = Instant::now();
            if app
                .wispr
                .last_tap
                .is_some_and(|t| now.duration_since(t) <= DOUBLE_TAP)
            {
                app.wispr.last_tap = None;
                command(app, platform, Command::Toggle);
            } else {
                app.wispr.last_tap = Some(now);
            }
        }
        _ => {}
    }
}

/// Every animation tick: a long press becomes push to talk.
pub fn tick(app: &mut App, platform: &mut Platform<AppEvent>) {
    if !app.config.wispr.hold_to_talk || app.wispr.holding {
        return;
    }
    if app.wispr.down_at.is_some_and(|t| t.elapsed() >= HOLD) {
        app.wispr.holding = true;
        app.wispr.last_tap = None;
        if !app.wispr.dictating {
            command(app, platform, Command::Start);
        }
    }
    // The result bubble fades after a while.
    if let Some(w) = &app.state.wispr {
        if matches!(
            w.phase,
            ui::state::WisprPhase::Result | ui::state::WisprPhase::Error
        ) && w.since.elapsed() >= RESULT_SHOWN
        {
            app.state.wispr = None;
            app.sync_toast_surface(platform);
        }
    }
}

fn command(app: &mut App, platform: &mut Platform<AppEvent>, cmd: Command) {
    let Some(tx) = &app.wispr.tx else {
        return;
    };
    let _ = tx.send(cmd);
    // Show the bubble at once; Wispr's property confirms (or clears) it a moment later.
    if cmd != Command::Stop && !app.wispr.dictating {
        set_phase(
            app,
            platform,
            ui::state::WisprPhase::Starting,
            String::new(),
        );
    }
}

fn set_phase(
    app: &mut App,
    platform: &mut Platform<AppEvent>,
    phase: ui::state::WisprPhase,
    text: String,
) {
    app.state.wispr = Some(ui::state::WisprView {
        phase,
        since: Instant::now(),
        text,
    });
    app.sync_toast_surface(platform);
    app.mark_toast_dirty();
}

pub fn on_event(app: &mut App, platform: &mut Platform<AppEvent>, ev: WisprEvent) {
    use ui::state::WisprPhase;
    match ev {
        WisprEvent::Dictating(Some(true)) => {
            app.wispr.dictating = true;
            app.wispr.started_at = Some(std::time::SystemTime::now());
            set_phase(app, platform, WisprPhase::Listening, String::new());
        }
        WisprEvent::Dictating(state) => {
            let was = app.wispr.dictating;
            app.wispr.dictating = false;
            if was && state == Some(false) {
                set_phase(app, platform, WisprPhase::Working, String::new());
            } else if app.state.wispr.as_ref().is_some_and(|w| {
                w.phase == WisprPhase::Starting && w.since.elapsed() > Duration::from_secs(6)
            }) || state.is_none()
            {
                app.state.wispr = None;
                app.sync_toast_surface(platform);
            }
        }
        WisprEvent::Result(text, xwayland) => {
            if text.is_empty() {
                app.state.wispr = None;
                app.sync_toast_surface(platform);
            } else {
                // Wispr runs under XWayland and pastes with X11 input, which only reaches X11
                // windows. eDEX types into itself when it has the keyboard, and puts the text on
                // the clipboard for a Wayland window.
                if platform.keyboard_focus().is_some() {
                    tracing::info!(
                        chars = text.chars().count(),
                        "wispr: typing the dictation into eDEX"
                    );
                    app.insert_text(&text);
                } else if xwayland == Some(false) {
                    tracing::info!(
                        "wispr: Wayland window focused, dictation copied to the clipboard"
                    );
                    platform.copy_to_clipboard(text.clone());
                }
                let mut t: String = text.chars().take(220).collect();
                if text.chars().count() > 220 {
                    t.push('…');
                }
                set_phase(app, platform, WisprPhase::Result, t);
            }
        }
        WisprEvent::Error(e) => {
            tracing::warn!("{e}");
            set_phase(app, platform, WisprPhase::Error, e);
        }
    }
}
