//! The worker thread: one async zbus connection, signal forwarders and a sequential state machine.
//!
//! Each subscription gets a forwarder task on zbus's internal executor that moves messages into an
//! unbounded channel. zbus's per-subscription queues are bounded and back-pressure the socket
//! reader, so draining them promptly matters: the worker awaits method replies while signals keep
//! arriving.

use std::{
    collections::BTreeSet,
    sync::{
        atomic::{AtomicU32, Ordering},
        mpsc, Arc, Mutex,
    },
    thread::{self, JoinHandle},
};

use anyhow::{Context, Result};
use futures_util::StreamExt;
use tracing::{debug, info, warn};
use zbus::{
    connection,
    fdo::RequestNameFlags,
    message::Type as MsgType,
    object_server::SignalEmitter,
    zvariant::{ObjectPath, OwnedValue, Value},
    Connection, MatchRule, Message, MessageStream,
};

use crate::{
    menu::{self, MenuEventKind, MenuNode, RawLayout, MENU_IFACE},
    mpris::{self, MediaPlayer, MprisState, PlaybackStatus},
    tray::{self, Registered, TrayItem, TrayState, Watcher},
    value::Props,
    BusEvent, Command, EventSink, MediaCommand, Options, ScrollOrientation, TrayCommand,
};

const DBUS_NAME: &str = "org.freedesktop.DBus";
const DBUS_PATH: &str = "/org/freedesktop/DBus";
const PROPERTIES_IFACE: &str = "org.freedesktop.DBus.Properties";

/// Delays before re-reading the properties of an item whose first `GetAll` failed. Apps often
/// register their tray item a moment before they finish exporting it.
const ITEM_RETRY_DELAYS: [std::time::Duration; 4] = [
    std::time::Duration::from_millis(250),
    std::time::Duration::from_secs(1),
    std::time::Duration::from_secs(3),
    std::time::Duration::from_secs(10),
];

/// True when a call failed because the object (or its interface) is not exported, as opposed to
/// a timeout or a disconnected peer. GDBus answers `UnknownMethod` for a missing object path.
pub(crate) fn object_gone(e: &zbus::Error) -> bool {
    const GONE: [&str; 3] = [
        "org.freedesktop.DBus.Error.UnknownMethod",
        "org.freedesktop.DBus.Error.UnknownObject",
        "org.freedesktop.DBus.Error.UnknownInterface",
    ];
    match e {
        zbus::Error::MethodError(name, _, _) => GONE.contains(&name.as_str()),
        zbus::Error::FDO(e) => matches!(
            **e,
            zbus::fdo::Error::UnknownMethod(_)
                | zbus::fdo::Error::UnknownObject(_)
                | zbus::fdo::Error::UnknownInterface(_)
        ),
        _ => false,
    }
}

static INSTANCE: AtomicU32 = AtomicU32::new(0);

pub(crate) enum Input {
    Signal(Message),
    Command(Command),
    /// From our watcher object: an item called `RegisterStatusNotifierItem`.
    ItemRegistered {
        bus: String,
        path: String,
    },
    /// From our watcher object: a host called `RegisterStatusNotifierHost`.
    HostRegistered(String),
    /// Timer: read the properties of a tracked item that could not be read yet.
    RetryItem {
        key: String,
        attempt: usize,
    },
    Shutdown,
}

pub(crate) fn spawn(
    opts: Options,
    sink: EventSink,
) -> Result<(async_channel::Sender<Input>, JoinHandle<()>)> {
    let (tx, rx) = async_channel::unbounded();
    let (ready_tx, ready_rx) = mpsc::channel::<Result<()>>();
    let worker_tx = tx.clone();
    let thread = thread::Builder::new()
        .name("edex-desktop-bus".into())
        .spawn(move || {
            async_io::block_on(async move {
                match Worker::new(opts, sink, worker_tx).await {
                    Ok(mut w) => {
                        let _ = ready_tx.send(Ok(()));
                        w.run(rx).await;
                        w.shutdown().await;
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                    }
                }
            })
        })
        .context("spawning the desktop-bus worker")?;
    match ready_rx.recv() {
        Ok(Ok(())) => Ok((tx, thread)),
        Ok(Err(e)) => {
            let _ = thread.join();
            Err(e)
        }
        Err(_) => {
            let _ = thread.join();
            Err(anyhow::anyhow!("desktop-bus worker exited during start-up"))
        }
    }
}

struct PlayerEntry {
    player: MediaPlayer,
    /// Unique name owning the player's bus name.
    owner: String,
}

struct ItemEntry {
    key: String,
    /// Bus name the item registered with (unique or well-known).
    bus: String,
    path: String,
    /// Unique name behind `bus`.
    owner: String,
    item: TrayItem,
    /// `GetAll` succeeded at least once; until then the item is not shown.
    ready: bool,
    menu_open: bool,
    menu: Option<MenuNode>,
}

struct Worker {
    conn: Connection,
    unique: String,
    opts: Options,
    sink: EventSink,
    tx: async_channel::Sender<Input>,
    forwarders: Vec<zbus::Task<()>>,

    players: Vec<PlayerEntry>,
    activity: u64,

    host_name: String,
    owns_watcher: bool,
    registered: Registered,
    items: Vec<ItemEntry>,

    media_dirty: bool,
    tray_dirty: bool,
    menu_dirty: BTreeSet<String>,
}

fn rule(build: impl FnOnce() -> zbus::Result<MatchRule<'static>>) -> Result<MatchRule<'static>> {
    build().context("building a match rule")
}

impl Worker {
    async fn new(opts: Options, sink: EventSink, tx: async_channel::Sender<Input>) -> Result<Self> {
        let builder = match &opts.address {
            Some(addr) => connection::Builder::address(addr.as_str())?,
            None => connection::Builder::session()?,
        };
        let conn = builder
            .method_timeout(opts.method_timeout)
            .build()
            .await
            .context("connecting to the session bus")?;
        let unique = conn
            .unique_name()
            .map(|n| n.to_string())
            .unwrap_or_default();
        let n = INSTANCE.fetch_add(1, Ordering::Relaxed);
        let host_name = if n == 0 {
            format!("org.kde.StatusNotifierHost-{}", std::process::id())
        } else {
            format!("org.kde.StatusNotifierHost-{}-{n}", std::process::id())
        };
        let mut w = Self {
            conn,
            unique,
            opts,
            sink,
            tx,
            forwarders: Vec::new(),
            players: Vec::new(),
            activity: 0,
            host_name,
            owns_watcher: false,
            registered: Arc::new(Mutex::new(Vec::new())),
            items: Vec::new(),
            media_dirty: true,
            tray_dirty: true,
            menu_dirty: BTreeSet::new(),
        };
        w.subscribe().await?;
        if w.opts.mpris {
            w.scan_players().await;
        }
        if w.opts.tray {
            w.start_tray().await?;
        }
        Ok(w)
    }

    /// Subscribe before scanning so nothing between the scan and the subscription is lost.
    async fn subscribe(&mut self) -> Result<()> {
        let signal = || MatchRule::builder().msg_type(MsgType::Signal);
        let mut rules = vec![rule(|| {
            Ok(signal()
                .sender(DBUS_NAME)?
                .interface(DBUS_NAME)?
                .member("NameOwnerChanged")?
                .build())
        })?];
        if self.opts.mpris {
            rules.push(rule(|| {
                Ok(signal()
                    .interface(PROPERTIES_IFACE)?
                    .member("PropertiesChanged")?
                    .path(mpris::OBJECT_PATH)?
                    .build())
            })?);
            rules.push(rule(|| {
                Ok(signal()
                    .interface(mpris::PLAYER_IFACE)?
                    .member("Seeked")?
                    .build())
            })?);
        }
        if self.opts.tray {
            rules.push(rule(|| Ok(signal().interface(tray::ITEM_IFACE)?.build()))?);
            rules.push(rule(|| {
                Ok(signal()
                    .interface(PROPERTIES_IFACE)?
                    .member("PropertiesChanged")?
                    .arg(0, tray::ITEM_IFACE)?
                    .build())
            })?);
            rules.push(rule(|| Ok(signal().interface(MENU_IFACE)?.build()))?);
            rules.push(rule(|| {
                Ok(signal().interface(tray::WATCHER_IFACE)?.build())
            })?);
        }
        for r in rules {
            let mut stream = MessageStream::for_match_rule(r, &self.conn, Some(256))
                .await
                .context("subscribing to signals")?;
            let tx = self.tx.clone();
            let task = self.conn.executor().spawn(
                async move {
                    while let Some(msg) = stream.next().await {
                        match msg {
                            Ok(m) => {
                                if tx.send(Input::Signal(m)).await.is_err() {
                                    break;
                                }
                            }
                            Err(e) => debug!("bad message: {e}"),
                        }
                    }
                },
                "edex-desktop-bus-forward",
            );
            self.forwarders.push(task);
        }
        Ok(())
    }

    async fn run(&mut self, rx: async_channel::Receiver<Input>) {
        self.flush();
        while let Ok(input) = rx.recv().await {
            match input {
                Input::Shutdown => break,
                Input::Signal(msg) => self.on_signal(&msg).await,
                Input::Command(cmd) => self.on_command(cmd).await,
                Input::ItemRegistered { bus, path } => self.on_item_registered(bus, path).await,
                Input::RetryItem { key, attempt } => self.retry_item(&key, attempt).await,
                Input::HostRegistered(name) => {
                    debug!("host registered: {name}");
                    if self.owns_watcher {
                        if let Ok(em) = SignalEmitter::new(&self.conn, tray::WATCHER_PATH) {
                            let _ = Watcher::status_notifier_host_registered(&em).await;
                        }
                    }
                }
            }
            if rx.is_empty() {
                self.flush();
            }
        }
    }

    async fn shutdown(&mut self) {
        self.forwarders.clear();
        if self.owns_watcher {
            let _ = self.conn.release_name(tray::WATCHER_NAME).await;
        }
        if self.opts.tray {
            let _ = self.conn.release_name(self.host_name.as_str()).await;
        }
    }

    fn flush(&mut self) {
        if std::mem::take(&mut self.media_dirty) {
            let players: Vec<MediaPlayer> = self.players.iter().map(|p| p.player.clone()).collect();
            let active = mpris::choose_active(&players);
            (self.sink)(BusEvent::MediaChanged(MprisState { players, active }));
        }
        if std::mem::take(&mut self.tray_dirty) {
            (self.sink)(BusEvent::TrayChanged(TrayState {
                items: self
                    .items
                    .iter()
                    .filter(|i| i.ready)
                    .map(|i| i.item.clone())
                    .collect(),
                owns_watcher: self.owns_watcher,
            }));
        }
        for service in std::mem::take(&mut self.menu_dirty) {
            let menu = self
                .items
                .iter()
                .find(|i| i.key == service && i.menu_open)
                .and_then(|i| i.menu.clone());
            (self.sink)(BusEvent::MenuChanged { service, menu });
        }
    }

    // ---- D-Bus helpers -------------------------------------------------------------------

    async fn call<B>(
        &self,
        dest: &str,
        path: &str,
        iface: &str,
        method: &str,
        body: &B,
    ) -> zbus::Result<Message>
    where
        B: serde::Serialize + zbus::zvariant::DynamicType,
    {
        self.conn
            .call_method(Some(dest), path, Some(iface), method, body)
            .await
    }

    async fn get_all(&self, dest: &str, path: &str, iface: &str) -> zbus::Result<Props> {
        self.call(dest, path, PROPERTIES_IFACE, "GetAll", &(iface,))
            .await?
            .body()
            .deserialize::<Props>()
    }

    async fn get_prop(
        &self,
        dest: &str,
        path: &str,
        iface: &str,
        name: &str,
    ) -> zbus::Result<OwnedValue> {
        self.call(dest, path, PROPERTIES_IFACE, "Get", &(iface, name))
            .await?
            .body()
            .deserialize::<OwnedValue>()
    }

    async fn name_owner(&self, name: &str) -> zbus::Result<String> {
        if name.starts_with(':') {
            // Unique names own themselves, but make sure the peer is still connected.
            let has: bool = self
                .call(DBUS_NAME, DBUS_PATH, DBUS_NAME, "NameHasOwner", &(name,))
                .await?
                .body()
                .deserialize()?;
            return if has {
                Ok(name.to_string())
            } else {
                Err(zbus::Error::Failure(format!("{name} is gone")))
            };
        }
        self.call(DBUS_NAME, DBUS_PATH, DBUS_NAME, "GetNameOwner", &(name,))
            .await?
            .body()
            .deserialize()
    }

    // ---- signals -------------------------------------------------------------------------

    async fn on_signal(&mut self, msg: &Message) {
        let header = msg.header();
        let iface = header
            .interface()
            .map(|i| i.to_string())
            .unwrap_or_default();
        let member = header.member().map(|m| m.to_string()).unwrap_or_default();
        let sender = header.sender().map(|s| s.to_string()).unwrap_or_default();
        let path = header.path().map(|p| p.to_string()).unwrap_or_default();
        let body = msg.body();
        match (iface.as_str(), member.as_str()) {
            (DBUS_NAME, "NameOwnerChanged") => {
                if let Ok((name, old, new)) = body.deserialize::<(String, String, String)>() {
                    self.on_name_owner_changed(&name, &old, &new).await;
                }
            }
            (PROPERTIES_IFACE, "PropertiesChanged") => {
                let Ok((iface, changed, invalidated)) =
                    body.deserialize::<(String, Props, Vec<String>)>()
                else {
                    return;
                };
                if iface == tray::ITEM_IFACE {
                    if self.item_index(&sender, &path).is_some() {
                        self.refresh_item(&sender, &path).await;
                    }
                } else if path == mpris::OBJECT_PATH {
                    self.on_player_props(&sender, &iface, &changed, &invalidated)
                        .await;
                }
            }
            (mpris::PLAYER_IFACE, "Seeked") => {
                if let Ok(pos) = body.deserialize::<i64>() {
                    for p in self.players.iter_mut().filter(|p| p.owner == sender) {
                        p.player.set_position_us(pos);
                        self.media_dirty = true;
                    }
                }
            }
            (tray::ITEM_IFACE, "NewStatus") => {
                let Some(i) = self.item_index(&sender, &path) else {
                    return;
                };
                match body.deserialize::<String>() {
                    Ok(status) => {
                        self.items[i].item.status = tray::ItemStatus::parse(&status);
                        self.tray_dirty = true;
                    }
                    Err(_) => self.refresh_item(&sender, &path).await,
                }
            }
            (tray::ITEM_IFACE, _) => {
                if self.item_index(&sender, &path).is_some() {
                    self.refresh_item(&sender, &path).await;
                }
            }
            (MENU_IFACE, "LayoutUpdated") => {
                if let Some(i) = self.menu_index(&sender, &path) {
                    if self.items[i].menu_open {
                        self.fetch_menu(i).await;
                    }
                }
            }
            (MENU_IFACE, "ItemsPropertiesUpdated") => {
                let Some(i) = self.menu_index(&sender, &path) else {
                    return;
                };
                let Ok((updated, removed)) =
                    body.deserialize::<(menu::UpdatedProps, menu::RemovedProps)>()
                else {
                    return;
                };
                let entry = &mut self.items[i];
                if let (true, Some(root)) = (entry.menu_open, entry.menu.as_mut()) {
                    menu::apply_updates(root, &updated, &removed);
                    self.menu_dirty.insert(entry.key.clone());
                }
            }
            (tray::WATCHER_IFACE, m) if !self.owns_watcher && sender != self.unique => {
                let Ok(service) = body.deserialize::<String>() else {
                    return;
                };
                let Some((bus, path)) = tray::split_service(&service, None) else {
                    return;
                };
                match m {
                    "StatusNotifierItemRegistered" => {
                        self.add_item(bus, path).await;
                    }
                    "StatusNotifierItemUnregistered" => {
                        let key = tray::service_key(&bus, &path);
                        self.remove_items(|i| i.key == key).await;
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    async fn on_name_owner_changed(&mut self, name: &str, _old: &str, new: &str) {
        if self.opts.mpris && name.starts_with(mpris::NAME_PREFIX) {
            if new.is_empty() {
                let before = self.players.len();
                self.players.retain(|p| p.player.bus_name != name);
                if self.players.len() != before {
                    info!("media player gone: {name}");
                    self.media_dirty = true;
                }
            } else {
                self.add_player(name, new).await;
            }
        }
        if !self.opts.tray {
            return;
        }
        if name == tray::WATCHER_NAME && !self.owns_watcher {
            if new.is_empty() {
                // The other watcher left: take over, keeping the items we know.
                self.take_watcher().await;
            } else if new != self.unique {
                self.attach_to_external_watcher().await;
            }
        }
        if new.is_empty() {
            self.remove_items(|i| i.owner == name || i.bus == name)
                .await;
        }
    }

    // ---- MPRIS ---------------------------------------------------------------------------

    async fn scan_players(&mut self) {
        let names: Vec<String> = match self
            .call(DBUS_NAME, DBUS_PATH, DBUS_NAME, "ListNames", &())
            .await
            .and_then(|m| m.body().deserialize())
        {
            Ok(n) => n,
            Err(e) => {
                warn!("ListNames failed: {e}");
                return;
            }
        };
        for name in names.iter().filter(|n| n.starts_with(mpris::NAME_PREFIX)) {
            if let Ok(owner) = self.name_owner(name).await {
                self.add_player(name, &owner).await;
            }
        }
    }

    async fn add_player(&mut self, name: &str, owner: &str) {
        let mut player = MediaPlayer::new(name);
        match self
            .get_all(name, mpris::OBJECT_PATH, mpris::ROOT_IFACE)
            .await
        {
            Ok(p) => player.apply_root(&p),
            Err(e) => debug!("{name}: root properties: {e}"),
        }
        match self
            .get_all(name, mpris::OBJECT_PATH, mpris::PLAYER_IFACE)
            .await
        {
            Ok(p) => {
                player.apply_player(&p);
            }
            Err(e) => debug!("{name}: player properties: {e}"),
        }
        if player.status == PlaybackStatus::Playing {
            self.activity += 1;
            player.activity = self.activity;
        }
        info!("media player: {name} ({})", player.identity);
        let entry = PlayerEntry {
            player,
            owner: owner.to_string(),
        };
        match self.players.iter_mut().find(|p| p.player.bus_name == name) {
            Some(slot) => *slot = entry,
            None => self.players.push(entry),
        }
        self.media_dirty = true;
    }

    async fn on_player_props(
        &mut self,
        sender: &str,
        iface: &str,
        changed: &Props,
        invalidated: &[String],
    ) {
        let names: Vec<String> = self
            .players
            .iter()
            .filter(|p| p.owner == sender)
            .map(|p| p.player.bus_name.clone())
            .collect();
        for name in names {
            let mut props = changed.clone();
            if !invalidated.is_empty() {
                if let Ok(all) = self.get_all(&name, mpris::OBJECT_PATH, iface).await {
                    props.extend(all);
                }
            }
            let mut fetch_position = false;
            {
                let Some(entry) = self.players.iter_mut().find(|p| p.player.bus_name == name)
                else {
                    continue;
                };
                let p = &mut entry.player;
                if iface == mpris::ROOT_IFACE {
                    p.apply_root(&props);
                } else if iface == mpris::PLAYER_IFACE {
                    let was = p.status;
                    let stale = p.apply_player(&props);
                    if p.status == PlaybackStatus::Playing && was != PlaybackStatus::Playing {
                        self.activity += 1;
                        p.activity = self.activity;
                    }
                    fetch_position = stale && !props.contains_key("Position");
                } else {
                    continue;
                }
            }
            if fetch_position {
                if let Ok(v) = self
                    .get_prop(&name, mpris::OBJECT_PATH, mpris::PLAYER_IFACE, "Position")
                    .await
                {
                    if let (Some(us), Some(entry)) = (
                        crate::value::int(&v),
                        self.players.iter_mut().find(|p| p.player.bus_name == name),
                    ) {
                        entry.player.set_position_us(us);
                    }
                }
            }
            self.media_dirty = true;
        }
    }

    async fn on_media_command(&mut self, player: Option<String>, cmd: MediaCommand) {
        let name = match player {
            Some(p) => p,
            None => match mpris::choose_active(
                &self
                    .players
                    .iter()
                    .map(|p| p.player.clone())
                    .collect::<Vec<_>>(),
            ) {
                Some(p) => p,
                None => return,
            },
        };
        let Some(entry) = self.players.iter().find(|p| p.player.bus_name == name) else {
            warn!("media command for unknown player {name}");
            return;
        };
        let path = mpris::OBJECT_PATH;
        let piface = mpris::PLAYER_IFACE;
        let res = match cmd {
            MediaCommand::PlayPause => self.call(&name, path, piface, "PlayPause", &()).await,
            MediaCommand::Play => self.call(&name, path, piface, "Play", &()).await,
            MediaCommand::Pause => self.call(&name, path, piface, "Pause", &()).await,
            MediaCommand::Stop => self.call(&name, path, piface, "Stop", &()).await,
            MediaCommand::Next => self.call(&name, path, piface, "Next", &()).await,
            MediaCommand::Previous => self.call(&name, path, piface, "Previous", &()).await,
            MediaCommand::Seek(offset) => self.call(&name, path, piface, "Seek", &(offset,)).await,
            MediaCommand::SetPosition(pos) => {
                let Some(track) = entry
                    .player
                    .track_id
                    .as_deref()
                    .and_then(|t| ObjectPath::try_from(t).ok())
                else {
                    warn!("{name}: SetPosition needs a track id");
                    return;
                };
                let us = i64::try_from(pos.as_micros()).unwrap_or(i64::MAX);
                self.call(&name, path, piface, "SetPosition", &(track, us))
                    .await
            }
            MediaCommand::Raise => {
                self.call(&name, path, mpris::ROOT_IFACE, "Raise", &())
                    .await
            }
            MediaCommand::Select => {
                self.activity += 1;
                let a = self.activity;
                if let Some(e) = self.players.iter_mut().find(|p| p.player.bus_name == name) {
                    e.player.activity = a;
                }
                self.media_dirty = true;
                return;
            }
        };
        if let Err(e) = res {
            warn!("{name}: {cmd:?} failed: {e}");
        }
    }

    // ---- tray ----------------------------------------------------------------------------

    async fn start_tray(&mut self) -> Result<()> {
        self.conn
            .object_server()
            .at(
                tray::WATCHER_PATH,
                Watcher {
                    registered: self.registered.clone(),
                    tx: self.tx.clone(),
                },
            )
            .await
            .context("serving the StatusNotifierWatcher object")?;
        if let Err(e) = self
            .conn
            .request_name_with_flags(self.host_name.as_str(), RequestNameFlags::DoNotQueue.into())
            .await
        {
            warn!("could not own {}: {e}", self.host_name);
        }
        if !self.take_watcher().await {
            self.attach_to_external_watcher().await;
        }
        Ok(())
    }

    /// Try to own the watcher name. On success every known item is listed as registered.
    async fn take_watcher(&mut self) -> bool {
        match self
            .conn
            .request_name_with_flags(tray::WATCHER_NAME, RequestNameFlags::DoNotQueue.into())
            .await
        {
            Ok(_) => {
                info!("owning {}", tray::WATCHER_NAME);
                self.owns_watcher = true;
                *self.registered.lock().unwrap() =
                    self.items.iter().map(|i| i.key.clone()).collect();
                if let Ok(em) = SignalEmitter::new(&self.conn, tray::WATCHER_PATH) {
                    let _ = Watcher::status_notifier_host_registered(&em).await;
                }
                self.registered_changed().await;
                self.tray_dirty = true;
                true
            }
            Err(e) => {
                info!(
                    "{} is owned by another process ({e}); acting as a tray host only",
                    tray::WATCHER_NAME
                );
                false
            }
        }
    }

    async fn attach_to_external_watcher(&mut self) {
        let (n, p, i) = (tray::WATCHER_NAME, tray::WATCHER_PATH, tray::WATCHER_IFACE);
        if let Err(e) = self
            .call(
                n,
                p,
                i,
                "RegisterStatusNotifierHost",
                &(self.host_name.as_str(),),
            )
            .await
        {
            warn!("RegisterStatusNotifierHost failed: {e}");
        }
        let services: Vec<String> = match self
            .get_prop(n, p, i, "RegisteredStatusNotifierItems")
            .await
        {
            Ok(v) => crate::value::strings(&v),
            Err(e) => {
                warn!("reading RegisteredStatusNotifierItems failed: {e}");
                return;
            }
        };
        let mut keys = Vec::new();
        for s in services {
            if let Some((bus, path)) = tray::split_service(&s, None) {
                keys.push(tray::service_key(&bus, &path));
                self.add_item(bus, path).await;
            }
        }
        self.remove_items(|i| !keys.contains(&i.key)).await;
        self.tray_dirty = true;
    }

    async fn on_item_registered(&mut self, bus: String, path: String) {
        let key = tray::service_key(&bus, &path);
        if self.add_item(bus, path).await {
            if self.owns_watcher {
                if let Ok(em) = SignalEmitter::new(&self.conn, tray::WATCHER_PATH) {
                    let _ = Watcher::status_notifier_item_registered(&em, &key).await;
                }
                self.registered_changed().await;
            }
        } else {
            self.registered.lock().unwrap().retain(|k| *k != key);
        }
    }

    /// Track an item; returns false if its owner is gone.
    async fn add_item(&mut self, bus: String, path: String) -> bool {
        let key = tray::service_key(&bus, &path);
        if let Some(entry) = self.items.iter().find(|i| i.key == key) {
            // Re-registration (the app re-created its icon, or registered before exporting the
            // object the first time): re-read the properties instead of keeping stale ones.
            let (owner, path) = (entry.owner.clone(), entry.path.clone());
            let res = self.get_all(&owner, &path, tray::ITEM_IFACE).await;
            if let Some(entry) = self.items.iter_mut().find(|i| i.key == key) {
                match res {
                    Ok(props) => {
                        entry.item.apply(&props, self.opts.icon_size);
                        entry.ready = true;
                    }
                    Err(e) => {
                        debug!("tray item {key}: reading properties failed, will retry: {e}");
                        entry.ready = false;
                        self.schedule_item_retry(&key, 0);
                    }
                }
                self.tray_dirty = true;
            }
            return true;
        }
        let owner = match self.name_owner(&bus).await {
            Ok(o) => o,
            Err(e) => {
                debug!("tray item {key} has no owner: {e}");
                return false;
            }
        };
        let mut item = TrayItem {
            service: key.clone(),
            ..Default::default()
        };
        let ready = match self.get_all(&owner, &path, tray::ITEM_IFACE).await {
            Ok(props) => {
                item.apply(&props, self.opts.icon_size);
                true
            }
            Err(e) => {
                debug!("tray item {key}: reading properties failed, will retry: {e}");
                self.schedule_item_retry(&key, 0);
                false
            }
        };
        info!("tray item: {key} ({})", item.id);
        self.items.push(ItemEntry {
            key,
            bus,
            path,
            owner,
            item,
            ready,
            menu_open: false,
            menu: None,
        });
        self.tray_dirty = true;
        true
    }

    fn schedule_item_retry(&self, key: &str, attempt: usize) {
        let Some(delay) = ITEM_RETRY_DELAYS.get(attempt).copied() else {
            return;
        };
        let tx = self.tx.clone();
        let key = key.to_string();
        self.conn
            .executor()
            .spawn(
                async move {
                    async_io::Timer::after(delay).await;
                    let _ = tx.send(Input::RetryItem { key, attempt }).await;
                },
                "edex-desktop-bus-retry",
            )
            .detach();
    }

    /// Re-read the properties of an item that is tracked but not shown yet.
    async fn retry_item(&mut self, key: &str, attempt: usize) {
        let Some(entry) = self.items.iter().find(|i| i.key == key && !i.ready) else {
            return;
        };
        let (owner, path) = (entry.owner.clone(), entry.path.clone());
        match self.get_all(&owner, &path, tray::ITEM_IFACE).await {
            Ok(props) => {
                if let Some(entry) = self.items.iter_mut().find(|i| i.key == key) {
                    entry.item.apply(&props, self.opts.icon_size);
                    entry.ready = true;
                    info!("tray item ready: {key} ({})", entry.item.id);
                    self.tray_dirty = true;
                }
            }
            Err(e) if attempt + 1 < ITEM_RETRY_DELAYS.len() => {
                debug!("tray item {key}: reading properties failed, will retry: {e}");
                self.schedule_item_retry(key, attempt + 1);
            }
            Err(e) => warn!(
                "tray item {key}: reading properties failed: {e}; \
                 hidden until it announces a change"
            ),
        }
    }

    async fn remove_items(&mut self, pred: impl Fn(&ItemEntry) -> bool) {
        let (gone, keep): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.items).into_iter().partition(pred);
        self.items = keep;
        if gone.is_empty() {
            return;
        }
        self.tray_dirty = true;
        for entry in gone {
            info!("tray item gone: {}", entry.key);
            if entry.menu_open {
                self.menu_dirty.insert(entry.key.clone());
            }
            if self.owns_watcher {
                self.registered.lock().unwrap().retain(|k| *k != entry.key);
                if let Ok(em) = SignalEmitter::new(&self.conn, tray::WATCHER_PATH) {
                    let _ = Watcher::status_notifier_item_unregistered(&em, &entry.key).await;
                }
            }
        }
        if self.owns_watcher {
            self.registered_changed().await;
        }
    }

    /// Emit `PropertiesChanged` for `RegisteredStatusNotifierItems`.
    async fn registered_changed(&self) {
        if let Ok(iref) = self
            .conn
            .object_server()
            .interface::<_, Watcher>(tray::WATCHER_PATH)
            .await
        {
            let _ = iref
                .get()
                .await
                .registered_status_notifier_items_changed(iref.signal_emitter())
                .await;
        }
    }

    fn item_index(&self, owner: &str, path: &str) -> Option<usize> {
        self.items
            .iter()
            .position(|i| i.owner == owner && i.path == path)
    }

    fn menu_index(&self, owner: &str, path: &str) -> Option<usize> {
        self.items
            .iter()
            .position(|i| i.owner == owner && i.item.menu.as_deref() == Some(path))
    }

    async fn refresh_item(&mut self, owner: &str, path: &str) {
        match self.get_all(owner, path, tray::ITEM_IFACE).await {
            Ok(props) => {
                if let Some(i) = self.item_index(owner, path) {
                    let size = self.opts.icon_size;
                    let entry = &mut self.items[i];
                    entry.item.apply(&props, size);
                    entry.ready = true;
                    self.tray_dirty = true;
                }
            }
            Err(e)
                if object_gone(&e)
                    && self
                        .item_index(owner, path)
                        .is_some_and(|i| self.items[i].ready) =>
            {
                // The app withdrew the item object but kept its bus connection (no
                // NameOwnerChanged will come): drop the stale icon.
                debug!("tray item {owner}{path} no longer exported: {e}");
                self.remove_items(|i| i.owner == owner && i.path == path)
                    .await;
            }
            Err(e) => debug!("refreshing tray item {owner}{path}: {e}"),
        }
    }

    async fn fetch_menu(&mut self, i: usize) {
        let entry = &self.items[i];
        let key = entry.key.clone();
        let Some(path) = entry.item.menu.clone() else {
            self.items[i].menu = None;
            self.menu_dirty.insert(key);
            return;
        };
        let owner = entry.owner.clone();
        let res = self
            .call(
                &owner,
                &path,
                MENU_IFACE,
                "GetLayout",
                &(0i32, -1i32, Vec::<String>::new()),
            )
            .await
            .and_then(|m| m.body().deserialize::<(u32, RawLayout)>());
        let menu = match res {
            Ok((_rev, raw)) => Some(raw.into_node()),
            Err(e) => {
                warn!("{key}: GetLayout failed: {e}");
                None
            }
        };
        // The item may have vanished while we waited.
        if let Some(entry) = self.items.iter_mut().find(|e| e.key == key) {
            entry.menu = menu;
            self.menu_dirty.insert(key);
        }
    }

    async fn on_tray_command(&mut self, service: String, cmd: TrayCommand) {
        let Some(i) = self.items.iter().position(|e| e.key == service) else {
            warn!("tray command for unknown item {service}");
            return;
        };
        let (owner, path) = (self.items[i].owner.clone(), self.items[i].path.clone());
        let menu_path = self.items[i].item.menu.clone();
        let iface = tray::ITEM_IFACE;
        let res = match cmd {
            TrayCommand::Activate { x, y } => {
                self.call(&owner, &path, iface, "Activate", &(x, y)).await
            }
            TrayCommand::SecondaryActivate { x, y } => {
                self.call(&owner, &path, iface, "SecondaryActivate", &(x, y))
                    .await
            }
            TrayCommand::ContextMenu { x, y } => {
                self.call(&owner, &path, iface, "ContextMenu", &(x, y))
                    .await
            }
            TrayCommand::Scroll { delta, orientation } => {
                let o = match orientation {
                    ScrollOrientation::Vertical => "vertical",
                    ScrollOrientation::Horizontal => "horizontal",
                };
                self.call(&owner, &path, iface, "Scroll", &(delta, o)).await
            }
            TrayCommand::OpenMenu => {
                self.items[i].menu_open = true;
                if let Some(mp) = &menu_path {
                    // Best effort: many menus do not care.
                    let _ = self
                        .call(&owner, mp, MENU_IFACE, "AboutToShow", &(0i32,))
                        .await;
                    let _ = self.menu_event(&owner, mp, 0, MenuEventKind::Opened).await;
                }
                self.fetch_menu(i).await;
                return;
            }
            TrayCommand::MenuAboutToShow(id) => {
                let Some(mp) = &menu_path else { return };
                match self
                    .call(&owner, mp, MENU_IFACE, "AboutToShow", &(id,))
                    .await
                {
                    Ok(reply) => {
                        if reply.body().deserialize::<bool>().unwrap_or(false)
                            && self.items[i].menu_open
                        {
                            self.fetch_menu(i).await;
                        }
                        Ok(reply)
                    }
                    Err(e) => Err(e),
                }
            }
            TrayCommand::MenuEvent { id, kind } => {
                let Some(mp) = &menu_path else { return };
                self.menu_event(&owner, mp, id, kind).await
            }
            TrayCommand::CloseMenu => {
                let entry = &mut self.items[i];
                let was_open = std::mem::take(&mut entry.menu_open);
                entry.menu = None;
                self.menu_dirty.insert(service.clone());
                match (&menu_path, was_open) {
                    (Some(mp), true) => self.menu_event(&owner, mp, 0, MenuEventKind::Closed).await,
                    _ => return,
                }
            }
        };
        if let Err(e) = res {
            warn!("{service}: tray command failed: {e}");
        }
    }

    async fn menu_event(
        &self,
        owner: &str,
        menu_path: &str,
        id: i32,
        kind: MenuEventKind,
    ) -> zbus::Result<Message> {
        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as u32)
            .unwrap_or(0);
        self.call(
            owner,
            menu_path,
            MENU_IFACE,
            "Event",
            &(id, kind.as_str(), Value::I32(0), timestamp),
        )
        .await
    }

    async fn on_command(&mut self, cmd: Command) {
        match cmd {
            Command::Media { player, cmd } => self.on_media_command(player, cmd).await,
            Command::Tray { service, cmd } => self.on_tray_command(service, cmd).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::object_gone;

    #[test]
    fn classifies_missing_objects() {
        let fdo = |e: zbus::fdo::Error| zbus::Error::FDO(Box::new(e));
        assert!(object_gone(&fdo(zbus::fdo::Error::UnknownMethod(
            "x".into()
        ))));
        assert!(object_gone(&fdo(zbus::fdo::Error::UnknownObject(
            "x".into()
        ))));
        assert!(object_gone(&fdo(zbus::fdo::Error::UnknownInterface(
            "x".into()
        ))));
        assert!(!object_gone(&fdo(zbus::fdo::Error::NoReply("x".into()))));
        assert!(!object_gone(&zbus::Error::InputOutput(
            std::io::Error::other("timeout").into()
        )));
    }
}
