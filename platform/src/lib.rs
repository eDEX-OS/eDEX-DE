//! Wayland client platform layer for eDEX-DE.
//!
//! `Platform` owns the Wayland connection, the calloop event loop registration, all
//! sctk protocol states and every surface the shell creates. Handlers translate Wayland
//! events into [`PlatformEvent`]s which the application drains after each dispatch.

pub mod events;
pub mod surface;

use std::{
    collections::{HashMap, VecDeque},
    io::{Read, Write},
    ptr::NonNull,
    time::Duration,
};

use anyhow::{anyhow, Context, Result};
use calloop::{channel, EventLoop, LoopHandle};
use calloop_wayland_source::WaylandSource;
use raw_window_handle::{
    RawDisplayHandle, RawWindowHandle, WaylandDisplayHandle, WaylandWindowHandle,
};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, FrameCallbackData, Region},
    data_device_manager::{
        data_device::{DataDevice, DataDeviceHandler},
        data_offer::{DataOfferHandler, DragOffer},
        data_source::{CopyPasteSource, DataSourceHandler},
        DataDeviceManagerState, WritePipe,
    },
    delegate_registry,
    dispatch2::Dispatch2,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers as SctkModifiers, RawModifiers},
        pointer::{
            AxisScroll, CursorIcon, PointerEvent, PointerEventKind, PointerHandler, ThemeSpec,
            ThemedPointer,
        },
        Capability, SeatHandler, SeatState,
    },
    shell::{
        wlr_layer::{
            Anchor, Layer, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure,
        },
        xdg::{
            window::{Window, WindowConfigure, WindowDecorations, WindowHandler},
            XdgShell,
        },
        WaylandSurface,
    },
    shm::{slot::SlotPool, Shm, ShmHandler},
};
use tracing::{debug, info, warn};
use wayland_client::{
    globals::{registry_queue_init, GlobalList},
    protocol::{
        wl_data_device::WlDataDevice, wl_data_device_manager::DndAction,
        wl_data_source::WlDataSource, wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm,
        wl_surface,
    },
    Connection, Proxy, QueueHandle,
};
use wayland_protocols::wp::{
    fractional_scale::v1::client::{
        wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        wp_fractional_scale_v1::{self, WpFractionalScaleV1},
    },
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};

pub use events::{button, KeyInput, Modifiers, OutputInfo, PlatformEvent};
pub use smithay_client_toolkit::seat::pointer::CursorIcon as Cursor;
pub use smithay_client_toolkit::shell::wlr_layer::KeyboardInteractivity;
pub use surface::{Edge, SurfaceRole};
use surface::{SurfaceEntry, SurfaceKind};

/// Identifier of a surface created through the platform.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SurfaceId(pub u64);

/// Identifier of an output (the `wl_output` global name).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct OutputId(pub u32);

const TEXT_MIME: &str = "text/plain;charset=utf-8";
const TEXT_MIME_PLAIN: &str = "text/plain";

/// Description of a layer surface to create.
#[derive(Clone, Debug)]
pub struct LayerSpec {
    pub role: SurfaceRole,
    pub output: Option<OutputId>,
    pub layer: Layer,
    pub anchor: Anchor,
    /// Requested size in logical pixels; 0 means "fill the anchored axis".
    pub size: (u32, u32),
    pub exclusive_zone: i32,
    pub keyboard: KeyboardInteractivity,
    pub namespace: String,
    /// When false the surface has an empty input region and pointer events pass through.
    pub accepts_input: bool,
    pub margin: (i32, i32, i32, i32),
}

impl LayerSpec {
    pub fn canvas(output: OutputId) -> Self {
        Self {
            role: SurfaceRole::Canvas,
            output: Some(output),
            layer: Layer::Background,
            anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
            size: (0, 0),
            exclusive_zone: -1,
            keyboard: KeyboardInteractivity::OnDemand,
            namespace: "edex-de:canvas".into(),
            accepts_input: true,
            margin: (0, 0, 0, 0),
        }
    }

    pub fn overlay(output: OutputId) -> Self {
        Self {
            role: SurfaceRole::Overlay,
            output: Some(output),
            layer: Layer::Overlay,
            anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
            size: (0, 0),
            exclusive_zone: -1,
            keyboard: KeyboardInteractivity::Exclusive,
            namespace: "edex-de:overlay".into(),
            accepts_input: true,
            margin: (0, 0, 0, 0),
        }
    }

    pub fn toast(output: OutputId, width: u32, height: u32, top_margin: i32) -> Self {
        Self {
            role: SurfaceRole::Toast,
            output: Some(output),
            layer: Layer::Overlay,
            anchor: Anchor::TOP | Anchor::RIGHT,
            size: (width, height),
            exclusive_zone: -1,
            keyboard: KeyboardInteractivity::None,
            namespace: "edex-de:toast".into(),
            accepts_input: true,
            margin: (top_margin, 0, 0, 0),
        }
    }

    /// Bar at logical position (x, y) with the given size, above windows.
    pub fn strip(output: OutputId, x: i32, y: i32, width: u32, height: u32) -> Self {
        Self {
            role: SurfaceRole::Strip,
            output: Some(output),
            layer: Layer::Top,
            anchor: Anchor::TOP | Anchor::LEFT,
            size: (width.max(1), height.max(1)),
            exclusive_zone: -1,
            keyboard: KeyboardInteractivity::None,
            namespace: "edex-de:strip".into(),
            accepts_input: true,
            margin: (y, 0, 0, x),
        }
    }

    /// A transparent 2 px strip at the top edge over fullscreen windows: touching it reveals
    /// the bars (edge reveal, like an auto-hiding panel).
    pub fn reveal_zone(output: OutputId, width: u32) -> Self {
        Self {
            role: SurfaceRole::Strip,
            output: Some(output),
            layer: Layer::Overlay,
            anchor: Anchor::TOP | Anchor::LEFT | Anchor::RIGHT,
            size: (width.max(1), 2),
            exclusive_zone: -1,
            keyboard: KeyboardInteractivity::None,
            namespace: "edex-de:reveal".into(),
            accepts_input: true,
            margin: (0, 0, 0, 0),
        }
    }

    /// Dock centred on the bottom edge; `exclusive` > 0 reserves its height.
    pub fn dock(output: OutputId, width: u32, height: u32, exclusive: i32) -> Self {
        Self {
            role: SurfaceRole::Dock,
            output: Some(output),
            layer: Layer::Top,
            anchor: Anchor::BOTTOM,
            size: (width.max(1), height.max(1)),
            exclusive_zone: exclusive,
            keyboard: KeyboardInteractivity::None,
            namespace: "edex-de:dock".into(),
            accepts_input: true,
            margin: (0, 0, 0, 0),
        }
    }

    pub fn reserver(output: OutputId, edge: Edge, size: u32) -> Self {
        let (anchor, dims, ns) = match edge {
            Edge::Top => (
                Anchor::TOP | Anchor::LEFT | Anchor::RIGHT,
                (0, size),
                "edex-de:reserve-top",
            ),
            Edge::Bottom => (
                Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
                (0, size),
                "edex-de:reserve-bottom",
            ),
            Edge::Left => (
                Anchor::LEFT | Anchor::TOP | Anchor::BOTTOM,
                (size, 0),
                "edex-de:reserve-left",
            ),
            Edge::Right => (
                Anchor::RIGHT | Anchor::TOP | Anchor::BOTTOM,
                (size, 0),
                "edex-de:reserve-right",
            ),
        };
        Self {
            role: SurfaceRole::Reserver(edge),
            output: Some(output),
            layer: Layer::Top,
            anchor,
            size: dims,
            exclusive_zone: size as i32,
            keyboard: KeyboardInteractivity::None,
            namespace: ns.into(),
            accepts_input: false,
            margin: (0, 0, 0, 0),
        }
    }
}

struct SeatEntry {
    seat: wl_seat::WlSeat,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<ThemedPointer>,
    data_device: Option<DataDevice>,
    last_serial: u32,
}

enum Internal {
    Paste {
        text: String,
        primary: bool,
    },
    /// The `text/uri-list` of a drop on one of our surfaces arrived.
    Drop {
        /// Which [`IncomingDrop`] the text belongs to (see [`PendingDrops`]).
        id: u64,
        text: String,
    },
}

/// MIME type of file drags (RFC 2483 URI list, `file://` URIs, CRLF separated).
pub const URI_LIST_MIME: &str = "text/uri-list";

/// What a drag carries and how it looks.
pub struct DragRequest {
    /// Local paths to offer (as `file://` URIs and as plain text).
    pub paths: Vec<std::path::PathBuf>,
    /// Drag icon: straight RGBA8, `w`×`h` pixels, drawn at buffer `scale`.
    pub icon: Option<(Vec<u8>, u32, u32, i32)>,
}

/// A drag we started.
struct OutgoingDrag {
    source: smithay_client_toolkit::data_device_manager::data_source::DragSource,
    uri_list: String,
    plain: String,
    icon: Option<(
        wl_surface::WlSurface,
        smithay_client_toolkit::shm::slot::Buffer,
    )>,
    action: DndAction,
}

/// Drops whose data is still being read, keyed by an id that travels with the reader thread's
/// result. A second drop can land before the first one's URI list arrives; each keeps its own
/// offer (finished and destroyed once its own data arrives) instead of replacing the first.
struct PendingDrops<T> {
    next_id: u64,
    pending: Vec<(u64, T)>,
}

impl<T> PendingDrops<T> {
    fn new() -> Self {
        Self {
            next_id: 0,
            pending: Vec::new(),
        }
    }

    fn insert(&mut self, item: T) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        self.pending.push((id, item));
        id
    }

    fn take(&mut self, id: u64) -> Option<T> {
        let i = self.pending.iter().position(|(k, _)| *k == id)?;
        Some(self.pending.remove(i).1)
    }
}

/// A drop on our surface whose data is still being read.
struct IncomingDrop {
    offer: DragOffer,
    surface: SurfaceId,
    x: f64,
    y: f64,
}

/// The Wayland platform state. `E` is the application's own event type, delivered through
/// [`PlatformEvent::App`] when application-registered calloop sources fire.
pub struct Platform<E: 'static> {
    pub conn: Connection,
    qh: QueueHandle<Self>,
    pub loop_handle: LoopHandle<'static, Self>,
    registry_state: RegistryState,
    output_state: OutputState,
    seat_state: SeatState,
    compositor: CompositorState,
    shm: Shm,
    pool: SlotPool,
    layer_shell: Option<LayerShell>,
    xdg_shell: Option<XdgShell>,
    viewporter: Option<WpViewporter>,
    fractional_manager: Option<WpFractionalScaleManagerV1>,
    idle_notifier: Option<
        wayland_protocols::ext::idle_notify::v1::client::ext_idle_notifier_v1::ExtIdleNotifierV1,
    >,
    idle_watch: Option<
        wayland_protocols::ext::idle_notify::v1::client::ext_idle_notification_v1::ExtIdleNotificationV1,
    >,
    data_device_manager: Option<DataDeviceManagerState>,
    surfaces: HashMap<SurfaceId, SurfaceEntry>,
    by_wl: HashMap<wayland_client::backend::ObjectId, SurfaceId>,
    next_surface: u64,
    outputs: HashMap<OutputId, wl_output::WlOutput>,
    seats: Vec<SeatEntry>,
    keyboard_focus: Option<SurfaceId>,
    pointer_focus: Option<SurfaceId>,
    pointer_position: (f64, f64),
    modifiers: Modifiers,
    copy_source: Option<CopyPasteSource>,
    copy_text: String,
    drag_out: Option<OutgoingDrag>,
    drops_in: PendingDrops<IncomingDrop>,
    /// Surface and position of a drag currently over one of our surfaces.
    drag_over: Option<(SurfaceId, f64, f64)>,
    internal_tx: channel::Sender<Internal>,
    events: VecDeque<PlatformEvent<E>>,
    exit: bool,
}

impl<E: 'static> Platform<E> {
    /// Connect to the Wayland display named by the environment and build the event loop.
    pub fn new() -> Result<(EventLoop<'static, Self>, Self)> {
        let conn =
            Connection::connect_to_env().context("failed to connect to the Wayland display")?;
        let (globals, event_queue) =
            registry_queue_init::<Self>(&conn).context("failed to initialise the registry")?;
        let qh = event_queue.handle();
        let event_loop: EventLoop<'static, Self> =
            EventLoop::try_new().context("failed to create calloop event loop")?;
        let loop_handle = event_loop.handle();
        WaylandSource::new(conn.clone(), event_queue)
            .insert(loop_handle.clone())
            .map_err(|e| anyhow!("failed to insert Wayland source: {e}"))?;

        let compositor = CompositorState::bind(&globals, &qh).context("wl_compositor missing")?;
        let shm = Shm::bind(&globals, &qh).context("wl_shm missing")?;
        let pool = SlotPool::new(64, &shm).context("failed to create shm pool")?;
        let layer_shell = LayerShell::bind(&globals, &qh).ok();
        let xdg_shell = XdgShell::bind(&globals, &qh).ok();
        let viewporter = bind_optional::<WpViewporter, Self>(&globals, &qh, 1..=1);
        let fractional_manager =
            bind_optional::<WpFractionalScaleManagerV1, Self>(&globals, &qh, 1..=1);
        let idle_notifier = bind_optional(&globals, &qh, 1..=1);
        let data_device_manager = DataDeviceManagerState::bind(&globals, &qh).ok();

        let (internal_tx, internal_rx) = channel::channel::<Internal>();
        loop_handle
            .insert_source(internal_rx, |event, _, state: &mut Self| match event {
                channel::Event::Msg(Internal::Paste { text, primary }) => state
                    .events
                    .push_back(PlatformEvent::Paste { text, primary }),
                channel::Event::Msg(Internal::Drop { id, text }) => state.finish_drop(id, text),
                _ => {}
            })
            .map_err(|e| anyhow!("failed to insert internal channel: {e}"))?;

        info!(
            layer_shell = layer_shell.is_some(),
            xdg_shell = xdg_shell.is_some(),
            viewporter = viewporter.is_some(),
            fractional_scale = fractional_manager.is_some(),
            data_device = data_device_manager.is_some(),
            "wayland globals bound"
        );

        let platform = Self {
            conn,
            qh: qh.clone(),
            loop_handle,
            registry_state: RegistryState::new(&globals),
            output_state: OutputState::new(&globals, &qh),
            seat_state: SeatState::new(&globals, &qh),
            compositor,
            shm,
            pool,
            layer_shell,
            xdg_shell,
            viewporter,
            fractional_manager,
            idle_notifier,
            idle_watch: None,
            data_device_manager,
            surfaces: HashMap::new(),
            by_wl: HashMap::new(),
            next_surface: 1,
            outputs: HashMap::new(),
            seats: Vec::new(),
            keyboard_focus: None,
            pointer_focus: None,
            pointer_position: (0.0, 0.0),
            modifiers: Modifiers::default(),
            copy_source: None,
            copy_text: String::new(),
            drag_out: None,
            drops_in: PendingDrops::new(),
            drag_over: None,
            internal_tx,
            events: VecDeque::new(),
            exit: false,
        };
        Ok((event_loop, platform))
    }
}

fn bind_optional<I, D>(
    globals: &GlobalList,
    qh: &QueueHandle<D>,
    versions: std::ops::RangeInclusive<u32>,
) -> Option<I>
where
    I: Proxy + 'static,
    D: wayland_client::Dispatch<I, NoEvents> + 'static,
{
    globals.bind::<I, D, NoEvents>(qh, versions, NoEvents).ok()
}

/// User data for protocol objects that never emit events.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoEvents;

impl<I: Proxy, D> Dispatch2<I, D> for NoEvents {
    fn event(&self, _: &mut D, _: &I, _: <I as Proxy>::Event, _: &Connection, _: &QueueHandle<D>) {}
}

/// User data of the session idle watch (ext-idle-notify): no input anywhere for its timeout.
#[derive(Debug, Clone, Copy)]
pub struct IdleWatch;

impl<E: 'static>
    Dispatch2<
        wayland_protocols::ext::idle_notify::v1::client::ext_idle_notification_v1::ExtIdleNotificationV1,
        Platform<E>,
    > for IdleWatch
{
    fn event(
        &self,
        state: &mut Platform<E>,
        _: &wayland_protocols::ext::idle_notify::v1::client::ext_idle_notification_v1::ExtIdleNotificationV1,
        event: wayland_protocols::ext::idle_notify::v1::client::ext_idle_notification_v1::Event,
        _: &Connection,
        _: &QueueHandle<Platform<E>>,
    ) {
        use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notification_v1::Event;
        match event {
            Event::Idled => state.events.push_back(PlatformEvent::UserIdle(true)),
            Event::Resumed => state.events.push_back(PlatformEvent::UserIdle(false)),
            _ => {}
        }
    }
}

/// User data of a `wp_fractional_scale_v1` object: the surface it belongs to.
#[derive(Debug, Clone, Copy)]
pub struct FractionalScaleData(SurfaceId);

impl<E: 'static> Dispatch2<WpFractionalScaleV1, Platform<E>> for FractionalScaleData {
    fn event(
        &self,
        state: &mut Platform<E>,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        _: &Connection,
        _: &QueueHandle<Platform<E>>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            let id = self.0;
            let changed = match state.surfaces.get_mut(&id) {
                Some(entry) if entry.scale120 != Some(scale) => {
                    entry.scale120 = Some(scale);
                    entry.configured
                }
                _ => false,
            };
            if changed {
                state.events.push_back(PlatformEvent::ScaleChanged {
                    surface: id,
                    scale: scale as f64 / 120.0,
                });
            }
        }
    }
}

impl<E: 'static> Platform<E> {
    /// Handle to push application events from calloop sources.
    pub fn push_app_event(&mut self, event: E) {
        self.events.push_back(PlatformEvent::App(event));
    }

    /// Drain the events produced by the last dispatch.
    pub fn drain_events(&mut self) -> VecDeque<PlatformEvent<E>> {
        std::mem::take(&mut self.events)
    }

    /// Whether the compositor asked us to exit (all surfaces closed / display gone).
    pub fn should_exit(&self) -> bool {
        self.exit
    }

    pub fn request_exit(&mut self) {
        self.exit = true;
    }

    /// Dispatch pending Wayland events and calloop sources, waiting up to `timeout`.
    pub fn dispatch(
        &mut self,
        event_loop: &mut EventLoop<'static, Self>,
        timeout: Option<Duration>,
    ) -> Result<()> {
        self.conn.flush().context("wayland flush failed")?;
        event_loop
            .dispatch(timeout, self)
            .map_err(|e| anyhow!("event loop dispatch failed: {e}"))?;
        Ok(())
    }

    pub fn has_layer_shell(&self) -> bool {
        self.layer_shell.is_some()
    }

    pub fn has_xdg_shell(&self) -> bool {
        self.xdg_shell.is_some()
    }

    pub fn outputs(&self) -> Vec<OutputInfo> {
        self.outputs
            .keys()
            .filter_map(|id| self.output_info(*id))
            .collect()
    }

    pub fn output_info(&self, id: OutputId) -> Option<OutputInfo> {
        let output = self.outputs.get(&id)?;
        let info = self.output_state.info(output)?;
        Some(convert_output_info(id, &info))
    }

    fn wl_output(&self, id: OutputId) -> Option<&wl_output::WlOutput> {
        self.outputs.get(&id)
    }

    fn alloc_id(&mut self) -> SurfaceId {
        let id = SurfaceId(self.next_surface);
        self.next_surface += 1;
        id
    }

    fn attach_scale_helpers(
        &mut self,
        id: SurfaceId,
        wl_surface: &wl_surface::WlSurface,
    ) -> (Option<WpViewport>, Option<WpFractionalScaleV1>) {
        let viewport = self
            .viewporter
            .as_ref()
            .map(|v| v.get_viewport(wl_surface, &self.qh, NoEvents));
        let fractional = self
            .fractional_manager
            .as_ref()
            .map(|f| f.get_fractional_scale(wl_surface, &self.qh, FractionalScaleData(id)));
        (viewport, fractional)
    }

    /// Create a layer-shell surface. The compositor answers with a `Configure` event; until
    /// then the surface must not be rendered.
    pub fn create_layer_surface(&mut self, spec: LayerSpec) -> Result<SurfaceId> {
        let id = self.alloc_id();
        let layer_shell = self
            .layer_shell
            .as_ref()
            .ok_or_else(|| anyhow!("compositor does not support zwlr_layer_shell_v1"))?;
        // An output that is gone (unplugged between the event and this call) must not fall back
        // to "no output": the compositor would put the surface on whichever monitor has focus,
        // a second shell canvas or overlay covering that monitor.
        let output = match spec.output {
            Some(o) => Some(
                self.wl_output(o)
                    .cloned()
                    .ok_or_else(|| anyhow!("output {o:?} is gone"))?,
            ),
            None => None,
        };
        let wl_surface = self.compositor.create_surface(&self.qh);
        let layer = layer_shell.create_layer_surface(
            &self.qh,
            wl_surface.clone(),
            spec.layer,
            Some(spec.namespace.clone()),
            output.as_ref(),
        );
        layer.set_anchor(spec.anchor);
        layer.set_size(spec.size.0, spec.size.1);
        layer.set_exclusive_zone(spec.exclusive_zone);
        layer.set_keyboard_interactivity(spec.keyboard);
        layer.set_margin(spec.margin.0, spec.margin.1, spec.margin.2, spec.margin.3);
        if !spec.accepts_input {
            if let Ok(region) = Region::new(&self.compositor) {
                wl_surface.set_input_region(Some(region.wl_region()));
            }
        }
        let (viewport, fractional) = self.attach_scale_helpers(id, &wl_surface);
        layer.commit();
        self.by_wl.insert(wl_surface.id(), id);
        self.surfaces.insert(
            id,
            SurfaceEntry {
                wl_surface,
                kind: SurfaceKind::Layer(layer),
                role: spec.role,
                output: spec.output,
                viewport,
                fractional,
                scale120: None,
                int_scale: 1,
                logical_size: spec.size,
                configured: false,
                frame_pending: false,
                reserver_buffer: None,
            },
        );
        debug!(?id, role = ?spec.role, "layer surface created");
        Ok(id)
    }

    /// Create an xdg-toplevel window (fullscreen by default; used by the greeter).
    pub fn create_window(
        &mut self,
        title: &str,
        app_id: &str,
        fullscreen: bool,
    ) -> Result<SurfaceId> {
        let id = self.alloc_id();
        let xdg = self
            .xdg_shell
            .as_ref()
            .ok_or_else(|| anyhow!("compositor does not support xdg_wm_base"))?;
        let wl_surface = self.compositor.create_surface(&self.qh);
        let window = xdg.create_window(
            wl_surface.clone(),
            WindowDecorations::RequestServer,
            &self.qh,
        );
        window.set_title(title);
        window.set_app_id(app_id);
        window.set_min_size(Some((640, 480)));
        if fullscreen {
            window.set_fullscreen(None);
        }
        let (viewport, fractional) = self.attach_scale_helpers(id, &wl_surface);
        window.commit();
        self.by_wl.insert(wl_surface.id(), id);
        self.surfaces.insert(
            id,
            SurfaceEntry {
                wl_surface,
                kind: SurfaceKind::Window(window),
                role: SurfaceRole::Window,
                output: None,
                viewport,
                fractional,
                scale120: None,
                int_scale: 1,
                logical_size: (1280, 720),
                configured: false,
                frame_pending: false,
                reserver_buffer: None,
            },
        );
        Ok(id)
    }

    pub fn destroy_surface(&mut self, id: SurfaceId) {
        if let Some(entry) = self.surfaces.remove(&id) {
            self.by_wl.remove(&entry.wl_surface.id());
            if let Some(f) = entry.fractional {
                f.destroy();
            }
            if let Some(v) = entry.viewport {
                v.destroy();
            }
            if self.keyboard_focus == Some(id) {
                self.keyboard_focus = None;
            }
            if self.pointer_focus == Some(id) {
                self.pointer_focus = None;
            }
            // Dropping `entry.kind` destroys the layer surface / window and the wl_surface.
        }
    }

    pub fn surface_role(&self, id: SurfaceId) -> Option<SurfaceRole> {
        self.surfaces.get(&id).map(|e| e.role)
    }

    pub fn surface_output(&self, id: SurfaceId) -> Option<OutputId> {
        self.surfaces.get(&id).and_then(|e| e.output)
    }

    pub fn surfaces_for_output(&self, output: OutputId) -> Vec<SurfaceId> {
        let mut ids: Vec<_> = self
            .surfaces
            .iter()
            .filter(|(_, e)| e.output == Some(output))
            .map(|(id, _)| *id)
            .collect();
        ids.sort();
        ids
    }

    pub fn is_configured(&self, id: SurfaceId) -> bool {
        self.surfaces
            .get(&id)
            .map(|e| e.configured)
            .unwrap_or(false)
    }

    /// Logical size of a configured surface.
    pub fn logical_size(&self, id: SurfaceId) -> Option<(u32, u32)> {
        self.surfaces
            .get(&id)
            .filter(|e| e.configured)
            .map(|e| e.logical_size)
    }

    pub fn scale(&self, id: SurfaceId) -> f64 {
        self.surfaces.get(&id).map(|e| e.scale()).unwrap_or(1.0)
    }

    /// Pixel size the swapchain should have for this surface.
    pub fn buffer_size(&self, id: SurfaceId) -> Option<(u32, u32)> {
        self.surfaces
            .get(&id)
            .filter(|e| e.configured)
            .map(|e| e.buffer_size())
    }

    /// Update the requested size of a layer surface (reservers use this when panels resize).
    pub fn set_layer_size(&mut self, id: SurfaceId, width: u32, height: u32) {
        if let Some(entry) = self.surfaces.get_mut(&id) {
            if let SurfaceKind::Layer(layer) = &entry.kind {
                layer.set_size(width, height);
                layer.commit();
            }
        }
    }

    /// Move a layer surface: margins (top, right, bottom, left) from its anchored edges.
    pub fn set_layer_margin(&mut self, id: SurfaceId, margin: (i32, i32, i32, i32)) {
        if let Some(entry) = self.surfaces.get_mut(&id) {
            if let SurfaceKind::Layer(layer) = &entry.kind {
                layer.set_margin(margin.0, margin.1, margin.2, margin.3);
                layer.commit();
            }
        }
    }

    pub fn set_exclusive_zone(&mut self, id: SurfaceId, zone: i32) {
        if let Some(entry) = self.surfaces.get_mut(&id) {
            if let SurfaceKind::Layer(layer) = &entry.kind {
                layer.set_exclusive_zone(zone);
                layer.commit();
            }
        }
    }

    /// Resize a reserver: both the requested size on its axis and its exclusive zone.
    pub fn set_reserver_size(&mut self, id: SurfaceId, size: u32) {
        let Some(entry) = self.surfaces.get_mut(&id) else {
            return;
        };
        let SurfaceRole::Reserver(edge) = entry.role else {
            return;
        };
        if let SurfaceKind::Layer(layer) = &entry.kind {
            match edge {
                Edge::Top | Edge::Bottom => layer.set_size(0, size),
                Edge::Left | Edge::Right => layer.set_size(size, 0),
            }
            layer.set_exclusive_zone(size as i32);
            layer.commit();
        }
    }

    pub fn set_keyboard_interactivity(&mut self, id: SurfaceId, mode: KeyboardInteractivity) {
        if let Some(entry) = self.surfaces.get_mut(&id) {
            if let SurfaceKind::Layer(layer) = &entry.kind {
                layer.set_keyboard_interactivity(mode);
                layer.commit();
            }
        }
    }

    /// Whether any seat currently gives us a keyboard / pointer object.
    pub fn input_devices(&self) -> (bool, bool) {
        (
            self.seats.iter().any(|s| s.keyboard.is_some()),
            self.seats.iter().any(|s| s.pointer.is_some()),
        )
    }

    /// Ask for keyboard focus now (exclusive), e.g. for the canvas at login; undo with
    /// [`Platform::release_keyboard_grab`] once focus has arrived.
    pub fn grab_keyboard(&mut self, id: SurfaceId) {
        self.set_keyboard_interactivity(id, KeyboardInteractivity::Exclusive);
    }

    /// Never take keyboard focus again (a surface that is fading out).
    pub fn drop_keyboard(&mut self, id: SurfaceId) {
        self.set_keyboard_interactivity(id, KeyboardInteractivity::None);
    }

    /// Back to on-demand focus: the surface keeps focus until the user clicks elsewhere.
    pub fn release_keyboard_grab(&mut self, id: SurfaceId) {
        self.set_keyboard_interactivity(id, KeyboardInteractivity::OnDemand);
    }

    /// Raise a surface above fullscreen windows (`true`, Overlay layer) or back to Top.
    pub fn set_above_fullscreen(&mut self, id: SurfaceId, above: bool) {
        self.set_layer(id, if above { Layer::Overlay } else { Layer::Top });
    }

    pub fn set_layer(&mut self, id: SurfaceId, layer_kind: Layer) {
        if let Some(entry) = self.surfaces.get_mut(&id) {
            if let SurfaceKind::Layer(layer) = &entry.kind {
                layer.set_layer(layer_kind);
                layer.commit();
            }
        }
    }

    /// Request a frame callback for the surface. Must be called before the commit that
    /// presents the next frame (wgpu's present performs that commit).
    pub fn request_frame(&mut self, id: SurfaceId) -> bool {
        let Some(entry) = self.surfaces.get_mut(&id) else {
            return false;
        };
        if entry.frame_pending || !entry.configured {
            return false;
        }
        entry
            .wl_surface
            .frame(&self.qh, FrameCallbackData(entry.wl_surface.clone()));
        entry.frame_pending = true;
        true
    }

    /// Whether a frame callback is outstanding for the surface.
    pub fn frame_pending(&self, id: SurfaceId) -> bool {
        self.surfaces
            .get(&id)
            .map(|e| e.frame_pending)
            .unwrap_or(false)
    }

    /// Commit the surface without a new buffer (used after `request_frame` when nothing
    /// else commits, e.g. to keep a surface mapped).
    pub fn commit(&self, id: SurfaceId) {
        if let Some(entry) = self.surfaces.get(&id) {
            entry.wl_surface.commit();
        }
    }

    /// Raw handles for creating a GPU surface.
    pub fn raw_handles(&self, id: SurfaceId) -> Result<(RawDisplayHandle, RawWindowHandle)> {
        let entry = self
            .surfaces
            .get(&id)
            .ok_or_else(|| anyhow!("unknown surface {id:?}"))?;
        let display = RawDisplayHandle::Wayland(WaylandDisplayHandle::new(
            NonNull::new(self.conn.backend().display_ptr().cast())
                .ok_or_else(|| anyhow!("null wayland display pointer"))?,
        ));
        let window = RawWindowHandle::Wayland(WaylandWindowHandle::new(
            NonNull::new(entry.wl_surface.id().as_ptr().cast())
                .ok_or_else(|| anyhow!("null wl_surface pointer"))?,
        ));
        Ok((display, window))
    }

    /// Present a reserver: attach its 1x1 buffer scaled to the configured size.
    fn present_reserver(&mut self, id: SurfaceId) {
        let Some(entry) = self.surfaces.get_mut(&id) else {
            return;
        };
        let (w, h) = entry.logical_size;
        if w == 0 || h == 0 {
            return;
        }
        if entry.reserver_buffer.is_none() {
            match self.pool.create_buffer(1, 1, 4, wl_shm::Format::Argb8888) {
                Ok((buffer, canvas)) => {
                    canvas[..4].copy_from_slice(&[0, 0, 0, 0]);
                    entry.reserver_buffer = Some(buffer);
                }
                Err(e) => {
                    warn!("failed to create reserver buffer: {e}");
                    return;
                }
            }
        }
        let buffer = entry.reserver_buffer.as_ref().expect("buffer just created");
        if let Some(viewport) = &entry.viewport {
            viewport.set_destination(w as i32, h as i32);
        }
        // The buffer stays attached while the compositor holds it; a failed re-activation
        // just means the previous attach is still in effect, so only the viewport changes.
        let _ = buffer.attach_to(&entry.wl_surface);
        entry.wl_surface.damage_buffer(0, 0, 1, 1);
        entry.wl_surface.commit();
    }

    pub fn set_cursor(&mut self, icon: CursorIcon) {
        let conn = self.conn.clone();
        for seat in &self.seats {
            if let Some(pointer) = &seat.pointer {
                let _ = pointer.set_cursor(&conn, icon);
            }
        }
    }

    pub fn modifiers(&self) -> Modifiers {
        self.modifiers
    }

    pub fn keyboard_focus(&self) -> Option<SurfaceId> {
        self.keyboard_focus
    }

    /// Start dragging files out of `origin` (call while the pointer button is held; uses the
    /// press serial). Offers `text/uri-list` (`file://` URIs) and plain text paths, with copy and
    /// move actions; the compositor picks one from the modifier keys. True when started.
    pub fn start_drag(&mut self, origin: SurfaceId, req: DragRequest) -> bool {
        let Some(manager) = &self.data_device_manager else {
            return false;
        };
        let Some(origin) = self.surfaces.get(&origin).map(|e| e.wl_surface.clone()) else {
            return false;
        };
        if req.paths.is_empty() {
            return false;
        }
        let uri_list: String = req
            .paths
            .iter()
            .map(|p| format!("{}\r\n", file_uri(p)))
            .collect();
        let plain = req
            .paths
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join("\n");
        let source = manager.create_drag_and_drop_source(
            &self.qh,
            [URI_LIST_MIME, TEXT_MIME, TEXT_MIME_PLAIN],
            DndAction::Copy | DndAction::Move,
        );
        let icon = req.icon.and_then(|(rgba, w, h, scale)| {
            let scale = scale.max(1);
            let (bgra, w, h) = drag_icon_buffer(&rgba, w, h, scale)?;
            let (buffer, canvas) = self
                .pool
                .create_buffer(w as i32, h as i32, (w * 4) as i32, wl_shm::Format::Argb8888)
                .ok()?;
            canvas[..bgra.len()].copy_from_slice(&bgra);
            let surface = self.compositor.create_surface(&self.qh);
            surface.set_buffer_scale(scale);
            if buffer.attach_to(&surface).is_err() {
                surface.destroy();
                return None;
            }
            surface.damage_buffer(0, 0, w as i32, h as i32);
            surface.commit();
            Some((surface, buffer))
        });
        let mut started = false;
        for seat in &self.seats {
            if let Some(device) = &seat.data_device {
                source.start_drag(
                    device,
                    &origin,
                    icon.as_ref().map(|(s, _)| s),
                    seat.last_serial,
                );
                started = true;
                break;
            }
        }
        if started {
            self.drag_out = Some(OutgoingDrag {
                source,
                uri_list,
                plain,
                icon,
                action: DndAction::empty(),
            });
            let _ = self.conn.flush();
        } else if let Some((surface, _)) = icon {
            // No seat could start it: the icon surface would otherwise outlive the attempt.
            surface.destroy();
        }
        started
    }

    /// Whether a drag started here is in progress.
    pub fn dragging(&self) -> bool {
        self.drag_out.is_some()
    }

    fn end_drag(&mut self, dropped: bool) {
        if let Some(d) = self.drag_out.take() {
            let moved = dropped && d.action.contains(DndAction::Move);
            if let Some((surface, _)) = d.icon {
                surface.destroy();
            }
            self.events
                .push_back(PlatformEvent::DragEnded { dropped, moved });
        }
    }

    /// The drop's URI list arrived: deliver it and tell the source we are done.
    fn finish_drop(&mut self, id: u64, text: String) {
        let Some(d) = self.drops_in.take(id) else {
            return;
        };
        let paths: Vec<std::path::PathBuf> = parse_uri_list(&text);
        let action = self.drop_action_of(&d.offer);
        d.offer.finish();
        d.offer.destroy();
        if !paths.is_empty() {
            self.events.push_back(PlatformEvent::Drop {
                surface: d.surface,
                x: d.x,
                y: d.y,
                paths,
                moved: action,
            });
        }
    }

    fn drop_action_of(&self, offer: &DragOffer) -> bool {
        offer.selected_action.contains(DndAction::Move)
    }

    /// Watch for the whole session going idle (no key or pointer input to any app for
    /// `timeout_ms`): `PlatformEvent::UserIdle(true)` then `(false)` on the next input. False
    /// when the compositor lacks ext-idle-notify or there is no seat yet.
    pub fn watch_idle(&mut self, timeout_ms: u32) -> bool {
        if self.idle_watch.is_some() {
            return true;
        }
        let (Some(notifier), Some(seat)) = (&self.idle_notifier, self.seats.first()) else {
            return false;
        };
        self.idle_watch =
            Some(notifier.get_idle_notification(timeout_ms, &seat.seat, &self.qh, IdleWatch));
        true
    }

    /// Offer `text` as the clipboard selection.
    pub fn copy_to_clipboard(&mut self, text: String) {
        let Some(manager) = &self.data_device_manager else {
            warn!("no data device manager; clipboard copy ignored");
            return;
        };
        let source = manager.create_copy_paste_source(&self.qh, [TEXT_MIME, TEXT_MIME_PLAIN]);
        for seat in &self.seats {
            if let Some(device) = &seat.data_device {
                source.set_selection(device, seat.last_serial);
            }
        }
        self.copy_text = text;
        self.copy_source = Some(source);
    }

    /// Ask for the current clipboard text; delivered later as `PlatformEvent::Paste`.
    pub fn request_paste(&mut self) {
        for seat in &self.seats {
            let Some(device) = &seat.data_device else {
                continue;
            };
            let Some(offer) = device.data().selection_offer() else {
                continue;
            };
            let mime = offer.with_mime_types(|mimes| {
                if mimes.iter().any(|m| m == TEXT_MIME) {
                    Some(TEXT_MIME.to_string())
                } else if mimes.iter().any(|m| m == TEXT_MIME_PLAIN) {
                    Some(TEXT_MIME_PLAIN.to_string())
                } else {
                    mimes.iter().find(|m| m.starts_with("text/")).cloned()
                }
            });
            let Some(mime) = mime else { continue };
            match offer.receive(mime) {
                Ok(mut pipe) => {
                    let tx = self.internal_tx.clone();
                    // Flush so the compositor sees the receive request before we block.
                    let _ = self.conn.flush();
                    std::thread::spawn(move || {
                        let mut buf = Vec::new();
                        if pipe.read_to_end(&mut buf).is_ok() {
                            let text = String::from_utf8_lossy(&buf).into_owned();
                            let _ = tx.send(Internal::Paste {
                                text,
                                primary: false,
                            });
                        }
                    });
                }
                Err(e) => warn!("clipboard receive failed: {e}"),
            }
            break;
        }
    }

    fn surface_id(&self, wl: &wl_surface::WlSurface) -> Option<SurfaceId> {
        self.by_wl.get(&wl.id()).copied()
    }

    fn convert_key(
        event: &KeyEvent,
        modifiers: Modifiers,
        pressed: bool,
        repeat: bool,
    ) -> KeyInput {
        KeyInput {
            keysym: event.keysym.raw(),
            raw_code: event.raw_code,
            text: if pressed { event.utf8.clone() } else { None },
            pressed,
            repeat,
            modifiers,
        }
    }

    fn push_key(&mut self, event: KeyEvent, pressed: bool, repeat: bool) {
        if let Some(surface) = self.keyboard_focus {
            let key = Self::convert_key(&event, self.modifiers, pressed, repeat);
            self.events.push_back(PlatformEvent::Key { surface, key });
        }
    }
}

fn convert_output_info(
    id: OutputId,
    info: &smithay_client_toolkit::output::OutputInfo,
) -> OutputInfo {
    let current = info.modes.iter().find(|m| m.current);
    let logical_size = info.logical_size.unwrap_or_else(|| {
        current
            .map(|m| {
                let s = info.scale_factor.max(1);
                (m.dimensions.0 / s, m.dimensions.1 / s)
            })
            .unwrap_or((0, 0))
    });
    OutputInfo {
        id,
        name: info.name.clone(),
        description: info.description.clone(),
        make: info.make.clone(),
        model: info.model.clone(),
        logical_position: info.logical_position.unwrap_or(info.location),
        logical_size,
        scale_factor: info.scale_factor,
        physical_size_mm: info.physical_size,
        refresh_mhz: current.map(|m| m.refresh_rate),
    }
}

fn convert_modifiers(m: &SctkModifiers) -> Modifiers {
    Modifiers {
        ctrl: m.ctrl,
        alt: m.alt,
        shift: m.shift,
        logo: m.logo,
        caps_lock: m.caps_lock,
        num_lock: m.num_lock,
    }
}

/// Modifier state after keyboard focus leaves: held modifiers count as released, lock states
/// (Caps Lock, Num Lock) are seat-wide and stay as they were.
fn released_modifiers(m: Modifiers) -> Modifiers {
    Modifiers {
        caps_lock: m.caps_lock,
        num_lock: m.num_lock,
        ..Modifiers::default()
    }
}

// ───────────────────────────── sctk handler implementations ─────────────────────────────

impl<E: 'static> CompositorHandler for Platform<E> {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        new_factor: i32,
    ) {
        let Some(id) = self.surface_id(surface) else {
            return;
        };
        let mut changed = false;
        if let Some(entry) = self.surfaces.get_mut(&id) {
            if entry.int_scale != new_factor {
                entry.int_scale = new_factor;
                changed = entry.configured && entry.scale120.is_none();
            }
        }
        if changed {
            let scale = self.scale(id);
            self.events
                .push_back(PlatformEvent::ScaleChanged { surface: id, scale });
        }
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        _: u32,
    ) {
        let Some(id) = self.surface_id(surface) else {
            return;
        };
        if let Some(entry) = self.surfaces.get_mut(&id) {
            entry.frame_pending = false;
        }
        self.events.push_back(PlatformEvent::Frame { surface: id });
    }

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl<E: 'static> OutputHandler for Platform<E> {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, output: wl_output::WlOutput) {
        let Some(info) = self.output_state.info(&output) else {
            return;
        };
        let id = OutputId(info.id);
        self.outputs.insert(id, output);
        let info = convert_output_info(id, &info);
        info!(name = ?info.name, size = ?info.logical_size, scale = info.scale_factor, "output added");
        self.events.push_back(PlatformEvent::OutputAdded(info));
    }

    fn update_output(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        let Some(info) = self.output_state.info(&output) else {
            return;
        };
        let id = OutputId(info.id);
        self.outputs.entry(id).or_insert(output);
        self.events
            .push_back(PlatformEvent::OutputChanged(convert_output_info(id, &info)));
    }

    fn output_destroyed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        let id = self
            .outputs
            .iter()
            .find(|(_, o)| **o == output)
            .map(|(id, _)| *id)
            .or_else(|| self.output_state.info(&output).map(|i| OutputId(i.id)));
        if let Some(id) = id {
            self.outputs.remove(&id);
            info!(?id, "output removed");
            self.events.push_back(PlatformEvent::OutputRemoved(id));
        }
    }
}

impl<E: 'static> LayerShellHandler for Platform<E> {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        if let Some(id) = self.surface_id(layer.wl_surface()) {
            self.events.push_back(PlatformEvent::Closed { surface: id });
        }
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        let Some(id) = self.surface_id(layer.wl_surface()) else {
            return;
        };
        let (mut width, mut height) = configure.new_size;
        let role;
        {
            let entry = self.surfaces.get_mut(&id).expect("surface exists");
            role = entry.role;
            if width == 0 {
                width = entry.logical_size.0.max(1);
            }
            if height == 0 {
                height = entry.logical_size.1.max(1);
            }
            entry.logical_size = (width, height);
            entry.configured = true;
            if let Some(viewport) = &entry.viewport {
                viewport.set_destination(width as i32, height as i32);
            }
        }
        if matches!(role, SurfaceRole::Reserver(_)) {
            self.present_reserver(id);
            return;
        }
        let scale = self.scale(id);
        self.events.push_back(PlatformEvent::Configure {
            surface: id,
            width,
            height,
            scale,
        });
    }
}

impl<E: 'static> WindowHandler for Platform<E> {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, window: &Window) {
        if let Some(id) = self.surface_id(window.wl_surface()) {
            self.events.push_back(PlatformEvent::Closed { surface: id });
        }
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        window: &Window,
        configure: WindowConfigure,
        _: u32,
    ) {
        let Some(id) = self.surface_id(window.wl_surface()) else {
            return;
        };
        {
            let entry = self.surfaces.get_mut(&id).expect("surface exists");
            let width = configure
                .new_size
                .0
                .map(|w| w.get())
                .unwrap_or(entry.logical_size.0.max(1));
            let height = configure
                .new_size
                .1
                .map(|h| h.get())
                .unwrap_or(entry.logical_size.1.max(1));
            entry.logical_size = (width, height);
            entry.configured = true;
            if let Some(viewport) = &entry.viewport {
                viewport.set_destination(width as i32, height as i32);
            }
        }
        let (width, height) = self.surfaces[&id].logical_size;
        let scale = self.scale(id);
        self.events.push_back(PlatformEvent::Configure {
            surface: id,
            width,
            height,
            scale,
        });
    }
}

impl<E: 'static> Platform<E> {
    /// Index of the entry for `seat`, creating it (with its clipboard data device) if needed.
    fn ensure_seat(&mut self, qh: &QueueHandle<Self>, seat: &wl_seat::WlSeat) -> usize {
        if let Some(i) = self.seats.iter().position(|s| &s.seat == seat) {
            return i;
        }
        let data_device = self
            .data_device_manager
            .as_ref()
            .map(|m| m.get_data_device(qh, seat));
        self.seats.push(SeatEntry {
            seat: seat.clone(),
            keyboard: None,
            pointer: None,
            data_device,
            last_serial: 0,
        });
        self.seats.len() - 1
    }
}

impl<E: 'static> SeatHandler for Platform<E> {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }

    fn new_seat(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        self.ensure_seat(qh, &seat);
    }

    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        let loop_handle = self.loop_handle.clone();
        // sctk only calls `new_seat` for seats announced after startup; seats that already
        // existed when we connected (the usual case) first show up here.
        let idx = self.ensure_seat(qh, &seat);
        let entry = &mut self.seats[idx];
        match capability {
            Capability::Keyboard if entry.keyboard.is_none() => {
                match self.seat_state.get_keyboard_with_repeat(
                    qh,
                    &seat,
                    None,
                    loop_handle,
                    Box::new(|state: &mut Self, _kbd, event| state.push_key(event, true, true)),
                ) {
                    Ok(kbd) => entry.keyboard = Some(kbd),
                    Err(e) => warn!("failed to create keyboard: {e}"),
                }
            }
            Capability::Pointer if entry.pointer.is_none() => {
                let surface = self.compositor.create_surface(qh);
                match self.seat_state.get_pointer_with_theme::<Self, ()>(
                    qh,
                    &seat,
                    self.shm.wl_shm(),
                    surface,
                    ThemeSpec::default(),
                ) {
                    Ok(p) => entry.pointer = Some(p),
                    Err(e) => warn!("failed to create pointer: {e}"),
                }
            }
            _ => {}
        }
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        let Some(entry) = self.seats.iter_mut().find(|s| s.seat == seat) else {
            return;
        };
        match capability {
            Capability::Keyboard => {
                if let Some(k) = entry.keyboard.take() {
                    k.release();
                }
            }
            Capability::Pointer => {
                entry.pointer = None;
            }
            _ => {}
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        self.seats.retain(|s| s.seat != seat);
    }
}

impl<E: 'static> KeyboardHandler for Platform<E> {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        surface: &wl_surface::WlSurface,
        serial: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
        self.note_serial(serial);
        match self.surface_id(surface) {
            Some(id) => {
                info!(surface = ?id, role = ?self.surface_role(id), "keyboard enter");
                self.keyboard_focus = Some(id);
                self.events
                    .push_back(PlatformEvent::KeyboardEnter { surface: id });
            }
            None => warn!("keyboard enter on a surface eDEX no longer knows"),
        }
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        surface: &wl_surface::WlSurface,
        serial: u32,
    ) {
        self.note_serial(serial);
        if let Some(id) = self.surface_id(surface) {
            info!(surface = ?id, role = ?self.surface_role(id), "keyboard leave");
            if self.keyboard_focus == Some(id) {
                self.keyboard_focus = None;
            }
            self.events
                .push_back(PlatformEvent::KeyboardLeave { surface: id });
        }
        // Modifier updates only reach the focused client: a Ctrl/Shift/Super still held when
        // focus left would otherwise stay "down" here until focus comes back (stuck modifier
        // keys on the on-screen keyboard, Ctrl+click on a panel acting as a plain click's
        // opposite). The compositor re-sends the real state right after the next enter.
        let m = released_modifiers(self.modifiers);
        if m != self.modifiers {
            self.modifiers = m;
            self.events
                .push_back(PlatformEvent::ModifiersChanged { modifiers: m });
        }
    }

    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        serial: u32,
        event: KeyEvent,
    ) {
        self.note_serial(serial);
        self.push_key(event, true, false);
    }

    fn repeat_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.push_key(event, true, true);
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        serial: u32,
        event: KeyEvent,
    ) {
        self.note_serial(serial);
        self.push_key(event, false, false);
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        modifiers: SctkModifiers,
        _: RawModifiers,
        _: u32,
    ) {
        let m = convert_modifiers(&modifiers);
        if m != self.modifiers {
            self.modifiers = m;
            self.events
                .push_back(PlatformEvent::ModifiersChanged { modifiers: m });
        }
    }
}

impl<E: 'static> Platform<E> {
    fn note_serial(&mut self, serial: u32) {
        for seat in &mut self.seats {
            seat.last_serial = serial;
        }
    }
}

impl<E: 'static> PointerHandler for Platform<E> {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            let Some(id) = self.surface_id(&event.surface) else {
                continue;
            };
            let (x, y) = event.position;
            match event.kind {
                PointerEventKind::Enter { serial } => {
                    self.note_serial(serial);
                    self.pointer_focus = Some(id);
                    self.pointer_position = (x, y);
                    self.events
                        .push_back(PlatformEvent::PointerEnter { surface: id, x, y });
                }
                PointerEventKind::Leave { serial } => {
                    self.note_serial(serial);
                    if self.pointer_focus == Some(id) {
                        self.pointer_focus = None;
                    }
                    self.events
                        .push_back(PlatformEvent::PointerLeave { surface: id });
                }
                PointerEventKind::Motion { .. } => {
                    self.pointer_position = (x, y);
                    self.events
                        .push_back(PlatformEvent::PointerMotion { surface: id, x, y });
                }
                PointerEventKind::Press { button, serial, .. } => {
                    self.note_serial(serial);
                    self.events.push_back(PlatformEvent::PointerButton {
                        surface: id,
                        button,
                        pressed: true,
                        x,
                        y,
                    });
                }
                PointerEventKind::Release { button, serial, .. } => {
                    self.note_serial(serial);
                    self.events.push_back(PlatformEvent::PointerButton {
                        surface: id,
                        button,
                        pressed: false,
                        x,
                        y,
                    });
                }
                PointerEventKind::Axis {
                    horizontal,
                    vertical,
                    ..
                } => {
                    let dx = axis_value(&horizontal);
                    let dy = axis_value(&vertical);
                    if dx != 0.0 || dy != 0.0 {
                        self.events.push_back(PlatformEvent::PointerAxis {
                            surface: id,
                            dx,
                            dy,
                            x,
                            y,
                        });
                    }
                }
            }
        }
    }
}

fn axis_value(axis: &AxisScroll) -> f64 {
    scroll_amount(axis.absolute, axis.discrete)
}

/// Convert a wl_pointer axis event into logical pixels: absolute values win, discrete
/// steps count as 15 px each.
fn scroll_amount(absolute: f64, discrete: i32) -> f64 {
    if absolute != 0.0 {
        absolute
    } else if discrete != 0 {
        discrete as f64 * 15.0
    } else {
        0.0
    }
}

impl<E: 'static> ShmHandler for Platform<E> {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

fn drag_offer_of(device: &WlDataDevice) -> Option<DragOffer> {
    device
        .data::<smithay_client_toolkit::data_device_manager::data_device::DataDeviceData>()?
        .drag_offer()
}

impl<E: 'static> DataDeviceHandler for Platform<E> {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        device: &WlDataDevice,
        x: f64,
        y: f64,
        surface: &wl_surface::WlSurface,
    ) {
        let Some(offer) = drag_offer_of(device) else {
            return;
        };
        let files = offer.with_mime_types(|m| m.iter().any(|t| t == URI_LIST_MIME));
        if files {
            offer.accept_mime_type(offer.serial, Some(URI_LIST_MIME.to_string()));
            // Copy unless the user asks for a move (the compositor maps Shift to move).
            offer.set_actions(DndAction::Copy | DndAction::Move, DndAction::Copy);
        } else {
            offer.accept_mime_type(offer.serial, None);
            offer.set_actions(DndAction::empty(), DndAction::empty());
        }
        if let Some(id) = self.surface_id(surface) {
            if files {
                self.drag_over = Some((id, x, y));
                self.events
                    .push_back(PlatformEvent::DragMotion { surface: id, x, y });
            }
        }
    }
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        if let Some((surface, _, _)) = self.drag_over.take() {
            self.events.push_back(PlatformEvent::DragLeft { surface });
        }
    }
    fn motion(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice, x: f64, y: f64) {
        if let Some((surface, _, _)) = self.drag_over {
            self.drag_over = Some((surface, x, y));
            self.events
                .push_back(PlatformEvent::DragMotion { surface, x, y });
        }
    }
    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}
    fn drop_performed(&mut self, _: &Connection, _: &QueueHandle<Self>, device: &WlDataDevice) {
        // Once dropped, the toolkit no longer destroys the offer on leave: every path that
        // does not hand it to `drops_in` must destroy it here.
        let offer = drag_offer_of(device);
        let Some((surface, x, y)) = self.drag_over.take() else {
            // Not a file drag over one of our surfaces: nothing to read.
            if let Some(offer) = offer {
                offer.destroy();
            }
            return;
        };
        self.events.push_back(PlatformEvent::DragLeft { surface });
        let Some(offer) = offer else {
            return;
        };
        match offer.receive(URI_LIST_MIME.to_string()) {
            Ok(mut pipe) => {
                let id = self.drops_in.insert(IncomingDrop {
                    offer,
                    surface,
                    x,
                    y,
                });
                let tx = self.internal_tx.clone();
                let _ = self.conn.flush();
                std::thread::spawn(move || {
                    let mut buf = Vec::new();
                    let _ = pipe.read_to_end(&mut buf);
                    let _ = tx.send(Internal::Drop {
                        id,
                        text: String::from_utf8_lossy(&buf).into_owned(),
                    });
                });
            }
            Err(e) => {
                warn!("drop: cannot read the URI list: {e}");
                offer.destroy();
            }
        }
    }
}

impl<E: 'static> DataOfferHandler for Platform<E> {
    fn source_actions(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }
    fn selected_action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }
}

impl<E: 'static> DataSourceHandler for Platform<E> {
    fn accept_mime(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataSource,
        _: Option<String>,
    ) {
    }

    fn send_request(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &WlDataSource,
        mime: String,
        mut fd: WritePipe,
    ) {
        if let Some(d) = self
            .drag_out
            .as_ref()
            .filter(|d| d.source.inner() == source)
        {
            let data = if mime == URI_LIST_MIME {
                d.uri_list.clone()
            } else {
                d.plain.clone()
            };
            std::thread::spawn(move || {
                let _ = fd.write_all(data.as_bytes());
                let _ = fd.flush();
            });
            return;
        }
        if self
            .copy_source
            .as_ref()
            .map(|s| s.inner() == source)
            .unwrap_or(false)
        {
            let text = self.copy_text.clone();
            std::thread::spawn(move || {
                let _ = fd.write_all(text.as_bytes());
                let _ = fd.flush();
            });
        }
    }

    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        if self
            .drag_out
            .as_ref()
            .is_some_and(|d| d.source.inner() == source)
        {
            self.end_drag(false);
            return;
        }
        if self
            .copy_source
            .as_ref()
            .map(|s| s.inner() == source)
            .unwrap_or(false)
        {
            self.copy_source = None;
            self.copy_text.clear();
        }
    }

    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}
    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        if self
            .drag_out
            .as_ref()
            .is_some_and(|d| d.source.inner() == source)
        {
            self.end_drag(true);
        }
    }
    fn action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &WlDataSource,
        action: DndAction,
    ) {
        if let Some(d) = self
            .drag_out
            .as_mut()
            .filter(|d| d.source.inner() == source)
        {
            d.action = action;
        }
    }
}

/// Pixels of a drag icon for a `wl_shm` ARGB8888 buffer drawn at `scale`: straight RGBA in,
/// premultiplied little-endian BGRA out. The canvas grows (transparent, right and bottom) to the
/// next multiple of `scale`, because a buffer whose size is not divisible by the surface's
/// buffer scale is a protocol error that kills the whole Wayland connection. Returns the pixels
/// and the padded size, or `None` for an empty or short image.
fn drag_icon_buffer(rgba: &[u8], w: u32, h: u32, scale: i32) -> Option<(Vec<u8>, u32, u32)> {
    let scale = scale.max(1) as u32;
    if w == 0 || h == 0 || rgba.len() < w as usize * h as usize * 4 {
        return None;
    }
    let (pw, ph) = (w.div_ceil(scale) * scale, h.div_ceil(scale) * scale);
    let mut out = vec![0u8; pw as usize * ph as usize * 4];
    for y in 0..h as usize {
        let src = &rgba[y * w as usize * 4..(y + 1) * w as usize * 4];
        let dst = &mut out[y * pw as usize * 4..(y * pw as usize + w as usize) * 4];
        for (d, s) in dst
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(src.as_chunks::<4>().0)
        {
            let a = s[3] as u32;
            d[0] = ((s[2] as u32 * a) / 255) as u8;
            d[1] = ((s[1] as u32 * a) / 255) as u8;
            d[2] = ((s[0] as u32 * a) / 255) as u8;
            d[3] = s[3];
        }
    }
    Some((out, pw, ph))
}

/// `file://` URI of a local path (RFC 8089), percent-encoding everything but unreserved
/// characters and `/`.
pub fn file_uri(path: &std::path::Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut out = String::from("file://");
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Local paths of a `text/uri-list` (comments and non-`file:` URIs skipped).
pub fn parse_uri_list(text: &str) -> Vec<std::path::PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let rest = l.strip_prefix("file://")?;
            // file://host/path: keep the path (the host is this machine or empty).
            let path = if rest.starts_with('/') {
                rest
            } else {
                &rest[rest.find('/')?..]
            };
            let bytes = path.as_bytes();
            let mut out = Vec::with_capacity(bytes.len());
            let mut i = 0;
            while i < bytes.len() {
                if bytes[i] == b'%' && i + 2 < bytes.len() {
                    if let Ok(v) = u8::from_str_radix(&path[i + 1..i + 3], 16) {
                        out.push(v);
                        i += 3;
                        continue;
                    }
                }
                out.push(bytes[i]);
                i += 1;
            }
            Some(std::path::PathBuf::from(std::ffi::OsString::from_vec(out)))
        })
        .collect()
}

delegate_registry!(@<E: 'static> Platform<E>);

impl<E: 'static> ProvidesRegistryState for Platform<E> {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

smithay_client_toolkit::delegate_dispatch2!(@<E: 'static> Platform<E>);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_drops_each_keep_their_own_entry() {
        let mut drops = PendingDrops::new();
        let first = drops.insert("first");
        let second = drops.insert("second");
        assert_ne!(first, second);
        // The second drop's data can arrive first; neither entry replaces the other.
        assert_eq!(drops.take(second), Some("second"));
        assert_eq!(drops.take(first), Some("first"));
        assert!(drops.pending.is_empty());
        // A stale or duplicate result matches nothing.
        assert_eq!(drops.take(first), None);
    }

    #[test]
    fn file_uris_round_trip() {
        let p = std::path::Path::new("/home/a b/Résumé #1.pdf");
        let uri = file_uri(p);
        assert_eq!(uri, "file:///home/a%20b/R%C3%A9sum%C3%A9%20%231.pdf");
        let list =
            format!("# comment\r\n{uri}\r\nhttps://example.com\r\nfile://localhost/tmp/x\r\n");
        assert_eq!(
            parse_uri_list(&list),
            vec![p.to_path_buf(), std::path::PathBuf::from("/tmp/x")]
        );
    }

    #[test]
    fn reserver_specs_anchor_correct_edges() {
        let top = LayerSpec::reserver(OutputId(1), Edge::Top, 40);
        assert_eq!(top.size, (0, 40));
        assert!(top
            .anchor
            .contains(Anchor::TOP | Anchor::LEFT | Anchor::RIGHT));
        assert_eq!(top.exclusive_zone, 40);
        let left = LayerSpec::reserver(OutputId(1), Edge::Left, 300);
        assert_eq!(left.size, (300, 0));
        assert!(left
            .anchor
            .contains(Anchor::LEFT | Anchor::TOP | Anchor::BOTTOM));
        assert!(!left.accepts_input);
    }

    #[test]
    fn scale_math_prefers_fractional() {
        let scale120 = Some(180u32);
        let scale = match scale120 {
            Some(s) if s > 0 => s as f64 / 120.0,
            _ => 2.0,
        };
        assert!((scale - 1.5).abs() < f64::EPSILON);
        let (w, h) = (
            (1920f64 * scale).round() as u32,
            (1080f64 * scale).round() as u32,
        );
        assert_eq!((w, h), (2880, 1620));
    }

    #[test]
    fn drag_icon_is_padded_to_the_buffer_scale() {
        // A 3x1 icon at scale 2 (e.g. a non-square theme PNG scaled to 95 px tall).
        let rgba = [
            255, 0, 0, 255, // opaque red
            0, 255, 0, 128, // half green
            0, 0, 255, 0, // transparent blue
        ];
        let (px, w, h) = drag_icon_buffer(&rgba, 3, 1, 2).unwrap();
        assert_eq!((w, h), (4, 2));
        assert_eq!(w % 2, 0);
        assert_eq!(px.len(), 4 * 2 * 4);
        assert_eq!(&px[0..4], &[0, 0, 255, 255]); // BGRA
        assert_eq!(&px[4..8], &[0, 128, 0, 128]); // premultiplied
        assert_eq!(&px[8..12], &[0, 0, 0, 0]);
        assert!(px[12..].iter().all(|&b| b == 0), "padding is transparent");
        // Already divisible: unchanged size.
        let (_, w, h) = drag_icon_buffer(&[0; 16 * 4], 4, 4, 2).unwrap();
        assert_eq!((w, h), (4, 4));
        // Empty or short pixel data: no icon instead of a panic.
        assert!(drag_icon_buffer(&[], 0, 0, 1).is_none());
        assert!(drag_icon_buffer(&[0; 4], 2, 2, 1).is_none());
    }

    #[test]
    fn keyboard_leave_releases_held_modifiers_but_keeps_locks() {
        let held = Modifiers {
            ctrl: true,
            alt: true,
            shift: true,
            logo: true,
            caps_lock: true,
            num_lock: true,
        };
        assert_eq!(
            released_modifiers(held),
            Modifiers {
                caps_lock: true,
                num_lock: true,
                ..Modifiers::default()
            }
        );
        assert_eq!(
            released_modifiers(Modifiers::default()),
            Modifiers::default()
        );
    }

    #[test]
    fn axis_prefers_absolute_then_discrete() {
        assert_eq!(scroll_amount(3.5, 0), 3.5);
        assert_eq!(scroll_amount(0.0, -2), -30.0);
        assert_eq!(scroll_amount(0.0, 0), 0.0);
    }
}
