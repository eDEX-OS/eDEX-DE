//! On-screen keyboard drawing.

use crate::{
    geometry::{with_alpha, Rect},
    hit::HitTarget,
    keyboard::{key_rect, KeyAction, KeyDef, KeyboardState, ROWS},
    scene::{Align, RectKind},
    state::ShellState,
    widgets::Ctx,
};

/// The cap shown on `key`: the character a tap would type now. Caps Lock only shifts letters,
/// and Shift with Caps Lock gives lower case (as the on-screen keyboard types, see
/// `edex-de` input), so the cap no longer shows "!" on the 1 key under Caps Lock alone.
fn cap_label(key: &KeyDef, kb: &KeyboardState) -> &'static str {
    let KeyAction::Char(c) = key.action else {
        return key.label;
    };
    let shift = kb.shift || kb.sticky_shift;
    if shift ^ (kb.caps_lock && c.is_ascii_alphabetic()) {
        key.shifted
    } else {
        key.label
    }
}

pub fn draw(ctx: &mut Ctx, rect: Rect, key_h: f32, state: &ShellState) {
    if rect.h <= 0.0 {
        return;
    }
    let t = ctx.theme;
    ctx.scene.fill(rect, t.background);
    ctx.scene
        .hline(rect.x, rect.y, rect.w, with_alpha(t.border, 0.5));
    let kb = &state.keyboard;
    let size = ctx.small();
    let line = ctx.line();
    for (r, row) in ROWS.iter().enumerate() {
        for (c, key) in row.iter().enumerate() {
            let kr = key_rect(rect, key_h, r, c);
            let pressed = kb.is_pressed(r, c) || kb.modifier_active(key.action);
            let hovered = kb.hover == Some((r, c));
            let fill = if pressed {
                t.key_active
            } else if hovered {
                with_alpha(t.border, 0.3)
            } else {
                t.key_fill
            };
            let border = if pressed { t.border } else { t.key_border };
            ctx.scene.shape(RectKind::KeyCap, kr, fill, border, 1.0);
            let label = cap_label(key, kb);
            let fg = if pressed {
                t.background
            } else if matches!(key.action, KeyAction::Char(_)) {
                t.text_primary
            } else {
                t.text_secondary
            };
            ctx.scene.text_aligned(
                Rect::new(kr.x, kr.y + (kr.h - line) / 2.0, kr.w, line),
                size,
                fg,
                Align::Center,
                label,
            );
            ctx.hits.push(kr, HitTarget::KeyboardKey(r, c));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cap(kb: &KeyboardState, label: &str) -> &'static str {
        let key = ROWS
            .iter()
            .flat_map(|r| r.iter())
            .find(|k| k.label == label)
            .unwrap();
        cap_label(key, kb)
    }

    #[test]
    fn caps_lock_shifts_only_letters_and_shift_inverts_it() {
        let mut kb = KeyboardState::default();
        assert_eq!((cap(&kb, "a"), cap(&kb, "1")), ("a", "1"));
        kb.caps_lock = true;
        assert_eq!((cap(&kb, "a"), cap(&kb, "1")), ("A", "1"));
        kb.sticky_shift = true;
        assert_eq!((cap(&kb, "a"), cap(&kb, "1")), ("a", "!"));
        kb.caps_lock = false;
        assert_eq!((cap(&kb, "a"), cap(&kb, "1")), ("A", "!"));
        assert_eq!(cap(&kb, "TAB"), "TAB");
    }
}
