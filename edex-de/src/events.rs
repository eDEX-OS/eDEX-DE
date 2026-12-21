//! Events delivered into the shell's main loop from threads, sockets and timers.

use notifications::server::ServerEvent;
use system::SysReply;
use terminal::TermEvent;

#[derive(Debug)]
pub enum AppEvent {
    Term(TermEvent),
    Notify(ServerEvent),
    Sys(SysReply),
    HyprReadable,
    IpcReadable,
    Tick(Tick),
    /// Background launcher results (clipboard history, file search) changed.
    LauncherUpdated,
    /// Media players or tray items changed (desktop-bus).
    Bus(desktop_bus::BusEvent),
    /// An icon finished loading (key, image; `None` when not found).
    Icon(String, Option<std::sync::Arc<ui::scene::ImageData>>),
    /// Aetheris client threads.
    Ae(crate::aetheris::AeEvent),
    /// A launched app exited with an error right after starting.
    LaunchFailed(launcher::runner::LaunchFailure),
    /// A file copy/move (drag and drop) finished.
    FileOp(crate::dnd::OpDone),
    /// Wispr Flow dictation state or result.
    Wispr(crate::wispr::WisprEvent),
    /// The Bluetooth agent asks the user to confirm a pairing.
    BtPrompt(crate::bt_agent::Prompt),
    /// eDEX Link daemon events and answers.
    Link(crate::link::LinkEvent),
    /// An update check finished.
    Update(crate::updater::UpdateEvent),
    /// The wallpaper finished loading.
    Wallpaper(Option<std::sync::Arc<ui::scene::ImageData>>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tick {
    /// Once a second: clock, config watcher, history flush.
    Clock,
    /// Once a second: sysmon refresh.
    Sysmon,
    /// Every three seconds: privacy probes and status polling.
    Privacy,
    /// Animation tick (border pulse, boot animation, cursor blink).
    Anim,
    /// Toast/OSD expiry.
    Toast,
}
