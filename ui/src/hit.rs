//! Hit regions registered while building a scene, resolved on pointer events.

use crate::geometry::Rect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeHandle {
    FsTerminal,
    TerminalSysinfo,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusItem {
    Tor,
    Tailscale,
    Vpn,
    Fingerprint,
    Microphone,
    Camera,
    Volume,
    Battery,
    Network,
    Notifications,
    Bluetooth,
    Brightness,
    /// The CPU/RAM/GPU readout: the system popover.
    System,
    /// The now-playing readout: the media popover.
    Media,
    /// Screenshot and recording tools.
    Capture,
    /// Clipboard history.
    Clipboard,
}

/// Desktop-mode bar segments that open something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarItem {
    Media,
    MediaPrev,
    MediaToggle,
    MediaNext,
    Sysmon,
    Aetheris,
    /// The eDEX Link (phone) mark.
    Link,
    Window,
    /// "Exclusive fullscreen" button, shown while a window is fullscreen.
    Exclusive,
}

/// Aetheris app controls beyond the composer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AeHit {
    /// A sidebar row (index into `ae.rows`).
    Row(usize),
    /// Narrow layout: back to the list.
    Back,
    /// Open (or close) the Aetheris settings screen.
    Settings,
    /// Project threads: write to Aetheris instead of the worker, or back.
    Target,
    /// Wide layout: show/hide the rail and the inspector.
    RailToggle,
    InspectorToggle,
    /// Inspector tabs: 0 thread, 1 tool call.
    InspectorTab(u8),
    /// Thread controls: index into `CONTROLS`.
    Control(u8),
    /// The usage widget (opens its panel).
    Usage,
    /// The inspector's worker list: a thread index.
    Worker(usize),
    /// The inspector's open question `i`, option `j`.
    InspectorOption(usize, usize),
    /// Collapse (or expand) every finished turn.
    CollapseAll,
    /// The full output of the selected tool call: show its place in the transcript.
    ShowInTranscript,
    /// Scroll areas (for the wheel).
    RailArea,
    InspectorArea,
    /// The inspector's "Copy" for the selected tool output.
    CopyOutput,
    /// "Jump to…": open (or close) the thread picker.
    Jump,
    /// Owner controls: "Stop Aetheris" (at once, as the web app), "Resume" (clear the hold),
    /// "Stop all agents" (asks first) and "Read now" (answer the waiting messages now).
    StopAetheris,
    ResumeAetheris,
    StopAllAgents,
    ReadNow,
    /// The confirmation's buttons.
    ConfirmYes,
    ConfirmNo,
    /// Wide layout: a column drag handle (`SPLIT_RAIL` or `SPLIT_INSPECTOR`).
    Splitter(u8),
}

/// The thread controls, in `AeHit::Control` order (the website's inspector buttons).
pub const AE_CONTROLS: [&str; 6] = [
    "interrupt",
    "pause",
    "resume",
    "archive",
    "unarchive",
    "stop",
];

/// Controls inside the sidebars.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidebarItem {
    /// Left sidebar tab.
    Tab(usize),
    /// Quick toggle by index into `QUICK_TOGGLES`.
    Toggle(usize),
    VolumeSlider,
    BrightnessSlider,
    Notification(u32),
    NotificationAction(u32, usize),
    ClearNotifications,
    MediaPrev,
    MediaToggle,
    MediaNext,
    CalendarPrev,
    CalendarNext,
    FsEntry(usize),
    FsParent,
    Panel,
    /// Aetheris chat controls.
    AeThread(usize),
    AeInput,
    AeSend,
    AeStop,
    AeShare(u8),
    AeMic,
    /// A transcript block (index into `ae.blocks`): toggles a turn, a thinking block or a tool call.
    AeItem(usize),
    /// Option `j` of the question block `i`.
    AeOption(usize, usize),
    /// The rest of the Aetheris app (rail rows, navigation, inspector, status bar).
    Ae(AeHit),
    AeScrollUp,
    AeScrollDown,
    /// The quick notes editor.
    NotesArea,
}

/// Which classic side panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelSide {
    Left,
    Right,
}

impl PanelSide {
    pub fn is_left(self) -> bool {
        self == PanelSide::Left
    }
}

/// Controls of the classic side panels' tab rows, menus and panels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelItem {
    /// Switch to tab `i`.
    Tab(PanelSide, usize),
    /// Remove tab `i` (never the permanent first tab).
    TabClose(PanelSide, usize),
    /// The "+" at the end of the tab row: opens the add menu.
    Add(PanelSide),
    /// Entry `i` of the open add menu.
    MenuItem(usize),
    /// A row of the agents list (index into `ae.threads`).
    Agent(usize),
    /// A System panel section header (index into `look.system_widgets`); right click edits it.
    SystemHeader(usize),
    /// Move System widget `i` up / down, or hide it.
    SystemUp(usize),
    SystemDown(usize),
    SystemRemove(usize),
    /// Add a hidden section below System widget `i` (opens the add menu).
    SystemAdd(usize),
    /// Open Settings → Look → System panel.
    SystemSettings,
    /// A control of the PHONE (eDEX Link) panel.
    Link(LinkAction),
}

/// What the PHONE panel's controls do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkAction {
    Pair,
    CancelPair,
    /// The check code matches: accept the phone.
    ConfirmPair,
    Ring,
    SendClipboard,
    Unpair,
    /// Copy the open pairing offer's `edexlink://pair` URI (to paste on the phone).
    CopyPairUri,
    /// Conversation `i` of the list.
    Conversation(usize),
    /// Back from a conversation to the list.
    Back,
    /// The reply box.
    Input,
    Send,
    /// The panel's background: a drop zone for files to send to the phone.
    Area,
    /// Sign in to Google and pair Google Messages for texts.
    PairTexts,
    /// Action `a` of mirrored notification `i` (`LinkView::notifs`). An input action opens the
    /// reply box for it (`LinkView::notif_reply`); with text typed there, it sends the text.
    NotifAction(usize, usize),
    /// Dismiss mirrored notification `i` (here and on the phone).
    NotifDismiss(usize),
    /// A control for phone media session `i` (`LinkView::media`).
    Media(usize, LinkMediaKey),
    /// Seek phone media session `i` to a position in seconds.
    MediaSeek(usize, u32),
    /// Stop this laptop ringing (find my laptop).
    StopLaptopRing,
    /// Silence the phone's ringing call.
    SilenceCall,
    /// The thread's message area (wheel: older messages).
    Thread,
    /// Ask for older messages of the open thread.
    Older,
    /// Open attachment `.1` of message `.0` (index into `LinkView::messages`).
    OpenAttachment(usize, usize),
    /// Stop replying to a notification.
    CancelReply,
    /// Power the laptop's Bluetooth adapter on.
    BluetoothOn,
    /// KDE Connect prompt: turn its autostart off / keep it.
    KdeOff,
    KdeKeep,
}

/// Media controls for a phone session (`media.control` actions).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkMediaKey {
    Play,
    Pause,
    Toggle,
    Next,
    Prev,
}

impl LinkMediaKey {
    pub fn action(self) -> &'static str {
        match self {
            LinkMediaKey::Play => "play",
            LinkMediaKey::Pause => "pause",
            LinkMediaKey::Toggle => "toggle",
            LinkMediaKey::Next => "next",
            LinkMediaKey::Prev => "prev",
        }
    }
}

/// What a pointer position resolves to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitTarget {
    None,
    /// The scrolling content area of a form (Settings, Privacy, popovers): not clickable, it
    /// tells input handling how tall the visible part is.
    FormArea,
    TerminalArea,
    TerminalTab(usize),
    TerminalTabClose(usize),
    TerminalNewTab,
    /// Application window tab in the centre strip (index into `ShellState::windows`).
    AppTab(usize),
    AppTabClose(usize),
    /// Controls for the focused application window.
    WindowMinimize,
    WindowMaximize,
    WindowClose,
    FilesystemArea,
    FsEntry(usize),
    /// Row `i` of the FILESYSTEM panel's context menu.
    FsMenu(usize),
    FsBreadcrumb(usize),
    FsParent,
    /// Open ranger in the file panel's directory.
    FsRanger,
    KeyboardKey(usize, usize),
    ResizeHandle(ResizeHandle),
    Workspace(u32),
    Install,
    Launcher,
    Status(StatusItem),
    Bar(BarItem),
    Tray(usize),
    /// Approval card buttons: 0 approve once, 1 deny, 2 always allow.
    Approve(u8),
    Dock(usize),
    Sidebar(SidebarItem),
    /// Classic side panel tabs, menus and panel rows.
    Panel(PanelItem),
    Clock,
    /// Overlay widgets (launcher items, settings controls, ...).
    OverlayItem(u32),
    OverlayClose,
    /// Absorbs clicks so they do not close the overlay.
    OverlayPanel,
    Toast(u32),
    /// Action button `.1` of notification `.0`.
    ToastAction(u32, u8),
}

/// `HitTarget::Tray` index of the overflow chip that lists every tray item.
pub const TRAY_OVERFLOW: usize = usize::MAX - 1;

#[derive(Clone, Debug, Default)]
pub struct HitMap {
    entries: Vec<(Rect, HitTarget)>,
}

impl HitMap {
    pub fn push(&mut self, rect: Rect, target: HitTarget) {
        self.entries.push((rect, target));
    }

    /// Later entries win (drawn on top).
    pub fn resolve(&self, x: f32, y: f32) -> HitTarget {
        self.entries
            .iter()
            .rev()
            .find(|(r, _)| r.contains(x, y))
            .map(|(_, t)| *t)
            .unwrap_or(HitTarget::None)
    }

    /// The topmost entry under (`x`, `y`) with its rectangle.
    pub fn resolve_rect(&self, x: f32, y: f32) -> Option<(Rect, HitTarget)> {
        self.entries
            .iter()
            .rev()
            .find(|(r, _)| r.contains(x, y))
            .copied()
    }

    pub fn rect_of(&self, target: HitTarget) -> Option<Rect> {
        self.entries
            .iter()
            .find(|(_, t)| *t == target)
            .map(|(r, _)| *r)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Drop the entries pushed after the first `len` (things drawn but not clickable).
    pub fn truncate(&mut self, len: usize) {
        self.entries.truncate(len);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topmost_wins() {
        let mut map = HitMap::default();
        map.push(Rect::new(0.0, 0.0, 100.0, 100.0), HitTarget::TerminalArea);
        map.push(Rect::new(10.0, 10.0, 20.0, 20.0), HitTarget::TerminalTab(1));
        assert_eq!(map.resolve(15.0, 15.0), HitTarget::TerminalTab(1));
        assert_eq!(map.resolve(50.0, 50.0), HitTarget::TerminalArea);
        assert_eq!(map.resolve(500.0, 50.0), HitTarget::None);
    }
}
