//! Desktop-mode bar: ordered segments on the left, centre and right, in one of three styles.

use crate::{
    geometry::{mix, with_alpha, Color, Rect},
    hit::{BarItem, HitTarget, StatusItem},
    look::BarStyle,
    scene::{Align, RectKind},
    state::{AetherisStatus, ShellState},
    widgets::Ctx,
};

/// Nerd Font glyphs used by the bar and sidebars.
pub mod glyph {
    pub const WIFI: &str = "\u{f05a9}";
    pub const WIFI_OFF: &str = "\u{f05aa}";
    pub const ETHERNET: &str = "\u{f0200}";
    pub const VOLUME: &str = "\u{f057e}";
    pub const MUTED: &str = "\u{f0581}";
    pub const BRIGHTNESS: &str = "\u{f00e0}";
    pub const BATTERY: &str = "\u{f0079}";
    pub const CHARGING: &str = "\u{f0084}";
    pub const BLUETOOTH: &str = "\u{f00af}";
    pub const MIC: &str = "\u{f036c}";
    pub const CAMERA: &str = "\u{f0100}";
    pub const CPU: &str = "\u{f035b}";
    pub const PLAY: &str = "\u{f040a}";
    pub const PAUSE: &str = "\u{f03e4}";
    pub const PREV: &str = "\u{f04ae}";
    pub const NEXT: &str = "\u{f04ad}";
    pub const BELL: &str = "\u{f009a}";
    pub const BELL_OFF: &str = "\u{f009b}";
    pub const HEX: &str = "\u{2b21}";
    pub const AETHERIS: &str = "\u{f06a9}";
    pub const APPS: &str = "\u{f003b}";
    pub const PHONE: &str = "\u{f011c}";
}

/// One drawn segment: width is measured before placing.
struct Seg {
    parts: Vec<Part>,
    target: HitTarget,
}

enum Part {
    /// The Aetheris mark: a hexagon with an "A", in the given colour.
    Mark(Color),
    /// A loaded icon (tray); falls back to the text when missing.
    Icon(std::sync::Arc<crate::scene::ImageData>),
    Text(String, Color),
    /// Workspace hexes: (id, active, occupied).
    Hexes(Vec<(i32, bool, bool)>),
    /// Two mini meters (cpu, ram) 0..1.
    Meters(f32, f32),
    /// A small progress bar 0..1 (eDEX Link transfers).
    Progress(f32, Color),
}

/// Most tray icons shown on the desktop bar before the "+N" overflow.
const MAX_BAR_TRAY: usize = 8;

pub fn height(state: &ShellState) -> f32 {
    state.look.bar_h(state.metrics.line)
}

pub fn draw(ctx: &mut Ctx, rect: Rect, state: &ShellState) {
    let t = ctx.theme;
    let look = &state.look;
    let inner = match look.bar_style {
        BarStyle::Pill => {
            let m = (rect.h * 0.14).round().max(3.0);
            let r = Rect::new(
                rect.x + m * 2.0,
                rect.y + m,
                rect.w - m * 4.0,
                rect.h - m * 2.0,
            );
            let radius = r.h / 2.0;
            ctx.scene
                .fill_rounded(r, with_alpha(t.panel_bg, look.panel_opacity), radius);
            if look.border_width > 0.0 {
                ctx.scene.panel(
                    r,
                    [0.0; 4],
                    with_alpha(t.border, 0.5),
                    look.border_width,
                    0.0,
                );
            }
            r.inset_xy(radius * 0.6, 0.0)
        }
        BarStyle::Flat => {
            ctx.scene.fill(rect, t.panel_bg);
            rect.inset_xy(8.0, 0.0)
        }
        BarStyle::Edex => {
            ctx.scene
                .fill(rect, with_alpha(t.background, look.panel_opacity.max(0.6)));
            let edge_y = if look.bar_bottom {
                rect.y
            } else {
                rect.bottom() - 1.0
            };
            ctx.scene
                .hline(rect.x, edge_y, rect.w, with_alpha(t.border, 0.55));
            if look.glow > 0.0 {
                let gy = if look.bar_bottom {
                    rect.y
                } else {
                    rect.bottom() - 3.0
                };
                ctx.scene.fill(
                    Rect::new(rect.x, gy, rect.w, 3.0),
                    with_alpha(t.border, 0.08 * look.glow * (0.6 + 0.4 * ctx.pulse)),
                );
            }
            rect.inset_xy(10.0, 0.0)
        }
    };
    ctx.hits.push(rect, HitTarget::None);
    let gap = (ctx.metrics.cell_w * 1.6).round();
    let left: Vec<Seg> = look
        .bar_left
        .iter()
        .filter_map(|s| segment(s, state, ctx))
        .collect();
    let mut center: Vec<Seg> = look
        .bar_center
        .iter()
        .filter_map(|s| segment(s, state, ctx))
        .collect();
    // Over a fullscreen app (edge reveal) the centre offers exclusive fullscreen.
    if let Some(seg) = segment("exclusive", state, ctx) {
        center.push(seg);
    }
    let mut right: Vec<Seg> = look
        .bar_right
        .iter()
        .filter_map(|s| segment(s, state, ctx))
        .collect();
    // The eDEX Link mark shows while Link is on, before the Aetheris mark, unless the layout
    // places it itself.
    let placed = [&look.bar_left, &look.bar_center, &look.bar_right]
        .iter()
        .any(|g| g.iter().any(|s| s == "link"));
    if !placed {
        if let Some(seg) = segment("link", state, ctx) {
            let at = right
                .iter()
                .position(|s| s.target == HitTarget::Bar(BarItem::Aetheris))
                .unwrap_or(right.len());
            right.insert(at, seg);
        }
    }
    // Privacy: mic / camera in use always show, in red, at the start of the right group.
    let s = &state.status;
    if s.camera_active {
        right.insert(
            0,
            Seg {
                parts: vec![Part::Text(glyph::CAMERA.into(), t.error)],
                target: HitTarget::Status(StatusItem::Camera),
            },
        );
    }
    if s.mic_active {
        right.insert(
            0,
            Seg {
                parts: vec![Part::Text(glyph::MIC.into(), t.error)],
                target: HitTarget::Status(StatusItem::Microphone),
            },
        );
    }

    // The window title is flexible: it takes whatever the left group leaves before the
    // centre/right groups, so it must not count towards where the centre goes (a long title
    // pushed the clock off the right edge of the screen).
    let fixed_left: Vec<&Seg> = left
        .iter()
        .filter(|s| s.target != HitTarget::Bar(BarItem::Window))
        .collect();
    let lw: f32 = fixed_left
        .iter()
        .map(|s| seg_w(ctx, s, inner.h) + gap)
        .sum::<f32>();
    let cw: f32 = widths(ctx, &center, inner.h, gap);
    let rw: f32 = widths(ctx, &right, inner.h, gap);
    let cx = (inner.x + (inner.w - cw) / 2.0).max(inner.x + lw);
    let left_limit = if center.is_empty() {
        inner.right() - rw
    } else {
        cx
    } - gap;
    place(ctx, &left, inner.x, inner, gap, Some(left_limit));
    place(ctx, &center, cx, inner, gap, None);
    place(ctx, &right, inner.right() - rw, inner, gap, None);
}

fn segment(name: &str, state: &ShellState, ctx: &Ctx) -> Option<Seg> {
    let t = ctx.theme;
    let s = &state.status;
    let txt = |text: String, c: Color| Part::Text(text, c);
    Some(match name {
        "launcher" => Seg {
            parts: vec![txt(format!("{} eDEX", glyph::HEX), t.border)],
            target: HitTarget::Launcher,
        },
        "workspaces" => {
            let mut ws: Vec<(i32, bool, bool)> = state
                .workspaces
                .iter()
                .filter(|w| w.id > 0)
                .map(|w| (w.id, w.active, w.windows > 0))
                .collect();
            // Always show at least 1..5 so there is somewhere to click.
            for id in 1..=5 {
                if !ws.iter().any(|w| w.0 == id) {
                    ws.push((id, false, false));
                }
            }
            ws.sort_by_key(|w| w.0);
            Seg {
                parts: vec![Part::Hexes(ws)],
                target: HitTarget::None,
            }
        }
        "window" => {
            let title = state.active_window.clone().unwrap_or_default();
            if title.is_empty() {
                return None;
            }
            Seg {
                parts: vec![txt(title, t.text_secondary)],
                target: HitTarget::Bar(BarItem::Window),
            }
        }
        "exclusive" => {
            if !state.fullscreen_app {
                return None;
            }
            Seg {
                parts: vec![txt("⛶ EXCLUSIVE".into(), t.accent)],
                target: HitTarget::Bar(BarItem::Exclusive),
            }
        }
        "clock" => Seg {
            parts: vec![
                txt(state.clock.clone(), t.text_primary),
                txt(state.date.clone(), t.text_dim),
            ],
            target: HitTarget::Clock,
        },
        "media" => {
            let m = state.media.as_ref()?;
            let label = if m.artist.is_empty() {
                m.title.clone()
            } else {
                format!("{} — {}", m.artist, m.title)
            };
            Seg {
                parts: vec![
                    txt(
                        if m.playing { glyph::PAUSE } else { glyph::PLAY }.into(),
                        t.border,
                    ),
                    txt(truncate(&label, 32), t.text_secondary),
                ],
                target: HitTarget::Bar(BarItem::Media),
            }
        }
        "tray" => {
            if state.tray.is_empty() {
                return None;
            }
            // Drawn as one segment; individual hit boxes are added in `place`. At most
            // MAX_BAR_TRAY active icons; the rest (and idle items) go behind a "+N" part.
            let active: Vec<_> = state.tray.iter().filter(|i| !i.passive).collect();
            let shown = if active.len() == state.tray.len() && active.len() <= MAX_BAR_TRAY {
                active.len()
            } else {
                active.len().min(MAX_BAR_TRAY - 1)
            };
            let hidden = state.tray.len() - shown;
            let mut parts: Vec<Part> = active
                .iter()
                .take(shown)
                .map(|i| {
                    let c = if i.needs_attention {
                        t.warning
                    } else {
                        t.text_secondary
                    };
                    let initial = i
                        .title
                        .chars()
                        .find(|c| c.is_alphanumeric())
                        .unwrap_or('•')
                        .to_ascii_uppercase();
                    match i.icon.as_ref().and_then(|k| state.icons.get(k)) {
                        Some(img) => Part::Icon(img.clone()),
                        None => txt(format!("[{initial}]"), c),
                    }
                })
                .collect();
            if hidden > 0 {
                parts.push(txt(format!("+{hidden}"), t.text_secondary));
            }
            Seg {
                parts,
                target: HitTarget::Tray(usize::MAX),
            }
        }
        "sysmon" => {
            let si = &state.sysinfo;
            let cpu = if si.cpu_cores.is_empty() {
                0.0
            } else {
                si.cpu_cores.iter().sum::<f32>() / si.cpu_cores.len() as f32 / 100.0
            };
            let ram = if si.ram_total_kb > 0 {
                si.ram_used_kb as f32 / si.ram_total_kb as f32
            } else {
                0.0
            };
            Seg {
                parts: vec![txt(glyph::CPU.into(), t.text_dim), Part::Meters(cpu, ram)],
                target: HitTarget::Bar(BarItem::Sysmon),
            }
        }
        "network" => {
            let (g, label, c) = if let Some(ssid) = &s.wifi_ssid {
                (glyph::WIFI, truncate(ssid, 14), t.text_secondary)
            } else if s.ethernet {
                (glyph::ETHERNET, String::new(), t.text_secondary)
            } else {
                (glyph::WIFI_OFF, String::new(), t.warning)
            };
            let mut parts = vec![txt(g.into(), c)];
            if !label.is_empty() {
                parts.push(txt(label, t.text_dim));
            }
            Seg {
                parts,
                target: HitTarget::Status(StatusItem::Network),
            }
        }
        "bluetooth" => Seg {
            parts: vec![txt(
                if s.bluetooth_connected > 0 {
                    format!("{} {}", glyph::BLUETOOTH, s.bluetooth_connected)
                } else {
                    glyph::BLUETOOTH.into()
                },
                if s.bluetooth_on {
                    t.text_secondary
                } else {
                    t.text_dim
                },
            )],
            target: HitTarget::Status(StatusItem::Bluetooth),
        },
        "volume" => {
            let v = s.volume?;
            Seg {
                parts: vec![txt(
                    format!(
                        "{} {v}%",
                        if s.muted { glyph::MUTED } else { glyph::VOLUME }
                    ),
                    if s.muted {
                        t.text_dim
                    } else {
                        t.text_secondary
                    },
                )],
                target: HitTarget::Status(StatusItem::Volume),
            }
        }
        "brightness" => {
            let b = s.brightness?;
            Seg {
                parts: vec![txt(format!("{} {b}%", glyph::BRIGHTNESS), t.text_secondary)],
                target: HitTarget::Status(StatusItem::Brightness),
            }
        }
        "battery" => {
            let p = s.battery_pct?;
            let c = match p {
                _ if s.battery_charging => t.accent,
                0..=10 => t.error,
                11..=25 => t.warning,
                _ => t.text_secondary,
            };
            Seg {
                parts: vec![txt(
                    format!(
                        "{} {p}%",
                        if s.battery_charging {
                            glyph::CHARGING
                        } else {
                            glyph::BATTERY
                        }
                    ),
                    c,
                )],
                target: HitTarget::Status(StatusItem::Battery),
            }
        }
        "link" => {
            let m = state.link.mark()?;
            let c = link_color(ctx, m.tone);
            let mut parts = vec![txt(glyph::PHONE.into(), c), txt(m.label, c)];
            if let Some(p) = m.progress {
                parts.push(Part::Progress(p, c));
            }
            Seg {
                parts,
                target: HitTarget::Bar(BarItem::Link),
            }
        }
        "aetheris" => {
            // The Aetheris mark (a hex "A" in the eDEX style) coloured by state, so it reads as
            // Aetheris and not as an anonymous dot; unpaired says so and opens pairing.
            let (c, hint) = match state.aetheris {
                AetherisStatus::Unpaired => (t.text_dim, Some("pair")),
                AetherisStatus::Offline => (t.text_dim, Some("offline")),
                AetherisStatus::Idle => (t.accent, None),
                AetherisStatus::Working => (t.accent, Some("working")),
                AetherisStatus::Waiting => (t.warning, Some("? waiting")),
            };
            let mut parts = vec![Part::Mark(c)];
            if let Some(h) = hint {
                parts.push(txt(h.into(), c));
            }
            if s.unread_notifications > 0 && !s.dnd {
                parts.push(txt(
                    format!("{} {}", glyph::BELL, s.unread_notifications),
                    t.warning,
                ));
            } else if s.dnd {
                parts.push(txt(glyph::BELL_OFF.into(), t.text_dim));
            }
            Seg {
                parts,
                target: HitTarget::Bar(BarItem::Aetheris),
            }
        }
        _ => return None,
    })
}

/// The eDEX Link mark's colour for its state (shared with the classic top bar).
pub fn link_color(ctx: &Ctx, tone: crate::state::LinkTone) -> Color {
    match tone {
        crate::state::LinkTone::Dim => ctx.theme.text_dim,
        crate::state::LinkTone::Connected => ctx.theme.accent,
        crate::state::LinkTone::Low => ctx.theme.warning,
    }
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(n.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn text_w(ctx: &Ctx, text: &str) -> f32 {
    // Measured advances of the UI font at the bar's text size (the mono-cell estimate clipped
    // the clock at the screen edge with proportional fonts).
    ctx.text_w(text, ctx.small()).ceil() + 2.0
}

fn part_w(ctx: &Ctx, p: &Part, h: f32) -> f32 {
    match p {
        Part::Text(s, _) => text_w(ctx, s),
        Part::Hexes(ws) => ws.len() as f32 * ((h * 0.62).max(18.0).min(h) + 4.0),
        Part::Meters(..) => h * 1.4,
        Part::Progress(..) => (h * 1.2).round(),
        Part::Mark(_) => (h * 0.66).round(),
        Part::Icon(_) => (h * 0.62).round(),
    }
}

fn seg_w(ctx: &Ctx, seg: &Seg, h: f32) -> f32 {
    let inner_gap = 6.0;
    seg.parts.iter().map(|p| part_w(ctx, p, h)).sum::<f32>()
        + inner_gap * seg.parts.len().saturating_sub(1) as f32
}

fn widths(ctx: &Ctx, segs: &[Seg], h: f32, gap: f32) -> f32 {
    if segs.is_empty() {
        return 0.0;
    }
    segs.iter().map(|s| seg_w(ctx, s, h)).sum::<f32>() + gap * (segs.len() - 1) as f32
}

fn place(ctx: &mut Ctx, segs: &[Seg], mut x: f32, bar: Rect, gap: f32, limit: Option<f32>) {
    let t = ctx.theme;
    let h = bar.h;
    let size = ctx.small();
    let line = ctx.line();
    let ty = bar.y + (h - line) / 2.0;
    for seg in segs {
        let mut w = seg_w(ctx, seg, h);
        if let Some(l) = limit {
            if x >= l {
                break;
            }
            w = w.min(l - x);
        }
        let seg_rect = Rect::new(x, bar.y, w, h);
        if seg.target != HitTarget::None && seg.target != HitTarget::Tray(usize::MAX) {
            ctx.hits.push(seg_rect, seg.target);
        }
        let mut px = x;
        for (pi, p) in seg.parts.iter().enumerate() {
            let pw = part_w(ctx, p, h).min(seg_rect.right() - px).max(0.0);
            match p {
                Part::Text(s, c) => {
                    ctx.scene.text_aligned(
                        Rect::new(px, ty, pw, line),
                        size,
                        *c,
                        Align::Left,
                        s.clone(),
                    );
                    if seg.target == HitTarget::Tray(usize::MAX) {
                        // A text part in the tray is an icon fallback or the "+N" chip.
                        let target = if s.starts_with('+') {
                            crate::hit::TRAY_OVERFLOW
                        } else {
                            pi
                        };
                        ctx.hits
                            .push(Rect::new(px, bar.y, pw, h), HitTarget::Tray(target));
                    }
                }
                Part::Hexes(ws) => {
                    let hs = (h * 0.62).max(18.0).min(h);
                    let mut hx = px;
                    for (id, active, occupied) in ws {
                        let r = Rect::new(hx, bar.y + (h - hs) / 2.0, hs, hs);
                        let fill = if *active {
                            with_alpha(t.border, 0.85)
                        } else if *occupied {
                            with_alpha(t.border, 0.25)
                        } else {
                            [0.0; 4]
                        };
                        ctx.scene.shape(
                            RectKind::Hexagon,
                            r,
                            fill,
                            with_alpha(t.border, if *active { 1.0 } else { 0.55 }),
                            1.0,
                        );
                        let label_c = if *active {
                            mix(t.background, [0.0, 0.0, 0.0, 1.0], 0.3)
                        } else {
                            t.text_secondary
                        };
                        let fs = (hs * 0.5).round().clamp(9.0, size);
                        let lh = (fs * 1.4).round();
                        ctx.scene.text_aligned(
                            Rect::new(r.x, r.y + (r.h - lh) / 2.0, r.w, lh),
                            fs,
                            label_c,
                            Align::Center,
                            id.to_string(),
                        );
                        ctx.hits.push(r, HitTarget::Workspace(*id as u32));
                        hx += hs + 4.0;
                    }
                }
                Part::Meters(cpu, ram) => {
                    let mh = (h * 0.16).round().max(3.0);
                    let mw = pw;
                    let y0 = bar.y + h / 2.0 - mh - 1.0;
                    ctx.scene.bar(
                        Rect::new(px, y0, mw, mh),
                        *cpu,
                        with_alpha(t.border, 0.15),
                        t.border,
                    );
                    ctx.scene.bar(
                        Rect::new(px, y0 + mh + 2.0, mw, mh),
                        *ram,
                        with_alpha(t.border, 0.15),
                        t.accent,
                    );
                }
                Part::Progress(frac, c) => {
                    let mh = (h * 0.18).round().max(3.0);
                    ctx.scene.bar(
                        Rect::new(px, bar.y + (h - mh) / 2.0, pw, mh),
                        *frac,
                        with_alpha(*c, 0.18),
                        *c,
                    );
                }
                Part::Icon(img) => {
                    let d = (h * 0.62).round();
                    let r = Rect::new(px, bar.y + (h - d) / 2.0, d, d);
                    ctx.scene.image(r, img, crate::scene::ImageOptions::icon());
                    if seg.target == HitTarget::Tray(usize::MAX) {
                        ctx.hits
                            .push(Rect::new(px, bar.y, pw, h), HitTarget::Tray(pi));
                    }
                }
                Part::Mark(c) => {
                    let d = (h * 0.66).round();
                    let r = Rect::new(px, bar.y + (h - d) / 2.0, d, d);
                    ctx.scene
                        .shape(RectKind::Hexagon, r, with_alpha(*c, 0.18), *c, 1.5);
                    let fs = (d * 0.55).round().max(9.0);
                    let lh = (fs * 1.4).round();
                    ctx.scene.text_bold(
                        Rect::new(r.x, r.y + (r.h - lh) / 2.0, r.w, lh),
                        fs,
                        *c,
                        Align::Center,
                        "A",
                    );
                }
            }
            px += pw + 6.0;
        }
        x += w + gap;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> ShellState {
        let mut s = ShellState::new(
            crate::theme::builtin_tron(),
            crate::layout::Metrics::default(),
        );
        s.clock = "14:27:09".into();
        s.date = "Thu 17 Dec 2026".into();
        s
    }

    #[test]
    fn a_long_window_title_does_not_push_the_clock_off_centre() {
        let (w, h) = (1366.0, 30.0);
        let mut s = state();
        s.active_window = Some("x".into());
        let short = crate::shell::render_bar(&s, w, h);
        let centred = short.hits.rect_of(HitTarget::Clock).unwrap();
        s.active_window = Some("A very long browser tab title ".repeat(8));
        let long = crate::shell::render_bar(&s, w, h);
        let clock = long.hits.rect_of(HitTarget::Clock).unwrap();
        assert_eq!(clock, centred);
        let title = long.hits.rect_of(HitTarget::Bar(BarItem::Window)).unwrap();
        assert!(title.right() <= clock.x, "title {title:?} clock {clock:?}");
    }
}
