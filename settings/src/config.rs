//! Configuration schema. Every field has a default so partial files load.

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use toml::{Table, Value};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    /// Active look preset id (`classic`, `hybrid`, `modern`, `minimal` or a user preset).
    /// The preset decides the theme, fonts, effects, layout and the Hyprland look; the fields
    /// below mirror it (see [`Config::apply_preset`]).
    pub preset: String,
    pub theme: String,
    /// Font family name; empty = default monospace.
    pub font: String,
    pub font_size: f32,
    pub border_glow: f32,
    pub scanlines: bool,
    pub animations: bool,
    pub keyboard_visible: bool,
    pub boot_animation: bool,
    /// Apply the theme to Qt and GTK applications (qt6ct, GTK settings and colours).
    pub theme_apps: bool,
    /// Also write the global GNOME interface keys (gsettings): `auto` (only when no other
    /// desktop such as Plasma is installed), `on` or `off`. The session restores them at logout.
    pub theme_gsettings: String,
    /// Desktop-mode wallpaper image (PNG/JPEG); empty = the eDEX hex lattice.
    pub wallpaper: String,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            preset: crate::preset::DEFAULT_PRESET.into(),
            theme: "edex".into(),
            font: "JetBrainsMono Nerd Font".into(),
            font_size: 14.0,
            border_glow: 0.8,
            scanlines: true,
            animations: true,
            // The hex keyboard is for touchscreens; off unless the user turns it on.
            keyboard_visible: false,
            boot_animation: true,
            theme_apps: true,
            theme_gsettings: "auto".into(),
            wallpaper: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    pub fs_split: f32,
    pub sysinfo_split: f32,
    pub reserve_side_panels: bool,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            fs_split: 0.20,
            sysinfo_split: 0.78,
            reserve_side_panels: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Terminal {
    /// Empty = login shell.
    pub shell: String,
    pub scrollback: usize,
    pub font_size: f32,
    /// block | underline | beam
    pub cursor: String,
    pub cursor_blink: bool,
    /// visual | audible | none
    pub bell: String,
    pub osc52_read: bool,
}

impl Default for Terminal {
    fn default() -> Self {
        Self {
            shell: String::new(),
            scrollback: 10_000,
            font_size: 13.0,
            cursor: "block".into(),
            cursor_blink: true,
            bell: "visual".into(),
            osc52_read: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Launcher {
    pub show_hidden: bool,
    pub terminal_command: String,
}

impl Default for Launcher {
    fn default() -> Self {
        Self {
            show_hidden: false,
            terminal_command: "kitty -e".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notifications {
    pub dnd: bool,
    pub timeout_ms: u32,
    /// top-right | top-left | bottom-right | bottom-left
    pub position: String,
    pub max_visible: usize,
    pub muted_apps: Vec<String>,
}

impl Default for Notifications {
    fn default() -> Self {
        Self {
            dnd: false,
            timeout_ms: 5000,
            position: "top-right".into(),
            max_visible: 4,
            muted_apps: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wm {
    pub gaps_in: u32,
    pub gaps_out: u32,
    pub border: u32,
    /// dwindle | master | scrolling
    pub layout: String,
    pub workspaces: u32,
    pub animations: bool,
    pub blur: bool,
    pub rounding: u32,
}

impl Default for Wm {
    fn default() -> Self {
        Self {
            gaps_in: 4,
            gaps_out: 8,
            border: 2,
            layout: "dwindle".into(),
            workspaces: 9,
            animations: true,
            blur: false,
            rounding: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Input {
    pub kb_layout: String,
    pub kb_variant: String,
    pub kb_options: String,
    pub repeat_rate: u32,
    pub repeat_delay: u32,
    pub natural_scroll: bool,
    pub tap_to_click: bool,
    pub sensitivity: f32,
    /// Touchpad click method: `clickfinger` (1/2/3 fingers = left/right/middle) or `areas`
    /// (bottom-right corner = right click).
    pub click_method: String,
    pub tap_and_drag: bool,
    pub drag_lock: bool,
    pub disable_while_typing: bool,
    /// Touchpad scroll speed multiplier.
    pub scroll_factor: f32,
    /// Pointer acceleration: empty (libinput default), `adaptive` or `flat`.
    pub accel_profile: String,
    pub middle_button_emulation: bool,
    /// 3-finger swipe: `workspace` (horizontal) or `off`.
    pub gesture_3: String,
    /// 4-finger swipe: `special` (vertical, scratchpad), `workspace` (horizontal) or `off`.
    pub gesture_4: String,
}

impl Default for Input {
    fn default() -> Self {
        Self {
            kb_layout: "us".into(),
            kb_variant: String::new(),
            kb_options: String::new(),
            repeat_rate: 30,
            repeat_delay: 300,
            natural_scroll: true,
            tap_to_click: true,
            sensitivity: 0.0,
            click_method: "clickfinger".into(),
            tap_and_drag: true,
            drag_lock: false,
            disable_while_typing: true,
            scroll_factor: 1.0,
            accel_profile: String::new(),
            middle_button_emulation: false,
            gesture_3: "workspace".into(),
            gesture_4: "special".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Monitor {
    /// Output name; empty = catch-all rule.
    pub name: String,
    pub mode: String,
    pub position: String,
    pub scale: f32,
    pub transform: u32,
    pub disabled: bool,
}

impl Default for Monitor {
    fn default() -> Self {
        Self {
            name: String::new(),
            mode: "preferred".into(),
            position: "auto".into(),
            scale: 1.0,
            transform: 0,
            disabled: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Display {
    pub monitors: Vec<Monitor>,
    pub night_light: bool,
    pub night_temp: u32,
    /// GPU for the compositor and the shell: `auto` (integrated first), `igpu` or `dgpu`.
    /// Applies at the next login.
    pub gpu: String,
    /// Desktop entry ids (or executable names) launched on the discrete GPU (PRIME offload).
    pub dgpu_apps: Vec<String>,
}

impl Default for Display {
    fn default() -> Self {
        Self {
            monitors: vec![Monitor::default()],
            night_light: false,
            night_temp: 4000,
            gpu: "auto".into(),
            dgpu_apps: vec!["steam".into()],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Power {
    pub dim_after: u32,
    pub lock_after: u32,
    pub dpms_after: u32,
    pub suspend_after: u32,
    /// power-saver | balanced | performance
    pub profile: String,
    /// suspend | ignore | lock | poweroff
    pub lid_close: String,
    pub lock_on_sleep: bool,
}

impl Default for Power {
    fn default() -> Self {
        Self {
            dim_after: 300,
            lock_after: 600,
            dpms_after: 900,
            suspend_after: 0,
            profile: "balanced".into(),
            lid_close: "suspend".into(),
            lock_on_sleep: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Privacy {
    pub tor_mode_on_login: bool,
    /// The mode the top-bar Tor switch turns on ("socks5" or "transparent").
    pub tor_mode: String,
    /// The VPN tunnel last picked in the top-bar VPN menu.
    pub vpn_last: String,
    pub tailscale_exit_node: String,
    pub fingerprint_login: bool,
}

impl Default for Privacy {
    fn default() -> Self {
        Self {
            tor_mode_on_login: false,
            tor_mode: "socks5".into(),
            vpn_last: String::new(),
            tailscale_exit_node: String::new(),
            fingerprint_login: true,
        }
    }
}

/// eDEX Link: the phone link (daemon `edex-linkd`). The daemon is a separate process (systemd
/// user unit): the keys it needs reach it as environment variables through the file
/// [`Link::daemon_env`] renders (`$XDG_CONFIG_HOME/edex-link/daemon.env`, read by the unit's
/// `EnvironmentFile=`). The others are acted on by the shell.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Link {
    /// Run `edex-linkd` (texts, notifications, files, clipboard with the paired phone).
    pub enabled: bool,
    /// TCP port for LAN and Tailscale links (`EDEX_LINK_PORT`).
    pub port: u16,
    /// Where files from the phone go; empty = `~/Downloads/eDEX Link` (`EDEX_LINK_DOWNLOAD_DIR`).
    pub download_dir: String,
    /// Send the laptop's clipboard to the phone whenever it changes.
    pub clipboard_auto: bool,
    /// Pause laptop media while the phone rings.
    pub call_pause_media: bool,
    /// Phone apps whose notifications are not shown here (package or app name).
    pub notif_blocked_apps: Vec<String>,
    /// A toast when the phone's battery runs low.
    pub low_battery_toast: bool,
    /// Advanced: never use these links (`EDEX_LINK_DISABLE=lan,bt,p2p,tailnet,relay`).
    pub disable_lan: bool,
    pub disable_bt: bool,
    pub disable_p2p: bool,
    pub disable_tailnet: bool,
    pub disable_relay: bool,
    /// The answer to "KDE Connect is also running": `""` (not asked), `off` or `keep`.
    pub kdeconnect: String,
}

impl Default for Link {
    fn default() -> Self {
        Self {
            enabled: false,
            port: 47820,
            download_dir: String::new(),
            clipboard_auto: true,
            call_pause_media: true,
            notif_blocked_apps: Vec::new(),
            low_battery_toast: true,
            disable_lan: false,
            disable_bt: false,
            disable_p2p: false,
            disable_tailnet: false,
            disable_relay: false,
            kdeconnect: String::new(),
        }
    }
}

impl Link {
    /// The links turned off under Advanced, in `EDEX_LINK_DISABLE` order.
    pub fn disabled_links(&self) -> Vec<&'static str> {
        [
            (self.disable_lan, "lan"),
            (self.disable_bt, "bt"),
            (self.disable_p2p, "p2p"),
            (self.disable_tailnet, "tailnet"),
            (self.disable_relay, "relay"),
        ]
        .into_iter()
        .filter_map(|(off, name)| off.then_some(name))
        .collect()
    }

    /// The download folder with `~` expanded (`None`: the daemon's default).
    pub fn download_dir_expanded(&self, home: &str) -> Option<String> {
        let d = self.download_dir.trim();
        if d.is_empty() {
            return None;
        }
        Some(match d.strip_prefix("~/") {
            Some(rest) => format!("{}/{rest}", home.trim_end_matches('/')),
            None if d == "~" => home.to_string(),
            None => d.to_string(),
        })
    }

    /// Whether `app` (package or display name) is on the blocked list (case-insensitive).
    pub fn notif_blocked(&self, pkg: &str, app: &str) -> bool {
        self.notif_blocked_apps.iter().any(|b| {
            let b = b.trim();
            !b.is_empty() && (b.eq_ignore_ascii_case(pkg) || b.eq_ignore_ascii_case(app))
        })
    }

    /// The daemon's environment file (systemd `EnvironmentFile=` syntax).
    pub fn daemon_env(&self, home: &str) -> String {
        let mut out = String::from(
            "# Written by eDEX-DE from [link] in config.toml; edits here are replaced.\n",
        );
        out.push_str(&format!("EDEX_LINK_PORT={}\n", self.port));
        out.push_str(&format!(
            "EDEX_LINK_DISABLE={}\n",
            self.disabled_links().join(",")
        ));
        if let Some(d) = self.download_dir_expanded(home) {
            // Quoted: systemd keeps spaces inside double quotes; escape the two specials.
            let q = d.replace('\\', "\\\\").replace('"', "\\\"");
            out.push_str(&format!("EDEX_LINK_DOWNLOAD_DIR=\"{q}\"\n"));
        }
        out
    }
}

/// Wispr Flow dictation. Wispr runs stock (its own hotkey, recording and text insertion); eDEX
/// hides its floating overlay, draws its own bubble from Wispr's real state, and keeps Caps Lock
/// from latching when Wispr uses it as its push-to-talk key.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wispr {
    /// Show eDEX's bubble for Wispr's dictation when Wispr Flow is installed.
    pub enabled: bool,
    /// Keep Wispr's own floating overlay invisible (eDEX shows its bubble instead).
    pub hide_overlay: bool,
    /// Caps Lock sends its key but never turns capitals on (Hyprland keeps the lock per keyboard,
    /// so Wispr can't undo the latch after a push-to-talk dictation).
    pub caps_no_lock: bool,
    /// Older eDEX (4.10-4.11) drove Wispr from its own Caps Lock bindings; kept so old
    /// configuration files still load. Unused.
    #[serde(skip_serializing)]
    pub trigger: Option<String>,
    #[serde(skip_serializing)]
    pub hold_to_talk: Option<bool>,
}

impl Default for Wispr {
    fn default() -> Self {
        Self {
            enabled: true,
            hide_overlay: true,
            caps_no_lock: true,
            trigger: None,
            hold_to_talk: None,
        }
    }
}

impl Wispr {
    /// Whether Wispr Flow is installed for this user (its desktop entry).
    pub fn installed() -> bool {
        // Unit tests (the packaging's check() included) must not depend on the build machine.
        if cfg!(test) {
            return false;
        }
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
        let user = home.map(|h| h.join(".local/share/applications/ai.wispr.Flow.desktop"));
        user.is_some_and(|p| p.exists())
            || std::path::Path::new("/usr/share/applications/ai.wispr.Flow.desktop").exists()
    }

    /// Caps Lock should not latch: Wispr is installed and the option is on.
    pub fn wants_caps_keymap(&self) -> bool {
        self.enabled && self.caps_no_lock && Self::installed()
    }
}

/// eDEX-DE updates from the AUR.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Updates {
    /// Look for a new release every few hours and say so (installing always asks first).
    pub auto_check: bool,
}

impl Default for Updates {
    fn default() -> Self {
        Self { auto_check: true }
    }
}

/// Aetheris integration. The token itself lives in the Secret Service, never here.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Aetheris {
    /// Instance URL (empty = not paired).
    pub url: String,
    pub show_thinking: bool,
    /// Show background system inputs (worker events, audits) in the chat.
    pub show_system: bool,
    /// Let Aetheris ask to run commands and open links/apps here (each one needs approval).
    pub desktop_actions: bool,
    /// Let Aetheris ask for a screenshot or the clipboard (each one needs approval).
    pub context_requests: bool,
    /// Push-to-talk dictation through the instance's speech-to-text.
    pub dictation: bool,
    /// Let Aetheris drive the eDEX interface (open panels and settings, switch tabs and looks,
    /// read what the shell shows). No commands run on the system through this.
    pub ui_control: bool,
    /// The Aetheris window's dragged column widths in logical px (unset: the default, like the
    /// web app's workspace). Clamped to the window when laid out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rail_width: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inspector_width: Option<f32>,
}

/// A stored panel width: finite and within sane bounds, else unset (the default).
fn sane_width(w: Option<f32>) -> Option<f32> {
    w.filter(|v| v.is_finite() && *v > 0.0)
        .map(|v| v.clamp(100.0, 4000.0))
}

/// One step of a path into a TOML document: a table key or "an element of this array".
enum Seg {
    Key(String),
    Elem,
}

/// `leaf` wrapped so it sits at `path` in an otherwise empty document.
fn wrap(path: &[Seg], leaf: Value) -> Value {
    path.iter().rev().fold(leaf, |inner, seg| match seg {
        Seg::Key(k) => Value::Table(Table::from_iter([(k.clone(), inner)])),
        Seg::Elem => Value::Array(vec![inner]),
    })
}

fn describe(path: &[Seg]) -> String {
    let mut s = String::new();
    for seg in path {
        match seg {
            Seg::Key(k) => {
                if !s.is_empty() {
                    s.push('.');
                }
                s.push_str(k);
            }
            Seg::Elem => s.push_str("[]"),
        }
    }
    s
}

/// Remove from `v` (found at `path`) every value that does not deserialise as part of `T`,
/// recording the dropped paths. Every struct involved defaults its missing fields, so each
/// value can be checked on its own.
fn prune<T: DeserializeOwned>(path: &mut Vec<Seg>, v: &mut Value, dropped: &mut Vec<String>) {
    match v {
        Value::Table(t) => {
            let keys: Vec<String> = t.keys().cloned().collect();
            for k in keys {
                path.push(Seg::Key(k.clone()));
                let ok = t
                    .get(&k)
                    .is_some_and(|x| wrap(path, x.clone()).try_into::<T>().is_ok());
                if !ok {
                    let x = t.get_mut(&k).expect("key exists");
                    if !prune_nested::<T>(path, x, dropped) {
                        t.remove(&k);
                        dropped.push(describe(path));
                    }
                }
                path.pop();
            }
        }
        Value::Array(items) => {
            path.push(Seg::Elem);
            let mut kept = Vec::with_capacity(items.len());
            for mut x in items.drain(..) {
                if wrap(path, x.clone()).try_into::<T>().is_ok()
                    || prune_nested::<T>(path, &mut x, dropped)
                {
                    kept.push(x);
                } else {
                    dropped.push(describe(path));
                }
            }
            *items = kept;
            path.pop();
        }
        _ => {}
    }
}

/// Prune inside a table or array that failed as a whole; true when what is left fits.
fn prune_nested<T: DeserializeOwned>(
    path: &mut Vec<Seg>,
    x: &mut Value,
    dropped: &mut Vec<String>,
) -> bool {
    if !matches!(x, Value::Table(_) | Value::Array(_)) {
        return false;
    }
    let mut inner = Vec::new();
    prune::<T>(path, x, &mut inner);
    if wrap(path, x.clone()).try_into::<T>().is_ok() {
        dropped.extend(inner);
        true
    } else {
        false
    }
}

/// Deserialise `table` as `T`, dropping only the values that do not fit (a wrong type, an
/// out-of-range number) instead of rejecting the whole document. Returns the dotted paths of
/// what was dropped.
pub(crate) fn from_table_lenient<T: DeserializeOwned + Default>(table: Table) -> (T, Vec<String>) {
    let mut v = Value::Table(table);
    if let Ok(t) = v.clone().try_into::<T>() {
        return (t, Vec::new());
    }
    let mut dropped = Vec::new();
    prune::<T>(&mut Vec::new(), &mut v, &mut dropped);
    match v.try_into::<T>() {
        Ok(t) => (t, dropped),
        Err(_) => (T::default(), vec!["(everything)".into()]),
    }
}

/// The whole configuration file.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub appearance: Appearance,
    pub layout: Layout,
    pub terminal: Terminal,
    pub launcher: Launcher,
    pub notifications: Notifications,
    pub wm: Wm,
    pub input: Input,
    pub display: Display,
    pub power: Power,
    pub privacy: Privacy,
    pub aetheris: Aetheris,
    pub hotkeys: crate::hotkeys::Hotkeys,
    pub updates: Updates,
    pub wispr: Wispr,
    #[serde(default)]
    pub link: Link,
}

impl Config {
    /// Parse a configuration file. A value of the wrong type is dropped (and reported) while
    /// the rest of the file still applies; only a TOML syntax error fails.
    pub fn from_toml_lenient(text: &str) -> Result<(Config, Vec<String>), toml::de::Error> {
        let table: Table = toml::from_str(text)?;
        Ok(from_table_lenient(table))
    }

    /// Mirror a resolved preset into the fields the shell and the settings panel read.
    pub fn apply_preset(&mut self, p: &crate::preset::Preset) {
        let a = &mut self.appearance;
        a.theme = p.palette.theme.clone();
        a.font = p.typography.ui_font.clone();
        a.font_size = p.typography.ui_size;
        a.border_glow = p.surfaces.glow;
        a.scanlines = p.surfaces.scanlines > 0.0;
        a.animations = p.animations.enabled;
        self.terminal.font_size = p.typography.mono_size;
        let w = &mut self.wm;
        w.gaps_in = p.hyprland.gaps_in;
        w.gaps_out = p.hyprland.gaps_out;
        w.border = p.hyprland.border_size;
        w.rounding = p.hyprland.rounding;
        w.blur = p.hyprland.blur;
        w.animations = p.animations.enabled;
    }

    /// The reverse of [`Config::apply_preset`]: write edits made through the classic settings
    /// fields back into a preset (which the caller then saves as a custom preset).
    pub fn edit_preset(&self, p: &mut crate::preset::Preset) {
        let a = &self.appearance;
        p.palette.theme = a.theme.clone();
        p.typography.ui_font = a.font.clone();
        p.typography.ui_size = a.font_size;
        p.surfaces.glow = a.border_glow;
        if a.scanlines != (p.surfaces.scanlines > 0.0) {
            p.surfaces.scanlines = if a.scanlines { 0.18 } else { 0.0 };
        }
        p.animations.enabled = a.animations && self.wm.animations;
        p.typography.mono_size = self.terminal.font_size;
        let w = &self.wm;
        p.hyprland.gaps_in = w.gaps_in;
        p.hyprland.gaps_out = w.gaps_out;
        p.hyprland.border_size = w.border;
        p.hyprland.rounding = w.rounding;
        p.hyprland.blur = w.blur;
    }

    /// Clamp values into sane ranges after loading or editing.
    pub fn sanitize(&mut self) {
        self.appearance.font_size = self.appearance.font_size.clamp(8.0, 32.0);
        self.appearance.border_glow = self.appearance.border_glow.clamp(0.0, 1.0);
        self.layout.fs_split = self.layout.fs_split.clamp(0.08, 0.5);
        self.layout.sysinfo_split = self.layout.sysinfo_split.clamp(0.5, 0.95);
        self.terminal.font_size = self.terminal.font_size.clamp(8.0, 32.0);
        self.terminal.scrollback = self.terminal.scrollback.clamp(100, 200_000);
        if !["block", "underline", "beam"].contains(&self.terminal.cursor.as_str()) {
            self.terminal.cursor = "block".into();
        }
        self.wm.workspaces = self.wm.workspaces.clamp(1, 10);
        self.wm.gaps_in = self.wm.gaps_in.min(64);
        self.wm.gaps_out = self.wm.gaps_out.min(128);
        self.wm.border = self.wm.border.min(10);
        if !["dwindle", "master", "scrolling"].contains(&self.wm.layout.as_str()) {
            self.wm.layout = "dwindle".into();
        }
        self.input.repeat_rate = self.input.repeat_rate.clamp(1, 200);
        self.input.repeat_delay = self.input.repeat_delay.clamp(100, 2000);
        self.input.sensitivity = self.input.sensitivity.clamp(-1.0, 1.0);
        self.input.scroll_factor = if self.input.scroll_factor.is_finite() {
            self.input.scroll_factor.clamp(0.1, 5.0)
        } else {
            1.0
        };
        if !["clickfinger", "areas"].contains(&self.input.click_method.as_str()) {
            self.input.click_method = "clickfinger".into();
        }
        if !["", "adaptive", "flat"].contains(&self.input.accel_profile.as_str()) {
            self.input.accel_profile = String::new();
        }
        if !["workspace", "off"].contains(&self.input.gesture_3.as_str()) {
            self.input.gesture_3 = "workspace".into();
        }
        if !["special", "workspace", "off"].contains(&self.input.gesture_4.as_str()) {
            self.input.gesture_4 = "special".into();
        }
        if !["auto", "igpu", "dgpu"].contains(&self.display.gpu.as_str()) {
            self.display.gpu = "auto".into();
        }
        if !["auto", "on", "off"].contains(&self.appearance.theme_gsettings.as_str()) {
            self.appearance.theme_gsettings = "auto".into();
        }
        self.display.night_temp = self.display.night_temp.clamp(1000, 6500);
        if self.display.monitors.is_empty() {
            self.display.monitors.push(Monitor::default());
        }
        for m in &mut self.display.monitors {
            m.scale = if m.scale <= 0.0 {
                1.0
            } else {
                m.scale.clamp(0.5, 4.0)
            };
        }
        if !["power-saver", "balanced", "performance"].contains(&self.power.profile.as_str()) {
            self.power.profile = "balanced".into();
        }
        if !["suspend", "ignore", "lock", "poweroff", "hibernate"]
            .contains(&self.power.lid_close.as_str())
        {
            self.power.lid_close = "suspend".into();
        }
        self.notifications.max_visible = self.notifications.max_visible.clamp(1, 10);
        self.aetheris.rail_width = sane_width(self.aetheris.rail_width);
        self.aetheris.inspector_width = sane_width(self.aetheris.inspector_width);
        if self.link.port < 1024 {
            self.link.port = 47820;
        }
        if !["", "off", "keep"].contains(&self.link.kdeconnect.as_str()) {
            self.link.kdeconnect = String::new();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_toml_merges_with_defaults() {
        let c: Config =
            toml::from_str("[appearance]\ntheme = \"matrix\"\n[wm]\ngaps_in = 9\n").unwrap();
        assert_eq!(c.appearance.theme, "matrix");
        assert_eq!(c.appearance.font_size, 14.0);
        assert_eq!(c.wm.gaps_in, 9);
        assert_eq!(c.wm.gaps_out, 8);
    }

    #[test]
    fn one_bad_value_does_not_reset_the_whole_config() {
        let text = r#"
[appearance]
theme = "amber"
font_size = "huge"
scanlines = false
[wm]
gaps_in = -3
gaps_out = 20
[terminal]
cursor = { shape = "beam" }
shell = "/bin/zsh"
[[display.monitors]]
name = "DP-1"
scale = "2"
[[display.monitors]]
name = "eDP-1"
scale = 1.5
[hotkeys]
disabled = ["SUPER+V", 7]
[[hotkeys.binds]]
keys = "SUPER+B"
action = "run"
steps = "not a list"
[hotkeys.shell]
copy = "CTRL+SHIFT+C"
paste = 3
"#;
        let (c, dropped) = Config::from_toml_lenient(text).unwrap();
        assert_eq!(c.appearance.theme, "amber");
        assert!(!c.appearance.scanlines);
        assert_eq!(c.appearance.font_size, Appearance::default().font_size);
        assert_eq!(c.wm.gaps_in, Wm::default().gaps_in);
        assert_eq!(c.wm.gaps_out, 20);
        assert_eq!(c.terminal.cursor, "block");
        assert_eq!(c.terminal.shell, "/bin/zsh");
        assert_eq!(c.display.monitors.len(), 2);
        assert_eq!(c.display.monitors[0].name, "DP-1");
        assert_eq!(c.display.monitors[0].scale, 1.0);
        assert_eq!(c.display.monitors[1].scale, 1.5);
        assert_eq!(c.hotkeys.disabled, vec!["SUPER+V".to_string()]);
        assert_eq!(c.hotkeys.binds.len(), 1);
        assert_eq!(c.hotkeys.binds[0].keys, "SUPER+B");
        assert!(c.hotkeys.binds[0].steps.is_empty());
        assert_eq!(c.hotkeys.shell.len(), 1);
        for p in [
            "appearance.font_size",
            "wm.gaps_in",
            "terminal.cursor",
            "display.monitors[].scale",
            "hotkeys.disabled[]",
            "hotkeys.binds[].steps",
            "hotkeys.shell.paste",
        ] {
            assert!(dropped.iter().any(|d| d == p), "{p} not in {dropped:?}");
        }
        assert_eq!(dropped.len(), 7, "{dropped:?}");
        // A syntax error is still an error.
        assert!(Config::from_toml_lenient("[[[").is_err());
    }

    #[test]
    fn roundtrip_and_sanitize() {
        let mut c = Config::default();
        c.appearance.font_size = 900.0;
        c.terminal.cursor = "weird".into();
        c.sanitize();
        assert_eq!(c.appearance.font_size, 32.0);
        assert_eq!(c.terminal.cursor, "block");
        let text = toml::to_string_pretty(&c).unwrap();
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back, c);
    }

    #[test]
    fn aetheris_panel_widths_roundtrip() {
        // Unset widths stay out of the file (the default layout).
        let c = Config::default();
        let text = toml::to_string_pretty(&c).unwrap();
        assert!(!text.contains("rail_width") && !text.contains("inspector_width"));
        // Dragged widths survive a save and a reload.
        let mut c = Config::default();
        c.aetheris.rail_width = Some(312.0);
        c.aetheris.inspector_width = Some(455.0);
        let text = toml::to_string_pretty(&c).unwrap();
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back.aetheris.rail_width, Some(312.0));
        assert_eq!(back.aetheris.inspector_width, Some(455.0));
        // Garbage becomes the default (or a sane bound).
        let mut c: Config =
            toml::from_str("[aetheris]\nrail_width = -5.0\ninspector_width = 1e9\n").unwrap();
        c.sanitize();
        assert_eq!(c.aetheris.rail_width, None);
        assert_eq!(c.aetheris.inspector_width, Some(4000.0));
    }

    #[test]
    fn link_defaults() {
        let l = Link::default();
        assert!(!l.enabled);
        assert_eq!(l.port, 47820);
        assert_eq!(l.download_dir, "");
        assert!(l.clipboard_auto && l.call_pause_media && l.low_battery_toast);
        assert!(l.notif_blocked_apps.is_empty());
        assert!(l.disabled_links().is_empty());
        assert_eq!(l.kdeconnect, "");
    }

    #[test]
    fn old_link_section_still_loads() {
        // A 4.13 config: only `enabled` under [link].
        let c: Config = toml::from_str("[link]\nenabled = true\n").unwrap();
        assert!(c.link.enabled);
        assert_eq!(c.link.port, 47820);
        assert!(c.link.clipboard_auto);
        // No [link] at all.
        let c: Config = toml::from_str("[wm]\ngaps_in = 3\n").unwrap();
        assert_eq!(c.link, Link::default());
    }

    #[test]
    fn link_roundtrip() {
        let mut c = Config::default();
        c.link.enabled = true;
        c.link.port = 47900;
        c.link.download_dir = "~/Phone".into();
        c.link.clipboard_auto = false;
        c.link.notif_blocked_apps = vec!["com.whatsapp".into(), "Gmail".into()];
        c.link.disable_bt = true;
        c.link.disable_relay = true;
        c.link.kdeconnect = "off".into();
        let text = toml::to_string_pretty(&c).unwrap();
        assert!(text.contains("[link]"));
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back, c);
    }

    #[test]
    fn link_daemon_env() {
        let mut l = Link::default();
        let env = l.daemon_env("/home/u");
        assert!(env.contains("EDEX_LINK_PORT=47820\n"));
        assert!(env.contains("EDEX_LINK_DISABLE=\n"));
        assert!(!env.contains("DOWNLOAD"));
        l.disable_lan = true;
        l.disable_p2p = true;
        l.disable_relay = true;
        l.download_dir = "~/Phone \"files\"".into();
        let env = l.daemon_env("/home/u/");
        assert!(env.contains("EDEX_LINK_DISABLE=lan,p2p,relay\n"));
        assert!(env.contains("EDEX_LINK_DOWNLOAD_DIR=\"/home/u/Phone \\\"files\\\"\"\n"));
    }

    #[test]
    fn link_blocked_apps() {
        let l = Link {
            notif_blocked_apps: vec!["com.whatsapp".into(), " gmail ".into()],
            ..Default::default()
        };
        assert!(l.notif_blocked("com.whatsapp", "WhatsApp"));
        assert!(l.notif_blocked("com.google.android.gm", "Gmail"));
        assert!(!l.notif_blocked("org.thoughtcrime.securesms", "Signal"));
    }

    #[test]
    fn sanitize_link() {
        let mut c = Config::default();
        c.link.port = 80;
        c.link.kdeconnect = "maybe".into();
        c.sanitize();
        assert_eq!(c.link.port, 47820);
        assert_eq!(c.link.kdeconnect, "");
    }
}
