//! The complete model the shell renders from.

use std::time::Instant;

use crate::{
    boot::BootAnimation,
    filesystem::FilesystemPanel,
    form::{Form, FormState},
    keyboard::KeyboardState,
    layout::{LayoutConfig, Metrics},
    terminal_model::{TabInfo, TerminalFrame},
    theme::Theme,
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DiskDisplay {
    pub mount: String,
    /// Drive name and short model ("nvme1n1 KINGSTON"), for drives with nothing mounted.
    pub drive: String,
    pub mounted: bool,
    pub used_pct: f32,
    pub used_str: String,
    pub total_str: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GpuDisplay {
    pub name: String,
    /// Memory is the integrated GPU's carve-out plus shared system memory (GTT).
    pub shared_memory: bool,
    pub busy_pct: Option<f32>,
    pub vram_used_bytes: Option<u64>,
    pub vram_total_bytes: Option<u64>,
    pub temp_c: Option<f32>,
    pub power_w: Option<f32>,
    pub clock_mhz: Option<u32>,
    /// The shell (and, with the default session GPU order, Hyprland) renders on this card.
    pub shell: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProcDisplay {
    pub pid: u32,
    pub name: String,
    pub cpu_pct: f32,
    pub mem_str: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SysInfo {
    pub cpu_cores: Vec<f32>,
    pub cpu_model: String,
    pub cpu_freq_mhz: u64,
    pub cpu_temp_c: Option<f32>,
    pub load_avg: [f32; 3],
    pub uptime_secs: u64,
    pub kernel: String,
    pub ram_used_kb: u64,
    pub ram_total_kb: u64,
    pub ram_cached_kb: u64,
    pub gpus: Vec<GpuDisplay>,
    /// Temperature sensors (label, °C), hottest first.
    pub temps: Vec<(String, f32)>,
    pub swap_used_kb: u64,
    pub swap_total_kb: u64,
    pub net_tx_history: Vec<f32>,
    pub net_rx_history: Vec<f32>,
    pub net_tx_kbps: f32,
    pub net_rx_kbps: f32,
    pub net_iface: String,
    pub net_ip: String,
    pub disks: Vec<DiskDisplay>,
    pub processes: Vec<ProcDisplay>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StatusInfo {
    pub volume: Option<u8>,
    pub muted: bool,
    pub mic_muted: bool,
    pub battery_pct: Option<u8>,
    pub battery_charging: bool,
    pub tor_mode: String,
    pub tor_active: bool,
    pub tailscale_active: bool,
    pub vpn_active: bool,
    pub wireguard_active: bool,
    pub fprintd_active: bool,
    pub mic_active: bool,
    pub camera_active: bool,
    pub wifi_ssid: Option<String>,
    pub ethernet: bool,
    pub bluetooth_on: bool,
    pub bluetooth_connected: usize,
    pub unread_notifications: usize,
    pub dnd: bool,
    pub brightness: Option<u8>,
    pub wifi_on: bool,
    pub airplane: bool,
    pub night_light: bool,
    pub idle_inhibit: bool,
    /// power-saver | balanced | performance (empty when power-profiles-daemon is missing).
    pub power_profile: String,
    pub recording: bool,
}

/// The active media player (MPRIS).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MediaView {
    pub player: String,
    pub title: String,
    pub artist: String,
    pub playing: bool,
    /// Position and length in seconds, when known.
    pub position: Option<f64>,
    pub length: Option<f64>,
    /// Key into `ShellState::icons` of the album art, when there is one.
    pub art: Option<String>,
    /// What the player supports (MPRIS `CanGoPrevious` / `CanGoNext` / `CanPlay` or
    /// `CanPause`); unsupported buttons are drawn dimmed and not clickable.
    pub can_prev: bool,
    pub can_next: bool,
    /// Play when paused (`CanPlay`), pause when playing (`CanPause`).
    pub can_toggle: bool,
    /// A phone media session (its id) rather than a laptop player: the controls go to the phone.
    pub phone: Option<String>,
}

/// A status notifier (tray) item.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrayView {
    pub id: String,
    pub title: String,
    pub needs_attention: bool,
    /// Idle item: not on the bar, only in the overflow list.
    pub passive: bool,
    /// Key into `ShellState::icons`, when an icon is loaded.
    pub icon: Option<String>,
}

/// One card in the look-preset gallery.
#[derive(Clone, Debug, PartialEq)]
pub struct GalleryItem {
    pub id: String,
    pub name: String,
    pub description: String,
    pub active: bool,
    pub image: Option<std::sync::Arc<crate::scene::ImageData>>,
}

/// Workspace overview (SUPER+Tab).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OverviewView {
    pub workspaces: Vec<OverviewWorkspace>,
    /// Width / height of the primary monitor.
    pub aspect: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OverviewWorkspace {
    pub id: i32,
    pub active: bool,
    pub windows: Vec<OverviewWindow>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OverviewWindow {
    pub address: String,
    pub class: String,
    pub title: String,
    /// Position and size as fractions of the monitor (0..1).
    pub rect: [f32; 4],
    pub focused: bool,
    /// Key into `ShellState::icons`.
    pub icon: Option<String>,
}

/// One dock entry: a pinned app and/or its running windows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DockItemView {
    /// Desktop entry id (pinned or matched) or the window class.
    pub id: String,
    pub name: String,
    /// Key into `ShellState::icons`.
    pub icon: Option<String>,
    pub pinned: bool,
    /// Window addresses of this app.
    pub windows: Vec<String>,
    pub focused: bool,
}

/// An open tray (dbusmenu) menu level.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrayMenuView {
    pub title: String,
    /// Tray item index the menu belongs to (for placement under the bar icon).
    pub item: usize,
    pub rows: Vec<TrayMenuRow>,
    /// A parent level exists (a "‹ back" row is shown).
    pub nested: bool,
    /// Drop down under this bar point (centre x, top y) instead of the bar's right end.
    pub anchor: Option<(f32, f32)>,
    /// The rows are tray items (the bar's overflow list), not a dbusmenu.
    pub overflow: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrayMenuRow {
    pub id: i32,
    pub label: String,
    pub enabled: bool,
    pub separator: bool,
    /// Some(state) for check/radio items.
    pub toggle: Option<bool>,
    pub submenu: bool,
}

/// The Aetheris app (left sidebar, classic panel tab and the full window): the same structure as
/// the Aetheris web app. The app (edex-de) builds every field from the protocol; the renderer only
/// lays it out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AetherisView {
    pub paired: bool,
    pub connected: bool,
    pub instance: String,
    /// The instance's name for the status bar ("Aetheris").
    pub instance_name: String,
    /// Every thread the server lists (main, projects, group rooms, archived ones).
    pub threads: Vec<AeThreadView>,
    /// The sidebar, in order (see `aetheris_client::tree::rail_rows`).
    pub rows: Vec<AeRow>,
    /// Current thread id (`main`, `project:<key>`, `group:<gid>`).
    pub thread: String,
    /// The open thread's transcript.
    pub blocks: Vec<AeBlock>,
    pub show_thinking: bool,
    /// Show background `system` inputs and their turns (hidden by default: they bury replies).
    pub show_system: bool,
    pub input: String,
    pub editing: bool,
    /// Caret and selection anchor in `input` (char indices).
    pub caret: usize,
    pub anchor: Option<usize>,
    /// Context the owner chose to attach to the next message (labels).
    pub pending: Vec<String>,
    /// Pixels scrolled up from the bottom of the transcript.
    pub scroll: f32,
    /// The largest useful `scroll`, as of the last layout (set by the renderer).
    pub scroll_max: std::cell::Cell<f32>,
    /// Per transcript block, as of the last layout (renderer): the distance from the bottom of
    /// the content to the block's bottom, and its height; with the transcript's height.
    pub block_spans: std::cell::RefCell<Vec<(f32, f32)>>,
    pub transcript_h: std::cell::Cell<f32>,
    /// Rows scrolled in the sidebar list, and its largest useful value (renderer).
    pub rail_scroll: f32,
    pub rail_scroll_max: std::cell::Cell<f32>,
    pub status_line: String,
    /// The weekly usage (from `main`), when the instance paces it.
    pub usage: Option<AeUsage>,
    pub usage_open: bool,
    pub recording: bool,
    /// Narrow layouts (the sidebar): which screen shows.
    pub screen: AeScreen,
    /// Wide layout: the left rail and the inspector are shown.
    pub rail_open: bool,
    pub inspector_open: bool,
    /// Wide layout: the dragged rail and inspector widths (logical px; `None`: the default).
    pub rail_w: Option<f32>,
    pub insp_w: Option<f32>,
    /// The column drag handle under the pointer, and the one being dragged (`AeHit::Splitter`).
    pub split_hover: Option<u8>,
    pub split_drag: Option<u8>,
    /// The wide layout's width and its rail and inspector widths, as of the last layout (set by
    /// the renderer; a drag clamps against them).
    pub wide_cols: std::cell::Cell<(f32, f32, f32)>,
    /// The inspector's tab and what it shows.
    pub inspector: AeInspector,
    /// Project threads: the composer writes to Aetheris (`true`) instead of the worker.
    pub to_aetheris: bool,
    /// Status bar counts: running, background, idle, other, open questions.
    pub counts: (usize, usize, usize, usize, u32),
    /// The web app's status-bar groups (word, count, tone), from the servers' status tags; empty
    /// on an older server (`counts` is shown then).
    pub status_counts: Vec<(String, usize, String)>,
    /// "05:54:05 PM" of the newest live event.
    pub last_event: String,
    /// A short result line in the status bar ("Interrupting edex-de…"), and whether it is an error.
    pub toast: Option<(String, bool)>,
    /// The Aetheris settings screen (the website's Settings), rendered as a form.
    pub settings: TabbedForms,
    /// "Jump to…" (the website's Ctrl+K picker): the query while it is open; the list shows the
    /// matching threads.
    pub jump: Option<String>,
    /// The owner's controls over Aetheris (`GET control`); `None` while the backend has none.
    pub control: Option<AeControl>,
    /// The confirmation shown before a destructive control.
    pub confirm: Option<AeConfirm>,
}

/// The owner's controls over Aetheris itself, as the web app's inspector shows them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AeControl {
    /// On hold: "Aetheris is on hold — <reason>", and who put it on hold.
    pub held: bool,
    pub hold_text: String,
    pub hold_reason: String,
    pub hold_by: String,
    /// Aetheris is in a turn, and what it is doing.
    pub busy: bool,
    pub activity: String,
    /// "3 messages waiting" while messages wait for Aetheris ("Read now" answers them at once).
    pub waiting: Option<String>,
    /// Running agents (titles, from the thread list) and the live count (the larger of that list
    /// and the server's count), and the cap.
    pub agents: Vec<String>,
    pub live: u32,
    pub cap: u32,
    /// A control request in flight (`hold:stop`, `hold:resume`, `stop-agents`, `read-now`): its
    /// buttons are disabled meanwhile.
    pub working: Option<String>,
}

/// The confirmation before a destructive control: what it does and its wording.
#[derive(Clone, Debug, PartialEq)]
pub struct AeConfirm {
    pub kind: AeConfirmKind,
    pub title: String,
    pub body: String,
    /// Names listed under the body (the agents "Stop all agents" ends).
    pub list: Vec<String>,
    /// The confirm button's label.
    pub yes: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum AeConfirmKind {
    /// "Stop all agents".
    StopAll,
    /// A project thread's "Stop" (hard-kills its worker): the thread id.
    StopAgent(String),
}

/// Which screen a narrow Aetheris layout shows (the web app's phone layout).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AeScreen {
    /// The thread list (tree).
    List,
    /// One conversation.
    #[default]
    Thread,
    /// Settings.
    Settings,
}

/// The weekly usage widget ("week 57% · resets Sun 7:00 AM").
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AeUsage {
    /// 0..=1 used and the pace mark.
    pub used: f32,
    pub pace: f32,
    pub label: String,
    /// The panel's lines (what is paced, the priorities, the reset).
    pub lines: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AeThreadView {
    pub id: String,
    /// `main`, `project` or `group`.
    pub kind: String,
    /// "Aetheris" for main.
    pub title: String,
    /// Badge state: "running", "background", "idle", "suspended", "paused", "archived", "none", or
    /// "" (main).
    pub state: String,
    /// The badge word ("waiting" for background).
    pub state_word: String,
    pub pending_questions: u32,
    /// The row's second line: the worker's status while it works, else the newest preview.
    pub line: String,
    /// `line` is a working status (drawn in the accent colour).
    pub line_live: bool,
    /// "now", "3m", "1h".
    pub ago: String,
    pub unread: bool,
    pub archived: bool,
    pub paused: bool,
    /// Inspector facts (projects): (key, value) pairs as the website lists them.
    pub facts: Vec<(String, String)>,
    /// What the worker is doing (one line), when it says.
    pub activity: String,
    pub has_worker: bool,
    /// The server's status tag (projects): its label (drawn uppercase), tone (`ok`, `info`,
    /// `warn`, `muted`, `danger`: fixed colours, never themed), kind and detail (on a click).
    /// Empty label: an older server, the badge from `state` is drawn instead.
    pub tag: String,
    pub tag_tone: String,
    pub tag_kind: String,
    pub tag_detail: String,
    /// "shared with Andrew" (projects shared with guests), or empty.
    pub shared: String,
}

impl AeThreadView {
    pub fn is_main(&self) -> bool {
        self.kind == "main"
    }
}

/// One row of the sidebar list.
#[derive(Clone, Debug, PartialEq)]
pub enum AeRow {
    Label(String),
    Group {
        gid: String,
        name: String,
        depth: usize,
        collapsed: bool,
    },
    /// A thread (index into `threads`) at `depth`.
    Thread {
        index: usize,
        depth: usize,
    },
    /// A group's agent without a thread yet ("not set up yet").
    Missing {
        project: String,
        depth: usize,
    },
    Archived {
        count: usize,
        open: bool,
    },
}

/// One block of a transcript, oldest first. Toggles are kept by the app and folded in here.
#[derive(Clone, Debug, PartialEq)]
pub enum AeBlock {
    /// The owner's message (or, in a room, a guest's: `sender` set).
    User {
        text: String,
        time: String,
        pending: bool,
        failed: bool,
        sender: Option<String>,
        attachments: Vec<String>,
        /// "Seen": the newest of the owner's messages that a turn answered.
        seen: bool,
    },
    /// Aetheris, a worker or an agent wrote this (`who` is the label, e.g. "AETHERIS", "edex-de").
    Said {
        who: String,
        time: String,
        text: String,
        attachments: Vec<String>,
        streaming: bool,
    },
    /// A background `system` input (shown with "show system messages").
    System {
        text: String,
        time: String,
    },
    /// A finished turn's summary line: collapsed ("▸ Thought for 12 s, ran 3 tool calls · 05:50 PM")
    /// or, expanded, its foot ("✓ Ran 5 tool calls · 36 s · $0.00 · 05:50 PM · collapse").
    TurnLine {
        turn: String,
        summary: String,
        /// The expanded foot's extra text (duration, cost, time) and mark (✓ ■ ✗).
        foot: String,
        mark: String,
        time: String,
        expanded: bool,
        failed: bool,
        has_steps: bool,
    },
    /// A tool call: `Name(arg)` and its first output lines.
    Tool {
        turn: String,
        call_id: String,
        name: String,
        arg: String,
        /// `ok`, `error`, `running`, `lost`.
        state: String,
        preview: Vec<String>,
        more: usize,
        depth: usize,
        selected: bool,
    },
    /// A thinking block ("✻ Thought for 4 s"), open or not; `live` while it streams.
    Thinking {
        key: String,
        title: String,
        text: String,
        open: bool,
        live: bool,
    },
    /// The running turn's spinner: "✳ Pondering… (15 s · 3 tool calls · Aetheris)".
    Spinner {
        turn: String,
        /// Unix seconds the turn started and its newest event.
        since: f64,
        last_ts: f64,
        open_tool: bool,
        steps: u64,
        label: String,
        activity: String,
    },
    Question {
        qid: String,
        head: String,
        text: String,
        options: Vec<String>,
        answer: Option<String>,
    },
    Notice {
        text: String,
        level: String,
    },
    /// A quiet line (the background footer, "Loading older…", "No messages yet").
    Hint(String),
}

/// The wide layout's right panel.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AeInspector {
    /// Showing the selected tool call (else the thread).
    pub tool_tab: bool,
    pub tool: Option<AeToolDetail>,
    /// Open questions of the thread: (qid, text, options).
    pub questions: Vec<(String, String, Vec<String>)>,
    /// Images in the thread: names.
    pub images: Vec<String>,
    pub scroll: f32,
}

/// The selected tool call in full.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AeToolDetail {
    pub call_id: String,
    pub name: String,
    pub state: String,
    /// (key, value) facts: kind, started, call id.
    pub facts: Vec<(String, String)>,
    /// `$ command` or the JSON input.
    pub input: String,
    pub output: String,
    pub is_error: bool,
}

/// A request from Aetheris to act on this desktop, waiting for the owner.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ApprovalView {
    pub rid: String,
    pub action: String,
    /// The command, URL or app, shown in full.
    pub detail: String,
    pub cwd: String,
    pub reason: String,
}

/// Aetheris connection state for the bar dot and the left sidebar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AetherisStatus {
    /// Not paired.
    #[default]
    Unpaired,
    Offline,
    Idle,
    Working,
    /// A question is waiting for an answer.
    Waiting,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WorkspaceInfo {
    pub id: i32,
    pub name: String,
    pub active: bool,
    pub windows: u32,
}

/// An application window shown as a tab in the centre panel.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WindowTab {
    pub address: String,
    pub class: String,
    pub title: String,
    /// Focused window.
    pub active: bool,
    /// Parked on the minimized workspace; clicking the tab brings it back.
    pub minimized: bool,
    pub maximized: bool,
    pub floating: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PanelFocus {
    #[default]
    Terminal,
    Filesystem,
    /// The Aetheris composer in a classic side panel tab.
    Aetheris,
    /// The quick notes editor in a classic side panel tab.
    Notes,
    /// The reply box of the PHONE (eDEX Link) panel.
    Link,
}

/// Where a Wispr Flow dictation is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WisprPhase {
    /// Wispr reports it is dictating (its `Dictating` property).
    Listening,
    /// Wispr stopped listening and has not stored the transcript yet.
    Transcribing,
    /// The text arrived in eDEX (seen as a paste into eDEX, or typed by eDEX).
    Typed,
    /// Wispr transcribed and pasted into another app (`text`; `detail` names the app).
    Sent,
    /// Wispr heard nothing, or the dictation was cancelled (`text` says which).
    Nothing,
    Error,
}

/// The Wispr Flow bubble.
#[derive(Clone, Debug, PartialEq)]
pub struct WisprView {
    pub phase: WisprPhase,
    pub since: std::time::Instant,
    pub text: String,
    pub detail: String,
}

/// eDEX Link (phone) conversation, from the daemon's texts (Google Messages).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LinkConversation {
    pub id: String,
    pub name: String,
    pub snippet: String,
    pub time: i64,
    pub unread: u32,
    pub rcs: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LinkMessage {
    /// Google Messages' message id; the same message comes again on every status change.
    pub id: String,
    /// The temporary id of a message sent from here, before the real id is known.
    pub tmp_id: String,
    pub text: String,
    pub from_me: bool,
    pub time: i64,
    pub attachments: Vec<LinkAttachment>,
}

/// A message attachment; `path` is the local copy once the daemon has downloaded it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LinkAttachment {
    /// The daemon's attachment id (`texts.attachment` events and `texts.download` use it).
    pub id: String,
    pub name: String,
    pub mime: String,
    pub size: u64,
    pub path: Option<String>,
}

impl LinkAttachment {
    pub fn is_image(&self) -> bool {
        self.mime.starts_with("image/")
    }

    /// Key into `ShellState::icons` for the decoded image.
    pub fn image_key(&self) -> Option<String> {
        self.path
            .as_ref()
            .filter(|_| self.is_image())
            .map(|p| format!("link-att:{p}"))
    }
}

/// A phone notification mirrored on the laptop (newest first in [`LinkView::notifs`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LinkNotif {
    /// The phone's notification key (updates and removals use it).
    pub key: String,
    pub pkg: String,
    pub app: String,
    pub title: String,
    pub text: String,
    /// Posted on the phone (ms since the epoch).
    pub time: i64,
    /// Key into `ShellState::icons` of the app icon, when the phone sent one.
    pub icon: Option<String>,
    pub actions: Vec<LinkNotifAction>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LinkNotifAction {
    pub id: String,
    pub title: String,
    /// Takes text (an inline reply).
    pub input: bool,
}

/// A file transfer with the phone (from the daemon's `file.*` events).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LinkTransfer {
    pub xfer_id: String,
    pub name: String,
    /// Phone → laptop.
    pub incoming: bool,
    pub size: u64,
    /// Bytes the receiver holds.
    pub done: u64,
    /// `active`, `done`, `failed`, `rejected` or `cancelled`.
    pub state: String,
    /// Where a received file was saved.
    pub path: Option<String>,
}

impl LinkTransfer {
    /// 0..1
    pub fn progress(&self) -> f32 {
        if self.size == 0 {
            return if self.state == "done" { 1.0 } else { 0.0 };
        }
        (self.done as f64 / self.size as f64).clamp(0.0, 1.0) as f32
    }
}

/// A media session playing on the phone (`media.state`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LinkMediaSession {
    pub id: String,
    pub app: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub playing: bool,
    pub position_ms: i64,
    pub duration_ms: i64,
    /// What the session supports: `play`, `pause`, `next`, `prev`, `seek`.
    pub can: Vec<String>,
}

/// The phone's `status.device`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LinkDevice {
    /// `wifi`, `cell` or `none`.
    pub network: String,
    /// 0-4.
    pub signal: u8,
    pub carrier: String,
    pub dnd: bool,
    /// `normal`, `vibrate` or `silent`.
    pub ringer: String,
}

/// The phone's call state (`call.state`), while not idle.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LinkCall {
    /// `ringing` or `offhook`.
    pub state: String,
    pub name: Option<String>,
    pub number: Option<String>,
}

/// What the PHONE panel and the Link app show (filled from `edex-linkd`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LinkView {
    /// The daemon answers on its control socket.
    pub daemon: bool,
    /// The paired phone's name.
    pub paired: Option<String>,
    /// Active link (`lan`, `bt`, `tailnet`, `relay`), `None` = offline.
    pub link: Option<String>,
    /// Phone battery: level and charging.
    pub battery: Option<(u8, bool)>,
    /// An open pairing window: the QR content, and the check code once a phone answered.
    pub pairing_uri: Option<String>,
    pub sas: Option<String>,
    /// Texts are available (`texts.status.paired`: Google Messages or the phone's SMS
    /// database) and the source is connected.
    pub texts_paired: bool,
    pub texts_connected: bool,
    /// Google Messages itself is paired (`google_paired`): the pairing prompt keys on this.
    pub texts_google_paired: bool,
    /// Texts pairing in progress: the emoji to tap on the phone, once Google shows it.
    pub texts_emoji: Option<String>,
    /// The Google sign-in window is open / pairing runs.
    pub texts_pairing: bool,
    pub conversations: Vec<LinkConversation>,
    pub selected: Option<usize>,
    pub messages: Vec<LinkMessage>,
    pub input: String,
    pub caret: usize,
    /// One line of feedback ("sent", "file received …", errors).
    pub status: String,
    /// The phone rings because we asked it to (find my phone).
    pub ringing: bool,
    /// Mirrored phone notifications, newest first (at most 50).
    pub notifs: Vec<LinkNotif>,
    /// File transfers, newest first (finished ones stay until 20 are listed).
    pub transfers: Vec<LinkTransfer>,
    /// Media sessions on the phone.
    pub media: Vec<LinkMediaSession>,
    /// Network, signal, do-not-disturb and ringer of the phone.
    pub device: Option<LinkDevice>,
    /// The phone reports it is ringing (`find.state`).
    pub phone_ringing: bool,
    /// The phone made this laptop ring (find my laptop).
    pub laptop_ringing: bool,
    /// A call on the phone (ringing or in progress).
    pub call: Option<LinkCall>,
    /// eDEX Link is turned on in Settings (the bar mark hides otherwise).
    pub enabled: bool,
    /// The laptop's Bluetooth adapter: `None` = none found, `Some(powered)`.
    pub bt_adapter: Option<bool>,
    /// Older messages exist for the open thread (and the cursor to ask for them).
    pub more: bool,
    pub cursor: Option<String>,
    /// Older messages were asked for and haven't come yet.
    pub loading_older: bool,
    /// Newest messages scrolled past at the bottom of the thread (wheel up = older).
    pub scroll: usize,
    /// The reply box answers this notification (`key`) instead of the open conversation.
    pub notif_reply: Option<String>,
    /// KDE Connect runs too: ask once whether to turn its autostart off.
    pub kde_prompt: bool,
}

/// What the eDEX Link mark on the bar shows.
#[derive(Clone, Debug, PartialEq)]
pub struct LinkMark {
    pub label: String,
    pub tone: LinkTone,
    /// A transfer runs: overall progress 0..1.
    pub progress: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkTone {
    /// Unpaired or offline.
    Dim,
    Connected,
    /// Connected, phone battery low.
    Low,
}

impl LinkView {
    /// The bar mark for this state (`None`: hidden, eDEX Link is off).
    pub fn mark(&self) -> Option<LinkMark> {
        if !self.enabled {
            return None;
        }
        let dim = |label: &str| LinkMark {
            label: label.into(),
            tone: LinkTone::Dim,
            progress: None,
        };
        if self.daemon && self.paired.is_none() {
            return Some(dim("PAIR"));
        }
        let Some(link) = self.link.as_deref().filter(|_| self.daemon) else {
            return Some(dim("offline"));
        };
        let via = match link {
            "lan" => "Wi-Fi",
            "bt" => "BT",
            "tailnet" => "Tailnet",
            "relay" => "Relay",
            "p2p" => "Wi-Fi Direct",
            other => other,
        };
        let mut label = format!("● {via}");
        let mut tone = LinkTone::Connected;
        if let Some((b, charging)) = self.battery {
            label.push_str(&format!(" {b}%"));
            if b <= 15 && !charging {
                tone = LinkTone::Low;
            }
        }
        let active: Vec<&LinkTransfer> = self
            .transfers
            .iter()
            .filter(|t| t.state == "active")
            .collect();
        let (size, done) = active.iter().fold((0u64, 0u64), |(s, d), t| {
            (s + t.size, d + t.done.min(t.size))
        });
        let progress = (!active.is_empty()).then_some(if size == 0 {
            0.0
        } else {
            (done as f64 / size as f64) as f32
        });
        if let Some(p) = progress {
            let arrow = if active.iter().all(|t| t.incoming) {
                "↓"
            } else if active.iter().all(|t| !t.incoming) {
                "↑"
            } else {
                "↕"
            };
            label.push_str(&format!(" {arrow}{:.0}%", p * 100.0));
        }
        Some(LinkMark {
            label,
            tone,
            progress,
        })
    }
}

/// The "+" menu of a classic side panel: the panels that can be added (ids).
#[derive(Clone, Debug, PartialEq)]
pub struct PanelMenu {
    pub side: crate::hit::PanelSide,
    pub items: Vec<String>,
    /// Adding a System section below section `i` (the items are hidden section ids), not a
    /// panel tab.
    pub system_insert: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayKind {
    /// A drop-down from the bar (see `ShellState::popover`).
    Popover,
    /// Desktop mode: left sidebar (Aetheris, system, files).
    LeftSidebar,
    /// Desktop mode: right sidebar (toggles, notifications, calendar, media).
    RightSidebar,
    /// Desktop mode: the drop-down eDEX terminal.
    Terminal,
    /// Keybind cheatsheet.
    Cheatsheet,
    /// A tray item's menu.
    TrayMenu,
    /// Workspaces and their windows.
    Overview,
    /// Aetheris asks to run something on this desktop.
    Approval,
    /// Look presets with live thumbnails.
    Gallery,
    Launcher,
    Settings,
    Privacy,
    Notifications,
    Power,
    /// The full Aetheris app: threads, the conversation and live activity side by side.
    AetherisApp,
    /// The full eDEX Link (phone) app.
    LinkApp,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LauncherState {
    pub query: String,
    /// Caret and selection anchor in `query` (char indices).
    pub caret: usize,
    pub anchor: Option<usize>,
    pub results: Vec<LauncherResult>,
    pub selected: usize,
    pub scroll: usize,
    /// Hint line under the results (prefix list when the query is empty, key help otherwise).
    pub hint: String,
}

/// One launcher row (apps, calculator, emoji, files, …), already formatted for display.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LauncherResult {
    pub title: String,
    pub subtitle: Option<String>,
    /// Kind badge (`APP`, `CALC`, `EMOJI`, …); empty for status rows.
    pub badge: String,
    /// Extra right-aligned text left of the badge (an app's category).
    pub detail: Option<String>,
    /// Key into `ShellState::icons` (an app's icon), when there is one.
    pub icon: Option<String>,
}

impl LauncherState {
    pub fn reset(&mut self) {
        self.query.clear();
        self.caret = 0;
        self.anchor = None;
        self.selected = 0;
        self.scroll = 0;
    }

    /// Replace the query (a preset like `:` or the first key typed in the overview) with the
    /// caret after it, so further typing appends instead of landing in front of it.
    pub fn set_query(&mut self, query: impl Into<String>) {
        self.query = query.into();
        self.caret = self.query.chars().count();
        self.anchor = None;
        self.selected = 0;
    }

    pub fn move_up(&mut self) {
        self.selected = self.selected.saturating_sub(1);
    }

    pub fn move_down(&mut self) {
        if self.selected + 1 < self.results.len() {
            self.selected += 1;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerAction {
    Lock,
    Logout,
    Suspend,
    Hibernate,
    Reboot,
    PowerOff,
}

impl PowerAction {
    pub const ALL: [PowerAction; 6] = [
        PowerAction::Lock,
        PowerAction::Logout,
        PowerAction::Suspend,
        PowerAction::Hibernate,
        PowerAction::Reboot,
        PowerAction::PowerOff,
    ];

    pub fn label(self) -> &'static str {
        match self {
            PowerAction::Lock => "LOCK",
            PowerAction::Logout => "LOG OUT",
            PowerAction::Suspend => "SUSPEND",
            PowerAction::Hibernate => "HIBERNATE",
            PowerAction::Reboot => "REBOOT",
            PowerAction::PowerOff => "POWER OFF",
        }
    }

    pub fn glyph(self) -> &'static str {
        match self {
            PowerAction::Lock => "⌧",
            PowerAction::Logout => "⇦",
            PowerAction::Suspend => "☾",
            PowerAction::Hibernate => "❄",
            PowerAction::Reboot => "↻",
            PowerAction::PowerOff => "⏻",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PowerMenuState {
    pub selected: usize,
    pub available: Vec<PowerAction>,
    /// Action awaiting confirmation (reboot/power off).
    pub confirm: Option<PowerAction>,
}

/// Quick notes (a classic side panel tab), saved to `~/.local/share/edex-de/notes.md`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NotesView {
    pub text: String,
    /// Caret and selection anchor (char indices).
    pub caret: usize,
    pub anchor: Option<usize>,
    /// Edits not written to disk yet.
    pub unsaved: bool,
}

/// What a bar popover shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopoverSource {
    /// The current Settings page (`settings.active`).
    Settings,
    /// The current Privacy page.
    Privacy,
    Calendar,
    /// Notification history with do-not-disturb controls.
    Notifications,
    /// Live machine data (the System panel's sections).
    System,
    /// Now playing, with album art and controls.
    Media,
    /// Screenshot / recording actions.
    Capture,
    /// Recent clipboard entries (`PopoverView::rows`).
    Clipboard,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PopoverView {
    pub source: PopoverSource,
    pub title: String,
    /// Horizontal centre of the item it drops from, and the y where it starts (logical px).
    pub anchor_x: f32,
    pub top: f32,
    /// Label of the link to the full page, if any.
    pub more: Option<String>,
    /// Action rows for list popovers (capture actions, clipboard entries).
    pub rows: Vec<String>,
}

/// Transitions in flight. Everything here is cleared once its animation is done.
#[derive(Clone, Debug, Default)]
pub struct MotionState {
    /// The overlay fading in, or out when `closing` holds the kind still being drawn.
    pub overlay: Option<crate::motion::Anim>,
    pub closing: Option<OverlayKind>,
    /// Settings/Privacy page or panel tab content fading in after a switch.
    pub page: Option<crate::motion::Anim>,
    /// Which content `page` animates: a classic side panel (`Some(left)`) or the open form.
    pub page_panel: Option<bool>,
    /// Toasts sliding in, by notification id.
    pub toasts_in: std::collections::HashMap<u32, crate::motion::Anim>,
    /// Toasts that just went away, drawn collapsing at their old index.
    pub toasts_out: Vec<(usize, ToastView, crate::motion::Anim)>,
}

impl MotionState {
    /// Whether anything is still moving at `now`.
    pub fn busy(&self, now: Instant) -> bool {
        self.overlay.is_some_and(|a| !a.done(now))
            || self.page.is_some_and(|a| !a.done(now))
            || self.toasts_in.values().any(|a| !a.done(now))
            || self.toasts_out.iter().any(|(_, _, a)| !a.done(now))
    }

    /// Drop finished transitions; true when something was dropped.
    pub fn gc(&mut self, now: Instant) -> bool {
        let before = self.toasts_in.len() + self.toasts_out.len();
        self.toasts_in.retain(|_, a| !a.done(now));
        self.toasts_out.retain(|(_, _, a)| !a.done(now));
        if self.page.is_some_and(|a| a.done(now)) {
            self.page = None;
        }
        if self.closing.is_none() && self.overlay.is_some_and(|a| a.done(now)) {
            self.overlay = None;
        }
        before != self.toasts_in.len() + self.toasts_out.len()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToastView {
    pub id: u32,
    pub app: String,
    pub summary: String,
    pub body: String,
    pub urgency: u8,
    pub progress: f32,
    pub actions: Vec<(String, String)>,
    /// Key of the notification image in `ShellState::icons`, set once it is loaded.
    pub image: Option<String>,
    /// Key into `ShellState::icons` of the notification's icon (phone app icons).
    pub icon: Option<String>,
    /// An inline reply being typed in this toast: the text so far and the caret (byte offset).
    pub reply: Option<(String, usize)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Osd {
    pub label: String,
    pub value: f32,
    pub muted: bool,
    pub shown_at: Instant,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NotificationRow {
    pub id: u32,
    pub app: String,
    pub summary: String,
    pub body: String,
    pub time: String,
    pub urgency: u8,
    /// Key of the notification image in `ShellState::icons`, set once it is loaded.
    pub image: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NotificationsView {
    pub rows: Vec<NotificationRow>,
    pub selected: usize,
    pub dnd: bool,
    /// When a timed do-not-disturb ends ("14:30"), if one is running.
    pub dnd_until: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TerminalView {
    pub tabs: Vec<TabInfo>,
    pub active: usize,
    pub frame: TerminalFrame,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ResizeState {
    pub dragging: Option<crate::hit::ResizeHandle>,
    pub hover: Option<crate::hit::ResizeHandle>,
}

/// Tabbed form-based overlay (settings, privacy).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabbedForms {
    pub tabs: Vec<String>,
    pub active: usize,
    pub form: Form,
    pub form_state: FormState,
    pub title: String,
    pub status: Option<String>,
}

pub struct ShellState {
    /// Running transitions (see `crate::motion`); only advanced when `animations` is on.
    pub motion: MotionState,
    /// A window is truly fullscreen on the primary output (the bars offer "exclusive").
    pub fullscreen_app: bool,
    /// The open bar popover (with `overlay == Some(Popover)`).
    pub popover: Option<PopoverView>,
    pub notes: NotesView,
    pub theme: Theme,
    pub metrics: Metrics,
    pub layout_cfg: LayoutConfig,
    pub scanlines: bool,
    pub animations: bool,
    pub hostname: String,
    pub username: String,
    pub clock: String,
    pub date: String,
    pub workspaces: Vec<WorkspaceInfo>,
    pub active_window: Option<String>,
    /// Windows on the visible workspace, then minimized ones (centre panel tabs).
    pub windows: Vec<WindowTab>,
    /// Tiled windows cover the terminal on the visible workspace.
    pub apps_cover_terminal: bool,
    /// Side panels are not reserved and apps are open: the tab strip spans the full width.
    pub wide_tab_strip: bool,
    pub kb_layout: String,
    pub hypr_connected: bool,
    pub live_iso: bool,
    pub sysinfo: SysInfo,
    pub status: StatusInfo,
    pub terminal: TerminalView,
    pub filesystem: FilesystemPanel,
    pub keyboard: KeyboardState,
    pub focus: PanelFocus,
    pub shell_focused: bool,
    pub resize: ResizeState,
    pub boot: BootAnimation,
    pub now: Instant,
    pub overlay: Option<OverlayKind>,
    pub launcher: LauncherState,
    pub power: PowerMenuState,
    pub settings: TabbedForms,
    pub privacy: TabbedForms,
    pub notifications: NotificationsView,
    pub osd: Option<Osd>,
    /// The Wispr Flow dictation bubble.
    pub wispr: Option<WisprView>,
    pub link: LinkView,
    pub toasts: Vec<ToastView>,
    pub version: String,
    /// Look and layout from the active preset.
    pub look: crate::look::Look,
    pub media: Option<MediaView>,
    pub tray: Vec<TrayView>,
    pub aetheris: AetherisStatus,
    /// Active tab of the left sidebar (index into `look.left_sidebar`).
    pub left_tab: usize,
    /// Classic side panels: the open "+" menu.
    pub panel_menu: Option<PanelMenu>,
    /// Classic System panel: the section being edited (right click on its header).
    pub system_edit: Option<usize>,
    /// Classic agents list: rows scrolled off the top.
    pub agents_scroll: usize,
    /// Calendar month offset from the current month (right sidebar).
    pub calendar_offset: i32,
    /// The drop-down terminal's rect on the overlay surface (for mouse mapping).
    pub dropdown_rect: Option<crate::geometry::Rect>,
    /// Loaded icons (app, tray) by key.
    pub icons: std::collections::HashMap<String, std::sync::Arc<crate::scene::ImageData>>,
    pub tray_menu: Option<TrayMenuView>,
    pub dock_items: Vec<DockItemView>,
    pub overview: OverviewView,
    pub ae: AetherisView,
    pub gallery: Vec<GalleryItem>,
    pub approvals: Vec<ApprovalView>,
    /// The autohide dock is showing.
    pub dock_shown: bool,
    /// Desktop wallpaper (desktop mode).
    pub wallpaper: Option<std::sync::Arc<crate::scene::ImageData>>,
}

impl ShellState {
    pub fn new(theme: Theme, metrics: Metrics) -> Self {
        Self {
            theme,
            metrics,
            layout_cfg: LayoutConfig::default(),
            scanlines: true,
            animations: true,
            hostname: String::from("edex"),
            username: String::new(),
            clock: String::new(),
            date: String::new(),
            workspaces: Vec::new(),
            active_window: None,
            windows: Vec::new(),
            apps_cover_terminal: false,
            wide_tab_strip: false,
            kb_layout: String::from("us"),
            hypr_connected: false,
            live_iso: false,
            sysinfo: SysInfo::default(),
            status: StatusInfo::default(),
            terminal: TerminalView::default(),
            filesystem: FilesystemPanel::new(),
            keyboard: KeyboardState::default(),
            focus: PanelFocus::Terminal,
            shell_focused: false,
            resize: ResizeState::default(),
            boot: BootAnimation::default(),
            now: Instant::now(),
            motion: MotionState::default(),
            popover: None,
            fullscreen_app: false,
            notes: NotesView::default(),
            overlay: None,
            launcher: LauncherState::default(),
            power: PowerMenuState {
                selected: 0,
                available: PowerAction::ALL.to_vec(),
                confirm: None,
            },
            settings: TabbedForms::default(),
            privacy: TabbedForms::default(),
            notifications: NotificationsView::default(),
            osd: None,
            wispr: None,
            link: LinkView::default(),
            toasts: Vec::new(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            look: crate::look::Look::default(),
            media: None,
            tray: Vec::new(),
            aetheris: AetherisStatus::Unpaired,
            left_tab: 0,
            panel_menu: None,
            system_edit: None,
            agents_scroll: 0,
            calendar_offset: 0,
            dropdown_rect: None,
            icons: Default::default(),
            wallpaper: None,
            tray_menu: None,
            dock_items: Vec::new(),
            overview: OverviewView::default(),
            ae: AetherisView::default(),
            gallery: Vec::new(),
            approvals: Vec::new(),
            dock_shown: false,
        }
    }

    /// Border pulse phase in 0..1 derived from wall-clock time. Quantised to 32 levels so the
    /// shell only redraws when the glow visibly changes (~8 times a second, not every tick).
    pub fn pulse(&self) -> f32 {
        if !self.animations {
            return 0.5;
        }
        let t = self.now.duration_since(self.boot_start()).as_secs_f32();
        (((t * 0.8).sin() * 0.5 + 0.5) * 32.0).round() / 32.0
    }

    fn boot_start(&self) -> Instant {
        self.now - self.boot.elapsed(self.now)
    }
}

#[cfg(test)]
mod link_mark_tests {
    use super::*;

    fn label(l: &LinkView) -> Option<(String, LinkTone, Option<f32>)> {
        l.mark().map(|m| (m.label, m.tone, m.progress))
    }

    #[test]
    fn bar_mark_follows_the_link_state() {
        let mut l = LinkView::default();
        // eDEX Link off: no mark.
        assert_eq!(label(&l), None);
        l.enabled = true;
        // Daemon not answering yet.
        assert_eq!(label(&l), Some(("offline".into(), LinkTone::Dim, None)));
        l.daemon = true;
        assert_eq!(label(&l), Some(("PAIR".into(), LinkTone::Dim, None)));
        l.paired = Some("Pixel".into());
        assert_eq!(label(&l), Some(("offline".into(), LinkTone::Dim, None)));
        for (link, text) in [
            ("lan", "● Wi-Fi"),
            ("bt", "● BT"),
            ("tailnet", "● Tailnet"),
            ("relay", "● Relay"),
            ("p2p", "● Wi-Fi Direct"),
        ] {
            l.link = Some(link.into());
            assert_eq!(label(&l), Some((text.into(), LinkTone::Connected, None)));
        }
        l.link = Some("lan".into());
        l.battery = Some((64, false));
        assert_eq!(
            label(&l),
            Some(("● Wi-Fi 64%".into(), LinkTone::Connected, None))
        );
        l.battery = Some((12, false));
        assert_eq!(label(&l).unwrap().1, LinkTone::Low);
        l.battery = Some((12, true));
        assert_eq!(label(&l).unwrap().1, LinkTone::Connected);
        // The daemon went away: offline again, even with a stale link.
        l.daemon = false;
        assert_eq!(label(&l).unwrap().0, "offline");
    }

    #[test]
    fn bar_mark_shows_transfer_progress() {
        let mut l = LinkView {
            enabled: true,
            daemon: true,
            paired: Some("Pixel".into()),
            link: Some("bt".into()),
            ..Default::default()
        };
        l.transfers.push(LinkTransfer {
            xfer_id: "a".into(),
            state: "active".into(),
            name: "a.jpg".into(),
            size: 1000,
            done: 250,
            incoming: false,
            ..Default::default()
        });
        let m = l.mark().unwrap();
        assert_eq!(m.label, "● BT ↑25%");
        assert_eq!(m.progress, Some(0.25));
        l.transfers.push(LinkTransfer {
            xfer_id: "b".into(),
            state: "active".into(),
            name: "b.pdf".into(),
            size: 1000,
            done: 750,
            incoming: true,
            ..Default::default()
        });
        let m = l.mark().unwrap();
        assert_eq!(m.label, "● BT ↕50%");
        assert_eq!(m.progress, Some(0.5));
        // Finished transfers stay listed but no longer count.
        l.transfers[0].state = "done".into();
        let m = l.mark().unwrap();
        assert_eq!(m.label, "● BT ↓75%");
        l.transfers[1].state = "failed".into();
        assert_eq!(l.mark().unwrap().progress, None);
    }
}
