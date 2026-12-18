//! Look presets: complete, layered descriptions of the look and layout (PLAN §3a).
//!
//! Shipped presets live in `/usr/share/edex-de/presets/*.toml` (also compiled in, so a
//! development checkout works without installing), user presets in
//! `~/.config/edex-de/presets/*.toml`. A preset may `extends = "<id>"` another; only the keys it
//! overrides are stored. Resolution deep-merges the chain over [`Preset::default`].

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use toml::{Table, Value};

/// The presets shipped with eDEX-DE (id, file contents).
pub const BUILTIN: [(&str, &str); 4] = [
    ("classic", include_str!("../../share/presets/classic.toml")),
    ("hybrid", include_str!("../../share/presets/hybrid.toml")),
    ("modern", include_str!("../../share/presets/modern.toml")),
    ("minimal", include_str!("../../share/presets/minimal.toml")),
];

/// The preset a fresh install starts with.
pub const DEFAULT_PRESET: &str = "hybrid";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Palette {
    /// One of the colour themes (`themes/*.toml`).
    pub theme: String,
    /// Replace the theme accent with one computed from the wallpaper.
    pub accent_from_wallpaper: bool,
    /// Accent override (`#rrggbb`), empty for the theme's own.
    pub accent: String,
}

impl Default for Palette {
    fn default() -> Self {
        Self {
            theme: "edex".into(),
            accent_from_wallpaper: false,
            accent: "#00d4ff".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Typography {
    pub ui_font: String,
    pub mono_font: String,
    pub heading_font: String,
    pub ui_size: f32,
    pub mono_size: f32,
    pub letter_spacing: f32,
}

impl Default for Typography {
    fn default() -> Self {
        Self {
            ui_font: "JetBrainsMono Nerd Font".into(),
            mono_font: "JetBrainsMono Nerd Font".into(),
            heading_font: "JetBrainsMono Nerd Font".into(),
            ui_size: 14.0,
            mono_size: 13.0,
            letter_spacing: 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Surfaces {
    /// Opacity of shell panels (bar, sidebars, dock): 0..1.
    pub panel_opacity: f32,
    /// Blur behind shell surfaces (Hyprland layer rules).
    pub blur: bool,
    pub blur_passes: u32,
    pub blur_size: u32,
    /// Corner radius of shell panels, in logical pixels.
    pub radius: f32,
    pub border_width: f32,
    /// Border glow 0..1.
    pub glow: f32,
    /// Scanline (CRT) intensity 0..1; 0 = off.
    pub scanlines: f32,
    pub shadows: bool,
}

impl Default for Surfaces {
    fn default() -> Self {
        Self {
            panel_opacity: 0.88,
            blur: true,
            blur_passes: 2,
            blur_size: 6,
            radius: 6.0,
            border_width: 1.0,
            glow: 0.5,
            scanlines: 0.08,
            shadows: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Bar {
    /// `top` | `bottom`
    pub position: String,
    /// Logical pixels; 0 = from the font size.
    pub height: f32,
    /// `edex` (hex markers, mono labels) | `pill` (rounded floating) | `flat`
    pub style: String,
    pub left: Vec<String>,
    pub center: Vec<String>,
    pub right: Vec<String>,
}

/// Every segment a bar can show, in the order the layout editor offers them.
pub const BAR_SEGMENTS: [&str; 13] = [
    "launcher",
    "workspaces",
    "window",
    "clock",
    "media",
    "tray",
    "sysmon",
    "network",
    "bluetooth",
    "volume",
    "brightness",
    "battery",
    "aetheris",
];

impl Default for Bar {
    fn default() -> Self {
        let v = |s: &[&str]| s.iter().map(|x| x.to_string()).collect();
        Self {
            position: "top".into(),
            height: 0.0,
            style: "edex".into(),
            left: v(&["launcher", "workspaces", "window"]),
            center: v(&["clock"]),
            right: v(&[
                "media",
                "tray",
                "sysmon",
                "network",
                "volume",
                "brightness",
                "battery",
                "aetheris",
            ]),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Dock {
    /// `off` | `bottom` | `left`
    pub mode: String,
    pub autohide: bool,
    /// Desktop entry ids.
    pub pinned: Vec<String>,
}

impl Default for Dock {
    fn default() -> Self {
        Self {
            mode: "off".into(),
            autohide: true,
            pinned: [
                "brave-browser",
                "steam",
                "onlyoffice-desktopeditors",
                "org.kde.dolphin",
                "kitty",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
        }
    }
}

/// Every widget a sidebar can hold.
pub const SIDEBAR_WIDGETS: [&str; 9] = [
    "aetheris",
    "sysmon",
    "files",
    "terminal",
    "notifications",
    "calendar",
    "media",
    "quick-toggles",
    "network",
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PresetLayout {
    /// `classic` (the full eDEX canvas) | `desktop` (bar + full-width apps)
    pub mode: String,
    pub bar: Bar,
    pub dock: Dock,
    pub left_sidebar: Vec<String>,
    pub right_sidebar: Vec<String>,
    /// `grid` | `strip`
    pub overview: String,
    /// The eDEX terminal drops down from the bar (SUPER+`) in desktop mode.
    pub dropdown_terminal: bool,
}

impl Default for PresetLayout {
    fn default() -> Self {
        let v = |s: &[&str]| s.iter().map(|x| x.to_string()).collect();
        Self {
            mode: "desktop".into(),
            bar: Bar::default(),
            dock: Dock::default(),
            left_sidebar: v(&["aetheris", "sysmon", "files"]),
            right_sidebar: v(&["quick-toggles", "notifications", "calendar", "media"]),
            overview: "grid".into(),
            dropdown_terminal: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Animations {
    pub enabled: bool,
    /// Global speed multiplier (1 = default, 2 = twice as fast).
    pub speed: f32,
    pub windows: bool,
    pub workspaces: bool,
    pub popups: bool,
    pub sidebars: bool,
    /// `edex` | `spring` | `linear`
    pub curve: String,
}

impl Default for Animations {
    fn default() -> Self {
        Self {
            enabled: true,
            speed: 1.0,
            windows: true,
            workspaces: true,
            popups: true,
            sidebars: true,
            curve: "edex".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HyprLook {
    pub gaps_in: u32,
    pub gaps_out: u32,
    pub border_size: u32,
    pub rounding: u32,
    pub blur: bool,
    pub blur_size: u32,
    pub blur_passes: u32,
    pub shadow: bool,
    /// 0 = off, else the dim strength of inactive windows.
    pub dim_inactive: f32,
    /// `rgba(...)` or `#rrggbb[aa]`; empty = from the palette.
    pub active_border: String,
    pub inactive_border: String,
}

impl Default for HyprLook {
    fn default() -> Self {
        Self {
            gaps_in: 4,
            gaps_out: 8,
            border_size: 2,
            rounding: 6,
            blur: true,
            blur_size: 6,
            blur_passes: 2,
            shadow: false,
            dim_inactive: 0.0,
            active_border: String::new(),
            inactive_border: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PresetPower {
    /// On battery: no blur, no scanlines, no animations.
    pub battery_saver: bool,
}

impl Default for PresetPower {
    fn default() -> Self {
        Self {
            battery_saver: true,
        }
    }
}

/// A fully resolved preset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preset {
    /// Display name.
    pub name: String,
    pub description: String,
    /// Parent preset id (only meaningful in files; resolved presets keep it for reference).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub extends: String,
    pub palette: Palette,
    pub typography: Typography,
    pub surfaces: Surfaces,
    pub layout: PresetLayout,
    pub animations: Animations,
    pub hyprland: HyprLook,
    pub power: PresetPower,
}

impl Default for Preset {
    fn default() -> Self {
        Self {
            name: "Hybrid".into(),
            description: String::new(),
            extends: String::new(),
            palette: Palette::default(),
            typography: Typography::default(),
            surfaces: Surfaces::default(),
            layout: PresetLayout::default(),
            animations: Animations::default(),
            hyprland: HyprLook::default(),
            power: PresetPower::default(),
        }
    }
}

impl Preset {
    pub fn is_desktop(&self) -> bool {
        self.layout.mode == "desktop"
    }

    /// Clamp values into sane ranges.
    pub fn sanitize(&mut self) {
        let s = &mut self.surfaces;
        s.panel_opacity = s.panel_opacity.clamp(0.2, 1.0);
        s.blur_passes = s.blur_passes.clamp(1, 6);
        s.blur_size = s.blur_size.clamp(1, 20);
        s.radius = s.radius.clamp(0.0, 32.0);
        s.border_width = s.border_width.clamp(0.0, 4.0);
        s.glow = s.glow.clamp(0.0, 1.0);
        s.scanlines = s.scanlines.clamp(0.0, 1.0);
        let t = &mut self.typography;
        t.ui_size = t.ui_size.clamp(8.0, 32.0);
        t.mono_size = t.mono_size.clamp(8.0, 32.0);
        t.letter_spacing = t.letter_spacing.clamp(-2.0, 4.0);
        let l = &mut self.layout;
        if !["classic", "desktop"].contains(&l.mode.as_str()) {
            l.mode = "desktop".into();
        }
        if !["top", "bottom"].contains(&l.bar.position.as_str()) {
            l.bar.position = "top".into();
        }
        if !["edex", "pill", "flat"].contains(&l.bar.style.as_str()) {
            l.bar.style = "edex".into();
        }
        l.bar.height = if l.bar.height <= 0.0 {
            0.0
        } else {
            l.bar.height.clamp(20.0, 80.0)
        };
        for list in [&mut l.bar.left, &mut l.bar.center, &mut l.bar.right] {
            list.retain(|s| BAR_SEGMENTS.contains(&s.as_str()));
        }
        for list in [&mut l.left_sidebar, &mut l.right_sidebar] {
            list.retain(|s| SIDEBAR_WIDGETS.contains(&s.as_str()));
        }
        if !["off", "bottom", "left"].contains(&l.dock.mode.as_str()) {
            l.dock.mode = "off".into();
        }
        if !["grid", "strip"].contains(&l.overview.as_str()) {
            l.overview = "grid".into();
        }
        let a = &mut self.animations;
        a.speed = a.speed.clamp(0.25, 4.0);
        if !["edex", "spring", "linear"].contains(&a.curve.as_str()) {
            a.curve = "edex".into();
        }
        let h = &mut self.hyprland;
        h.gaps_in = h.gaps_in.min(64);
        h.gaps_out = h.gaps_out.min(128);
        h.border_size = h.border_size.min(10);
        h.rounding = h.rounding.min(40);
        h.blur_size = h.blur_size.clamp(1, 20);
        h.blur_passes = h.blur_passes.clamp(1, 6);
        h.dim_inactive = h.dim_inactive.clamp(0.0, 1.0);
    }

    /// The look with the battery-saver override applied.
    pub fn for_battery(&self) -> Preset {
        let mut p = self.clone();
        p.surfaces.blur = false;
        p.surfaces.scanlines = 0.0;
        p.surfaces.shadows = false;
        p.hyprland.blur = false;
        p.hyprland.shadow = false;
        p.animations.enabled = false;
        p
    }
}

/// Recursively merge `over` into `base` (tables merge, everything else replaces).
pub fn deep_merge(base: &mut Table, over: &Table) {
    for (k, v) in over {
        match (base.get_mut(k), v) {
            (Some(Value::Table(b)), Value::Table(o)) => deep_merge(b, o),
            _ => {
                base.insert(k.clone(), v.clone());
            }
        }
    }
}

/// The keys of `edited` that differ from `base` (nested tables recurse; arrays compare whole).
pub fn diff(base: &Table, edited: &Table) -> Table {
    let mut out = Table::new();
    for (k, v) in edited {
        match (base.get(k), v) {
            (Some(Value::Table(b)), Value::Table(e)) => {
                let d = diff(b, e);
                if !d.is_empty() {
                    out.insert(k.clone(), Value::Table(d));
                }
            }
            (Some(b), e) if values_equal(b, e) => {}
            _ => {
                out.insert(k.clone(), v.clone());
            }
        }
    }
    out
}

fn values_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        // f32 round trips through TOML floats: compare with a tolerance.
        (Value::Float(x), Value::Float(y)) => (x - y).abs() < 1e-4,
        (Value::Float(x), Value::Integer(y)) | (Value::Integer(y), Value::Float(x)) => {
            (x - *y as f64).abs() < 1e-4
        }
        _ => a == b,
    }
}

fn to_table(p: &Preset) -> Table {
    match Value::try_from(p) {
        Ok(Value::Table(t)) => t,
        _ => Table::new(),
    }
}

/// Summary for the gallery.
#[derive(Debug, Clone, PartialEq)]
pub struct PresetInfo {
    pub id: String,
    pub name: String,
    pub description: String,
    pub builtin: bool,
    pub extends: String,
}

/// Valid preset ids: lowercase letters, digits and dashes.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Shipped and user presets.
#[derive(Debug, Clone)]
pub struct PresetStore {
    pub system_dir: PathBuf,
    pub user_dir: PathBuf,
}

impl Default for PresetStore {
    fn default() -> Self {
        Self {
            system_dir: crate::paths::system_share_dir().join("presets"),
            user_dir: crate::paths::config_dir().join("presets"),
        }
    }
}

impl PresetStore {
    pub fn new(system_dir: PathBuf, user_dir: PathBuf) -> Self {
        Self {
            system_dir,
            user_dir,
        }
    }

    fn raw(&self, id: &str) -> Result<(Table, bool)> {
        if !valid_id(id) {
            bail!("invalid preset id {id:?}");
        }
        let user = self.user_dir.join(format!("{id}.toml"));
        if let Ok(text) = fs::read_to_string(&user) {
            let t: Table =
                toml::from_str(&text).with_context(|| format!("parsing {}", user.display()))?;
            return Ok((t, false));
        }
        let sys = self.system_dir.join(format!("{id}.toml"));
        let text = match fs::read_to_string(&sys) {
            Ok(t) => t,
            Err(_) => BUILTIN
                .iter()
                .find(|(b, _)| *b == id)
                .map(|(_, t)| t.to_string())
                .ok_or_else(|| anyhow!("no preset named {id}"))?,
        };
        Ok((toml::from_str(&text)?, true))
    }

    /// The merged (not yet deserialised) table for `id`, following `extends`.
    fn merged(&self, id: &str, depth: usize) -> Result<Table> {
        if depth > 8 {
            bail!("preset {id}: `extends` chain too deep (cycle?)");
        }
        let (table, _) = self.raw(id)?;
        let mut base = match table.get("extends").and_then(Value::as_str) {
            Some(parent) if !parent.is_empty() => self.merged(parent, depth + 1)?,
            _ => to_table(&Preset::default()),
        };
        deep_merge(&mut base, &table);
        Ok(base)
    }

    /// Resolve a preset by id.
    pub fn resolve(&self, id: &str) -> Result<Preset> {
        let mut t = self.merged(id, 0)?;
        // `extends` describes the file, not the merge: keep the preset's own parent.
        let (own, _) = self.raw(id)?;
        match own.get("extends") {
            Some(v) => t.insert("extends".into(), v.clone()),
            None => t.remove("extends"),
        };
        let mut p: Preset = Value::Table(t)
            .try_into()
            .with_context(|| format!("preset {id}"))?;
        p.sanitize();
        Ok(p)
    }

    /// Resolve, falling back to the default preset (and then built-in defaults).
    pub fn resolve_or_default(&self, id: &str) -> Preset {
        self.resolve(id)
            .or_else(|_| self.resolve(DEFAULT_PRESET))
            .unwrap_or_default()
    }

    /// All presets: shipped first (in gallery order), then user presets by id.
    pub fn list(&self) -> Vec<PresetInfo> {
        let mut out = Vec::new();
        let mut ids: Vec<(String, bool)> = BUILTIN
            .iter()
            .map(|(id, _)| (id.to_string(), true))
            .collect();
        let mut extra = BTreeMap::new();
        for (dir, builtin) in [(&self.system_dir, true), (&self.user_dir, false)] {
            if let Ok(rd) = fs::read_dir(dir) {
                for e in rd.flatten() {
                    let name = e.file_name().to_string_lossy().to_string();
                    if let Some(id) = name.strip_suffix(".toml") {
                        if valid_id(id) && !ids.iter().any(|(i, _)| i == id) {
                            extra.insert(id.to_string(), builtin);
                        }
                    }
                }
            }
        }
        ids.extend(extra);
        for (id, builtin) in ids {
            let user_file = self.user_dir.join(format!("{id}.toml")).exists();
            if let Ok(p) = self.resolve(&id) {
                out.push(PresetInfo {
                    id,
                    name: p.name,
                    description: p.description,
                    builtin: builtin && !user_file,
                    extends: p.extends,
                });
            }
        }
        out
    }

    /// Save `edited` as a user preset `id` that stores only its differences from `extends`.
    pub fn save_user(&self, id: &str, extends: &str, edited: &Preset) -> Result<PathBuf> {
        if !valid_id(id) {
            bail!("invalid preset id {id:?}");
        }
        if extends == id {
            bail!("a preset cannot extend itself");
        }
        let base = to_table(&self.resolve(extends)?);
        let mut d = diff(&base, &to_table(edited));
        d.remove("extends");
        let mut out = Table::new();
        out.insert("extends".into(), Value::String(extends.into()));
        out.insert("name".into(), Value::String(edited.name.clone()));
        d.remove("name");
        deep_merge(&mut out, &d);
        fs::create_dir_all(&self.user_dir)
            .with_context(|| format!("creating {}", self.user_dir.display()))?;
        let path = self.user_dir.join(format!("{id}.toml"));
        let text = format!(
            "# eDEX-DE look preset (only the differences from \"{extends}\" are stored).\n{}",
            toml::to_string_pretty(&out)?
        );
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, text)?;
        fs::rename(&tmp, &path)?;
        Ok(path)
    }

    /// Store an edit of the active preset `active`: built-in presets get a "<name> (custom)"
    /// copy (`<id>-custom`), user presets are updated in place. Returns the id to activate.
    pub fn customise(&self, active: &str, edited: &Preset) -> Result<String> {
        let (table, builtin) = self.raw(active)?;
        if builtin {
            let base = self.resolve(active)?;
            let id = format!("{active}-custom");
            let mut p = edited.clone();
            if p.name == base.name {
                p.name = format!("{} (custom)", base.name);
            }
            self.save_user(&id, active, &p)?;
            Ok(id)
        } else {
            let parent = table
                .get("extends")
                .and_then(Value::as_str)
                .unwrap_or(DEFAULT_PRESET)
                .to_string();
            self.save_user(active, &parent, edited)?;
            Ok(active.to_string())
        }
    }

    /// Reset one field (dotted path such as `surfaces.radius`) of a user preset to its parent.
    pub fn reset_field(&self, id: &str, path: &str) -> Result<()> {
        let (mut table, builtin) = self.raw(id)?;
        if builtin {
            return Ok(());
        }
        let mut parts: Vec<&str> = path.split('.').collect();
        let last = parts.pop().unwrap_or_default();
        let mut cur = &mut table;
        for p in parts {
            match cur.get_mut(p) {
                Some(Value::Table(t)) => cur = t,
                _ => return Ok(()),
            }
        }
        cur.remove(last);
        let path = self.user_dir.join(format!("{id}.toml"));
        fs::write(&path, toml::to_string_pretty(&table)?)?;
        Ok(())
    }

    /// Copy a preset file into the user directory (validating it). Returns the new id.
    pub fn import(&self, file: &Path) -> Result<String> {
        let text =
            fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
        let table: Table = toml::from_str(&text).context("not a TOML preset")?;
        let stem = file
            .file_stem()
            .map(|s| s.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let mut id: String = stem
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        if !valid_id(&id) || BUILTIN.iter().any(|(b, _)| *b == id) {
            id = format!("imported-{}", id.trim_matches('-'));
        }
        let _: Preset = Value::Table(table.clone())
            .try_into()
            .context("the file is not a valid eDEX preset")?;
        fs::create_dir_all(&self.user_dir)?;
        fs::write(self.user_dir.join(format!("{id}.toml")), text)?;
        // Validate the chain now that it is in place.
        if let Err(e) = self.resolve(&id) {
            let _ = fs::remove_file(self.user_dir.join(format!("{id}.toml")));
            return Err(e);
        }
        Ok(id)
    }

    /// Write a self-contained copy of the resolved preset (no `extends`) to `file`.
    pub fn export(&self, id: &str, file: &Path) -> Result<()> {
        let mut p = self.resolve(id)?;
        p.extends.clear();
        fs::write(
            file,
            format!(
                "# eDEX-DE look preset \"{}\" (exported)\n{}",
                p.name,
                toml::to_string_pretty(&p)?
            ),
        )?;
        Ok(())
    }

    /// Delete a user preset.
    pub fn delete(&self, id: &str) -> Result<()> {
        if !valid_id(id) {
            bail!("invalid preset id {id:?}");
        }
        fs::remove_file(self.user_dir.join(format!("{id}.toml")))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, PresetStore) {
        let dir = tempfile::tempdir().unwrap();
        // System dir missing on purpose: the compiled-in presets are used.
        let s = PresetStore::new(dir.path().join("sys"), dir.path().join("user"));
        (dir, s)
    }

    #[test]
    fn builtins_resolve_and_differ() {
        let (_d, s) = store();
        let classic = s.resolve("classic").unwrap();
        let hybrid = s.resolve("hybrid").unwrap();
        let modern = s.resolve("modern").unwrap();
        let minimal = s.resolve("minimal").unwrap();
        assert_eq!(classic.layout.mode, "classic");
        assert_eq!(hybrid.layout.mode, "desktop");
        assert!(modern.surfaces.radius >= 14.0 && modern.layout.dock.mode != "off");
        assert!(!minimal.surfaces.blur && !minimal.animations.enabled);
        assert_eq!(minimal.surfaces.scanlines, 0.0);
        assert!(classic.surfaces.scanlines > hybrid.surfaces.scanlines);
        let names: Vec<String> = s.list().into_iter().map(|i| i.id).collect();
        assert_eq!(names, ["classic", "hybrid", "modern", "minimal"]);
    }

    #[test]
    fn customise_stores_only_differences_and_round_trips() {
        let (_d, s) = store();
        let mut p = s.resolve("hybrid").unwrap();
        p.surfaces.radius = 11.0;
        p.layout.bar.right.retain(|x| x != "tray");
        let id = s.customise("hybrid", &p).unwrap();
        assert_eq!(id, "hybrid-custom");
        let text = fs::read_to_string(s.user_dir.join("hybrid-custom.toml")).unwrap();
        assert!(text.contains("extends = \"hybrid\""));
        assert!(text.contains("radius = 11"));
        assert!(
            !text.contains("gaps_in"),
            "unchanged keys are not stored:\n{text}"
        );
        let back = s.resolve("hybrid-custom").unwrap();
        assert_eq!(back.surfaces.radius, 11.0);
        assert!(!back.layout.bar.right.contains(&"tray".to_string()));
        assert_eq!(back.name, "Hybrid (custom)");
        assert!(
            !s.list()
                .iter()
                .find(|i| i.id == "hybrid-custom")
                .unwrap()
                .builtin
        );
        // Editing the custom preset again updates it in place.
        let mut p2 = back.clone();
        p2.hyprland.gaps_out = 20;
        assert_eq!(s.customise("hybrid-custom", &p2).unwrap(), "hybrid-custom");
        let back2 = s.resolve("hybrid-custom").unwrap();
        assert_eq!(back2.hyprland.gaps_out, 20);
        assert_eq!(back2.surfaces.radius, 11.0);
        // Reset a field back to the parent.
        s.reset_field("hybrid-custom", "surfaces.radius").unwrap();
        assert_eq!(
            s.resolve("hybrid-custom").unwrap().surfaces.radius,
            s.resolve("hybrid").unwrap().surfaces.radius
        );
    }

    #[test]
    fn export_import_round_trip() {
        let (d, s) = store();
        let mut p = s.resolve("modern").unwrap();
        p.palette.theme = "matrix".into();
        s.customise("modern", &p).unwrap();
        let file = d.path().join("My Look.toml");
        s.export("modern-custom", &file).unwrap();
        s.delete("modern-custom").unwrap();
        let id = s.import(&file).unwrap();
        assert_eq!(id, "my-look");
        let back = s.resolve(&id).unwrap();
        assert_eq!(back.palette.theme, "matrix");
        assert_eq!(
            back.surfaces.radius,
            s.resolve("modern").unwrap().surfaces.radius
        );
    }

    #[test]
    fn cycles_and_bad_ids_are_errors() {
        let (_d, s) = store();
        fs::create_dir_all(&s.user_dir).unwrap();
        fs::write(s.user_dir.join("a.toml"), "extends = \"b\"\n").unwrap();
        fs::write(s.user_dir.join("b.toml"), "extends = \"a\"\n").unwrap();
        assert!(s.resolve("a").is_err());
        assert!(s.resolve("../etc").is_err());
        assert_eq!(s.resolve_or_default("a").layout.mode, "desktop");
    }

    #[test]
    fn battery_saver_strips_effects() {
        let p = Preset::default().for_battery();
        assert!(!p.surfaces.blur && !p.hyprland.blur && !p.animations.enabled);
        assert_eq!(p.surfaces.scanlines, 0.0);
    }
}
