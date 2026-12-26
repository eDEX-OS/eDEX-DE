//! Classic layout side panels: tab switching, the "+" menu, removing tabs, the agents list,
//! System section edits, and the sidebar widgets (Aetheris chat, toggles, calendar, media,
//! notifications) when they live in a panel tab. Tab lists, active tabs and the System
//! sections are preset fields; edits are stored like every Look edit ("<preset> (custom)").

use platform::{button, KeyInput, Platform, SurfaceId};
use settings::preset::PresetLayout;
use tracing::warn;
use ui::{
    hit::{HitTarget, PanelItem, PanelSide, SidebarItem},
    state::{PanelFocus, PanelMenu},
};
use xkbcommon::xkb::keysyms as ks;

use crate::{app::App, events::AppEvent};

/// Apply `edit` to the active preset's layout; when it changed something the preset is saved
/// (a built-in becomes "<name> (custom)") and applied. True when the layout changed.
pub fn edit_layout(
    app: &mut App,
    platform: &mut Platform<AppEvent>,
    edit: impl FnOnce(&mut PresetLayout) -> bool,
) -> bool {
    let mut p = app.desktop.preset.clone();
    if !edit(&mut p.layout) {
        return false;
    }
    p.sanitize();
    if p == app.desktop.preset {
        return false;
    }
    let active = app.config.appearance.preset.clone();
    let store = app.desktop.store().clone();
    match store.customise(&active, &p) {
        Ok(id) => {
            let new_preset = id != active;
            app.config.appearance.preset = id;
            crate::desktop::load_preset(app);
            app.commit_config(platform, new_preset);
            true
        }
        Err(e) => {
            warn!("cannot save the panel layout: {e:#}");
            crate::status::push_local_notification(
                app,
                platform,
                "Panels",
                &format!("cannot save the layout: {e:#}"),
            );
            false
        }
    }
}

/// Switch the visible tab without touching the saved preset (only adding or removing tabs is
/// a Look edit; switching back and forth must not create "(custom)" presets).
pub fn select_live(app: &mut App, left: bool, i: usize) {
    if app.desktop.preset.layout.select_panel(left, i) {
        if app.state.animations {
            app.state.motion.page_panel = Some(left);
            app.state.motion.page = Some(ui::motion::Anim::enter(
                std::time::Instant::now(),
                ui::motion::NORMAL,
            ));
        }
        crate::desktop::apply_look(app);
        app.mark_all_dirty();
    }
}

/// The side (left = true) whose list holds `id`.
fn side_of(layout: &PresetLayout, id: &str) -> Option<bool> {
    [true, false]
        .into_iter()
        .find(|&left| layout.panels(left).iter().any(|p| p == id))
}

/// The Aetheris chat is the active tab of a classic side panel.
pub fn chat_shown(app: &App) -> bool {
    !app.state.look.is_desktop()
        && [true, false]
            .into_iter()
            .any(|left| app.state.look.active_panel(left) == "aetheris")
}

/// Which classic side panel shows panel `id` as its active tab.
fn showing(app: &App, id: &str) -> Option<PanelSide> {
    if app.state.look.is_desktop() || app.state.wide_tab_strip {
        return None;
    }
    if app.state.look.active_panel(true) == id {
        Some(PanelSide::Left)
    } else if app.state.look.active_panel(false) == id {
        Some(PanelSide::Right)
    } else {
        None
    }
}

/// Close the "+" menu and the System section editor. True when one was open.
pub fn dismiss(app: &mut App) -> bool {
    let open = app.state.panel_menu.is_some() || app.state.system_edit.is_some();
    app.state.panel_menu = None;
    app.state.system_edit = None;
    if open {
        app.mark_canvas_dirty();
    }
    open
}

/// Leave the composer (keyboard back to the terminal).
fn leave_composer(app: &mut App) {
    if app.state.focus == PanelFocus::Aetheris {
        app.state.focus = PanelFocus::Terminal;
    }
    app.state.ae.editing = false;
}

/// A click on a tab row, menu, agents row or System header.
pub fn click(app: &mut App, platform: &mut Platform<AppEvent>, item: PanelItem, btn: u32) {
    let menu_open = app.state.panel_menu.is_some();
    match item {
        PanelItem::MenuItem(_) | PanelItem::Add(_) => {}
        PanelItem::SystemHeader(_)
        | PanelItem::SystemUp(_)
        | PanelItem::SystemDown(_)
        | PanelItem::SystemRemove(_) => app.state.panel_menu = None,
        _ => {
            dismiss(app);
        }
    }
    match item {
        PanelItem::Tab(side, i) if btn == button::MIDDLE => remove_tab(app, platform, side, i),
        PanelItem::Tab(side, i) => select_live(app, side.is_left(), i),
        PanelItem::TabClose(side, i) => remove_tab(app, platform, side, i),
        PanelItem::Add(side) => {
            app.state.system_edit = None;
            let same = app
                .state
                .panel_menu
                .as_ref()
                .is_some_and(|m| m.side == side);
            app.state.panel_menu = if same && menu_open {
                None
            } else {
                Some(PanelMenu {
                    system_insert: None,
                    side,
                    items: app
                        .desktop
                        .preset
                        .layout
                        .addable_panels()
                        .into_iter()
                        .map(String::from)
                        .collect(),
                })
            };
            // Escape closes the menu: the canvas needs the keyboard for that.
            app.focus_canvas(platform);
        }
        PanelItem::MenuItem(i) => {
            if let Some(menu) = app.state.panel_menu.take() {
                if let (Some(after), Some(id)) = (menu.system_insert, menu.items.get(i)) {
                    let id = id.clone();
                    edit_layout(app, platform, |l| l.insert_system_widget(&id, after));
                } else if let Some(id) = menu.items.get(i) {
                    let id = id.clone();
                    edit_layout(app, platform, |l| l.add_panel(menu.side.is_left(), &id));
                    if id == "notifications" {
                        crate::overlays::refresh_notifications(app);
                    }
                }
            }
        }
        PanelItem::Agent(i) => open_agent(app, platform, i),
        PanelItem::SystemHeader(i) => {
            app.state.system_edit = if btn == button::RIGHT && app.state.system_edit != Some(i) {
                app.focus_canvas(platform);
                Some(i)
            } else {
                None
            };
        }
        PanelItem::SystemUp(i) => {
            if edit_layout(app, platform, |l| l.move_system_widget(i, -1)) {
                app.state.system_edit = Some(i - 1);
            }
        }
        PanelItem::SystemDown(i) => {
            if edit_layout(app, platform, |l| l.move_system_widget(i, 1)) {
                app.state.system_edit = Some(i + 1);
            }
        }
        PanelItem::SystemRemove(i) => {
            app.state.system_edit = None;
            edit_layout(app, platform, |l| l.remove_system_widget(i));
        }
        PanelItem::SystemAdd(i) => {
            app.state.system_edit = None;
            let side = if app.state.look.active_panel(true) == "system" {
                PanelSide::Left
            } else {
                PanelSide::Right
            };
            app.state.panel_menu = Some(PanelMenu {
                system_insert: Some(i),
                side,
                items: app
                    .desktop
                    .preset
                    .layout
                    .hidden_system_widgets()
                    .into_iter()
                    .map(String::from)
                    .collect(),
            });
            app.focus_canvas(platform);
        }
        PanelItem::SystemSettings => {
            app.state.system_edit = None;
            crate::forms::look::open_system_section(app, platform);
        }
        PanelItem::Link(a) => crate::link::click(app, platform, a),
    }
    if !chat_shown(app) {
        leave_composer(app);
    }
    app.mark_canvas_dirty();
}

fn remove_tab(app: &mut App, platform: &mut Platform<AppEvent>, side: PanelSide, i: usize) {
    edit_layout(app, platform, |l| l.remove_panel(side.is_left(), i));
}

/// Open thread `i` of the agents list in the Aetheris chat tab, adding the tab (on the other
/// side from the agents list) when it is not there yet.
fn open_agent(app: &mut App, platform: &mut Platform<AppEvent>, i: usize) {
    crate::aetheris::select_thread(app, i);
    let layout = &app.desktop.preset.layout;
    let prefer_left = side_of(layout, "agents").map(|left| !left).unwrap_or(true);
    edit_layout(app, platform, |l| {
        l.show_panel("aetheris", prefer_left).is_some()
    });
}

/// Clicks on sidebar widgets drawn in a classic panel tab (`surface` is the canvas).
pub fn sidebar_click(
    app: &mut App,
    platform: &mut Platform<AppEvent>,
    surface: SurfaceId,
    target: HitTarget,
    x: f64,
    y: f64,
) {
    let HitTarget::Sidebar(item) = target else {
        return;
    };
    let rect = app.hits.get(&surface).and_then(|h| h.rect_of(target));
    if matches!(
        item,
        SidebarItem::AeInput
            | SidebarItem::AeThread(_)
            | SidebarItem::AeSend
            | SidebarItem::AeStop
            | SidebarItem::AeShare(_)
            | SidebarItem::AeMic
            | SidebarItem::AeItem(_)
            | SidebarItem::AeOption(..)
            | SidebarItem::Ae(_)
    ) {
        crate::aetheris::touch(app);
    }
    match item {
        SidebarItem::NotesArea => {
            crate::notes::click(app, platform, x, y);
            return;
        }
        SidebarItem::AeInput => {
            let metrics = app.state.metrics;
            let ae = &mut app.state.ae;
            ae.caret = match rect {
                // Same wrapping as the composer draws.
                Some(r) => {
                    let cw = ui::widgets::char_w(&metrics);
                    let comp =
                        ui::overlays::aetheris::composer_layout(&ae.input, ae.caret, r.w, cw);
                    ui::overlays::aetheris::composer_index_at(
                        &comp,
                        x as f32 - r.x,
                        y as f32 - r.y,
                        metrics.line,
                        cw,
                    )
                }
                None => ae.input.chars().count(),
            };
            ae.anchor = None;
            ae.editing = true;
            app.state.focus = PanelFocus::Aetheris;
            app.focus_canvas(platform);
        }
        SidebarItem::AeThread(_)
        | SidebarItem::AeSend
        | SidebarItem::AeStop
        | SidebarItem::AeShare(_)
        | SidebarItem::AeMic
        | SidebarItem::AeItem(_)
        | SidebarItem::AeOption(..)
        | SidebarItem::AeScrollUp
        | SidebarItem::AeScrollDown
        | SidebarItem::Ae(_) => crate::aetheris_ui::sidebar_click(app, platform, item),
        _ => crate::desktop::sidebar_click(app, platform, item, x, rect),
    }
    app.mark_canvas_dirty();
}

/// Whether (`x`, `y`) on canvas `surface` is over a classic side panel showing the Aetheris
/// app's Settings screen.
fn ae_settings_at(app: &App, surface: SurfaceId, x: f64, y: f64) -> bool {
    if app.state.ae.screen != ui::state::AeScreen::Settings {
        return false;
    }
    let side = app
        .outputs
        .iter()
        .find(|o| o.canvas == surface)
        .and_then(|o| o.layout.as_ref())
        .and_then(|l| {
            if l.filesystem.contains(x as f32, y as f32) {
                Some(PanelSide::Left)
            } else if l.sysinfo.contains(x as f32, y as f32) {
                Some(PanelSide::Right)
            } else {
                None
            }
        });
    side.is_some() && showing(app, "aetheris") == side
}

/// A click on the Aetheris Settings form in a classic panel; true when it was one.
pub fn ae_settings_click(
    app: &mut App,
    platform: &mut Platform<AppEvent>,
    surface: SurfaceId,
    target: HitTarget,
    x: f64,
    y: f64,
) -> bool {
    if !matches!(target, HitTarget::OverlayItem(_) | HitTarget::FormArea)
        || !ae_settings_at(app, surface, x, y)
    {
        return false;
    }
    // The keyboard comes here (for the text fields and the form's keys).
    app.state.focus = PanelFocus::Aetheris;
    app.focus_canvas(platform);
    crate::forms::click(app, platform, crate::forms::Which::Aetheris, target, x, y);
    app.mark_canvas_dirty();
    true
}

/// Keys while the Aetheris composer in a classic panel has the keyboard. Escape leaves it.
pub fn composer_key(app: &mut App, platform: &mut Platform<AppEvent>, key: &KeyInput) {
    if app.state.ae.screen == ui::state::AeScreen::Settings && chat_shown(app) {
        // Escape goes back to the thread (the composer keeps the keyboard).
        crate::overlays::ae_settings_key(app, platform, key);
        app.mark_canvas_dirty();
        return;
    }
    if key.keysym == ks::KEY_Escape {
        leave_composer(app);
    } else if !chat_shown(app) {
        leave_composer(app);
        crate::input::shell_key(app, platform, key);
        return;
    } else {
        crate::aetheris_ui::composer_key(app, platform, key);
    }
    app.mark_canvas_dirty();
}

/// Mouse wheel over a classic side panel (`left` or right); true when it scrolled something.
pub fn scroll(app: &mut App, left: bool, lines: i32, px: f32) -> bool {
    let side = if left {
        PanelSide::Left
    } else {
        PanelSide::Right
    };
    let id = ["aetheris", "agents", "notifications", "link"]
        .into_iter()
        .find(|id| showing(app, id) == Some(side));
    match id {
        Some("aetheris") if app.state.ae.screen == ui::state::AeScreen::Settings => {
            crate::forms::ae_settings::scroll_px(app, px)
        }
        Some("link") => crate::link::scroll(app, lines),
        Some("aetheris") => crate::aetheris_ui::scroll_chat(&mut app.state.ae, px),
        Some("agents") => {
            let n = app.state.ae.threads.len() as i32;
            app.state.agents_scroll =
                (app.state.agents_scroll as i32 + lines).clamp(0, (n - 1).max(0)) as usize;
        }
        Some("notifications") => {
            let v = &mut app.state.notifications;
            v.selected = (v.selected as i32 + lines).clamp(0, v.rows.len().saturating_sub(1) as i32)
                as usize;
        }
        _ => return false,
    }
    app.mark_canvas_dirty();
    true
}

/// Clipboard or dictated text for the composer in a classic panel tab. `false` when nothing
/// took it (not paired, or the Settings screen while the tab isn't shown), so the caller puts
/// it on the clipboard instead of claiming it was typed.
pub fn paste(app: &mut App, text: &str) -> bool {
    let text: String = text.chars().filter(|c| !c.is_control()).collect();
    if app.state.ae.screen == ui::state::AeScreen::Settings && chat_shown(app) {
        crate::forms::insert_text(app, crate::forms::Which::Aetheris, &text);
        app.mark_canvas_dirty();
        return true;
    }
    let taken = crate::aetheris_ui::paste(app, &text);
    app.mark_canvas_dirty();
    taken
}
