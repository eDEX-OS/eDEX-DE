//! Handling of `edex-de ipc …` requests.

use ipc::{Request, Response, Target};
use platform::Platform;
use system::SysRequest;
use ui::state::{Osd, OverlayKind, PanelFocus};

use crate::{app::App, events::AppEvent};

fn target_kind(t: &Target) -> OverlayKind {
    match t {
        Target::Launcher => OverlayKind::Launcher,
        Target::Settings => OverlayKind::Settings,
        Target::Privacy => OverlayKind::Privacy,
        Target::Notifications => OverlayKind::Notifications,
        Target::Power => OverlayKind::Power,
        Target::SidebarLeft => OverlayKind::LeftSidebar,
        Target::SidebarRight => OverlayKind::RightSidebar,
        Target::Terminal => OverlayKind::Terminal,
        Target::Cheatsheet => OverlayKind::Cheatsheet,
        Target::Overview => OverlayKind::Overview,
        Target::Gallery => OverlayKind::Gallery,
        Target::Aetheris => OverlayKind::AetherisApp,
        Target::Link => OverlayKind::LinkApp,
    }
}

/// In desktop mode the notification history lives in the right sidebar, and the classic
/// panels' overlays map onto the sidebars/drop-down.
fn desktop_kind(app: &App, kind: OverlayKind) -> OverlayKind {
    if app.state.look.is_desktop() && kind == OverlayKind::Notifications {
        OverlayKind::RightSidebar
    } else {
        kind
    }
}

/// Whether `hide <target>` closes the open overlay: the same overlay `show <target>` opens
/// (in desktop mode `notifications` opens the right sidebar, so hiding it closes that).
fn hides(open: Option<OverlayKind>, desktop: bool, target: &Target) -> bool {
    let kind = target_kind(target);
    let shown = if desktop && kind == OverlayKind::Notifications {
        OverlayKind::RightSidebar
    } else {
        kind
    };
    open.is_some_and(|o| o == shown || o == kind)
}

pub fn drain(app: &mut App, platform: &mut Platform<AppEvent>) {
    let Some(server) = app.ipc.as_ref() else {
        return;
    };
    let pending = server.accept_all();
    for p in pending {
        let request = p.request.clone();
        let response = handle(app, platform, request);
        p.reply(&response);
    }
}

pub fn show_osd(
    app: &mut App,
    platform: &mut Platform<AppEvent>,
    label: &str,
    value: f32,
    muted: bool,
) {
    app.state.osd = Some(Osd {
        label: label.into(),
        value,
        muted,
        shown_at: std::time::Instant::now(),
    });
    app.sync_toast_surface(platform);
}

/// A Super release this soon after another shortcut belongs to that combination (Super+Alt, …):
/// Hyprland's release bind for Super alone still fires after a modifier combination.
const SUPER_TAP_GUARD: std::time::Duration = std::time::Duration::from_millis(1200);

pub(crate) fn handle(app: &mut App, platform: &mut Platform<AppEvent>, req: Request) -> Response {
    match &req {
        Request::Action { name } if name == "launcher-tap" => {}
        Request::Toggle { .. } | Request::Show { .. } | Request::Action { .. } => {
            app.last_shortcut = Some(std::time::Instant::now());
        }
        _ => {}
    }
    match req {
        Request::Ping => Response::with_data(
            serde_json::json!({"version": app.state.version, "uptime_secs": app.started.elapsed().as_secs()}),
        ),
        Request::Toggle { target } => {
            let kind = desktop_kind(app, target_kind(&target));
            app.toggle_overlay(platform, kind);
            Response::ok()
        }
        Request::Show { target } => {
            let kind = desktop_kind(app, target_kind(&target));
            app.open_overlay(platform, kind);
            Response::ok()
        }
        Request::Preset { name: None } => {
            let list = app.desktop.store().list();
            Response::with_data(serde_json::json!({
                "active": app.config.appearance.preset,
                "battery_saver": app.desktop.saving,
                "presets": list.iter().map(|i| serde_json::json!({"id": i.id, "name": i.name, "builtin": i.builtin, "extends": i.extends})).collect::<Vec<_>>(),
            }))
        }
        Request::Preset { name: Some(name) } => {
            match crate::desktop::set_preset(app, platform, &name) {
                Ok(()) => Response::ok(),
                Err(e) => Response::err(e),
            }
        }
        Request::Hide { target } => {
            if hides(app.state.overlay, app.state.look.is_desktop(), &target) {
                app.close_overlay(platform);
            }
            Response::ok()
        }
        Request::Focus { target } if app.state.look.is_desktop() => {
            match target.as_str() {
                "terminal" => app.toggle_overlay(platform, OverlayKind::Terminal),
                "filesystem" | "files" => {
                    if let Some(i) = app
                        .state
                        .look
                        .left_sidebar
                        .iter()
                        .position(|w| w == "files")
                    {
                        app.state.left_tab = i;
                    }
                    app.toggle_overlay(platform, OverlayKind::LeftSidebar)
                }
                other => return Response::err(format!("unknown focus target {other}")),
            }
            Response::ok()
        }
        Request::Focus { target } => {
            match target.as_str() {
                "terminal" => app.state.focus = PanelFocus::Terminal,
                "filesystem" | "files" => app.state.focus = PanelFocus::Filesystem,
                other => return Response::err(format!("unknown focus target {other}")),
            }
            // Same as clicking a terminal tab: windows covering the slot are minimized into tabs.
            app.bring_terminal_forward(platform);
            Response::ok()
        }
        Request::Audio { op, delta, set } => {
            let volume = app.sys.audio.volume as f32;
            match op.as_str() {
                "volume" => {
                    if let Some(v) = set {
                        crate::status::audio_request(app, SysRequest::AudioSetVolume(v.min(150)));
                        show_osd(app, platform, "VOLUME", v.min(150) as f32 / 100.0, false);
                    } else if let Some(d) = delta {
                        crate::status::audio_request(app, SysRequest::AudioAdjustVolume(d));
                        show_osd(
                            app,
                            platform,
                            "VOLUME",
                            ((volume + d as f32) / 100.0).clamp(0.0, 1.5),
                            app.sys.audio.muted,
                        );
                    } else {
                        return Response::err("volume needs delta or set");
                    }
                }
                "mute" => {
                    crate::status::audio_request(app, SysRequest::AudioToggleMute);
                    show_osd(
                        app,
                        platform,
                        "VOLUME",
                        volume / 100.0,
                        !app.sys.audio.muted,
                    );
                }
                "mic-mute" => {
                    crate::status::audio_request(app, SysRequest::AudioToggleMicMute);
                    show_osd(
                        app,
                        platform,
                        "MICROPHONE",
                        app.sys.audio.mic_volume as f32 / 100.0,
                        !app.sys.audio.mic_muted,
                    );
                }
                other => return Response::err(format!("unknown audio op {other}")),
            }
            Response::ok()
        }
        Request::Brightness { delta } => {
            app.system.send(SysRequest::BrightnessAdjust(delta));
            let v = ((app.sys.brightness.percent as i32 + delta).clamp(1, 100)) as f32 / 100.0;
            show_osd(app, platform, "BRIGHTNESS", v, false);
            Response::ok()
        }
        Request::Theme { name } => {
            if app.set_theme(platform, &name) {
                Response::ok()
            } else {
                Response::err(format!(
                    "unknown theme {name}; available: {}",
                    app.themes.keys().cloned().collect::<Vec<_>>().join(", ")
                ))
            }
        }
        Request::Reload => {
            app.reload_config(platform);
            app.export_hypr();
            Response::ok()
        }
        Request::State => Response::with_data(state_json(app, platform)),
        Request::ScreenshotScene => {
            let Some(shell) = app.primary() else {
                return Response::err("no output");
            };
            let (w, h) = shell.size;
            let (rendered, _) = ui::shell::render_canvas(&app.state, w as f32, h as f32);
            let texts: Vec<String> = rendered
                .scene
                .texts
                .iter()
                .map(|t| t.spans.iter().map(|s| s.text.as_str()).collect::<String>())
                .filter(|t| !t.trim().is_empty())
                .collect();
            Response::with_data(
                serde_json::json!({"width": w, "height": h, "rects": rendered.scene.rects.len(), "texts": texts, "hits": rendered.hits.len()}),
            )
        }
        Request::Notify { summary, body } => {
            crate::status::push_local_notification(app, platform, &summary, &body);
            Response::ok()
        }
        Request::Files { path } => {
            let path = path.map(|p| {
                let p = p.strip_prefix("file://").unwrap_or(&p).to_string();
                std::path::PathBuf::from(p)
            });
            match app.open_files(platform, path) {
                Ok(()) => Response::ok(),
                Err(e) => Response::err(e),
            }
        }
        Request::Action { name } => match name.as_str() {
            // Tap of Super alone (its release bind): the launcher, unless Super was just part of
            // a combination.
            "launcher-tap" => {
                if app
                    .last_shortcut
                    .is_some_and(|t| t.elapsed() < SUPER_TAP_GUARD)
                {
                    tracing::info!("Super released after a combination: no launcher");
                } else {
                    let kind = desktop_kind(app, OverlayKind::Launcher);
                    app.toggle_overlay(platform, kind);
                }
                Response::ok()
            }
            "install" => {
                match launcher::runner::spawn_detached("edex-install", app.hypr.is_some()) {
                    Ok(()) => Response::ok(),
                    Err(e) => Response::err(format!("cannot start the installer: {e:#}")),
                }
            }
            "clipboard" | "emoji" => {
                app.open_overlay(platform, OverlayKind::Launcher);
                app.state
                    .launcher
                    .set_query(if name == "emoji" { ":" } else { ";" });
                crate::overlays::refresh_launcher(app);
                app.mark_overlay_dirty();
                Response::ok()
            }
            "aetheris" => {
                crate::aetheris::open_thread(app, platform, "main");
                Response::ok()
            }
            "update-installed" => {
                crate::updater::installed(app, platform);
                Response::ok()
            }
            "aetheris-dictate" => {
                crate::aetheris::toggle_dictation(app, platform);
                Response::ok()
            }
            link if link.starts_with("aetheris-pair:") => {
                match crate::aetheris::handle_link(app, &link["aetheris-pair:".len()..]) {
                    Ok(()) => {
                        app.open_overlay(platform, OverlayKind::Settings);
                        crate::forms::settings::select_tab(
                            app,
                            crate::forms::settings::TAB_AETHERIS,
                        );
                        Response::ok()
                    }
                    Err(e) => Response::err(e),
                }
            }
            "next-preset" => {
                crate::desktop::next_preset(app, platform);
                Response::ok()
            }
            "record" => {
                crate::desktop::toggle_recording(app, platform);
                Response::ok()
            }
            "lid-close" => {
                app.lid_closed();
                Response::ok()
            }
            "lock" => {
                match launcher::runner::spawn_detached(
                    &settings::paths::lock_command(),
                    app.hypr.is_some(),
                ) {
                    Ok(()) => Response::ok(),
                    Err(e) => Response::err(format!("cannot lock the screen: {e:#}")),
                }
            }
            "new-tab" => match app.terminal.new_tab() {
                Ok(_) => {
                    app.mark_canvas_dirty();
                    Response::ok()
                }
                Err(e) => Response::err(format!("cannot open a terminal tab: {e:#}")),
            },
            // Self-test of the Aetheris "Open" button: post a notification like a reply would,
            // then press its Open action the way a click does.
            "aetheris-test-notify" => {
                crate::aetheris::test_notify(app, platform);
                Response::ok()
            }
            "toast-open" => {
                let hit = app.store.active.iter().rev().find_map(|n| {
                    n.actions
                        .iter()
                        .position(|(k, _)| k.starts_with("ae:open"))
                        .map(|i| (n.id, i))
                });
                match hit {
                    Some((id, i)) => {
                        crate::input::toast_action(app, platform, id, i);
                        Response::ok()
                    }
                    None => Response::err("no notification with an Open button"),
                }
            }
            "theme-pair" => {
                crate::desktop::toggle_theme_pair(app, platform);
                Response::ok()
            }
            m if m.starts_with("macro:") => match m[6..].parse::<usize>() {
                Ok(i) => {
                    crate::hotkeys::run_macro(app, i);
                    Response::ok()
                }
                Err(_) => Response::err("macro: expected an index"),
            },
            "exclusive" => {
                app.toggle_exclusive(platform);
                Response::ok()
            }
            "side-panels" => {
                // Off: apps tile over the file and system panels and get the full width.
                let keep = !app.config.layout.reserve_side_panels;
                app.config.layout.reserve_side_panels = keep;
                app.commit_config(platform, false);
                show_osd(
                    app,
                    platform,
                    if keep {
                        "SIDE PANELS: SHOWN"
                    } else {
                        "SIDE PANELS: HIDDEN"
                    },
                    if keep { 1.0 } else { 0.0 },
                    !keep,
                );
                Response::ok()
            }
            "keyboard" => {
                app.config.appearance.keyboard_visible = !app.config.appearance.keyboard_visible;
                app.commit_config(platform, false);
                Response::ok()
            }
            other => Response::err(format!("unknown action {other}")),
        },
        Request::Quit => {
            app.quit = true;
            Response::ok()
        }
    }
}

pub fn state_json(app: &App, platform: &Platform<AppEvent>) -> serde_json::Value {
    let outputs: Vec<serde_json::Value> = app
        .outputs
        .iter()
        .map(|o| {
            serde_json::json!({
                "name": o.name,
                "size": [o.size.0, o.size.1],
                "canvas_configured": platform.is_configured(o.canvas),
                "reservers": o.reservers.iter().map(|r| platform.is_configured(*r)).collect::<Vec<_>>(),
                "overlay": o.overlay.map(|s| platform.is_configured(s)),
                "toast": o.toast.map(|s| platform.is_configured(s)),
                "scale": platform.scale(o.canvas),
            })
        })
        .collect();
    serde_json::json!({
        "version": app.state.version,
        "uptime_secs": app.started.elapsed().as_secs(),
        "frames": app.frames,
        "frames_by_role": app.frames_by_role,
        "gpu": app.gpu.adapter_info(),
        "outputs": outputs,
        "hyprland": {"connected": app.hypr_state.connected, "version": app.hypr_state.version, "workspaces": app.state.workspaces.len(), "active_window": app.state.active_window},
        "overlay": app.state.overlay.map(|k| format!("{k:?}").to_lowercase()),
        "focus": format!("{:?}", app.state.focus).to_lowercase(),
        "terminal": {"tabs": app.terminal.len(), "active": app.terminal.active_index(), "grid": app.terminal.grid_size(), "title": app.state.terminal.frame.title},
        "input": {"keyboard": platform.input_devices().0, "pointer": platform.input_devices().1, "shell_focused": app.state.shell_focused},
        "toasts": app.state.toasts.len(),
        "notifications_received": app.smoke_toasts_seen,
        "notification_server": app.notif_server.as_ref().map(|s| s.is_owner()).unwrap_or(false),
        "theme": app.state.theme.name,
        "live_iso": app.state.live_iso,
        "status": {"volume": app.state.status.volume, "battery": app.state.status.battery_pct, "tor_mode": app.state.status.tor_mode, "wifi": app.state.status.wifi_ssid},
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hide_closes_what_show_opened() {
        // Desktop mode: `show notifications` opens the right sidebar; `hide notifications`
        // must close it.
        assert!(hides(
            Some(OverlayKind::RightSidebar),
            true,
            &Target::Notifications
        ));
        assert!(hides(
            Some(OverlayKind::Notifications),
            false,
            &Target::Notifications
        ));
        assert!(!hides(
            Some(OverlayKind::RightSidebar),
            false,
            &Target::Notifications
        ));
        assert!(hides(Some(OverlayKind::Launcher), true, &Target::Launcher));
        assert!(!hides(Some(OverlayKind::Launcher), true, &Target::Settings));
        assert!(!hides(None, true, &Target::Notifications));
    }
}
