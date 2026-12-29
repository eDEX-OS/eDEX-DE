//! Aetheris integration (M3): pairing, the chat in the left sidebar, notifications and
//! questions, the bar status, context sharing (only on an explicit click) and desktop actions
//! (only with the owner's approval on an approval card).
//!
//! Network calls run on worker threads; their results come back as `AppEvent::Ae`.

use std::{
    collections::{HashMap, HashSet},
    io::Write as _,
    path::PathBuf,
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};

use aetheris_client::timeline::ThreadState;
use aetheris_client::{ChannelEvent, Client, DeviceResult, Event, Thread};
use calloop::channel;
use platform::Platform;
use tracing::{info, warn};
use ui::state::{AeBlock, AeScreen, AetherisStatus, ApprovalView, OverlayKind};

use crate::{app::App, events::AppEvent};

/// Results from the Aetheris worker threads.
#[derive(Debug)]
pub enum AeEvent {
    Event(Event),
    Channel(ChannelEvent),
    Threads(Vec<Thread>),
    History(String, Vec<Event>, bool),
    /// An older page of a thread (scrolled to the top).
    Older(String, Vec<Event>, bool),
    /// The result of a thread control ("Interrupting…"), and whether it failed.
    Controlled(String, bool),
    /// A message could not be sent: its client id.
    SendFailed(String, String),
    /// Owner-settings results (devices, guests, groups, audit, instance).
    Admin(crate::forms::ae_settings::AdminResult),
    Connected(bool),
    Unauthorized,
    Paired(Result<(String, String, Vec<String>), String>),
    TokenLoaded(Option<String>),
    Status(String),
    Dictated(String),
    /// `GET /api/a/usage` (servers that don't put it on `main`).
    Usage(serde_json::Value),
    Error(String),
    /// A presence answer (heartbeat reply). Updates the hold cache.
    Presence(aetheris_client::Presence),
    /// The answer to the check before held-back toasts (`None`: unreachable or unreadable).
    PresenceChecked(Option<aetheris_client::Presence>),
    /// `GET control`: the owner controls' state (`None`: the backend has no control routes).
    Control(Option<aetheris_client::control::ControlState>),
    /// An owner control finished (`hold:stop`, `hold:resume`, `stop-agents`, `read-now`): its
    /// result line and whether it failed.
    ControlDone(String, bool),
}

/// A toast waiting for the presence check.
struct PendingToast {
    thread: String,
    text: String,
    question: Option<(String, Vec<String>)>,
}

type Job = Box<dyn FnOnce(&Client) -> Option<AeEvent> + Send>;

/// Runtime state on the app.
#[derive(Default)]
pub struct AeState {
    pub client: Option<Arc<Client>>,
    jobs: Option<mpsc::Sender<Job>>,
    stop: Option<Arc<AtomicBool>>,
    pub last_event: Option<u64>,
    /// The thread list as the server sent it (live worker states folded in).
    pub raw_threads: Vec<Thread>,
    /// Loaded threads' timelines (the website's model), by thread id.
    pub states: HashMap<String, ThreadState>,
    /// The owner's view toggles (expanded turns, open thinking, folded groups, …).
    pub toggles: crate::aetheris_view::Toggles,
    /// The wide window's column drag in progress (see `aetheris_ui::splitter_press`).
    pub split: crate::aetheris_ui::SplitDrag,
    /// The newest event id the owner has seen per thread (unread marks).
    read_marks: Option<HashMap<String, u64>>,
    /// Event ids applied to notifications (live and history overlap).
    seen: HashSet<u64>,
    /// Open questions (qid → thread) across all threads.
    pub open_questions: HashMap<String, String>,
    /// Context attachments chosen for the next message (attachment ids).
    pending_ids: Vec<String>,
    /// Pending desktop requests (full data, matching `state.approvals`).
    requests: Vec<aetheris_client::DeviceRequest>,
    allow: Vec<String>,
    recorder: Option<(std::process::Child, PathBuf)>,
    pub token: Option<String>,
    /// When to retry the thread list and history after a network error (they are one-shot
    /// requests, unlike the stream, which reconnects by itself), and the current backoff.
    retry_at: Option<std::time::Instant>,
    retry_backoff_s: u64,
    /// Live status tags: the last thread-list fetch, and a refetch owed by an event that came
    /// within [`THREADS_DEBOUNCE`] of it.
    threads_fetched: Option<std::time::Instant>,
    threads_due: bool,
    /// Last time the owner typed or clicked in the chat.
    last_use: Option<std::time::Instant>,
    /// Last presence heartbeat, and whether the server was last told "active".
    presence_sent: Option<std::time::Instant>,
    presence_active: bool,
    /// The last presence answer (from a heartbeat, a check or the device channel) and when it came.
    presence: Option<(aetheris_client::Presence, std::time::Instant)>,
    /// A `GET /api/device/presence` is in flight; toasts wait for it here.
    presence_checking: bool,
    held_back: Vec<PendingToast>,
    /// The owner controls (`GET control`, `control` events), when the backend has them; the
    /// last poll; the control request in flight.
    pub control: Option<aetheris_client::control::ControlState>,
    pub control_polled: Option<std::time::Instant>,
    pub control_working: Option<String>,
}

impl AeState {
    /// Unpaired: forget everything learned from the instance (timelines, the stream position,
    /// unread marks, open questions, pending requests). Kept, the next pairing (another instance,
    /// or the same one again) resumed the stream from a stale id, deduped its events against the
    /// old ids, and the bar could stay on "waiting" for questions that no longer exist.
    fn forget_instance(&mut self) {
        let allow = std::mem::take(&mut self.allow);
        let recorder = self.recorder.take();
        *self = AeState {
            allow,
            recorder,
            ..Default::default()
        };
    }
}

/// Unread marks after a thread list: the first list counts as everything read (as the website
/// does); a thread that shows up later, or had no events yet, starts at 0 so its first messages
/// count as unread (it used to be marked read at whatever it had, so they never did).
fn update_read_marks(marks: &mut Option<HashMap<String, u64>>, threads: &[Thread]) {
    let first = marks.is_none();
    let marks = marks.get_or_insert_with(HashMap::new);
    for t in threads {
        let start = if first {
            t.last_event_id.unwrap_or(0)
        } else {
            0
        };
        marks.entry(t.id.clone()).or_insert(start);
    }
}

/// The stream said "reset" (the events since our last id are gone): cached timelines have a hole.
/// Drop them; the open thread starts over (keeping messages still on their way) and reloads.
fn resync_states(states: &mut HashMap<String, ThreadState>, current: &str) {
    let pending: Vec<aetheris_client::timeline::Item> = states
        .get(current)
        .map(|ts| {
            ts.items
                .iter()
                .filter(|i| matches!(i, aetheris_client::timeline::Item::Message(m) if m.pending))
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    states.clear();
    let mut fresh = ThreadState::new();
    fresh.items = pending;
    states.insert(current.to_string(), fresh);
}

/// A presence answer is trusted this long; after that a toast asks the server again first.
const PRESENCE_FRESH: std::time::Duration = std::time::Duration::from_secs(20);

/// The chat counts as in use for this long after the last keystroke or click in it.
const PRESENCE_IDLE: std::time::Duration = std::time::Duration::from_secs(300);
/// Heartbeat interval while in use (the server holds pushes for 3 minutes after one).
const PRESENCE_EVERY: std::time::Duration = std::time::Duration::from_secs(60);

/// Whether the Aetheris chat is on screen: the SUPER+A sidebar on its Aetheris tab (in any
/// look, classic included), or a classic side panel showing the Aetheris tab.
pub fn chat_visible(app: &App) -> bool {
    let st = &app.state;
    if st.overlay == Some(OverlayKind::AetherisApp) {
        return true;
    }
    let sidebar = st.overlay == Some(OverlayKind::LeftSidebar)
        && st
            .look
            .left_sidebar
            .get(st.left_tab)
            .is_some_and(|w| w == "aetheris");
    sidebar
        || (crate::panels::chat_shown(app)
            && !st.wide_tab_strip
            && !st.fullscreen_app
            && app.exclusive.is_none())
}

/// The owner used the chat (typed, clicked, sent): start or keep the presence heartbeat.
pub fn touch(app: &mut App) {
    app.ae.last_use = Some(std::time::Instant::now());
    presence_tick(app);
}

/// Status changes arrive as events; the thread list (with the server's status tags) is
/// refetched at most this often, as the web app does.
const THREADS_DEBOUNCE: std::time::Duration = std::time::Duration::from_millis(300);

/// A project's state changed (a run, a turn, a worker): refetch the thread list for its new
/// status tag now, or once the debounce window is over.
fn threads_soon(app: &mut App) {
    if app
        .ae
        .threads_fetched
        .is_some_and(|t| t.elapsed() < THREADS_DEBOUNCE)
    {
        app.ae.threads_due = true;
    } else {
        app.ae.threads_fetched = Some(std::time::Instant::now());
        app.ae.threads_due = false;
        refresh_threads(app);
    }
}

/// Once a second: retry the thread list and history after a network error.
pub fn retry_tick(app: &mut App) {
    crate::forms::ae_settings::tick(app);
    crate::aetheris_control::tick(app);
    if app.ae.threads_due {
        threads_soon(app);
    }
    if app
        .ae
        .retry_at
        .is_some_and(|t| std::time::Instant::now() >= t)
    {
        app.ae.retry_at = None;
        refresh_threads(app);
        load_history(app);
    }
}

/// Once a second: send `active:true` every minute while the chat is in use, and `active:false`
/// once when it stops being in use (hidden or idle).
pub fn presence_tick(app: &mut App) {
    if app.ae.client.is_none() || !app.state.ae.paired {
        return;
    }
    let now = std::time::Instant::now();
    // In use: the chat is on screen and the owner is at this machine (typed, clicked or moved
    // the pointer on eDEX recently). Reading without touching anything still counts for
    // PRESENCE_IDLE after the last activity, so a forgotten open panel can't hold the phone's
    // pushes forever.
    // With the compositor's idle watch, any input to any app counts (reading the chat while
    // working in a browser next to it is being at the machine); without it, only input on
    // eDEX's own surfaces does.
    let present = if app.idle_watching {
        !app.session_idle
    } else {
        let recent = app
            .last_activity
            .max(app.ae.last_use.unwrap_or(app.last_activity));
        now.duration_since(recent) < PRESENCE_IDLE
    };
    let in_use = chat_visible(app) && present;
    let due = app
        .ae
        .presence_sent
        .is_none_or(|t| now.duration_since(t) >= PRESENCE_EVERY);
    if in_use && (!app.ae.presence_active || due) {
        app.ae.presence_active = true;
        app.ae.presence_sent = Some(now);
        send_presence(app, true);
    } else if !in_use && app.ae.presence_active {
        app.ae.presence_active = false;
        app.ae.presence_sent = Some(now);
        send_presence(app, false);
    }
}

fn send_presence(app: &App, active: bool) {
    job(app, move |c| {
        match c.presence(active) {
            Ok(p) => {
                tracing::info!(active, hold = p.hold, held = ?p.pushes_held_until, "aetheris presence");
                return Some(AeEvent::Presence(p));
            }
            // Older servers have no presence endpoint: nothing to do.
            Err(aetheris_client::Error::NotFound) => {}
            Err(e) => tracing::warn!("aetheris presence: {e}"),
        }
        None
    });
}

fn events_sender(app: &App) -> Arc<Mutex<channel::Sender<AppEvent>>> {
    app.tx.clone()
}

fn send(tx: &Arc<Mutex<channel::Sender<AppEvent>>>, ev: AeEvent) {
    if let Ok(t) = tx.lock() {
        let _ = t.send(AppEvent::Ae(ev));
    }
}

fn allow_path() -> PathBuf {
    settings::paths::config_dir().join("aetheris-allow.txt")
}

fn audit(line: &str) {
    let path = settings::paths::state_dir().join("aetheris-actions.log");
    let _ = std::fs::create_dir_all(settings::paths::state_dir());
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(
            f,
            "{} {line}",
            chrono::Local::now().format("%Y-%m-%dT%H:%M:%S")
        );
    }
}

/// Start: load the token from the Secret Service (if an instance is configured).
pub fn start(app: &mut App) {
    app.state.ae.show_thinking = app.config.aetheris.show_thinking;
    app.state.ae.show_system = app.config.aetheris.show_system;
    // The wide window opens like the website's workspace: rail and inspector shown.
    app.state.ae.rail_open = true;
    app.state.ae.inspector_open = true;
    app.state.ae.rail_w = app.config.aetheris.rail_width;
    app.state.ae.insp_w = app.config.aetheris.inspector_width;
    app.ae.allow = std::fs::read_to_string(allow_path())
        .map(|s| {
            s.lines()
                .filter(|l| !l.trim().is_empty())
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();
    let url = app.config.aetheris.url.clone();
    if url.is_empty() {
        sync_status(app);
        return;
    }
    app.state.ae.instance = url.clone();
    let tx = events_sender(app);
    // Debug builds only: a test token from the environment (a fake instance, no keyring).
    #[cfg(debug_assertions)]
    if let Ok(tok) = std::env::var("EDEX_TEST_AETHERIS_TOKEN") {
        send(&tx, AeEvent::TokenLoaded(Some(tok)));
        return;
    }
    std::thread::spawn(move || {
        let tok = aetheris_client::secret::load(&url).unwrap_or_else(|e| {
            warn!("aetheris: cannot read the token from the Secret Service: {e:#}");
            None
        });
        send(&tx, AeEvent::TokenLoaded(tok));
    });
}

/// (Re)connect with the current URL and token: request worker, event stream, device channel.
fn connect(app: &mut App) {
    disconnect(app);
    let Some(token) = app.ae.token.clone() else {
        return;
    };
    let client = Arc::new(Client::new(&app.config.aetheris.url, Some(token)));
    app.ae.client = Some(client.clone());
    app.state.ae.paired = true;
    if app.state.ae.thread.is_empty() {
        app.state.ae.thread = "main".into();
    }
    let stop = Arc::new(AtomicBool::new(false));
    app.ae.stop = Some(stop.clone());
    // Request worker.
    let (jtx, jrx) = mpsc::channel::<Job>();
    app.ae.jobs = Some(jtx);
    {
        let c = client.clone();
        let tx = events_sender(app);
        std::thread::Builder::new()
            .name("aetheris-jobs".into())
            .spawn(move || {
                for job in jrx {
                    if let Some(ev) = job(&c) {
                        send(&tx, ev);
                    }
                }
            })
            .ok();
    }
    // Event stream.
    {
        let c = client.clone();
        let tx = events_sender(app);
        let stop = stop.clone();
        let mut since = app.ae.last_event;
        std::thread::Builder::new()
            .name("aetheris-stream".into())
            .spawn(move || {
                let mut backoff = 1u64;
                while !stop.load(Ordering::Relaxed) {
                    send(&tx, AeEvent::Connected(true));
                    let res = c.stream(since, &stop, &mut |e| {
                        if let Some(id) = e.id {
                            since = Some(since.map_or(id, |s| s.max(id)));
                        }
                        send(&tx, AeEvent::Event(e));
                    });
                    match res {
                        Ok(_) => backoff = 1,
                        Err(aetheris_client::Error::Unauthorized) => {
                            send(&tx, AeEvent::Unauthorized);
                            return;
                        }
                        Err(e) => {
                            warn!("aetheris stream: {e}");
                            send(&tx, AeEvent::Connected(false));
                        }
                    }
                    for _ in 0..backoff * 10 {
                        if stop.load(Ordering::Relaxed) {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    backoff = (backoff * 2).min(30);
                }
            })
            .ok();
    }
    // Device channel: notify always; actions and context only when the owner enabled them here.
    {
        let mut caps = vec!["notify"];
        if app.config.aetheris.desktop_actions {
            caps.extend(["exec", "open_url"]);
        }
        if app.config.aetheris.context_requests {
            caps.extend(["screenshot", "clipboard"]);
        }
        if app.config.aetheris.ui_control {
            caps.push("ui");
        }
        let c = client.clone();
        let tx = events_sender(app);
        let stop = stop.clone();
        std::thread::Builder::new()
            .name("aetheris-channel".into())
            .spawn(move || {
                let mut backoff = 2u64;
                while !stop.load(Ordering::Relaxed) {
                    match c.channel(&caps, &stop, &mut |e| send(&tx, AeEvent::Channel(e))) {
                        Ok(()) => backoff = 2,
                        Err(aetheris_client::Error::Unauthorized) => return,
                        Err(e) => warn!("aetheris channel: {e}"),
                    }
                    for _ in 0..backoff * 10 {
                        if stop.load(Ordering::Relaxed) {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    backoff = (backoff * 2).min(60);
                }
            })
            .ok();
    }
    refresh_threads(app);
    load_history(app);
}

fn disconnect(app: &mut App) {
    if let Some(s) = app.ae.stop.take() {
        s.store(true, Ordering::Relaxed);
    }
    app.ae.jobs = None;
    app.ae.client = None;
    app.ae.presence = None;
    app.state.ae.connected = false;
}

pub(crate) fn job(app: &App, f: impl FnOnce(&Client) -> Option<AeEvent> + Send + 'static) {
    if let Some(j) = &app.ae.jobs {
        let _ = j.send(Box::new(f));
    }
}

fn refresh_threads(app: &App) {
    job(app, |c| match c.threads() {
        Ok(t) => Some(AeEvent::Threads(t)),
        Err(e) => Some(AeEvent::Error(format!("threads: {e}"))),
    });
    job(app, |c| {
        let u = c.usage().ok()?;
        if u.get("enabled").and_then(|v| v.as_bool()) != Some(true) {
            return None;
        }
        Some(AeEvent::Usage(u))
    });
}

fn load_history(app: &App) {
    let thread = app.state.ae.thread.clone();
    job(app, move |c| match c.events(&thread, None, 200) {
        Ok((ev, more)) => Some(AeEvent::History(thread, ev, more)),
        Err(e) => Some(AeEvent::Error(format!("history: {e}"))),
    });
}

/// The transcript was scrolled to its top: load the page before the oldest event.
pub fn load_older(app: &mut App) {
    let thread = app.state.ae.thread.clone();
    let Some(ts) = app.ae.states.get_mut(&thread) else {
        return;
    };
    if !ts.more {
        return;
    }
    let Some(before) = ts.oldest_id else { return };
    ts.more = false; // one request at a time; the answer sets it again
    job(app, move |c| match c.events(&thread, Some(before), 200) {
        Ok((ev, more)) => Some(AeEvent::Older(thread, ev, more)),
        Err(e) => {
            tracing::warn!("aetheris older: {e}");
            Some(AeEvent::Older(thread, Vec::new(), true))
        }
    });
}

/// Handle a result from the worker threads.
pub fn on_event(app: &mut App, platform: &mut Platform<AppEvent>, ev: AeEvent) {
    match ev {
        AeEvent::TokenLoaded(tok) => {
            app.ae.token = tok;
            if app.ae.token.is_some() {
                connect(app);
            } else {
                app.state.ae.paired = false;
            }
        }
        AeEvent::Connected(c) => app.state.ae.connected = c,
        AeEvent::Unauthorized => {
            warn!("aetheris: the token was rejected (device removed on the website?)");
            disconnect(app);
            app.state.ae.paired = false;
            app.ae.forget_instance();
            // The approval cards' requests went with the instance: nothing could answer them.
            app.state.approvals.clear();
            if app.state.overlay == Some(OverlayKind::Approval) {
                app.close_overlay(platform);
            }
            rebuild(app);
            let url = app.config.aetheris.url.clone();
            std::thread::spawn(move || {
                let _ = aetheris_client::secret::delete(&url);
            });
            crate::status::push_local_notification(
                app,
                platform,
                "Aetheris",
                "This desktop was unpaired (the token is no longer valid). Pair again in Settings → Aetheris.",
            );
        }
        AeEvent::Paired(res) => match res {
            Ok((token, name, scopes)) => {
                // Pairing while still paired (an aetheris://pair link, or another instance):
                // start clean, as unpairing does. Kept, the stream resumed from the old
                // instance's event id (skipping the new one's events up to it), deduped against
                // its ids and kept its open questions, and a project thread of the old instance
                // stayed open.
                disconnect(app);
                app.ae.forget_instance();
                app.state.ae.thread.clear();
                app.state.approvals.clear();
                app.ae.token = Some(token);
                app.state.settings.status =
                    Some(format!("paired as {name} ({})", scopes.join(", ")));
                connect(app);
                rebuild(app);
            }
            Err(e) => app.state.settings.status = Some(format!("pairing failed: {e}")),
        },
        AeEvent::Threads(threads) => {
            app.ae.retry_backoff_s = 3;
            update_read_marks(&mut app.ae.read_marks, &threads);
            app.ae.raw_threads = threads;
            // main is always there (first), even if the server left it out: indices of the list
            // and the sidebar's rows refer to this one vector.
            if !app.ae.raw_threads.iter().any(|t| t.kind == "main") {
                app.ae.raw_threads.insert(0, main_placeholder());
            }
            let running = app
                .ae
                .raw_threads
                .iter()
                .filter(|t| {
                    t.worker
                        .as_ref()
                        .is_some_and(|w| aetheris_client::tree::is_working(&w.state))
                })
                .count();
            app.state.ae.status_line = format!(
                "{} · {running} working",
                if app.state.ae.connected {
                    "connected"
                } else {
                    "offline"
                }
            );
            if app.state.ae.instance_name.is_empty() {
                app.state.ae.instance_name = "Aetheris".into();
            }
            rebuild(app);
        }
        AeEvent::History(thread, events, more) => {
            app.ae.retry_backoff_s = 3;
            if app.state.ae.status_line.starts_with("offline: retrying")
                || app.state.ae.status_line.starts_with("history:")
            {
                app.state.ae.status_line = "connected".into();
            }
            // Merge into the thread's state (made when it was opened): live events that came
            // while the page was on its way stay, ids dedupe the overlap.
            let ts = app.ae.states.entry(thread.clone()).or_default();
            for e in &events {
                ts.apply(e);
            }
            ts.more = more;
            for e in &events {
                bookkeeping(app, e);
                if let Some(id) = e.id {
                    app.ae.seen.insert(id);
                }
            }
            if app.ae.seen.len() > 50_000 {
                app.ae.seen.clear();
            }
            rebuild(app);
        }
        AeEvent::Older(thread, events, more) => {
            if let Some(ts) = app.ae.states.get_mut(&thread) {
                for e in &events {
                    ts.apply(e);
                }
                ts.more = more;
            }
            rebuild(app);
        }
        AeEvent::Controlled(text, err) => {
            app.state.ae.toast = Some((text, err));
            refresh_threads(app);
        }
        AeEvent::SendFailed(thread, cid) => {
            if let Some(ts) = app.ae.states.get_mut(&thread) {
                ts.mark_failed(&cid);
            }
            rebuild(app);
        }
        AeEvent::Admin(r) => crate::forms::ae_settings::on_result(app, platform, r),
        AeEvent::Event(e) if e.kind == "edex_attached" => {
            let id = str_of(&e.data, "id");
            attached(app, &id);
        }
        AeEvent::Event(e) => {
            if let Some(id) = e.id {
                app.ae.last_event = Some(app.ae.last_event.map_or(id, |s| s.max(id)));
            }
            apply(app, platform, e, true);
        }
        AeEvent::Channel(c) => on_channel(app, platform, c),
        AeEvent::Presence(p) => set_presence(app, p),
        AeEvent::PresenceChecked(p) => {
            app.ae.presence_checking = false;
            // Unreachable or unreadable: show (default-safe), and don't cache anything.
            let hold = match p {
                Some(p) => {
                    let h = p.holds_at(unix_now());
                    set_presence(app, p);
                    h
                }
                None => false,
            };
            for t in std::mem::take(&mut app.ae.held_back) {
                deliver(app, platform, t, hold);
            }
        }
        AeEvent::Control(c) => crate::aetheris_control::on_state(app, c),
        AeEvent::ControlDone(text, err) => crate::aetheris_control::on_done(app, text, err),
        AeEvent::Status(s) => app.state.ae.status_line = s,
        AeEvent::Usage(u) => {
            if let Some(m) = app.ae.raw_threads.iter_mut().find(|t| t.kind == "main") {
                if m.usage.is_none() {
                    m.usage = Some(u);
                }
            }
            rebuild(app);
        }
        AeEvent::Dictated(text) => {
            if !text.is_empty() {
                if !app.state.ae.input.is_empty() {
                    app.state.ae.input.push(' ');
                }
                app.state.ae.input.push_str(&text);
            }
        }
        AeEvent::Error(e) => {
            warn!("aetheris: {e}");
            // A lookup or connection failure at login (network not up yet, DNS still
            // starting) must not stick: try the list and the history again, backing off.
            if (e.starts_with("history:") || e.starts_with("threads:")) && e.contains("network") {
                let b = app.ae.retry_backoff_s.clamp(3, 60);
                app.ae.retry_at =
                    Some(std::time::Instant::now() + std::time::Duration::from_secs(b));
                app.ae.retry_backoff_s = (b * 2).min(60);
                app.state.ae.status_line = format!("offline: retrying in {b} s ({e})");
            } else {
                app.state.ae.status_line = e;
            }
        }
    }
    sync_status(app);
    app.mark_overlay_dirty();
    app.mark_canvas_dirty();
}

fn str_of(v: &serde_json::Value, k: &str) -> String {
    v.get(k)
        .and_then(|x| x.as_str())
        .unwrap_or_default()
        .to_string()
}

/// Apply one event: to its thread's timeline (when loaded) and to notifications (live only).
fn apply(app: &mut App, platform: &mut Platform<AppEvent>, e: Event, live: bool) {
    let at_bottom = app.state.ae.scroll < 1.0 || e.thread != app.state.ae.thread;
    if let Some(ts) = app.ae.states.get_mut(&e.thread) {
        ts.apply(&e);
        // Bounded, but never while the owner reads older pages.
        if at_bottom && e.id.is_some() {
            ts.trim(1500);
        }
    }
    bookkeeping(app, &e);
    if live && e.kind == "reset" {
        resync_states(&mut app.ae.states, &app.state.ae.thread.clone());
        load_history(app);
    }
    if live {
        app.state.ae.last_event = crate::aetheris_view::clock_s(e.ts);
        crate::aetheris_control::on_event(app, &e);
    }
    if live && e.kind == "question_answered" {
        question_answered(app, platform, &str_of(&e.data, "qid"));
    }
    // Notifications once per event id (history and replays overlap).
    let fresh = e.id.is_none_or(|id| app.ae.seen.insert(id));
    if live && fresh {
        notifications(app, platform, &e);
    }
    rebuild(app);
}

/// State that follows every event, replayed or not: the list's previews, worker states, open
/// questions (the bar's "waiting"), and a fresh thread list when the server says so.
fn bookkeeping(app: &mut App, e: &Event) {
    let d = &e.data;
    match e.kind.as_str() {
        "threads_changed" | "reset" | "run_state" | "turn_start" | "turn_end" => threads_soon(app),
        "message" => {
            if let Some(t) = app.ae.raw_threads.iter_mut().find(|t| t.id == e.thread) {
                if t.last_ts.is_none_or(|ts| e.ts >= ts) {
                    t.last_preview = Some(str_of(d, "text"));
                    t.last_ts = Some(e.ts);
                    if e.id.is_some() {
                        t.last_event_id = e.id;
                    }
                }
            }
        }
        "question" => {
            app.ae
                .open_questions
                .insert(str_of(d, "qid"), e.thread.clone());
        }
        "question_answered" => {
            app.ae.open_questions.remove(&str_of(d, "qid"));
        }
        "worker_state" => {
            let state = str_of(d, "state");
            let project = str_of(d, "project");
            for t in &mut app.ae.raw_threads {
                if t.id == e.thread
                    || (!project.is_empty()
                        && t.project
                            .as_deref()
                            .is_some_and(|p| p.eq_ignore_ascii_case(&project)))
                {
                    let w = t.worker.get_or_insert_with(Default::default);
                    w.state = state.clone();
                    let act = str_of(d, "activity");
                    if !act.is_empty() {
                        w.activity = act;
                    }
                }
            }
            threads_soon(app);
        }
        _ => {}
    }
}

/// Desktop notifications for a live event (only while no chat is on screen).
fn notifications(app: &mut App, platform: &mut Platform<AppEvent>, e: &Event) {
    let d = &e.data;
    match e.kind.as_str() {
        // Only Aetheris's own messages in the main conversation notify (workers reach the owner
        // through Aetheris, milestone notes and questions).
        "message" => {
            if str_of(d, "role") == "assistant"
                && e.thread == "main"
                && !chat_in_view(app)
                && !app.store.dnd
            {
                notify(app, platform, &e.thread, &str_of(d, "text"), None);
            }
        }
        // Questions arrive in the project thread and in main: notify once (from main).
        "question" => {
            if e.thread == "main" && !chat_in_view(app) {
                let options: Vec<String> = d
                    .get("options")
                    .and_then(|o| o.as_array())
                    .map(|o| {
                        o.iter()
                            .filter_map(|x| x.as_str().map(String::from))
                            .collect()
                    })
                    .unwrap_or_default();
                let text = format!("{}: {}", str_of(d, "project"), str_of(d, "question"));
                notify(
                    app,
                    platform,
                    "main",
                    &text,
                    Some((str_of(d, "qid"), options)),
                );
            }
        }
        "notice"
            if str_of(d, "source") == "worker_note"
                && str_of(d, "urgency") != "low"
                && !app.store.dnd
                && !chat_in_view(app) =>
        {
            notify(app, platform, &e.thread, &str_of(d, "text"), None);
        }
        _ => {}
    }
}

/// A question was answered (here, in the web app or on the phone): its toast goes. Question toasts
/// never time out, so it used to stay on screen with answer buttons for a question already
/// settled (pressing one sent a second answer).
fn question_answered(app: &mut App, platform: &mut Platform<AppEvent>, qid: &str) {
    if qid.is_empty() {
        return;
    }
    app.ae
        .held_back
        .retain(|t| t.question.as_ref().is_none_or(|(q, _)| q != qid));
    let ids = answer_toasts(&app.store.active, qid);
    if ids.is_empty() {
        return;
    }
    for id in ids {
        app.store.dismiss(id);
    }
    crate::status::sync_toasts(app);
    app.sync_toast_surface(platform);
}

/// The live toasts that offer answers to question `qid`.
fn answer_toasts(active: &[notifications::Notification], qid: &str) -> Vec<u32> {
    let prefix = format!("ae:answer:{qid}:");
    active
        .iter()
        .filter(|n| n.actions.iter().any(|(k, _)| k.starts_with(&prefix)))
        .map(|n| n.id)
        .collect()
}

fn main_placeholder() -> Thread {
    serde_json::from_value(serde_json::json!({"id": "main", "kind": "main", "title": "Aetheris"}))
        .expect("a minimal thread parses")
}

/// Rebuild what the app shows from the protocol state and the owner's toggles.
pub fn rebuild(app: &mut App) {
    use crate::aetheris_view as v;
    let now = v::now();
    let current = app.state.ae.thread.clone();
    // The open thread counts as read.
    if let (Some(marks), Some(t)) = (
        app.ae.read_marks.as_mut(),
        app.ae.raw_threads.iter().find(|t| t.id == current),
    ) {
        if let Some(i) = t.last_event_id {
            let m = marks.entry(current.clone()).or_insert(0);
            *m = (*m).max(i);
        }
    }
    app.ae.toggles.show_thinking = app.state.ae.show_thinking;
    app.ae.toggles.show_system = app.state.ae.show_system;
    let empty = HashMap::new();
    let marks = app.ae.read_marks.as_ref().unwrap_or(&empty);
    let ae = &mut app.state.ae;
    ae.threads = app
        .ae
        .raw_threads
        .iter()
        .map(|t| v::thread_view(t, marks, &current, now))
        .collect();
    ae.rows = match &ae.jump {
        Some(q) => v::jump_rows(&app.ae.raw_threads, q),
        None => v::rows(&app.ae.raw_threads, &app.ae.toggles),
    };
    let th = app.ae.raw_threads.iter().find(|t| t.id == current);
    ae.blocks = match app.ae.states.get(&current) {
        Some(ts) => {
            let mut b = v::blocks(ts, th, &app.ae.toggles, now);
            if ts.more && !b.is_empty() {
                b.insert(0, AeBlock::Hint("Scroll up for older messages".into()));
            }
            b
        }
        None => vec![AeBlock::Hint("Loading…".into())],
    };
    let (qs, imgs) = app
        .ae
        .states
        .get(&current)
        .map(v::inspector_lists)
        .unwrap_or_default();
    ae.inspector.questions = qs;
    ae.inspector.images = imgs;
    ae.inspector.tool = app.ae.toggles.selected.as_ref().and_then(|c| {
        app.ae
            .states
            .get(&current)
            .and_then(|ts| v::tool_detail(ts, c))
    });
    if ae.inspector.tool.is_none() {
        ae.inspector.tool_tab = false;
    }
    ae.counts = aetheris_client::tree::worker_counts(&app.ae.raw_threads);
    ae.status_counts = aetheris_client::tree::status_counts(&app.ae.raw_threads);
    ae.usage = v::usage(&app.ae.raw_threads);
    crate::aetheris_control::rebuild(app);
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn set_presence(app: &mut App, p: aetheris_client::Presence) {
    if app
        .ae
        .presence
        .as_ref()
        .is_none_or(|(old, _)| old.hold != p.hold)
    {
        info!(hold = p.hold, held_until = ?p.held_until, active = ?p.active.iter().map(|a| a.client.as_str()).collect::<Vec<_>>(), "aetheris presence hold");
    }
    app.ae.presence = Some((p, std::time::Instant::now()));
}

/// A desktop notification for an Aetheris message, with answer buttons for questions. Held (kept
/// in the history, no toast) while the owner is using another Aetheris client: a fresh presence
/// answer decides at once, otherwise the server is asked first.
fn notify(
    app: &mut App,
    platform: &mut Platform<AppEvent>,
    thread: &str,
    text: &str,
    question: Option<(String, Vec<String>)>,
) {
    let t = PendingToast {
        thread: thread.to_string(),
        text: text.to_string(),
        question,
    };
    if let Some((p, at)) = &app.ae.presence {
        if at.elapsed() < PRESENCE_FRESH {
            let hold = p.holds_at(unix_now());
            deliver(app, platform, t, hold);
            return;
        }
    }
    let Some(client) = app.ae.client.clone() else {
        deliver(app, platform, t, false);
        return;
    };
    app.ae.held_back.push(t);
    if app.ae.presence_checking {
        return;
    }
    app.ae.presence_checking = true;
    // Its own thread, not the job queue: a long upload must not delay the toast.
    let tx = events_sender(app);
    std::thread::spawn(move || {
        let p = match client.presence_state() {
            Ok(p) => Some(p),
            Err(e) => {
                tracing::warn!("aetheris presence check: {e} (showing the toast)");
                None
            }
        };
        send(&tx, AeEvent::PresenceChecked(p));
    });
}

fn deliver(app: &mut App, platform: &mut Platform<AppEvent>, t: PendingToast, hold: bool) {
    let PendingToast {
        thread,
        text,
        question,
    } = t;
    let thread = thread.as_str();
    let text = text.as_str();
    let mut actions = vec![(format!("ae:open:{thread}"), "Open".to_string())];
    let summary = if question.is_some() {
        "Aetheris asks"
    } else {
        "Aetheris"
    };
    if let Some((qid, options)) = &question {
        for (i, o) in options.iter().enumerate().take(4) {
            actions.push((format!("ae:answer:{qid}:{}", i + 1), o.clone()));
        }
    }
    let id = app.store.local_id(0x7e00_0000);
    let n = notifications::Notification {
        id,
        app: "Aetheris".into(),
        icon: String::new(),
        summary: summary.into(),
        body: text.chars().take(400).collect(),
        actions,
        urgency: if question.is_some() {
            notifications::Urgency::Critical
        } else {
            notifications::Urgency::Normal
        },
        timeout_ms: if question.is_some() { Some(0) } else { None },
        progress: None,
        transient: false,
        resident: false,
        desktop_entry: None,
        image: None,
        created: Instant::now(),
        wall_time: 0,
    };
    if hold {
        info!(
            thread,
            "aetheris toast held: the owner is using another client"
        );
        app.store.push_quiet(n);
    } else {
        app.store.push(n);
    }
    crate::status::sync_toasts(app);
    app.sync_toast_surface(platform);
}

/// A notification button with an `ae:` key was clicked.
pub fn notification_action(app: &mut App, platform: &mut Platform<AppEvent>, key: &str) {
    // Thread ids contain colons themselves ("project:edex-de"): splitting the whole key on ':'
    // made Open on a project thread's notice match nothing, so it did nothing.
    if let Some(thread) = key.strip_prefix("ae:open:") {
        open_thread(app, platform, thread);
        return;
    }
    if let Some((qid, n)) = key
        .strip_prefix("ae:answer:")
        .and_then(|rest| rest.rsplit_once(':'))
    {
        let (qid, n) = (qid.to_string(), n.to_string());
        audit(&format!("answer {qid} = {n} (notification)"));
        job(app, move |c| {
            c.answer(&qid, &n)
                .err()
                .map(|e| AeEvent::Error(format!("answer: {e}")))
        });
    }
}

/// A local notification shaped like an Aetheris reply (for `ipc action aetheris-test-notify`).
pub fn test_notify(app: &mut App, platform: &mut Platform<AppEvent>) {
    notify(
        app,
        platform,
        "main",
        "eDEX self-test: this is how Aetheris replies arrive. Press Open.",
        None,
    );
}

/// The chat is on screen (see [`chat_visible`]). Replies then arrive in the chat only: no toast,
/// sound or badge.
pub fn chat_in_view(app: &App) -> bool {
    // Any visible chat counts: the owner reads it there, a toast on top is noise.
    chat_visible(app)
}

/// Show the chat on `thread`: exactly what SUPER+A does (`edex-de ipc show sidebar-left`), on
/// the Aetheris tab, so a notification's Open lands in the same panel.
pub fn open_thread(app: &mut App, platform: &mut Platform<AppEvent>, thread: &str) {
    if app.state.ae.thread != thread {
        switch_to(app, thread);
    }
    app.state.ae.screen = AeScreen::Thread;
    rebuild(app);
    if let Some(i) = app
        .state
        .look
        .left_sidebar
        .iter()
        .position(|w| w == "aetheris")
    {
        app.state.left_tab = i;
    }
    app.state.ae.editing = true;
    touch(app);
    tracing::info!(thread, "aetheris: open from a notification");
    let _ = crate::ipc_handler::handle(
        app,
        platform,
        ipc::Request::Show {
            target: ipc::Target::SidebarLeft,
        },
    );
}

/// Send the composer text (plus chosen context) to the current thread.
pub fn send_input(app: &mut App) {
    let text = app.state.ae.input.trim().to_string();
    if text.is_empty() && app.ae.pending_ids.is_empty() {
        return;
    }
    // An open question in this thread without options: the text answers it.
    send_text(app, &app.state.ae.thread.clone(), &text);
    app.state.ae.input.clear();
    app.state.ae.pending.clear();
    app.state.ae.scroll = 0.0;
}

/// Where the owner is writing from (Aetheris protocol "Surfaces"): the full app window, or the
/// chat sidebar / classic side panel.
fn surface(app: &App) -> &'static str {
    if app.state.overlay == Some(OverlayKind::AetherisApp) {
        "desktop-app"
    } else {
        "desktop-sidebar"
    }
}

pub fn send_text(app: &mut App, thread: &str, text: &str) {
    let s = surface(app);
    send_text_from(app, thread, text, s);
}

fn send_text_from(app: &mut App, thread: &str, text: &str, surface: &'static str) {
    let attachments = std::mem::take(&mut app.ae.pending_ids);
    let client_id = format!(
        "edex-{}",
        chrono::Local::now().timestamp_nanos_opt().unwrap_or(0)
    );
    // Shown at once (the website's optimistic message), replaced by its echo.
    if let Some(ts) = app.ae.states.get_mut(thread) {
        let names = if surface == "launcher-search" {
            Vec::new()
        } else {
            app.state.ae.pending.clone()
        };
        ts.add_pending(
            text,
            &client_id,
            crate::aetheris_view::now(),
            names
                .into_iter()
                .map(|n| aetheris_client::Attachment {
                    name: n,
                    ..Default::default()
                })
                .collect(),
        );
    }
    // Project threads: the composer's target (the worker, or Aetheris about it).
    let to = (thread.starts_with("project:")
        && app.state.ae.to_aetheris
        && surface != "launcher-search")
        .then_some("aetheris");
    let (thread, text) = (thread.to_string(), text.to_string());
    rebuild(app);
    job(app, move |c| {
        c.send_message(&thread, &text, &client_id, to, &attachments, Some(surface))
            .err()
            .map(|e| {
                tracing::warn!("aetheris send: {e}");
                AeEvent::SendFailed(thread.clone(), client_id.clone())
            })
    });
}

/// The launcher's `?` query: ask in main and show the answer streaming in the sidebar.
pub fn ask(app: &mut App, platform: &mut Platform<AppEvent>, query: &str) {
    if app.ae.client.is_none() {
        crate::status::push_local_notification(
            app,
            platform,
            "Aetheris",
            "Not paired: pair this desktop in Settings → Aetheris.",
        );
        return;
    }
    // The launcher's one-shot question (answered in 1–3 plain sentences).
    send_text_from(app, "main", query, "launcher-search");
    open_thread(app, platform, "main");
}

/// Option `option` of the question block `item`.
pub fn answer_option(app: &mut App, item: usize, option: usize) {
    if let Some(AeBlock::Question { qid, .. }) = app.state.ae.blocks.get(item) {
        answer_qid(app, qid.clone(), option);
    }
}

/// Option `option` (0-based) of question `qid`.
pub fn answer_qid(app: &mut App, qid: String, option: usize) {
    let n = (option + 1).to_string();
    audit(&format!("answer {qid} = {n}"));
    job(app, move |c| {
        c.answer(&qid, &n)
            .err()
            .map(|e| AeEvent::Error(format!("answer: {e}")))
    });
}

pub fn stop_turn(app: &mut App) {
    let thread = app.state.ae.thread.clone();
    // Only a project's worker can be interrupted (the website's `interruptible`).
    if !thread.starts_with("project:") {
        return;
    }
    control(app, &thread, "interrupt");
}

/// A thread control (interrupt, stop, pause, resume, archive, unarchive) with its result in the
/// status bar.
pub fn control(app: &mut App, thread: &str, action: &str) {
    let name = app
        .state
        .ae
        .threads
        .iter()
        .find(|t| t.id == thread)
        .map(|t| t.title.clone())
        .unwrap_or_else(|| thread.to_string());
    let doing = match action {
        "interrupt" => "Interrupting",
        "stop" => "Stopping",
        "pause" => "Pausing",
        "resume" => "Resuming",
        "archive" => "Archiving",
        "unarchive" => "Restoring",
        _ => "Sending",
    };
    app.state.ae.toast = Some((format!("{doing} {name}…"), false));
    let (thread, action) = (thread.to_string(), action.to_string());
    job(app, move |c| match c.control(&thread, &action) {
        Ok(t) => Some(AeEvent::Controlled(
            if t.is_empty() {
                format!("{action}: done")
            } else {
                t
            },
            false,
        )),
        Err(e) => Some(AeEvent::Controlled(format!("{action}: {e}"), true)),
    });
}

/// Make `thread` the open one: per-thread choices reset, its state exists (live events land
/// there while the history loads), the history is fetched.
fn switch_to(app: &mut App, thread: &str) {
    app.state.ae.thread = thread.to_string();
    app.state.ae.scroll = 0.0;
    app.state.ae.to_aetheris = false;
    app.ae.toggles.selected = None;
    app.state.ae.inspector.tool_tab = false;
    app.ae.states.entry(thread.to_string()).or_default();
    // Keep only a few threads in memory.
    if app.ae.states.len() > 12 {
        let keep = thread.to_string();
        app.ae.states.retain(|k, _| *k == keep || k == "main");
    }
    load_history(app);
}

/// Open thread `i` (index into the thread list).
pub fn select_thread(app: &mut App, i: usize) {
    if let Some(t) = app.state.ae.threads.get(i) {
        let id = t.id.clone();
        if id != app.state.ae.thread {
            switch_to(app, &id);
        }
        app.state.ae.screen = AeScreen::Thread;
        rebuild(app);
    }
}

fn capture(target: &str) -> Result<Vec<u8>, String> {
    let cmd = match target {
        "region" => "grim -g \"$(slurp)\" -",
        "window" => "grim -g \"$(hyprctl activewindow -j | jq -r '\"\\(.at[0]),\\(.at[1]) \\(.size[0])x\\(.size[1])\"')\" -",
        _ => "grim -",
    };
    let out = Command::new("sh")
        .args(["-c", cmd])
        .stderr(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() && !out.stdout.is_empty() {
        Ok(out.stdout)
    } else {
        Err("capture failed (cancelled?)".into())
    }
}

fn clipboard_text() -> Result<String, String> {
    let out = Command::new("wl-paste")
        .args(["--no-newline", "--type", "text"])
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        Err("clipboard is empty or not text".into())
    }
}

/// The owner clicked a "share" button: capture now, upload, attach to the next message.
pub fn share(app: &mut App, what: u8) {
    let Some(client) = app.ae.client.clone() else {
        return;
    };
    let label = ["screen", "region", "window", "clipboard"][what.min(3) as usize].to_string();
    let title = app.state.active_window.clone().unwrap_or_default();
    let tx = events_sender(app);
    // The pending list shows the label right away; the id is added when the upload finishes.
    app.state.ae.pending.push(label.clone());
    let pending_ids = Arc::new(Mutex::new(Vec::<String>::new()));
    let ids = pending_ids.clone();
    std::thread::spawn(move || {
        let res = match label.as_str() {
            "clipboard" => clipboard_text().and_then(|t| {
                client
                    .upload(t.into_bytes(), "text/plain", "clipboard.txt")
                    .map_err(|e| e.to_string())
            }),
            target => capture(target).and_then(|png| {
                let name = if target == "window" && !title.is_empty() {
                    format!(
                        "{}.png",
                        title
                            .chars()
                            .filter(|c| c.is_alphanumeric() || *c == ' ')
                            .take(40)
                            .collect::<String>()
                    )
                } else {
                    format!("{target}.png")
                };
                client
                    .upload(png, "image/png", &name)
                    .map_err(|e| e.to_string())
            }),
        };
        match res {
            Ok(att) => {
                audit(&format!("shared {label} as {}", att.id));
                if let Ok(mut v) = ids.lock() {
                    v.push(att.id.clone());
                }
                send(
                    &tx,
                    AeEvent::Status(format!("attached {label}: {}", att.id)),
                );
                send(
                    &tx,
                    AeEvent::Event(Event {
                        id: None,
                        ts: 0.0,
                        thread: "__edex_attached".into(),
                        kind: "edex_attached".into(),
                        turn: None,
                        data: serde_json::json!({"id": att.id}),
                    }),
                );
            }
            Err(e) => send(&tx, AeEvent::Error(format!("share {label}: {e}"))),
        }
    });
    let _ = pending_ids;
}

/// Internal: an attachment finished uploading (see `share`).
pub fn attached(app: &mut App, id: &str) {
    app.ae.pending_ids.push(id.to_string());
}

/// Push-to-talk: first call starts recording, second stops, uploads to `stt` and puts the
/// text in the composer (the owner sends it).
pub fn toggle_dictation(app: &mut App, platform: &mut Platform<AppEvent>) {
    if !app.config.aetheris.dictation {
        crate::status::push_local_notification(
            app,
            platform,
            "Aetheris",
            "Dictation is off (Settings → Aetheris).",
        );
        return;
    }
    if let Some((mut child, path)) = app.ae.recorder.take() {
        let _ = Command::new("kill")
            .args(["-INT", &child.id().to_string()])
            .status();
        let _ = child.wait();
        app.state.ae.recording = false;
        let Some(client) = app.ae.client.clone() else {
            return;
        };
        let tx = events_sender(app);
        std::thread::spawn(move || {
            let audio = std::fs::read(&path).unwrap_or_default();
            let _ = std::fs::remove_file(&path);
            match client.stt(audio, "audio/wav") {
                Ok(text) => send(&tx, AeEvent::Dictated(text)),
                Err(e) => send(&tx, AeEvent::Error(format!("dictation: {e}"))),
            }
        });
        return;
    }
    let path = std::env::temp_dir().join(format!("edex-dictation-{}.wav", std::process::id()));
    match Command::new("pw-record")
        .args(["--rate", "16000", "--channels", "1"])
        .arg(&path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => {
            app.ae.recorder = Some((child, path));
            app.state.ae.recording = true;
        }
        Err(e) => warn!("pw-record: {e}"),
    }
}

// ─── Device channel ─────────────────────────────────────────────────────────────

fn on_channel(app: &mut App, platform: &mut Platform<AppEvent>, ev: ChannelEvent) {
    match ev {
        ChannelEvent::Hello { actions, .. } => {
            info!(?actions, "aetheris device channel open");
        }
        ChannelEvent::Presence(p) => set_presence(app, p),
        ChannelEvent::Cancel { rid } => {
            app.ae.requests.retain(|r| r.rid != rid);
            app.state.approvals.retain(|a| a.rid != rid);
            if app.state.approvals.is_empty() && app.state.overlay == Some(OverlayKind::Approval) {
                app.close_overlay(platform);
            }
        }
        ChannelEvent::Request(r) => {
            audit(&format!(
                "request {} {} {} reason={:?}",
                r.rid, r.action, r.args, r.reason
            ));
            if r.action == "notify" {
                let title = str_of(&r.args, "title");
                let body = str_of(&r.args, "body");
                crate::status::push_local_notification(app, platform, &title, &body);
                post(
                    app,
                    DeviceResult {
                        rid: r.rid,
                        status: "approved".into(),
                        ..Default::default()
                    },
                );
                return;
            }
            if r.action == "ui" {
                ui_request(app, platform, r);
                return;
            }
            let allowed_here = match r.action.as_str() {
                "exec" | "open_url" => app.config.aetheris.desktop_actions,
                "screenshot" | "clipboard" => app.config.aetheris.context_requests,
                _ => false,
            };
            if !allowed_here {
                post(
                    app,
                    DeviceResult {
                        rid: r.rid,
                        status: "denied".into(),
                        error: Some("desktop actions are off on this device".into()),
                        ..Default::default()
                    },
                );
                return;
            }
            let detail = match r.action.as_str() {
                "exec" => str_of(&r.args, "command"),
                "open_url" => {
                    let u = str_of(&r.args, "url");
                    if u.is_empty() {
                        format!("app: {}", str_of(&r.args, "app"))
                    } else {
                        u
                    }
                }
                "screenshot" => format!("{} screenshot", {
                    let t = str_of(&r.args, "target");
                    if t.is_empty() {
                        "screen".to_string()
                    } else {
                        t
                    }
                }),
                _ => "the clipboard text".to_string(),
            };
            // "Always allow" patterns are exact strings, stored on this device only.
            let pattern = format!("{}:{detail}", r.action);
            if app.ae.allow.contains(&pattern) {
                audit(&format!("auto-approved {} by pattern", r.rid));
                run_request(app, r, Some(pattern));
                return;
            }
            app.state.approvals.push(ApprovalView {
                rid: r.rid.clone(),
                action: r.action.clone(),
                detail,
                cwd: str_of(&r.args, "cwd"),
                reason: r.reason.clone(),
            });
            app.ae.requests.push(r);
            app.open_overlay(platform, OverlayKind::Approval);
        }
    }
}

/// `ui` requests: Aetheris drives the eDEX interface with the same commands as `edex-de ipc`
/// (`toggle settings`, `show sidebar-left`, `preset modern`, `state`, `screenshot-scene`, …).
/// Only with the "may control the eDEX interface" opt-in; nothing that runs programs, quits the
/// shell or touches power is accepted. Each one shows an OSD and is audit-logged.
pub fn ui_request(
    app: &mut App,
    platform: &mut Platform<AppEvent>,
    r: aetheris_client::DeviceRequest,
) {
    let deny = |app: &App, rid: String, why: &str| {
        post(
            app,
            DeviceResult {
                rid,
                status: "denied".into(),
                error: Some(why.into()),
                ..Default::default()
            },
        )
    };
    if !app.config.aetheris.ui_control {
        deny(app, r.rid, "interface control is off on this desktop");
        return;
    }
    let command = str_of(&r.args, "command");
    let words: Vec<String> = command.split_whitespace().map(String::from).collect();
    let req = match ipc::proto::parse_args(&words) {
        Ok(req) => req,
        Err(e) => {
            post(
                app,
                DeviceResult {
                    rid: r.rid,
                    status: "error".into(),
                    error: Some(format!("not an eDEX command: {e}")),
                    ..Default::default()
                },
            );
            return;
        }
    };
    if !ui_command_allowed(&req) {
        deny(app, r.rid, "that command is not available to Aetheris");
        return;
    }
    audit(&format!("ui {} `{command}`", r.rid));
    let resp = crate::ipc_handler::handle(app, platform, req);
    let label = format!("AETHERIS: {command}");
    crate::ipc_handler::show_osd(app, platform, &label, -1.0, false);
    post(
        app,
        DeviceResult {
            rid: r.rid,
            status: if resp.ok { "approved" } else { "error" }.into(),
            output: Some(serde_json::to_string(&resp).unwrap_or_default()),
            error: resp.error.clone(),
            ..Default::default()
        },
    );
}

/// Interface commands only: overlays, focus, looks, themes, reading state. No programs, power,
/// quitting or installer actions.
pub fn ui_command_allowed(req: &ipc::proto::Request) -> bool {
    use ipc::proto::Request as R;
    match req {
        R::Ping | R::Toggle { .. } | R::Show { .. } | R::Hide { .. } | R::Focus { .. } => true,
        R::Theme { .. } | R::Preset { .. } | R::State | R::ScreenshotScene | R::Notify { .. } => {
            true
        }
        R::Audio { .. } | R::Brightness { .. } | R::Reload => true,
        R::Action { name } => matches!(
            name.as_str(),
            "side-panels"
                | "keyboard"
                | "new-tab"
                | "next-preset"
                | "aetheris"
                | "clipboard"
                | "emoji"
        ),
        R::Files { .. } | R::Quit => false,
    }
}

fn post(app: &App, r: DeviceResult) {
    audit(&format!("result {} {}", r.rid, r.status));
    job(app, move |c| {
        c.post_result(&r)
            .err()
            .map(|e| AeEvent::Error(format!("result: {e}")))
    });
}

/// Approval card button: 0 approve once, 1 deny, 2 always allow.
pub fn decide(app: &mut App, platform: &mut Platform<AppEvent>, choice: u8) {
    if app.state.approvals.is_empty() {
        app.close_overlay(platform);
        return;
    }
    let view = app.state.approvals.remove(0);
    let Some(pos) = app.ae.requests.iter().position(|r| r.rid == view.rid) else {
        // Its request is gone (unpaired since): the card goes, and the card closes with the last.
        if app.state.approvals.is_empty() {
            app.close_overlay(platform);
        }
        return;
    };
    let req = app.ae.requests.remove(pos);
    match choice {
        1 => post(
            app,
            DeviceResult {
                rid: req.rid,
                status: "denied".into(),
                ..Default::default()
            },
        ),
        _ => {
            let pattern = (choice == 2).then(|| format!("{}:{}", req.action, view.detail));
            if let Some(p) = &pattern {
                app.ae.allow.push(p.clone());
                let _ = std::fs::write(allow_path(), app.ae.allow.join("\n") + "\n");
            }
            run_request(app, req, pattern);
        }
    }
    if app.state.approvals.is_empty() {
        app.close_overlay(platform);
    }
}

fn run_request(app: &App, r: aetheris_client::DeviceRequest, pattern: Option<String>) {
    let Some(client) = app.ae.client.clone() else {
        return;
    };
    let via_hypr = app.hypr.is_some();
    std::thread::spawn(move || {
        let mut res = DeviceResult {
            rid: r.rid.clone(),
            status: "approved".into(),
            pattern,
            ..Default::default()
        };
        match r.action.as_str() {
            "exec" => {
                let cmd = str_of(&r.args, "command");
                let cwd = str_of(&r.args, "cwd");
                let mut c = Command::new("sh");
                c.args(["-c", &cmd]).stdin(Stdio::null());
                if !cwd.is_empty() {
                    c.current_dir(shell_path(&cwd));
                }
                match run_with_timeout(c, Duration::from_secs(r.timeout.clamp(5, 1800))) {
                    Ok((out, err, code)) => {
                        res.output = Some(out);
                        res.stderr = Some(err);
                        res.exit_code = Some(code);
                    }
                    Err(e) => {
                        res.status = "error".into();
                        res.error = Some(e);
                    }
                }
            }
            "open_url" => {
                let url = str_of(&r.args, "url");
                let target = if url.is_empty() {
                    str_of(&r.args, "app")
                } else {
                    url
                };
                let cmd = if target.contains("://") {
                    format!("xdg-open {}", launcher::desktop::shell_quote(&target))
                } else {
                    format!(
                        "gtk-launch {0} || {0}",
                        launcher::desktop::shell_quote(&target)
                    )
                };
                if let Err(e) = launcher::runner::spawn_detached(&cmd, via_hypr) {
                    res.status = "error".into();
                    res.error = Some(e.to_string());
                }
            }
            "screenshot" => {
                let target = str_of(&r.args, "target");
                match capture(if target.is_empty() { "screen" } else { &target }).and_then(|png| {
                    client
                        .upload(png, "image/png", "screenshot.png")
                        .map_err(|e| e.to_string())
                }) {
                    Ok(att) => res.attachment = Some(att.id),
                    Err(e) => {
                        res.status = "error".into();
                        res.error = Some(e);
                    }
                }
            }
            "clipboard" => match clipboard_text() {
                Ok(t) => res.text = Some(t),
                Err(e) => {
                    res.status = "error".into();
                    res.error = Some(e);
                }
            },
            other => {
                res.status = "error".into();
                res.error = Some(format!("unsupported action {other}"));
            }
        }
        audit(&format!(
            "ran {} {} -> {} exit={:?}",
            r.rid, r.action, res.status, res.exit_code
        ));
        if let Err(e) = client.post_result(&res) {
            warn!("aetheris result {}: {e}", r.rid);
        }
    });
}

fn shell_path(p: &str) -> PathBuf {
    match p.strip_prefix("~/") {
        Some(rest) => std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default()
            .join(rest),
        None => PathBuf::from(p),
    }
}

/// Run a command with a timeout; output capped at 200,000 characters per stream.
fn run_with_timeout(mut c: Command, timeout: Duration) -> Result<(String, String, i32), String> {
    let mut child = c
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut out = child.stdout.take();
    let mut err = child.stderr.take();
    let ot = std::thread::spawn(move || {
        let mut s = Vec::new();
        if let Some(o) = out.as_mut() {
            let _ = std::io::Read::read_to_end(o, &mut s);
        }
        s
    });
    let et = std::thread::spawn(move || {
        let mut s = Vec::new();
        if let Some(e) = err.as_mut() {
            let _ = std::io::Read::read_to_end(e, &mut s);
        }
        s
    });
    let start = Instant::now();
    let code = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st.code().unwrap_or(-1),
            Ok(None) if start.elapsed() > timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("timed out after {} s", timeout.as_secs()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(e.to_string()),
        }
    };
    let cap = |v: Vec<u8>| {
        String::from_utf8_lossy(&v)
            .chars()
            .take(200_000)
            .collect::<String>()
    };
    Ok((
        cap(ot.join().unwrap_or_default()),
        cap(et.join().unwrap_or_default()),
        code,
    ))
}

// ─── Pairing ────────────────────────────────────────────────────────────────────

/// Pair with `url` and `code`; the token goes to the Secret Service.
pub fn pair(app: &mut App, url: &str, code: &str) {
    let url = match aetheris_client::normalise_url(url) {
        Ok(u) => u,
        Err(e) => {
            app.state.settings.status = Some(format!("bad URL: {e}"));
            return;
        }
    };
    app.config.aetheris.url = url.clone();
    app.state.ae.instance = url.clone();
    app.state.settings.status = Some("pairing…".into());
    let code = code.trim().to_string();
    let name = app.state.hostname.clone();
    let tx = events_sender(app);
    std::thread::spawn(move || {
        let c = Client::new(&url, None);
        let res = c
            .instance()
            .map_err(|e| format!("{url} does not answer as an Aetheris instance: {e}"))
            .and_then(|_| c.pair(&code, &name).map_err(|e| e.to_string()))
            .and_then(|p| {
                aetheris_client::secret::store(&url, &p.token)
                    .map_err(|e| format!("cannot store the token in the Secret Service: {e:#}"))?;
                Ok((p.token, p.device.name, p.device.scopes))
            });
        send(&tx, AeEvent::Paired(res));
    });
}

/// Forget the token here (the owner removes the device on the website to revoke it).
pub fn unpair(app: &mut App) {
    disconnect(app);
    let url = app.config.aetheris.url.clone();
    app.ae.forget_instance();
    app.state.ae = Default::default();
    app.state.approvals.clear();
    std::thread::spawn(move || {
        let _ = aetheris_client::secret::delete(&url);
    });
    app.state.settings.status = Some(
        "Forgotten here. Remove the device in the web app's Settings → Devices to revoke it."
            .into(),
    );
    sync_status(app);
}

/// Re-read the always-allow rules (after the settings cleared them).
pub fn reload_allow(app: &mut App) {
    app.ae.allow = std::fs::read_to_string(allow_path())
        .map(|s| {
            s.lines()
                .filter(|l| !l.trim().is_empty())
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();
}

/// Reconnect after the device-action settings changed (caps are sent when the channel opens).
pub fn reconnect(app: &mut App) {
    if app.ae.token.is_some() {
        connect(app);
    }
}

/// Bar dot state.
pub fn sync_status(app: &mut App) {
    let ae = &app.state.ae;
    app.state.aetheris = if !ae.paired {
        AetherisStatus::Unpaired
    } else if !ae.connected {
        AetherisStatus::Offline
    } else if !app.ae.open_questions.is_empty() {
        AetherisStatus::Waiting
    } else if ae
        .blocks
        .iter()
        .any(|b| matches!(b, AeBlock::Spinner { .. }))
        || ae.threads.iter().any(|t| t.state == "running")
    {
        AetherisStatus::Working
    } else {
        AetherisStatus::Idle
    };
}

/// `aetheris://pair?server=…&code=…` links.
pub fn handle_link(app: &mut App, link: &str) -> Result<(), String> {
    let (server, code) = aetheris_client::parse_pair_link(link)
        .ok_or("not an aetheris://pair link with server and code")?;
    pair(app, &server, &code);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_commands_are_limited_to_the_interface() {
        let ok = |s: &str| {
            let w: Vec<String> = s.split_whitespace().map(String::from).collect();
            ui_command_allowed(&ipc::proto::parse_args(&w).unwrap())
        };
        assert!(ok("toggle settings") && ok("preset modern") && ok("state"));
        assert!(!ok("quit") && !ok("action install") && !ok("action lid-close") && !ok("files /"));
    }

    fn thread(id: &str, last: Option<u64>) -> Thread {
        serde_json::from_value(serde_json::json!({
            "id": id, "kind": "project", "title": id, "last": {"event_id": last}
        }))
        .unwrap()
    }

    #[test]
    fn unpairing_forgets_the_instance_but_not_local_settings() {
        let mut ae = AeState {
            token: Some("t".into()),
            last_event: Some(42),
            allow: vec!["exec".into()],
            ..Default::default()
        };
        ae.open_questions.insert("q1".into(), "main".into());
        ae.seen.insert(7);
        ae.forget_instance();
        assert!(ae.token.is_none() && ae.last_event.is_none());
        assert!(ae.open_questions.is_empty() && ae.seen.is_empty());
        assert_eq!(ae.allow, vec!["exec".to_string()]);
    }

    #[test]
    fn threads_without_history_or_new_later_get_unread_marks() {
        let mut marks = None;
        update_read_marks(&mut marks, &[thread("a", Some(10)), thread("b", None)]);
        let m = marks.as_ref().unwrap();
        // The first list is all read; an empty thread starts at 0 (its first message is unread).
        assert_eq!((m["a"], m["b"]), (10, 0));
        update_read_marks(
            &mut marks,
            &[
                thread("a", Some(12)),
                thread("b", Some(3)),
                thread("c", Some(5)),
            ],
        );
        let m = marks.as_ref().unwrap();
        // Existing marks stay; a thread created since starts unread.
        assert_eq!((m["a"], m["b"], m["c"]), (10, 0, 0));
    }

    #[test]
    fn a_stream_reset_drops_cached_timelines_but_keeps_messages_on_their_way() {
        let ev = |id: u64, thread: &str| Event {
            id: Some(id),
            ts: id as f64,
            thread: thread.into(),
            kind: "message".into(),
            turn: None,
            data: serde_json::json!({"role": "user", "text": "hi"}),
        };
        let mut states = HashMap::new();
        let mut cur = ThreadState::new();
        cur.apply(&ev(1, "main"));
        cur.add_pending("on its way", "edex-1", 2.0, Vec::new());
        states.insert("main".to_string(), cur);
        let mut other = ThreadState::new();
        other.apply(&ev(2, "project:x"));
        states.insert("project:x".to_string(), other);
        resync_states(&mut states, "main");
        assert_eq!(states.len(), 1);
        let ts = &states["main"];
        assert!(ts.seen.is_empty() && ts.oldest_id.is_none() && ts.more);
        assert_eq!(ts.items.len(), 1);
        assert!(matches!(&ts.items[0],
            aetheris_client::timeline::Item::Message(m) if m.pending && m.text == "on its way"));
        // The reloaded history fills it again (nothing deduped away).
        let mut ts = states.remove("main").unwrap();
        ts.apply(&ev(1, "main"));
        assert_eq!(ts.items.len(), 2);
    }

    #[test]
    fn an_answered_question_finds_only_its_own_toasts() {
        let toast = |id: u32, keys: &[&str]| notifications::Notification {
            id,
            app: "Aetheris".into(),
            icon: String::new(),
            summary: String::new(),
            body: String::new(),
            actions: keys.iter().map(|k| (k.to_string(), "x".into())).collect(),
            urgency: notifications::Urgency::Critical,
            timeout_ms: Some(0),
            progress: None,
            transient: false,
            resident: false,
            desktop_entry: None,
            image: None,
            created: Instant::now(),
            wall_time: 0,
        };
        let active = vec![
            toast(1, &["ae:open:main", "ae:answer:q1:1", "ae:answer:q1:2"]),
            toast(2, &["ae:open:main", "ae:answer:q10:1"]),
            toast(3, &["ae:open:main"]),
        ];
        assert_eq!(answer_toasts(&active, "q1"), vec![1]);
        assert_eq!(answer_toasts(&active, "q10"), vec![2]);
        assert!(answer_toasts(&active, "q2").is_empty());
    }

    #[test]
    fn exec_timeout_and_output() {
        let mut c = Command::new("sh");
        c.args(["-c", "echo hi; echo oops >&2; exit 3"]);
        let (o, e, code) = run_with_timeout(c, Duration::from_secs(5)).unwrap();
        assert_eq!((o.trim(), e.trim(), code), ("hi", "oops", 3));
        let mut c = Command::new("sh");
        c.args(["-c", "sleep 5"]);
        assert!(run_with_timeout(c, Duration::from_millis(200)).is_err());
    }
}
