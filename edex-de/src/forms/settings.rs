//! The 14-category settings overlay: builds forms from config + backend state and applies edits.

use platform::Platform;
use system::{SysRequest, UnitAction};
use ui::{form::Form, state::TabbedForms};

use super::{build::*, Change};
use crate::{app::App, events::AppEvent};

pub const TAB_APPEARANCE: usize = 0;
pub const TAB_DISPLAY: usize = 1;
pub const TAB_INPUT: usize = 2;
pub const TAB_AUDIO: usize = 3;
pub const TAB_NETWORK: usize = 4;
pub const TAB_BLUETOOTH: usize = 5;
pub const TAB_POWER: usize = 6;
pub const TAB_SECURITY: usize = 7;
pub const TAB_USERS: usize = 8;
pub const TAB_NOTIFICATIONS: usize = 9;
pub const TAB_SERVICES: usize = 10;
pub const TAB_WM: usize = 11;
pub const TAB_HOTKEYS: usize = 12;
pub const TAB_TERMINAL: usize = 13;
pub const TAB_AETHERIS: usize = 14;
pub const TAB_ABOUT: usize = 15;

const TABS: [&str; 16] = [
    "Look",
    "Display",
    "Input",
    "Audio",
    "Network",
    "Bluetooth",
    "Power",
    "Security",
    "Users",
    "Notifications",
    "Services",
    "Window Manager",
    "Hotkeys",
    "Terminal",
    "Aetheris",
    "About",
];

// Control ids: tab * 100 + n.
mod id {
    pub const THEME: u32 = 1;
    pub const FONT: u32 = 2;
    pub const FONT_SIZE: u32 = 3;
    pub const GLOW: u32 = 4;
    pub const SCANLINES: u32 = 5;
    pub const ANIMATIONS: u32 = 6;
    pub const KEYBOARD: u32 = 7;
    pub const BOOT: u32 = 8;
    pub const THEME_APPS: u32 = 1301;
    pub const SIDE_PANELS: u32 = 9;
    pub const FS_SPLIT: u32 = 10;
    pub const SYS_SPLIT: u32 = 11;
    pub const MONITORS: u32 = 101;
    pub const MON_MODE: u32 = 102;
    pub const MON_POS: u32 = 103;
    pub const MON_SCALE: u32 = 104;
    pub const MON_TRANSFORM: u32 = 105;
    pub const MON_DISABLED: u32 = 106;
    pub const MON_APPLY: u32 = 107;
    pub const NIGHT: u32 = 108;
    pub const NIGHT_TEMP: u32 = 109;
    pub const KB_LAYOUT: u32 = 201;
    pub const KB_VARIANT: u32 = 202;
    pub const KB_OPTIONS: u32 = 203;
    pub const REPEAT_RATE: u32 = 204;
    pub const REPEAT_DELAY: u32 = 205;
    pub const NATURAL: u32 = 206;
    pub const TAP: u32 = 207;
    pub const SENS: u32 = 208;
    pub const CLICK_METHOD: u32 = 209;
    pub const TAP_DRAG: u32 = 210;
    pub const DRAG_LOCK: u32 = 211;
    pub const DWT: u32 = 212;
    pub const SCROLL_FACTOR: u32 = 213;
    pub const ACCEL: u32 = 214;
    pub const MIDDLE_EMU: u32 = 215;
    pub const GESTURE_3: u32 = 216;
    pub const GESTURE_4: u32 = 217;
    pub const GPU: u32 = 110;
    pub const DGPU_APPS: u32 = 111;
    pub const THEME_GSETTINGS: u32 = 1302;
    pub const UPD_AUTO: u32 = 1400;
    pub const WISPR_ON: u32 = 1410;
    pub const WISPR_CAPS: u32 = 1411;
    pub const LINK_ON: u32 = 1420;
    pub const LINK_DIR: u32 = 1421;
    pub const LINK_CLIP: u32 = 1422;
    pub const LINK_CALL: u32 = 1423;
    pub const LINK_LOWBAT: u32 = 1424;
    pub const LINK_BLOCKED: u32 = 1425;
    pub const LINK_ADV: u32 = 1426;
    pub const LINK_PORT: u32 = 1427;
    pub const LINK_NO_LAN: u32 = 1428;
    pub const LINK_NO_BT: u32 = 1429;
    pub const LINK_NO_P2P: u32 = 1430;
    pub const LINK_NO_TAILNET: u32 = 1431;
    pub const LINK_NO_RELAY: u32 = 1432;
    pub const LINK_PAIR: u32 = 1433;
    pub const LINK_UNPAIR: u32 = 1434;
    pub const LINK_COPY_URI: u32 = 1435;
    pub const WISPR_HIDE: u32 = 1413;
    pub const UPD_CHECK: u32 = 1401;
    pub const UPD_INSTALL: u32 = 1402;
    pub const UPD_RESTART: u32 = 1403;
    pub const VOLUME: u32 = 301;
    pub const MUTE: u32 = 302;
    pub const MIC_MUTE: u32 = 303;
    pub const SINKS: u32 = 304;
    pub const SOURCES: u32 = 305;
    pub const MIXER: u32 = 306;
    pub const WIFI: u32 = 401;
    pub const AIRPLANE: u32 = 402;
    pub const RESCAN: u32 = 403;
    pub const NETWORKS: u32 = 404;
    pub const PASSWORD: u32 = 405;
    pub const CONNECTIONS: u32 = 406;
    pub const CONN_DELETE: u32 = 407;
    pub const VPN_PATH: u32 = 408;
    pub const VPN_IMPORT: u32 = 409;
    pub const HIDDEN_SSID: u32 = 410;
    pub const HIDDEN_JOIN: u32 = 411;
    pub const BT_POWER: u32 = 501;
    pub const BT_SCAN: u32 = 502;
    pub const BT_DEVICES: u32 = 503;
    pub const BT_REMOVE: u32 = 505;
    pub const BT_CONFIRM: u32 = 506;
    pub const BT_REJECT: u32 = 507;
    pub const BT_VISIBLE: u32 = 508;
    pub const BT_NEARBY: u32 = 509;
    pub const BRIGHTNESS: u32 = 601;
    pub const PROFILE: u32 = 602;
    pub const DIM: u32 = 603;
    pub const LOCK: u32 = 604;
    pub const DPMS: u32 = 605;
    pub const SUSPEND: u32 = 606;
    pub const LID: u32 = 607;
    pub const LOCK_SLEEP: u32 = 608;
    pub const BATTERY: u32 = 609;
    pub const FP_DEVICE: u32 = 701;
    pub const FP_ENROLLED: u32 = 702;
    pub const FP_FINGER: u32 = 703;
    pub const FP_ENROLL: u32 = 704;
    pub const FP_DELETE: u32 = 705;
    pub const FP_PROGRESS: u32 = 706;
    pub const FIREWALL: u32 = 707;
    pub const KEYRING: u32 = 708;
    pub const LOCK_NOW: u32 = 709;
    pub const FP_LOGIN: u32 = 710;
    pub const USERS: u32 = 801;
    pub const REAL_NAME: u32 = 802;
    pub const SET_NAME: u32 = 803;
    pub const PASSWD: u32 = 804;
    pub const LOCK_USER: u32 = 805;
    pub const DND: u32 = 901;
    pub const TIMEOUT: u32 = 902;
    pub const POSITION: u32 = 903;
    pub const MAX_VISIBLE: u32 = 904;
    pub const MUTED: u32 = 905;
    pub const TEST: u32 = 906;
    pub const CLEAR: u32 = 907;
    pub const SCOPE: u32 = 1001;
    pub const FILTER: u32 = 1002;
    pub const UNITS: u32 = 1003;
    pub const ENABLE: u32 = 1004;
    pub const DISABLE: u32 = 1005;
    pub const RESTART: u32 = 1006;
    pub const GAPS_IN: u32 = 1101;
    pub const GAPS_OUT: u32 = 1102;
    pub const BORDER: u32 = 1103;
    pub const LAYOUT: u32 = 1104;
    pub const WORKSPACES: u32 = 1105;
    pub const WM_ANIM: u32 = 1106;
    pub const BLUR: u32 = 1107;
    pub const ROUNDING: u32 = 1108;
    pub const RELOAD: u32 = 1109;
    pub const BINDS: u32 = 1110;
    pub const SHELL: u32 = 1201;
    pub const SCROLLBACK: u32 = 1202;
    pub const TERM_FONT: u32 = 1203;
    pub const CURSOR: u32 = 1204;
    pub const BLINK: u32 = 1205;
    pub const BELL: u32 = 1206;
    pub const OSC52: u32 = 1207;
}

/// Per-overlay scratch values that are not part of the config.
#[derive(Default)]
pub struct SettingsScratch {
    pub wifi_password: String,
    pub hidden_ssid: String,
    pub vpn_path: String,
    pub real_name: String,
    /// The account `real_name` was typed (or loaded) for: a draft for another account is not
    /// shown or saved.
    pub real_name_user: String,
    pub service_filter: String,
    pub services_user: bool,
    pub finger: usize,
    pub monitor: usize,
    /// The output the `mon_*` draft below was loaded for (empty = not loaded yet).
    pub mon_loaded: String,
    pub mon_mode: usize,
    pub mon_pos: String,
    pub mon_scale: f32,
    pub mon_transform: usize,
    pub mon_disabled: bool,
    pub preset_import: String,
    /// Selected section in Settings → Look → System panel.
    pub sys_widget: usize,
    pub ae_url: String,
    pub ae_code: String,
    /// A Bluetooth pairing waiting for the user (from the agent), and when it came.
    pub bt_prompt: Option<(crate::bt_agent::Prompt, std::time::Instant)>,
    /// "Make discoverable" ends at this time.
    pub bt_visible_until: Option<std::time::Instant>,
    /// Settings → Bluetooth → eDEX Link: the Advanced switches are shown.
    pub link_advanced: bool,
}

pub fn open(app: &mut App) {
    let forms = &mut app.state.settings;
    forms.title = "SETTINGS".into();
    forms.tabs = TABS.iter().map(|s| s.to_string()).collect();
    forms.status = None;
    request_for_tab(app, app.state.settings.active);
    rebuild(app);
}

pub fn select_tab(app: &mut App, tab: usize) {
    let forms = &mut app.state.settings;
    forms.active = tab.min(TABS.len() - 1);
    forms.form_state = Default::default();
    request_for_tab(app, tab);
    rebuild(app);
    if app.state.animations {
        app.state.motion.page_panel = None;
        app.state.motion.page = Some(ui::motion::Anim::enter(
            std::time::Instant::now(),
            ui::motion::NORMAL,
        ));
    }
}

fn request_for_tab(app: &mut App, tab: usize) {
    let reqs: Vec<SysRequest> = match tab {
        TAB_DISPLAY => vec![SysRequest::DisplayQuery {
            night_light: app.config.display.night_light,
            night_temp: app.config.display.night_temp,
        }],
        TAB_INPUT => vec![SysRequest::InputLayouts],
        TAB_AUDIO => vec![SysRequest::AudioQuery],
        TAB_NETWORK => vec![SysRequest::NetworkQuery { rescan: false }],
        TAB_BLUETOOTH => vec![SysRequest::BluetoothQuery],
        TAB_POWER => vec![SysRequest::PowerQuery, SysRequest::BrightnessQuery],
        TAB_SECURITY => vec![
            SysRequest::FprintQuery {
                user: app.state.username.clone(),
            },
            SysRequest::PrivacyQuery,
        ],
        TAB_USERS => vec![SysRequest::UsersQuery],
        TAB_SERVICES => vec![SysRequest::ServicesQuery {
            user: app.scratch.services_user,
        }],
        TAB_ABOUT => vec![SysRequest::AboutQuery {
            gpu: app.gpu.adapter_info(),
        }],
        _ => vec![],
    };
    for r in reqs {
        app.system.send(r);
    }
}

pub fn rebuild(app: &mut App) {
    let tab = app.state.settings.active;
    let form = match tab {
        TAB_APPEARANCE => appearance(app),
        TAB_DISPLAY => display(app),
        TAB_INPUT => input(app),
        TAB_AUDIO => audio(app),
        TAB_NETWORK => network(app),
        TAB_BLUETOOTH => bluetooth(app),
        TAB_POWER => power(app),
        TAB_SECURITY => security(app),
        TAB_USERS => users(app),
        TAB_NOTIFICATIONS => notifications(app),
        TAB_SERVICES => services(app),
        TAB_WM => wm(app),
        TAB_HOTKEYS => crate::forms::hotkeys::form(app),
        TAB_TERMINAL => terminal(app),
        TAB_AETHERIS => crate::forms::aetheris::form(app),
        _ => about(app),
    };
    // A bar popover shows the quick controls only; the rest stays on the full page.
    let mut form = form;
    if app.popover.is_some() {
        form.sections
            .retain(|s| !matches!(s.title.as_str(), "VPN" | "Idle" | "Lid" | "Connections"));
    }
    let forms: &mut TabbedForms = &mut app.state.settings;
    // Preserve in-progress text edits.
    if let Some(editing) = forms.form_state.editing {
        if let Some(old) = forms.form.control(editing).cloned() {
            let mut form = form;
            if let Some(c) = form.control_mut(editing) {
                c.kind = old.kind;
            }
            forms.form = form;
            app.mark_overlay_dirty();
            return;
        }
    }
    forms.form = form;
    app.mark_overlay_dirty();
}

fn index_of(options: &[&str], v: &str) -> usize {
    options.iter().position(|o| *o == v).unwrap_or(0)
}

// ─── Builders ───────────────────────────────────────────────────────────────

fn appearance(app: &App) -> Form {
    let c = &app.config;
    crate::forms::look::sections(app, Form::default())
        .section(
            "Shell",
            vec![
                toggle(id::BOOT, "Boot animation", c.appearance.boot_animation),
                toggle(
                    id::THEME_APPS,
                    "Apply theme to Qt and GTK apps",
                    c.appearance.theme_apps,
                ),
                choice(
                    id::THEME_GSETTINGS,
                    "Global GNOME settings (auto: off when another desktop is installed)",
                    &GSETTINGS,
                    index_of(&GSETTINGS, &c.appearance.theme_gsettings),
                ),
            ],
        )
        .section(
            "Classic layout",
            vec![
                toggle(
                    id::KEYBOARD,
                    "On-screen keyboard (touchscreens)",
                    c.appearance.keyboard_visible,
                ),
                toggle(
                    id::SIDE_PANELS,
                    "Keep side panels visible next to apps",
                    c.layout.reserve_side_panels,
                ),
                slider(
                    id::FS_SPLIT,
                    "File panel width",
                    c.layout.fs_split * 100.0,
                    8.0,
                    50.0,
                    1.0,
                    "%",
                ),
                slider(
                    id::SYS_SPLIT,
                    "System panel start",
                    c.layout.sysinfo_split * 100.0,
                    50.0,
                    95.0,
                    1.0,
                    "%",
                ),
            ],
        )
}

const TRANSFORMS: [&str; 8] = [
    "normal",
    "90°",
    "180°",
    "270°",
    "flipped",
    "flipped 90°",
    "flipped 180°",
    "flipped 270°",
];

fn display(app: &App) -> Form {
    let c = &app.config;
    let s = &app.scratch;
    let mons = &app.sys.display.monitors;
    let items = mons
        .iter()
        .enumerate()
        .map(|(i, m)| {
            item(
                m.name.clone(),
                format!(
                    "{}x{}@{:.0} at {},{} scale {:.2}{}",
                    m.width,
                    m.height,
                    m.refresh_rate,
                    m.x,
                    m.y,
                    m.scale,
                    if m.disabled { " (off)" } else { "" }
                ),
                i == s.monitor,
                if m.focused { Some("focused") } else { None },
            )
        })
        .collect();
    let mut form = Form::default().section(
        "Monitors",
        vec![list(
            id::MONITORS,
            "Outputs",
            items,
            None,
            if app.hypr.is_some() {
                "no monitors reported"
            } else {
                "Hyprland not connected"
            },
        )],
    );
    if let Some(m) = mons.get(s.monitor) {
        let modes = monitor_modes(m);
        // Until the draft is loaded for this output, show what it runs now.
        let d = if s.mon_loaded == m.name {
            MonDraft {
                mode: s.mon_mode,
                pos: s.mon_pos.clone(),
                scale: s.mon_scale,
                transform: s.mon_transform,
                disabled: s.mon_disabled,
            }
        } else {
            monitor_draft(m, saved_monitor(&c.display.monitors, &m.name))
        };
        form = form.section(
            format!("Configure {}", m.name),
            vec![
                choice_owned(id::MON_MODE, "Mode", modes, d.mode),
                text(id::MON_POS, "Position", &d.pos, "auto or x,y"),
                slider(id::MON_SCALE, "Scale", d.scale, 1.0, 3.0, 0.25, "x"),
                choice(id::MON_TRANSFORM, "Rotation", &TRANSFORMS, d.transform),
                toggle(id::MON_DISABLED, "Disabled", d.disabled),
                button(id::MON_APPLY, "Apply and save", "APPLY"),
            ],
        );
    }
    let gpu_note = format!(
        "Applies at the next login. Shell renderer now: {}. Apps in the list above run on the discrete GPU through PRIME offload when launched from eDEX.",
        app.gpu.adapter_info().unwrap_or_else(|| "unknown".into())
    );
    let form = form.section(
        "GPU",
        vec![
            choice_owned(
                id::GPU,
                "Shell/compositor GPU",
                GPU_LABELS.iter().map(|s| s.to_string()).collect(),
                index_of(&GPUS, &c.display.gpu),
            ),
            text(
                id::DGPU_APPS,
                "Run on discrete GPU (comma-separated app ids)",
                &c.display.dgpu_apps.join(", "),
                "steam, blender",
            ),
            note(0, &gpu_note),
        ],
    );
    form.section(
        "Night light",
        vec![
            toggle(id::NIGHT, "Night light (hyprsunset)", c.display.night_light),
            slider(
                id::NIGHT_TEMP,
                "Colour temperature",
                c.display.night_temp as f32,
                1000.0,
                6500.0,
                100.0,
                " K",
            ),
        ],
    )
}

/// The Mode choices of an output: Hyprland's keywords, then its modes.
fn monitor_modes(m: &hypr::MonitorInfo) -> Vec<String> {
    let mut modes = vec!["preferred".to_string(), "highrr".into(), "highres".into()];
    modes.extend(m.available_modes.iter().cloned());
    modes
}

fn saved_monitor<'a>(saved: &'a [settings::Monitor], name: &str) -> Option<&'a settings::Monitor> {
    saved.iter().find(|x| x.name == name)
}

/// What the Configure section edits for one output.
#[derive(Debug, PartialEq)]
struct MonDraft {
    mode: usize,
    pos: String,
    scale: f32,
    transform: usize,
    disabled: bool,
}

/// The draft for an output: its saved mode and position, its live scale, rotation and state.
fn monitor_draft(m: &hypr::MonitorInfo, saved: Option<&settings::Monitor>) -> MonDraft {
    MonDraft {
        mode: saved
            .and_then(|s| monitor_modes(m).iter().position(|x| *x == s.mode))
            .unwrap_or(0),
        pos: saved
            .map(|s| s.position.clone())
            .unwrap_or_else(|| format!("{},{}", m.x, m.y)),
        scale: if m.scale > 0.0 { m.scale } else { 1.0 },
        transform: m.transform.clamp(0, 7) as usize,
        disabled: m.disabled,
    }
}

/// A monitor position Hyprland accepts: `auto` (or `auto-right`, `auto-center-up`, …) or two
/// whole numbers as `x,y` / `XxY`. Empty means auto; anything else is refused instead of
/// writing a rule that breaks the generated config.
fn monitor_position(text: &str) -> Option<String> {
    let t = text.trim();
    if t.is_empty() {
        return Some("auto".into());
    }
    if t == "auto"
        || t.strip_prefix("auto-").is_some_and(|r| {
            !r.is_empty()
                && r.split('-')
                    .all(|w| matches!(w, "left" | "right" | "up" | "down" | "center"))
        })
    {
        return Some(t.to_string());
    }
    let (x, y) = t.split_once(',').or_else(|| t.split_once('x'))?;
    let (x, y) = (x.trim().parse::<i32>().ok()?, y.trim().parse::<i32>().ok()?);
    Some(format!("{x},{y}"))
}

/// Load the Configure draft for the selected output unless it already belongs to it (the
/// first output is selected before any click, and the list can change under the index).
fn ensure_monitor_draft(app: &mut App) {
    let Some(m) = app.sys.display.monitors.get(app.scratch.monitor) else {
        return;
    };
    if app.scratch.mon_loaded == m.name {
        return;
    }
    let d = monitor_draft(m, saved_monitor(&app.config.display.monitors, &m.name));
    let s = &mut app.scratch;
    s.mon_loaded = m.name.clone();
    s.mon_mode = d.mode;
    s.mon_pos = d.pos;
    s.mon_scale = d.scale;
    s.mon_transform = d.transform;
    s.mon_disabled = d.disabled;
}

/// The layout picker's entries and selection. A configured layout that is not in the list
/// (e.g. a "us,de" multi-layout) gets an extra last entry showing it, so the picker never
/// pretends the first layout is in use; picking that entry changes nothing.
fn layout_choices(layouts: &[system::input::LayoutInfo], current: &str) -> (Vec<String>, usize) {
    let mut options: Vec<String> = layouts
        .iter()
        .map(|l| format!("{} — {}", l.code, l.description))
        .collect();
    let sel = match layouts.iter().position(|l| l.code == current) {
        Some(i) => i,
        None => {
            options.push(if current.is_empty() {
                "(not set — Hyprland default)".to_string()
            } else {
                format!("custom: {current}")
            });
            options.len() - 1
        }
    };
    (options, sel)
}

fn input(app: &App) -> Form {
    let c = &app.config;
    let (layouts, sel) = if app.sys.layouts.is_empty() {
        (Vec::new(), 0)
    } else {
        layout_choices(&app.sys.layouts, &c.input.kb_layout)
    };
    Form::default()
        .section(
            "Keyboard",
            vec![
                if layouts.is_empty() {
                    text(id::KB_LAYOUT, "Layout", &c.input.kb_layout, "us")
                } else {
                    choice_owned(id::KB_LAYOUT, "Layout", layouts, sel)
                },
                text(
                    id::KB_VARIANT,
                    "Variant",
                    &c.input.kb_variant,
                    "e.g. dvorak",
                ),
                text(
                    id::KB_OPTIONS,
                    "Options",
                    &c.input.kb_options,
                    "e.g. caps:escape",
                ),
                slider(
                    id::REPEAT_RATE,
                    "Repeat rate",
                    c.input.repeat_rate as f32,
                    10.0,
                    100.0,
                    5.0,
                    "/s",
                ),
                slider(
                    id::REPEAT_DELAY,
                    "Repeat delay",
                    c.input.repeat_delay as f32,
                    100.0,
                    1000.0,
                    50.0,
                    " ms",
                ),
            ],
        )
        .section(
            "Pointer",
            vec![
                toggle(id::NATURAL, "Natural scrolling", c.input.natural_scroll),
                toggle(id::TAP, "Tap to click", c.input.tap_to_click),
                slider(
                    id::SENS,
                    "Sensitivity",
                    c.input.sensitivity,
                    -1.0,
                    1.0,
                    0.1,
                    "",
                ),
                choice_owned(
                    id::ACCEL,
                    "Acceleration",
                    ACCEL_LABELS.iter().map(|s| s.to_string()).collect(),
                    index_of(&ACCEL_PROFILES, &c.input.accel_profile),
                ),
            ],
        )
        .section(
            "Touchpad",
            vec![
                choice(
                    id::CLICK_METHOD,
                    "Click method (clickfinger: 2 fingers = right click; areas: corner)",
                    &CLICK_METHODS,
                    index_of(&CLICK_METHODS, &c.input.click_method),
                ),
                toggle(id::TAP_DRAG, "Tap and drag", c.input.tap_and_drag),
                toggle(id::DRAG_LOCK, "Drag lock", c.input.drag_lock),
                toggle(
                    id::DWT,
                    "Disable while typing",
                    c.input.disable_while_typing,
                ),
                toggle(
                    id::MIDDLE_EMU,
                    "Middle click (left + right together)",
                    c.input.middle_button_emulation,
                ),
                slider(
                    id::SCROLL_FACTOR,
                    "Scroll speed",
                    c.input.scroll_factor,
                    0.1,
                    3.0,
                    0.1,
                    "x",
                ),
                choice(
                    id::GESTURE_3,
                    "3-finger swipe (workspaces)",
                    &GESTURES_3,
                    index_of(&GESTURES_3, &c.input.gesture_3),
                ),
                choice(
                    id::GESTURE_4,
                    "4-finger swipe (special: scratchpad up/down)",
                    &GESTURES_4,
                    index_of(&GESTURES_4, &c.input.gesture_4),
                ),
                note(
                    0,
                    "Touchpad settings apply immediately (the eDEX Hyprland config is reloaded).",
                ),
            ],
        )
        .section("Wispr Flow", wispr_controls(app))
}

fn wispr_controls(app: &App) -> Vec<ui::form::Control> {
    let w = &app.config.wispr;
    if !settings::config::Wispr::installed() {
        return vec![note(
            0,
            "Wispr Flow is not installed. With it installed, eDEX shows its own bubble for Wispr's dictation and hides Wispr's floating box.",
        )];
    }
    vec![
        toggle(id::WISPR_ON, "Show eDEX's bubble for Wispr dictation", w.enabled),
        toggle(
            id::WISPR_CAPS,
            "Caps Lock never turns capitals on (for Wispr's Caps Lock hotkey)",
            w.caps_no_lock,
        ),
        toggle(
            id::WISPR_HIDE,
            "Hide Wispr's own floating box (eDEX shows a bubble instead)",
            w.hide_overlay,
        ),
        note(
            0,
            "Wispr keeps its own hotkey, recording and pasting (set them in Wispr). Pasting needs wtype. Hyprland keeps Caps Lock per keyboard, so Wispr can't undo it after a push-to-talk dictation; with the Caps Lock option the key still works as Wispr's hotkey but never latches.",
        ),
    ]
}

fn audio(app: &App) -> Form {
    let a = &app.sys.audio;
    // Without PipeWire the volume and mute values are placeholders: show them greyed out.
    let live = |c: ui::form::Control| if a.available { c } else { c.disabled() };
    let sinks = a
        .sinks
        .iter()
        .map(|d| {
            item(
                d.name.clone(),
                String::new(),
                d.default,
                if d.default { Some("IN USE") } else { None },
            )
        })
        .collect();
    let sources = a
        .sources
        .iter()
        .map(|d| {
            item(
                d.name.clone(),
                String::new(),
                d.default,
                if d.default { Some("IN USE") } else { None },
            )
        })
        .collect();
    Form::default()
        .section(
            "Output",
            vec![
                live(slider(
                    id::VOLUME,
                    "Volume",
                    a.volume as f32,
                    0.0,
                    150.0,
                    5.0,
                    "%",
                )),
                live(toggle(id::MUTE, "Mute", a.muted)),
                list(
                    id::SINKS,
                    "Output devices",
                    sinks,
                    Some("USE"),
                    if a.available {
                        "no sinks"
                    } else {
                        "PipeWire not running"
                    },
                ),
            ],
        )
        .section(
            "Input",
            vec![
                live(toggle(id::MIC_MUTE, "Mute microphone", a.mic_muted)),
                list(
                    id::SOURCES,
                    "Input devices",
                    sources,
                    Some("USE"),
                    if a.available {
                        "no sources"
                    } else {
                        "PipeWire not running"
                    },
                ),
                button(id::MIXER, "Advanced", "OPEN MIXER"),
            ],
        )
}

fn network(app: &App) -> Form {
    let n = &app.sys.network;
    let s = &app.scratch;
    let nets = n
        .networks
        .iter()
        .map(|w| {
            let mut it = item(
                w.ssid.clone(),
                format!(
                    "{} {}%  {}",
                    signal_bars(w.signal),
                    w.signal,
                    if w.security.is_empty() || w.security == "--" {
                        "open"
                    } else {
                        &w.security
                    }
                ),
                w.in_use,
                None,
            );
            it.action = Some(if w.in_use { "DISCONNECT" } else { "CONNECT" }.into());
            it
        })
        .collect();
    let conns = user_connections(app)
        .into_iter()
        .map(|c| {
            let mut it = item(
                c.name.clone(),
                format!(
                    "{}{}",
                    connection_kind(&c.kind),
                    if c.device.is_empty() {
                        String::new()
                    } else {
                        format!(" · {}", c.device)
                    }
                ),
                c.active,
                None,
            );
            it.action = Some(if c.active { "DISCONNECT" } else { "CONNECT" }.into());
            it
        })
        .collect();
    let picked = user_connections(app)
        .get(app.state.settings.form_state.list_cursor(id::CONNECTIONS))
        .map(|c| c.name.clone());
    Form::default()
        .section(
            "Wi-Fi",
            vec![
                toggle(id::WIFI, "Wi-Fi", n.wifi_enabled),
                toggle(
                    id::AIRPLANE,
                    "Airplane mode",
                    !n.wifi_enabled && !n.available,
                ),
                button(id::RESCAN, "Networks", "RESCAN"),
                list(
                    id::NETWORKS,
                    "Available networks",
                    nets,
                    None,
                    if n.wifi_hardware {
                        "no networks found"
                    } else {
                        "no Wi-Fi hardware"
                    },
                ),
                secret(
                    id::PASSWORD,
                    "Password for new networks",
                    &s.wifi_password,
                    "leave empty for saved/open networks",
                ),
                text(
                    id::HIDDEN_SSID,
                    "Hidden network name",
                    &s.hidden_ssid,
                    "SSID of a network that does not broadcast it",
                ),
                button(
                    id::HIDDEN_JOIN,
                    "Join hidden network (uses the password above)",
                    "JOIN",
                ),
            ],
        )
        .section(
            "Connections",
            vec![
                info(
                    0,
                    "Connectivity",
                    format!(
                        "{}{}",
                        n.connectivity,
                        if n.ethernet_connected {
                            " (ethernet)"
                        } else {
                            ""
                        }
                    ),
                ),
                list(
                    id::CONNECTIONS,
                    "Saved connections (click one to highlight it)",
                    conns,
                    None,
                    "no connections",
                ),
            ]
            .into_iter()
            .chain(picked.map(|name| button(id::CONN_DELETE, &format!("Forget {name}"), "DELETE")))
            .collect(),
        )
        .section(
            "VPN",
            vec![
                text(
                    id::VPN_PATH,
                    "Import file",
                    &s.vpn_path,
                    "/path/to/config.ovpn or .conf",
                ),
                button(id::VPN_IMPORT, "Import OpenVPN / WireGuard", "IMPORT"),
                note(
                    0,
                    "Imported VPNs are managed from the Privacy panel (SUPER+P).",
                ),
            ],
        )
}

/// The SSID and password to join a hidden network with, or why they cannot be used. The name
/// is kept as typed (SSIDs may start or end with spaces); 802.11 allows at most 32 bytes, and
/// a WPA passphrase at most 63 characters (64 as a hex key).
fn hidden_network(ssid: &str, password: &str) -> Result<(String, Option<String>), &'static str> {
    if ssid.trim().is_empty() {
        return Err("type the hidden network's name first");
    }
    if ssid.len() > 32 {
        return Err("a Wi-Fi network name is at most 32 bytes");
    }
    if password.chars().count() > 64 {
        return Err("a Wi-Fi password is at most 64 characters");
    }
    let pw = (!password.is_empty()).then(|| password.to_string());
    Ok((ssid.to_string(), pw))
}

/// Saved connections a person manages: no loopback, bridges (Docker), virtual or tunnel
/// devices that other software owns (Tailscale, libvirt, …).
fn user_connections(app: &App) -> Vec<&system::network::Connection> {
    app.sys
        .network
        .connections
        .iter()
        .filter(|c| {
            !matches!(
                c.kind.as_str(),
                "loopback" | "bridge" | "tun" | "veth" | "dummy" | "macvlan" | "vlan"
            )
        })
        .collect()
}

fn connection_kind(kind: &str) -> &str {
    match kind {
        "802-3-ethernet" | "ethernet" => "wired",
        "802-11-wireless" | "wifi" => "wifi",
        "wireguard" => "WireGuard",
        "vpn" => "VPN",
        "gsm" => "mobile",
        other => other,
    }
}

/// Signal strength as four bars.
pub(crate) fn signal_bars(signal: u8) -> &'static str {
    match signal {
        75.. => "▂▄▆█",
        50.. => "▂▄▆_",
        25.. => "▂▄__",
        _ => "▂___",
    }
}

/// How long "Make discoverable" keeps the laptop visible.
const BT_VISIBLE_SECS: u32 = 180;

fn bt_item(d: &system::bluetooth::BtDevice) -> ui::form::ListItem {
    let state = if d.connected { "connected  " } else { "" };
    let mut it = item(
        d.name.clone(),
        format!(
            "{state}{}{}",
            d.mac,
            d.battery.map(|p| format!("  {p}%")).unwrap_or_default()
        ),
        d.connected,
        None,
    );
    it.action = Some(
        if d.connected {
            "DISCONNECT"
        } else if d.paired {
            "CONNECT"
        } else {
            "PAIR"
        }
        .into(),
    );
    it
}

fn bluetooth(app: &App) -> Form {
    let b = &app.sys.bluetooth;
    let mut form = Form::default();
    // A device asking to pair: the code shown here must match the one on the device.
    if let Some((p, at)) = &app.scratch.bt_prompt {
        if at.elapsed() < std::time::Duration::from_secs(28) && !p.is_closed() {
            let mut v = vec![info(0, "Device", p.name.clone())];
            if let Some(code) = p.code {
                v.push(info(
                    0,
                    "Code",
                    format!("{:03} {:03}", code / 1000, code % 1000),
                ));
                v.push(note(0, "Check that the device shows the same code."));
            }
            v.push(button(id::BT_CONFIRM, "Pair with this device", "CONFIRM"));
            v.push(button(id::BT_REJECT, "Don't pair", "REJECT"));
            form = form.section("Pairing request", v);
        }
    }
    let visible = match app.scratch.bt_visible_until {
        Some(t) if b.discoverable => Some(
            t.saturating_duration_since(std::time::Instant::now())
                .as_secs(),
        ),
        _ if b.discoverable => Some(0),
        _ => None,
    };
    let mut adapter = vec![
        info(
            0,
            "Adapter",
            if b.available {
                b.adapter_name.clone()
            } else {
                "none".into()
            },
        ),
        toggle(id::BT_POWER, "Bluetooth", b.powered),
    ];
    if b.powered {
        match visible {
            Some(left) => {
                let text = if left > 0 {
                    format!(
                        "visible to nearby devices: {}:{:02} left",
                        left / 60,
                        left % 60
                    )
                } else {
                    "visible to nearby devices".into()
                };
                adapter.push(info(0, "Discoverable", text));
                adapter.push(button(id::BT_VISIBLE, "Hide from nearby devices", "STOP"));
            }
            None => adapter.push(button(
                id::BT_VISIBLE,
                "Let a phone or headset find this computer (3 minutes)",
                "MAKE DISCOVERABLE",
            )),
        }
        adapter.push(toggle(
            id::BT_SCAN,
            "Search for nearby devices",
            b.discovering,
        ));
    }
    let paired: Vec<_> = b.devices.iter().filter(|d| d.paired).map(bt_item).collect();
    let nearby: Vec<_> = b
        .devices
        .iter()
        .filter(|d| !d.paired)
        .map(bt_item)
        .collect();
    let mut dev_controls = vec![list(
        id::BT_DEVICES,
        "Paired devices",
        paired,
        None,
        if b.powered {
            "none yet"
        } else {
            "Bluetooth is off"
        },
    )];
    if b.devices.iter().any(|d| d.paired) {
        dev_controls.push(button(
            id::BT_REMOVE,
            "Forget the highlighted device",
            "REMOVE",
        ));
    }
    if b.powered {
        dev_controls.push(list(
            id::BT_NEARBY,
            "Nearby",
            nearby,
            None,
            if b.discovering {
                "searching…"
            } else {
                "turn on Search to find devices"
            },
        ));
    }
    form.section("Adapter", adapter)
        .section("Devices", dev_controls)
        .section("eDEX Link (phone)", link_controls(app))
}

/// The agent asks: show the request on the Bluetooth page and notify.
pub fn bt_prompt(
    app: &mut App,
    platform: &mut platform::Platform<crate::events::AppEvent>,
    p: crate::bt_agent::Prompt,
) {
    let body = match p.code {
        Some(c) => format!(
            "{} wants to pair. Code {:03} {:03}: confirm in Settings → Bluetooth.",
            p.name,
            c / 1000,
            c % 1000
        ),
        None => format!("{} wants to pair: confirm in Settings → Bluetooth.", p.name),
    };
    app.scratch.bt_prompt = Some((p, std::time::Instant::now()));
    crate::status::push_local_notification(app, platform, "Bluetooth pairing", &body);
    app.open_overlay(platform, ui::state::OverlayKind::Settings);
    select_tab(app, TAB_BLUETOOTH);
}

/// Once a second: the discoverable countdown and an unanswered pairing request.
pub fn bt_tick(app: &mut App) {
    let counting = app.sys.bluetooth.discoverable && app.scratch.bt_visible_until.is_some();
    let expired = app.scratch.bt_prompt.as_ref().is_some_and(|(p, at)| {
        // Cancelled by the other device, or out of time.
        p.is_closed() || at.elapsed() >= std::time::Duration::from_secs(28)
    });
    if expired {
        app.scratch.bt_prompt = None;
    }
    if app
        .scratch
        .bt_visible_until
        .is_some_and(|t| std::time::Instant::now() >= t)
    {
        app.scratch.bt_visible_until = None;
        app.system.send(SysRequest::BluetoothQuery);
    }
    if (counting || expired)
        && app.forms_shown() == Some(crate::forms::Which::Settings)
        && app.state.settings.active == TAB_BLUETOOTH
    {
        rebuild(app);
    }
}

fn link_controls(app: &App) -> Vec<ui::form::Control> {
    let l = &app.state.link;
    let mut v = vec![toggle(
        id::LINK_ON,
        "Connect a phone with eDEX Link",
        app.config.link.enabled,
    )];
    if app.config.link.enabled {
        let state = match (&l.paired, &l.link, l.daemon) {
            (_, _, false) => "starting…".to_string(),
            (None, _, true) => {
                "no phone paired: add the PHONE panel (+) and press PAIR".to_string()
            }
            (Some(n), None, true) => format!("{n}: offline"),
            (Some(n), Some(k), true) => format!("{n}: connected ({k})"),
        };
        v.push(info(0, "Phone", state));
        if l.daemon {
            // Always offered: a phone that unpaired on its side needs a fresh pairing, which
            // replaces the old one here.
            v.push(button(
                id::LINK_PAIR,
                if l.paired.is_some() {
                    "Pair again (if the phone says it isn't paired)"
                } else {
                    "Pair a phone"
                },
                "PAIR",
            ));
        }
        if let Some(uri) = &l.pairing_uri {
            v.push(info(
                0,
                "Pairing link (QR in the PHONE panel and the Link app)",
                uri.clone(),
            ));
            v.push(button(
                id::LINK_COPY_URI,
                "Copy the pairing link to paste on the phone",
                "COPY",
            ));
        }
        if l.daemon && l.paired.is_some() {
            v.push(button(id::LINK_UNPAIR, "Forget this phone", "UNPAIR"));
        }
        let c = &app.config.link;
        v.push(text(
            id::LINK_DIR,
            "Files from the phone go to",
            &c.download_dir,
            "~/Downloads/eDEX Link",
        ));
        v.push(toggle(
            id::LINK_CLIP,
            "Send the clipboard to the phone automatically",
            c.clipboard_auto,
        ));
        v.push(toggle(
            id::LINK_CALL,
            "Pause media while the phone rings",
            c.call_pause_media,
        ));
        v.push(toggle(
            id::LINK_LOWBAT,
            "Say when the phone's battery is low",
            c.low_battery_toast,
        ));
        v.push(text(
            id::LINK_BLOCKED,
            "Hide notifications from",
            &c.notif_blocked_apps.join(", "),
            "apps, e.g. com.whatsapp, Gmail",
        ));
        v.push(toggle(id::LINK_ADV, "Advanced", app.scratch.link_advanced));
        if app.scratch.link_advanced {
            v.push(text(
                id::LINK_PORT,
                "Port (Wi-Fi and Tailscale)",
                &c.port.to_string(),
                "47820",
            ));
            v.push(toggle(
                id::LINK_NO_LAN,
                "Never use Wi-Fi (same network)",
                c.disable_lan,
            ));
            v.push(toggle(id::LINK_NO_BT, "Never use Bluetooth", c.disable_bt));
            v.push(toggle(
                id::LINK_NO_P2P,
                "Never use Wi-Fi Direct / hotspot",
                c.disable_p2p,
            ));
            v.push(toggle(
                id::LINK_NO_TAILNET,
                "Never use Tailscale",
                c.disable_tailnet,
            ));
            v.push(toggle(
                id::LINK_NO_RELAY,
                "Never use the eDEX relay",
                c.disable_relay,
            ));
            v.push(note(
                0,
                "Changes here restart the eDEX Link daemon. With every link off, the phone can't connect.",
            ));
        }
    }
    v.push(note(
        0,
        "Texts (Google Messages), notifications, files, clipboard, ring, with the eDEX Launcher on the phone. Works on the same Wi-Fi, over Bluetooth, Tailscale, or the eDEX relay (end-to-end encrypted).",
    ));
    v
}

const CLICK_METHODS: [&str; 2] = ["clickfinger", "areas"];
const ACCEL_PROFILES: [&str; 3] = ["", "adaptive", "flat"];
const ACCEL_LABELS: [&str; 3] = ["default", "adaptive", "flat"];
const GESTURES_3: [&str; 2] = ["workspace", "off"];
const GESTURES_4: [&str; 3] = ["special", "workspace", "off"];
const GPUS: [&str; 3] = ["auto", "igpu", "dgpu"];
const GPU_LABELS: [&str; 3] = [
    "auto (integrated first)",
    "integrated (AMD/Intel)",
    "discrete (NVIDIA)",
];
const GSETTINGS: [&str; 3] = ["auto", "on", "off"];

const LID: [&str; 5] = ["suspend", "ignore", "lock", "poweroff", "hibernate"];

fn power(app: &App) -> Form {
    let c = &app.config;
    let p = &app.sys.power;
    let b = &app.sys.brightness;
    let profiles: Vec<String> = p.profiles.clone();
    let psel = profiles.iter().position(|x| *x == p.profile).unwrap_or(0);
    let battery = if p.battery_present {
        format!(
            "{:.0}% {}{}",
            p.battery_percent,
            p.battery_state,
            if p.time_to_empty_secs > 0 {
                format!(", {} min left", p.time_to_empty_secs / 60)
            } else {
                String::new()
            }
        )
    } else {
        "no battery".into()
    };
    let mut ctrls = vec![info(id::BATTERY, "Battery", battery)];
    if b.available {
        ctrls.push(slider(
            id::BRIGHTNESS,
            "Brightness",
            b.percent as f32,
            1.0,
            100.0,
            5.0,
            "%",
        ));
    }
    ctrls.push(choice_owned(id::PROFILE, "Power profile", profiles, psel));
    Form::default().section("Power", ctrls).section(
        "Idle",
        vec![
            slider(
                id::DIM,
                &format!("Dim screen after ({})", secs(c.power.dim_after)),
                c.power.dim_after as f32,
                0.0,
                3600.0,
                30.0,
                " s",
            ),
            slider(
                id::LOCK,
                &format!("Lock after ({})", secs(c.power.lock_after)),
                c.power.lock_after as f32,
                0.0,
                3600.0,
                30.0,
                " s",
            ),
            slider(
                id::DPMS,
                &format!("Screen off after ({})", secs(c.power.dpms_after)),
                c.power.dpms_after as f32,
                0.0,
                3600.0,
                30.0,
                " s",
            ),
            slider(
                id::SUSPEND,
                &format!("Suspend after ({})", secs(c.power.suspend_after)),
                c.power.suspend_after as f32,
                0.0,
                7200.0,
                60.0,
                " s",
            ),
            toggle(id::LOCK_SLEEP, "Lock before sleep", c.power.lock_on_sleep),
            choice(
                id::LID,
                "Lid close action",
                &LID,
                index_of(&LID, &c.power.lid_close),
            ),
        ],
    )
}

fn security(app: &App) -> Form {
    let f = &app.sys.fprint;
    let fp = if f.available {
        let enrolled = f
            .enrolled
            .iter()
            .map(|e| item(finger_label(e), "", false, None))
            .collect();
        let fingers: Vec<String> = system::fprint::FINGERS
            .iter()
            .map(|n| finger_label(n))
            .collect();
        let mut fp = vec![
            info(id::FP_DEVICE, "Reader", f.device.clone()),
            list(
                id::FP_ENROLLED,
                "Enrolled fingers",
                enrolled,
                None,
                "none yet",
            ),
            choice_owned(
                id::FP_FINGER,
                "Finger to enrol",
                fingers,
                app.scratch.finger,
            ),
            button(
                id::FP_ENROLL,
                "Enrol the chosen finger (touch the reader repeatedly)",
                "ENROL",
            ),
            button(id::FP_DELETE, "Remove all fingerprints", "DELETE"),
            toggle(
                id::FP_LOGIN,
                "Allow fingerprint at login/lock",
                app.config.privacy.fingerprint_login,
            ),
        ];
        if let Some(p) = &app.sys.fprint_progress {
            fp.insert(4, info(id::FP_PROGRESS, "Enrolment", p.clone()));
        }
        fp
    } else {
        vec![
            info(id::FP_DEVICE, "Reader", "none found"),
            note(
                0,
                "Fingerprint login needs a supported reader and the fprintd service. Enrolment appears here once one is detected.",
            ),
        ]
    };
    let keyring = app.sysmon.process_running("gnome-keyring-d");
    Form::default()
        .section("Screen lock", vec![
            button(id::LOCK_NOW, "hyprlock", "LOCK NOW"),
            note(0, "Lock timing lives under Power → Idle; the lock screen uses the eDEX theme from /usr/share/edex-de/hypr/hyprlock.conf."),
        ])
        .section("Fingerprint", fp)
        .section("System", vec![
            info(id::FIREWALL, "Firewall (nftables)", if app.sys.privacy.firewall_active { "active" } else { "inactive" }),
            info(id::KEYRING, "Keyring daemon", if keyring { "running" } else { "not running" }),
        ])
}

fn users(app: &App) -> Form {
    let s = &app.scratch;
    let cur = app.state.settings.form_state.list_cursor(id::USERS);
    let items = app
        .sys
        .users
        .iter()
        .enumerate()
        .map(|(i, u)| {
            item(
                u.name.clone(),
                format!(
                    "{}  uid {}{}",
                    u.real_name,
                    u.uid,
                    if u.locked { "  (locked)" } else { "" }
                ),
                i == cur,
                if u.admin { Some("admin") } else { None },
            )
        })
        .collect();
    let selected = app.sys.users.get(cur);
    Form::default()
        .section(
            "Accounts",
            vec![list(id::USERS, "Users", items, None, "no users")],
        )
        .section(
            format!("Edit {}", selected.map(|u| u.name.as_str()).unwrap_or("-")),
            vec![
                text(
                    id::REAL_NAME,
                    "Full name",
                    &selected.map(|u| full_name_draft(s, u)).unwrap_or_default(),
                    selected.map(|u| u.real_name.as_str()).unwrap_or(""),
                ),
                button(id::SET_NAME, "Save the full name", "SAVE"),
                button(id::PASSWD, "Password (opens in a terminal tab)", "CHANGE"),
                lock_button(app, selected),
            ],
        )
}

/// The full name to show and save for `user`: what was typed for that account, else its current
/// name. The draft used to be shared by all accounts, so SAVE right after opening the page (or
/// after another account was picked earlier) wrote an empty or another person's name.
fn full_name_draft(s: &SettingsScratch, user: &system::users::UserInfo) -> String {
    if s.real_name_user == user.name {
        s.real_name.clone()
    } else {
        user.real_name.clone()
    }
}

fn lock_button(app: &App, selected: Option<&system::users::UserInfo>) -> ui::form::Control {
    let own = selected.is_some_and(|u| u.name == app.state.username);
    let locked = selected.is_some_and(|u| u.locked);
    if own {
        return button(
            id::LOCK_USER,
            "You can't lock your own account (you would be shut out)",
            "LOCK",
        )
        .disabled();
    }
    if locked {
        button(
            id::LOCK_USER,
            "Account is locked: unlock to allow logins",
            "UNLOCK",
        )
    } else {
        button(id::LOCK_USER, "Lock account (blocks logins)", "LOCK")
    }
}

/// "left-index-finger" -> "left index", "right-thumb" -> "right thumb".
pub(crate) fn finger_label(name: &str) -> String {
    name.trim_end_matches("-finger").replace('-', " ")
}

const POSITIONS: [&str; 4] = ["top-right", "top-left", "bottom-right", "bottom-left"];

fn notifications(app: &App) -> Form {
    let c = &app.config.notifications;
    Form::default()
        .section(
            "Behaviour",
            vec![
                toggle(id::DND, "Do not disturb", c.dnd),
                slider(
                    id::TIMEOUT,
                    "Default timeout",
                    c.timeout_ms as f32,
                    1000.0,
                    30000.0,
                    500.0,
                    " ms",
                ),
                choice(
                    id::POSITION,
                    "Position",
                    &POSITIONS,
                    index_of(&POSITIONS, &c.position),
                ),
                slider(
                    id::MAX_VISIBLE,
                    "Max visible toasts",
                    c.max_visible as f32,
                    1.0,
                    10.0,
                    1.0,
                    "",
                ),
                text(
                    id::MUTED,
                    "Muted apps (comma separated)",
                    &c.muted_apps.join(", "),
                    "e.g. Discord, Spotify",
                ),
            ],
        )
        .section(
            "Actions",
            vec![
                button(id::TEST, "Send a test notification", "TEST"),
                button(id::CLEAR, "Clear history", "CLEAR"),
                info(
                    0,
                    "Server",
                    if app.notif_server.as_ref().is_some_and(|s| s.is_owner()) {
                        "edex-de owns org.freedesktop.Notifications"
                    } else {
                        "another notification daemon is running"
                    },
                ),
            ],
        )
}

fn services(app: &App) -> Form {
    let s = &app.scratch;
    let st = if s.services_user {
        &app.sys.services_user
    } else {
        &app.sys.services_system
    };
    let filter = s.service_filter.to_lowercase();
    let cur = app.state.settings.form_state.list_cursor(id::UNITS);
    let units: Vec<&system::services::UnitInfo> = st
        .units
        .iter()
        .filter(|u| {
            filter.is_empty()
                || u.name.to_lowercase().contains(&filter)
                || u.description.to_lowercase().contains(&filter)
        })
        .take(200)
        .collect();
    let items = units
        .iter()
        .enumerate()
        .map(|(i, u)| {
            let mut it = item(
                u.name.trim_end_matches(".service").to_string(),
                format!(
                    "{}{}  {}",
                    u.active,
                    if u.enabled.is_empty() {
                        String::new()
                    } else {
                        format!(", {}", u.enabled)
                    },
                    u.description
                ),
                i == cur,
                None,
            );
            it.action = Some(
                if u.active == "active" {
                    "STOP"
                } else {
                    "START"
                }
                .into(),
            );
            it
        })
        .collect();
    let picked = units
        .get(cur)
        .map(|u| u.name.trim_end_matches(".service").to_string());
    let target = picked.as_deref().unwrap_or("the highlighted unit");
    let mut unit_buttons = vec![
        button(id::ENABLE, &format!("Start {target} at boot"), "ENABLE"),
        button(
            id::DISABLE,
            &format!("Don't start {target} at boot"),
            "DISABLE",
        ),
        button(id::RESTART, &format!("Restart {target}"), "RESTART"),
    ];
    if picked.is_none() {
        unit_buttons = unit_buttons.into_iter().map(|b| b.disabled()).collect();
    }
    Form::default()
        .section(
            "systemd",
            vec![
                choice(
                    id::SCOPE,
                    "Scope",
                    &["system", "user"],
                    if s.services_user { 1 } else { 0 },
                ),
                text(id::FILTER, "Filter", &s.service_filter, "type to filter"),
            ],
        )
        .section("Highlighted unit", unit_buttons)
        .section(
            "Units",
            vec![list(
                id::UNITS,
                "Click a unit to highlight it; START/STOP acts right away",
                items,
                None,
                "no units match",
            )],
        )
}

const LAYOUTS: [&str; 3] = ["dwindle", "master", "scrolling"];

/// What a bind does, readably: its description, else the dispatcher without Hyprland's Lua
/// wrapper ("HL.Dispatcher(exec_cmd) 12" → "exec_cmd"; the number is an internal handle).
pub(crate) fn bind_action(description: &str, dispatcher: &str, arg: &str) -> String {
    if !description.trim().is_empty() {
        return description.trim().to_string();
    }
    let name = dispatcher
        .trim()
        .strip_prefix("HL.Dispatcher(")
        .and_then(|d| d.strip_suffix(')'))
        .unwrap_or(dispatcher.trim());
    let arg = arg.trim();
    if arg.is_empty() || arg.bytes().all(|b| b.is_ascii_digit()) {
        name.replace('_', " ")
    } else {
        format!("{} {arg}", name.replace('_', " "))
    }
}

fn wm(app: &App) -> Form {
    let c = &app.config.wm;
    let binds = app
        .hypr
        .as_ref()
        .and_then(|h| h.binds().ok())
        .map(|b| {
            let mut lines: Vec<String> = b
                .iter()
                .filter(|x| !x.description.is_empty() || !x.dispatcher.is_empty())
                .take(80)
                .map(|x| {
                    format!(
                        "{}{}  →  {}",
                        modmask_name(x.modmask),
                        x.key,
                        bind_action(&x.description, &x.dispatcher, &x.arg)
                    )
                })
                .collect();
            if lines.is_empty() {
                lines.push("no binds reported".into());
            }
            lines.join("\n")
        })
        .unwrap_or_else(|| "Hyprland not connected".into());
    Form::default()
        .section(
            "Tiling",
            vec![
                slider(
                    id::GAPS_IN,
                    "Inner gaps",
                    c.gaps_in as f32,
                    0.0,
                    64.0,
                    1.0,
                    " px",
                ),
                slider(
                    id::GAPS_OUT,
                    "Outer gaps",
                    c.gaps_out as f32,
                    0.0,
                    128.0,
                    1.0,
                    " px",
                ),
                slider(
                    id::BORDER,
                    "Border width",
                    c.border as f32,
                    0.0,
                    10.0,
                    1.0,
                    " px",
                ),
                slider(
                    id::ROUNDING,
                    "Corner rounding",
                    c.rounding as f32,
                    0.0,
                    30.0,
                    1.0,
                    " px",
                ),
                choice(
                    id::LAYOUT,
                    "Layout",
                    &LAYOUTS,
                    index_of(&LAYOUTS, &c.layout),
                ),
                slider(
                    id::WORKSPACES,
                    "Workspaces",
                    c.workspaces as f32,
                    1.0,
                    10.0,
                    1.0,
                    "",
                ),
                toggle(id::WM_ANIM, "Window animations", c.animations),
                toggle(id::BLUR, "Blur", c.blur),
                button(
                    id::RELOAD,
                    "Regenerate and reload Hyprland config",
                    "RELOAD",
                ),
            ],
        )
        .section("Key bindings", vec![note(id::BINDS, &binds)])
}

pub(crate) fn modmask_name(mask: u32) -> String {
    let mut parts = Vec::new();
    if mask & 64 != 0 {
        parts.push("SUPER");
    }
    if mask & 4 != 0 {
        parts.push("CTRL");
    }
    if mask & 8 != 0 {
        parts.push("ALT");
    }
    if mask & 1 != 0 {
        parts.push("SHIFT");
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("{}+", parts.join("+"))
    }
}

const CURSORS: [&str; 3] = ["block", "underline", "beam"];
const BELLS: [&str; 3] = ["visual", "audible", "none"];

fn terminal(app: &App) -> Form {
    let c = &app.config.terminal;
    Form::default().section(
        "Terminal",
        vec![
            text(
                id::SHELL,
                "Shell (empty = login shell)",
                &c.shell,
                "/usr/bin/fish",
            ),
            slider(
                id::SCROLLBACK,
                "Scrollback lines",
                c.scrollback as f32,
                100.0,
                200000.0,
                1000.0,
                "",
            ),
            slider(
                id::TERM_FONT,
                "Font size",
                c.font_size,
                8.0,
                32.0,
                1.0,
                " px",
            ),
            choice(
                id::CURSOR,
                "Cursor",
                &CURSORS,
                index_of(&CURSORS, &c.cursor),
            ),
            toggle(id::BLINK, "Cursor blink", c.cursor_blink),
            choice(id::BELL, "Bell", &BELLS, index_of(&BELLS, &c.bell)),
            toggle(
                id::OSC52,
                "Allow programs to read the clipboard (OSC 52)",
                c.osc52_read,
            ),
        ],
    )
}

fn updates(app: &App) -> Vec<ui::form::Control> {
    let u = &app.updates;
    let running = crate::updater::running();
    let latest = if u.checking {
        "checking…".to_string()
    } else if let Some(e) = &u.error {
        format!("unknown ({e})")
    } else {
        u.latest.clone().unwrap_or_else(|| "not checked yet".into())
    };
    let mut v = vec![
        info(0, "Running", running.to_string()),
        info(0, "Latest on the AUR", latest),
        toggle(
            id::UPD_AUTO,
            "Check for updates automatically (every 6 hours; installing always asks)",
            app.config.updates.auto_check,
        ),
        button(id::UPD_CHECK, "Check now", "CHECK NOW"),
    ];
    let have = u.installed.as_deref().unwrap_or(running);
    if let Some(l) = u
        .latest
        .as_deref()
        .filter(|l| crate::updater::newer(l, have))
    {
        v.push(match crate::updater::helper() {
            Some(h) => button(
                id::UPD_INSTALL,
                &format!("Install {l} with {h} (opens a terminal tab; it asks for your password)"),
                "UPDATE",
            ),
            None => note(0, "Install paru or yay to update from eDEX."),
        });
    }
    if let Some(i) = &u.installed {
        v.push(button(
            id::UPD_RESTART,
            &format!("{i} is installed. Restart eDEX to use it (closes eDEX's terminal tabs)"),
            "RESTART EDEX",
        ));
    }
    v
}

fn about(app: &App) -> Form {
    let a = &app.sys.about;
    let up = a.uptime_secs;
    Form::default().section("Updates", updates(app)).section(
        "About this system",
        vec![
            info(0, "OS", format!("{} {}", a.os_name, a.os_version)),
            info(0, "Kernel", a.kernel.clone()),
            info(0, "Hostname", a.hostname.clone()),
            info(0, "CPU", a.cpu.clone()),
            info(0, "GPU", a.gpu.clone()),
            info(
                0,
                "Memory",
                format!("{:.1} GiB", a.ram_total_kb as f64 / 1_048_576.0),
            ),
            info(0, "Hyprland", a.hyprland_version.clone()),
            info(0, "eDEX-DE", a.edex_version.clone()),
            info(
                0,
                "Uptime",
                format!(
                    "{}d {:02}h {:02}m",
                    up / 86400,
                    (up % 86400) / 3600,
                    (up % 3600) / 60
                ),
            ),
        ],
    )
}

// ─── Changes ────────────────────────────────────────────────────────────────

fn f_u32(c: &Change) -> Option<u32> {
    if let Change::Slider(v) = c {
        Some(v.round() as u32)
    } else {
        None
    }
}
fn f_bool(c: &Change) -> Option<bool> {
    if let Change::Toggle(v) = c {
        Some(*v)
    } else {
        None
    }
}
fn f_idx(c: &Change) -> Option<usize> {
    if let Change::Choice(i) = c {
        Some(*i)
    } else {
        None
    }
}
fn f_text(c: &Change) -> Option<String> {
    if let Change::Text(t) = c {
        Some(t.clone())
    } else {
        None
    }
}

fn set_service_filter(app: &mut App, t: String) {
    if t != app.scratch.service_filter {
        // The old highlight is an index into the old matches.
        app.state.settings.form_state.set_list_cursor(id::UNITS, 0);
    }
    app.scratch.service_filter = t;
}

/// Text fields that apply with every keystroke instead of on Enter (the Services filter says
/// "type to filter"). Returns whether `id` is one of them.
pub fn live_text(app: &mut App, id: u32, value: &str) -> bool {
    match id {
        id::FILTER => {
            set_service_filter(app, value.to_string());
            true
        }
        _ => false,
    }
}

pub fn on_change(app: &mut App, platform: &mut Platform<AppEvent>, id: u32, ch: Change) {
    match (id, &ch) {
        (id::WISPR_ON, Change::Toggle(v)) => {
            app.config.wispr.enabled = *v;
            app.commit_config(platform, true);
            if *v {
                crate::wispr::start(app);
            }
            rebuild(app);
            return;
        }
        (id::LINK_ON, Change::Toggle(v)) => {
            app.config.link.enabled = *v;
            app.commit_config(platform, false);
            crate::link::set_enabled(app, *v);
            rebuild(app);
            return;
        }
        (id::LINK_PAIR, _) => {
            crate::link::click(app, platform, ui::hit::LinkAction::Pair);
            rebuild(app);
            return;
        }
        (id::LINK_UNPAIR, _) => {
            crate::link::click(app, platform, ui::hit::LinkAction::Unpair);
            rebuild(app);
            return;
        }
        (id::LINK_COPY_URI, _) => {
            crate::link::click(app, platform, ui::hit::LinkAction::CopyPairUri);
            return;
        }
        (id::LINK_ADV, Change::Toggle(v)) => {
            app.scratch.link_advanced = *v;
            rebuild(app);
            return;
        }
        (
            id::LINK_DIR
            | id::LINK_CLIP
            | id::LINK_CALL
            | id::LINK_LOWBAT
            | id::LINK_BLOCKED
            | id::LINK_PORT
            | id::LINK_NO_LAN
            | id::LINK_NO_BT
            | id::LINK_NO_P2P
            | id::LINK_NO_TAILNET
            | id::LINK_NO_RELAY,
            _,
        ) => {
            let l = &mut app.config.link;
            match (id, &ch) {
                (id::LINK_DIR, Change::Text(t)) => l.download_dir = t.trim().to_string(),
                (id::LINK_BLOCKED, Change::Text(t)) => {
                    l.notif_blocked_apps = t
                        .split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect()
                }
                (id::LINK_PORT, Change::Text(t)) => {
                    if let Ok(p) = t.trim().parse::<u16>() {
                        l.port = p;
                    }
                }
                (id::LINK_CLIP, Change::Toggle(v)) => l.clipboard_auto = *v,
                (id::LINK_CALL, Change::Toggle(v)) => l.call_pause_media = *v,
                (id::LINK_LOWBAT, Change::Toggle(v)) => l.low_battery_toast = *v,
                (id::LINK_NO_LAN, Change::Toggle(v)) => l.disable_lan = *v,
                (id::LINK_NO_BT, Change::Toggle(v)) => l.disable_bt = *v,
                (id::LINK_NO_P2P, Change::Toggle(v)) => l.disable_p2p = *v,
                (id::LINK_NO_TAILNET, Change::Toggle(v)) => l.disable_tailnet = *v,
                (id::LINK_NO_RELAY, Change::Toggle(v)) => l.disable_relay = *v,
                _ => return,
            }
            app.commit_config(platform, false);
            crate::link::settings_changed(app);
            rebuild(app);
            return;
        }
        (id::WISPR_CAPS, Change::Toggle(v)) => {
            app.config.wispr.caps_no_lock = *v;
            app.commit_config(platform, true);
            rebuild(app);
            return;
        }
        (id::WISPR_HIDE, Change::Toggle(v)) => {
            app.config.wispr.hide_overlay = *v;
            app.commit_config(platform, true);
            rebuild(app);
            return;
        }
        (id::UPD_AUTO, Change::Toggle(v)) => {
            app.config.updates.auto_check = *v;
            app.commit_config(platform, false);
            rebuild(app);
            return;
        }
        (id::UPD_CHECK, _) => {
            crate::updater::check(app);
            rebuild(app);
            return;
        }
        (id::UPD_INSTALL, _) => {
            if let Err(e) = crate::updater::install(app, platform) {
                app.state.settings.status = Some(e);
            } else {
                app.close_overlay(platform);
            }
            return;
        }
        (id::UPD_RESTART, _) => {
            crate::updater::restart();
            return;
        }
        _ => {}
    }
    if id >= crate::forms::hotkeys::FIRST_ID {
        crate::forms::hotkeys::on_change(app, platform, id, ch);
        rebuild(app);
        return;
    }
    if id >= crate::forms::aetheris::FIRST_ID {
        crate::forms::aetheris::on_change(app, platform, id, ch);
        rebuild(app);
        return;
    }
    if id >= crate::forms::look::FIRST_ID {
        crate::forms::look::on_change(app, platform, id, ch);
        rebuild(app);
        return;
    }
    let mut save = false;
    let mut hypr = false;
    {
        let c = &mut app.config;
        match id {
            id::THEME => {
                if let Some(i) = f_idx(&ch) {
                    if let Some(name) = app.themes.keys().nth(i) {
                        c.appearance.theme = name.clone();
                        save = true;
                    }
                }
            }
            id::FONT => {
                if let Some(t) = f_text(&ch) {
                    c.appearance.font = t;
                    save = true;
                }
            }
            id::FONT_SIZE => {
                if let Change::Slider(v) = ch {
                    c.appearance.font_size = v;
                    save = true;
                }
            }
            id::GLOW => {
                if let Change::Slider(v) = ch {
                    c.appearance.border_glow = v / 100.0;
                    save = true;
                }
            }
            id::SCANLINES => {
                if let Some(v) = f_bool(&ch) {
                    c.appearance.scanlines = v;
                    save = true;
                }
            }
            id::ANIMATIONS => {
                if let Some(v) = f_bool(&ch) {
                    c.appearance.animations = v;
                    save = true;
                }
            }
            id::BOOT => {
                if let Some(v) = f_bool(&ch) {
                    c.appearance.boot_animation = v;
                    save = true;
                }
            }
            id::THEME_APPS => {
                if let Some(v) = f_bool(&ch) {
                    c.appearance.theme_apps = v;
                    save = true;
                }
            }
            id::KEYBOARD => {
                if let Some(v) = f_bool(&ch) {
                    c.appearance.keyboard_visible = v;
                    save = true;
                }
            }
            id::SIDE_PANELS => {
                if let Some(v) = f_bool(&ch) {
                    c.layout.reserve_side_panels = v;
                    save = true;
                }
            }
            id::FS_SPLIT => {
                if let Change::Slider(v) = ch {
                    c.layout.fs_split = v / 100.0;
                    save = true;
                }
            }
            id::SYS_SPLIT => {
                if let Change::Slider(v) = ch {
                    c.layout.sysinfo_split = v / 100.0;
                    save = true;
                }
            }
            id::NIGHT => {
                if let Some(v) = f_bool(&ch) {
                    c.display.night_light = v;
                    save = true;
                    app.system.send(SysRequest::NightLight {
                        on: v,
                        temp: c.display.night_temp,
                    });
                }
            }
            id::NIGHT_TEMP => {
                if let Some(v) = f_u32(&ch) {
                    c.display.night_temp = v;
                    save = true;
                    if c.display.night_light {
                        app.system
                            .send(SysRequest::NightLight { on: true, temp: v });
                    }
                }
            }
            id::KB_LAYOUT => {
                match &ch {
                    // Past the list: the "custom" entry for the configured value; keep it.
                    Change::Choice(i) => {
                        if let Some(l) = app.sys.layouts.get(*i) {
                            c.input.kb_layout = l.code.clone();
                            save = true;
                            hypr = true;
                        }
                    }
                    Change::Text(t) => {
                        c.input.kb_layout = t.clone();
                        save = true;
                        hypr = true;
                    }
                    _ => {}
                }
            }
            id::KB_VARIANT => {
                if let Some(t) = f_text(&ch) {
                    c.input.kb_variant = t;
                    save = true;
                    hypr = true;
                }
            }
            id::KB_OPTIONS => {
                if let Some(t) = f_text(&ch) {
                    c.input.kb_options = t;
                    save = true;
                    hypr = true;
                }
            }
            id::REPEAT_RATE => {
                if let Some(v) = f_u32(&ch) {
                    c.input.repeat_rate = v;
                    save = true;
                    hypr = true;
                }
            }
            id::REPEAT_DELAY => {
                if let Some(v) = f_u32(&ch) {
                    c.input.repeat_delay = v;
                    save = true;
                    hypr = true;
                }
            }
            id::NATURAL => {
                if let Some(v) = f_bool(&ch) {
                    c.input.natural_scroll = v;
                    save = true;
                    hypr = true;
                }
            }
            id::TAP => {
                if let Some(v) = f_bool(&ch) {
                    c.input.tap_to_click = v;
                    save = true;
                    hypr = true;
                }
            }
            id::SENS => {
                if let Change::Slider(v) = ch {
                    c.input.sensitivity = v;
                    save = true;
                    hypr = true;
                }
            }
            id::SCROLL_FACTOR => {
                if let Change::Slider(v) = ch {
                    c.input.scroll_factor = (v * 10.0).round() / 10.0;
                    save = true;
                    hypr = true;
                }
            }
            id::TAP_DRAG | id::DRAG_LOCK | id::DWT | id::MIDDLE_EMU => {
                if let Some(v) = f_bool(&ch) {
                    match id {
                        id::TAP_DRAG => c.input.tap_and_drag = v,
                        id::DRAG_LOCK => c.input.drag_lock = v,
                        id::DWT => c.input.disable_while_typing = v,
                        _ => c.input.middle_button_emulation = v,
                    }
                    save = true;
                    hypr = true;
                }
            }
            id::CLICK_METHOD | id::ACCEL | id::GESTURE_3 | id::GESTURE_4 => {
                if let Some(i) = f_idx(&ch) {
                    match id {
                        id::CLICK_METHOD => c.input.click_method = CLICK_METHODS[i.min(1)].into(),
                        id::ACCEL => c.input.accel_profile = ACCEL_PROFILES[i.min(2)].into(),
                        id::GESTURE_3 => c.input.gesture_3 = GESTURES_3[i.min(1)].into(),
                        _ => c.input.gesture_4 = GESTURES_4[i.min(2)].into(),
                    }
                    save = true;
                    hypr = true;
                }
            }
            id::GPU => {
                if let Some(i) = f_idx(&ch) {
                    c.display.gpu = GPUS[i.min(2)].into();
                    save = true;
                    hypr = true;
                    app.state.settings.status =
                        Some("GPU choice saved: it applies at the next login".into());
                }
            }
            id::DGPU_APPS => {
                if let Some(v) = f_text(&ch) {
                    c.display.dgpu_apps = v
                        .split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                    save = true;
                }
            }
            id::THEME_GSETTINGS => {
                if let Some(i) = f_idx(&ch) {
                    c.appearance.theme_gsettings = GSETTINGS[i.min(2)].into();
                    app.toolkit_key = None;
                    save = true;
                }
            }
            id::DIM => {
                if let Some(v) = f_u32(&ch) {
                    c.power.dim_after = v;
                    save = true;
                    hypr = true;
                }
            }
            id::LOCK => {
                if let Some(v) = f_u32(&ch) {
                    c.power.lock_after = v;
                    save = true;
                    hypr = true;
                }
            }
            id::DPMS => {
                if let Some(v) = f_u32(&ch) {
                    c.power.dpms_after = v;
                    save = true;
                    hypr = true;
                }
            }
            id::SUSPEND => {
                if let Some(v) = f_u32(&ch) {
                    c.power.suspend_after = v;
                    save = true;
                    hypr = true;
                }
            }
            id::LOCK_SLEEP => {
                if let Some(v) = f_bool(&ch) {
                    c.power.lock_on_sleep = v;
                    save = true;
                    hypr = true;
                }
            }
            id::FP_LOGIN => {
                if let Some(v) = f_bool(&ch) {
                    c.privacy.fingerprint_login = v;
                    save = true;
                }
            }
            id::DND => {
                if let Some(v) = f_bool(&ch) {
                    c.notifications.dnd = v;
                    save = true;
                }
            }
            id::TIMEOUT => {
                if let Some(v) = f_u32(&ch) {
                    c.notifications.timeout_ms = v;
                    save = true;
                }
            }
            id::POSITION => {
                if let Some(i) = f_idx(&ch) {
                    c.notifications.position = POSITIONS[i.min(3)].into();
                    save = true;
                }
            }
            id::MAX_VISIBLE => {
                if let Some(v) = f_u32(&ch) {
                    c.notifications.max_visible = v as usize;
                    save = true;
                }
            }
            id::MUTED => {
                if let Some(t) = f_text(&ch) {
                    c.notifications.muted_apps = t
                        .split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                    save = true;
                }
            }
            id::GAPS_IN => {
                if let Some(v) = f_u32(&ch) {
                    c.wm.gaps_in = v;
                    save = true;
                    hypr = true;
                }
            }
            id::GAPS_OUT => {
                if let Some(v) = f_u32(&ch) {
                    c.wm.gaps_out = v;
                    save = true;
                    hypr = true;
                }
            }
            id::BORDER => {
                if let Some(v) = f_u32(&ch) {
                    c.wm.border = v;
                    save = true;
                    hypr = true;
                }
            }
            id::ROUNDING => {
                if let Some(v) = f_u32(&ch) {
                    c.wm.rounding = v;
                    save = true;
                    hypr = true;
                }
            }
            id::LAYOUT => {
                if let Some(i) = f_idx(&ch) {
                    c.wm.layout = LAYOUTS[i.min(2)].into();
                    save = true;
                    hypr = true;
                }
            }
            id::WORKSPACES => {
                if let Some(v) = f_u32(&ch) {
                    c.wm.workspaces = v;
                    save = true;
                    hypr = true;
                }
            }
            id::WM_ANIM => {
                if let Some(v) = f_bool(&ch) {
                    c.wm.animations = v;
                    save = true;
                    hypr = true;
                }
            }
            id::BLUR => {
                if let Some(v) = f_bool(&ch) {
                    c.wm.blur = v;
                    save = true;
                    hypr = true;
                }
            }
            id::SHELL => {
                if let Some(t) = f_text(&ch) {
                    c.terminal.shell = t;
                    save = true;
                }
            }
            id::SCROLLBACK => {
                if let Some(v) = f_u32(&ch) {
                    c.terminal.scrollback = v as usize;
                    save = true;
                }
            }
            id::TERM_FONT => {
                if let Change::Slider(v) = ch {
                    c.terminal.font_size = v;
                    save = true;
                }
            }
            id::CURSOR => {
                if let Some(i) = f_idx(&ch) {
                    c.terminal.cursor = CURSORS[i.min(2)].into();
                    save = true;
                }
            }
            id::BLINK => {
                if let Some(v) = f_bool(&ch) {
                    c.terminal.cursor_blink = v;
                    save = true;
                }
            }
            id::BELL => {
                if let Some(i) = f_idx(&ch) {
                    c.terminal.bell = BELLS[i.min(2)].into();
                    save = true;
                }
            }
            id::OSC52 => {
                if let Some(v) = f_bool(&ch) {
                    c.terminal.osc52_read = v;
                    save = true;
                }
            }
            _ => {}
        }
    }
    if save {
        app.commit_config(platform, hypr);
        if id == id::THEME || id == id::FONT || id == id::FONT_SIZE || id == id::TERM_FONT {
            app.relayout(platform);
        }
        if hypr && (id::KB_LAYOUT..=id::SENS).contains(&id) {
            let c = &app.config.input;
            app.system.send(SysRequest::ApplyInput {
                kb_layout: c.kb_layout.clone(),
                kb_variant: c.kb_variant.clone(),
                kb_options: c.kb_options.clone(),
                repeat_rate: c.repeat_rate,
                repeat_delay: c.repeat_delay,
                natural_scroll: c.natural_scroll,
                tap_to_click: c.tap_to_click,
                sensitivity: c.sensitivity,
            });
        }
        return;
    }
    // Edits and APPLY work on the selected output's draft, loaded before the first edit.
    if (id::MON_MODE..=id::MON_APPLY).contains(&id) {
        ensure_monitor_draft(app);
    }
    // Backend-driven controls.
    match id {
        // Display
        id::MONITORS => {
            if let Change::ListSelect(i) | Change::ListAction(i) = ch {
                app.scratch.monitor = i;
                app.scratch.mon_loaded.clear();
                ensure_monitor_draft(app);
            }
        }
        id::MON_MODE => {
            if let Some(i) = f_idx(&ch) {
                app.scratch.mon_mode = i;
            }
        }
        id::MON_POS => {
            if let Some(t) = f_text(&ch) {
                app.scratch.mon_pos = t;
            }
        }
        id::MON_SCALE => {
            if let Change::Slider(v) = ch {
                app.scratch.mon_scale = v;
            }
        }
        id::MON_TRANSFORM => {
            if let Some(i) = f_idx(&ch) {
                app.scratch.mon_transform = i;
            }
        }
        id::MON_DISABLED => {
            if let Some(v) = f_bool(&ch) {
                app.scratch.mon_disabled = v;
            }
        }
        id::MON_APPLY => {
            let s = &app.scratch;
            if let Some(m) = app.sys.display.monitors.get(s.monitor).cloned() {
                let mode = monitor_modes(&m)
                    .get(s.mon_mode)
                    .cloned()
                    .unwrap_or_else(|| "preferred".into());
                let Some(position) = monitor_position(&s.mon_pos) else {
                    app.state.settings.status = Some(format!(
                        "position \"{}\" not understood: use auto or x,y (for example 1920,0)",
                        s.mon_pos.trim()
                    ));
                    return;
                };
                let entry = settings::Monitor {
                    name: m.name.clone(),
                    mode: mode.clone(),
                    position: position.clone(),
                    scale: s.mon_scale,
                    transform: s.mon_transform as u32,
                    disabled: s.mon_disabled,
                };
                app.system.send(SysRequest::ApplyMonitor {
                    name: m.name.clone(),
                    mode,
                    position,
                    scale: s.mon_scale,
                    transform: s.mon_transform as u32,
                    disabled: s.mon_disabled,
                });
                let mons = &mut app.config.display.monitors;
                if let Some(e) = mons.iter_mut().find(|x| x.name == m.name) {
                    *e = entry;
                } else {
                    mons.push(entry);
                }
                app.commit_config(platform, true);
                app.system.send(SysRequest::DisplayQuery {
                    night_light: app.config.display.night_light,
                    night_temp: app.config.display.night_temp,
                });
            }
        }
        // Audio
        id::VOLUME => {
            if let Some(v) = f_u32(&ch) {
                crate::status::audio_request(app, SysRequest::AudioSetVolume(v));
            }
        }
        id::MUTE => crate::status::audio_request(app, SysRequest::AudioToggleMute),
        id::MIC_MUTE => crate::status::audio_request(app, SysRequest::AudioToggleMicMute),
        id::SINKS => {
            if let Change::ListAction(i) = ch {
                if let Some(d) = app.sys.audio.sinks.get(i) {
                    app.system.send(SysRequest::AudioSetDefault(d.id));
                }
            }
        }
        id::SOURCES => {
            if let Change::ListAction(i) = ch {
                if let Some(d) = app.sys.audio.sources.get(i) {
                    app.system.send(SysRequest::AudioSetDefault(d.id));
                }
            }
        }
        id::MIXER => {
            let _ =
                launcher::runner::spawn_detached("pavucontrol || pwvucontrol", app.hypr.is_some());
        }
        // Network
        id::WIFI => {
            if let Some(v) = f_bool(&ch) {
                app.system.send(SysRequest::WifiRadio(v));
            }
        }
        id::AIRPLANE => {
            if let Some(v) = f_bool(&ch) {
                app.system.send(SysRequest::Airplane(v));
            }
        }
        id::RESCAN => app.system.send(SysRequest::NetworkQuery { rescan: true }),
        id::PASSWORD => {
            if let Some(t) = f_text(&ch) {
                app.scratch.wifi_password = t;
            }
        }
        id::NETWORKS => {
            if let Change::ListAction(i) = ch {
                if let Some(n) = app.sys.network.networks.get(i).filter(|n| n.in_use) {
                    let name = n.ssid.clone();
                    if let Some(c) = app
                        .sys
                        .network
                        .connections
                        .iter()
                        .find(|c| c.active && c.kind.contains("wireless"))
                    {
                        app.state.settings.status = Some(format!("disconnecting from {name}…"));
                        app.system.send(SysRequest::ConnectionDown(c.key()));
                    }
                } else if let Some(n) = app.sys.network.networks.get(i) {
                    let pw = app.scratch.wifi_password.clone();
                    app.state.settings.status = Some(format!("connecting to {}…", n.ssid));
                    app.system.send(SysRequest::WifiConnect {
                        ssid: n.ssid.clone(),
                        password: if pw.is_empty() { None } else { Some(pw) },
                    });
                    app.scratch.wifi_password.clear();
                }
            }
        }
        id::HIDDEN_SSID => {
            if let Some(t) = f_text(&ch) {
                app.scratch.hidden_ssid = t;
            }
        }
        id::HIDDEN_JOIN => {
            match hidden_network(&app.scratch.hidden_ssid, &app.scratch.wifi_password) {
                Ok((ssid, password)) => {
                    app.state.settings.status = Some(format!("connecting to {ssid}…"));
                    app.system
                        .send(SysRequest::WifiConnectHidden { ssid, password });
                    app.scratch.wifi_password.clear();
                    app.scratch.hidden_ssid.clear();
                }
                Err(e) => app.state.settings.status = Some(e.into()),
            }
        }
        id::CONNECTIONS => {
            if let Change::ListAction(i) = ch {
                if let Some(c) = user_connections(app).get(i).copied().cloned() {
                    app.system.send(if c.active {
                        SysRequest::ConnectionDown(c.key())
                    } else {
                        SysRequest::ConnectionUp(c.key())
                    });
                }
            }
        }
        id::CONN_DELETE => {
            let cur = app.state.settings.form_state.list_cursor(id::CONNECTIONS);
            if let Some(c) = user_connections(app).get(cur).copied().cloned() {
                app.system.send(SysRequest::ConnectionDelete(c.key()));
            }
        }
        id::VPN_PATH => {
            if let Some(t) = f_text(&ch) {
                app.scratch.vpn_path = t;
            }
        }
        id::VPN_IMPORT => {
            let p = app.scratch.vpn_path.trim().to_string();
            if !p.is_empty() {
                app.system.send(SysRequest::VpnImport(p));
                app.scratch.vpn_path.clear();
            }
        }
        // Bluetooth
        id::BT_POWER => {
            if let Some(v) = f_bool(&ch) {
                app.system.send(SysRequest::BluetoothPower(v));
            }
        }
        id::BT_SCAN => {
            if let Some(v) = f_bool(&ch) {
                app.system.send(SysRequest::BluetoothScan(v));
            }
        }
        id::BT_DEVICES | id::BT_NEARBY => {
            if let Change::ListAction(i) = ch {
                let paired = id == id::BT_DEVICES;
                let d = app
                    .sys
                    .bluetooth
                    .devices
                    .iter()
                    .filter(|d| d.paired == paired)
                    .nth(i);
                if let Some(d) = d {
                    app.system.send(if d.connected {
                        SysRequest::BluetoothDisconnect(d.mac.clone())
                    } else if d.paired {
                        SysRequest::BluetoothConnect(d.mac.clone())
                    } else {
                        SysRequest::BluetoothPair(d.mac.clone())
                    });
                }
            }
        }
        id::BT_REMOVE => {
            let cur = app.state.settings.form_state.list_cursor(id::BT_DEVICES);
            if let Some(d) = app
                .sys
                .bluetooth
                .devices
                .iter()
                .filter(|d| d.paired)
                .nth(cur)
            {
                app.system.send(SysRequest::BluetoothRemove(d.mac.clone()));
            }
        }
        id::BT_CONFIRM | id::BT_REJECT => {
            if let Some((p, _)) = app.scratch.bt_prompt.take() {
                let _ = p.reply.send(id == id::BT_CONFIRM);
            }
            app.system.send(SysRequest::BluetoothQuery);
            rebuild(app);
        }
        id::BT_VISIBLE => {
            if app.sys.bluetooth.discoverable {
                app.scratch.bt_visible_until = None;
                app.system.send(SysRequest::BluetoothDiscoverable(0));
            } else {
                app.scratch.bt_visible_until = Some(
                    std::time::Instant::now()
                        + std::time::Duration::from_secs(BT_VISIBLE_SECS as u64),
                );
                app.system
                    .send(SysRequest::BluetoothDiscoverable(BT_VISIBLE_SECS));
            }
        }
        // Power
        id::BRIGHTNESS => {
            if let Some(v) = f_u32(&ch) {
                app.system.send(SysRequest::BrightnessSet(v));
            }
        }
        id::PROFILE => {
            if let Some(i) = f_idx(&ch) {
                if let Some(p) = app.sys.power.profiles.get(i).cloned() {
                    app.config.power.profile = p.clone();
                    app.commit_config(platform, false);
                    app.system.send(SysRequest::SetPowerProfile(p));
                }
            }
        }
        id::LID => {
            if let Some(i) = f_idx(&ch) {
                // Session-scoped: the shell holds logind's lid inhibitor for non-default
                // actions (no root helper, nothing persists outside the eDEX session).
                app.config.power.lid_close = LID[i.min(4)].into();
                app.commit_config(platform, false);
            }
        }
        // Security
        id::LOCK_NOW => {
            let _ = launcher::runner::spawn_detached(
                &settings::paths::lock_command(),
                app.hypr.is_some(),
            );
        }
        id::FP_FINGER => {
            if let Some(i) = f_idx(&ch) {
                app.scratch.finger = i;
            }
        }
        id::FP_ENROLL => {
            let finger = system::fprint::FINGERS[app.scratch.finger.min(9)].to_string();
            app.sys.fprint_progress = Some("touch the reader…".into());
            app.system.send(SysRequest::FprintEnroll {
                user: app.state.username.clone(),
                finger,
            });
        }
        id::FP_DELETE => app.system.send(SysRequest::FprintDeleteAll {
            user: app.state.username.clone(),
        }),
        // Users
        id::USERS => {
            if let Change::ListSelect(i) | Change::ListAction(i) = ch {
                if let Some(u) = app.sys.users.get(i) {
                    app.scratch.real_name = u.real_name.clone();
                    app.scratch.real_name_user = u.name.clone();
                }
            }
        }
        id::REAL_NAME => {
            if let Some(t) = f_text(&ch) {
                let cur = app.state.settings.form_state.list_cursor(id::USERS);
                if let Some(u) = app.sys.users.get(cur) {
                    app.scratch.real_name = t;
                    app.scratch.real_name_user = u.name.clone();
                }
            }
        }
        id::SET_NAME => {
            let cur = app.state.settings.form_state.list_cursor(id::USERS);
            if let Some(u) = app.sys.users.get(cur) {
                app.system.send(SysRequest::SetRealName {
                    user: u.name.clone(),
                    name: full_name_draft(&app.scratch, u),
                });
            }
        }
        id::PASSWD => {
            let cur = app.state.settings.form_state.list_cursor(id::USERS);
            let user = app
                .sys
                .users
                .get(cur)
                .map(|u| u.name.clone())
                .unwrap_or_else(|| app.state.username.clone());
            app.close_overlay(platform);
            if let Err(e) = app.terminal.new_tab() {
                tracing::warn!("new tab: {e:#}");
            }
            let cmd = if user == app.state.username {
                "passwd\n".to_string()
            } else {
                format!("sudo passwd {user}\n")
            };
            app.terminal.write_input(cmd.as_bytes());
        }
        id::LOCK_USER => {
            let cur = app.state.settings.form_state.list_cursor(id::USERS);
            if let Some(u) = app
                .sys
                .users
                .get(cur)
                .filter(|u| u.name != app.state.username)
            {
                app.system.send(SysRequest::SetUserLocked {
                    user: u.name.clone(),
                    locked: !u.locked,
                });
            }
        }
        // Notifications
        id::TEST => crate::status::push_local_notification(
            app,
            platform,
            "Test notification",
            "Notifications are working.",
        ),
        id::CLEAR => {
            app.store.clear_history();
            crate::status::sync_toasts(app);
        }
        // Services
        id::SCOPE => {
            if let Some(i) = f_idx(&ch) {
                app.scratch.services_user = i == 1;
                app.system.send(SysRequest::ServicesQuery {
                    user: app.scratch.services_user,
                });
            }
        }
        id::FILTER => {
            if let Some(t) = f_text(&ch) {
                set_service_filter(app, t);
            }
        }
        id::UNITS | id::ENABLE | id::DISABLE | id::RESTART => {
            let user = app.scratch.services_user;
            let st = if user {
                &app.sys.services_user
            } else {
                &app.sys.services_system
            };
            let filter = app.scratch.service_filter.to_lowercase();
            let cur = if let Change::ListAction(i) = ch {
                i
            } else {
                app.state.settings.form_state.list_cursor(id::UNITS)
            };
            let unit = st
                .units
                .iter()
                .filter(|u| {
                    filter.is_empty()
                        || u.name.to_lowercase().contains(&filter)
                        || u.description.to_lowercase().contains(&filter)
                })
                .nth(cur)
                .cloned();
            if let Some(u) = unit {
                let action = match id {
                    id::ENABLE => UnitAction::Enable,
                    id::DISABLE => UnitAction::Disable,
                    id::RESTART => UnitAction::Restart,
                    _ => {
                        if let Change::ListAction(_) = ch {
                            if u.active == "active" {
                                UnitAction::Stop
                            } else {
                                UnitAction::Start
                            }
                        } else {
                            return;
                        }
                    }
                };
                app.system.send(SysRequest::UnitAction {
                    user,
                    unit: u.name.clone(),
                    action,
                });
            }
        }
        // WM
        id::RELOAD => app.export_hypr(),
        _ => {}
    }
}

#[cfg(test)]
mod bind_tests {
    use super::{bind_action, full_name_draft, layout_choices, SettingsScratch};

    #[test]
    fn layout_picker_shows_a_layout_missing_from_the_list() {
        let l = |code: &str, d: &str| system::input::LayoutInfo {
            code: code.into(),
            description: d.into(),
        };
        let list = [l("us", "English (US)"), l("de", "German")];
        // Listed: selected in place, no extra entry.
        let (opts, sel) = layout_choices(&list, "de");
        assert_eq!((opts.len(), sel), (2, 1));
        // Multi-layout: shown as its own last entry, not as "us".
        let (opts, sel) = layout_choices(&list, "us,de");
        assert_eq!(opts.len(), 3);
        assert_eq!(sel, 2);
        assert_eq!(opts[2], "custom: us,de");
        let (opts, sel) = layout_choices(&list, "");
        assert_eq!((opts.len(), sel), (3, 2));
    }

    #[test]
    fn full_name_draft_belongs_to_one_account() {
        let user = |name: &str, real: &str| system::users::UserInfo {
            name: name.into(),
            real_name: real.into(),
            ..Default::default()
        };
        let (ann, bob) = (user("ann", "Ann A"), user("bob", "Bob B"));
        // Nothing typed yet: the account's own name, never an empty one.
        let mut s = SettingsScratch::default();
        assert_eq!(full_name_draft(&s, &ann), "Ann A");
        // Typed for bob: shown and saved for bob only.
        s.real_name = "Robert B".into();
        s.real_name_user = "bob".into();
        assert_eq!(full_name_draft(&s, &bob), "Robert B");
        assert_eq!(full_name_draft(&s, &ann), "Ann A");
        // Clearing the name on purpose still saves the empty name.
        s.real_name.clear();
        assert_eq!(full_name_draft(&s, &bob), "");
    }

    #[test]
    fn monitor_draft_starts_from_the_output() {
        use super::{monitor_draft, MonDraft};
        let m = hypr::MonitorInfo {
            name: "eDP-1".into(),
            x: 0,
            y: 0,
            scale: 1.5,
            transform: 1,
            available_modes: vec!["2560x1600@165.00Hz".into(), "1920x1200@60.00Hz".into()],
            ..Default::default()
        };
        // Never applied: the live values, never scale 0 or an empty position.
        assert_eq!(
            monitor_draft(&m, None),
            MonDraft {
                mode: 0,
                pos: "0,0".into(),
                scale: 1.5,
                transform: 1,
                disabled: false
            }
        );
        // Saved before: the saved mode stays selected (APPLY does not reset it to preferred).
        let saved = settings::Monitor {
            name: "eDP-1".into(),
            mode: "1920x1200@60.00Hz".into(),
            position: "auto".into(),
            ..Default::default()
        };
        let d = monitor_draft(&m, Some(&saved));
        assert_eq!((d.mode, d.pos.as_str()), (4, "auto"));
        let unknown = hypr::MonitorInfo {
            scale: 0.0,
            ..Default::default()
        };
        assert_eq!(monitor_draft(&unknown, None).scale, 1.0);
    }

    #[test]
    fn monitor_positions_are_checked() {
        use super::monitor_position;
        assert_eq!(monitor_position("").as_deref(), Some("auto"));
        assert_eq!(monitor_position(" auto ").as_deref(), Some("auto"));
        assert_eq!(
            monitor_position("auto-center-right").as_deref(),
            Some("auto-center-right")
        );
        assert_eq!(monitor_position("1920, 0").as_deref(), Some("1920,0"));
        assert_eq!(monitor_position("-1920x0").as_deref(), Some("-1920,0"));
        assert_eq!(monitor_position("left"), None);
        assert_eq!(monitor_position("auto-"), None);
        assert_eq!(monitor_position("10,"), None);
        assert_eq!(monitor_position("0,0\" })"), None);
    }

    #[test]
    fn hidden_network_form_is_checked() {
        use super::hidden_network;
        assert_eq!(hidden_network("Lab", ""), Ok(("Lab".to_string(), None)));
        assert_eq!(
            hidden_network(" Lab ", "hunter22"),
            Ok((" Lab ".to_string(), Some("hunter22".to_string())))
        );
        assert!(hidden_network("", "hunter22").is_err());
        assert!(hidden_network("   ", "").is_err());
        assert!(hidden_network(&"x".repeat(32), "").is_ok());
        assert!(hidden_network(&"x".repeat(33), "").is_err());
        // 17 characters but 34 bytes.
        assert!(hidden_network(&"ä".repeat(17), "").is_err());
        assert!(hidden_network("Lab", &"a".repeat(64)).is_ok());
        assert!(hidden_network("Lab", &"a".repeat(65)).is_err());
    }

    #[test]
    fn readable_binds() {
        assert_eq!(
            bind_action("Close window", "HL.Dispatcher(window.close)", "3"),
            "Close window"
        );
        assert_eq!(bind_action("", "HL.Dispatcher(exec_cmd)", "12"), "exec cmd");
        assert_eq!(bind_action("", "exec", "kitty"), "exec kitty");
    }
}
