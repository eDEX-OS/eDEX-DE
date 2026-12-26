//! Keyboard and pointer routing for the canvas and overlay surfaces.

use std::time::{Duration, Instant};

use platform::{button, Cursor, KeyInput, Platform, SurfaceId, SurfaceRole};
use ui::{
    hit::{HitTarget, PanelItem, ResizeHandle, StatusItem},
    keyboard::{action_for_keysym, find_key, KeyAction, ROWS},
    overlays::notifications::{HIT_CLEAR_ALL, HIT_DND_HOUR, HIT_DND_MORNING, HIT_TOGGLE_DND},
    panels::terminal_view,
    state::{OverlayKind, PanelFocus},
};
use xkbcommon::xkb::keysyms as ks;

use crate::{app::App, events::AppEvent};

const DOUBLE_CLICK: Duration = Duration::from_millis(400);

pub fn term_mods(m: platform::Modifiers) -> terminal::Modifiers {
    terminal::Modifiers {
        ctrl: m.ctrl,
        alt: m.alt,
        shift: m.shift,
        logo: m.logo,
    }
}

// ─── Keyboard ───────────────────────────────────────────────────────────────

pub fn key(app: &mut App, platform: &mut Platform<AppEvent>, surface: SurfaceId, key: KeyInput) {
    // Physical keys light up the on-screen keyboard.
    if light_key(&mut app.state.keyboard, &key) {
        app.mark_canvas_dirty();
    }
    if !key.pressed {
        return;
    }
    // Wispr Flow's paste chord (Ctrl+V, then Ctrl+Shift+V for terminals) while its dictation is
    // being transcribed: eDEX types that transcript itself (see `wispr`).
    let m = key.modifiers;
    if m.ctrl
        && !m.alt
        && !m.logo
        && matches!(key.keysym, ks::KEY_v | ks::KEY_V)
        && crate::wispr::swallow_paste_chord(app)
    {
        return;
    }
    // An inline reply typed in a phone toast (the toast surface holds the keyboard meanwhile).
    if crate::link::replying(app) && platform.surface_role(surface) == Some(SurfaceRole::Toast) {
        crate::link::reply_key(app, platform, &key);
        return;
    }
    if platform.surface_role(surface) == Some(SurfaceRole::Overlay) || app.state.overlay.is_some() {
        crate::overlays::key(app, platform, &key);
        app.mark_overlay_dirty();
        return;
    }
    shell_key(app, platform, &key);
}

/// Light (press) or unlight (release) the on-screen key for a physical key; `true` if one changed.
fn light_key(kb: &mut ui::keyboard::KeyboardState, key: &KeyInput) -> bool {
    let Some(pos) = action_for_keysym(key.keysym, key.text.as_deref()).and_then(find_key) else {
        return false;
    };
    if key.pressed {
        kb.pressed.insert(pos);
    } else {
        kb.pressed.remove(&pos);
    }
    true
}

/// The keyboard left one of eDEX's surfaces (canvas or overlay): keys held now are released
/// where eDEX never sees it, so none may stay lit on the on-screen keyboard.
pub fn keyboard_left(kb: &mut ui::keyboard::KeyboardState) {
    kb.pressed.clear();
}

/// Keys for the shell itself: terminal and file panel (classic canvas or drop-down terminal).
/// A key event as a shortcut string ("CTRL+SHIFT+T"), as Settings → Hotkeys writes them.
pub fn combo_of(key: &KeyInput) -> String {
    let m = key.modifiers;
    let name = match key.keysym {
        ks::KEY_ISO_Left_Tab => "Tab".to_string(),
        k => xkbcommon::xkb::keysym_get_name(xkbcommon::xkb::Keysym::from(k)),
    };
    let mut parts = Vec::new();
    if m.logo {
        parts.push("SUPER");
    }
    if m.ctrl {
        parts.push("CTRL");
    }
    if m.alt {
        parts.push("ALT");
    }
    if m.shift {
        parts.push("SHIFT");
    }
    let mut s = parts.join("+");
    if !s.is_empty() {
        s.push('+');
    }
    s.push_str(&name);
    settings::hotkeys::normalize(&s)
}

pub fn shell_key(app: &mut App, platform: &mut Platform<AppEvent>, key: &KeyInput) {
    if !app.state.boot.done {
        app.state.boot.skip();
        app.mark_canvas_dirty();
        return;
    }
    // Escape closes a classic panel's "+" menu or System section editor first.
    if key.keysym == ks::KEY_Escape && crate::panels::dismiss(app) {
        return;
    }
    // The Aetheris composer in a classic panel tab has the keyboard (Escape leaves it).
    if app.state.focus == PanelFocus::Aetheris {
        crate::panels::composer_key(app, platform, key);
        return;
    }
    if app.state.focus == PanelFocus::Notes {
        crate::notes::key(app, platform, key);
        return;
    }
    let m = key.modifiers;
    // eDEX shell shortcuts (editable in Settings → Hotkeys).
    if let Some(action) = app.config.hotkeys.shell_action_for(&combo_of(key)) {
        match action {
            "new-tab" => {
                if let Err(e) = app.terminal.new_tab() {
                    tracing::warn!("new tab: {e:#}");
                }
                app.state.focus = PanelFocus::Terminal;
                app.mark_canvas_dirty();
            }
            "close-tab" => close_tab(app, app.terminal.active_index()),
            "copy" => {
                if let Some(text) = app.terminal.selection_text() {
                    platform.copy_to_clipboard(text);
                }
            }
            "paste" => platform.request_paste(),
            "switch-panel" => {
                app.state.focus = match app.state.focus {
                    PanelFocus::Terminal => PanelFocus::Filesystem,
                    PanelFocus::Filesystem
                    | PanelFocus::Aetheris
                    | PanelFocus::Notes
                    | PanelFocus::Link => PanelFocus::Terminal,
                };
                app.mark_canvas_dirty();
            }
            "keyboard" => {
                app.config.appearance.keyboard_visible = !app.config.appearance.keyboard_visible;
                app.commit_config(platform, false);
            }
            "next-tab" => {
                app.terminal.next_tab();
                app.mark_canvas_dirty();
            }
            "prev-tab" => {
                app.terminal.prev_tab();
                app.mark_canvas_dirty();
            }
            _ => {}
        }
        return;
    }
    if m.alt && !m.ctrl && (ks::KEY_1..=ks::KEY_9).contains(&key.keysym) {
        let idx = (key.keysym - ks::KEY_1) as usize;
        if idx < app.terminal.len() {
            app.terminal.switch(idx);
            app.mark_canvas_dirty();
        }
        return;
    }
    if m.shift && !m.ctrl {
        match key.keysym {
            ks::KEY_Page_Up => {
                app.terminal.scroll(app.terminal.grid_size().1 as i32 - 1);
                app.mark_canvas_dirty();
                return;
            }
            ks::KEY_Page_Down => {
                app.terminal
                    .scroll(-(app.terminal.grid_size().1 as i32 - 1));
                app.mark_canvas_dirty();
                return;
            }
            _ => {}
        }
    }
    match app.state.focus {
        PanelFocus::Filesystem => filesystem_key(app, key),
        PanelFocus::Aetheris => crate::panels::composer_key(app, platform, key),
        PanelFocus::Notes => crate::notes::key(app, platform, key),
        PanelFocus::Link => crate::link::key(app, platform, key),
        PanelFocus::Terminal => {
            if app.terminal.active_exited()
                && matches!(key.keysym, ks::KEY_Return | ks::KEY_KP_Enter)
            {
                close_tab(app, app.terminal.active_index());
                return;
            }
            if app
                .terminal
                .key_press(key.keysym, key.text.as_deref(), term_mods(m))
            {
                app.mark_canvas_dirty();
            }
        }
    }
}

fn filesystem_key(app: &mut App, key: &KeyInput) {
    let fs = &mut app.state.filesystem;
    match key.keysym {
        ks::KEY_Up | ks::KEY_k => fs.navigate_up(),
        ks::KEY_Down | ks::KEY_j => fs.navigate_down(),
        ks::KEY_Page_Up => fs.page(-1),
        ks::KEY_Page_Down => fs.page(1),
        ks::KEY_Return | ks::KEY_KP_Enter | ks::KEY_l => {
            let selected = fs.selected;
            if let Some(e) = fs.entries.get(selected) {
                if e.is_dir {
                    fs.enter_selected();
                } else {
                    ui::filesystem::open_external(&e.path);
                }
            }
        }
        ks::KEY_BackSpace | ks::KEY_Left | ks::KEY_h => fs.go_parent(),
        ks::KEY_period => fs.toggle_dotfiles(),
        ks::KEY_F5 | ks::KEY_r => fs.refresh(),
        ks::KEY_Home | ks::KEY_asciitilde => {
            if let Some(home) = std::env::var_os("HOME") {
                // Keep the panel's settings (dotfiles shown or not).
                fs.cwd = home.into();
                fs.selected = 0;
                fs.scroll_offset = 0;
                fs.refresh();
            }
        }
        ks::KEY_t => {
            let cwd = fs.cwd.clone();
            open_terminal_at(app, cwd);
            return;
        }
        ks::KEY_Escape | ks::KEY_Tab => {
            app.state.focus = PanelFocus::Terminal;
        }
        _ => return,
    }
    app.mark_canvas_dirty();
}

/// Right-click on visible row `i` (already selected): open the FILESYSTEM context menu when
/// it is a file and a phone is paired; false otherwise (the plain right-click action runs).
pub(crate) fn open_fs_menu(app: &mut App, i: usize) -> bool {
    let fs = &app.state.filesystem;
    let is_dir = match fs.entries.get(fs.selected) {
        Some(e) => e.is_dir,
        None => return false,
    };
    let paired = app.state.link.paired.is_some();
    if is_dir || !paired {
        return false;
    }
    let items = ui::filesystem::menu_items(is_dir, paired);
    app.state.filesystem.menu = Some(ui::filesystem::FsMenu { row: i, items });
    true
}

/// Row `k` of the FILESYSTEM context menu (opened on the selected entry).
pub(crate) fn fs_menu_action(app: &mut App, menu: &ui::filesystem::FsMenu, k: usize) {
    let fs = &app.state.filesystem;
    let Some(entry) = fs.entries.get(fs.selected).cloned() else {
        return;
    };
    match menu.items.get(k) {
        Some(ui::filesystem::FsMenuItem::SendToPhone) => {
            // The marked files when the entry is one of them, else just this one.
            let paths: Vec<std::path::PathBuf> = if fs.marked.contains(&entry.path) {
                fs.marked.iter().filter(|p| p.is_file()).cloned().collect()
            } else {
                vec![entry.path.clone()]
            };
            crate::link::send_files(app, &paths);
        }
        Some(ui::filesystem::FsMenuItem::Open) => {
            if entry.is_dir {
                app.state.filesystem.enter_selected();
            } else {
                ui::filesystem::open_external(&entry.path);
            }
        }
        Some(ui::filesystem::FsMenuItem::TerminalHere) => {
            let cwd = if entry.is_dir {
                entry.path.clone()
            } else {
                app.state.filesystem.cwd.clone()
            };
            open_terminal_at(app, cwd);
        }
        None => {}
    }
}

fn open_terminal_at(app: &mut App, cwd: std::path::PathBuf) {
    let mut cfg = crate::app_terminal_config(app);
    cfg.working_directory = Some(cwd);
    app.terminal.set_config(cfg);
    if let Err(e) = app.terminal.new_tab() {
        tracing::warn!("new tab: {e:#}");
    }
    app.terminal.set_config(crate::app_terminal_config(app));
    app.state.focus = PanelFocus::Terminal;
    app.mark_canvas_dirty();
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowAction {
    Focus,
    Minimize,
    Restore,
    ToggleMaximize,
    Close,
}

/// Apply a window control through Hyprland; the resulting events refresh the tab strip.
pub fn window_action(app: &mut App, address: &str, action: WindowAction) {
    let Some(h) = &app.hypr else {
        return;
    };
    let result = match action {
        WindowAction::Focus => h.focus_window(address),
        WindowAction::Minimize => h.minimize_window(address),
        WindowAction::Restore => match app.hypr_state.active_workspace_of(None) {
            Some(ws) => h.restore_window(address, ws),
            None => Ok(()),
        },
        WindowAction::ToggleMaximize => h
            .focus_window(address)
            .and_then(|_| h.toggle_maximized(address)),
        WindowAction::Close => h.close_window(address),
    };
    if let Err(e) = result {
        tracing::warn!("window {action:?} {address}: {e:#}");
    }
}

pub fn close_tab(app: &mut App, index: usize) {
    if app.terminal.len() <= 1 {
        // Closing the last tab replaces it with a fresh shell.
        let _ = app.terminal.close_tab(index);
        if let Err(e) = app.terminal.new_tab() {
            tracing::warn!("new tab: {e:#}");
        }
    } else if let Err(e) = app.terminal.close_tab(index) {
        tracing::warn!("close tab: {e:#}");
    }
    app.mark_canvas_dirty();
}

/// Inject an on-screen keyboard press into the terminal.
fn onscreen_key(app: &mut App, platform: &mut Platform<AppEvent>, row: usize, col: usize) {
    let Some(def) = ROWS.get(row).and_then(|r| r.get(col)) else {
        return;
    };
    let kb = &mut app.state.keyboard;
    match def.action {
        KeyAction::Shift => {
            kb.sticky_shift = !kb.sticky_shift;
            return;
        }
        KeyAction::Ctrl => {
            kb.sticky_ctrl = !kb.sticky_ctrl;
            return;
        }
        KeyAction::Alt => {
            kb.sticky_alt = !kb.sticky_alt;
            return;
        }
        KeyAction::Super => return,
        KeyAction::CapsLock => {
            kb.caps_lock = !kb.caps_lock;
            return;
        }
        _ => {}
    }
    let shift = kb.sticky_shift || kb.shift;
    let mods = terminal::Modifiers {
        ctrl: kb.sticky_ctrl || kb.ctrl,
        alt: kb.sticky_alt || kb.alt,
        shift,
        logo: false,
    };
    let (keysym, text) = match def.action {
        KeyAction::Char(c) => {
            let ch = if shift ^ (kb.caps_lock && c.is_ascii_alphabetic()) {
                def.shifted.chars().next().unwrap_or(c.to_ascii_uppercase())
            } else {
                c
            };
            (
                xkbcommon::xkb::utf32_to_keysym(ch as u32).raw(),
                Some(ch.to_string()),
            )
        }
        KeyAction::Escape => (ks::KEY_Escape, None),
        KeyAction::Tab => (ks::KEY_Tab, None),
        KeyAction::Backspace => (ks::KEY_BackSpace, None),
        KeyAction::Enter => (ks::KEY_Return, None),
        KeyAction::Space => (ks::KEY_space, Some(" ".to_string())),
        KeyAction::Up => (ks::KEY_Up, None),
        KeyAction::Down => (ks::KEY_Down, None),
        KeyAction::Left => (ks::KEY_Left, None),
        KeyAction::Right => (ks::KEY_Right, None),
        _ => return,
    };
    kb.sticky_shift = false;
    kb.sticky_ctrl = false;
    kb.sticky_alt = false;
    let input = KeyInput {
        keysym,
        raw_code: 0,
        text,
        pressed: true,
        repeat: false,
        modifiers: platform::Modifiers {
            ctrl: mods.ctrl,
            alt: mods.alt,
            shift: mods.shift,
            logo: false,
            caps_lock: kb.caps_lock,
            num_lock: false,
        },
    };
    if app.state.overlay.is_some() {
        crate::overlays::key(app, platform, &input);
        app.mark_overlay_dirty();
    } else if app.state.focus == PanelFocus::Filesystem {
        filesystem_key(app, &input);
    } else if app.state.focus == PanelFocus::Aetheris {
        crate::panels::composer_key(app, platform, &input);
    } else if app.state.focus == PanelFocus::Notes {
        crate::notes::key(app, platform, &input);
    } else {
        app.terminal.key_press(keysym, input.text.as_deref(), mods);
    }
    app.mark_canvas_dirty();
}

// ─── Pointer ────────────────────────────────────────────────────────────────

pub fn hit_at(app: &App, surface: SurfaceId, x: f64, y: f64) -> HitTarget {
    hit(app, surface, x, y)
}

fn hit(app: &App, surface: SurfaceId, x: f64, y: f64) -> HitTarget {
    app.hits
        .get(&surface)
        .map(|h| h.resolve(x as f32, y as f32))
        .unwrap_or(HitTarget::None)
}

fn terminal_cell(app: &App, surface: SurfaceId, x: f64, y: f64) -> Option<(usize, usize)> {
    let shell = app.outputs.iter().find(|o| o.canvas == surface)?;
    let layout = shell.layout.as_ref()?;
    let m = &app.state.metrics;
    let g = terminal_view::grid_rect(layout.terminal, m.line);
    let (cols, rows) = app.terminal.grid_size();
    let col = (((x as f32 - g.x) / m.cell_w).floor().max(0.0) as usize).min(cols.saturating_sub(1));
    let row = (((y as f32 - g.y) / m.cell_h).floor().max(0.0) as usize).min(rows.saturating_sub(1));
    Some((col, row))
}

/// Track the interactive element under the pointer so it can be highlighted (with a short
/// fade in and out, see `App::hover`).
pub fn update_hover(app: &mut App, surface: SurfaceId, x: f64, y: f64) {
    let found = app
        .hits
        .get(&surface)
        .and_then(|h| h.resolve_rect(x as f32, y as f32))
        .filter(|(r, t)| hoverable(*t) && r.w * r.h < 400.0 * 300.0);
    let now = std::time::Instant::now();
    let current = app.hover.map(|(s, r, _)| (s, r));
    let next = found.map(|(r, _)| (surface, r));
    if current == next {
        return;
    }
    if let Some((s, r, _)) = app.hover.take() {
        app.hover_out = Some((s, r, now));
        app.mark_surface_dirty(s);
    }
    if let Some((s, r)) = next {
        app.hover = Some((s, r, now));
        app.mark_surface_dirty(s);
    }
}

pub(crate) fn hoverable(t: HitTarget) -> bool {
    !matches!(
        t,
        HitTarget::None
            | HitTarget::OverlayClose
            | HitTarget::FormArea
            | HitTarget::OverlayPanel
            | HitTarget::TerminalArea
            | HitTarget::FilesystemArea
            | HitTarget::ResizeHandle(_)
            | HitTarget::KeyboardKey(..)
            | HitTarget::Toast(_)
    )
}

/// Move a panel boundary to output x `gx` while a resize handle is dragged.
pub fn resize_drag(
    app: &mut App,
    platform: &mut Platform<AppEvent>,
    handle: ResizeHandle,
    gx: f32,
) {
    let Some(layout) = app.primary().and_then(|o| o.layout.as_ref()) else {
        return;
    };
    let frac = layout.split_from_x(gx);
    match handle {
        ResizeHandle::FsTerminal => app.config.layout.fs_split = frac.clamp(0.08, 0.5),
        ResizeHandle::TerminalSysinfo => app.config.layout.sysinfo_split = frac.clamp(0.5, 0.95),
    }
    app.state.layout_cfg.fs_split = app.config.layout.fs_split;
    app.state.layout_cfg.sysinfo_split = app.config.layout.sysinfo_split;
    app.relayout(platform);
}

pub fn pointer_motion(
    app: &mut App,
    platform: &mut Platform<AppEvent>,
    surface: SurfaceId,
    x: f64,
    y: f64,
) {
    let role = platform.surface_role(surface);
    if app.fs_press.is_some() {
        crate::dnd::motion(app, platform, surface, x, y);
    }
    update_hover(app, surface, x, y);
    // Resize handles live on their own Top-layer surfaces: drag in output coordinates.
    if role == Some(SurfaceRole::Strip) && app.handle_of(surface).is_some() {
        if let Some(handle) = app.state.resize.dragging {
            // Coalesced: applied once per frame (see `App::step_resize`).
            app.pending_split = Some((handle, app.drag_origin_x + x as f32));
        } else {
            let h = app.handle_of(surface);
            if app.state.resize.hover != h {
                app.state.resize.hover = h;
                app.mark_canvas_dirty();
            }
        }
        platform.set_cursor(Cursor::ColResize);
        return;
    }
    if role != Some(SurfaceRole::Canvas) {
        let t = hit(app, surface, x, y);
        if role == Some(SurfaceRole::Overlay) && app.state.overlay == Some(OverlayKind::AetherisApp)
        {
            if let Some(c) = crate::aetheris_ui::splitter_motion(app, t, x) {
                platform.set_cursor(c);
                return;
            }
        }
        platform.set_cursor(if matches!(t, HitTarget::None | HitTarget::OverlayPanel) {
            Cursor::Default
        } else {
            Cursor::Pointer
        });
        return;
    }
    // Resize drag in progress.
    if let Some(handle) = app.state.resize.dragging {
        app.pending_split = Some((handle, app.drag_origin_x + x as f32));
        return;
    }
    let target = hit(app, surface, x, y);
    let mut dirty = false;
    let hover_key = if let HitTarget::KeyboardKey(r, c) = target {
        Some((r, c))
    } else {
        None
    };
    if app.state.keyboard.hover != hover_key {
        app.state.keyboard.hover = hover_key;
        dirty = true;
    }
    let hover_handle = if let HitTarget::ResizeHandle(h) = target {
        Some(h)
    } else {
        None
    };
    if app.state.resize.hover != hover_handle {
        app.state.resize.hover = hover_handle;
        dirty = true;
    }
    platform.set_cursor(match target {
        HitTarget::ResizeHandle(_) => Cursor::ColResize,
        HitTarget::TerminalArea => Cursor::Text,
        HitTarget::None | HitTarget::FilesystemArea => Cursor::Default,
        _ => Cursor::Pointer,
    });
    if app.button_held && target == HitTarget::TerminalArea {
        if let Some((col, row)) = terminal_cell(app, surface, x, y) {
            app.terminal
                .mouse_motion(col, row, term_mods(platform.modifiers()), true);
            dirty = true;
        }
    }
    if dirty {
        app.mark_canvas_dirty();
    }
}

pub fn pointer_button(
    app: &mut App,
    platform: &mut Platform<AppEvent>,
    surface: SurfaceId,
    btn: u32,
    pressed: bool,
    x: f64,
    y: f64,
) {
    let role = platform.surface_role(surface);
    if !pressed {
        if btn == button::LEFT {
            app.button_held = false;
            crate::dnd::release(app);
            if crate::aetheris_ui::splitter_release(app) {
                return;
            }
            if let Some(h) = app.state.resize.dragging.take() {
                // Apply the last position, then let the handle surfaces follow.
                if let Some((handle, gx)) = app.pending_split.take() {
                    resize_drag(app, platform, handle, gx);
                }
                tracing::info!(handle = ?h, "panel resize: end");
                app.relayout(platform);
                app.commit_config(platform, false);
                return;
            }
            if role == Some(SurfaceRole::Canvas) {
                if let Some((col, row)) = terminal_cell(app, surface, x, y) {
                    app.terminal
                        .mouse_release(col, row, btn, term_mods(platform.modifiers()));
                }
            }
        }
        return;
    }
    let target = hit(app, surface, x, y);
    match role {
        Some(SurfaceRole::Overlay) => {
            // With a popover open, a click on another bar item goes straight to that item
            // (switching popovers) instead of only closing this one.
            if app.state.overlay == Some(OverlayKind::Popover)
                && matches!(target, HitTarget::OverlayClose | HitTarget::None)
            {
                if let Some((bar, bar_target, (lx, ly))) = bar_hit_under(app, surface, x, y) {
                    let was = app.popover;
                    app.close_overlay_now(platform);
                    app.popover_just_closed = was.map(|p| (p, std::time::Instant::now()));
                    canvas_click(app, platform, bar, bar_target, btn, lx, ly);
                    app.mark_canvas_dirty();
                    return;
                }
            }
            crate::overlays::click(app, platform, target, btn, x, y);
            app.mark_overlay_dirty();
        }
        Some(SurfaceRole::Toast) => toast_click(app, platform, target),
        Some(SurfaceRole::Dock) => {
            if let HitTarget::Dock(i) = target {
                crate::desktop::dock_click(app, platform, i, btn);
            }
        }
        Some(SurfaceRole::Canvas) | Some(SurfaceRole::Strip) => {
            canvas_click(app, platform, surface, target, btn, x, y)
        }
        _ => {}
    }
}

/// The bar item under (`x`, `y`) of the output that shows `overlay`, if any, with the point in
/// that bar surface's own coordinates.
fn bar_hit_under(
    app: &App,
    overlay: SurfaceId,
    x: f64,
    y: f64,
) -> Option<(SurfaceId, HitTarget, (f64, f64))> {
    let shell = app.outputs.iter().find(|o| o.overlay == Some(overlay))?;
    // The overlay covers the whole output, but the bar surfaces record their hits relative to
    // their own origin: a bar at the bottom edge was never found (clicking another item only
    // closed the popover instead of switching to it).
    let mut surfaces = Vec::new();
    for (s, rect) in shell.chrome.iter().chain(shell.strip.iter()) {
        if let Some(local) = point_in(*rect, x, y) {
            surfaces.push((*s, local));
        }
    }
    surfaces.push((shell.canvas, (x, y)));
    surfaces.into_iter().find_map(|(s, (lx, ly))| {
        let t = hit(app, s, lx, ly);
        matches!(
            t,
            HitTarget::Status(_)
                | HitTarget::Clock
                | HitTarget::Bar(_)
                | HitTarget::Tray(_)
                | HitTarget::Workspace(_)
                | HitTarget::Launcher
        )
        .then_some((s, t, (lx, ly)))
    })
}

/// Output point (`x`, `y`) relative to `rect`'s origin, when it lies inside `rect`.
fn point_in(rect: ui::geometry::Rect, x: f64, y: f64) -> Option<(f64, f64)> {
    rect.contains(x as f32, y as f32)
        .then_some((x - rect.x as f64, y - rect.y as f64))
}

/// Run action `idx` of notification `id` (a toast button, or `edex-de ipc action toast-open`).
/// True when it was an eDEX-internal (Aetheris) action that already resynced the toasts.
pub fn toast_action(app: &mut App, platform: &mut Platform<AppEvent>, id: u32, idx: usize) -> bool {
    let Some(key) = app.store.active_action(id, idx) else {
        return false;
    };
    if let Some(what) = key.strip_prefix("edex:") {
        app.store.dismiss(id);
        crate::status::sync_toasts(app);
        app.sync_toast_surface(platform);
        match what {
            "update" => {
                if let Err(e) = crate::updater::install(app, platform) {
                    crate::status::push_local_notification(app, platform, "Update", &e);
                }
            }
            "restart" => crate::updater::restart(),
            "dnd-overwrite" => crate::dnd::answer(app, "overwrite"),
            "dnd-skip" => crate::dnd::answer(app, "skip"),
            "dnd-cancel" => crate::dnd::answer(app, "cancel"),
            _ => {}
        }
        return true;
    }
    if key.starts_with("link:") {
        crate::link::toast_action(app, platform, id, &key);
        return true;
    }
    if key.starts_with("ae:") {
        app.store.dismiss(id);
        crate::aetheris::notification_action(app, platform, &key);
        crate::status::sync_toasts(app);
        app.sync_toast_surface(platform);
        return true;
    }
    // A `resident` notification (e.g. a media player's prev/next buttons) stays up.
    let resident = app.store.is_resident(id);
    if let Some(s) = &app.notif_server {
        s.emit_action(id, &key);
        if !resident {
            s.emit_closed(id, notifications::server::CLOSE_DISMISSED);
        }
    }
    if !resident {
        app.store.dismiss(id);
    }
    false
}

fn toast_click(app: &mut App, platform: &mut Platform<AppEvent>, target: HitTarget) {
    match target {
        HitTarget::Toast(id) => {
            if app.store.dismiss(id) {
                if let Some(s) = &app.notif_server {
                    s.emit_closed(id, notifications::server::CLOSE_DISMISSED);
                }
                crate::link::toast_closed(app, platform, id, true);
            }
        }
        HitTarget::ToastAction(id, idx) => {
            // (The old id*8+index packing overflowed for Aetheris notification ids, so the
            // Open button resolved to no notification and did nothing.)
            if toast_action(app, platform, id, idx as usize) {
                return;
            }
        }
        _ => return,
    }
    crate::status::sync_toasts(app);
    app.sync_toast_surface(platform);
}

fn canvas_click(
    app: &mut App,
    platform: &mut Platform<AppEvent>,
    surface: SurfaceId,
    target: HitTarget,
    btn: u32,
    x: f64,
    y: f64,
) {
    if !app.state.boot.done {
        app.state.boot.skip();
        app.mark_canvas_dirty();
        return;
    }
    if app.state.overlay.is_some() {
        app.close_overlay(platform);
    }
    // A click outside the open "+" menu or System section editor only closes it.
    let on_menu = matches!(
        target,
        HitTarget::Panel(PanelItem::MenuItem(_) | PanelItem::Add(_))
    );
    let on_edit = matches!(
        target,
        HitTarget::Panel(
            PanelItem::SystemHeader(_)
                | PanelItem::SystemUp(_)
                | PanelItem::SystemDown(_)
                | PanelItem::SystemRemove(_)
                | PanelItem::SystemAdd(_)
                | PanelItem::SystemSettings
        )
    );
    if (app.state.panel_menu.is_some() && !on_menu) || (app.state.system_edit.is_some() && !on_edit)
    {
        crate::panels::dismiss(app);
        return;
    }
    // The FILESYSTEM context menu: a click on a row runs it, anywhere else closes it.
    if let Some(menu) = app.state.filesystem.menu.take() {
        app.mark_canvas_dirty();
        if let HitTarget::FsMenu(k) = target {
            fs_menu_action(app, &menu, k);
        }
        return;
    }
    let now = Instant::now();
    let click_count = match app.last_click {
        Some((t, lx, ly, n))
            if now.duration_since(t) < DOUBLE_CLICK
                && (lx - x).abs() < 4.0
                && (ly - y).abs() < 4.0 =>
        {
            (n + 1).min(3)
        }
        _ => 1,
    };
    app.last_click = Some((now, x, y, click_count));
    // The Aetheris Settings screen in a classic side panel.
    if btn == button::LEFT && crate::panels::ae_settings_click(app, platform, surface, target, x, y)
    {
        return;
    }
    match target {
        HitTarget::TerminalArea => {
            app.state.focus = PanelFocus::Terminal;
            if btn == button::LEFT {
                app.button_held = true;
            }
            if btn == button::MIDDLE {
                platform.request_paste();
            } else if let Some((col, row)) = terminal_cell(app, surface, x, y) {
                app.terminal.mouse_press(
                    col,
                    row,
                    btn,
                    term_mods(platform.modifiers()),
                    click_count,
                );
            }
        }
        HitTarget::TerminalTab(i) => {
            if btn == button::MIDDLE {
                close_tab(app, i);
            } else {
                app.terminal.switch(i);
                app.state.focus = PanelFocus::Terminal;
                app.bring_terminal_forward(platform);
            }
        }
        HitTarget::TerminalTabClose(i) => close_tab(app, i),
        HitTarget::TerminalNewTab => {
            if let Err(e) = app.terminal.new_tab() {
                tracing::warn!("new tab: {e:#}");
            }
            app.state.focus = PanelFocus::Terminal;
            app.bring_terminal_forward(platform);
        }
        HitTarget::AppTab(i) => {
            // Act on Hyprland's live state: a stale view treated a minimized window as
            // visible and focused it on the special workspace, which dims everything else.
            if let Some(sock) = &app.hypr {
                app.hypr_state.resync(sock);
            }
            let addr = app.state.windows.get(i).map(|w| w.address.clone());
            app.update_hypr_view();
            let win = addr.and_then(|a| app.state.windows.iter().find(|w| w.address == a).cloned());
            if let Some(win) = win {
                if btn == button::MIDDLE {
                    window_action(app, &win.address, WindowAction::Close);
                } else if win.minimized {
                    window_action(app, &win.address, WindowAction::Restore);
                } else {
                    window_action(app, &win.address, WindowAction::Focus);
                }
            }
        }
        HitTarget::AppTabClose(i) => {
            if let Some(win) = app.state.windows.get(i).cloned() {
                window_action(app, &win.address, WindowAction::Close);
            }
        }
        HitTarget::WindowMinimize | HitTarget::WindowMaximize | HitTarget::WindowClose => {
            let action = match target {
                HitTarget::WindowMinimize => WindowAction::Minimize,
                HitTarget::WindowMaximize => WindowAction::ToggleMaximize,
                _ => WindowAction::Close,
            };
            if let Some(win) = app.state.windows.iter().find(|w| w.active && !w.minimized) {
                let address = win.address.clone();
                window_action(app, &address, action);
            }
        }
        HitTarget::FilesystemArea => app.state.focus = PanelFocus::Filesystem,
        HitTarget::FsRanger => {
            if let Err(e) = app.open_files(platform, None) {
                crate::status::push_local_notification(app, platform, "Files", &e);
            }
        }
        HitTarget::FsEntry(i) => {
            app.state.focus = PanelFocus::Filesystem;
            let mods = platform.modifiers();
            let fs = &mut app.state.filesystem;
            let before = fs.selected;
            fs.select_visible(i);
            if btn == button::LEFT {
                let path = fs.entries.get(fs.selected).map(|e| e.path.clone());
                if mods.ctrl {
                    // Ctrl+click picks or drops one entry; Shift+click a range.
                    if let Some(p) = &path {
                        if !fs.marked.remove(p) {
                            fs.marked.insert(p.clone());
                        }
                    }
                    return;
                } else if mods.shift {
                    let (a, b) = (before.min(fs.selected), before.max(fs.selected));
                    let range: Vec<_> = fs
                        .entries
                        .get(a..=b.min(fs.entries.len().saturating_sub(1)))
                        .unwrap_or_default()
                        .iter()
                        .map(|e| e.path.clone())
                        .collect();
                    fs.marked.extend(range);
                    return;
                } else if path.as_ref().is_some_and(|p| !fs.marked.contains(p)) {
                    fs.marked.clear();
                }
                if let Some(p) = path {
                    crate::dnd::press(app, surface, x, y, p);
                }
            }
            // A file while a phone is paired: the context menu (with "Send to phone").
            if btn == button::RIGHT && open_fs_menu(app, i) {
                return;
            }
            let fs = &mut app.state.filesystem;
            if btn == button::RIGHT {
                let cwd = fs
                    .entries
                    .get(fs.selected)
                    .filter(|e| e.is_dir)
                    .map(|e| e.path.clone())
                    .unwrap_or_else(|| fs.cwd.clone());
                open_terminal_at(app, cwd);
                return;
            }
            if click_count >= 2 || btn == button::MIDDLE {
                let selected = fs.selected;
                if let Some(e) = fs.entries.get(selected) {
                    if e.is_dir {
                        fs.enter_selected();
                    } else {
                        ui::filesystem::open_external(&e.path);
                    }
                }
            }
        }
        // Handled above (the open menu takes the click).
        HitTarget::FsMenu(_) => {}
        HitTarget::FsBreadcrumb(i) => {
            app.state.focus = PanelFocus::Filesystem;
            app.state.filesystem.go_breadcrumb(i);
        }
        HitTarget::FsParent => app.state.filesystem.go_parent(),
        HitTarget::KeyboardKey(r, c) => onscreen_key(app, platform, r, c),
        HitTarget::ResizeHandle(h) => {
            if btn == button::LEFT {
                // The pointer is the source of truth for the whole drag: remember where the
                // grabbed surface sits (it does not move until release).
                let (ox, _) = app.surface_origin(surface);
                app.drag_origin_x = ox;
                app.state.resize.dragging = Some(h);
                tracing::info!(handle = ?h, x = ox + x as f32, "panel resize: start");
                // Redraw the handle surfaces now: the grabbed one hides its grip.
                app.mark_canvas_dirty();
            }
        }
        HitTarget::Workspace(id) => {
            if let Some(h) = &app.hypr {
                if let Err(e) = h.focus_workspace(id as i32) {
                    tracing::warn!("workspace switch: {e:#}");
                }
            }
        }
        HitTarget::Install => {
            let _ = launcher::runner::spawn_detached("edex-install", true);
        }
        HitTarget::Launcher => app.open_overlay(platform, OverlayKind::Launcher),
        // Clock: the calendar drops down; right-click for the power menu.
        HitTarget::Clock if btn == button::RIGHT => app.open_overlay(platform, OverlayKind::Power),
        HitTarget::Clock => {
            let anchor = popover_anchor(app, surface, target, x);
            crate::popover::open(
                app,
                platform,
                crate::popover::Pop::Calendar,
                anchor.0,
                anchor.1,
            )
        }
        HitTarget::Status(item) => {
            let anchor = popover_anchor(app, surface, target, x);
            status_click(app, platform, item, btn, anchor)
        }
        // Desktop bar: system monitor and (right-click) media drop down like the status icons.
        HitTarget::Bar(ui::hit::BarItem::Sysmon) => {
            let anchor = popover_anchor(app, surface, target, x);
            crate::popover::open(
                app,
                platform,
                crate::popover::Pop::System,
                anchor.0,
                anchor.1,
            )
        }
        HitTarget::Bar(ui::hit::BarItem::Media) if btn == button::RIGHT => {
            let anchor = popover_anchor(app, surface, target, x);
            crate::popover::open(
                app,
                platform,
                crate::popover::Pop::Media,
                anchor.0,
                anchor.1,
            )
        }
        HitTarget::Bar(ui::hit::BarItem::Exclusive) => app.toggle_exclusive(platform),
        HitTarget::Bar(item) => crate::desktop::bar_click(app, platform, item, btn),
        HitTarget::Tray(i) => {
            let anchor = popover_anchor(app, surface, target, x);
            crate::desktop::tray_click(app, platform, i, btn, x as i32, y as i32, Some(anchor))
        }
        HitTarget::Panel(item) => crate::panels::click(app, platform, item, btn),
        // Sidebar widgets and the notification list inside classic panel tabs.
        HitTarget::Sidebar(_) if btn == button::LEFT => {
            crate::panels::sidebar_click(app, platform, surface, target, x, y)
        }
        HitTarget::OverlayItem(HIT_CLEAR_ALL) => {
            crate::overlays::clear_notifications(app, platform)
        }
        HitTarget::OverlayItem(HIT_TOGGLE_DND) => crate::overlays::toggle_dnd(app, platform),
        HitTarget::OverlayItem(HIT_DND_HOUR) => crate::overlays::dnd_timed(app, platform, false),
        HitTarget::OverlayItem(HIT_DND_MORNING) => crate::overlays::dnd_timed(app, platform, true),
        HitTarget::OverlayItem(id) => {
            if let Some(i) =
                ui::overlays::notifications::row_of_hit(id, app.state.notifications.rows.len())
            {
                app.state.notifications.selected = i;
            }
        }
        HitTarget::Sidebar(_) | HitTarget::Dock(_) | HitTarget::Approve(_) => {}
        HitTarget::None
        | HitTarget::OverlayClose
        | HitTarget::FormArea
        | HitTarget::OverlayPanel
        | HitTarget::Toast(_)
        | HitTarget::ToastAction(..) => {}
    }
    app.mark_canvas_dirty();
}

/// Where a popover for the bar item `target` on `surface` goes: the item's horizontal centre
/// and the popover top (negative: distance from the bottom, for a bar at the bottom).
fn popover_anchor(app: &App, surface: SurfaceId, target: HitTarget, x: f64) -> (f32, f32) {
    let rect = app.hits.get(&surface).and_then(|h| h.rect_of(target));
    let ax = rect.map(|r| r.x + r.w / 2.0).unwrap_or(x as f32);
    let top = app
        .active_output_index()
        .and_then(|i| {
            let o = &app.outputs[i];
            o.layout.as_ref().map(|l| {
                if l.is_desktop() {
                    if l.status_bar.y > 0.0 {
                        -(o.size.1 as f32 - l.status_bar.y)
                    } else {
                        l.status_bar.bottom()
                    }
                } else {
                    l.top_bar.bottom()
                }
            })
        })
        .unwrap_or(40.0);
    (ax, top)
}

fn status_click(
    app: &mut App,
    platform: &mut Platform<AppEvent>,
    item: StatusItem,
    btn: u32,
    anchor: (f32, f32),
) {
    use crate::forms::{privacy as pv, settings as st};
    use crate::popover::Pop;
    let pop = |app: &mut App, platform: &mut Platform<AppEvent>, p: Pop| {
        crate::popover::open(app, platform, p, anchor.0, anchor.1)
    };
    match item {
        StatusItem::Volume => {
            if btn == button::RIGHT || btn == button::MIDDLE {
                crate::status::audio_request(app, system::SysRequest::AudioToggleMute);
            } else {
                pop(app, platform, Pop::Settings(st::TAB_AUDIO));
            }
        }
        StatusItem::Bluetooth => {
            if btn == button::RIGHT {
                crate::desktop::toggle(app, platform, "bluetooth");
            } else {
                pop(app, platform, Pop::Settings(st::TAB_BLUETOOTH));
            }
        }
        StatusItem::Brightness | StatusItem::Battery => {
            pop(app, platform, Pop::Settings(st::TAB_POWER))
        }
        StatusItem::Network => pop(app, platform, Pop::Settings(st::TAB_NETWORK)),
        StatusItem::Notifications => {
            if btn == button::RIGHT {
                crate::overlays::toggle_dnd(app, platform);
            } else {
                pop(app, platform, Pop::Notifications);
            }
        }
        StatusItem::Tailscale => pop(app, platform, Pop::Privacy(pv::TAB_TAILSCALE)),
        StatusItem::Vpn => pop(app, platform, Pop::Privacy(pv::TAB_VPN)),
        StatusItem::Fingerprint | StatusItem::Microphone | StatusItem::Camera => {
            pop(app, platform, Pop::Privacy(pv::TAB_DEVICES))
        }
        StatusItem::Tor => pop(app, platform, Pop::Privacy(pv::TAB_TOR)),
        StatusItem::System => pop(app, platform, Pop::System),
        StatusItem::Media => {
            if btn == button::MIDDLE {
                crate::desktop::bar_click(app, platform, ui::hit::BarItem::Media, button::LEFT);
            } else {
                pop(app, platform, Pop::Media)
            }
        }
        StatusItem::Capture => pop(app, platform, Pop::Capture),
        StatusItem::Clipboard => pop(app, platform, Pop::Clipboard),
    }
}

pub fn pointer_axis(
    app: &mut App,
    platform: &mut Platform<AppEvent>,
    surface: SurfaceId,
    _dx: f64,
    dy: f64,
    x: f64,
    y: f64,
) {
    let lines = if dy.abs() < 1.0 {
        0
    } else {
        (dy / 20.0).round() as i32
    }
    .clamp(-10, 10);
    // The chat scrolls by pixels (a wheel click moves a small fixed distance; touchpads glide),
    // so it gets the raw delta before it is rounded to lines.
    let px = dy as f32 * (crate::aetheris_ui::WHEEL_PX / 15.0);
    let role = platform.surface_role(surface);
    if role == Some(SurfaceRole::Overlay)
        && (crate::aetheris_ui::sidebar_on_chat(app)
            || app.state.overlay == Some(ui::state::OverlayKind::AetherisApp))
    {
        let over = app
            .hits
            .get(&surface)
            .map(|h| h.resolve(x as f32, y as f32))
            .unwrap_or(ui::hit::HitTarget::None);
        crate::aetheris_ui::wheel(app, platform, over, px);
        app.mark_overlay_dirty();
        return;
    }
    if matches!(role, Some(SurfaceRole::Canvas) | Some(SurfaceRole::Strip)) {
        let side = app
            .outputs
            .iter()
            .find(|o| o.canvas == surface)
            .and_then(|o| o.layout.as_ref())
            .and_then(|l| {
                if l.filesystem.contains(x as f32, y as f32) {
                    Some(true)
                } else if l.sysinfo.contains(x as f32, y as f32) {
                    Some(false)
                } else {
                    None
                }
            });
        if let Some(left) = side {
            if crate::panels::scroll(app, left, lines, px) {
                return;
            }
        }
    }
    if lines == 0 {
        return;
    }
    let target = hit(app, surface, x, y);
    match platform.surface_role(surface) {
        Some(SurfaceRole::Overlay) => {
            crate::overlays::scroll(app, lines);
            app.mark_overlay_dirty();
        }
        // The classic canvas and the desktop bar strip (volume, brightness, workspaces, tray).
        Some(SurfaceRole::Canvas) | Some(SurfaceRole::Strip) => {
            match target {
                HitTarget::TerminalArea => {
                    if let Some((col, row)) = terminal_cell(app, surface, x, y) {
                        app.terminal.mouse_scroll(
                            col,
                            row,
                            -lines,
                            term_mods(platform.modifiers()),
                        );
                    }
                }
                HitTarget::FilesystemArea | HitTarget::FsEntry(_) => {
                    app.state.filesystem.scroll_by(lines)
                }
                HitTarget::Status(StatusItem::Volume) => {
                    crate::status::audio_request(
                        app,
                        system::SysRequest::AudioAdjustVolume(if lines > 0 { -5 } else { 5 }),
                    );
                }
                HitTarget::Status(StatusItem::Brightness) => {
                    app.system
                        .send(system::SysRequest::BrightnessAdjust(if lines > 0 {
                            -5
                        } else {
                            5
                        }));
                }
                HitTarget::Tray(i) => {
                    if let (Some(item), Some(bus)) = (app.desktop.tray.get(i), &app.bus) {
                        bus.tray(
                            &item.service,
                            desktop_bus::TrayCommand::Scroll {
                                delta: -lines * 120,
                                orientation: desktop_bus::ScrollOrientation::Vertical,
                            },
                        );
                    }
                }
                HitTarget::Workspace(_) => {
                    if let Some(h) = &app.hypr {
                        let _ = h.dispatch(if lines > 0 {
                            "hl.dsp.focus({ workspace = \"e+1\" })"
                        } else {
                            "hl.dsp.focus({ workspace = \"e-1\" })"
                        });
                    }
                }
                _ => return,
            }
            app.mark_canvas_dirty();
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn esc(pressed: bool) -> KeyInput {
        KeyInput {
            keysym: ks::KEY_Escape,
            raw_code: 1,
            text: None,
            pressed,
            repeat: false,
            modifiers: platform::Modifiers::default(),
        }
    }

    #[test]
    fn a_point_over_a_bottom_bar_maps_into_the_bar_surface() {
        use ui::geometry::Rect;
        let bottom = Rect::new(0.0, 1050.0, 1920.0, 30.0);
        assert_eq!(point_in(bottom, 500.0, 1060.0), Some((500.0, 10.0)));
        assert_eq!(point_in(bottom, 500.0, 10.0), None);
        let top = Rect::new(0.0, 0.0, 1920.0, 30.0);
        assert_eq!(point_in(top, 500.0, 10.0), Some((500.0, 10.0)));
        assert_eq!(point_in(top, 500.0, 30.0), None);
    }

    #[test]
    fn a_key_held_when_the_keyboard_leaves_does_not_stay_lit() {
        let mut kb = ui::keyboard::KeyboardState::default();
        // Escape pressed in an overlay closes it; its release goes to whatever gets the
        // keyboard next, never to eDEX.
        assert!(light_key(&mut kb, &esc(true)));
        assert!(!kb.pressed.is_empty());
        keyboard_left(&mut kb);
        assert!(kb.pressed.is_empty());
        // A release that does arrive later is harmless.
        assert!(light_key(&mut kb, &esc(false)));
        assert!(kb.pressed.is_empty());
    }
}
