//! Drawing helpers shared by panels and overlays.

use crate::{
    geometry::{mix, with_alpha, Color, Rect},
    hit::{HitMap, HitTarget},
    layout::Metrics,
    scene::{Align, RectKind, Scene},
    theme::Theme,
};

/// Approximate width of one UI-font character for `metrics` (the UI fonts are mono or close).
pub fn char_w(metrics: &Metrics) -> f32 {
    metrics.cell_w * metrics.ui_font / metrics.term_font.max(1.0)
}

/// Estimated drawn width of `text` at `size`: measured per-class advances (lowercase vs
/// uppercase/digits) with a small safety margin; wide (CJK, emoji) characters count double.
pub fn text_w(metrics: &Metrics, text: &str, size: f32) -> f32 {
    let k = size / metrics.ui_font.max(1.0) * 1.04;
    let (lo, up) = if metrics.ui_lower_w > 0.0 {
        (
            metrics.ui_lower_w,
            metrics.ui_upper_w.max(metrics.ui_lower_w),
        )
    } else {
        let c = char_w(metrics);
        (c, c)
    };
    text.chars()
        .map(|c| {
            let cols = unicode_width::UnicodeWidthChar::width(c).unwrap_or(0) as f32;
            let w = if c.is_uppercase() || c.is_ascii_digit() || !c.is_ascii() {
                up
            } else {
                lo
            };
            cols * w * k
        })
        .sum()
}

/// Everything a drawing function needs.
pub struct Ctx<'a> {
    pub scene: &'a mut Scene,
    pub hits: &'a mut HitMap,
    pub theme: &'a Theme,
    pub metrics: &'a Metrics,
    pub pulse: f32,
}

impl Ctx<'_> {
    pub fn font(&self) -> f32 {
        self.metrics.ui_font
    }

    pub fn small(&self) -> f32 {
        (self.metrics.ui_font * 0.85).round()
    }

    pub fn line(&self) -> f32 {
        self.metrics.line
    }

    /// Panel frame with the eDEX glowing border.
    pub fn frame(&mut self, rect: Rect, title: Option<&str>) -> Rect {
        let t = self.theme;
        let glow = t.glow * (0.5 + 0.5 * self.pulse);
        self.scene.panel(rect, t.panel_bg, t.border, 1.0, glow);
        // corner accents
        let c = 10.0;
        let accent = t.border;
        for (x, y, dx, dy) in [
            (rect.x, rect.y, 1.0, 1.0),
            (rect.right() - c, rect.y, 1.0, 1.0),
            (rect.x, rect.bottom() - 2.0, 1.0, -1.0),
            (rect.right() - c, rect.bottom() - 2.0, 1.0, -1.0),
        ] {
            let _ = (dx, dy);
            self.scene.fill(Rect::new(x, y, c, 2.0), accent);
        }
        for (x, y) in [
            (rect.x, rect.y),
            (rect.right() - 2.0, rect.y),
            (rect.x, rect.bottom() - c),
            (rect.right() - 2.0, rect.bottom() - c),
        ] {
            self.scene.fill(Rect::new(x, y, 2.0, c), accent);
        }
        if let Some(title) = title {
            let h = self.line();
            let bar = Rect::new(rect.x + 1.0, rect.y + 1.0, rect.w - 2.0, h);
            self.scene.fill(bar, with_alpha(t.border, 0.12));
            self.scene.text_bold(
                Rect::new(bar.x + 8.0, bar.y, bar.w - 16.0, h),
                self.small(),
                t.border,
                Align::Left,
                title,
            );
            self.scene
                .hline(bar.x, bar.bottom(), bar.w, with_alpha(t.border, 0.5));
            Rect::new(
                rect.x + 6.0,
                bar.bottom() + 4.0,
                rect.w - 12.0,
                rect.bottom() - bar.bottom() - 10.0,
            )
        } else {
            rect.inset(6.0)
        }
    }

    pub fn label(&mut self, rect: Rect, text: &str, color: Color) {
        let size = self.font();
        self.scene.text(rect, size, color, text);
    }

    pub fn label_small(&mut self, rect: Rect, text: &str, color: Color) {
        let size = self.small();
        self.scene.text(rect, size, color, text);
    }

    pub fn label_right(&mut self, rect: Rect, text: &str, color: Color) {
        let size = self.font();
        self.scene
            .text_aligned(rect, size, color, Align::Right, text);
    }

    pub fn label_center(&mut self, rect: Rect, text: &str, color: Color) {
        let size = self.font();
        self.scene
            .text_aligned(rect, size, color, Align::Center, text);
    }

    pub fn heading(&mut self, rect: Rect, text: &str) {
        let size = (self.font() * 1.15).round();
        let color = self.theme.border;
        self.scene.text_bold(rect, size, color, Align::Left, text);
    }

    /// A clickable button; returns its rect.
    pub fn button(
        &mut self,
        rect: Rect,
        text: &str,
        target: HitTarget,
        focused: bool,
        enabled: bool,
    ) -> Rect {
        let t = self.theme;
        let (fill, border, fg) = if !enabled {
            (
                with_alpha(t.panel_bg, 0.6),
                with_alpha(t.border, 0.25),
                t.text_dim,
            )
        } else if focused {
            (with_alpha(t.border, 0.25), t.border, t.text_primary)
        } else {
            (
                with_alpha(t.border, 0.08),
                with_alpha(t.border, 0.6),
                t.text_primary,
            )
        };
        self.scene
            .panel(rect, fill, border, 1.0, if focused { 0.8 } else { 0.0 });
        self.label_center(
            Rect::new(
                rect.x,
                rect.y + (rect.h - self.line()) / 2.0,
                rect.w,
                self.line(),
            ),
            text,
            fg,
        );
        if enabled {
            self.hits.push(rect, target);
        }
        rect
    }

    pub fn toggle(
        &mut self,
        rect: Rect,
        on: bool,
        target: HitTarget,
        focused: bool,
        enabled: bool,
    ) {
        let t = self.theme;
        let track = if on {
            with_alpha(t.accent, if enabled { 0.6 } else { 0.25 })
        } else {
            with_alpha(t.text_secondary, 0.25)
        };
        let border = if focused {
            t.border
        } else {
            with_alpha(t.border, 0.5)
        };
        self.scene.fill_rounded(rect, track, rect.h / 2.0);
        self.scene.stroke(rect, border, 1.0);
        let knob = rect.h - 4.0;
        let x = if on {
            rect.right() - knob - 2.0
        } else {
            rect.x + 2.0
        };
        let knob_color = if on { t.accent } else { t.text_secondary };
        self.scene.shape(
            RectKind::Circle,
            Rect::new(x, rect.y + 2.0, knob, knob),
            knob_color,
            [0.0; 4],
            0.0,
        );
        if enabled {
            self.hits.push(rect, target);
        }
    }

    pub fn slider(&mut self, rect: Rect, frac: f32, target: HitTarget, focused: bool) {
        let t = self.theme;
        let track = Rect::new(rect.x, rect.y + rect.h / 2.0 - 2.0, rect.w, 4.0);
        self.scene.fill(track, with_alpha(t.text_secondary, 0.25));
        let fill_w = (track.w * frac.clamp(0.0, 1.0)).round();
        self.scene
            .fill(Rect::new(track.x, track.y, fill_w, track.h), t.border);
        let knob = 12.0;
        let kx = (track.x + fill_w - knob / 2.0).clamp(track.x, track.right() - knob);
        let knob_color = if focused { t.text_primary } else { t.border };
        self.scene.shape(
            RectKind::Circle,
            Rect::new(kx, rect.y + rect.h / 2.0 - knob / 2.0, knob, knob),
            knob_color,
            t.background,
            1.0,
        );
        self.hits.push(rect, target);
    }

    /// Approximate width of one UI-font character (mono estimate, for carets and clicks).
    pub fn char_w(&self) -> f32 {
        char_w(self.metrics)
    }

    pub fn text_input(
        &mut self,
        rect: Rect,
        value: &str,
        placeholder: &str,
        editing: bool,
        secret: bool,
        target: HitTarget,
    ) {
        let n = value.chars().count();
        self.text_input_at(rect, value, placeholder, editing, secret, n, None, target);
    }

    /// A text box with the caret at char `caret` and an optional selection (start, end).
    #[allow(clippy::too_many_arguments)]
    pub fn text_input_at(
        &mut self,
        rect: Rect,
        value: &str,
        placeholder: &str,
        editing: bool,
        secret: bool,
        caret: usize,
        selection: Option<(usize, usize)>,
        target: HitTarget,
    ) {
        let t = self.theme;
        let border = if editing {
            t.border
        } else {
            with_alpha(t.border, 0.5)
        };
        self.scene.panel(
            rect,
            with_alpha(t.background, 0.8),
            border,
            1.0,
            if editing { 0.6 } else { 0.0 },
        );
        let shown: String = if secret {
            "•".repeat(value.chars().count())
        } else {
            value.to_string()
        };
        let text_rect = Rect::new(
            rect.x + 8.0,
            rect.y + (rect.h - self.line()) / 2.0,
            rect.w - 16.0,
            self.line(),
        );
        if shown.is_empty() && !editing {
            let p = self.fit_text(placeholder, text_rect.w, self.font());
            self.label(text_rect, &p, t.text_dim);
        } else {
            let cw = self.char_w();
            if editing {
                if let Some((a, b)) = selection {
                    // Clipped to the box: a long selected value would otherwise paint the
                    // highlight past the input's right edge.
                    let (a, b) = (a.min(b), a.max(b));
                    let x0 = (text_rect.x + a as f32 * cw).min(text_rect.right());
                    let x1 = (text_rect.x + b as f32 * cw).min(text_rect.right());
                    if x1 > x0 {
                        let sel = Rect::new(x0, text_rect.y, x1 - x0, text_rect.h);
                        self.scene.fill(sel, with_alpha(t.border, 0.35));
                    }
                }
                if (self.pulse * 4.0) as i32 % 2 == 0 || selection.is_some() {
                    let x = (text_rect.x + caret as f32 * cw).min(text_rect.right());
                    self.scene.fill(
                        Rect::new(x, text_rect.y + 2.0, 1.5, text_rect.h - 4.0),
                        t.border,
                    );
                }
            }
            self.label(text_rect, &shown, t.text_primary);
        }
        self.hits.push(rect, target);
    }

    /// Row background for list items.
    pub fn row(&mut self, rect: Rect, selected: bool, target: HitTarget) {
        let t = self.theme;
        if selected {
            self.scene.fill(rect, with_alpha(t.border, 0.18));
            self.scene
                .fill(Rect::new(rect.x, rect.y, 2.0, rect.h), t.border);
        }
        self.hits.push(rect, target);
    }

    /// Estimated drawn width of `text` at `size` (conservative: UI fonts are proportional and
    /// caps run wider than the mono cell).
    pub fn text_w(&self, text: &str, size: f32) -> f32 {
        text_w(self.metrics, text, size)
    }

    /// `text` cut with an ellipsis so that it fits in `width` at `size`.
    pub fn fit_text(&self, text: &str, width: f32, size: f32) -> String {
        if self.text_w(text, size) <= width {
            return text.to_string();
        }
        let mut out = String::new();
        for c in text.chars() {
            let mut probe = out.clone();
            probe.push(c);
            probe.push('…');
            if self.text_w(&probe, size) > width {
                break;
            }
            out.push(c);
        }
        let out = out.trim_end().trim_end_matches(['…', '.', ' ']).to_string();
        if out.is_empty() {
            String::new()
        } else {
            out + "…"
        }
    }

    pub fn chip(&mut self, rect: Rect, text: &str, active: bool, target: HitTarget) {
        let size = self.font();
        self.chip_sized(rect, text, active, target, size);
    }

    /// A chip whose label is drawn at `size` and cut with an ellipsis to fit.
    pub fn chip_sized(
        &mut self,
        rect: Rect,
        text: &str,
        active: bool,
        target: HitTarget,
        size: f32,
    ) {
        let text = &self.fit_text(text, rect.w - 8.0, size);
        let t = self.theme;
        let (fill, fg) = if active {
            (t.border, t.background)
        } else {
            (with_alpha(t.border, 0.12), t.text_secondary)
        };
        self.scene.fill_rounded(rect, fill, 3.0);
        let lh = self.line() * size / self.font().max(1.0);
        self.scene.text_aligned(
            Rect::new(rect.x, rect.y + (rect.h - lh) / 2.0, rect.w, lh),
            size,
            fg,
            Align::Center,
            text.to_string(),
        );
        self.hits.push(rect, target);
    }

    pub fn meter(&mut self, rect: Rect, frac: f32, color: Color) {
        let t = self.theme;
        let c = if frac > 0.9 {
            t.error
        } else if frac > 0.7 {
            t.warning
        } else {
            color
        };
        self.scene
            .bar(rect, frac, with_alpha(t.text_secondary, 0.18), c);
    }

    /// Dim backdrop for overlays.
    /// An opaque tint of `c` over the panel background (`amount` 0–1), mixed in sRGB, so small
    /// amounts stay subtle (translucent fills blend in linear light and look much stronger).
    pub fn tint(&self, c: Color, amount: f32) -> Color {
        let mut m = mix(self.theme.panel_bg, c, amount);
        m[3] = 1.0;
        m
    }

    pub fn backdrop(&mut self, rect: Rect) {
        let c = with_alpha(mix(self.theme.background, [0.0, 0.0, 0.0, 1.0], 0.5), 0.72);
        self.scene.fill(rect, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::builtin_tron;

    #[test]
    fn selection_highlight_stays_inside_the_input() {
        let theme = builtin_tron();
        let metrics = Metrics::default();
        let mut scene = Scene::new(800.0, 600.0, [0.0; 4]);
        let mut hits = HitMap::default();
        let mut ctx = Ctx {
            scene: &mut scene,
            hits: &mut hits,
            theme: &theme,
            metrics: &metrics,
            pulse: 0.0,
        };
        let value = "x".repeat(200);
        let rect = Rect::new(10.0, 10.0, 200.0, 30.0);
        ctx.text_input_at(
            rect,
            &value,
            "",
            true,
            false,
            200,
            Some((0, 200)),
            HitTarget::OverlayPanel,
        );
        for r in &scene.rects {
            assert!(r.rect.right() <= rect.right() + 0.01, "{:?}", r.rect);
        }
    }
}
