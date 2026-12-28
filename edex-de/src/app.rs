//! The shell application: owns every subsystem and drives the calloop loop.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    os::fd::AsFd,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use calloop::{
    channel,
    generic::Generic,
    timer::{TimeoutAction, Timer},
    EventLoop, Interest, Mode, RegistrationToken,
};
use hypr::{events::EventStream, HyprSocket, HyprState};
use ipc::IpcServer;
use launcher::{AppEntry, LaunchHistory, Providers};
use notifications::{server::ServerEvent, NotificationServer, NotificationStore};
use platform::{Edge, LayerSpec, OutputId, Platform, PlatformEvent, SurfaceId, SurfaceRole};
use renderer::{GpuContext, SurfaceRenderer};
use settings::{Config, ConfigWatcher};
use sysmon::{PrivacyProbe, SysmonCollector};
use system::{RealRunner, SysReply, SysRequest, SystemBackend};
use terminal::{TermEvent, TerminalConfig, TerminalTabs};
use tracing::{debug, error, info, warn};
use ui::{
    hit::HitMap,
    layout::PanelLayout,
    motion,
    overlays::toasts::{required_height, TOAST_W},
    panels::terminal_view,
    shell::{osd_expired, render_overlay, render_strip, render_toasts},
    state::OverlayKind,
    theme::{builtin_tron, load_themes},
    ShellState, Theme,
};

use crate::events::{AppEvent, Tick};

pub struct RunOptions {
    pub config_path: PathBuf,
    pub no_hypr: bool,
    pub smoke: Option<Duration>,
}

/// Everything the shell draws on one output.
pub struct OutputShell {
    pub output: OutputId,
    pub name: String,
    pub canvas: SurfaceId,
    pub reservers: [SurfaceId; 4],
    pub overlay: Option<SurfaceId>,
    pub toast: Option<SurfaceId>,
    /// Tab strip bar (Top layer) and the logical rect it currently occupies.
    pub strip: Option<(SurfaceId, ui::geometry::Rect)>,
    /// Classic layout: the status bar + top bar on a Top-layer surface, and the two panel
    /// resize handles, so they stay clickable over maximized / fullscreen-maximized windows
    /// (Hyprland stops sending pointer input to background layers then).
    pub chrome: Option<(SurfaceId, ui::geometry::Rect)>,
    pub handles: [Option<(SurfaceId, ui::geometry::Rect)>; 2],
    /// Dock surface (desktop mode with a dock).
    pub dock: Option<SurfaceId>,
    pub layout: Option<PanelLayout>,
    pub size: (u32, u32),
}

/// Latest backend states used to build the settings and privacy forms.
#[derive(Default)]
pub struct SysCache {
    pub audio: system::audio::AudioState,
    pub brightness: system::brightness::BrightnessState,
    pub network: system::network::NetworkState,
    pub bluetooth: system::bluetooth::BluetoothState,
    pub power: system::power::PowerState,
    pub users: Vec<system::users::UserInfo>,
    pub services_system: system::services::ServicesState,
    pub services_user: system::services::ServicesState,
    pub display: system::display::DisplayState,
    pub layouts: Vec<system::input::LayoutInfo>,
    pub privacy: system::privacy::PrivacyState,
    pub fprint: system::fprint::FprintState,
    pub fprint_progress: Option<String>,
    pub about: system::about::AboutInfo,
    pub tailscale_login_url: Option<String>,
    pub last_error: Option<String>,
}

pub type Loop = EventLoop<'static, Platform<AppEvent>>;

pub struct App {
    /// What the open bar popover shows.
    pub popover: Option<crate::popover::Pop>,
    /// The popover a bar click just closed (so clicking its own item toggles it off).
    pub popover_just_closed: Option<(crate::popover::Pop, Instant)>,
    /// The interactive element under the pointer (surface, rect, since) and the one it just
    /// left (fading out).
    pub hover: Option<(SurfaceId, ui::geometry::Rect, Instant)>,
    pub hover_out: Option<(SurfaceId, ui::geometry::Rect, Instant)>,
    /// Edge reveal over a fullscreen window: the 2 px top hot zone, whether the bars are
    /// currently raised above the window, and when to lower them again.
    pub reveal_zone: Option<SurfaceId>,
    pub revealed: bool,
    pub reveal_hide_at: Option<Instant>,
    /// Panel resize drag: the grabbed surface's x and the newest pointer position, applied
    /// once per frame.
    pub drag_origin_x: f32,
    pub pending_split: Option<(ui::hit::ResizeHandle, f32)>,
    /// Exclusive fullscreen: the fullscreen window (address) that owns the whole screen, with
    /// no edge reveal; and the one the user took out of it (not re-enabled automatically).
    pub exclusive: Option<String>,
    pub exclusive_declined: Option<String>,
    /// End of a timed do-not-disturb.
    pub dnd_until: Option<chrono::DateTime<chrono::Local>>,
    /// Last quick-notes keystroke (autosave waits for a pause).
    pub notes_edited: Option<Instant>,
    pub opts: RunOptions,
    pub config: Config,
    pub watcher: Option<ConfigWatcher>,
    pub themes: BTreeMap<String, Theme>,
    pub gpu: GpuContext,
    pub renderers: HashMap<SurfaceId, SurfaceRenderer>,
    pub dirty: HashSet<SurfaceId>,
    pub hits: HashMap<SurfaceId, HitMap>,
    pub outputs: Vec<OutputShell>,
    pub state: ShellState,
    pub terminal: TerminalTabs,
    pub hypr: Option<HyprSocket>,
    pub hypr_events: Option<EventStream>,
    /// The calloop source watching `hypr_events` (removed when the socket closes, or the
    /// level-triggered source would fire forever on the dead fd).
    pub hypr_events_token: Option<RegistrationToken>,
    /// After the event socket dropped: when to try reconnecting, and the current backoff.
    pub hypr_reconnect: Option<(Instant, Duration)>,
    /// Until when a clipboard read requested for a terminal OSC 52 query is expected: that
    /// paste answers the terminal instead of landing in whatever panel has focus. A deadline
    /// (not a flag) so a read that never arrives (empty clipboard) cannot capture later pastes.
    pub osc52_paste_until: Option<Instant>,
    pub hypr_state: HyprState,
    /// Whether each output's side panels are currently reserved (by output name).
    pub applied_sides: HashMap<String, bool>,
    pub ipc: Option<IpcServer>,
    pub notif_server: Option<NotificationServer>,
    pub store: NotificationStore,
    pub history_path: PathBuf,
    pub sysmon: SysmonCollector,
    pub privacy_probe: PrivacyProbe,
    pub system: SystemBackend,
    pub sys: SysCache,
    pub apps: Vec<AppEntry>,
    /// Launcher result providers (apps, calculator, emoji, clipboard, files, web, Aetheris).
    pub providers: Providers,
    /// The rows currently listed in the launcher, with their actions.
    pub launcher_items: Vec<launcher::Item>,
    pub launch_history: LaunchHistory,
    pub pointer: HashMap<SurfaceId, (f64, f64)>,
    pub last_click: Option<(Instant, f64, f64, u8)>,
    pub button_held: bool,
    /// Last shortcut that reached eDEX (a toggle or an action), so a Super release right after
    /// a Super combination isn't taken for a tap of Super alone.
    pub last_shortcut: Option<Instant>,
    pub last_input: Instant,
    /// Last key, click, wheel or pointer motion on any eDEX surface (the owner is here).
    pub last_activity: Instant,
    /// The compositor reports no input to any app for 5 minutes (ext-idle-notify).
    pub session_idle: bool,
    /// The session idle watch is set up (false: fall back to input on eDEX's own surfaces).
    pub idle_watching: bool,
    pub updates: crate::updater::Updates,
    pub wispr: crate::wispr::Wispr,
    pub link: crate::link::Link,
    /// A press on a file-panel entry that may become a drag.
    pub fs_press: Option<crate::dnd::Press>,
    /// Frames drawn per surface role (`edex-de ipc state`), to see what keeps redrawing.
    pub frames_by_role: std::collections::BTreeMap<String, u64>,
    /// A dropped copy/move waiting for the overwrite answer.
    pub dnd_pending: Option<crate::dnd::PendingOp>,
    /// Last drawn cursor visibility and pulse level: animation ticks redraw only on change.
    last_cursor_visible: bool,
    last_pulse: f32,
    /// (theme, font, size) last exported to Qt/GTK, so unrelated config changes do not rewrite it.
    pub toolkit_key: Option<(String, String, u32)>,
    pub started: Instant,
    pub quit: bool,
    pub frames: u64,
    pub tx: Arc<Mutex<channel::Sender<AppEvent>>>,
    pub focus_surface: Option<SurfaceId>,
    /// Canvas holding a temporary exclusive keyboard grab until focus arrives.
    focus_grab: Option<SurfaceId>,
    pub install_button: bool,
    pub smoke_toasts_seen: usize,
    pub scratch: crate::forms::settings::SettingsScratch,
    pub pscratch: crate::forms::privacy::PrivacyScratch,
    pub hkscratch: crate::forms::hotkeys::HotkeyScratch,
    /// The Aetheris app's Settings screen (owner settings loaded from the instance).
    pub ae_admin: crate::forms::ae_settings::Model,
    /// logind `handle-lid-switch` inhibitor, held while the lid action is not "suspend".
    pub lid_inhibitor: Option<std::os::fd::OwnedFd>,
    /// Look presets, battery saver and desktop-mode extras.
    pub desktop: crate::desktop::DesktopState,
    /// Media players and tray items (MPRIS, StatusNotifierItem).
    pub bus: Option<desktop_bus::DesktopBus>,
    pub icons: crate::icons::IconLoader,
    pub ae: crate::aetheris::AeState,
}

impl App {
    pub fn new(platform: &mut Platform<AppEvent>, opts: RunOptions) -> Result<Self> {
        let mut config = settings::load(&opts.config_path);
        config.sanitize();
        let watcher = settings::watch(&opts.config_path)
            .map_err(|e| warn!("config watcher unavailable: {e:#}"))
            .ok();
        let themes = load_all_themes();
        let theme = themes
            .get(&config.appearance.theme)
            .cloned()
            .unwrap_or_else(builtin_tron);
        let font = if config.appearance.font.is_empty() {
            None
        } else {
            Some(config.appearance.font.clone())
        };
        let mut gpu = GpuContext::new(font);
        let metrics = gpu.metrics(config.appearance.font_size, config.terminal.font_size);
        let mut state = ShellState::new(theme, metrics);
        state.boot =
            ui::boot::BootAnimation::new(config.appearance.boot_animation && opts.smoke.is_none());
        state.username = std::env::var("USER").unwrap_or_default();
        state.live_iso = std::path::Path::new("/run/archiso").exists();
        state.filesystem = ui::filesystem::FilesystemPanel::new();

        let (tx, rx) = channel::channel::<AppEvent>();
        platform
            .loop_handle
            .insert_source(rx, |ev, _, p: &mut Platform<AppEvent>| {
                if let channel::Event::Msg(e) = ev {
                    p.push_app_event(e);
                }
            })
            .map_err(|e| anyhow::anyhow!("insert app channel: {e}"))?;
        let tx = Arc::new(Mutex::new(tx));
        {
            let tx = tx.clone();
            launcher::runner::set_failure_hook(move |f| {
                if let Ok(t) = tx.lock() {
                    let _ = t.send(AppEvent::LaunchFailed(f));
                }
            });
        }

        // Terminal
        let term_tx = tx.clone();
        let term_sink: Arc<dyn terminal::EventSink> = Arc::new(move |e: TermEvent| {
            if let Ok(t) = term_tx.lock() {
                let _ = t.send(AppEvent::Term(e));
            }
        });
        let terminal = TerminalTabs::new(
            terminal_config(&config),
            term_sink,
            80,
            24,
            metrics.cell_w,
            metrics.cell_h,
        )
        .context("terminal setup")?;

        // Hyprland
        let (hypr, hypr_events, hypr_events_token, hypr_state) = if opts.no_hypr {
            (None, None, None, HyprState::unavailable())
        } else {
            connect_hypr(platform)
        };

        // IPC
        let ipc = match IpcServer::bind(ipc::socket_path()) {
            Ok(server) => {
                if let Err(e) =
                    register_readable(platform, server.listener(), AppEvent::IpcReadable).and_then(
                        |_| register_readable(platform, server.wake_fd(), AppEvent::IpcReadable),
                    )
                {
                    warn!("ipc listener not registered: {e:#}");
                }
                Some(server)
            }
            Err(e) => {
                warn!("ipc unavailable: {e:#}");
                None
            }
        };

        // Notifications
        let ntx = tx.clone();
        let notif_sink: notifications::server::EventSink = Arc::new(move |e: ServerEvent| {
            if let Ok(t) = ntx.lock() {
                let _ = t.send(AppEvent::Notify(e));
            }
        });
        let notif_server = match NotificationServer::start(notif_sink) {
            Ok(s) => Some(s),
            Err(e) => {
                warn!("notification server not started: {e:#}");
                None
            }
        };
        let mut store = NotificationStore::default();
        apply_notification_config(&mut store, &config);
        let history_path = settings::state_dir().join("notifications.json");
        store.load_history(&history_path);

        // System backend
        let stx = tx.clone();
        let sys_sink: Arc<dyn Fn(SysReply) + Send + Sync> = Arc::new(move |r: SysReply| {
            if let Ok(t) = stx.lock() {
                let _ = t.send(AppEvent::Sys(r));
            }
        });
        let system = SystemBackend::spawn(
            Arc::new(RealRunner {
                timeout: Duration::from_secs(20),
            }),
            sys_sink,
        );

        // Launcher
        let apps = launcher::scan_applications();
        let launch_history = LaunchHistory::load(launcher::runner::history_path());
        // Background providers (clipboard history, file index) report new results through here.
        let ltx = tx.clone();
        let providers = Providers::new(
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/")),
            Arc::new(move || {
                if let Ok(t) = ltx.lock() {
                    let _ = t.send(AppEvent::LauncherUpdated);
                }
            }),
        );

        let mut sysmon = SysmonCollector::new();
        sysmon.refresh();

        let icon_loader = crate::icons::IconLoader::new(tx.clone());
        let mut app = Self {
            popover: None,
            popover_just_closed: None,
            hover: None,
            hover_out: None,
            notes_edited: None,
            dnd_until: None,
            reveal_zone: None,
            revealed: false,
            reveal_hide_at: None,
            exclusive: None,
            drag_origin_x: 0.0,
            pending_split: None,
            exclusive_declined: None,
            opts,
            config,
            watcher,
            themes,
            gpu,
            renderers: HashMap::new(),
            dirty: HashSet::new(),
            hits: HashMap::new(),
            outputs: Vec::new(),
            state,
            terminal,
            hypr,
            hypr_events,
            hypr_events_token,
            hypr_reconnect: None,
            osc52_paste_until: None,
            hypr_state,
            applied_sides: HashMap::new(),
            ipc,
            notif_server,
            store,
            history_path,
            sysmon,
            privacy_probe: PrivacyProbe::new(5),
            system,
            sys: SysCache {
                // Known before the first (slower) privacy query returns, so the panel never
                // claims Tor or Tailscale are missing while it is still loading.
                privacy: system::privacy::PrivacyState::installed_only(),
                ..SysCache::default()
            },
            apps,
            providers,
            launcher_items: Vec::new(),
            launch_history,
            pointer: HashMap::new(),
            last_click: None,
            button_held: false,
            last_shortcut: None,
            last_input: Instant::now(),
            last_activity: Instant::now(),
            session_idle: false,
            idle_watching: false,
            updates: Default::default(),
            wispr: Default::default(),
            link: Default::default(),
            fs_press: None,
            frames_by_role: Default::default(),
            dnd_pending: None,
            last_cursor_visible: true,
            focus_grab: None,
            last_pulse: -1.0,
            toolkit_key: None,
            started: Instant::now(),
            quit: false,
            frames: 0,
            tx,
            focus_surface: None,
            install_button: false,
            smoke_toasts_seen: 0,
            scratch: Default::default(),
            pscratch: Default::default(),
            hkscratch: Default::default(),
            ae_admin: Default::default(),
            lid_inhibitor: None,
            desktop: Default::default(),
            bus: None,
            icons: icon_loader,
            ae: Default::default(),
        };
        if app.opts.smoke.is_none() {
            let btx = app.tx.clone();
            let sink: desktop_bus::EventSink = Arc::new(move |e| {
                if let Ok(t) = btx.lock() {
                    let _ = t.send(AppEvent::Bus(e));
                }
            });
            app.bus = desktop_bus::DesktopBus::start(sink)
                .map_err(|e| warn!("media/tray backend not started: {e:#}"))
                .ok();
            crate::aetheris::start(&mut app);
        }
        crate::desktop::poll_power_source(&mut app);
        crate::desktop::load_preset(&mut app);
        app.apply_config_to_state();
        if app.hypr.is_some() {
            // Write generated.lua, hypridle.conf and session.env for this version (reloads
            // Hyprland and restarts hypridle only when something changed).
            app.export_hypr();
        }
        app.update_hypr_view();
        crate::status::refresh_sysinfo(&mut app);
        crate::status::refresh_privacy(&mut app);
        app.tick_clock();
        app.install_timers(platform)?;
        app.system.send(SysRequest::AudioQuery);
        app.system.send(SysRequest::BrightnessQuery);
        app.system.send(SysRequest::NetworkQuery { rescan: false });
        app.system.send(SysRequest::BluetoothQuery);
        app.system.send(SysRequest::PowerQuery);

        crate::notes::load(&mut app);
        for out in platform.outputs() {
            app.add_output(platform, out.id);
        }
        Ok(app)
    }

    fn install_timers(&mut self, platform: &mut Platform<AppEvent>) -> Result<()> {
        let handle = platform.loop_handle.clone();
        let timers: [(Tick, Duration); 5] = [
            (Tick::Clock, Duration::from_secs(1)),
            (Tick::Sysmon, Duration::from_millis(1000)),
            (Tick::Privacy, Duration::from_secs(3)),
            (Tick::Anim, Duration::from_millis(40)),
            (Tick::Toast, Duration::from_millis(200)),
        ];
        for (tick, period) in timers {
            handle
                .insert_source(
                    Timer::from_duration(period),
                    move |_, _, p: &mut Platform<AppEvent>| {
                        p.push_app_event(AppEvent::Tick(tick));
                        TimeoutAction::ToDuration(period)
                    },
                )
                .map_err(|e| anyhow::anyhow!("insert timer: {e}"))?;
        }
        Ok(())
    }

    // ─── Outputs and surfaces ───────────────────────────────────────────────

    pub fn add_output(&mut self, platform: &mut Platform<AppEvent>, output: OutputId) {
        if self.outputs.iter().any(|o| o.output == output) {
            return;
        }
        if !platform.has_layer_shell() {
            warn!(
                "compositor has no layer shell; cannot draw on output {:?}",
                output
            );
            return;
        }
        let info = platform.output_info(output);
        let name = info
            .as_ref()
            .and_then(|i| i.name.clone())
            .unwrap_or_else(|| format!("output-{}", output.0));
        let (lw, lh) = info
            .map(|i| {
                (
                    i.logical_size.0.max(1) as f32,
                    i.logical_size.1.max(1) as f32,
                )
            })
            .unwrap_or((1280.0, 720.0));
        let primary = self.outputs.is_empty();
        let cfg = ui::shell::layout_cfg_for(&self.state, primary);
        let layout = PanelLayout::compute(lw, lh, &self.state.metrics, &cfg);
        let zones = self.zones(&layout, &name);
        self.applied_sides
            .insert(name.clone(), self.reserve_sides_on(&name));
        let canvas = match platform.create_layer_surface(LayerSpec::canvas(output)) {
            Ok(id) => id,
            Err(e) => {
                error!("cannot create canvas on {name}: {e:#}");
                return;
            }
        };
        let mut reservers = [SurfaceId(0); 4];
        for (i, (edge, size)) in [
            (Edge::Top, zones.0),
            (Edge::Bottom, zones.1),
            (Edge::Left, zones.2),
            (Edge::Right, zones.3),
        ]
        .into_iter()
        .enumerate()
        {
            match platform.create_layer_surface(LayerSpec::reserver(output, edge, size.max(1))) {
                Ok(id) => reservers[i] = id,
                Err(e) => warn!("cannot create reserver on {name}: {e:#}"),
            }
        }
        info!(output = %name, %lw, %lh, "shell surfaces created");
        if self.outputs.is_empty() {
            // Start with the terminal focused so the user can type right away.
            platform.grab_keyboard(canvas);
            self.focus_grab = Some(canvas);
        }
        self.outputs.push(OutputShell {
            output,
            name,
            canvas,
            reservers,
            overlay: None,
            toast: None,
            strip: None,
            chrome: None,
            handles: [None, None],
            dock: None,
            layout: Some(layout),
            size: (lw as u32, lh as u32),
        });
    }

    pub fn remove_output(&mut self, platform: &mut Platform<AppEvent>, output: OutputId) {
        let Some(pos) = self.outputs.iter().position(|o| o.output == output) else {
            return;
        };
        let shell = self.outputs.remove(pos);
        for id in std::iter::once(shell.canvas)
            .chain(shell.reservers)
            .chain(shell.overlay)
            .chain(shell.toast)
            .chain(shell.strip.map(|(id, _)| id))
            .chain(shell.chrome.map(|(id, _)| id))
            .chain(shell.handles.iter().flatten().map(|(id, _)| *id))
            .chain(shell.dock)
        {
            platform.destroy_surface(id);
            self.renderers.remove(&id);
            self.dirty.remove(&id);
            self.hits.remove(&id);
            self.pointer.remove(&id);
        }
        info!(output = %shell.name, "output removed");
    }

    fn zones(&self, layout: &PanelLayout, output: &str) -> (u32, u32, u32, u32) {
        let (t, b, l, r) = layout.reserved_zones();
        if self.reserve_sides_on(output) {
            (t, b, l, r)
        } else {
            (t, b, 0, 0)
        }
    }

    /// Side panels keep their space unless the user hid them or a maximized window on this
    /// output's workspace wants the full width.
    pub fn reserve_sides_on(&self, output: &str) -> bool {
        self.config.layout.reserve_side_panels && !self.hypr_state.maximized_on(output)
    }

    pub fn primary(&self) -> Option<&OutputShell> {
        self.outputs.first()
    }

    pub fn shell_of_surface(&self, id: SurfaceId) -> Option<&OutputShell> {
        self.outputs.iter().find(|o| {
            o.canvas == id
                || o.overlay == Some(id)
                || o.toast == Some(id)
                || o.strip.is_some_and(|(s, _)| s == id)
                || o.chrome.is_some_and(|(s, _)| s == id)
                || o.handles.iter().flatten().any(|(s, _)| *s == id)
                || o.dock == Some(id)
                || o.reservers.contains(&id)
        })
    }

    /// Recompute the layout of every canvas and push the reserver sizes to the compositor.
    pub fn relayout(&mut self, platform: &mut Platform<AppEvent>) {
        let metrics = self.state.metrics;
        let cfg = self.state.layout_cfg;
        let sides: Vec<bool> = self
            .outputs
            .iter()
            .map(|o| self.reserve_sides_on(&o.name))
            .collect();
        self.applied_sides = self
            .outputs
            .iter()
            .zip(&sides)
            .map(|(o, s)| (o.name.clone(), *s))
            .collect();
        let mut primary_grid = None;
        for (i, shell) in self.outputs.iter_mut().enumerate() {
            let reserve_sides = sides[i];
            let (w, h) = platform.logical_size(shell.canvas).unwrap_or(shell.size);
            shell.size = (w, h);
            let cfg = if i == 0 {
                cfg
            } else {
                ui::shell::layout_cfg_for(&self.state, false)
            };
            let layout = PanelLayout::compute(w as f32, h as f32, &metrics, &cfg);
            let (t, b, l, r) = layout.reserved_zones();
            let (l, r) = if reserve_sides { (l, r) } else { (0, 0) };
            for (id, size) in shell.reservers.iter().zip([t, b, l, r]) {
                if id.0 != 0 {
                    platform.set_reserver_size(*id, size.max(1));
                }
            }
            if i == 0 {
                primary_grid = Some(
                    layout.terminal_grid(&metrics, terminal_view::tab_bar_height(metrics.line)),
                );
            }
            shell.layout = Some(layout);
            self.dirty.insert(shell.canvas);
        }
        if let Some((cols, rows)) = primary_grid {
            if self.terminal.grid_size() != (cols, rows) {
                self.terminal
                    .resize(cols, rows, metrics.cell_w, metrics.cell_h);
            }
        }
        self.update_hypr_view();
        self.sync_strip_surfaces(platform);
        crate::desktop::sync_dock(self, platform);
    }

    pub fn mark_all_dirty(&mut self) {
        for shell in &self.outputs {
            self.dirty.insert(shell.canvas);
            if let Some(o) = shell.overlay {
                self.dirty.insert(o);
            }
            if let Some(t) = shell.toast {
                self.dirty.insert(t);
            }
        }
    }

    pub fn mark_canvas_dirty(&mut self) {
        let live_overlay = self
            .state
            .overlay
            .is_some_and(crate::desktop::is_desktop_overlay);
        for shell in &self.outputs {
            self.dirty.insert(shell.canvas);
            if let Some((id, _)) = shell.strip {
                self.dirty.insert(id);
            }
            for (id, _) in shell.chrome.iter().chain(shell.handles.iter().flatten()) {
                self.dirty.insert(*id);
            }
            if live_overlay {
                if let Some(o) = shell.overlay {
                    self.dirty.insert(o);
                }
            }
        }
    }

    /// Create or move each output's tab strip surface to cover its strip (full width on the
    /// primary output while apps have the side panels' space).
    pub fn sync_strip_surfaces(&mut self, platform: &mut Platform<AppEvent>) {
        // A Top-layer surface over the classic tab strip (primary output) or over the desktop
        // bar (desktop mode, and every secondary output): Hyprland stops sending pointer input
        // to background layers while a window is maximized, so clickable chrome lives up here.
        let wide = self.state.wide_tab_strip;
        for (i, shell) in self.outputs.iter_mut().enumerate() {
            let Some(layout) = shell.layout.as_ref() else {
                continue;
            };
            let rect = if layout.is_desktop() {
                layout.status_bar
            } else if wide && i == 0 {
                ui::layout::wide_tab_strip(layout)
            } else {
                layout.tab_strip
            };
            let (x, y) = (rect.x.round() as i32, rect.y.round() as i32);
            let (w, h) = (
                rect.w.round().max(1.0) as u32,
                rect.h.round().max(1.0) as u32,
            );
            match shell.strip {
                Some((id, old)) if old == rect => {
                    self.dirty.insert(id);
                }
                Some((id, _)) => {
                    platform.set_layer_margin(id, (y, 0, 0, x));
                    platform.set_layer_size(id, w, h);
                    shell.strip = Some((id, rect));
                    self.dirty.insert(id);
                }
                None => {
                    match platform.create_layer_surface(LayerSpec::strip(shell.output, x, y, w, h))
                    {
                        Ok(id) => {
                            shell.strip = Some((id, rect));
                            self.dirty.insert(id);
                        }
                        Err(e) => warn!("cannot create the tab strip surface: {e:#}"),
                    }
                }
            }
            // Classic chrome: status + top bar, and the resize handles (not while apps have the
            // side panels' space).
            let classic = !layout.is_desktop();
            let bars = layout.status_bar.union(layout.top_bar);
            let want_bars = classic && bars.w > 0.0 && bars.h > 0.0;
            sync_one(
                platform,
                &mut self.dirty,
                shell.output,
                &mut shell.chrome,
                want_bars.then_some(bars),
            );
            let show_handles = classic && !(wide && i == 0);
            // A handle being dragged stays put until release: moving the grabbed surface
            // mid-drag shifts the pointer coordinates under it (the jitter).
            if self.state.resize.dragging.is_some() {
                continue;
            }
            for (slot, rect) in shell
                .handles
                .iter_mut()
                .zip([layout.fs_handle, layout.sysinfo_handle])
            {
                let want = (show_handles && rect.w > 0.0 && rect.h > 0.0).then_some(rect);
                sync_one(platform, &mut self.dirty, shell.output, slot, want);
            }
        }
    }

    /// Create or drop the top-edge hot zone as a fullscreen window comes and goes on the
    /// primary output (fullscreen video and games stay uncovered until the pointer touches
    /// the top edge).
    pub fn sync_reveal(&mut self, platform: &mut Platform<AppEvent>) {
        let Some(primary) = self.primary() else {
            return;
        };
        let (output, name, width) = (primary.output, primary.name.clone(), primary.size.0);
        let fs = self
            .hypr_state
            .fullscreen_client_on(&name)
            .map(|c| (c.address.clone(), c.class.clone()));
        // Exclusive ends when its window leaves fullscreen; games start in it by themselves.
        match &fs {
            None => {
                self.exclusive = None;
                self.exclusive_declined = None;
            }
            Some((addr, class)) => {
                if self.exclusive.as_deref().is_some_and(|e| e != addr) {
                    self.exclusive = None;
                }
                if self.exclusive.is_none()
                    && self.exclusive_declined.as_deref() != Some(addr.as_str())
                    && exclusive_by_default(class)
                {
                    self.exclusive = Some(addr.clone());
                }
            }
        }
        let fullscreen_app = fs.is_some() && self.exclusive.is_none();
        if self.state.fullscreen_app != fullscreen_app {
            self.state.fullscreen_app = fullscreen_app;
            self.mark_canvas_dirty();
        }
        let want = fullscreen_app;
        match (want, self.reveal_zone) {
            (true, None) => {
                match platform.create_layer_surface(LayerSpec::reveal_zone(output, width)) {
                    Ok(id) => {
                        self.reveal_zone = Some(id);
                        self.dirty.insert(id);
                    }
                    Err(e) => warn!("cannot create the reveal zone: {e:#}"),
                }
            }
            (false, Some(id)) => {
                platform.destroy_surface(id);
                self.dirty.remove(&id);
                self.hits.remove(&id);
                self.reveal_zone = None;
                self.set_revealed(platform, false);
            }
            _ => {}
        }
    }

    /// Apply a pending panel resize (at most once per frame / animation tick).
    pub fn step_resize(&mut self, platform: &mut Platform<AppEvent>) {
        if self.state.resize.dragging.is_none() {
            return;
        }
        if let Some((handle, gx)) = self.pending_split.take() {
            crate::input::resize_drag(self, platform, handle, gx);
        }
    }

    /// Toggle exclusive fullscreen for the fullscreen window on the primary output (keybind,
    /// the bars' "EXCLUSIVE" button). Always works as a way back out.
    pub fn toggle_exclusive(&mut self, platform: &mut Platform<AppEvent>) {
        if let Some(sock) = &self.hypr {
            self.hypr_state.resync(sock);
        }
        let name = self.primary().map(|o| o.name.clone()).unwrap_or_default();
        let fs = self
            .hypr_state
            .fullscreen_client_on(&name)
            .map(|c| c.address.clone());
        if let Some(addr) = self.exclusive.take() {
            self.exclusive_declined = Some(addr);
            crate::status::push_local_notification(
                self,
                platform,
                "Exclusive fullscreen off",
                "Touch the top edge to reach the bars again.",
            );
        } else if let Some(addr) = fs {
            self.exclusive = Some(addr);
            self.set_revealed(platform, false);
            crate::status::push_local_notification(
                self,
                platform,
                "Exclusive fullscreen",
                "The app has the whole screen. SUPER+SHIFT+X gives the bars back.",
            );
        }
        self.sync_reveal(platform);
    }

    /// Raise the bars (classic status + top bar and tab strip, or the desktop bar) above a
    /// fullscreen window, or put them back.
    pub fn set_revealed(&mut self, platform: &mut Platform<AppEvent>, on: bool) {
        if self.revealed == on {
            return;
        }
        self.revealed = on;
        self.reveal_hide_at = None;
        if let Some(shell) = self.outputs.first() {
            for (id, _) in shell.chrome.iter().chain(shell.strip.iter()) {
                platform.set_above_fullscreen(*id, on);
                self.dirty.insert(*id);
            }
        }
    }

    /// Pointer bookkeeping for the edge reveal.
    pub fn reveal_pointer(
        &mut self,
        platform: &mut Platform<AppEvent>,
        surface: SurfaceId,
        inside: bool,
    ) {
        if inside && self.reveal_zone == Some(surface) {
            self.set_revealed(platform, true);
            return;
        }
        if !self.revealed {
            return;
        }
        let bar = self.outputs.first().is_some_and(|o| {
            o.chrome.is_some_and(|(s, _)| s == surface)
                || o.strip.is_some_and(|(s, _)| s == surface)
        });
        if bar {
            self.reveal_hide_at = if inside {
                None
            } else {
                Some(Instant::now() + std::time::Duration::from_millis(700))
            };
        }
    }

    /// Lower revealed bars once the pointer has been away for a moment (not while a popover or
    /// other overlay opened from them is up).
    pub fn reveal_tick(&mut self, platform: &mut Platform<AppEvent>) {
        // An overlay opened from the bars just closed with the pointer elsewhere: start the
        // hide countdown.
        if self.revealed && self.state.overlay.is_none() && self.reveal_hide_at.is_none() {
            let on_bar = self.outputs.first().is_some_and(|o| {
                o.chrome
                    .iter()
                    .chain(o.strip.iter())
                    .any(|(s, _)| self.pointer.contains_key(s))
            });
            if !on_bar {
                self.reveal_hide_at = Some(Instant::now() + std::time::Duration::from_millis(700));
            }
        }
        if self.revealed
            && self.state.overlay.is_none()
            && self.reveal_hide_at.is_some_and(|t| Instant::now() >= t)
        {
            self.set_revealed(platform, false);
        }
    }

    /// The logical rect of a classic chrome surface.
    pub fn chrome_rect(&self, id: SurfaceId) -> Option<ui::geometry::Rect> {
        self.outputs
            .iter()
            .find_map(|o| o.chrome.filter(|(s, _)| *s == id).map(|(_, r)| r))
    }

    /// Which resize handle a handle surface is.
    pub fn handle_of(&self, id: SurfaceId) -> Option<ui::hit::ResizeHandle> {
        self.outputs.iter().find_map(|o| {
            o.handles.iter().enumerate().find_map(|(i, h)| {
                h.filter(|(s, _)| *s == id).map(|_| {
                    if i == 0 {
                        ui::hit::ResizeHandle::FsTerminal
                    } else {
                        ui::hit::ResizeHandle::TerminalSysinfo
                    }
                })
            })
        })
    }

    /// Top-left of a surface in its output's logical coordinates.
    pub fn surface_origin(&self, id: SurfaceId) -> (f32, f32) {
        for o in &self.outputs {
            for (s, r) in o
                .strip
                .iter()
                .chain(o.chrome.iter())
                .chain(o.handles.iter().flatten())
            {
                if *s == id {
                    return (r.x, r.y);
                }
            }
        }
        (0.0, 0.0)
    }

    /// Dock surfaces (desktop mode).
    pub fn mark_dock_dirty(&mut self) {
        for shell in &self.outputs {
            if let Some(d) = shell.dock {
                self.dirty.insert(d);
            }
        }
    }

    pub fn mark_overlay_dirty(&mut self) {
        for shell in &self.outputs {
            if let Some(o) = shell.overlay {
                self.dirty.insert(o);
            }
        }
    }

    pub fn mark_toast_dirty(&mut self) {
        for shell in &self.outputs {
            if let Some(t) = shell.toast {
                self.dirty.insert(t);
            }
        }
    }

    /// Output the pointer was last seen on, else the primary output.
    pub fn active_output_index(&self) -> Option<usize> {
        if let Some(fs) = self.focus_surface {
            if let Some(i) = self
                .outputs
                .iter()
                .position(|o| o.canvas == fs || o.overlay == Some(fs))
            {
                return Some(i);
            }
        }
        for id in self.pointer.keys() {
            if let Some(i) = self
                .outputs
                .iter()
                .position(|o| o.canvas == *id || o.overlay == Some(*id))
            {
                return Some(i);
            }
        }
        if self.outputs.is_empty() {
            None
        } else {
            Some(0)
        }
    }

    // ─── Overlays ───────────────────────────────────────────────────────────

    pub fn open_overlay(&mut self, platform: &mut Platform<AppEvent>, kind: OverlayKind) {
        if self.state.overlay == Some(kind) {
            return;
        }
        if self.state.overlay.is_some() {
            // Switching overlays: the old one goes at once, the new one fades in.
            self.close_overlay_now(platform);
        }
        if self.state.motion.closing.is_some() {
            self.destroy_overlay_surfaces(platform);
        }
        let Some(idx) = self.active_output_index() else {
            warn!("no output to show the overlay on");
            return;
        };
        crate::overlays::prepare(self, kind);
        self.state.overlay = Some(kind);
        let output = self.outputs[idx].output;
        match platform.create_layer_surface(LayerSpec::overlay(output)) {
            Ok(id) => {
                self.outputs[idx].overlay = Some(id);
                self.dirty.insert(id);
                if self.state.animations {
                    let dur = match kind {
                        OverlayKind::LeftSidebar | OverlayKind::RightSidebar => motion::SLOW,
                        OverlayKind::TrayMenu => motion::FAST,
                        _ => motion::NORMAL,
                    };
                    self.state.motion.overlay = Some(motion::Anim::enter(Instant::now(), dur));
                }
            }
            Err(e) => {
                error!("cannot create overlay surface: {e:#}");
                self.state.overlay = None;
            }
        }
    }

    /// Close the overlay: input goes back at once, the surface fades out and is destroyed when
    /// the fade is done (see [`App::finish_overlay_close`]).
    pub fn close_overlay(&mut self, platform: &mut Platform<AppEvent>) {
        let kind = self.state.overlay;
        let has_surface = self.outputs.iter().any(|o| o.overlay.is_some());
        if !(self.state.animations && kind.is_some() && has_surface) {
            self.close_overlay_now(platform);
            return;
        }
        self.overlay_state_closed();
        self.state.motion.closing = kind;
        self.state.motion.overlay = Some(motion::Anim::leave(Instant::now(), motion::FAST));
        for shell in &self.outputs {
            if let Some(id) = shell.overlay {
                // Keys go back to the shell right away, not to the fading surface.
                platform.drop_keyboard(id);
                self.dirty.insert(id);
            }
        }
        self.mark_canvas_dirty();
    }

    /// Hover highlight for surface `id`: a soft accent tint behind the element under the
    /// pointer, fading in, and the previous one fading out.
    fn draw_hover(&mut self, id: SurfaceId, scene: &mut ui::Scene) {
        let now = Instant::now();
        let t = &self.state.theme;
        let anim = self.state.animations;
        let mut tint = |rect: ui::geometry::Rect, p: f32| {
            if p > 0.01 {
                let c = ui::geometry::with_alpha(t.border, 0.13 * p);
                scene.fill_rounded(rect, c, 3.0);
            }
        };
        if let Some((s, r, since)) = self.hover {
            if s == id {
                let p = if anim {
                    motion::Anim::enter(since, motion::FAST).presence(now)
                } else {
                    1.0
                };
                tint(r, p);
            }
        }
        if let Some((s, r, since)) = self.hover_out {
            if s == id {
                let a = motion::Anim::leave(since, motion::FAST);
                if anim && !a.done(now) {
                    tint(r, a.presence(now));
                } else {
                    self.hover_out = None;
                }
            }
        }
    }

    /// Whether a hover fade is still running on `id`.
    pub fn hover_animating(&self, id: SurfaceId) -> bool {
        let now = Instant::now();
        self.state.animations
            && (self.hover.is_some_and(|(s, _, t)| {
                s == id && !motion::Anim::enter(t, motion::FAST).done(now)
            }) || self.hover_out.is_some_and(|(s, _, t)| {
                s == id && !motion::Anim::leave(t, motion::FAST).done(now)
            }))
    }

    pub fn mark_surface_dirty(&mut self, id: SurfaceId) {
        self.dirty.insert(id);
    }

    /// Destroy a fading-out overlay once its animation is over.
    pub fn finish_overlay_close(&mut self, platform: &mut Platform<AppEvent>) {
        if self.state.motion.closing.is_some()
            && self
                .state
                .motion
                .overlay
                .is_none_or(|a| a.done(Instant::now()))
        {
            self.destroy_overlay_surfaces(platform);
        }
    }

    fn overlay_state_closed(&mut self) {
        if self.state.overlay == Some(OverlayKind::TrayMenu) {
            crate::desktop::tray_menu_closed(self);
        }
        self.state.overlay = None;
        self.state.settings.form_state.editing = None;
        self.state.privacy.form_state.editing = None;
        self.popover = None;
    }

    /// Which forms are on screen (full window or a bar popover), for live rebuilds.
    pub fn forms_shown(&self) -> Option<crate::forms::Which> {
        match self.state.overlay {
            Some(OverlayKind::Settings) => Some(crate::forms::Which::Settings),
            Some(OverlayKind::Privacy) => Some(crate::forms::Which::Privacy),
            Some(OverlayKind::Popover) => crate::popover::which(self),
            _ => None,
        }
    }

    /// Close the overlay without a fade.
    pub fn close_overlay_now(&mut self, platform: &mut Platform<AppEvent>) {
        self.overlay_state_closed();
        self.destroy_overlay_surfaces(platform);
    }

    fn destroy_overlay_surfaces(&mut self, platform: &mut Platform<AppEvent>) {
        self.state.motion.closing = None;
        self.state.motion.overlay = None;
        for shell in &mut self.outputs {
            if let Some(id) = shell.overlay.take() {
                platform.destroy_surface(id);
                self.renderers.remove(&id);
                self.dirty.remove(&id);
                self.hits.remove(&id);
                self.pointer.remove(&id);
            }
        }
        self.mark_canvas_dirty();
    }

    pub fn toggle_overlay(&mut self, platform: &mut Platform<AppEvent>, kind: OverlayKind) {
        if self.state.overlay == Some(kind) {
            self.close_overlay(platform);
        } else {
            self.open_overlay(platform, kind);
        }
    }

    /// Create, resize or destroy the toast surface to match the toasts/OSD in the state.
    pub fn sync_toast_surface(&mut self, platform: &mut Platform<AppEvent>) {
        let want = !self.state.toasts.is_empty()
            || self.state.osd.is_some()
            || self.state.wispr.is_some()
            || !self.state.motion.toasts_out.is_empty();
        let Some(idx) = self.active_output_index() else {
            return;
        };
        let line = self.state.metrics.line;
        let height = required_height(&self.state, line).ceil().max(1.0) as u32;
        let width = (TOAST_W + 16.0) as u32;
        let top = self.outputs[idx]
            .layout
            .as_ref()
            .map(|l| {
                // Below the bar (desktop mode, bar on top) or the classic top bar.
                let edge = if l.is_desktop() {
                    if l.status_bar.y > 0.0 {
                        0.0
                    } else {
                        l.status_bar.bottom()
                    }
                } else {
                    l.top_bar.bottom()
                };
                edge.round() as i32 + 8
            })
            .unwrap_or(48);
        // Destroy toast surfaces on other outputs.
        for (i, shell) in self.outputs.iter_mut().enumerate() {
            if i != idx || !want {
                if let Some(id) = shell.toast.take() {
                    platform.destroy_surface(id);
                    self.renderers.remove(&id);
                    self.dirty.remove(&id);
                    self.hits.remove(&id);
                }
            }
        }
        if !want {
            return;
        }
        let shell = &mut self.outputs[idx];
        match shell.toast {
            Some(id) => {
                if platform.logical_size(id) != Some((width, height)) {
                    platform.set_layer_size(id, width, height);
                }
                self.dirty.insert(id);
            }
            None => match platform.create_layer_surface(LayerSpec::toast(
                shell.output,
                width,
                height,
                top,
            )) {
                Ok(id) => {
                    shell.toast = Some(id);
                    self.dirty.insert(id);
                }
                Err(e) => warn!("cannot create toast surface: {e:#}"),
            },
        }
    }

    // ─── Rendering ──────────────────────────────────────────────────────────

    pub fn render_dirty(&mut self, platform: &mut Platform<AppEvent>) {
        let ids: Vec<SurfaceId> = self.dirty.iter().copied().collect();
        for id in ids {
            self.render_surface(platform, id);
        }
    }

    pub fn render_surface(&mut self, platform: &mut Platform<AppEvent>, id: SurfaceId) {
        if !platform.is_configured(id) || platform.frame_pending(id) {
            return;
        }
        let Some(role) = platform.surface_role(id) else {
            self.dirty.remove(&id);
            return;
        };
        let Some((w, h)) = platform.logical_size(id) else {
            return;
        };
        if !self.renderers.contains_key(&id) {
            let handles = match platform.raw_handles(id) {
                Ok(h) => h,
                Err(e) => {
                    error!("no raw handles for surface {:?}: {e:#}", id);
                    self.dirty.remove(&id);
                    return;
                }
            };
            let scale = platform.scale(id) as f32;
            let (bw, bh) = platform.buffer_size(id).unwrap_or((w, h));
            match SurfaceRenderer::new(&mut self.gpu, handles, bw, bh, scale) {
                Ok(r) => {
                    self.renderers.insert(id, r);
                }
                Err(e) => {
                    error!("cannot create GPU surface: {e:#}");
                    self.dirty.remove(&id);
                    return;
                }
            }
        }
        self.state.now = Instant::now();
        let (wf, hf) = (w as f32, h as f32);
        let rendered = match role {
            SurfaceRole::Canvas => {
                let cursor_visible = self.last_cursor_visible;
                let focused =
                    self.state.shell_focused && self.state.focus == ui::state::PanelFocus::Terminal;
                let palette = terminal::Palette::from_theme(&self.state.theme);
                self.state.terminal.frame =
                    self.terminal
                        .frame(&palette, cursor_visible, focused, self.state.now);
                self.state.terminal.tabs = self.terminal.tab_infos();
                self.state.terminal.active = self.terminal.active_index();
                let primary = self.outputs.first().is_some_and(|o| o.canvas == id);
                let (r, layout) = ui::shell::render_canvas_for(&self.state, wf, hf, primary);
                if let Some(shell) = self.outputs.iter_mut().find(|o| o.canvas == id) {
                    shell.layout = Some(layout);
                }
                Some(r)
            }
            SurfaceRole::Overlay => {
                if self
                    .state
                    .overlay
                    .is_some_and(crate::desktop::is_desktop_overlay)
                {
                    let palette = terminal::Palette::from_theme(&self.state.theme);
                    let focused = self.state.overlay == Some(OverlayKind::Terminal);
                    let cursor_visible = self.last_cursor_visible;
                    self.state.terminal.frame =
                        self.terminal
                            .frame(&palette, cursor_visible, focused, self.state.now);
                    self.state.terminal.tabs = self.terminal.tab_infos();
                    self.state.terminal.active = self.terminal.active_index();
                }
                render_overlay(&self.state, wf, hf)
            }
            SurfaceRole::Toast => render_toasts(&self.state, wf, hf),
            SurfaceRole::Dock => Some(ui::shell::render_dock(&self.state, wf, hf)),
            SurfaceRole::Strip if self.reveal_zone == Some(id) => Some(ui::shell::Rendered {
                scene: ui::Scene::new(wf, hf, [0.0, 0.0, 0.0, 0.0]),
                hits: ui::hit::HitMap::default(),
            }),
            SurfaceRole::Strip if self.chrome_rect(id).is_some() => {
                let layout = self
                    .outputs
                    .iter()
                    .find(|o| o.chrome.is_some_and(|(s, _)| s == id))
                    .and_then(|o| o.layout);
                layout.map(|l| ui::shell::render_classic_bars(&self.state, wf, hf, &l))
            }
            SurfaceRole::Strip if self.handle_of(id).is_some() => {
                let h = self
                    .handle_of(id)
                    .unwrap_or(ui::hit::ResizeHandle::FsTerminal);
                Some(ui::shell::render_handle(&self.state, wf, hf, h))
            }
            SurfaceRole::Strip => {
                let bar = self
                    .outputs
                    .iter()
                    .find(|o| o.strip.is_some_and(|(s, _)| s == id))
                    .and_then(|o| o.layout.as_ref())
                    .is_some_and(|l| l.is_desktop());
                if bar {
                    Some(ui::shell::render_bar(&self.state, wf, hf))
                } else {
                    self.state.terminal.tabs = self.terminal.tab_infos();
                    self.state.terminal.active = self.terminal.active_index();
                    Some(render_strip(&self.state, wf, hf))
                }
            }
            SurfaceRole::Reserver(_) | SurfaceRole::Window => None,
        };
        let Some(rendered) = rendered else {
            self.dirty.remove(&id);
            return;
        };
        let mut rendered = rendered;
        // The hover tint follows this frame's layout: things move without the pointer moving
        // (the Aetheris message box grows upward as you type), and a tint kept at the old
        // rectangle showed as a stray lighter band across the box.
        if let Some((s, _, since)) = self.hover {
            if s == id {
                self.hover = self
                    .pointer
                    .get(&id)
                    .and_then(|(x, y)| rendered.hits.resolve_rect(*x as f32, *y as f32))
                    .filter(|(r, t)| crate::input::hoverable(*t) && r.w * r.h < 400.0 * 300.0)
                    .map(|(r, _)| (id, r, since));
            }
        }
        // A fading-out tint only stays while its element is still where it was.
        if let Some((s, r, _)) = self.hover_out {
            if s == id
                && rendered
                    .hits
                    .resolve_rect(r.x + r.w / 2.0, r.y + r.h / 2.0)
                    .map(|(nr, _)| nr)
                    != Some(r)
            {
                self.hover_out = None;
            }
        }
        self.draw_hover(id, &mut rendered.scene);
        self.hits.insert(id, rendered.hits);
        if !platform.request_frame(id) {
            return;
        }
        let renderer = self.renderers.get_mut(&id).expect("renderer");
        match renderer.render(&mut self.gpu, &rendered.scene) {
            Ok(true) => {
                self.frames += 1;
                let role = format!("{:?}", platform.surface_role(id));
                *self.frames_by_role.entry(role).or_default() += 1;
                self.dirty.remove(&id);
            }
            Ok(false) => {
                // Surface lost/outdated: keep dirty and retry on the next frame.
                platform.commit(id);
            }
            Err(e) => {
                error!("render failed on {:?}: {e:#}", id);
                platform.commit(id);
                self.dirty.remove(&id);
            }
        }
    }

    /// Move keyboard focus to the shell canvas (from an app window or at login). Apps tile over
    /// the terminal, so when this workspace has windows switch to an empty one first, where the
    /// terminal is visible (SUPER+1..9 goes back).
    pub fn focus_shell(&mut self, platform: &mut Platform<AppEvent>) {
        if let Some(h) = &self.hypr {
            if h.active_workspace_windows().unwrap_or(0) > 0 {
                if let Err(e) = h.focus_empty_workspace() {
                    warn!("switching to an empty workspace: {e:#}");
                }
            }
        }
        if let Some(canvas) = self.primary().map(|s| s.canvas) {
            if self.focus_surface != Some(canvas) {
                platform.grab_keyboard(canvas);
                self.focus_grab = Some(canvas);
            }
        }
    }

    /// Give the primary canvas keyboard focus without touching windows or workspaces (typing
    /// into a classic panel, e.g. the Aetheris composer).
    pub fn focus_canvas(&mut self, platform: &mut Platform<AppEvent>) {
        if let Some(canvas) = self.primary().map(|s| s.canvas) {
            if self.focus_surface != Some(canvas) {
                platform.grab_keyboard(canvas);
                self.focus_grab = Some(canvas);
            }
        }
    }

    /// Show the terminal in the centre: windows tiled over it are minimized into tabs (click a
    /// tab to bring one back), then the shell takes keyboard focus.
    pub fn bring_terminal_forward(&mut self, platform: &mut Platform<AppEvent>) {
        // Minimize every tiled window on the primary output's visible workspace, read live from
        // Hyprland (the cached view can lag behind, which left Brave covering the terminal).
        if let Some(sock) = &self.hypr {
            self.hypr_state.resync(sock);
        }
        let primary = self.primary().map(|o| o.name.clone()).unwrap_or_default();
        let ws = self.hypr_state.active_workspace_of(Some(&primary));
        let covering: Vec<String> = self
            .hypr_state
            .clients
            .iter()
            .filter(|c| Some(c.workspace_id) == ws && !c.floating && !c.minimized())
            .map(|c| c.address.clone())
            .collect();
        for address in covering {
            crate::input::window_action(self, &address, crate::input::WindowAction::Minimize);
        }
        if let Some(canvas) = self.primary().map(|s| s.canvas) {
            platform.grab_keyboard(canvas);
            self.focus_grab = Some(canvas);
        }
        self.state.shell_focused = true;
        self.update_hypr_view();
        self.mark_canvas_dirty();
    }

    /// ranger in a new terminal tab (the eDEX file manager), in `path` or the file panel's
    /// directory; the tab closes when ranger quits.
    pub fn open_files(
        &mut self,
        platform: &mut Platform<AppEvent>,
        path: Option<std::path::PathBuf>,
    ) -> std::result::Result<(), String> {
        let dir = path.unwrap_or_else(|| self.state.filesystem.cwd.clone());
        let (dir, select) = if dir.is_dir() {
            (dir, None)
        } else {
            (
                dir.parent().map(|p| p.to_path_buf()).unwrap_or_default(),
                Some(dir),
            )
        };
        // Borders and column ratios closer to the eDEX look; colours follow the terminal palette,
        // which follows the theme.
        let mut args = vec![
            "--cmd=set draw_borders both".to_string(),
            "--cmd=set column_ratios 1,3,3".to_string(),
        ];
        if let Some(file) = select {
            args.push(format!("--selectfile={}", file.display()));
        } else {
            args.push(dir.display().to_string());
        }
        if !launcher::desktop::executable_exists("ranger") {
            return Err("ranger is not installed".into());
        }
        let idx = self
            .terminal
            .new_command_tab("ranger", args, Some(dir))
            .map_err(|e| format!("{e:#}"))?;
        self.terminal.set_label(idx, "Files");
        self.state.focus = ui::state::PanelFocus::Terminal;
        self.bring_terminal_forward(platform);
        crate::ipc_handler::show_osd(
            self,
            platform,
            "FILES (ranger)  //  arrows move, Enter opens, q closes the tab",
            -1.0,
            false,
        );
        self.mark_canvas_dirty();
        Ok(())
    }

    fn cursor_visible(&self) -> bool {
        if !self.config.terminal.cursor_blink || !self.terminal.cursor_blinks() {
            return true;
        }
        let since = self.state.now.duration_since(self.last_input).as_millis();
        since < 500 || (since / 530).is_multiple_of(2)
    }

    // ─── Config ─────────────────────────────────────────────────────────────

    pub fn apply_config_to_state(&mut self) {
        // A theme installed after start (an update brought it, or a user theme was added):
        // read the theme folders again instead of falling back to the default look.
        if !self.themes.contains_key(&self.config.appearance.theme) {
            self.themes = load_all_themes();
        }
        self.state.link.enabled = self.config.link.enabled;
        let c = &self.config;
        let theme = self
            .themes
            .get(&c.appearance.theme)
            .cloned()
            .unwrap_or_else(ui::theme::builtin_edex);
        // One accent everywhere (the preset's, or the wallpaper's when it asks for that).
        self.state.theme = match crate::desktop::accent(self) {
            Some(a) => theme.with_accent(a),
            None => theme,
        };
        let c = &self.config;
        self.state.theme.glow = c.appearance.border_glow;
        if self.opts.smoke.is_none() {
            publish_greeter_theme(&self.state.theme.name);
        }
        if c.appearance.theme_apps && self.opts.smoke.is_none() {
            let ty = &self.desktop.preset.typography;
            crate::brave::sync(crate::brave::ThemeInfo::from_theme(
                &self.state.theme,
                &ty.ui_font,
                &ty.mono_font,
            ));
            let font = if c.appearance.font.is_empty() {
                "JetBrainsMono Nerd Font".to_string()
            } else {
                c.appearance.font.clone()
            };
            let pt = ((c.appearance.font_size * 0.75).round() as u32).clamp(8, 16);
            let key = (self.state.theme.name.clone(), font.clone(), pt);
            if self.toolkit_key.as_ref() != Some(&key) {
                let xdg = |var: &str, fallback: &str| {
                    std::env::var_os(var)
                        .filter(|v| !v.is_empty())
                        .map(std::path::PathBuf::from)
                        .or_else(|| {
                            std::env::var_os("HOME")
                                .map(|h| std::path::PathBuf::from(h).join(fallback))
                        })
                };
                if let (Some(config), Some(data)) = (
                    xdg("XDG_CONFIG_HOME", ".config"),
                    xdg("XDG_DATA_HOME", ".local/share"),
                ) {
                    let others = crate::toolkits::other_desktops();
                    let scope = crate::toolkits::scope_for(&c.appearance.theme_gsettings, &others);
                    crate::toolkits::apply(&config, &data, &self.state.theme, &font, pt, scope);
                }
                self.toolkit_key = Some(key);
            }
        }
        let font = if c.appearance.font.is_empty() {
            None
        } else {
            Some(c.appearance.font.clone())
        };
        if self.gpu.font_family() != font.as_deref() {
            self.gpu.set_font_family(font);
        }
        self.state.metrics = self
            .gpu
            .metrics(c.appearance.font_size, c.terminal.font_size);
        self.state.layout_cfg = ui::LayoutConfig {
            fs_split: c.layout.fs_split,
            sysinfo_split: c.layout.sysinfo_split,
            keyboard_visible: c.appearance.keyboard_visible,
            ..Default::default()
        };
        self.state.scanlines = c.appearance.scanlines;
        // A software renderer redraws the whole canvas on the CPU: no continuous border pulse there.
        self.state.animations = c.appearance.animations && !self.gpu.is_software();
        self.terminal.set_config(terminal_config(c));
        apply_notification_config(&mut self.store, c);
        self.state.notifications.dnd = self.store.dnd;
        self.state.status.dnd = self.store.dnd;
        crate::desktop::apply_look(self);
        crate::desktop::sync_status(self);
        self.update_lid_inhibitor();
    }

    /// Hold logind's lid inhibitor while the lid action is not logind's default (suspend); the
    /// Hyprland lid bind then calls `edex-de ipc action lid-close`.
    fn update_lid_inhibitor(&mut self) {
        let want = self.hypr.is_some() && self.config.power.lid_close != "suspend";
        if want && self.lid_inhibitor.is_none() {
            match system::power::inhibit_lid() {
                Ok(fd) => {
                    info!(action = %self.config.power.lid_close, "holding the logind lid inhibitor");
                    self.lid_inhibitor = Some(fd);
                }
                Err(e) => warn!("cannot take the lid inhibitor: {e:#}"),
            }
        } else if !want && self.lid_inhibitor.take().is_some() {
            info!("released the logind lid inhibitor (logind suspends on lid close)");
        }
    }

    /// The lid was closed (Hyprland switch bind). Only acts while the inhibitor is held.
    pub fn lid_closed(&mut self) {
        if self.lid_inhibitor.is_none() {
            return;
        }
        let via = self.hypr.is_some();
        let action = self.config.power.lid_close.clone();
        info!(%action, "lid closed");
        let res = match action.as_str() {
            "lock" => launcher::runner::spawn_detached(&settings::paths::lock_command(), via),
            "poweroff" => system::power::logind(system::LogindAction::PowerOff),
            "hibernate" => system::power::logind(system::LogindAction::Hibernate),
            _ => Ok(()),
        };
        if let Err(e) = res {
            warn!("lid action {action} failed: {e:#}");
        }
    }

    /// Persist the config, apply it to the shell and export the Hyprland side.
    pub fn commit_config(&mut self, platform: &mut Platform<AppEvent>, export_hypr: bool) {
        self.config.sanitize();
        // Look fields edited through the classic settings become a "(custom)" preset.
        let before = self.config.appearance.preset.clone();
        if !self.desktop.saving {
            crate::desktop::customise_from_config(self);
        }
        let export_hypr = export_hypr || before != self.config.appearance.preset;
        if let Err(e) = settings::save(&self.opts.config_path, &self.config) {
            warn!("cannot save config: {e:#}");
            self.state.settings.status = Some(format!("save failed: {e}"));
        }
        self.apply_config_to_state();
        self.relayout(platform);
        if export_hypr {
            self.export_hypr();
        }
        self.mark_all_dirty();
    }

    pub fn export_hypr(&mut self) {
        let dir = settings::paths::config_dir();
        let lock = format!(
            "hyprlock --config {}",
            settings::paths::hyprlock_config().display()
        );
        let look = crate::desktop::look_export(self);
        match settings::hypr_export::export(&self.config, &look, &dir, &lock) {
            Ok(changed) => {
                if changed.lua {
                    if let Some(h) = &self.hypr {
                        if let Err(e) = h.reload() {
                            warn!("hyprctl reload failed: {e:#}");
                        }
                    }
                }
                if changed.hypridle && self.hypr.is_some() {
                    // hypridle does not watch its config: restart it on the new one.
                    let conf = dir.join("hypr/hypridle.conf");
                    let cmd = format!(
                        "pkill -x hypridle; sleep 0.2; exec hypridle -c {}",
                        launcher::desktop::shell_quote(&conf.display().to_string())
                    );
                    if let Err(e) = launcher::runner::spawn_detached(&cmd, true) {
                        warn!("cannot restart hypridle: {e:#}");
                    }
                }
                if changed.session_env {
                    info!(gpu = %self.config.display.gpu, "GPU choice saved; applies at the next login");
                }
            }
            Err(e) => warn!("cannot export Hyprland config: {e:#}"),
        }
    }

    pub fn reload_config(&mut self, platform: &mut Platform<AppEvent>) {
        // A half-finished hand edit with a TOML syntax error would load as all defaults and
        // throw away the running theme, layout and hotkeys; keep the current config until the
        // file parses again (type errors are still dropped per key by the lenient loader).
        if let Some(e) = config_syntax_error(&self.opts.config_path) {
            warn!(
                "config {} has a syntax error ({e}); keeping the current settings",
                self.opts.config_path.display()
            );
            return;
        }
        let mut c = settings::load(&self.opts.config_path);
        c.sanitize();
        if c != self.config {
            info!("configuration reloaded");
            self.config = c;
            crate::desktop::load_preset(self);
            self.apply_config_to_state();
            self.relayout(platform);
            self.mark_all_dirty();
            if self.forms_shown() == Some(crate::forms::Which::Settings) {
                crate::forms::settings::rebuild(self);
            }
        }
    }

    pub fn set_theme(&mut self, platform: &mut Platform<AppEvent>, name: &str) -> bool {
        if !self.themes.contains_key(name) {
            return false;
        }
        self.config.appearance.theme = name.to_string();
        self.commit_config(platform, false);
        true
    }

    // ─── Hyprland view ──────────────────────────────────────────────────────

    pub fn update_hypr_view(&mut self) {
        self.state.hypr_connected = self.hypr_state.connected;
        self.state.workspaces = self.hypr_state.workspace_strip(None);
        self.state.active_window = self
            .hypr_state
            .active_window
            .as_ref()
            .map(|(_, t)| t.clone());
        self.state.windows = self.hypr_state.window_tabs();
        let primary = self.primary().map(|o| o.name.clone()).unwrap_or_default();
        let tiled = self.hypr_state.tiled_on(&primary);
        self.state.apps_cover_terminal = tiled;
        self.state.wide_tab_strip = tiled && !self.reserve_sides_on(&primary);
        if self.hypr_state.connected {
            self.state.kb_layout = self.hypr_state.short_layout();
        } else {
            self.state.kb_layout = self.config.input.kb_layout.clone();
        }
        self.mark_canvas_dirty();
    }

    /// Forget a dead Hyprland event socket: unregister its fd source (level-triggered on an
    /// fd at EOF, it would wake the loop forever, pinning a CPU core) and schedule reconnects.
    fn drop_hypr_events(&mut self, platform: &mut Platform<AppEvent>) {
        if let Some(token) = self.hypr_events_token.take() {
            platform.loop_handle.remove(token);
        }
        self.hypr_events = None;
        self.hypr_state.connected = false;
        let delay = next_hypr_backoff(Duration::ZERO);
        self.hypr_reconnect = Some((Instant::now() + delay, delay));
        self.update_hypr_view();
    }

    /// Retry the Hyprland event socket after it dropped (Hyprland restarting), with backoff.
    fn retry_hypr_events(&mut self, platform: &mut Platform<AppEvent>) {
        let Some((at, delay)) = self.hypr_reconnect else {
            return;
        };
        if Instant::now() < at || self.hypr_events.is_some() {
            return;
        }
        let connected = hypr::instance_dir()
            .ok_or_else(|| anyhow::anyhow!("no Hyprland instance directory"))
            .and_then(|dir| EventStream::connect(&dir))
            .and_then(|stream| {
                let token = register_readable(platform, stream.stream(), AppEvent::HyprReadable)?;
                Ok((stream, token))
            });
        match connected {
            Ok((stream, token)) => {
                info!("Hyprland event socket reconnected");
                self.hypr_events = Some(stream);
                self.hypr_events_token = Some(token);
                self.hypr_reconnect = None;
                if let Some(sock) = &self.hypr {
                    self.hypr_state.resync(sock);
                }
                self.update_hypr_view();
            }
            Err(e) => {
                let delay = next_hypr_backoff(delay);
                debug!("Hyprland event socket reconnect failed ({e:#}); next try in {delay:?}");
                self.hypr_reconnect = Some((Instant::now() + delay, delay));
            }
        }
    }

    pub fn drain_hypr(&mut self, platform: &mut Platform<AppEvent>) {
        let Some(stream) = self.hypr_events.as_mut() else {
            return;
        };
        let mut events = Vec::new();
        let closed = match stream.drain(&mut events) {
            Ok(true) => false,
            Ok(false) => {
                warn!("Hyprland event socket closed");
                true
            }
            // drain() already retries EINTR and stops at EAGAIN: anything else (a reset
            // connection) is just as dead, and the level-triggered source would spin on it.
            Err(e) => {
                warn!("Hyprland events: {e:#}");
                true
            }
        };
        if closed {
            self.drop_hypr_events(platform);
        }
        let mut resync = false;
        for ev in &events {
            if self.hypr_state.apply(ev) {
                resync = true;
            }
            if let hypr::HyprEvent::Bell(_) = ev {
                self.state.terminal.frame.bell = true;
            }
            // An app's own minimize button (xdg set_minimized): Hyprland only reports it, and
            // the app stops drawing as if hidden while it still covers its tile (the glitch Ari
            // saw with Brave). Park it like the eDEX minimize button does; restore on request.
            if let hypr::HyprEvent::Minimized { address, minimized } = ev {
                if let Some(h) = &self.hypr {
                    let res = if *minimized {
                        h.minimize_window(address)
                    } else {
                        let ws = self.hypr_state.active_workspace_of(None).unwrap_or(1);
                        h.restore_window(address, ws)
                    };
                    if let Err(e) = res {
                        warn!("minimize request for {address}: {e:#}");
                    }
                    resync = true;
                }
            }
        }
        if resync {
            if let Some(sock) = &self.hypr {
                self.hypr_state.resync(sock);
            }
        }
        if !events.is_empty() {
            self.update_hypr_view();
            // A window was maximized or restored: give it (or take back) the side panels' space.
            let changed = self
                .outputs
                .iter()
                .any(|o| self.applied_sides.get(&o.name) != Some(&self.reserve_sides_on(&o.name)));
            if changed {
                self.relayout(platform);
            } else {
                self.sync_strip_surfaces(platform);
                crate::desktop::sync_dock(self, platform);
            }
        }
    }

    // ─── Timers ─────────────────────────────────────────────────────────────

    pub fn tick_clock(&mut self) {
        let now = chrono::Local::now();
        self.state.clock = now.format("%H:%M:%S").to_string();
        self.state.date = now.format("%a %d %b %Y").to_string();
        if self.state.hostname.is_empty() || self.state.hostname == "edex" {
            self.state.hostname = self.sysmon.snapshot().hostname.clone();
        }
        self.mark_canvas_dirty();
    }

    pub fn handle_tick(&mut self, platform: &mut Platform<AppEvent>, tick: Tick) {
        match tick {
            Tick::Clock => {
                if self.state.media.as_ref().is_some_and(|m| m.playing) {
                    crate::desktop::sync_media(self);
                }
                self.tick_clock();
                if !self.idle_watching {
                    self.idle_watching = platform.watch_idle(5 * 60 * 1000);
                    if self.idle_watching {
                        info!("session idle watch on (presence counts input to any app)");
                    }
                }
                crate::aetheris::presence_tick(self);
                crate::link::tick(self);
                crate::updater::tick(self);
                crate::aetheris::retry_tick(self);
                crate::notes::autosave(self, false);
                crate::overlays::dnd_tick(self, platform);
                crate::forms::settings::bt_tick(self);
                self.retry_hypr_events(platform);
                self.sync_reveal(platform);
                if self.watcher.as_ref().is_some_and(|w| w.changed()) {
                    self.reload_config(platform);
                }
                if let Some(smoke) = self.opts.smoke {
                    if self.started.elapsed() >= smoke {
                        self.quit = true;
                    }
                }
            }
            Tick::Sysmon => {
                crate::status::refresh_sysinfo(self);
                self.mark_canvas_dirty();
            }
            Tick::Privacy => {
                if crate::desktop::poll_power_source(self) {
                    crate::desktop::load_preset(self);
                    self.apply_config_to_state();
                    self.relayout(platform);
                    self.export_hypr();
                    self.mark_all_dirty();
                }
                crate::status::refresh_privacy(self);
                if self.forms_shown() == Some(crate::forms::Which::Privacy) {
                    self.system.send(SysRequest::PrivacyQuery);
                }
                self.mark_canvas_dirty();
            }
            Tick::Anim => {
                let now = Instant::now();
                self.state.now = now;
                // Safety net for transitions: frame callbacks drive them, this makes sure a
                // missed callback never leaves something half-faded.
                self.finish_overlay_close(platform);
                self.step_resize(platform);
                self.reveal_tick(platform);
                crate::wispr::tick(self, platform);
                if self
                    .state
                    .wispr
                    .as_ref()
                    .is_some_and(|w| w.phase == ui::state::WisprPhase::Listening)
                {
                    // The listening dot breathes and the seconds count.
                    self.mark_toast_dirty();
                }
                // Eased form scrolling also advances here if frame callbacks stall.
                if crate::forms::step_scroll(self) {
                    self.mark_overlay_dirty();
                }
                if self.state.motion.busy(now) {
                    for shell in &self.outputs {
                        if let Some(id) = shell.overlay {
                            self.dirty.insert(id);
                        }
                    }
                    self.mark_toast_dirty();
                    self.render_dirty(platform);
                }
                let mut dirty = false;
                if !self.state.boot.done {
                    self.state.boot.update(now);
                    dirty = true;
                }
                if self.state.animations && self.gpu.is_software() {
                    // The adapter is only known after the first surface is configured.
                    info!("software renderer: border pulse disabled to save CPU");
                    self.state.animations = false;
                    dirty = true;
                }
                let mut pulse_changed = false;
                // The border pulse repaints every shell surface ~8 times a second. Nobody is
                // looking at it while eDEX gets no input, so it pauses after 30 s: at rest eDEX
                // only redraws for the clock, the monitors and real changes.
                let resting = now.duration_since(self.last_activity) > Duration::from_secs(30);
                if self.state.animations && !resting {
                    let pulse = self.state.pulse();
                    if pulse != self.last_pulse {
                        self.last_pulse = pulse;
                        pulse_changed = true;
                        dirty = true;
                    }
                }
                // At rest the terminal cursor stays solid instead of blinking; a blink only
                // repaints the canvas (the terminal), not the bar and handle surfaces.
                let cursor = resting || self.cursor_visible();
                if cursor != self.last_cursor_visible {
                    self.last_cursor_visible = cursor;
                    for shell in &self.outputs {
                        self.dirty.insert(shell.canvas);
                    }
                }
                if dirty {
                    self.mark_canvas_dirty();
                    if pulse_changed {
                        self.mark_overlay_dirty();
                    }
                }
            }
            Tick::Toast => {
                let now = Instant::now();
                if !self.state.motion.busy(now) && self.state.motion.gc(now) {
                    self.sync_toast_surface(platform);
                    self.mark_toast_dirty();
                }
                let expired = self.store.expire(now);
                let mut changed = !expired.is_empty();
                for id in expired {
                    if let Some(s) = &self.notif_server {
                        s.emit_closed(id, notifications::server::CLOSE_EXPIRED);
                    }
                    crate::link::toast_closed(self, platform, id, false);
                }
                if self.state.osd.is_some() && osd_expired(&self.state, now) {
                    self.state.osd = None;
                    changed = true;
                }
                if changed {
                    crate::status::sync_toasts(self);
                    self.sync_toast_surface(platform);
                }
            }
        }
    }

    // ─── Events ─────────────────────────────────────────────────────────────

    pub fn handle_event(
        &mut self,
        platform: &mut Platform<AppEvent>,
        event: PlatformEvent<AppEvent>,
    ) {
        match event {
            PlatformEvent::OutputAdded(info) => {
                self.add_output(platform, info.id);
            }
            PlatformEvent::OutputChanged(info) => {
                if self.outputs.iter().any(|o| o.output == info.id) {
                    self.relayout(platform);
                }
            }
            PlatformEvent::OutputRemoved(id) => self.remove_output(platform, id),
            PlatformEvent::Configure {
                surface,
                width,
                height,
                scale,
            } => {
                if let Some(r) = self.renderers.get_mut(&surface) {
                    let (bw, bh) = platform.buffer_size(surface).unwrap_or((width, height));
                    r.resize(&self.gpu, bw, bh, scale as f32);
                }
                if platform.surface_role(surface) == Some(SurfaceRole::Canvas) {
                    self.relayout(platform);
                }
                if !matches!(
                    platform.surface_role(surface),
                    Some(SurfaceRole::Reserver(_))
                ) {
                    self.dirty.insert(surface);
                }
            }
            PlatformEvent::ScaleChanged { surface, scale } => {
                if let Some(r) = self.renderers.get_mut(&surface) {
                    let (w, h) = platform.buffer_size(surface).unwrap_or(r.size());
                    r.resize(&self.gpu, w, h, scale as f32);
                }
                self.dirty.insert(surface);
            }
            PlatformEvent::Frame { surface } => {
                self.step_resize(platform);
                self.finish_overlay_close(platform);
                if self.hover_animating(surface) {
                    self.dirty.insert(surface);
                }
                if platform.surface_role(surface) == Some(SurfaceRole::Overlay)
                    && crate::forms::step_scroll(self)
                {
                    self.dirty.insert(surface);
                }
                // Keep drawing every frame while something is moving.
                if self.state.animations && self.state.motion.busy(Instant::now()) {
                    match platform.surface_role(surface) {
                        Some(SurfaceRole::Overlay) | Some(SurfaceRole::Toast) => {
                            self.dirty.insert(surface);
                        }
                        Some(SurfaceRole::Canvas) if self.state.motion.page.is_some() => {
                            self.dirty.insert(surface);
                        }
                        _ => {}
                    }
                } else if self.state.motion.gc(Instant::now()) {
                    self.sync_toast_surface(platform);
                    self.mark_toast_dirty();
                }
                if self.dirty.contains(&surface) {
                    self.render_surface(platform, surface);
                }
            }
            PlatformEvent::KeyboardEnter { surface } => {
                self.focus_surface = Some(surface);
                if self.focus_grab == Some(surface) {
                    platform.release_keyboard_grab(surface);
                    self.focus_grab = None;
                }
                if platform.surface_role(surface) == Some(SurfaceRole::Canvas) {
                    self.state.shell_focused = true;
                }
                self.mark_canvas_dirty();
            }
            PlatformEvent::KeyboardLeave { surface } => {
                if self.focus_surface == Some(surface) {
                    self.focus_surface = None;
                }
                // From an overlay too (Escape closing it, a key opening an app window): the
                // release goes elsewhere and the key would stay lit.
                crate::input::keyboard_left(&mut self.state.keyboard);
                if platform.surface_role(surface) == Some(SurfaceRole::Canvas) {
                    self.state.shell_focused = false;
                    crate::panels::dismiss(self);
                }
                self.mark_canvas_dirty();
            }
            PlatformEvent::Key { surface, key } => {
                self.last_input = Instant::now();
                self.last_activity = self.last_input;
                crate::input::key(self, platform, surface, key);
            }
            PlatformEvent::ModifiersChanged { modifiers } => {
                let kb = &mut self.state.keyboard;
                kb.shift = modifiers.shift;
                kb.ctrl = modifiers.ctrl;
                kb.alt = modifiers.alt;
                kb.logo = modifiers.logo;
                kb.caps_lock = modifiers.caps_lock;
                self.mark_canvas_dirty();
            }
            PlatformEvent::PointerEnter { surface, x, y } => {
                self.reveal_pointer(platform, surface, true);
                if platform.surface_role(surface) == Some(SurfaceRole::Dock) {
                    crate::desktop::dock_hover(self, platform, true);
                }
                self.pointer.insert(surface, (x, y));
                crate::input::pointer_motion(self, platform, surface, x, y);
            }
            PlatformEvent::PointerLeave { surface } => {
                self.reveal_pointer(platform, surface, false);
                if platform.surface_role(surface) == Some(SurfaceRole::Dock) {
                    crate::desktop::dock_hover(self, platform, false);
                }
                self.pointer.remove(&surface);
                if let Some((s, r, _)) = self.hover.filter(|(s, _, _)| *s == surface) {
                    self.hover = None;
                    self.hover_out = Some((s, r, Instant::now()));
                    self.dirty.insert(s);
                }
                self.state.keyboard.hover = None;
                self.state.resize.hover = None;
                self.mark_canvas_dirty();
            }
            PlatformEvent::PointerMotion { surface, x, y } => {
                self.last_activity = Instant::now();
                self.pointer.insert(surface, (x, y));
                crate::input::pointer_motion(self, platform, surface, x, y);
            }
            PlatformEvent::PointerButton {
                surface,
                button,
                pressed,
                x,
                y,
            } => {
                self.last_input = Instant::now();
                self.last_activity = self.last_input;
                self.pointer.insert(surface, (x, y));
                crate::input::pointer_button(self, platform, surface, button, pressed, x, y);
            }
            PlatformEvent::PointerAxis {
                surface,
                dx,
                dy,
                x,
                y,
            } => {
                self.last_activity = Instant::now();
                crate::input::pointer_axis(self, platform, surface, dx, dy, x, y);
            }
            PlatformEvent::Closed { surface } => {
                if self.outputs.iter().any(|o| o.canvas == surface) {
                    warn!("canvas closed by the compositor");
                    if let Some(shell) = self.outputs.iter().find(|o| o.canvas == surface) {
                        let out = shell.output;
                        self.remove_output(platform, out);
                    }
                } else if self.outputs.iter().any(|o| o.overlay == Some(surface)) {
                    self.close_overlay(platform);
                }
            }
            PlatformEvent::DragMotion { surface, x, y } => {
                crate::dnd::drag_motion(self, surface, x, y)
            }
            PlatformEvent::DragLeft { .. } => crate::dnd::drag_left(self),
            PlatformEvent::UserIdle(idle) => {
                info!(idle, "session idle");
                self.session_idle = idle;
                crate::aetheris::presence_tick(self);
            }
            PlatformEvent::Drop {
                surface,
                x,
                y,
                paths,
                moved,
            } => crate::dnd::dropped(self, platform, surface, x, y, paths, moved),
            PlatformEvent::DragEnded { dropped, moved } => {
                crate::dnd::drag_ended(self, dropped, moved)
            }
            PlatformEvent::Paste { text, primary: _ } => {
                let for_terminal = osc52_paste_due(
                    self.osc52_paste_until.take(),
                    Instant::now(),
                    self.terminal.wants_clipboard(),
                );
                if for_terminal {
                    // The reply to a terminal's OSC 52 read: answer the requesting tab even
                    // when the Aetheris, Notes or Link panel has focus.
                    self.terminal.paste(&text);
                } else {
                    self.insert_text(&text);
                }
            }
            PlatformEvent::App(app_event) => self.handle_app_event(platform, app_event),
        }
    }

    /// Text into whatever eDEX has focused (an open overlay, the chat composer, notes, or the
    /// terminal as a bracketed paste): clipboard pastes and Wispr Flow dictation.
    /// `false` when nothing focused takes text (an overlay without a text input).
    pub fn insert_text(&mut self, text: &str) -> bool {
        if crate::link::replying(self) {
            crate::link::reply_paste(self, text);
            return true;
        }
        if self.state.overlay.is_some() {
            let taken = crate::overlays::paste(self, text);
            self.mark_overlay_dirty();
            return taken;
        } else if self.state.focus == ui::state::PanelFocus::Aetheris {
            return crate::panels::paste(self, text);
        } else if self.state.focus == ui::state::PanelFocus::Notes {
            crate::notes::paste(self, text);
        } else if self.state.focus == ui::state::PanelFocus::Link {
            crate::link::paste(self, text);
        } else {
            self.terminal.paste(text);
        }
        true
    }

    fn handle_app_event(&mut self, platform: &mut Platform<AppEvent>, event: AppEvent) {
        match event {
            AppEvent::Term(e) => {
                match &e {
                    TermEvent::Bell(_) => self.terminal_bell(),
                    TermEvent::ClipboardStore(text) => platform.copy_to_clipboard(text.clone()),
                    TermEvent::ClipboardLoad(..) if self.config.terminal.osc52_read => {
                        self.osc52_paste_until = Some(Instant::now() + OSC52_PASTE_WAIT);
                        platform.request_paste();
                    }
                    _ => {}
                }
                if matches!(e, TermEvent::ColorRequest(..)) {
                    self.terminal
                        .set_palette(terminal::Palette::from_theme(&self.state.theme));
                }
                if self.terminal.handle_event(e) {
                    self.mark_canvas_dirty();
                }
                if self.terminal.active_exited() && self.terminal.len() == 1 {
                    // Keep at least one live shell.
                    self.state.terminal.frame.exited = self.state.terminal.frame.exited.or(Some(0));
                }
            }
            AppEvent::Notify(ev) => crate::status::notification_event(self, platform, ev),
            AppEvent::Sys(reply) => crate::status::system_reply(self, platform, reply),
            AppEvent::HyprReadable => self.drain_hypr(platform),
            AppEvent::IpcReadable => crate::ipc_handler::drain(self, platform),
            AppEvent::Tick(t) => self.handle_tick(platform, t),
            AppEvent::LauncherUpdated => {
                if self.popover == Some(crate::popover::Pop::Clipboard) {
                    crate::popover::sync_rows(self);
                }
                if self.state.overlay == Some(OverlayKind::Launcher) {
                    crate::overlays::refresh_launcher(self);
                    self.mark_overlay_dirty();
                }
            }
            AppEvent::Bus(ev) => crate::desktop::on_bus(self, ev),
            AppEvent::Icon(key, img) => {
                if let Some(img) = img {
                    self.state.icons.insert(key, img);
                    self.mark_canvas_dirty();
                    self.mark_overlay_dirty();
                    self.mark_dock_dirty();
                }
            }
            AppEvent::Wallpaper(img) => crate::desktop::on_wallpaper(self, platform, img),
            AppEvent::Ae(ev) => crate::aetheris::on_event(self, platform, ev),
            AppEvent::Update(ev) => crate::updater::on_event(self, platform, ev),
            AppEvent::Wispr(ev) => crate::wispr::on_event(self, platform, ev),
            AppEvent::Link(ev) => {
                crate::link::on_event(self, platform, ev);
                // Settings → Bluetooth shows the phone, the pairing link and Pair/Unpair.
                // Not while a field is being edited: a rebuild would drop what is typed.
                if self.forms_shown() == Some(crate::forms::Which::Settings)
                    && self.state.settings.active == crate::forms::settings::TAB_BLUETOOTH
                    && self.state.settings.form_state.editing.is_none()
                {
                    crate::forms::settings::rebuild(self);
                }
            }
            AppEvent::BtPrompt(p) => crate::forms::settings::bt_prompt(self, platform, p),
            AppEvent::FileOp(done) => crate::dnd::op_done(self, platform, done),
            AppEvent::LaunchFailed(f) => {
                let (summary, body) = launch_failure_text(&f);
                crate::status::push_local_notification(self, platform, &summary, &body);
            }
        }
    }

    fn terminal_bell(&mut self) {
        match self.config.terminal.bell.as_str() {
            "audible" => {
                for p in [
                    "/usr/share/sounds/freedesktop/stereo/bell.oga",
                    "/usr/share/sounds/freedesktop/stereo/message.oga",
                ] {
                    if std::path::Path::new(p).exists() {
                        let _ = launcher::runner::spawn_detached(
                            &format!("pw-play {p} || paplay {p}"),
                            false,
                        );
                        break;
                    }
                }
            }
            "none" => {}
            _ => {
                self.state.terminal.frame.bell = true;
            }
        }
        self.mark_canvas_dirty();
    }

    pub fn shutdown(&mut self) {
        self.store.save_history(&self.history_path);
    }
}

pub fn terminal_config(c: &Config) -> TerminalConfig {
    TerminalConfig {
        shell: if c.terminal.shell.is_empty() {
            None
        } else {
            Some(c.terminal.shell.clone())
        },
        shell_args: Vec::new(),
        scrollback: c.terminal.scrollback,
        cursor: match c.terminal.cursor.as_str() {
            "underline" => ui::terminal_model::CursorShape::Underline,
            "beam" => ui::terminal_model::CursorShape::Beam,
            _ => ui::terminal_model::CursorShape::Block,
        },
        cursor_blink: c.terminal.cursor_blink,
        osc52_read: c.terminal.osc52_read,
        working_directory: None,
    }
}

fn apply_notification_config(store: &mut NotificationStore, c: &Config) {
    store.dnd = c.notifications.dnd;
    store.default_timeout = Duration::from_millis(c.notifications.timeout_ms.max(500) as u64);
    store.max_visible = c.notifications.max_visible.clamp(1, 10);
    store.muted_apps = c.notifications.muted_apps.clone();
}

pub fn load_all_themes() -> BTreeMap<String, Theme> {
    let system = settings::system_share_dir().join("themes");
    let user = settings::user_theme_dir();
    let mut themes = load_themes(&[system.as_path(), user.as_path()]);
    themes.entry("tron".into()).or_insert_with(builtin_tron);
    themes
}

type HyprConnection = (
    Option<HyprSocket>,
    Option<EventStream>,
    Option<RegistrationToken>,
    HyprState,
);

fn connect_hypr(platform: &mut Platform<AppEvent>) -> HyprConnection {
    let Some(socket) = HyprSocket::from_env() else {
        info!("HYPRLAND_INSTANCE_SIGNATURE not set; running without Hyprland integration");
        return (None, None, None, HyprState::unavailable());
    };
    let mut state = HyprState::default();
    state.resync(&socket);
    let events = hypr::instance_dir().and_then(|dir| match EventStream::connect(&dir) {
        Ok(s) => Some(s),
        Err(e) => {
            warn!("Hyprland event socket: {e:#}");
            None
        }
    });
    let token = events.as_ref().and_then(|stream| {
        register_readable(platform, stream.stream(), AppEvent::HyprReadable)
            .map_err(|e| warn!("hypr events not registered: {e:#}"))
            .ok()
    });
    info!(version = %state.version, monitors = state.monitors.len(), "connected to Hyprland");
    (Some(socket), events, token, state)
}

/// How long after a terminal's OSC 52 clipboard read the clipboard text is still its reply.
const OSC52_PASTE_WAIT: Duration = Duration::from_secs(2);

/// Whether a clipboard paste arriving `now` answers a terminal's OSC 52 read (requested with
/// deadline `until`) rather than going to the focused panel.
fn osc52_paste_due(until: Option<Instant>, now: Instant, terminal_waiting: bool) -> bool {
    terminal_waiting && until.is_some_and(|t| now <= t)
}

/// The TOML syntax error in the config file, if it has one (a missing or unreadable file is
/// not a syntax error: `settings::load` handles those).
fn config_syntax_error(path: &std::path::Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    Config::from_toml_lenient(&text)
        .err()
        .map(|e| e.to_string())
}

/// The wait before the next Hyprland event socket reconnect: doubles up to 30 seconds.
fn next_hypr_backoff(current: Duration) -> Duration {
    (current * 2).clamp(Duration::from_secs(1), Duration::from_secs(30))
}

/// Wake the loop with `event` whenever `fd` becomes readable (level-triggered on a dup).
fn register_readable<F: AsFd>(
    platform: &mut Platform<AppEvent>,
    fd: &F,
    event: AppEvent,
) -> Result<RegistrationToken>
where
    AppEvent: CloneEvent,
{
    let owned = fd.as_fd().try_clone_to_owned().context("dup fd")?;
    let source = Generic::new(owned, Interest::READ, Mode::Level);
    platform
        .loop_handle
        .insert_source(source, move |_, _, p: &mut Platform<AppEvent>| {
            p.push_app_event(event.clone_event());
            Ok(calloop::PostAction::Continue)
        })
        .map_err(|e| anyhow::anyhow!("insert fd source: {e}"))
}

/// Minimal cloning for the marker events used by fd sources.
pub trait CloneEvent {
    fn clone_event(&self) -> Self;
}

impl CloneEvent for AppEvent {
    fn clone_event(&self) -> Self {
        match self {
            AppEvent::HyprReadable => AppEvent::HyprReadable,
            AppEvent::IpcReadable => AppEvent::IpcReadable,
            AppEvent::Tick(t) => AppEvent::Tick(*t),
            _ => unreachable!("only marker events are cloned"),
        }
    }
}

/// Run the shell until it exits; returns the process exit code.
pub fn run(opts: RunOptions) -> Result<i32> {
    let smoke = opts.smoke;
    let (mut event_loop, mut platform): (Loop, Platform<AppEvent>) = Platform::new()?;
    let mut app = App::new(&mut platform, opts)?;
    crate::desktop::apply_pending_look(&mut app, &mut platform);
    crate::wispr::start(&mut app);
    crate::link::start(&mut app);
    if smoke.is_none() {
        if let Ok(tx) = app.tx.lock() {
            crate::bt_agent::start(tx.clone());
        }
    }
    let mut last_flush = Instant::now();
    let mut result = Ok(());
    while !app.quit && !platform.should_exit() && !crate::term_requested() {
        // The compositor going away (logout) breaks the connection: still save below.
        if let Err(e) = platform.dispatch(&mut event_loop, Some(Duration::from_millis(50))) {
            result = Err(e);
            break;
        }
        let events = platform.drain_events();
        for ev in events {
            app.handle_event(&mut platform, ev);
        }
        app.render_dirty(&mut platform);
        if last_flush.elapsed() > Duration::from_secs(60) {
            app.store.save_history(&app.history_path);
            last_flush = Instant::now();
        }
    }
    crate::notes::autosave(&mut app, true);
    app.shutdown();
    result?;
    if smoke.is_some() {
        let report = crate::ipc_handler::state_json(&app, &platform);
        let ok = app.frames >= 3 && app.outputs.iter().any(|o| platform.is_configured(o.canvas));
        println!(
            "{}",
            serde_json::to_string_pretty(&report).unwrap_or_default()
        );
        debug!(frames = app.frames, ok, "smoke test finished");
        return Ok(if ok { 0 } else { 1 });
    }
    Ok(0)
}

/// Tell the login screen which theme this user uses (`/var/lib/edex-greeter/themes/<user>`,
/// created by tmpfiles; missing outside eDEX-OS, which is fine).
fn publish_greeter_theme(theme: &str) {
    static LAST: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.as_deref() == Some(theme) {
        return;
    }
    *last = Some(theme.to_string());
    let dir = std::path::Path::new("/var/lib/edex-greeter/themes");
    let Some(user) = std::env::var_os("USER").filter(|u| !u.is_empty()) else {
        return;
    };
    if !dir.is_dir() {
        return;
    }
    let path = dir.join(&user);
    let tmp = dir.join(format!(".{}.tmp", user.to_string_lossy()));
    let res = std::fs::write(&tmp, format!("{theme}\n")).and_then(|_| std::fs::rename(&tmp, &path));
    if let Err(e) = res {
        let _ = std::fs::remove_file(&tmp);
        tracing::debug!("publishing the login theme: {e}");
    }
}

/// Toast text for an app that failed right after launch: what failed, how, its last output
/// and where the full log is.
fn launch_failure_text(f: &launcher::runner::LaunchFailure) -> (String, String) {
    let tag = launcher::runner::log_tag(&f.command);
    let prog = tag.trim_start_matches("edex-app-").to_string();
    let how = match f.code {
        Some(127) => "command not found".to_string(),
        Some(c) => format!("exited with status {c}"),
        None => "was killed".to_string(),
    };
    let tail: Vec<&str> = f
        .output
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let last = tail[tail.len().saturating_sub(3)..].join("\n");
    let mut body = if last.is_empty() {
        format!("{how}, without printing anything.")
    } else {
        format!("{how}:\n{last}")
    };
    let out = f.output.to_ascii_lowercase();
    if out.contains("32-bit") || out.contains("lib32") || out.contains("i386") {
        body.push_str("\nSteam and many games need the 32-bit graphics drivers: enable [multilib] and install lib32-mesa plus lib32-vulkan-radeon or lib32-nvidia-utils.");
    }
    body.push_str(&format!("\nFull output: journalctl --user -t {tag}"));
    (format!("{prog} failed to start"), body)
}

/// Create, move or destroy one Top-layer chrome surface to match `want`.
fn sync_one(
    platform: &mut Platform<AppEvent>,
    dirty: &mut std::collections::HashSet<SurfaceId>,
    output: platform::OutputId,
    slot: &mut Option<(SurfaceId, ui::geometry::Rect)>,
    want: Option<ui::geometry::Rect>,
) {
    match (slot.as_ref().copied(), want) {
        (Some((id, old)), Some(r)) if old == r => {
            dirty.insert(id);
        }
        (Some((id, _)), Some(r)) => {
            platform.set_layer_margin(id, (r.y.round() as i32, 0, 0, r.x.round() as i32));
            platform.set_layer_size(id, r.w.round().max(1.0) as u32, r.h.round().max(1.0) as u32);
            *slot = Some((id, r));
            dirty.insert(id);
        }
        (Some((id, _)), None) => {
            platform.destroy_surface(id);
            dirty.remove(&id);
            *slot = None;
        }
        (None, Some(r)) => {
            match platform.create_layer_surface(LayerSpec::strip(
                output,
                r.x.round() as i32,
                r.y.round() as i32,
                r.w.round().max(1.0) as u32,
                r.h.round().max(1.0) as u32,
            )) {
                Ok(id) => {
                    *slot = Some((id, r));
                    dirty.insert(id);
                }
                Err(e) => warn!("cannot create a chrome surface: {e:#}"),
            }
        }
        (None, None) => {}
    }
}

/// Windows that start in exclusive fullscreen: Steam/Proton games and gamescope.
fn exclusive_by_default(class: &str) -> bool {
    let c = class.to_ascii_lowercase();
    c.starts_with("steam_app_") || c == "gamescope" || c.starts_with("steam_proton")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_syntax_error_only_for_unparsable_files() {
        let dir = std::env::temp_dir().join(format!("edex-app-cfg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        assert!(
            config_syntax_error(&path).is_none(),
            "a missing file is not a syntax error"
        );
        std::fs::write(&path, "[appearance\ntheme = \"tron\"\n").unwrap();
        assert!(config_syntax_error(&path).is_some());
        // A wrong type is dropped by the lenient loader, not a reason to keep the old config.
        std::fs::write(&path, "[appearance]\nfont_size = \"big\"\n").unwrap();
        assert!(config_syntax_error(&path).is_none());
        std::fs::write(&path, "").unwrap();
        assert!(config_syntax_error(&path).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hypr_reconnect_backoff_doubles_and_caps() {
        let mut d = next_hypr_backoff(Duration::ZERO);
        assert_eq!(d, Duration::from_secs(1));
        d = next_hypr_backoff(d);
        assert_eq!(d, Duration::from_secs(2));
        for _ in 0..10 {
            d = next_hypr_backoff(d);
        }
        assert_eq!(d, Duration::from_secs(30));
    }

    #[test]
    fn osc52_reply_goes_to_terminal_only_while_expected() {
        let now = Instant::now();
        let until = Some(now + OSC52_PASTE_WAIT);
        assert!(osc52_paste_due(until, now, true));
        // No pending terminal read, no request, or a stale request: the focused panel gets it.
        assert!(!osc52_paste_due(until, now, false));
        assert!(!osc52_paste_due(None, now, true));
        assert!(!osc52_paste_due(until, now + OSC52_PASTE_WAIT * 2, true));
    }
}
