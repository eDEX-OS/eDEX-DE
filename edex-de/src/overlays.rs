//! Interaction logic for the overlays: launcher, power menu, notification history, and the
//! settings/privacy forms (whose contents live in `forms`).

use platform::{button, KeyInput, Platform};
use ui::{
    hit::HitTarget,
    overlays::{
        launcher::VISIBLE_RESULTS,
        notifications::{HIT_CLEAR_ALL, HIT_DND_HOUR, HIT_DND_MORNING, HIT_TOGGLE_DND},
    },
    state::{LauncherResult, NotificationRow, OverlayKind, PanelFocus, PowerAction},
};
use xkbcommon::xkb::keysyms as ks;

use crate::{app::App, events::AppEvent};

/// Called right before an overlay surface is created.
pub fn prepare(app: &mut App, kind: OverlayKind) {
    match kind {
        OverlayKind::LinkApp => crate::link::opened(app),
        OverlayKind::AetherisApp => {
            // Typing goes straight to the message box; the thread list refreshes.
            app.state.ae.editing = true;
            crate::aetheris::touch(app);
        }
        OverlayKind::Launcher => {
            app.state.launcher.reset();
            app.providers.opened();
            app.apps = launcher::scan_applications();
            refresh_launcher(app);
        }
        OverlayKind::Power => {
            app.state.power.selected = 0;
            app.state.power.confirm = None;
            let p = &app.sys.power;
            let mut available = vec![PowerAction::Lock, PowerAction::Logout];
            if p.can_suspend || !app.sys.power.profiles.is_empty() {
                available.push(PowerAction::Suspend);
            }
            if p.can_hibernate {
                available.push(PowerAction::Hibernate);
            }
            available.push(PowerAction::Reboot);
            available.push(PowerAction::PowerOff);
            app.state.power.available = available;
        }
        OverlayKind::Notifications => {
            app.store.mark_read();
            refresh_notifications(app);
            app.state.status.unread_notifications = 0;
        }
        OverlayKind::Settings => crate::forms::settings::open(app),
        OverlayKind::Privacy => crate::forms::privacy::open(app),
        OverlayKind::RightSidebar => {
            app.store.mark_read();
            refresh_notifications(app);
            app.state.status.unread_notifications = 0;
            app.system.send(system::SysRequest::AudioQuery);
            app.system.send(system::SysRequest::BrightnessQuery);
            app.system
                .send(system::SysRequest::NetworkQuery { rescan: false });
            app.system.send(system::SysRequest::PowerQuery);
        }
        OverlayKind::Terminal => {
            app.state.focus = ui::state::PanelFocus::Terminal;
            if app.terminal.is_empty() {
                let _ = app.terminal.new_tab();
            }
        }
        OverlayKind::Overview => crate::desktop::prepare_overview(app),
        OverlayKind::Approval => {}
        OverlayKind::Gallery => crate::desktop::prepare_gallery(app),
        OverlayKind::LeftSidebar
        | OverlayKind::Cheatsheet
        | OverlayKind::TrayMenu
        | OverlayKind::Popover => {}
    }
}

pub fn refresh_launcher(app: &mut App) {
    let items = app
        .providers
        .query(&app.state.launcher.query, &app.apps, &app.launch_history);
    let mut results = Vec::with_capacity(items.len());
    for i in &items {
        // Apps get their icon (loaded once per name on the icon worker).
        let icon = match &i.action {
            launcher::providers::Action::LaunchApp(id) => app
                .apps
                .iter()
                .find(|a| &a.id == id)
                .and_then(|a| a.icon.clone())
                .map(|name| {
                    let key = format!("icon:{name}");
                    app.icons.request(
                        &key,
                        crate::icons::IconSource::Named {
                            name,
                            extra_dirs: Vec::new(),
                        },
                        64,
                    );
                    key
                }),
            _ => None,
        };
        results.push(LauncherResult {
            title: i.title.clone(),
            subtitle: i.subtitle.clone(),
            badge: i.kind.badge().to_string(),
            detail: i.detail.clone(),
            icon,
        });
    }
    app.state.launcher.results = results;
    app.state.launcher.hint = launcher::providers::hint(&app.state.launcher.query);
    app.launcher_items = items;
    let l = &mut app.state.launcher;
    if l.selected >= l.results.len() {
        l.selected = l.results.len().saturating_sub(1);
    }
    if l.selected < l.scroll {
        l.scroll = l.selected;
    } else if l.selected >= l.scroll + VISIBLE_RESULTS {
        l.scroll = l.selected + 1 - VISIBLE_RESULTS;
    }
}

pub fn refresh_notifications(app: &mut App) {
    let icons = &mut app.state.icons;
    let rows: Vec<NotificationRow> = app
        .store
        .history
        .iter()
        .enumerate()
        .map(|(i, h)| NotificationRow {
            id: h.id,
            app: h.app.clone(),
            summary: h.summary.clone(),
            body: h.body.clone(),
            time: chrono::DateTime::from_timestamp(h.time as i64, 0)
                .map(|t| t.with_timezone(&chrono::Local).format("%H:%M").to_string())
                .unwrap_or_default(),
            urgency: h.urgency as u8,
            image: h
                .image
                .as_ref()
                .filter(|_| i < crate::notif_image::HISTORY_IMAGES)
                .and_then(|img| crate::notif_image::ensure(icons, img)),
        })
        .collect();
    // Images no toast (shown or leaving) or row uses any more are dropped.
    let s = &mut app.state;
    let live = s
        .toasts
        .iter()
        .chain(s.motion.toasts_out.iter().map(|(_, t, _)| t))
        .filter_map(|t| t.image.as_deref())
        .chain(rows.iter().filter_map(|r| r.image.as_deref()));
    crate::notif_image::prune(&mut s.icons, live);
    let v = &mut app.state.notifications;
    v.rows = rows;
    v.dnd = app.store.dnd;
    v.dnd_until = app
        .dnd_until
        .filter(|_| app.store.dnd)
        .map(|u| u.format("%H:%M").to_string());
    if v.selected >= v.rows.len() {
        v.selected = v.rows.len().saturating_sub(1);
    }
}

/// Activate the selected launcher row. `ctrl` is Ctrl+Enter: apps start in a terminal and `>`
/// commands run in a new eDEX terminal tab.
fn launch_selected(app: &mut App, platform: &mut Platform<AppEvent>, ctrl: bool) {
    use launcher::Action;
    let idx = app.state.launcher.selected;
    let Some(item) = app.launcher_items.get(idx).cloned() else {
        return;
    };
    let via_hyprland = app.hypr.is_some();
    match item.action {
        Action::None => return,
        Action::LaunchApp(id) => {
            if let Some(entry) = app.apps.iter().find(|a| a.id == id).cloned() {
                let opts = launcher::LaunchOptions {
                    terminal_command: app.config.launcher.terminal_command.clone(),
                    via_hyprland,
                    force_terminal: ctrl,
                    dgpu: launcher::runner::wants_dgpu(&entry, &app.config.display.dgpu_apps),
                };
                match launcher::launch(&entry, &opts) {
                    Ok(()) => app.launch_history.record(&entry.id),
                    Err(e) => tracing::warn!("launch {}: {e:#}", entry.id),
                }
            }
        }
        Action::Copy(text) => platform.copy_to_clipboard(text),
        Action::RunCommand(cmd) => {
            if ctrl {
                if let Err(e) = app.terminal.new_tab() {
                    tracing::warn!("new tab: {e:#}");
                } else {
                    app.terminal.write_input(format!("{cmd}\n").as_bytes());
                    app.state.focus = PanelFocus::Terminal;
                    app.mark_canvas_dirty();
                }
            } else if let Err(e) = launcher::runner::spawn_detached(&cmd, via_hyprland) {
                tracing::warn!("run `{cmd}`: {e:#}");
            }
        }
        Action::RestoreClipboard(id) => {
            if let Some(cmd) = launcher::clipboard::restore_command(&id) {
                if let Err(e) = launcher::runner::spawn_detached(&cmd, false) {
                    tracing::warn!("cliphist decode: {e:#}");
                }
            }
        }
        Action::Open(target) => {
            let cmd = format!("xdg-open {}", launcher::desktop::shell_quote(&target));
            if let Err(e) = launcher::runner::spawn_detached(&cmd, via_hyprland) {
                tracing::warn!("open {target}: {e:#}");
            }
        }
        Action::AskAetheris(question) => {
            app.close_overlay(platform);
            ask_aetheris(app, platform, &question);
            return;
        }
        Action::TypeInTerminal(text) => {
            // No tab, or the active one's shell has exited: the text would be dropped.
            if app.terminal.is_empty() || app.terminal.active_exited() {
                if let Err(e) = app.terminal.new_tab() {
                    tracing::warn!("new tab: {e:#}");
                }
            }
            app.terminal.write_input(format!("{text}\n").as_bytes());
            app.state.focus = PanelFocus::Terminal;
            app.mark_canvas_dirty();
        }
    }
    app.close_overlay(platform);
}

/// Hook for the Aetheris assistant (`?` in the launcher). Pairing and the transport arrive in a
/// later milestone (which also sets `app.providers.aetheris_paired`); until then this says so.
fn ask_aetheris(app: &mut App, platform: &mut Platform<AppEvent>, question: &str) {
    crate::aetheris::ask(app, platform, question);
}

fn run_power(app: &mut App, platform: &mut Platform<AppEvent>, action: PowerAction) {
    use system::LogindAction as L;
    app.close_overlay(platform);
    match action {
        PowerAction::Lock => {
            let _ = launcher::runner::spawn_detached(
                &settings::paths::lock_command(),
                app.hypr.is_some(),
            );
        }
        PowerAction::Logout => {
            let ok = app.hypr.as_ref().map(|h| h.exit().is_ok()).unwrap_or(false);
            if !ok {
                let _ = launcher::runner::spawn_detached(
                    "loginctl terminate-session \"$XDG_SESSION_ID\"",
                    false,
                );
                app.quit = true;
            }
        }
        PowerAction::Suspend => app.system.send(system::SysRequest::Logind(L::Suspend)),
        PowerAction::Hibernate => app.system.send(system::SysRequest::Logind(L::Hibernate)),
        PowerAction::Reboot => app.system.send(system::SysRequest::Logind(L::Reboot)),
        PowerAction::PowerOff => app.system.send(system::SysRequest::Logind(L::PowerOff)),
    }
}

fn power_activate(app: &mut App, platform: &mut Platform<AppEvent>, idx: usize) {
    let Some(&action) = app.state.power.available.get(idx) else {
        return;
    };
    let needs_confirm = matches!(
        action,
        PowerAction::Reboot | PowerAction::PowerOff | PowerAction::Logout
    );
    if needs_confirm && app.state.power.confirm != Some(action) {
        app.state.power.confirm = Some(action);
        return;
    }
    run_power(app, platform, action);
}

/// Whether overlay `kind` shows the Aetheris app's Settings screen (the full app, or the
/// sidebar on its Aetheris tab).
fn ae_settings_shown(app: &App, kind: OverlayKind) -> bool {
    app.state.ae.screen == ui::state::AeScreen::Settings
        && match kind {
            OverlayKind::AetherisApp => true,
            OverlayKind::LeftSidebar => crate::aetheris_ui::sidebar_on_chat(app),
            _ => false,
        }
}

/// Keys on the Aetheris Settings screen: the form's, Escape cancels typing or goes back to the
/// thread.
pub fn ae_settings_key(app: &mut App, platform: &mut Platform<AppEvent>, key: &KeyInput) {
    if key.keysym == ks::KEY_Escape {
        if app.state.ae.settings.form_state.editing.take().is_some() {
            crate::forms::ae_settings::rebuild(app);
        } else {
            app.state.ae.screen = ui::state::AeScreen::Thread;
            app.state.ae.editing = true;
        }
        return;
    }
    crate::forms::key(app, platform, crate::forms::Which::Aetheris, key);
}

pub fn key(app: &mut App, platform: &mut Platform<AppEvent>, key: &KeyInput) {
    let Some(kind) = app.state.overlay else {
        return;
    };
    if kind == OverlayKind::Approval {
        match key.keysym {
            ks::KEY_Return | ks::KEY_KP_Enter => crate::aetheris::decide(app, platform, 0),
            ks::KEY_Escape => crate::aetheris::decide(app, platform, 1),
            _ => {}
        }
        return;
    }
    // The Aetheris app's Settings screen (in the app or the sidebar's chat) takes the keys.
    if ae_settings_shown(app, kind) {
        ae_settings_key(app, platform, key);
        app.mark_overlay_dirty();
        return;
    }
    if kind == OverlayKind::LeftSidebar
        && key.keysym != ks::KEY_Escape
        && crate::aetheris_ui::chat_key(app, platform, key)
    {
        return;
    }
    if kind == OverlayKind::LinkApp && key.keysym != ks::KEY_Escape {
        crate::link::key(app, platform, key);
        app.mark_overlay_dirty();
        return;
    }
    if matches!(kind, OverlayKind::AetherisApp | OverlayKind::LeftSidebar)
        && key.keysym == ks::KEY_Escape
        && (kind == OverlayKind::AetherisApp || crate::aetheris_ui::sidebar_on_chat(app))
        && crate::aetheris_ui::escape(app)
    {
        app.mark_overlay_dirty();
        return;
    }
    if kind == OverlayKind::AetherisApp
        && key.keysym != ks::KEY_Escape
        && crate::aetheris_ui::composer_key(app, platform, key)
    {
        app.mark_overlay_dirty();
        return;
    }
    // The drop-down terminal gets every key (Escape included: vim needs it); SUPER+` closes it.
    if kind == OverlayKind::Terminal {
        crate::input::shell_key(app, platform, key);
        return;
    }
    if kind == OverlayKind::Cheatsheet {
        app.close_overlay(platform);
        return;
    }
    // Typing in the overview searches with the launcher.
    if kind == OverlayKind::Overview && key.keysym != ks::KEY_Escape {
        if let Some(t) = key
            .text
            .as_deref()
            .filter(|t| !t.chars().any(|c| c.is_control()))
        {
            let t = t.to_string();
            app.close_overlay(platform);
            app.open_overlay(platform, OverlayKind::Launcher);
            app.state.launcher.set_query(t);
            refresh_launcher(app);
        }
        return;
    }
    if key.keysym == ks::KEY_Escape {
        match kind {
            OverlayKind::Settings if app.state.settings.form_state.editing.is_some() => {
                app.state.settings.form_state.editing = None;
                crate::forms::settings::rebuild(app);
            }
            OverlayKind::Privacy if app.state.privacy.form_state.editing.is_some() => {
                app.state.privacy.form_state.editing = None;
                crate::forms::privacy::rebuild(app);
            }
            OverlayKind::Popover
                if crate::popover::which(app)
                    .is_some_and(|w| crate::forms::forms(app, w).form_state.editing.is_some()) =>
            {
                app.state.settings.form_state.editing = None;
                app.state.privacy.form_state.editing = None;
                crate::forms::settings::rebuild(app);
                crate::forms::privacy::rebuild(app);
            }
            OverlayKind::Power if app.state.power.confirm.is_some() => {
                app.state.power.confirm = None
            }
            _ => app.close_overlay(platform),
        }
        return;
    }
    match kind {
        OverlayKind::LeftSidebar => {
            let n = app.state.look.left_sidebar.len().max(1);
            match key.keysym {
                ks::KEY_Left => app.state.left_tab = (app.state.left_tab + n - 1) % n,
                ks::KEY_Right | ks::KEY_Tab => app.state.left_tab = (app.state.left_tab + 1) % n,
                _ => {}
            }
        }
        OverlayKind::RightSidebar
        | OverlayKind::Terminal
        | OverlayKind::Cheatsheet
        | OverlayKind::TrayMenu
        | OverlayKind::Overview
        | OverlayKind::Approval
        | OverlayKind::Gallery
        | OverlayKind::AetherisApp
        | OverlayKind::LinkApp => {}
        OverlayKind::Launcher => {
            let l = &mut app.state.launcher;
            match key.keysym {
                ks::KEY_Up => l.move_up(),
                ks::KEY_Down => l.move_down(),
                ks::KEY_Page_Up => l.selected = l.selected.saturating_sub(VISIBLE_RESULTS),
                ks::KEY_Page_Down => {
                    l.selected =
                        (l.selected + VISIBLE_RESULTS).min(l.results.len().saturating_sub(1))
                }
                ks::KEY_Return | ks::KEY_KP_Enter => {
                    let force = key.modifiers.ctrl;
                    launch_selected(app, platform, force);
                    return;
                }
                ks::KEY_Tab => l.move_down(),
                _ => {
                    let mut cur = crate::textedit::Cursor {
                        caret: l.caret,
                        anchor: l.anchor,
                    };
                    let outcome = crate::textedit::key(&mut l.query, &mut cur, key);
                    l.caret = cur.caret;
                    l.anchor = cur.anchor;
                    match outcome {
                        crate::textedit::Outcome::Changed | crate::textedit::Outcome::Cut(_) => {
                            l.selected = 0
                        }
                        _ => {}
                    }
                    match outcome {
                        crate::textedit::Outcome::Copy(t) | crate::textedit::Outcome::Cut(t) => {
                            platform.copy_to_clipboard(t)
                        }
                        crate::textedit::Outcome::Paste => platform.request_paste(),
                        _ => {}
                    }
                }
            }
            refresh_launcher(app);
        }
        OverlayKind::Power => {
            let n = app.state.power.available.len();
            let p = &mut app.state.power;
            match key.keysym {
                ks::KEY_Left | ks::KEY_Up | ks::KEY_h | ks::KEY_k => {
                    p.selected = (p.selected + n - 1) % n.max(1);
                    p.confirm = None;
                }
                ks::KEY_Right | ks::KEY_Down | ks::KEY_l | ks::KEY_j | ks::KEY_Tab => {
                    p.selected = (p.selected + 1) % n.max(1);
                    p.confirm = None;
                }
                ks::KEY_Return | ks::KEY_KP_Enter | ks::KEY_space => {
                    let i = p.selected;
                    power_activate(app, platform, i);
                }
                _ => {
                    // First-letter shortcuts.
                    if let Some(c) = key.text.as_deref().and_then(|t| t.chars().next()) {
                        if let Some(i) = p.available.iter().position(|a| {
                            a.label()
                                .to_ascii_lowercase()
                                .starts_with(c.to_ascii_lowercase())
                        }) {
                            p.selected = i;
                            power_activate(app, platform, i);
                        }
                    }
                }
            }
        }
        OverlayKind::Notifications => {
            let v = &mut app.state.notifications;
            match key.keysym {
                ks::KEY_Up | ks::KEY_k => v.selected = v.selected.saturating_sub(1),
                ks::KEY_Down | ks::KEY_j => {
                    v.selected = (v.selected + 1).min(v.rows.len().saturating_sub(1))
                }
                ks::KEY_Delete | ks::KEY_BackSpace => {
                    if let Some(row) = v.rows.get(v.selected) {
                        let id = row.id;
                        // Rows mirror the history in order: remove this entry only. Ids repeat
                        // (a sender replacing its notification, ids restarting after a restart
                        // while the saved history keeps the old ones), so removing by id also
                        // deleted unrelated older entries.
                        delete_history_row(&mut app.store.history, v.selected, id);
                        if app.store.dismiss(id) {
                            if let Some(s) = &app.notif_server {
                                s.emit_closed(id, notifications::server::CLOSE_DISMISSED);
                            }
                            crate::link::toast_closed(app, platform, id, true);
                        }
                        refresh_notifications(app);
                        crate::status::sync_toasts(app);
                        app.sync_toast_surface(platform);
                    }
                }
                ks::KEY_d => toggle_dnd(app, platform),
                ks::KEY_c => clear_notifications(app, platform),
                _ => {}
            }
        }
        OverlayKind::Settings => {
            crate::forms::key(app, platform, crate::forms::Which::Settings, key)
        }
        OverlayKind::Privacy => crate::forms::key(app, platform, crate::forms::Which::Privacy, key),
        OverlayKind::Popover => crate::popover::key(app, platform, key),
    }
}

/// Remove history entry `index` (the selected notification row) when it still has `id`.
fn delete_history_row(
    history: &mut std::collections::VecDeque<notifications::store::HistoryEntry>,
    index: usize,
    id: u32,
) {
    if history.get(index).is_some_and(|h| h.id == id) {
        history.remove(index);
    }
}

/// Quiet for an hour (`morning` = false) or until the next 08:00.
pub fn dnd_timed(app: &mut App, platform: &mut Platform<AppEvent>, morning: bool) {
    use chrono::{Duration, Local, NaiveTime, TimeZone};
    let now = Local::now();
    let until = if morning {
        let eight = NaiveTime::from_hms_opt(8, 0, 0).unwrap_or_default();
        let mut day = now.date_naive();
        if now.time() >= eight {
            day = day.succ_opt().unwrap_or(day);
        }
        Local
            .from_local_datetime(&day.and_time(eight))
            .earliest()
            .unwrap_or(now + Duration::hours(8))
    } else {
        now + Duration::hours(1)
    };
    app.dnd_until = Some(until);
    app.store.dnd = true;
    app.config.notifications.dnd = true;
    app.commit_config(platform, false);
    refresh_notifications(app);
    crate::status::sync_toasts(app);
}

/// Once a second: end a timed do-not-disturb.
pub fn dnd_tick(app: &mut App, platform: &mut Platform<AppEvent>) {
    if app.dnd_until.is_some_and(|u| chrono::Local::now() >= u) {
        app.dnd_until = None;
        app.store.dnd = false;
        app.config.notifications.dnd = false;
        app.commit_config(platform, false);
        refresh_notifications(app);
        crate::status::sync_toasts(app);
        crate::status::push_local_notification(
            app,
            platform,
            "Do not disturb is over",
            "Notifications show again.",
        );
    }
}

pub fn toggle_dnd(app: &mut App, platform: &mut Platform<AppEvent>) {
    app.dnd_until = None;
    app.store.dnd = !app.store.dnd;
    app.config.notifications.dnd = app.store.dnd;
    app.commit_config(platform, false);
    refresh_notifications(app);
    crate::status::sync_toasts(app);
}

pub fn clear_notifications(app: &mut App, platform: &mut Platform<AppEvent>) {
    for id in app.store.dismiss_all() {
        if let Some(s) = &app.notif_server {
            s.emit_closed(id, notifications::server::CLOSE_DISMISSED);
        }
        crate::link::toast_closed(app, platform, id, true);
    }
    app.store.clear_history();
    refresh_notifications(app);
    crate::status::sync_toasts(app);
    app.sync_toast_surface(platform);
}

pub fn click(
    app: &mut App,
    platform: &mut Platform<AppEvent>,
    target: HitTarget,
    btn: u32,
    x: f64,
    y: f64,
) {
    let Some(kind) = app.state.overlay else {
        return;
    };
    // The file list's context menu: a row runs, anywhere else closes it.
    if let Some(menu) = app.state.filesystem.menu.take() {
        if let HitTarget::FsMenu(k) = target {
            crate::input::fs_menu_action(app, &menu, k);
        }
        app.mark_overlay_dirty();
        return;
    }
    // Right-click only opens a file's context menu.
    let fs_right = btn == button::RIGHT && matches!(target, HitTarget::FsEntry(_));
    if btn != button::LEFT && !fs_right {
        return;
    }
    if ae_settings_shown(app, kind)
        && matches!(target, HitTarget::OverlayItem(_) | HitTarget::FormArea)
    {
        crate::forms::click(app, platform, crate::forms::Which::Aetheris, target, x, y);
        app.mark_overlay_dirty();
        return;
    }
    match target {
        HitTarget::None => {
            app.close_overlay(platform);
            return;
        }
        HitTarget::OverlayClose => {
            app.close_overlay(platform);
            return;
        }
        HitTarget::OverlayPanel | HitTarget::FormArea => return,
        _ => {}
    }
    match kind {
        OverlayKind::Launcher => {
            if let HitTarget::OverlayItem(i) = target {
                app.state.launcher.selected = i as usize;
                launch_selected(app, platform, false);
            }
        }
        OverlayKind::Power => {
            if let HitTarget::OverlayItem(i) = target {
                if app.state.power.selected != i as usize {
                    app.state.power.confirm = None;
                }
                app.state.power.selected = i as usize;
                power_activate(app, platform, i as usize);
            }
        }
        OverlayKind::Notifications => match target {
            HitTarget::OverlayItem(HIT_CLEAR_ALL) => clear_notifications(app, platform),
            HitTarget::OverlayItem(HIT_TOGGLE_DND) => toggle_dnd(app, platform),
            HitTarget::OverlayItem(HIT_DND_HOUR) => dnd_timed(app, platform, false),
            HitTarget::OverlayItem(HIT_DND_MORNING) => dnd_timed(app, platform, true),
            HitTarget::OverlayItem(id) => {
                if let Some(i) =
                    ui::overlays::notifications::row_of_hit(id, app.state.notifications.rows.len())
                {
                    app.state.notifications.selected = i;
                }
            }
            _ => {}
        },
        OverlayKind::Settings => {
            crate::forms::click(app, platform, crate::forms::Which::Settings, target, x, y)
        }
        OverlayKind::Privacy => {
            crate::forms::click(app, platform, crate::forms::Which::Privacy, target, x, y)
        }
        OverlayKind::Popover => crate::popover::click(app, platform, target, x, y),
        OverlayKind::LinkApp => {
            if let HitTarget::Panel(ui::hit::PanelItem::Link(a)) = target {
                crate::link::click(app, platform, a);
            }
        }
        OverlayKind::AetherisApp => match target {
            HitTarget::Sidebar(ui::hit::SidebarItem::AeInput) => {
                crate::aetheris_ui::overlay_input_click(app, platform, x, y)
            }
            HitTarget::Sidebar(ui::hit::SidebarItem::Ae(ui::hit::AeHit::Splitter(id))) => {
                crate::aetheris_ui::splitter_press(app, id, x)
            }
            HitTarget::Sidebar(item) => {
                crate::desktop::sidebar_click(app, platform, item, x, None);
            }
            _ => {}
        },
        OverlayKind::LeftSidebar | OverlayKind::RightSidebar | OverlayKind::Terminal => {
            if let (HitTarget::FsEntry(i), true) = (&target, btn == button::RIGHT) {
                app.state.filesystem.select_visible(*i);
                crate::input::open_fs_menu(app, *i);
                app.mark_overlay_dirty();
                return;
            }
            match target {
                HitTarget::Bar(item) => {
                    app.close_overlay(platform);
                    crate::desktop::bar_click(app, platform, item, btn);
                    return;
                }
                HitTarget::Sidebar(ui::hit::SidebarItem::AeInput) => {
                    crate::aetheris_ui::overlay_input_click(app, platform, x, y)
                }
                HitTarget::Sidebar(item) => {
                    let w = app
                        .active_output_index()
                        .map(|i| app.outputs[i].size.0 as f32)
                        .unwrap_or(1920.0);
                    let track = crate::desktop::sidebar_slider_track(app, w);
                    crate::desktop::sidebar_click(app, platform, item, x, Some(track))
                }
                HitTarget::OverlayItem(HIT_CLEAR_ALL) => clear_notifications(app, platform),
                HitTarget::OverlayItem(HIT_TOGGLE_DND) => toggle_dnd(app, platform),
                HitTarget::OverlayItem(HIT_DND_HOUR) => dnd_timed(app, platform, false),
                HitTarget::OverlayItem(HIT_DND_MORNING) => dnd_timed(app, platform, true),
                HitTarget::OverlayItem(id) => {
                    if let Some(i) = ui::overlays::notifications::row_of_hit(
                        id,
                        app.state.notifications.rows.len(),
                    ) {
                        app.state.notifications.selected = i;
                    }
                }
                HitTarget::FsParent => app.state.filesystem.go_parent(),
                HitTarget::FsBreadcrumb(i) => app.state.filesystem.go_breadcrumb(i),
                HitTarget::FsEntry(i) => {
                    let fs = &mut app.state.filesystem;
                    if fs.selected == fs.scroll_offset + i {
                        if let Some(e) = fs.entries.get(fs.selected).cloned() {
                            if e.is_dir {
                                fs.enter_selected();
                            } else {
                                ui::filesystem::open_external(&e.path);
                            }
                        }
                    } else {
                        fs.select_visible(i);
                    }
                }
                HitTarget::TerminalTab(i) => {
                    app.terminal.switch(i);
                }
                HitTarget::TerminalNewTab => {
                    let _ = app.terminal.new_tab();
                }
                HitTarget::TerminalArea => {
                    app.state.focus = ui::state::PanelFocus::Terminal;
                    if app.state.overlay != Some(OverlayKind::Terminal) {
                        app.open_overlay(platform, OverlayKind::Terminal);
                    }
                }
                _ => {}
            }
            app.mark_overlay_dirty();
        }
        OverlayKind::Cheatsheet => {}
        OverlayKind::TrayMenu => {
            if let HitTarget::OverlayItem(i) = target {
                crate::desktop::tray_menu_click(app, platform, i);
                app.mark_overlay_dirty();
            }
        }
        OverlayKind::Overview => {
            if let HitTarget::OverlayItem(i) = target {
                crate::desktop::overview_click(app, platform, i);
            }
        }
        OverlayKind::Gallery => {
            if let HitTarget::OverlayItem(i) = target {
                crate::desktop::gallery_click(app, platform, i);
            }
        }
        OverlayKind::Approval => {
            if let HitTarget::Approve(c) = target {
                crate::aetheris_ui::decide(app, platform, c);
            }
        }
    }
}

pub fn scroll(app: &mut App, lines: i32) {
    match app.state.overlay {
        Some(OverlayKind::Launcher) => {
            let l = &mut app.state.launcher;
            l.scroll = (l.scroll as i32 + lines)
                .clamp(0, l.results.len().saturating_sub(VISIBLE_RESULTS) as i32)
                as usize;
            l.selected = l.selected.clamp(
                l.scroll,
                (l.scroll + VISIBLE_RESULTS).saturating_sub(1).max(l.scroll),
            );
        }
        Some(OverlayKind::Notifications) => {
            let v = &mut app.state.notifications;
            v.selected = step(v.selected, lines, v.rows.len());
        }
        Some(OverlayKind::Settings) => {
            crate::forms::wheel(app, crate::forms::Which::Settings, lines)
        }
        Some(OverlayKind::Privacy) => crate::forms::wheel(app, crate::forms::Which::Privacy, lines),
        Some(OverlayKind::Popover) => match crate::popover::which(app) {
            Some(w) => crate::forms::wheel(app, w, lines),
            // Only the calendar pages by month; the wheel over another list popover used to
            // shift the month shown in the sidebar and the next calendar drop-down.
            None => match app.popover {
                Some(crate::popover::Pop::Calendar) => app.state.calendar_offset += lines.signum(),
                Some(crate::popover::Pop::Notifications) => {
                    let v = &mut app.state.notifications;
                    v.selected = step(v.selected, lines, v.rows.len());
                }
                _ => {}
            },
        },
        Some(OverlayKind::Terminal) => {
            app.terminal.scroll(-lines * 3);
        }
        Some(OverlayKind::LeftSidebar) => app.state.filesystem.scroll_by(lines),
        Some(OverlayKind::LinkApp) => crate::link::scroll(app, lines),
        Some(OverlayKind::RightSidebar) => {
            let v = &mut app.state.notifications;
            v.selected = step(v.selected, lines, v.rows.len());
        }
        _ => {}
    }
}

/// `selected` moved by `lines` within a list of `len` rows.
fn step(selected: usize, lines: i32, len: usize) -> usize {
    (selected as i64 + lines as i64).clamp(0, len.saturating_sub(1) as i64) as usize
}

/// Text into the open overlay's input. `false` when the overlay has no text input.
pub fn paste(app: &mut App, text: &str) -> bool {
    let text: String = text.chars().filter(|c| !c.is_control()).collect();
    match app.state.overlay {
        Some(OverlayKind::Launcher) => {
            let l = &mut app.state.launcher;
            let mut cur = crate::textedit::Cursor {
                caret: l.caret,
                anchor: l.anchor,
            };
            crate::textedit::insert(&mut l.query, &mut cur, &text);
            l.caret = cur.caret;
            l.anchor = cur.anchor;
            // A new query: the best match is selected again, as when typing.
            l.selected = 0;
            refresh_launcher(app);
        }
        // The sidebar's chat and the full Aetheris app share the composer.
        Some(OverlayKind::LinkApp) => {
            crate::link::paste(app, &text);
            return true;
        }
        Some(k @ (OverlayKind::LeftSidebar | OverlayKind::AetherisApp))
            if ae_settings_shown(app, k) =>
        {
            crate::forms::insert_text(app, crate::forms::Which::Aetheris, &text)
        }
        // The sidebar takes text only on its Aetheris tab (other tabs have no text field).
        Some(OverlayKind::AetherisApp | OverlayKind::LeftSidebar) => {
            return crate::aetheris_ui::paste_overlay(app, &text)
        }
        Some(OverlayKind::Settings) => {
            crate::forms::insert_text(app, crate::forms::Which::Settings, &text)
        }
        Some(OverlayKind::Privacy) => {
            crate::forms::insert_text(app, crate::forms::Which::Privacy, &text)
        }
        Some(OverlayKind::Popover) => match crate::popover::which(app) {
            Some(w) => crate::forms::insert_text(app, w, &text),
            None => return false,
        },
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheel_steps_stay_in_the_list() {
        assert_eq!(step(0, -3, 5), 0);
        assert_eq!(step(3, 4, 5), 4);
        assert_eq!(step(2, -1, 5), 1);
        assert_eq!(step(0, 1, 0), 0);
    }

    #[test]
    fn deleting_a_notification_keeps_others_with_the_same_id() {
        let entry = |id, summary: &str| notifications::store::HistoryEntry {
            id,
            app: "a".into(),
            summary: summary.into(),
            body: String::new(),
            urgency: notifications::Urgency::Normal,
            time: 0,
            image: None,
        };
        // Id 3 today and an older id 3 from before a restart.
        let mut h: std::collections::VecDeque<_> =
            [entry(3, "new"), entry(5, "other"), entry(3, "old")].into();
        delete_history_row(&mut h, 0, 3);
        let left: Vec<_> = h.iter().map(|e| e.summary.as_str()).collect();
        assert_eq!(left, ["other", "old"]);
        // A stale row (the history changed underneath) deletes nothing.
        delete_history_row(&mut h, 0, 3);
        assert_eq!(h.len(), 2);
    }
}
