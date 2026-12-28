//! Wispr Flow, stock: Wispr keeps its own hotkey, recording and paste. eDEX only watches it and
//! draws its own bubble from Wispr's real state:
//!
//! - **listening**: Wispr's `Dictating` property (`ai.wispr.Flow.Dictation` at /ai/wispr/Flow),
//!   true from Wispr's dictation start to its stop; followed through its `PropertiesChanged`
//!   signal, with a poll as a safety net.
//! - **transcribing → outcome**: the History row Wispr writes for that dictation (its
//!   `flow.sqlite`): `formatted` with the text, `no_audio`, `dismissed`, … Every dictation ends in
//!   a visible outcome and every outcome times out; a row that never completes becomes an error
//!   after [`TRANSCRIPT_TIMEOUT`] (a short tap without a row ends quietly after [`SHORT_TAP_WAIT`]).
//!
//! Text into eDEX: Wispr pastes with a plain Ctrl+V (wtype), which a terminal passes to the shell
//! as `^V`. While a dictation is being transcribed eDEX swallows Ctrl+V / Ctrl+Shift+V and types
//! that dictation's own transcript itself, once, when it is stored. Nothing is typed outside that
//! window, and a transcript is never typed for another dictation or after the timeout.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use calloop::channel;
use platform::Platform;
use tracing::{info, warn};

use crate::{app::App, events::AppEvent};

const DEST: &str = "ai.wispr.Flow";
const PATH: &str = "/ai/wispr/Flow";
const IFACE: &str = "ai.wispr.Flow.Dictation";
/// A stopped dictation without a stored transcript after this long is reported as an error.
const TRANSCRIPT_TIMEOUT: Duration = Duration::from_secs(20);
/// How long outcomes stay in the bubble.
const TYPED_SHOWN: Duration = Duration::from_secs(4);
const NOTHING_SHOWN: Duration = Duration::from_millis(2500);
const ERROR_SHOWN: Duration = Duration::from_secs(8);
/// A dictation shorter than this that heard nothing is an accidental tap: no bubble outcome.
const ACCIDENTAL: Duration = Duration::from_millis(600);
/// A tap shorter than this often leaves no History row at all (Wispr drops it): if none is
/// finished [`SHORT_TAP_WAIT`] after the stop it was an accidental tap, not a failed dictation.
/// Real transcripts are stored well under a second after the stop.
const SHORT_TAP: Duration = Duration::from_secs(1);
const SHORT_TAP_WAIT: Duration = Duration::from_secs(5);
/// Wispr's paste chord can arrive a moment after its transcript is stored.
const PASTE_GRACE: Duration = Duration::from_secs(3);

#[derive(Debug)]
pub enum WisprEvent {
    /// Wispr started dictating (session id).
    Listening(u64),
    /// Wispr stopped listening; the transcript is not stored yet.
    Transcribing(u64),
    /// The stored outcome of a dictation.
    Done(u64, Outcome),
    /// Wispr left the bus (quit or crashed) during a dictation.
    Gone(u64),
}

#[derive(Debug, Clone)]
pub enum Outcome {
    /// Transcribed: the text and the app Wispr saw in front.
    Text {
        text: String,
        app: String,
    },
    /// Heard nothing or cancelled (`no_audio`, `dismissed`, …); `brief` for an accidental tap.
    Nothing {
        status: String,
        brief: bool,
    },
    Error(String),
}

/// What the app keeps.
#[derive(Debug, Default)]
pub struct Wispr {
    started: bool,
    /// The dictation the bubble shows.
    session: Option<u64>,
    /// Swallow Wispr's paste chord into eDEX until then (the dictation is being transcribed).
    swallow_until: Option<Instant>,
    /// This session's transcript was already typed into eDEX.
    delivered: bool,
}

/// Start watching Wispr (once, when the integration is on and Wispr is installed).
pub fn start(app: &mut App) {
    if app.wispr.started || !app.config.wispr.enabled || !settings::config::Wispr::installed() {
        return;
    }
    app.wispr.started = true;
    let events = app.tx.clone();
    std::thread::Builder::new()
        .name("wispr".into())
        .spawn(move || worker(events))
        .ok();
}

fn send(events: &Arc<Mutex<channel::Sender<AppEvent>>>, ev: WisprEvent) {
    if let Ok(t) = events.lock() {
        let _ = t.send(AppEvent::Wispr(ev));
    }
}

fn proxy(conn: &zbus::blocking::Connection) -> zbus::Result<zbus::blocking::Proxy<'static>> {
    zbus::blocking::proxy::Builder::new(conn)
        .destination(DEST)?
        .path(PATH)?
        .interface(IFACE)?
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
}

/// Wispr's `Dictating`; `None` when Wispr isn't on the bus.
fn dictating(p: &zbus::blocking::Proxy<'_>) -> Option<bool> {
    p.get_property::<bool>("Dictating").ok()
}

struct Pending {
    id: u64,
    /// When Wispr started dictating (its History row carries this time).
    start: SystemTime,
    started: Instant,
    stopped: Option<Instant>,
}

/// Wake `wake` whenever Wispr announces a property change.
fn follow_signals(conn: zbus::blocking::Connection, wake: std::sync::mpsc::Sender<()>) {
    loop {
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface("org.freedesktop.DBus.Properties")
            .and_then(|r| r.member("PropertiesChanged"))
            .and_then(|r| r.path(PATH))
            .map(|r| r.build());
        match rule.and_then(|r| zbus::blocking::MessageIterator::for_match_rule(r, &conn, None)) {
            Ok(it) => {
                for _ in it {
                    if wake.send(()).is_err() {
                        return;
                    }
                }
            }
            Err(e) => warn!("wispr: cannot follow its signals: {e}"),
        }
        std::thread::sleep(Duration::from_secs(5));
    }
}

fn worker(events: Arc<Mutex<channel::Sender<AppEvent>>>) {
    let conn = loop {
        match zbus::blocking::Connection::session() {
            Ok(c) => break c,
            Err(e) => {
                warn!("wispr: no session bus: {e}");
                std::thread::sleep(Duration::from_secs(10));
            }
        }
    };
    let (wake_tx, wake_rx) = std::sync::mpsc::channel::<()>();
    {
        let conn = conn.clone();
        std::thread::Builder::new()
            .name("wispr-signal".into())
            .spawn(move || follow_signals(conn, wake_tx))
            .ok();
    }
    let mut p = proxy(&conn).ok();
    let mut last: Option<bool> = None;
    let mut next_id = 0u64;
    let mut pending: Option<Pending> = None;
    loop {
        // Fast while a dictation is open or being transcribed; slow when idle (the signal wakes
        // the loop at once anyway, the poll only covers a missed signal).
        let wait = if pending.is_some() {
            Duration::from_millis(80)
        } else if last.is_some() {
            Duration::from_millis(500)
        } else {
            Duration::from_secs(3)
        };
        let _ = wake_rx.recv_timeout(wait);
        while wake_rx.try_recv().is_ok() {}
        if p.is_none() {
            p = proxy(&conn).ok();
        }
        let now = p.as_ref().and_then(dictating);
        if now != last {
            info!(from = ?last, to = ?now, "wispr: Dictating changed");
            match (last, now) {
                (_, Some(true)) => {
                    if let Some(old) = pending.take() {
                        info!(
                            session = old.id,
                            "wispr: superseded by a new dictation; its result is dropped"
                        );
                    }
                    next_id += 1;
                    pending = Some(Pending {
                        id: next_id,
                        start: SystemTime::now(),
                        started: Instant::now(),
                        stopped: None,
                    });
                    send(&events, WisprEvent::Listening(next_id));
                }
                (Some(true), Some(false)) => {
                    if let Some(s) = pending.as_mut() {
                        s.stopped = Some(Instant::now());
                        info!(
                            session = s.id,
                            listened_ms = s.started.elapsed().as_millis() as u64,
                            "wispr: stopped listening"
                        );
                        send(&events, WisprEvent::Transcribing(s.id));
                    }
                }
                (Some(true), None) => {
                    if let Some(s) = pending.take() {
                        warn!(session = s.id, "wispr: left the bus during a dictation");
                        send(&events, WisprEvent::Gone(s.id));
                    }
                    p = None;
                }
                _ => {}
            }
            last = now;
        }
        let Some(s) = &pending else { continue };
        let Some(stopped) = s.stopped else { continue };
        match outcome(s) {
            Some(o) => {
                info!(
                    session = s.id,
                    after_stop_ms = stopped.elapsed().as_millis() as u64,
                    outcome = ?o,
                    "wispr: dictation finished"
                );
                send(&events, WisprEvent::Done(s.id, o));
                pending = None;
            }
            None => {
                let listened = stopped.duration_since(s.started);
                if let Some(o) = give_up(listened, stopped.elapsed()) {
                    if matches!(o, Outcome::Error(_)) {
                        warn!(
                            session = s.id,
                            "wispr: no stored transcript {} s after the stop",
                            TRANSCRIPT_TIMEOUT.as_secs()
                        );
                    } else {
                        info!(
                            session = s.id,
                            listened_ms = listened.as_millis() as u64,
                            "wispr: short tap and Wispr stored nothing"
                        );
                    }
                    send(&events, WisprEvent::Done(s.id, o));
                    pending = None;
                }
            }
        }
    }
}

/// The outcome of a stopped dictation that has no finished History row yet, once eDEX stops
/// waiting: a short tap ends quietly (it used to show "writing…" for 20 s and then an error),
/// anything else becomes an error after [`TRANSCRIPT_TIMEOUT`].
fn give_up(listened: Duration, since_stop: Duration) -> Option<Outcome> {
    if listened < SHORT_TAP && since_stop > SHORT_TAP_WAIT {
        return Some(Outcome::Nothing {
            status: "none".into(),
            brief: true,
        });
    }
    (since_stop > TRANSCRIPT_TIMEOUT)
        .then(|| Outcome::Error("Wispr didn't finish this dictation".into()))
}

/// One History row: start time (unix seconds), status, text, front app.
type Row = (f64, String, String, String);

fn history_rows() -> Vec<Row> {
    let Ok(home) = std::env::var("HOME") else {
        return Vec::new();
    };
    let db = format!("{home}/.config/Wispr Flow/flow.sqlite");
    let Ok(out) = std::process::Command::new("sqlite3")
        .args([
            "-readonly",
            "-separator",
            "\u{1f}",
            "-newline",
            "\u{1e}",
            &format!("file:{db}?mode=ro"),
            "SELECT (julianday(timestamp) - 2440587.5) * 86400.0, coalesce(status, ''), \
             coalesce(nullif(pastedText, ''), nullif(formattedText, ''), asrText, ''), \
             coalesce(app, '') FROM History ORDER BY timestamp DESC LIMIT 4;",
        ])
        .output()
    else {
        return Vec::new();
    };
    parse_rows(&String::from_utf8_lossy(&out.stdout))
}

fn parse_rows(out: &str) -> Vec<Row> {
    out.split('\u{1e}')
        .filter_map(|row| {
            let f: Vec<&str> = row.split('\u{1f}').collect();
            let [ts, status, text, app] = f[..] else {
                return None;
            };
            Some((
                ts.trim().parse().ok()?,
                status.trim().to_string(),
                text.trim().to_string(),
                app.trim().to_string(),
            ))
        })
        .collect()
}

/// The stored outcome of dictation `s`: its row starts within a few seconds of `s.start` and has
/// a status once Wispr is done with it.
fn outcome(s: &Pending) -> Option<Outcome> {
    let start = s
        .start
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()?
        .as_secs_f64();
    let listened = s
        .stopped
        .map_or(Duration::ZERO, |t| t.duration_since(s.started));
    outcome_of(&history_rows(), start, listened)
}

fn outcome_of(rows: &[Row], start: f64, listened: Duration) -> Option<Outcome> {
    // Wispr writes the row when the dictation starts, a little before eDEX notices.
    let (_, status, text, app) = rows.iter().find(|r| (r.0 - start).abs() <= 4.0)?;
    // No status yet, or `processing`: Wispr is still working on it. Its final statuses are
    // `formatted` (with the text), `no_audio` and `dismissed`.
    if status.is_empty() || matches!(status.as_str(), "processing" | "recording" | "transcribing") {
        return None;
    }
    if !text.is_empty() {
        return Some(Outcome::Text {
            text: text.clone(),
            app: app.clone(),
        });
    }
    Some(Outcome::Nothing {
        status: status.clone(),
        brief: listened < ACCIDENTAL,
    })
}

fn view(
    app: &mut App,
    platform: &mut Platform<AppEvent>,
    phase: ui::state::WisprPhase,
    text: String,
    detail: String,
) {
    app.state.wispr = Some(ui::state::WisprView {
        phase,
        since: Instant::now(),
        text,
        detail,
    });
    app.sync_toast_surface(platform);
    app.mark_toast_dirty();
}

fn clear(app: &mut App, platform: &mut Platform<AppEvent>) {
    if app.state.wispr.take().is_some() {
        app.sync_toast_surface(platform);
    }
}

pub fn on_event(app: &mut App, platform: &mut Platform<AppEvent>, ev: WisprEvent) {
    use ui::state::WisprPhase;
    let current = |app: &App, id: u64| app.wispr.session == Some(id);
    match ev {
        WisprEvent::Listening(id) => {
            app.wispr.session = Some(id);
            app.wispr.delivered = false;
            app.wispr.swallow_until = None;
            view(
                app,
                platform,
                WisprPhase::Listening,
                String::new(),
                String::new(),
            );
        }
        WisprEvent::Transcribing(id) if current(app, id) => {
            // Wispr's paste chord for this dictation may come before its row is stored.
            app.wispr.swallow_until = Some(Instant::now() + TRANSCRIPT_TIMEOUT + PASTE_GRACE);
            view(
                app,
                platform,
                WisprPhase::Transcribing,
                String::new(),
                String::new(),
            );
        }
        WisprEvent::Done(id, outcome) if current(app, id) => match outcome {
            Outcome::Text { text, app: front } => {
                // eDEX has the keyboard: type this dictation's transcript (Wispr's own paste
                // chord is swallowed meanwhile). Anywhere else Wispr pasted it itself.
                let focused = platform.keyboard_focus().is_some();
                let overlay = app.state.overlay;
                if edex_has_keyboard(focused, overlay.is_some()) && !app.wispr.delivered {
                    info!(
                        session = id,
                        chars = text.chars().count(),
                        focused,
                        ?overlay,
                        panel = ?app.state.focus,
                        "wispr: typing the transcript into eDEX"
                    );
                    app.wispr.delivered = true;
                    app.wispr.swallow_until = Some(Instant::now() + PASTE_GRACE);
                    if app.insert_text(&text) {
                        view(app, platform, WisprPhase::Typed, clip(&text), String::new());
                    } else {
                        // The focused eDEX surface has no text field: never claim it was typed.
                        warn!(session = id, overlay = ?app.state.overlay, "wispr: no text field in focus, transcript copied to the clipboard");
                        platform.copy_to_clipboard(text.clone());
                        view(
                            app,
                            platform,
                            WisprPhase::Sent,
                            clip(&text),
                            "the clipboard".into(),
                        );
                    }
                } else {
                    info!(
                        session = id,
                        front,
                        focused,
                        ?overlay,
                        delivered = app.wispr.delivered,
                        "wispr: Wispr pastes into another app"
                    );
                    app.wispr.swallow_until = None;
                    view(app, platform, WisprPhase::Sent, clip(&text), front);
                }
            }
            Outcome::Nothing { status, brief } => {
                app.wispr.swallow_until = None;
                if brief {
                    info!(
                        session = id,
                        status, "wispr: accidental tap, nothing to show"
                    );
                    clear(app, platform);
                } else {
                    let what = match status.as_str() {
                        "no_audio" => "nothing heard".to_string(),
                        "dismissed" | "cancelled" | "canceled" => "cancelled".to_string(),
                        s => format!("no text ({s})"),
                    };
                    view(app, platform, WisprPhase::Nothing, what, String::new());
                }
            }
            Outcome::Error(e) => {
                app.wispr.swallow_until = None;
                view(app, platform, WisprPhase::Error, e, String::new());
            }
        },
        WisprEvent::Gone(id) if current(app, id) => {
            app.wispr.swallow_until = None;
            view(
                app,
                platform,
                WisprPhase::Error,
                "Wispr Flow quit during the dictation".into(),
                String::new(),
            );
        }
        other => info!(?other, "wispr: event for an older dictation, ignored"),
    }
}

/// Whether a finished transcript is eDEX's to type: eDEX holds the keyboard, or one of its
/// overlays is open (the Aetheris app, the SUPER+A sidebar, the launcher, …). Overlays take the
/// keyboard exclusively, so nothing else can receive Wispr's paste then: Wispr runs under
/// XWayland and its Ctrl+V reaches X11 windows only, never a Wayland layer surface. Without
/// this, a missed or stale keyboard-enter for the overlay left the text nowhere.
fn edex_has_keyboard(focused: bool, overlay_open: bool) -> bool {
    focused || overlay_open
}

fn clip(text: &str) -> String {
    let mut t: String = text.chars().take(220).collect();
    if text.chars().count() > 220 {
        t.push('…');
    }
    t
}

/// Every animation tick: outcomes time out, so the bubble never sticks.
pub fn tick(app: &mut App, platform: &mut Platform<AppEvent>) {
    use ui::state::WisprPhase;
    if app.wispr.swallow_until.is_some_and(|t| Instant::now() >= t) {
        app.wispr.swallow_until = None;
    }
    let Some(w) = &app.state.wispr else { return };
    let shown = match w.phase {
        WisprPhase::Typed | WisprPhase::Sent => TYPED_SHOWN,
        WisprPhase::Nothing => NOTHING_SHOWN,
        WisprPhase::Error => ERROR_SHOWN,
        // Wispr's own limits end these and the worker turns a missing end into an error; this
        // is only the last resort if Wispr stops answering altogether.
        WisprPhase::Listening => Duration::from_secs(15 * 60),
        WisprPhase::Transcribing => TRANSCRIPT_TIMEOUT + Duration::from_secs(5),
    };
    if w.since.elapsed() >= shown {
        if matches!(w.phase, WisprPhase::Listening | WisprPhase::Transcribing) {
            warn!(phase = ?w.phase, "wispr: bubble expired without an outcome");
        }
        clear(app, platform);
    }
}

/// Ctrl+V or Ctrl+Shift+V in eDEX: `true` when it is Wispr's paste chord for the dictation being
/// transcribed. It is then swallowed: eDEX types the transcript itself, so the shell never gets
/// `^V` and nothing is pasted twice.
pub fn swallow_paste_chord(app: &App) -> bool {
    let on = app.wispr.swallow_until.is_some_and(|t| Instant::now() < t);
    if on {
        info!(session = ?app.wispr.session, "wispr: paste chord swallowed (eDEX types the transcript)");
    }
    on
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_tap_without_a_history_row_ends_quietly() {
        let ms = Duration::from_millis;
        // Caps tapped for 0.6 s, Wispr stored nothing: quiet after 5 s, no 20 s error.
        assert!(give_up(ms(600), ms(4000)).is_none());
        assert!(matches!(
            give_up(ms(883), ms(5100)),
            Some(Outcome::Nothing { brief: true, .. })
        ));
        // A real dictation keeps waiting for Wispr, then shows an error.
        assert!(give_up(ms(3000), ms(6000)).is_none());
        assert!(matches!(
            give_up(ms(3000), ms(20_500)),
            Some(Outcome::Error(_))
        ));
    }

    #[test]
    fn overlay_open_means_edex_types_the_transcript() {
        // The Aetheris app / SUPER+A sidebar open: eDEX types even if its focus record missed
        // the overlay's keyboard enter.
        assert!(edex_has_keyboard(false, true));
        assert!(edex_has_keyboard(true, true));
        // The terminal or a classic panel focused.
        assert!(edex_has_keyboard(true, false));
        // Another app in front: Wispr pastes there itself.
        assert!(!edex_has_keyboard(false, false));
    }

    #[test]
    fn transcript_lands_in_the_visible_aetheris_message_box() {
        // What 4.14.1 got wrong on the laptop: the full app (or the sidebar on its chat tab)
        // open, eDEX's keyboard-focus record empty, so eDEX left the transcript to Wispr, whose
        // paste can't reach the overlay. Now: eDEX types it, into the box on screen.
        use crate::aetheris_ui::{overlay_paste_into, paste_tests::shell, Pasted};
        use ui::state::OverlayKind;
        for (kind, tab) in [(OverlayKind::AetherisApp, 0), (OverlayKind::LeftSidebar, 1)] {
            let mut s = shell(kind);
            s.left_tab = tab;
            assert!(edex_has_keyboard(false, s.overlay.is_some()));
            assert_eq!(
                overlay_paste_into(&mut s, "Send this to Aetheris."),
                Pasted::Composer
            );
            assert_eq!(s.ae.input, "Send this to Aetheris.");
        }
    }

    #[test]
    fn rows_and_outcomes() {
        let out = "1797800100.5\u{1f}formatted\u{1f}Hello there.\u{1f}kitty\u{1e}1797800090.0\u{1f}no_audio\u{1f}\u{1f}\u{1e}";
        let rows = parse_rows(out);
        assert_eq!(rows.len(), 2);
        // The row of this dictation (started 0.4 s before eDEX noticed).
        match outcome_of(&rows, 1797800100.9, Duration::from_secs(3)) {
            Some(Outcome::Text { text, app }) => {
                assert_eq!((text.as_str(), app.as_str()), ("Hello there.", "kitty"))
            }
            o => panic!("{o:?}"),
        }
        // Heard nothing; an accidental tap is brief.
        match outcome_of(&rows, 1797800090.2, Duration::from_millis(200)) {
            Some(Outcome::Nothing { status, brief }) => assert!(status == "no_audio" && brief),
            o => panic!("{o:?}"),
        }
        // Another dictation's row is never used, and a row without status is still pending.
        assert!(outcome_of(&rows, 1797800200.0, Duration::from_secs(3)).is_none());
        let pending = parse_rows("1797800300.0\u{1f}\u{1f}\u{1f}\u{1e}");
        assert!(outcome_of(&pending, 1797800300.1, Duration::from_secs(3)).is_none());
        // `processing` is not an outcome (seen on the laptop: it came 87 ms after the stop).
        let processing = parse_rows("1797800300.0\u{1f}processing\u{1f}\u{1f}\u{1e}");
        assert!(outcome_of(&processing, 1797800300.1, Duration::from_secs(3)).is_none());
    }
}
