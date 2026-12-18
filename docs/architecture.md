# Architecture

## Process model

```
Hyprland ──(layer shell)── edex-de ──(D-Bus)── org.freedesktop.Notifications server
   │  .socket.sock / .socket2.sock          ├── worker thread: system backends (wpctl, nmcli, …)
   │                                        ├── PTY threads (alacritty_terminal event loops)
   └── binds → `edex-de ipc …` ─────────────┴── $XDG_RUNTIME_DIR/edex-de/ipc.sock
```

`edex-de` is one process with a calloop event loop (`platform` crate). Threads (PTYs, D-Bus, system
backends) send `AppEvent`s through a calloop channel; the Hyprland event socket and the IPC listener are
level-triggered fd sources; timers drive the clock, sysmon, privacy probes, animation and toast expiry.

## Presets and modes

`settings::preset` resolves the active look preset (`extends` chains deep-merged over the defaults)
and the app mirrors it into the config (theme, fonts, WM look) and into `ui::look::Look`. In **classic**
mode the canvas draws the eDEX panels and the reservers keep apps in the terminal slot (the side
panels are tab containers, `ui::panels::side`, with permanent FILESYSTEM / SYSTEM tabs; their tab
lists and the System sections are preset fields edited through `edex-de/src/panels.rs`); in **desktop**
mode the canvas draws the wallpaper and the bar, the reservers claim only the bar, and the panels
live in on-demand overlays (sidebars, drop-down terminal, overview, cheatsheet, tray menus, the
Aetheris approval card). Secondary outputs always get the desktop bar only. A dock (Top layer,
bottom edge) holds pinned apps and running windows.

## Surfaces per output

| Surface | Layer | Purpose |
|---|---|---|
| `edex-de:canvas` | background, exclusive −1, keyboard on-demand | The whole eDEX look, rendered with wgpu |
| `edex-de:reserve-{top,bottom,left,right}` | top, exclusive = bar/keyboard/panel size | 1×1 transparent buffer scaled with `wp_viewport`, empty input region; they make Hyprland tile windows into the terminal slot |
| `edex-de:overlay` | overlay, exclusive keyboard | Launcher, settings, privacy, notifications, power (created on demand) |
| `edex-de:toast` | overlay, no keyboard | Toasts and OSD (created while there is something to show) |

Dragging a resize handle changes the reserver sizes and Hyprland relayouts live. The terminal grid is
sized from the primary output's terminal rect using measured cell metrics.

## Crates

* `platform` — sctk 0.21 client: outputs, layer surfaces, xdg window (greeter), keyboard with repeat,
  pointer, cursor shapes, fractional scale, clipboard via the data device.
* `renderer` — `GpuContext` (instance/adapter/device, cosmic-text `FontSystem`) and `SurfaceRenderer`
  per surface: instanced SDF rectangles (panels, key caps, circles, hexagons, glow), scanlines, glyphon text
  with a content-keyed cache. `OffscreenRenderer` draws the same scenes into a texture and reads the
  RGBA pixels back (`edex-de render-preview`, `scripts/render-presets.sh`; needs no Wayland display).
* `ui` — pure data: `Scene`, `HitMap`, `PanelLayout`, theme, widgets, panels and overlays. Snapshot tests
  pin the layout at several resolutions.
* `terminal` — tabs over `alacritty_terminal::Term`; key encoding, mouse reporting, selection, frame
  extraction into `ui::terminal_model::TerminalFrame`.
* `hypr` — IPC socket client (`j/` JSON requests, dispatch, eval, reload) and event stream parser.
* `ipc` — newline-delimited JSON protocol, server and CLI parser.
* `settings` — config schema with defaults, atomic save, file watcher, Lua/hypridle export.
* `launcher` — desktop entry scanning, fuzzy search with history, detached launching via Hyprland, and
  the result providers mixed into one ranked list (`providers`): calculator (`calc`, hand-written
  parser), `>` shell commands, `:` emoji (bundled Unicode/CLDR table, `data/emoji.tsv`), `;` cliphist
  history, `/` files under `$HOME` (index and matching on worker threads), `!` web search/URLs, `?`
  Aetheris hook. The crate is pure apart from those workers; `ui` draws the rows, `edex-de` runs the
  `Action`s.
* `notifications` — zbus server for `org.freedesktop.Notifications` and the store/history.
* `sysmon` — sysinfo-based collector, battery, privacy probes.
* `system` — `CommandRunner` abstraction with real/fake runners; audio, brightness, network, bluetooth,
  power (upower/logind over zbus), users, services, display, input, privacy (tor control port, tailscale),
  fprintd (zbus), about. `SystemBackend` runs requests on a worker thread.
* `desktop-bus` — session-bus data backends for the bar (no drawing): MPRIS players
  (`org.mpris.MediaPlayer2.*`, discovered via `NameOwnerChanged`, updated from `PropertiesChanged` /
  `Seeked`) and the StatusNotifierItem tray. It serves `org.kde.StatusNotifierWatcher` when the name
  is free, otherwise registers `org.kde.StatusNotifierHost-<pid>` with the existing watcher (e.g.
  Plasma) and takes the name over if that watcher exits; menus come from `com.canonical.dbusmenu`.
  `DesktopBus::start(sink)` runs one worker thread with an async zbus connection; signals are moved
  into an unbounded channel by forwarder tasks and handled in order; changes are coalesced into
  `BusEvent::{MediaChanged, TrayChanged, MenuChanged}` snapshots.
* `raster` — CPU-side image loading for the renderer: PNG/JPEG decode (EXIF-aware), SVG
  rasterisation (resvg), wallpaper/icon sizing, and the wallpaper accent colour (hue histogram,
  WCAG contrast clamp).
* `aetheris-client` — the Aetheris app protocol client (written from `aetheris-app/docs/protocol.md`
  only; no code from the AGPL clients): REST over ureq/rustls, the SSE event stream and device
  channel, and token storage in the Secret Service over zbus.
* `edex-de` — the application: event routing, rendering, input, overlays, forms, IPC handler.
  `edex-de/src/brave/` makes Brave follow the theme: CRX3 packing (`crx.rs`, aws-lc RSA), the
  native messaging host (`native.rs` framing, `edex-de brave-host`), the generated Chromium
  theme and per-user install (`brave-setup`, kept current by `brave::sync` from
  `apply_config_to_state`), and the root `BrowserThemeColor` bridge (`policy.rs`). The new tab
  extension itself lives in `share/brave/extension`.
* `edex-greeter` — greetd client, users/sessions, fullscreen login UI.

## Integrating `desktop-bus`

Not wired into the shell yet. To hook it up:

1. `edex-de/Cargo.toml`: `desktop-bus = { path = "../desktop-bus" }`.
2. `events.rs`: add `AppEvent::Bus(desktop_bus::BusEvent)`.
3. `App::new`: start it like the notification server, forwarding into the calloop channel, and keep
   the handle on `App` (dropping it releases the watcher/host names):

   ```rust
   let btx = tx.clone();
   let bus_sink: desktop_bus::EventSink = Arc::new(move |e| {
       if let Ok(t) = btx.lock() {
           let _ = t.send(AppEvent::Bus(e));
       }
   });
   let desktop_bus = desktop_bus::DesktopBus::start(bus_sink)
       .map_err(|e| warn!("media/tray backend not started: {e:#}"))
       .ok();
   ```
4. `App::handle_event`: store the latest `MprisState` / `TrayState` / open menu and mark the canvas
   dirty. While a player is `Playing`, redraw the progress from `MediaPlayer::position_now()` on the
   animation tick; there are no position signals during normal playback.
5. Input: `bus.play_pause(None)` etc. address the active player; tray clicks call
   `bus.activate(&item.service, x, y)` (or `open_menu` when `item.item_is_menu`), right click
   `open_menu` when `item.menu.is_some()` else `context_menu`, then `menu_clicked(service, id)` and
   `close_menu(service)`. Send `TrayCommand::MenuAboutToShow(id)` before showing a submenu.
6. Icons: prefer `icon` (RGBA8) when present, else look up `icon_name` in the icon theme, also
   searching `icon_theme_path`; use `attention_icon*` when `status == NeedsAttention`.
