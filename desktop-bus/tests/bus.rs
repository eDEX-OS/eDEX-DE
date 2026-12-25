//! End-to-end tests against a private `dbus-daemon`: fake MPRIS players, fake StatusNotifierItems
//! with a dbusmenu, and a fake foreign watcher, all served by the test itself.

use std::{
    collections::HashMap,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{mpsc, Arc, Mutex},
    time::{Duration, Instant},
};

use desktop_bus::{
    menu::RawLayout, BusEvent, DesktopBus, ItemStatus, MediaCommand, MenuItemType, MenuNode,
    MprisState, Options, PlaybackStatus, ScrollOrientation, ToggleType, TrayState,
};
use zbus::{
    blocking::{connection, Connection},
    interface,
    object_server::SignalEmitter,
    zvariant::{OwnedObjectPath, OwnedValue, StructureBuilder, Value},
};

const TIMEOUT: Duration = Duration::from_secs(15);

// ---- harness ------------------------------------------------------------------------------

struct PrivateBus {
    daemon: Child,
    dir: PathBuf,
    address: String,
}

impl PrivateBus {
    /// `None` (and the test is skipped) when dbus-daemon is not installed.
    fn start(tag: &str) -> Option<Self> {
        if Command::new("dbus-daemon")
            .arg("--version")
            .output()
            .is_err()
        {
            eprintln!("skipping: dbus-daemon not installed");
            return None;
        }
        let dir =
            std::env::temp_dir().join(format!("edex-desktop-bus-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let address = format!("unix:path={}/bus", dir.display());
        let daemon = Command::new("dbus-daemon")
            .args([
                "--session",
                "--nofork",
                "--nopidfile",
                &format!("--address={address}"),
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let socket = dir.join("bus");
        let deadline = Instant::now() + Duration::from_secs(20);
        while !socket.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(socket.exists(), "dbus-daemon did not create its socket");
        Some(Self {
            daemon,
            dir,
            address,
        })
    }

    fn builder(&self) -> connection::Builder<'static> {
        connection::Builder::address(self.address.as_str()).unwrap()
    }

    fn start_shell(&self, mpris: bool, tray: bool) -> (DesktopBus, mpsc::Receiver<BusEvent>) {
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let bus = DesktopBus::start_with(
            Options {
                address: Some(self.address.clone()),
                mpris,
                tray,
                icon_size: 24,
                ..Options::default()
            },
            Arc::new(move |e| {
                let _ = tx.lock().unwrap().send(e);
            }),
        )
        .expect("start desktop-bus");
        (bus, rx)
    }
}

impl Drop for PrivateBus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Wait for the first event for which `f` returns `Some`.
fn wait<T>(
    rx: &mpsc::Receiver<BusEvent>,
    what: &str,
    mut f: impl FnMut(&BusEvent) -> Option<T>,
) -> T {
    let deadline = Instant::now() + TIMEOUT;
    let mut last = None;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(ev) => {
                if let Some(t) = f(&ev) {
                    return t;
                }
                last = Some(ev);
            }
            Err(_) => panic!("timed out waiting for {what}; last event: {last:#?}"),
        }
    }
}

fn wait_media(
    rx: &mpsc::Receiver<BusEvent>,
    what: &str,
    f: impl Fn(&MprisState) -> bool,
) -> MprisState {
    wait(rx, what, |e| match e {
        BusEvent::MediaChanged(s) if f(s) => Some(s.clone()),
        _ => None,
    })
}

fn wait_tray(
    rx: &mpsc::Receiver<BusEvent>,
    what: &str,
    f: impl Fn(&TrayState) -> bool,
) -> TrayState {
    wait(rx, what, |e| match e {
        BusEvent::TrayChanged(s) if f(s) => Some(s.clone()),
        _ => None,
    })
}

fn wait_menu(
    rx: &mpsc::Receiver<BusEvent>,
    what: &str,
    f: impl Fn(Option<&MenuNode>) -> bool,
) -> Option<MenuNode> {
    wait(rx, what, |e| match e {
        BusEvent::MenuChanged { menu, .. } if f(menu.as_ref()) => Some(menu.clone()),
        _ => None,
    })
}

type Calls = Arc<Mutex<Vec<String>>>;

fn wait_call(calls: &Calls, expected: &str) {
    let deadline = Instant::now() + TIMEOUT;
    while Instant::now() < deadline {
        if calls.lock().unwrap().iter().any(|c| c == expected) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!(
        "{expected:?} never arrived; calls: {:?}",
        calls.lock().unwrap()
    );
}

fn ov(v: Value<'_>) -> OwnedValue {
    OwnedValue::try_from(v).unwrap()
}

// ---- fake MPRIS player ----------------------------------------------------------------------

struct FakeRoot {
    identity: String,
    calls: Calls,
}

#[interface(name = "org.mpris.MediaPlayer2")]
impl FakeRoot {
    fn raise(&self) {
        self.calls.lock().unwrap().push("Raise".into());
    }

    #[zbus(property)]
    fn identity(&self) -> String {
        self.identity.clone()
    }

    #[zbus(property)]
    fn can_raise(&self) -> bool {
        true
    }
}

struct FakePlayer {
    status: String,
    title: String,
    position: i64,
    calls: Calls,
}

#[interface(name = "org.mpris.MediaPlayer2.Player")]
impl FakePlayer {
    async fn play_pause(&mut self, #[zbus(signal_emitter)] em: SignalEmitter<'_>) {
        self.calls.lock().unwrap().push("PlayPause".into());
        self.status = if self.status == "Playing" {
            "Paused".into()
        } else {
            "Playing".into()
        };
        let _ = self.playback_status_changed(&em).await;
    }

    fn next(&self) {
        self.calls.lock().unwrap().push("Next".into());
    }

    fn previous(&self) {
        self.calls.lock().unwrap().push("Previous".into());
    }

    async fn seek(&mut self, offset: i64, #[zbus(signal_emitter)] em: SignalEmitter<'_>) {
        self.calls.lock().unwrap().push(format!("Seek {offset}"));
        self.position += offset;
        let _ = Self::seeked(&em, self.position).await;
    }

    fn set_position(&self, track: OwnedObjectPath, position: i64) {
        self.calls
            .lock()
            .unwrap()
            .push(format!("SetPosition {} {position}", track.as_str()));
    }

    #[zbus(signal)]
    async fn seeked(em: &SignalEmitter<'_>, position: i64) -> zbus::Result<()>;

    #[zbus(property)]
    fn playback_status(&self) -> String {
        self.status.clone()
    }

    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, OwnedValue> {
        let mut m = HashMap::new();
        m.insert(
            "xesam:title".to_string(),
            ov(Value::from(self.title.as_str())),
        );
        m.insert(
            "xesam:artist".to_string(),
            ov(Value::from(vec!["Ann", "Bo"])),
        );
        m.insert("xesam:album".to_string(), ov(Value::from("Album")));
        m.insert("mpris:length".to_string(), ov(Value::I64(200_000_000)));
        m.insert(
            "mpris:artUrl".to_string(),
            ov(Value::from("file:///tmp/art.png")),
        );
        m.insert(
            "mpris:trackid".to_string(),
            ov(Value::from(
                zbus::zvariant::ObjectPath::try_from("/org/mpris/track/1").unwrap(),
            )),
        );
        m
    }

    #[zbus(property)]
    fn position(&self) -> i64 {
        self.position
    }

    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn can_pause(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_play(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_seek(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_control(&self) -> bool {
        true
    }
}

fn fake_player(bus: &PrivateBus, short: &str, status: &str, calls: &Calls) -> Connection {
    bus.builder()
        .name(format!("org.mpris.MediaPlayer2.{short}"))
        .unwrap()
        .serve_at(
            "/org/mpris/MediaPlayer2",
            FakeRoot {
                identity: format!("Fake {short}"),
                calls: calls.clone(),
            },
        )
        .unwrap()
        .serve_at(
            "/org/mpris/MediaPlayer2",
            FakePlayer {
                status: status.into(),
                title: "First".into(),
                position: 1_000_000,
                calls: calls.clone(),
            },
        )
        .unwrap()
        .build()
        .unwrap()
}

#[test]
fn mpris_players_are_tracked_and_controlled() {
    let Some(bus) = PrivateBus::start("mpris") else {
        return;
    };
    let alpha_calls = Calls::default();
    let alpha = fake_player(&bus, "alpha", "Paused", &alpha_calls);
    const ALPHA: &str = "org.mpris.MediaPlayer2.alpha";
    const BETA: &str = "org.mpris.MediaPlayer2.beta";

    let (shell, rx) = bus.start_shell(true, false);

    // Discovery of a player that existed before start-up, with its properties.
    let st = wait_media(&rx, "alpha discovered", |s| s.players.len() == 1);
    let a = &st.players[0];
    assert_eq!(a.bus_name, ALPHA);
    assert_eq!(a.identity, "Fake alpha");
    assert_eq!(a.status, PlaybackStatus::Paused);
    assert_eq!(a.title, "First");
    assert_eq!(a.artist, "Ann, Bo");
    assert_eq!(a.album, "Album");
    assert_eq!(a.art_url.as_deref(), Some("file:///tmp/art.png"));
    assert_eq!(a.length, Some(Duration::from_secs(200)));
    assert_eq!(a.position, Duration::from_secs(1));
    assert!(a.can_go_next && !a.can_go_previous && a.can_pause && a.can_raise);
    assert_eq!(st.active.as_deref(), Some(ALPHA));

    // Commands reach the player; its PropertiesChanged comes back as an event.
    shell.play_pause(None);
    wait_call(&alpha_calls, "PlayPause");
    wait_media(&rx, "alpha playing", |s| {
        s.active_player().map(|p| p.status) == Some(PlaybackStatus::Playing)
    });

    // A player appearing later is discovered through NameOwnerChanged.
    let beta_calls = Calls::default();
    let beta = fake_player(&bus, "beta", "Paused", &beta_calls);
    let st = wait_media(&rx, "beta discovered", |s| s.players.len() == 2);
    assert_eq!(
        st.active.as_deref(),
        Some(ALPHA),
        "alpha is still the one playing"
    );

    // The most recently started player becomes active.
    shell.play_pause(Some(BETA));
    wait_media(&rx, "beta active", |s| s.active.as_deref() == Some(BETA));

    shell.next(Some(ALPHA));
    wait_call(&alpha_calls, "Next");
    shell.media(Some(ALPHA), MediaCommand::Previous);
    wait_call(&alpha_calls, "Previous");
    shell.set_position(Some(ALPHA), Duration::from_secs(30));
    wait_call(&alpha_calls, "SetPosition /org/mpris/track/1 30000000");
    shell.raise(Some(ALPHA));
    wait_call(&alpha_calls, "Raise");

    // Seeked updates the sampled position.
    shell.seek(None, 5_000_000);
    wait_call(&beta_calls, "Seek 5000000");
    wait_media(&rx, "beta seeked", |s| {
        s.players
            .iter()
            .any(|p| p.bus_name == BETA && p.position >= Duration::from_secs(6))
    });

    // Property changes made by the player itself (new track).
    {
        let iref = alpha
            .object_server()
            .interface::<_, FakePlayer>("/org/mpris/MediaPlayer2")
            .unwrap();
        iref.get_mut().title = "Second".into();
        zbus::block_on(iref.get().metadata_changed(iref.signal_emitter())).unwrap();
    }
    wait_media(&rx, "alpha new track", |s| {
        s.players
            .iter()
            .any(|p| p.bus_name == ALPHA && p.title == "Second")
    });

    // Select pins a player.
    shell.media(Some(ALPHA), MediaCommand::Select);
    wait_media(&rx, "alpha selected", |s| {
        s.active.as_deref() == Some(ALPHA)
    });

    // A player leaving the bus disappears.
    drop(alpha);
    let st = wait_media(&rx, "alpha gone", |s| s.players.len() == 1);
    assert_eq!(st.active.as_deref(), Some(BETA));
    drop(beta);
    let st = wait_media(&rx, "beta gone", |s| s.players.is_empty());
    assert_eq!(st.active, None);
    drop(shell);
}

// ---- fake StatusNotifierItem + dbusmenu -------------------------------------------------

struct FakeItem {
    id: String,
    title: String,
    calls: Calls,
}

type RawPixmaps = Vec<(i32, i32, Vec<u8>)>;

#[interface(name = "org.kde.StatusNotifierItem")]
impl FakeItem {
    fn activate(&self, x: i32, y: i32) {
        self.calls.lock().unwrap().push(format!("Activate {x} {y}"));
    }

    fn secondary_activate(&self, x: i32, y: i32) {
        self.calls
            .lock()
            .unwrap()
            .push(format!("SecondaryActivate {x} {y}"));
    }

    fn context_menu(&self, x: i32, y: i32) {
        self.calls
            .lock()
            .unwrap()
            .push(format!("ContextMenu {x} {y}"));
    }

    fn scroll(&self, delta: i32, orientation: String) {
        self.calls
            .lock()
            .unwrap()
            .push(format!("Scroll {delta} {orientation}"));
    }

    #[zbus(signal)]
    async fn new_title(em: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn new_status(em: &SignalEmitter<'_>, status: &str) -> zbus::Result<()>;

    #[zbus(property)]
    fn id(&self) -> String {
        self.id.clone()
    }

    #[zbus(property)]
    fn category(&self) -> String {
        "ApplicationStatus".into()
    }

    #[zbus(property)]
    fn title(&self) -> String {
        self.title.clone()
    }

    #[zbus(property)]
    fn status(&self) -> String {
        "Active".into()
    }

    #[zbus(property)]
    fn icon_name(&self) -> String {
        "fake-icon".into()
    }

    #[zbus(property)]
    fn icon_theme_path(&self) -> String {
        "/opt/fake/icons".into()
    }

    #[zbus(property)]
    fn icon_pixmap(&self) -> RawPixmaps {
        vec![
            (16, 16, [255, 1, 2, 3].repeat(256)),
            (32, 32, [0x80, 0x10, 0x20, 0x30].repeat(1024)),
        ]
    }

    #[zbus(property)]
    fn tool_tip(&self) -> (String, RawPixmaps, String, String) {
        (String::new(), Vec::new(), "Tip".into(), "Body text".into())
    }

    #[zbus(property)]
    fn menu(&self) -> OwnedObjectPath {
        OwnedObjectPath::try_from("/MenuBar").unwrap()
    }

    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        false
    }
}

struct FakeMenu {
    first_label: String,
    extra: bool,
    calls: Calls,
}

fn node(id: i32, props: Vec<(&str, Value<'static>)>, children: Vec<OwnedValue>) -> OwnedValue {
    let props: HashMap<String, OwnedValue> = props
        .into_iter()
        .map(|(k, v)| (k.to_string(), ov(v)))
        .collect();
    let s = StructureBuilder::new()
        .add_field(id)
        .add_field(props)
        .add_field(children)
        .build()
        .unwrap();
    ov(Value::from(s))
}

#[interface(name = "com.canonical.dbusmenu")]
impl FakeMenu {
    fn get_layout(&self, parent: i32, _depth: i32, _props: Vec<String>) -> (u32, RawLayout) {
        assert_eq!(parent, 0);
        let mut children = vec![
            node(
                1,
                vec![
                    ("label", Value::from(self.first_label.clone())),
                    ("toggle-type", Value::from("checkmark")),
                    ("toggle-state", Value::I32(1)),
                ],
                vec![],
            ),
            node(2, vec![("type", Value::from("separator"))], vec![]),
            node(
                3,
                vec![
                    ("label", Value::from("_More")),
                    ("children-display", Value::from("submenu")),
                ],
                vec![node(
                    4,
                    vec![
                        ("label", Value::from("Hidden")),
                        ("visible", Value::Bool(false)),
                    ],
                    vec![],
                )],
            ),
        ];
        if self.extra {
            children.push(node(5, vec![("label", Value::from("Quit"))], vec![]));
        }
        let mut root_props = HashMap::new();
        root_props.insert("children-display".to_string(), ov(Value::from("submenu")));
        (1, RawLayout(0, root_props, children))
    }

    fn about_to_show(&self, id: i32) -> bool {
        self.calls.lock().unwrap().push(format!("AboutToShow {id}"));
        false
    }

    fn event(&self, id: i32, kind: String, _data: OwnedValue, _timestamp: u32) {
        self.calls
            .lock()
            .unwrap()
            .push(format!("Event {id} {kind}"));
    }

    #[zbus(signal)]
    async fn layout_updated(em: &SignalEmitter<'_>, revision: u32, parent: i32)
        -> zbus::Result<()>;

    #[allow(clippy::type_complexity)]
    #[zbus(signal)]
    async fn items_properties_updated(
        em: &SignalEmitter<'_>,
        updated: Vec<(i32, HashMap<String, OwnedValue>)>,
        removed: Vec<(i32, Vec<String>)>,
    ) -> zbus::Result<()>;

    #[zbus(property)]
    fn version(&self) -> u32 {
        3
    }
}

/// Serve an item (and its menu) on a new connection; `name` optionally owns a well-known name.
fn fake_item(
    bus: &PrivateBus,
    name: Option<&str>,
    path: &str,
    id: &str,
    calls: &Calls,
) -> Connection {
    let mut b = bus.builder();
    if let Some(n) = name {
        b = b.name(n.to_string()).unwrap();
    }
    b.serve_at(
        path.to_string(),
        FakeItem {
            id: id.into(),
            title: format!("{id} title"),
            calls: calls.clone(),
        },
    )
    .unwrap()
    .serve_at(
        "/MenuBar",
        FakeMenu {
            first_label: "_Open".into(),
            extra: false,
            calls: calls.clone(),
        },
    )
    .unwrap()
    .build()
    .unwrap()
}

fn register_item(conn: &Connection, service: &str) {
    conn.call_method(
        Some("org.kde.StatusNotifierWatcher"),
        "/StatusNotifierWatcher",
        Some("org.kde.StatusNotifierWatcher"),
        "RegisterStatusNotifierItem",
        &(service,),
    )
    .unwrap();
}

fn registered_items(conn: &Connection) -> Vec<String> {
    let reply = conn
        .call_method(
            Some("org.kde.StatusNotifierWatcher"),
            "/StatusNotifierWatcher",
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(
                "org.kde.StatusNotifierWatcher",
                "RegisteredStatusNotifierItems",
            ),
        )
        .unwrap();
    let v: OwnedValue = reply.body().deserialize().unwrap();
    Vec::<String>::try_from(v).unwrap()
}

#[test]
fn tray_watcher_items_and_menus() {
    let Some(bus) = PrivateBus::start("tray") else {
        return;
    };
    let (shell, rx) = bus.start_shell(false, true);
    let st = wait_tray(&rx, "watcher owned", |s| s.owns_watcher);
    assert!(st.items.is_empty());

    // Item 1 registers by well-known name.
    let calls = Calls::default();
    let name = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
    let item = fake_item(&bus, Some(&name), "/StatusNotifierItem", "fake-one", &calls);
    register_item(&item, &name);
    let key = format!("{name}/StatusNotifierItem");
    let st = wait_tray(&rx, "item registered", |s| s.items.len() == 1);
    let it = &st.items[0];
    assert_eq!(it.service, key);
    assert_eq!(it.id, "fake-one");
    assert_eq!(it.title, "fake-one title");
    assert_eq!(it.category, "ApplicationStatus");
    assert_eq!(it.status, ItemStatus::Active);
    assert_eq!(it.icon_name, "fake-icon");
    assert_eq!(it.icon_theme_path, "/opt/fake/icons");
    let icon = it.icon.as_ref().expect("pixmap");
    assert_eq!(
        (icon.width, icon.height),
        (32, 32),
        "smallest pixmap >= 24px"
    );
    assert_eq!(&icon.rgba[..4], &[0x10, 0x20, 0x30, 0x80], "ARGB -> RGBA");
    assert_eq!(icon.rgba.len(), 32 * 32 * 4);
    assert_eq!(it.tooltip_title, "Tip");
    assert_eq!(it.tooltip_body, "Body text");
    assert_eq!(it.menu.as_deref(), Some("/MenuBar"));
    assert!(!it.item_is_menu);

    let observer = bus.builder().build().unwrap();
    assert_eq!(registered_items(&observer), vec![key.clone()]);

    // Item 2 registers Ayatana-style with just an object path.
    let calls2 = Calls::default();
    let item2 = fake_item(
        &bus,
        None,
        "/org/ayatana/NotificationItem/two",
        "fake-two",
        &calls2,
    );
    register_item(&item2, "/org/ayatana/NotificationItem/two");
    let key2 = format!(
        "{}/org/ayatana/NotificationItem/two",
        item2.unique_name().unwrap()
    );
    let st = wait_tray(&rx, "second item", |s| s.items.len() == 2);
    assert_eq!(st.items[1].service, key2);
    assert_eq!(st.items[1].id, "fake-two");

    // Commands.
    shell.activate(&key, 10, 20);
    wait_call(&calls, "Activate 10 20");
    shell.secondary_activate(&key, 1, 2);
    wait_call(&calls, "SecondaryActivate 1 2");
    shell.context_menu(&key, 3, 4);
    wait_call(&calls, "ContextMenu 3 4");
    shell.scroll(&key, -120, ScrollOrientation::Horizontal);
    wait_call(&calls, "Scroll -120 horizontal");

    // Change signals.
    {
        let iref = item
            .object_server()
            .interface::<_, FakeItem>("/StatusNotifierItem")
            .unwrap();
        iref.get_mut().title = "Renamed".into();
        zbus::block_on(FakeItem::new_title(iref.signal_emitter())).unwrap();
        zbus::block_on(FakeItem::new_status(
            iref.signal_emitter(),
            "NeedsAttention",
        ))
        .unwrap();
    }
    wait_tray(&rx, "title and status update", |s| {
        s.items.iter().any(|i| {
            i.service == key && i.title == "Renamed" && i.status == ItemStatus::NeedsAttention
        })
    });

    // dbusmenu.
    shell.open_menu(&key);
    let menu = wait_menu(&rx, "menu layout", |m| m.is_some()).unwrap();
    wait_call(&calls, "AboutToShow 0");
    assert_eq!(menu.id, 0);
    assert_eq!(menu.children.len(), 3);
    let open = &menu.children[0];
    assert_eq!(open.label, "Open");
    assert_eq!(open.mnemonic, Some('O'));
    assert_eq!(open.toggle_type, ToggleType::Checkmark);
    assert_eq!(open.toggle_state, Some(true));
    assert_eq!(menu.children[1].kind, MenuItemType::Separator);
    let more = &menu.children[2];
    assert_eq!(more.label, "More");
    assert!(more.submenu);
    assert!(!more.children[0].visible);

    shell.menu_clicked(&key, 1);
    wait_call(&calls, "Event 1 clicked");
    shell.tray(&key, desktop_bus::TrayCommand::MenuAboutToShow(3));
    wait_call(&calls, "AboutToShow 3");

    {
        let iref = item
            .object_server()
            .interface::<_, FakeMenu>("/MenuBar")
            .unwrap();
        let mut props = HashMap::new();
        props.insert("label".to_string(), ov(Value::from("Close")));
        zbus::block_on(FakeMenu::items_properties_updated(
            iref.signal_emitter(),
            vec![(1, props)],
            vec![(1, vec!["toggle-state".to_string()])],
        ))
        .unwrap();
    }
    let menu = wait_menu(&rx, "menu props update", |m| {
        m.and_then(|m| m.find(1)).map(|n| n.label.as_str()) == Some("Close")
    })
    .unwrap();
    assert_eq!(menu.find(1).unwrap().toggle_state, None);

    {
        let iref = item
            .object_server()
            .interface::<_, FakeMenu>("/MenuBar")
            .unwrap();
        iref.get_mut().extra = true;
        zbus::block_on(FakeMenu::layout_updated(iref.signal_emitter(), 2, 0)).unwrap();
    }
    wait_menu(&rx, "menu layout update", |m| {
        m.and_then(|m| m.find(5)).map(|n| n.label.as_str()) == Some("Quit")
    });

    shell.close_menu(&key);
    wait_menu(&rx, "menu closed", |m| m.is_none());
    wait_call(&calls, "Event 0 closed");

    // Disconnecting removes the item, from our snapshot and from the watcher.
    drop(item);
    let st = wait_tray(&rx, "item 1 gone", |s| s.items.len() == 1);
    assert_eq!(st.items[0].service, key2);
    assert_eq!(registered_items(&observer), vec![key2.clone()]);
    drop(item2);
    wait_tray(&rx, "item 2 gone", |s| s.items.is_empty());
    assert!(registered_items(&observer).is_empty());
    drop(shell);
}

fn fake_item_object(id: &str, title: &str, calls: &Calls) -> FakeItem {
    FakeItem {
        id: id.into(),
        title: title.into(),
        calls: calls.clone(),
    }
}

#[test]
fn tray_items_recover_from_registration_races_and_go_stale() {
    let Some(bus) = PrivateBus::start("tray-races") else {
        return;
    };
    let (shell, rx) = bus.start_shell(false, true);
    wait_tray(&rx, "watcher owned", |s| s.owns_watcher);
    let calls = Calls::default();
    let path = "/org/ayatana/NotificationItem/late";

    // The app registers a moment before it exports the object: the first GetAll fails, the item
    // must still show up once the object exists, without any further signal from the app.
    let app = bus.builder().build().unwrap();
    register_item(&app, path);
    let key = format!("{}{path}", app.unique_name().unwrap());
    std::thread::sleep(Duration::from_millis(100));
    app.object_server()
        .at(path, fake_item_object("late", "Late", &calls))
        .unwrap();
    let st = wait_tray(&rx, "late item shown", |s| s.items.len() == 1);
    assert_eq!(st.items[0].service, key);
    assert_eq!(st.items[0].title, "Late");

    // The app re-creates its icon (new object, same path) and registers again: the new
    // properties replace the old ones.
    app.object_server().remove::<FakeItem, _>(path).unwrap();
    app.object_server()
        .at(path, fake_item_object("late", "Recreated", &calls))
        .unwrap();
    register_item(&app, path);
    wait_tray(&rx, "re-registered item refreshed", |s| {
        s.items.len() == 1 && s.items[0].title == "Recreated"
    });

    // The app withdraws the object but stays connected: the next change signal from that path
    // finds nothing and the stale icon goes away, from our snapshot and from the watcher.
    app.object_server().remove::<FakeItem, _>(path).unwrap();
    app.emit_signal(
        None::<&str>,
        path,
        "org.kde.StatusNotifierItem",
        "NewIcon",
        &(),
    )
    .unwrap();
    wait_tray(&rx, "withdrawn item removed", |s| s.items.is_empty());
    let observer = bus.builder().build().unwrap();
    assert!(registered_items(&observer).is_empty());
    drop(app);
    drop(shell);
}

// ---- foreign watcher ----------------------------------------------------------------------

struct FakeWatcher {
    items: Vec<String>,
    hosts: Calls,
}

#[interface(name = "org.kde.StatusNotifierWatcher")]
impl FakeWatcher {
    fn register_status_notifier_item(&mut self, service: String) {
        self.items.push(service);
    }

    fn register_status_notifier_host(&self, service: String) {
        self.hosts.lock().unwrap().push(service);
    }

    #[zbus(property)]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        self.items.clone()
    }

    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn protocol_version(&self) -> i32 {
        0
    }

    #[zbus(signal)]
    async fn status_notifier_item_registered(
        em: &SignalEmitter<'_>,
        service: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_item_unregistered(
        em: &SignalEmitter<'_>,
        service: &str,
    ) -> zbus::Result<()>;
}

#[test]
fn tray_falls_back_to_host_when_watcher_is_taken() {
    let Some(bus) = PrivateBus::start("host") else {
        return;
    };
    let calls = Calls::default();
    let item = fake_item(&bus, None, "/StatusNotifierItem", "pre-existing", &calls);
    let key1 = format!("{}/StatusNotifierItem", item.unique_name().unwrap());

    let hosts = Calls::default();
    let watcher = bus
        .builder()
        .name("org.kde.StatusNotifierWatcher")
        .unwrap()
        .serve_at(
            "/StatusNotifierWatcher",
            FakeWatcher {
                items: vec![key1.clone()],
                hosts: hosts.clone(),
            },
        )
        .unwrap()
        .build()
        .unwrap();

    let (shell, rx) = bus.start_shell(false, true);
    let st = wait_tray(&rx, "host mode with existing item", |s| {
        !s.owns_watcher && s.items.len() == 1
    });
    assert_eq!(st.items[0].service, key1);
    assert_eq!(st.items[0].id, "pre-existing");
    {
        let h = hosts.lock().unwrap();
        assert_eq!(h.len(), 1);
        assert!(
            h[0].starts_with("org.kde.StatusNotifierHost-"),
            "host name {h:?}"
        );
    }

    // Items announced by the foreign watcher.
    let calls2 = Calls::default();
    let item2 = fake_item(&bus, None, "/StatusNotifierItem", "later", &calls2);
    let key2 = format!("{}/StatusNotifierItem", item2.unique_name().unwrap());
    let em = SignalEmitter::new(watcher.inner(), "/StatusNotifierWatcher").unwrap();
    zbus::block_on(FakeWatcher::status_notifier_item_registered(&em, &key2)).unwrap();
    wait_tray(&rx, "second item via watcher signal", |s| {
        s.items.len() == 2
    });

    // Commands still go straight to the item.
    shell.activate(&key2, 5, 6);
    wait_call(&calls2, "Activate 5 6");

    zbus::block_on(FakeWatcher::status_notifier_item_unregistered(&em, &key1)).unwrap();
    let st = wait_tray(&rx, "first item unregistered", |s| s.items.len() == 1);
    assert_eq!(st.items[0].service, key2);

    // The foreign watcher exits: we take over the name and keep the items.
    drop(em);
    drop(watcher);
    let st = wait_tray(&rx, "took over the watcher", |s| s.owns_watcher);
    assert_eq!(st.items.len(), 1);
    let observer = bus.builder().build().unwrap();
    assert_eq!(registered_items(&observer), vec![key2.clone()]);

    drop(item);
    drop(item2);
    wait_tray(&rx, "items gone", |s| s.items.is_empty());
    drop(shell);
}
