//! The classic layout's side panels as tab containers: the left one always has FILESYSTEM, the
//! right one SYSTEM; "+" adds Aetheris, agents, notifications, calendar, media or quick toggles
//! (a menu drawn inline under the tab row), added tabs have a "×".

use crate::{
    geometry::{with_alpha, Rect},
    hit::{HitTarget, PanelItem, PanelSide},
    overlays::{aetheris, notifications, sidebar},
    panels::{filesystem_view, sysinfo},
    scene::Align,
    state::{PanelFocus, ShellState},
    widgets::{char_w, Ctx},
};

/// Width of the FILESYSTEM panel's "FILES ▸" header button (see `filesystem_view`).
const FILES_BUTTON_W: f32 = 74.0;

/// Tab label of a panel id.
pub fn tab_label(id: &str) -> &'static str {
    match id {
        "filesystem" => "FILESYSTEM",
        "system" => "SYSTEM",
        "aetheris" => "AETHERIS",
        "agents" => "AGENTS",
        "notifications" => "NOTIFICATIONS",
        "calendar" => "CALENDAR",
        "media" => "MEDIA",
        "quick-toggles" => "TOGGLES",
        "notes" => "NOTES",
        "link" => "PHONE",
        _ => "?",
    }
}

/// Menu entry of a panel id.
pub fn menu_label(id: &str) -> &'static str {
    match id {
        "aetheris" => "Aetheris chat",
        "agents" => "Agents: Aetheris threads and workers",
        "notifications" => "Notifications",
        "calendar" => "Calendar",
        "media" => "Media player",
        "quick-toggles" => "Quick toggles and sliders",
        "notes" => "Quick notes",
        "link" => "eDEX Link: phone, texts, files",
        // System panel sections
        "host" => "HOST: name, uptime, kernel, load",
        "cpu" => "CPU: model, frequency, per-core load",
        "memory" => "MEMORY: point grid and swap",
        "gpu" => "GPU: load, memory, clock, power",
        "temperatures" => "TEMPERATURES: hottest sensors",
        "network" => "NETWORK: interface and traffic",
        "storage" => "STORAGE: every drive",
        "processes" => "PROCESSES: top processes",
        _ => "?",
    }
}

/// Row height of the "+" menu.
pub fn menu_row_h(line: f32) -> f32 {
    (line * 1.35).round()
}

/// Draw the side panel `side` into `rect`.
pub fn draw(ctx: &mut Ctx, rect: Rect, state: &ShellState, side: PanelSide) {
    let t = ctx.theme;
    let left = side.is_left();
    let (tabs, active) = state.look.side_panels(left);
    let active_id = state.look.active_panel(left).to_string();
    // The frame and its header bar, as `Ctx::frame` draws them; the tabs go into the bar.
    ctx.frame(rect, None);
    let line = ctx.line();
    let bar = Rect::new(rect.x + 1.0, rect.y + 1.0, rect.w - 2.0, line);
    ctx.scene.fill(bar, with_alpha(t.border, 0.12));
    ctx.scene
        .hline(bar.x, bar.bottom(), bar.w, with_alpha(t.border, 0.5));
    let mut inner = Rect::new(
        rect.x + 6.0,
        bar.bottom() + 4.0,
        rect.w - 12.0,
        rect.bottom() - bar.bottom() - 10.0,
    );

    // The "+" menu opens inline under the tab row and pushes the panel down (text is drawn
    // above every fill, so nothing may sit under it).
    let menu = state.panel_menu.as_ref().filter(|m| m.side == side);
    let menu_rect = menu.map(|m| {
        let h = menu_row_h(line) * (m.items.len().max(1) + 1) as f32 + 8.0;
        let r = Rect::new(inner.x, inner.y, inner.w, h.min(inner.h));
        inner = Rect::new(inner.x, r.bottom() + 6.0, inner.w, inner.h - r.h - 6.0);
        r
    });

    let mark = ctx.scene.mark();
    draw_tab(ctx, rect, inner, state, &active_id, line);
    if state.animations && state.motion.page_panel == Some(left) {
        let p = crate::motion::presence(state.motion.page, state.now);
        ctx.scene
            .fade_since(mark, 0.35 + 0.65 * p, 0.0, (1.0 - p) * 10.0);
    }

    draw_tabs(ctx, bar, state, side, tabs, active, &active_id);
    if let (Some(m), Some(r)) = (menu, menu_rect) {
        draw_menu(ctx, r, &m.items, m.system_insert.is_some());
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_tabs(
    ctx: &mut Ctx,
    bar: Rect,
    state: &ShellState,
    side: PanelSide,
    tabs: &[String],
    active: usize,
    active_id: &str,
) {
    let t = ctx.theme;
    let small = ctx.small();
    let cw = char_w(ctx.metrics) * 0.9;
    let single = tabs.len() <= 1;
    let plus_w = (bar.h * 1.1).round();
    let close_w = (cw * 2.0).round();
    let right = bar.right()
        - if active_id == "filesystem" {
            FILES_BUTTON_W
        } else {
            4.0
        };
    // Natural widths; when they do not fit, every tab but the active one shrinks equally.
    let labels: Vec<String> = tabs
        .iter()
        .map(|id| {
            if id == "filesystem" {
                filesystem_view::title(state).to_string()
            } else {
                tab_label(id).to_string()
            }
        })
        .collect();
    let mut widths: Vec<f32> = labels
        .iter()
        .enumerate()
        .map(|(i, l)| {
            (l.chars().count() as f32 * cw).ceil() + 16.0 + if i > 0 { close_w } else { 0.0 }
        })
        .collect();
    let avail = (right - bar.x - plus_w - 6.0).max(0.0);
    let total: f32 = widths.iter().sum();
    if total > avail && widths.len() > 1 {
        let fixed = widths[active.min(widths.len() - 1)];
        let others = (widths.len() - 1) as f32;
        let each = ((avail - fixed) / others).max(close_w + 24.0);
        for (i, w) in widths.iter_mut().enumerate() {
            if i != active {
                *w = w.min(each);
            }
        }
    }
    let mut x = bar.x;
    for (i, label) in labels.iter().enumerate() {
        let w = widths[i].min((right - plus_w - 4.0 - x).max(0.0));
        if w < 12.0 {
            break;
        }
        let r = Rect::new(x, bar.y, w, bar.h);
        let is_active = i == active;
        if !single {
            if is_active {
                ctx.scene.fill(r, with_alpha(t.border, 0.16));
                ctx.scene
                    .fill(Rect::new(r.x, r.bottom() - 2.0, r.w, 2.0), t.border);
            }
            ctx.scene
                .vline(r.right(), r.y + 3.0, r.h - 6.0, with_alpha(t.border, 0.3));
        }
        let text_w = r.w - 16.0 - if i > 0 { close_w } else { 0.0 };
        let text_r = Rect::new(r.x + 8.0, r.y, text_w.max(0.0), r.h);
        // Shrunk tabs end in "…" rather than a clipped letter.
        let fits = (text_w / cw).floor().max(1.0) as usize;
        let label = if label.chars().count() > fits {
            let mut l: String = label.chars().take(fits.saturating_sub(1).max(1)).collect();
            l.push('…');
            l
        } else {
            label.clone()
        };
        if is_active || single {
            ctx.scene
                .text_bold(text_r, small, t.border, Align::Left, label);
        } else {
            ctx.scene
                .text_aligned(text_r, small, t.text_secondary, Align::Left, label);
        }
        ctx.hits.push(r, HitTarget::Panel(PanelItem::Tab(side, i)));
        if i > 0 {
            let c = Rect::new(r.right() - close_w - 4.0, r.y, close_w, r.h);
            ctx.scene.text_aligned(
                c,
                small,
                if is_active {
                    t.text_secondary
                } else {
                    t.text_dim
                },
                Align::Center,
                "×",
            );
            ctx.hits
                .push(c, HitTarget::Panel(PanelItem::TabClose(side, i)));
        }
        x += w;
    }
    let open = state.panel_menu.as_ref().is_some_and(|m| m.side == side);
    let p = Rect::new(x + 4.0, bar.y + 2.0, plus_w, bar.h - 4.0);
    if open {
        ctx.scene.fill(p, with_alpha(t.border, 0.3));
    }
    ctx.scene.stroke(p, with_alpha(t.border, 0.45), 1.0);
    ctx.scene.text_aligned(
        Rect::new(p.x, bar.y, p.w, bar.h),
        small,
        t.border,
        Align::Center,
        "+",
    );
    ctx.hits.push(p, HitTarget::Panel(PanelItem::Add(side)));
}

fn draw_menu(ctx: &mut Ctx, r: Rect, items: &[String], sections: bool) {
    let t = ctx.theme;
    let line = ctx.line();
    let small = ctx.small();
    let row_h = menu_row_h(line);
    ctx.scene.fill(r, with_alpha(t.border, 0.08));
    ctx.scene.stroke(r, with_alpha(t.border, 0.6), 1.0);
    ctx.scene.text_bold(
        Rect::new(
            r.x + 8.0,
            r.y + 4.0 + (row_h - line) / 2.0,
            r.w - 16.0,
            line,
        ),
        small,
        t.border,
        Align::Left,
        if sections {
            "ADD A SECTION  //  Esc closes"
        } else {
            "ADD A PANEL  //  Esc closes"
        },
    );
    let mut y = r.y + 4.0 + row_h;
    if items.is_empty() {
        ctx.label_small(
            Rect::new(r.x + 8.0, y + (row_h - line) / 2.0, r.w - 16.0, line),
            if sections {
                "every section is already shown"
            } else {
                "every panel is already shown"
            },
            t.text_dim,
        );
        return;
    }
    for (i, id) in items.iter().enumerate() {
        let row = Rect::new(r.x + 4.0, y, r.w - 8.0, row_h - 2.0);
        ctx.scene.fill(row, with_alpha(t.border, 0.06));
        ctx.label_small(
            Rect::new(row.x + 6.0, row.y + (row.h - line) / 2.0, 18.0, line),
            "+",
            t.border,
        );
        ctx.label_small(
            Rect::new(
                row.x + 22.0,
                row.y + (row.h - line) / 2.0,
                row.w - 28.0,
                line,
            ),
            menu_label(id),
            t.text_primary,
        );
        ctx.hits.push(row, HitTarget::Panel(PanelItem::MenuItem(i)));
        y += row_h;
    }
}

/// The active tab's content.
fn draw_tab(
    ctx: &mut Ctx,
    rect: Rect,
    inner: Rect,
    state: &ShellState,
    active_id: &str,
    line: f32,
) {
    let t = ctx.theme;
    match active_id {
        "filesystem" => filesystem_view::draw_in(ctx, rect, inner, state),
        "system" => sysinfo::draw_body(ctx, inner, state, true),
        "aetheris" => {
            let editing = state.focus == PanelFocus::Aetheris && state.shell_focused;
            aetheris::draw_chat_focused(ctx, inner, state, editing)
        }
        "agents" => aetheris::draw_agents(ctx, inner, state),
        "notes" => {
            let editing = state.focus == PanelFocus::Notes && state.shell_focused;
            crate::panels::notes::draw(ctx, inner, state, editing)
        }
        "notifications" => notifications::draw_list(ctx, inner, state),
        "calendar" => {
            let h = inner.h.min(line * 10.0);
            sidebar::calendar(ctx, Rect::new(inner.x, inner.y, inner.w, h), state)
        }
        "media" => {
            if state.media.is_some() {
                let h = inner.h.min(line * 4.0);
                sidebar::media(ctx, Rect::new(inner.x, inner.y, inner.w, h), state)
            } else {
                ctx.label_small(
                    Rect::new(inner.x + 6.0, inner.y, inner.w, line),
                    "no media player",
                    t.text_dim,
                );
            }
        }
        "quick-toggles" => sidebar::toggles(ctx, inner, state),
        "link" => {
            let editing = state.focus == PanelFocus::Link && state.shell_focused;
            crate::panels::link::draw(ctx, inner, state, editing)
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{hit::HitMap, layout::Metrics, scene::Scene, state::PanelMenu, theme};

    fn render(state: &ShellState, side: PanelSide) -> (Scene, HitMap) {
        let mut scene = Scene::new(400.0, 900.0, [0.0; 4]);
        let mut hits = HitMap::default();
        {
            let mut ctx = Ctx {
                scene: &mut scene,
                hits: &mut hits,
                theme: &state.theme,
                metrics: &state.metrics,
                pulse: 0.5,
            };
            draw(&mut ctx, Rect::new(0.0, 0.0, 400.0, 900.0), state, side);
        }
        (scene, hits)
    }

    fn state() -> ShellState {
        ShellState::new(theme::builtin_edex(), Metrics::default())
    }

    #[test]
    fn permanent_tabs_have_no_close_button() {
        let mut s = state();
        s.look.left_panels = vec!["filesystem".into(), "aetheris".into()];
        s.look.left_active = 1;
        let (_, hits) = render(&s, PanelSide::Left);
        let close = |i| hits.rect_of(HitTarget::Panel(PanelItem::TabClose(PanelSide::Left, i)));
        assert!(close(0).is_none());
        assert!(close(1).is_some());
        assert!(hits
            .rect_of(HitTarget::Panel(PanelItem::Add(PanelSide::Left)))
            .is_some());
    }

    #[test]
    fn default_panels_draw_todays_titles() {
        let s = state();
        for (side, title) in [
            (PanelSide::Left, "FILESYSTEM"),
            (PanelSide::Right, "SYSTEM"),
        ] {
            let (scene, hits) = render(&s, side);
            assert!(
                scene
                    .texts
                    .iter()
                    .any(|t| t.spans.iter().any(|s| s.text == title)),
                "{title}"
            );
            assert!(hits
                .rect_of(HitTarget::Panel(PanelItem::Tab(side, 1)))
                .is_none());
        }
    }

    #[test]
    fn menu_lists_items_and_pushes_the_panel_down() {
        let mut s = state();
        s.look.right_panels = vec!["system".into(), "agents".into()];
        s.look.right_active = 1;
        s.ae.paired = true;
        s.ae.threads = vec![crate::state::AeThreadView {
            id: "main".into(),
            title: "Main".into(),
            state: "running".into(),
            pending_questions: 1,
            activity: String::new(),
            preview: String::new(),
        }];
        let (_, plain) = render(&s, PanelSide::Right);
        let row = |h: &HitMap| h.rect_of(HitTarget::Panel(PanelItem::Agent(0))).unwrap();
        s.panel_menu = Some(PanelMenu {
            system_insert: None,
            side: PanelSide::Right,
            items: vec!["aetheris".into(), "calendar".into()],
        });
        let (_, hits) = render(&s, PanelSide::Right);
        let m0 = hits
            .rect_of(HitTarget::Panel(PanelItem::MenuItem(0)))
            .unwrap();
        assert!(hits
            .rect_of(HitTarget::Panel(PanelItem::MenuItem(1)))
            .is_some());
        assert!(hits
            .rect_of(HitTarget::Panel(PanelItem::MenuItem(2)))
            .is_none());
        // The other side's menu is not drawn here.
        let (_, left) = render(&s, PanelSide::Left);
        assert!(left
            .rect_of(HitTarget::Panel(PanelItem::MenuItem(0)))
            .is_none());
        // The agents list starts below the menu.
        let menu_bottom = hits
            .rect_of(HitTarget::Panel(PanelItem::MenuItem(1)))
            .unwrap()
            .bottom();
        assert!(m0.y > 20.0);
        assert!(row(&hits).y > menu_bottom, "the list moves below the menu");
        assert!(row(&plain).y < m0.y + 1.0);
    }
}
