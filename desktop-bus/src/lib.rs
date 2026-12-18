//! Session-bus data backends for the eDEX-DE bar: MPRIS media players and the StatusNotifierItem
//! tray (watcher, host and `com.canonical.dbusmenu` client). No drawing happens here.
//!
//! [`DesktopBus::start`] spawns one worker thread that owns an async zbus connection. Signals are
//! forwarded into the worker in order; every change produces a full snapshot through the
//! [`EventSink`] (called on the worker thread, so the sink should just forward into the app's
//! event loop, e.g. a calloop channel). Commands are fire-and-forget; failures are logged.
//!
//! ```no_run
//! use std::sync::Arc;
//! use desktop_bus::{BusEvent, DesktopBus, MediaCommand};
//!
//! let bus = DesktopBus::start(Arc::new(|ev: BusEvent| println!("{ev:?}"))).unwrap();
//! bus.media(None, MediaCommand::PlayPause); // the active player
//! ```

use std::{sync::Arc, thread::JoinHandle, time::Duration};

use anyhow::Result;

pub mod menu;
pub mod mpris;
pub mod tray;
mod value;
mod worker;

pub use menu::{MenuEventKind, MenuItemType, MenuNode, ToggleType};
pub use mpris::{MediaPlayer, MprisState, PlaybackStatus};
pub use tray::{ItemStatus, Pixmap, TrayItem, TrayState};

use worker::Input;

/// Delivered on the worker thread whenever state changes (bursts are coalesced).
#[derive(Clone, Debug)]
pub enum BusEvent {
    /// The set of players, their properties or the active player changed.
    MediaChanged(MprisState),
    /// Items appeared, vanished or changed.
    TrayChanged(TrayState),
    /// A menu opened with [`TrayCommand::OpenMenu`] was fetched or updated; `None` when it was
    /// closed, the item vanished or it has no menu.
    MenuChanged {
        service: String,
        menu: Option<MenuNode>,
    },
}

pub type EventSink = Arc<dyn Fn(BusEvent) + Send + Sync>;

#[derive(Clone, Debug)]
pub struct Options {
    /// Bus address; `None` uses the session bus (`DBUS_SESSION_BUS_ADDRESS`).
    pub address: Option<String>,
    /// Track MPRIS players.
    pub mpris: bool,
    /// Run the tray watcher/host.
    pub tray: bool,
    /// Preferred tray icon size in pixels: the smallest pixmap at least this big is kept.
    pub icon_size: u32,
    /// Timeout for every outgoing call, so a hung client cannot stall the worker.
    pub method_timeout: Duration,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            address: None,
            mpris: true,
            tray: true,
            icon_size: 32,
            method_timeout: Duration::from_secs(3),
        }
    }
}

/// Commands for a media player.
#[derive(Clone, Debug, PartialEq)]
pub enum MediaCommand {
    PlayPause,
    Play,
    Pause,
    Stop,
    Next,
    Previous,
    /// Relative seek in microseconds (may be negative).
    Seek(i64),
    /// Absolute position in the current track (needs `mpris:trackid`).
    SetPosition(Duration),
    /// Bring the player's window to the front.
    Raise,
    /// Make this player the active one until another starts playing.
    Select,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollOrientation {
    Vertical,
    Horizontal,
}

/// Commands for a tray item. Coordinates are screen positions hinting where the item may place
/// its own popup.
#[derive(Clone, Debug, PartialEq)]
pub enum TrayCommand {
    Activate {
        x: i32,
        y: i32,
    },
    SecondaryActivate {
        x: i32,
        y: i32,
    },
    /// Ask the item to show its own context menu (for items without a dbusmenu).
    ContextMenu {
        x: i32,
        y: i32,
    },
    Scroll {
        delta: i32,
        orientation: ScrollOrientation,
    },
    /// Fetch the item's dbusmenu (`AboutToShow(0)` + `GetLayout`) and keep it updated until
    /// [`TrayCommand::CloseMenu`]; results arrive as [`BusEvent::MenuChanged`].
    OpenMenu,
    /// `AboutToShow(id)` before showing a submenu; the layout is refetched if the item asks.
    MenuAboutToShow(i32),
    /// Send `Event(id, kind)`, e.g. [`MenuEventKind::Clicked`] when an entry is chosen.
    MenuEvent {
        id: i32,
        kind: MenuEventKind,
    },
    CloseMenu,
}

#[derive(Debug)]
pub(crate) enum Command {
    Media {
        player: Option<String>,
        cmd: MediaCommand,
    },
    Tray {
        service: String,
        cmd: TrayCommand,
    },
}

/// Handle to the running worker; dropping it releases the bus names and stops the thread.
pub struct DesktopBus {
    tx: async_channel::Sender<Input>,
    thread: Option<JoinHandle<()>>,
}

impl DesktopBus {
    /// Start on the session bus with default options.
    pub fn start(sink: EventSink) -> Result<Self> {
        Self::start_with(Options::default(), sink)
    }

    /// Connect, set up subscriptions and the initial scan, then return. Fails only when the bus
    /// cannot be reached.
    pub fn start_with(opts: Options, sink: EventSink) -> Result<Self> {
        let (tx, thread) = worker::spawn(opts, sink)?;
        Ok(Self {
            tx,
            thread: Some(thread),
        })
    }

    /// Send a command to `player` (a bus name from [`MediaPlayer::bus_name`]) or, with `None`,
    /// to the active player.
    pub fn media(&self, player: Option<&str>, cmd: MediaCommand) {
        self.send(Command::Media {
            player: player.map(str::to_string),
            cmd,
        });
    }

    /// Send a command to the tray item registered as `service` ([`TrayItem::service`]).
    pub fn tray(&self, service: &str, cmd: TrayCommand) {
        self.send(Command::Tray {
            service: service.to_string(),
            cmd,
        });
    }

    pub fn play_pause(&self, player: Option<&str>) {
        self.media(player, MediaCommand::PlayPause);
    }

    pub fn next(&self, player: Option<&str>) {
        self.media(player, MediaCommand::Next);
    }

    pub fn previous(&self, player: Option<&str>) {
        self.media(player, MediaCommand::Previous);
    }

    pub fn seek(&self, player: Option<&str>, offset_us: i64) {
        self.media(player, MediaCommand::Seek(offset_us));
    }

    pub fn set_position(&self, player: Option<&str>, position: Duration) {
        self.media(player, MediaCommand::SetPosition(position));
    }

    pub fn raise(&self, player: Option<&str>) {
        self.media(player, MediaCommand::Raise);
    }

    pub fn activate(&self, service: &str, x: i32, y: i32) {
        self.tray(service, TrayCommand::Activate { x, y });
    }

    pub fn secondary_activate(&self, service: &str, x: i32, y: i32) {
        self.tray(service, TrayCommand::SecondaryActivate { x, y });
    }

    pub fn context_menu(&self, service: &str, x: i32, y: i32) {
        self.tray(service, TrayCommand::ContextMenu { x, y });
    }

    pub fn scroll(&self, service: &str, delta: i32, orientation: ScrollOrientation) {
        self.tray(service, TrayCommand::Scroll { delta, orientation });
    }

    pub fn open_menu(&self, service: &str) {
        self.tray(service, TrayCommand::OpenMenu);
    }

    pub fn menu_clicked(&self, service: &str, id: i32) {
        self.tray(
            service,
            TrayCommand::MenuEvent {
                id,
                kind: MenuEventKind::Clicked,
            },
        );
    }

    pub fn close_menu(&self, service: &str) {
        self.tray(service, TrayCommand::CloseMenu);
    }

    fn send(&self, cmd: Command) {
        let _ = self.tx.try_send(Input::Command(cmd));
    }
}

impl Drop for DesktopBus {
    fn drop(&mut self) {
        let _ = self.tx.try_send(Input::Shutdown);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
