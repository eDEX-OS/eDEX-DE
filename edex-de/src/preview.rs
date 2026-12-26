//! `edex-de render-preview`: render a look preset with demo data offscreen to a PNG (website
//! screenshots, preset thumbnails, CI artifacts). Needs a GPU or a software Vulkan/GL driver,
//! but no Wayland display.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use anyhow::{bail, Context, Result};
use renderer::{GpuContext, Layer, OffscreenRenderer};
use settings::preset::{Preset, PresetStore};
use ui::{
    shell::{dock_size, render_canvas, render_dock, render_overlay, render_strip},
    state::{OverlayKind, ShellState},
    Metrics, Scene, Theme,
};

use crate::desktop::{apply_look_layout, look_from_preset};

pub struct PreviewOptions {
    pub preset: String,
    pub overlay: Option<OverlayKind>,
    /// Physical pixels.
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub out: PathBuf,
    /// Classic side panel tabs (`filesystem,aetheris`); the last one, or the one marked with
    /// `*`, is active.
    pub left_panels: Option<String>,
    pub right_panels: Option<String>,
    /// System panel sections in order (`cpu,memory,processes`).
    pub system_widgets: Option<String>,
    /// Draw a side panel's "+" menu open: `left` | `right`.
    pub panel_menu: Option<String>,
}

/// Parse a tab list for a preview: (ids, active index). The active tab is marked with `*`,
/// else the last one.
pub fn parse_panels(s: &str) -> (Vec<String>, usize) {
    let mut active = None;
    let ids: Vec<String> = s
        .split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .enumerate()
        .map(|(i, p)| match p.strip_prefix('*') {
            Some(id) => {
                active = Some(i);
                id.to_string()
            }
            None => p.to_string(),
        })
        .collect();
    let active = active.unwrap_or(ids.len().saturating_sub(1));
    (ids, active)
}

/// Apply the preview's panel options to `preset` (sanitised like a stored preset).
pub fn apply_panel_options(preset: &mut Preset, opts: &PreviewOptions) {
    let l = &mut preset.layout;
    if let Some(s) = &opts.left_panels {
        (l.left_panels, l.left_active) = parse_panels(s);
    }
    if let Some(s) = &opts.right_panels {
        (l.right_panels, l.right_active) = parse_panels(s);
    }
    if let Some(s) = &opts.system_widgets {
        l.system_widgets = parse_panels(s).0;
    }
    preset.sanitize();
}

/// `none|left|right|launcher|terminal|cheatsheet|settings`.
pub fn parse_overlay(s: &str) -> Result<Option<OverlayKind>, String> {
    Ok(Some(match s {
        "none" => return Ok(None),
        "left" => OverlayKind::LeftSidebar,
        "right" => OverlayKind::RightSidebar,
        "launcher" => OverlayKind::Launcher,
        "terminal" => OverlayKind::Terminal,
        "cheatsheet" => OverlayKind::Cheatsheet,
        "settings" => OverlayKind::Settings,
        "notifications" => OverlayKind::Notifications,
        "power" => OverlayKind::Power,
        "link" => OverlayKind::LinkApp,
        "aetheris" => OverlayKind::AetherisApp,
        other => return Err(format!("unknown overlay {other:?}")),
    }))
}

/// `WIDTHxHEIGHT`.
pub fn parse_size(s: &str) -> Result<(u32, u32), String> {
    let (w, h) = s
        .split_once(['x', 'X'])
        .ok_or_else(|| format!("expected WIDTHxHEIGHT, got {s:?}"))?;
    let n = |v: &str| {
        v.trim()
            .parse::<u32>()
            .ok()
            .filter(|n| (1..=16384).contains(n))
            .ok_or_else(|| format!("bad dimension {v:?}"))
    };
    Ok((n(w)?, n(h)?))
}

/// Every theme the shell would see, plus the repository's `themes/` for development checkouts
/// (lowest priority).
fn themes() -> BTreeMap<String, Theme> {
    let repo = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../themes"));
    let system = settings::system_share_dir().join("themes");
    let user = settings::user_theme_dir();
    ui::theme::load_themes(&[repo.as_path(), system.as_path(), user.as_path()])
}

/// The theme the shell would use for `preset`: the palette's theme with the preset's glow and
/// accent override (a wallpaper accent needs a wallpaper; previews have none).
pub fn theme_for(preset: &Preset, themes: &BTreeMap<String, Theme>) -> Theme {
    let mut theme = themes
        .get(&preset.palette.theme)
        .cloned()
        .unwrap_or_else(ui::theme::builtin_tron);
    theme.glow = preset.surfaces.glow;
    if let Some(c) = ui::geometry::parse_color(&preset.palette.accent) {
        theme = theme.with_accent(c);
    }
    theme
}

/// The demo shell state for `preset` (what the shell would show with that look applied).
pub fn preview_state(preset: &Preset, theme: Theme, metrics: Metrics) -> ShellState {
    let look = look_from_preset(preset);
    let mut state = ui::demo::state(look, theme, metrics);
    let mut cfg = ui::LayoutConfig::default();
    apply_look_layout(&state.look, metrics.line, &mut cfg);
    state.layout_cfg = cfg;
    // EDEX_PREVIEW_AE=list|thread|settings|tool: which Aetheris screen the preview shows.
    match std::env::var("EDEX_PREVIEW_AE").as_deref() {
        Ok("list") => state.ae.screen = ui::state::AeScreen::List,
        Ok("settings") => state.ae.screen = ui::state::AeScreen::Settings,
        Ok("tool") => state.ae.inspector.tool_tab = true,
        _ => {}
    }
    state
}

/// The scenes the compositor would stack for `state` on a `width`×`height` logical output:
/// the canvas, the classic tab strip, the dock (bottom centre) and the overlay, as
/// (scene, x, y).
pub fn scenes(state: &ShellState, width: f32, height: f32) -> Vec<(Scene, f32, f32)> {
    let (canvas, layout) = render_canvas(state, width, height);
    let mut out = vec![(canvas.scene, 0.0, 0.0)];
    if !state.look.is_desktop() {
        // The centre panel's tab strip is its own surface in the shell (`sync_strip_surfaces`).
        let r = layout.tab_strip;
        let (x, y) = (r.x.round(), r.y.round());
        let (w, h) = (r.w.round().max(1.0), r.h.round().max(1.0));
        out.push((render_strip(state, w, h).scene, x, y));
    }
    if layout.is_desktop() {
        let r = layout.status_bar;
        out.push((ui::shell::render_bar(state, r.w, r.h).scene, r.x, r.y));
    }
    if state.look.is_desktop() && state.look.dock && !state.dock_items.is_empty() {
        let (dw, dh) = dock_size(state);
        let dock = render_dock(state, dw, dh).scene;
        out.push((dock, ((width - dw) / 2.0).round(), height - dh));
    }
    if let Some(o) = render_overlay(state, width, height) {
        out.push((o.scene, 0.0, 0.0));
    }
    out
}

pub fn run(opts: &PreviewOptions) -> Result<()> {
    let store = PresetStore::default();
    let mut preset = store
        .resolve(&opts.preset)
        .with_context(|| format!("preset {:?}", opts.preset))?;
    apply_panel_options(&mut preset, opts);
    let theme = theme_for(&preset, &themes());
    let font = Some(preset.typography.ui_font.clone()).filter(|f| !f.is_empty());
    let mut gpu = GpuContext::new(font);
    let metrics = gpu.metrics(preset.typography.ui_size, preset.typography.mono_size);
    let mut state = preview_state(&preset, theme, metrics);
    state.overlay = opts.overlay;
    // Extra demo states for eDEX Link screenshots: EDEX_PREVIEW_LINK=bt-off,kde,fsmenu,off.
    let extra = std::env::var("EDEX_PREVIEW_LINK").unwrap_or_default();
    for w in extra.split(',').map(str::trim) {
        match w {
            "bt-off" => state.link.bt_adapter = Some(false),
            "kde" => state.link.kde_prompt = true,
            "off" => state.link.enabled = false,
            "fsmenu" => {
                let fs = &mut state.filesystem;
                if let Some(i) = fs.entries.iter().position(|e| !e.is_dir) {
                    fs.selected = i;
                    fs.menu = Some(ui::filesystem::FsMenu {
                        row: i.saturating_sub(fs.scroll_offset),
                        items: ui::filesystem::menu_items(false, state.link.paired.is_some()),
                    });
                }
            }
            _ => {}
        }
    }
    if let Some(side) = &opts.panel_menu {
        state.panel_menu = Some(ui::state::PanelMenu {
            system_insert: None,
            side: if side == "right" {
                ui::hit::PanelSide::Right
            } else {
                ui::hit::PanelSide::Left
            },
            items: preset
                .layout
                .addable_panels()
                .into_iter()
                .map(String::from)
                .collect(),
        });
    }

    let mut target = OffscreenRenderer::new(&mut gpu, opts.width, opts.height, opts.scale)?;
    if let Some(info) = gpu.adapter_info() {
        tracing::info!(adapter = %info, "rendering preview");
    }
    let (lw, lh) = target.logical_size();
    let scenes = scenes(&state, lw, lh);
    let layers: Vec<Layer> = scenes
        .iter()
        .map(|(scene, x, y)| Layer {
            scene,
            x: *x,
            y: *y,
        })
        .collect();
    let pixels = target.render_layers(&mut gpu, &layers)?;
    write_png(&opts.out, opts.width, opts.height, &pixels)
}

fn write_png(path: &Path, width: u32, height: u32, pixels: &[u8]) -> Result<()> {
    if pixels.len() != (width * height * 4) as usize {
        bail!("readback size mismatch");
    }
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    image::save_buffer_with_format(
        path,
        pixels,
        width,
        height,
        image::ExtendedColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .with_context(|| format!("writing {}", path.display()))
}

/// Render a small thumbnail of `preset` with the shell's own GPU context (Settings gallery).
/// `width`×`height` are physical pixels of a 1920×1200 logical screen.
pub fn thumbnail(
    gpu: &mut GpuContext,
    preset: &Preset,
    themes: &BTreeMap<String, Theme>,
    width: u32,
    height: u32,
) -> Result<ui::scene::ImageData> {
    let theme = theme_for(preset, themes);
    let metrics = gpu.metrics(preset.typography.ui_size, preset.typography.mono_size);
    let mut state = preview_state(preset, theme, metrics);
    // Desktop looks are mostly wallpaper when closed: show them with the right sidebar open.
    if preset.is_desktop() {
        state.overlay = Some(OverlayKind::RightSidebar);
    }
    let scale = width as f32 / 1920.0;
    let mut target = OffscreenRenderer::new(gpu, width, height, scale)?;
    let (lw, lh) = target.logical_size();
    let scenes = scenes(&state, lw, lh);
    let layers: Vec<Layer> = scenes
        .iter()
        .map(|(scene, x, y)| Layer {
            scene,
            x: *x,
            y: *y,
        })
        .collect();
    let pixels = target.render_layers(gpu, &layers)?;
    Ok(ui::scene::ImageData::new(width, height, pixels))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_presets_produce_scenes() {
        let dir = tempfile::tempdir().unwrap();
        let store = PresetStore::new(dir.path().join("sys"), dir.path().join("user"));
        let themes =
            ui::theme::load_themes(&[Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../themes"))]);
        let overlays = [
            None,
            Some(OverlayKind::LeftSidebar),
            Some(OverlayKind::RightSidebar),
            Some(OverlayKind::Launcher),
            Some(OverlayKind::Terminal),
            Some(OverlayKind::Cheatsheet),
            Some(OverlayKind::Settings),
        ];
        for (id, _) in settings::preset::BUILTIN {
            let preset = store.resolve(id).unwrap();
            let theme = theme_for(&preset, &themes);
            let mut state = preview_state(&preset, theme, Metrics::default());
            assert_eq!(state.look.is_desktop(), preset.is_desktop(), "{id}");
            for overlay in overlays {
                state.overlay = overlay;
                let layers = scenes(&state, 1920.0, 1200.0);
                let (canvas, _, _) = &layers[0];
                assert!(
                    !canvas.rects.is_empty() && !canvas.texts.is_empty(),
                    "{id}: empty canvas"
                );
                if let Some(kind) = overlay {
                    let (top, _, _) = layers.last().unwrap();
                    assert!(
                        !top.rects.is_empty() || !top.texts.is_empty(),
                        "{id}: empty {kind:?} overlay"
                    );
                }
                for (scene, x, y) in &layers {
                    assert!(*x >= 0.0 && *y >= 0.0);
                    assert!(x + scene.width <= 1920.0 && y + scene.height <= 1200.0);
                }
            }
            let dock = preset.is_desktop() && preset.layout.dock.mode != "off";
            // Classic: the tab strip; desktop: the bar (both are Top-layer surfaces).
            let strip = true;
            state.overlay = None;
            assert_eq!(
                scenes(&state, 1920.0, 1200.0).len(),
                1 + dock as usize + strip as usize,
                "{id}"
            );
        }
    }

    #[test]
    fn classic_panel_previews() {
        let dir = tempfile::tempdir().unwrap();
        let store = PresetStore::new(dir.path().join("sys"), dir.path().join("user"));
        let mut preset = store.resolve("classic").unwrap();
        let opts = PreviewOptions {
            preset: "classic".into(),
            overlay: None,
            width: 1920,
            height: 1200,
            scale: 1.0,
            out: PathBuf::new(),
            left_panels: Some("filesystem,aetheris".into()),
            right_panels: Some("system,agents,*calendar".into()),
            system_widgets: None,
            panel_menu: None,
        };
        apply_panel_options(&mut preset, &opts);
        assert_eq!(preset.layout.left_active, 1);
        assert_eq!(preset.layout.right_panels, ["system", "agents", "calendar"]);
        assert_eq!(preset.layout.right_active, 2);
        let state = preview_state(&preset, ui::theme::builtin_edex(), Metrics::default());
        let (canvas, _) = render_canvas(&state, 1920.0, 1200.0);
        assert!(canvas
            .hits
            .rect_of(ui::hit::HitTarget::Sidebar(ui::hit::SidebarItem::AeInput))
            .is_some());
        assert!(canvas
            .hits
            .rect_of(ui::hit::HitTarget::Sidebar(
                ui::hit::SidebarItem::CalendarNext
            ))
            .is_some());
        assert_eq!(parse_panels("system,*agents").1, 1);
        assert_eq!(parse_panels("").0.len(), 0);
    }

    #[test]
    fn parses_cli_values() {
        assert_eq!(parse_size("1920x1200"), Ok((1920, 1200)));
        assert!(parse_size("0x10").is_err());
        assert!(parse_size("1920").is_err());
        assert_eq!(parse_overlay("right"), Ok(Some(OverlayKind::RightSidebar)));
        assert_eq!(parse_overlay("none"), Ok(None));
        assert!(parse_overlay("bogus").is_err());
    }
}
