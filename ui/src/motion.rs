//! The eDEX motion system: one set of durations and curves for everything the shell animates
//! (overlays, popovers, toasts, page and tab changes), so nothing pops in or out.
//!
//! Animations are plain data (`Anim` = start time + duration) evaluated against
//! `ShellState::now` when a frame is built; the app keeps requesting frames while any
//! animation is running.

use std::time::{Duration, Instant};

use crate::scene::Scene;

/// Hover, press, small state changes.
pub const FAST: Duration = Duration::from_millis(110);
/// Overlays, popovers, toasts, page changes.
pub const NORMAL: Duration = Duration::from_millis(170);
/// Large moves (sidebars sliding in).
pub const SLOW: Duration = Duration::from_millis(240);

/// Decelerating curve for things arriving.
pub fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// Accelerating curve for things leaving.
pub fn ease_in(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * t
}

/// Symmetric curve for moves between two resting states.
pub fn ease_in_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

/// A running transition from 0 to 1 (or 1 to 0 when `out`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anim {
    pub start: Instant,
    pub dur: Duration,
    /// Leaving: the value runs from 1 down to 0 with the accelerating curve.
    pub out: bool,
}

impl Anim {
    pub fn enter(now: Instant, dur: Duration) -> Self {
        Self {
            start: now,
            dur,
            out: false,
        }
    }

    pub fn leave(now: Instant, dur: Duration) -> Self {
        Self {
            start: now,
            dur,
            out: true,
        }
    }

    /// Linear progress 0..1.
    pub fn linear(&self, now: Instant) -> f32 {
        if self.dur.is_zero() {
            return 1.0;
        }
        (now.saturating_duration_since(self.start).as_secs_f32() / self.dur.as_secs_f32())
            .clamp(0.0, 1.0)
    }

    /// How "present" the animated thing is: 0 = gone, 1 = fully shown.
    pub fn presence(&self, now: Instant) -> f32 {
        let t = self.linear(now);
        if self.out {
            1.0 - ease_in(t)
        } else {
            ease_out(t)
        }
    }

    pub fn done(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.start) >= self.dur
    }
}

/// Presence of an optional animation (no animation = fully shown).
pub fn presence(anim: Option<Anim>, now: Instant) -> f32 {
    anim.map_or(1.0, |a| a.presence(now))
}

/// A point in a scene's drawing lists, to animate only what was drawn after it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mark {
    rects: usize,
    images: usize,
    texts: usize,
}

impl Scene {
    pub fn mark(&self) -> Mark {
        Mark {
            rects: self.rects.len(),
            images: self.images.len(),
            texts: self.texts.len(),
        }
    }

    /// Fade (multiply alpha) and move everything drawn since `mark`.
    pub fn fade_since(&mut self, mark: Mark, alpha: f32, dx: f32, dy: f32) {
        if alpha >= 0.999 && dx == 0.0 && dy == 0.0 {
            return;
        }
        let a = alpha.clamp(0.0, 1.0);
        for r in &mut self.rects[mark.rects..] {
            r.rect.x += dx;
            r.rect.y += dy;
            r.fill[3] *= a;
            r.border[3] *= a;
            r.glow *= a;
        }
        for i in &mut self.images[mark.images..] {
            i.rect.x += dx;
            i.rect.y += dy;
            i.opacity *= a;
        }
        for t in &mut self.texts[mark.texts..] {
            t.bounds.x += dx;
            t.bounds.y += dy;
            for s in &mut t.spans {
                s.color[3] *= a;
            }
        }
    }

    /// Fade and move the whole scene.
    pub fn fade(&mut self, alpha: f32, dx: f32, dy: f32) {
        self.fade_since(Mark::default(), alpha, dx, dy);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Rect;

    #[test]
    fn curves_hit_their_ends() {
        for f in [ease_out, ease_in, ease_in_out] {
            assert_eq!(f(0.0), 0.0);
            assert!((f(1.0) - 1.0).abs() < 1e-6);
            assert!(f(0.5) > 0.0 && f(0.5) < 1.0);
        }
        assert!(ease_out(0.2) > 0.2, "arrivals start fast");
        assert!(ease_in(0.2) < 0.2, "departures start slow");
    }

    #[test]
    fn anim_presence() {
        let now = Instant::now();
        let a = Anim::enter(now, NORMAL);
        assert_eq!(a.presence(now), 0.0);
        assert_eq!(a.presence(now + NORMAL), 1.0);
        assert!(a.done(now + NORMAL));
        let b = Anim::leave(now, FAST);
        assert_eq!(b.presence(now), 1.0);
        assert_eq!(b.presence(now + FAST), 0.0);
        assert_eq!(presence(None, now), 1.0);
    }

    #[test]
    fn fade_since_only_touches_later_items() {
        let mut s = Scene::new(100.0, 100.0, [0.0; 4]);
        s.fill(Rect::new(0.0, 0.0, 10.0, 10.0), [1.0; 4]);
        let m = s.mark();
        s.fill(Rect::new(0.0, 0.0, 10.0, 10.0), [1.0; 4]);
        s.text(Rect::new(0.0, 0.0, 10.0, 10.0), 12.0, [1.0; 4], "x");
        s.fade_since(m, 0.5, 4.0, 2.0);
        assert_eq!(s.rects[0].fill[3], 1.0);
        assert_eq!(s.rects[1].fill[3], 0.5);
        assert_eq!(s.rects[1].rect.x, 4.0);
        assert_eq!(s.texts[0].spans[0].color[3], 0.5);
        assert_eq!(s.texts[0].bounds.y, 2.0);
    }
}
