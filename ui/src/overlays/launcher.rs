//! Application launcher overlay.

use crate::{
    geometry::{with_alpha, Rect},
    hit::HitTarget,
    scene::Align,
    state::ShellState,
    widgets::Ctx,
};

pub const VISIBLE_RESULTS: usize = 8;

pub fn draw(ctx: &mut Ctx, screen: Rect, state: &ShellState) {
    let t = ctx.theme;
    let line = ctx.line();
    let row_h = (line * 1.9).round();
    let w = (screen.w * 0.5).clamp(420.0, 760.0);
    // Input, rows, and the hint line at the bottom.
    let h = line * 3.6 + row_h * VISIBLE_RESULTS as f32 + 24.0;
    let panel = Rect::new((screen.w - w) / 2.0, (screen.h * 0.18).round(), w, h).round();
    ctx.backdrop(screen);
    let inner = ctx.frame(
        panel,
        Some("LAUNCH  //  type to search, Enter to run, Ctrl+Enter to run in terminal"),
    );
    ctx.hits.push(panel, HitTarget::OverlayPanel);

    let input = Rect::new(inner.x, inner.y, inner.w, line * 1.6);
    let l = &state.launcher;
    let sel = l
        .anchor
        .filter(|a| *a != l.caret)
        .map(|a| (a.min(l.caret), a.max(l.caret)));
    ctx.text_input_at(
        input,
        &l.query,
        "search apps, files, emoji, …",
        true,
        false,
        l.caret.min(l.query.chars().count()),
        sel,
        HitTarget::OverlayPanel,
    );

    // Hint line and position counter.
    let s = ctx.small();
    let footer = Rect::new(inner.x + 6.0, inner.bottom() - line, inner.w - 12.0, line);
    ctx.scene
        .hline(inner.x, footer.y - 3.0, inner.w, with_alpha(t.border, 0.25));
    let counter = (l.results.len() > VISIBLE_RESULTS)
        .then(|| format!("{} / {}", l.selected + 1, l.results.len()));
    let counter_w = counter
        .as_ref()
        .map_or(0.0, |c| c.chars().count() as f32 * s * 0.62 + 12.0);
    if !l.hint.is_empty() {
        ctx.scene.text(
            Rect::new(footer.x, footer.y, footer.w - counter_w, line),
            s,
            t.text_dim,
            l.hint.clone(),
        );
    }
    if let Some(c) = counter {
        ctx.scene
            .text_aligned(footer, s, t.text_dim, Align::Right, c);
    }

    let list_y = input.bottom() + 8.0;
    if l.results.is_empty() {
        ctx.label(
            Rect::new(inner.x + 6.0, list_y, inner.w, line),
            if l.query.is_empty() {
                "no applications found"
            } else {
                "no matches"
            },
            t.text_dim,
        );
        return;
    }
    let start = l.scroll.min(l.results.len().saturating_sub(1));
    for (vi, (i, res)) in l
        .results
        .iter()
        .enumerate()
        .skip(start)
        .take(VISIBLE_RESULTS)
        .enumerate()
    {
        let r = Rect::new(inner.x, list_y + vi as f32 * row_h, inner.w, row_h);
        let selected = i == l.selected;
        ctx.row(r, selected, HitTarget::OverlayItem(i as u32));

        // Kind badge: a thin outlined tag at the right.
        let mut right = r.right() - 10.0;
        if !res.badge.is_empty() {
            let bw = res.badge.chars().count() as f32 * s * 0.62 + 12.0;
            let badge = Rect::new(right - bw, r.y + 4.0, bw, s + 6.0).round();
            ctx.scene.panel(
                badge,
                with_alpha(t.border, if selected { 0.16 } else { 0.06 }),
                with_alpha(t.border, if selected { 0.9 } else { 0.5 }),
                1.0,
                0.0,
            );
            ctx.scene.text_aligned(
                Rect::new(badge.x, badge.y + (badge.h - line) / 2.0, badge.w, line),
                s,
                if selected {
                    t.text_primary
                } else {
                    with_alpha(t.border, 0.85)
                },
                Align::Center,
                res.badge.clone(),
            );
            right = badge.x - 8.0;
        }
        if let Some(detail) = &res.detail {
            ctx.scene.text_aligned(
                Rect::new(r.x, r.y + 2.0, right - r.x, line),
                s,
                with_alpha(t.border, 0.7),
                Align::Right,
                detail.clone(),
            );
            right -= detail.chars().count() as f32 * s * 0.62 + 10.0;
        }

        // App icon on the left; the text moves over when there is one.
        let icon = res.icon.as_ref().and_then(|k| state.icons.get(k));
        let tx = if let Some(img) = icon {
            let d = (row_h - 10.0).min(32.0);
            ctx.scene.image(
                Rect::new(r.x + 8.0, r.y + (row_h - d) / 2.0, d, d),
                img,
                crate::scene::ImageOptions::icon(),
            );
            r.x + d + 18.0
        } else if res.badge == "APP" {
            // No icon (yet): a lettered tile keeps the column aligned.
            let d = (row_h - 10.0).min(32.0);
            let tile = Rect::new(r.x + 8.0, r.y + (row_h - d) / 2.0, d, d);
            ctx.scene
                .fill_rounded(tile, with_alpha(t.border, 0.18), 6.0);
            let initial = res
                .title
                .chars()
                .find(|c| c.is_alphanumeric())
                .unwrap_or('?')
                .to_uppercase()
                .to_string();
            ctx.scene.text_aligned(
                Rect::new(tile.x, tile.y + (d - line) / 2.0, d, line),
                ctx.font(),
                t.border,
                Align::Center,
                initial,
            );
            r.x + d + 18.0
        } else {
            r.x + 10.0
        };
        let title_color = if res.badge.is_empty() {
            t.text_dim
        } else if selected {
            t.text_primary
        } else {
            t.text_secondary
        };
        ctx.label(
            Rect::new(tx, r.y + 2.0, (right - tx - 6.0).max(40.0), line),
            &res.title,
            title_color,
        );
        if let Some(sub) = &res.subtitle {
            ctx.scene.text(
                Rect::new(tx, r.y + line - 2.0, r.right() - tx - 10.0, line),
                s,
                t.text_dim,
                sub.clone(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        hit::HitMap,
        layout::Metrics,
        scene::Scene,
        state::{LauncherResult, OverlayKind},
        theme::builtin_tron,
    };

    fn draw_with(results: Vec<LauncherResult>, selected: usize) -> (Scene, HitMap) {
        let mut state = ShellState::new(builtin_tron(), Metrics::default());
        state.overlay = Some(OverlayKind::Launcher);
        state.launcher.query = "fi".into();
        state.launcher.hint = "Enter launch".into();
        state.launcher.results = results;
        state.launcher.selected = selected;
        let mut scene = Scene::new(1920.0, 1080.0, [0.0; 4]);
        let mut hits = HitMap::default();
        let theme = state.theme.clone();
        let metrics = state.metrics;
        let mut ctx = Ctx {
            scene: &mut scene,
            hits: &mut hits,
            theme: &theme,
            metrics: &metrics,
            pulse: 0.5,
        };
        draw(&mut ctx, Rect::new(0.0, 0.0, 1920.0, 1080.0), &state);
        (scene, hits)
    }

    fn text_of(t: &crate::scene::TextSpec) -> String {
        t.spans.iter().map(|s| s.text.as_str()).collect()
    }

    fn row(i: usize, badge: &str) -> LauncherResult {
        LauncherResult {
            title: format!("Result {i}"),
            subtitle: Some("subtitle".into()),
            badge: badge.into(),
            detail: (badge == "APP").then(|| "UTILITY".into()),
            icon: None,
        }
    }

    #[test]
    fn rows_badges_and_hint_are_drawn_inside_the_panel() {
        let results: Vec<_> = (0..12)
            .map(|i| row(i, if i % 2 == 0 { "APP" } else { "CALC" }))
            .collect();
        let (scene, hits) = draw_with(results, 0);
        let panel = hits.rect_of(HitTarget::OverlayPanel).unwrap();
        for i in 0..VISIBLE_RESULTS as u32 {
            let r = hits.rect_of(HitTarget::OverlayItem(i)).unwrap();
            assert!(r.y >= panel.y && r.bottom() <= panel.bottom(), "row {i}");
        }
        assert!(hits.rect_of(HitTarget::OverlayItem(8)).is_none());
        let texts: Vec<String> = scene.texts.iter().map(text_of).collect();
        for want in [
            "APP",
            "CALC",
            "UTILITY",
            "Enter launch",
            "1 / 12",
            "Result 0",
        ] {
            assert!(
                texts.iter().any(|t| t == want),
                "{want} missing from {texts:?}"
            );
        }
        // The hint line sits below the last row.
        let last = hits
            .rect_of(HitTarget::OverlayItem(VISIBLE_RESULTS as u32 - 1))
            .unwrap();
        let hint = scene
            .texts
            .iter()
            .find(|t| text_of(t) == "Enter launch")
            .unwrap();
        assert!(hint.bounds.y >= last.bottom() - 1.0);
    }

    #[test]
    fn preset_query_puts_the_caret_after_it() {
        let mut l = crate::state::LauncherState {
            selected: 3,
            anchor: Some(0),
            ..Default::default()
        };
        l.set_query(":");
        assert_eq!(
            (l.query.as_str(), l.caret, l.anchor, l.selected),
            (":", 1, None, 0)
        );
        // Char count, not bytes: the first key typed in the overview can be non-ASCII.
        l.set_query("é");
        assert_eq!(l.caret, 1);
    }

    #[test]
    fn status_rows_have_no_badge() {
        let (scene, _) = draw_with(
            vec![LauncherResult {
                title: "indexing ~…".into(),
                ..Default::default()
            }],
            0,
        );
        assert!(scene.texts.iter().any(|t| text_of(t) == "indexing ~…"));
        assert!(!scene.texts.iter().any(|t| text_of(t).is_empty()));
    }
}
