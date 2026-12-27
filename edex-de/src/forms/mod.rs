//! Shared interaction logic for the tabbed forms (settings and privacy overlays).

pub mod ae_settings;
pub mod aetheris;
pub mod hotkeys;
pub mod look;
pub mod privacy;
pub mod settings;

use platform::{KeyInput, Platform};
use ui::{
    form::{decode_hit, ControlKind, Form, PART_ACTION, PART_MAIN, PART_SLIDER},
    hit::HitTarget,
    overlays::form_view::{HIT_CLOSE, HIT_TAB_BASE},
    state::TabbedForms,
};
use xkbcommon::xkb::keysyms as ks;

use crate::{app::App, events::AppEvent};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Settings,
    Privacy,
    /// The Aetheris app's Settings screen (`app.state.ae.settings`).
    Aetheris,
}

/// A user edit to one control.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Toggle(bool),
    Slider(f32),
    Choice(usize),
    Button,
    Text(String),
    ListSelect(usize),
    ListAction(usize),
}

pub fn forms_mut(app: &mut App, which: Which) -> &mut TabbedForms {
    match which {
        Which::Settings => &mut app.state.settings,
        Which::Privacy => &mut app.state.privacy,
        Which::Aetheris => &mut app.state.ae.settings,
    }
}

pub fn forms(app: &App, which: Which) -> &TabbedForms {
    match which {
        Which::Settings => &app.state.settings,
        Which::Privacy => &app.state.privacy,
        Which::Aetheris => &app.state.ae.settings,
    }
}

/// Furthest the form can scroll: content height minus the visible area (from the last frame).
pub fn max_scroll(app: &App, which: Which) -> f32 {
    let Some(area) = app
        .hits
        .values()
        .find_map(|h| h.rect_of(HitTarget::FormArea))
    else {
        return f32::MAX;
    };
    let line = app.state.metrics.line;
    let label_w = (area.w * 0.42).round();
    let value_w = area.w - label_w - 16.0;
    let total = ui::overlays::form_view::form_height(
        forms(app, which),
        line,
        value_w,
        ui::overlays::form_view::chip_unit(&app.state.metrics),
    );
    (total - area.h + line).max(0.0)
}

/// Mouse wheel: glide towards the new position (eased by [`step_scroll`]).
pub fn wheel(app: &mut App, which: Which, lines: i32) {
    let max = max_scroll(app, which);
    let step = app.state.metrics.line * 3.0;
    let fs = &mut forms_mut(app, which).form_state;
    let from = fs.scroll_target.unwrap_or(fs.scroll);
    let to = (from + lines as f32 * step).clamp(0.0, max);
    if app.state.animations {
        let fs = &mut forms_mut(app, which).form_state;
        fs.scroll_target = Some(to);
    } else {
        let fs = &mut forms_mut(app, which).form_state;
        fs.scroll = to;
        fs.scroll_target = None;
    }
}

/// One frame of eased scrolling; true while still moving.
pub fn step_scroll(app: &mut App) -> bool {
    let mut moving = false;
    for which in [Which::Settings, Which::Privacy, Which::Aetheris] {
        let fs = &mut forms_mut(app, which).form_state;
        if let Some(t) = fs.scroll_target {
            let d = t - fs.scroll;
            if d.abs() < 0.75 {
                fs.scroll = t;
                fs.scroll_target = None;
            } else {
                fs.scroll += d * 0.32;
                moving = true;
            }
        }
    }
    moving
}

fn rebuild(app: &mut App, which: Which) {
    match which {
        Which::Settings => settings::rebuild(app),
        Which::Privacy => privacy::rebuild(app),
        Which::Aetheris => ae_settings::rebuild(app),
    }
}

fn select_tab(app: &mut App, which: Which, tab: usize) {
    match which {
        Which::Settings => settings::select_tab(app, tab),
        Which::Privacy => privacy::select_tab(app, tab),
        Which::Aetheris => ae_settings::select_tab(app, tab),
    }
}

fn dispatch(
    app: &mut App,
    platform: &mut Platform<AppEvent>,
    which: Which,
    id: u32,
    change: Change,
) {
    match which {
        Which::Settings => settings::on_change(app, platform, id, change),
        Which::Privacy => privacy::on_change(app, platform, id, change),
        Which::Aetheris => ae_settings::on_change(app, platform, id, change),
    }
    // The Aetheris settings can also be on a classic side panel (no overlay).
    if app.state.overlay.is_some() || which == Which::Aetheris {
        rebuild(app, which);
    }
}

/// Stop editing the active text control and apply what was typed (leaving a field saves it, the
/// same as pressing Enter).
fn commit_editing(app: &mut App, platform: &mut Platform<AppEvent>, which: Which) {
    let f = forms_mut(app, which);
    let Some(id) = f.form_state.editing.take() else {
        return;
    };
    let value = match f.form.control(id).map(|c| &c.kind) {
        Some(ControlKind::Text { value, .. }) => value.clone(),
        _ => return,
    };
    dispatch(app, platform, which, id, Change::Text(value));
}

/// Text typed into the focused text control.
pub fn insert_text(app: &mut App, which: Which, text: &str) {
    let f = forms_mut(app, which);
    let Some(id) = f.form_state.editing else {
        return;
    };
    let mut cur = crate::textedit::Cursor {
        caret: f.form_state.caret,
        anchor: f.form_state.anchor,
    };
    if let Some(c) = f.form.control_mut(id) {
        if let ControlKind::Text { value, .. } = &mut c.kind {
            crate::textedit::insert(value, &mut cur, text);
        }
    }
    f.form_state.caret = cur.caret;
    f.form_state.anchor = cur.anchor;
    apply_live(app, which, id);
}

/// Apply a live text field (a filter) while it is still being edited.
fn apply_live(app: &mut App, which: Which, id: u32) {
    if which != Which::Settings {
        return;
    }
    let value = match forms(app, which).form.control(id).map(|c| &c.kind) {
        Some(ControlKind::Text { value, .. }) => value.clone(),
        _ => return,
    };
    if settings::live_text(app, id, &value) {
        rebuild(app, which);
    }
}

/// Start editing text control `id` with the caret at the end (or at a clicked position).
fn start_editing(app: &mut App, which: Which, id: u32, caret: Option<usize>) {
    let f = forms_mut(app, which);
    let n = match f.form.control(id).map(|c| &c.kind) {
        Some(ControlKind::Text { value, .. }) => value.chars().count(),
        _ => 0,
    };
    f.form_state.editing = Some(id);
    f.form_state.caret = caret.unwrap_or(n).min(n);
    f.form_state.anchor = None;
}

/// A slider value on its step grid, inside its range. Arrow keys used to add the step to the
/// current value as is, so a value off the grid stayed off it and float error piled up
/// (0.1 steps reached 0.70000005).
fn snap(v: f32, min: f32, max: f32, step: f32) -> f32 {
    let v = if step > 0.0 {
        (v / step).round() * step
    } else {
        v
    };
    v.clamp(min, max)
}

fn adjust(form: &Form, id: u32, dir: i32) -> Option<Change> {
    let c = form.control(id)?;
    match &c.kind {
        ControlKind::Slider {
            value,
            min,
            max,
            step,
            ..
        } => Some(Change::Slider(snap(
            value + dir as f32 * step,
            *min,
            *max,
            *step,
        ))),
        ControlKind::Choice { options, selected } => {
            if options.is_empty() {
                return None;
            }
            let n = options.len() as i32;
            Some(Change::Choice(
                ((*selected as i32 + dir).rem_euclid(n)) as usize,
            ))
        }
        _ => None,
    }
}

pub fn key(app: &mut App, platform: &mut Platform<AppEvent>, which: Which, key: &KeyInput) {
    // Editing a text field captures everything but Escape (handled by the caller).
    let editing = forms(app, which).form_state.editing;
    if let Some(id) = editing {
        match key.keysym {
            ks::KEY_Return | ks::KEY_KP_Enter => {
                let f = forms_mut(app, which);
                let value = match f.form.control(id).map(|c| &c.kind) {
                    Some(ControlKind::Text { value, .. }) => value.clone(),
                    _ => String::new(),
                };
                f.form_state.editing = None;
                dispatch(app, platform, which, id, Change::Text(value));
            }
            ks::KEY_Tab => {
                commit_editing(app, platform, which);
                let f = forms_mut(app, which);
                let form = f.form.clone();
                f.form_state
                    .focus_next(&form, if key.modifiers.shift { -1 } else { 1 });
            }
            _ => {
                // Caret, selection, word jumps and the clipboard keys.
                let f = forms_mut(app, which);
                let mut cur = crate::textedit::Cursor {
                    caret: f.form_state.caret,
                    anchor: f.form_state.anchor,
                };
                let mut outcome = crate::textedit::Outcome::Unhandled;
                if let Some(c) = f.form.control_mut(id) {
                    if let ControlKind::Text { value, .. } = &mut c.kind {
                        outcome = crate::textedit::key(value, &mut cur, key);
                    }
                }
                f.form_state.caret = cur.caret;
                f.form_state.anchor = cur.anchor;
                match outcome {
                    crate::textedit::Outcome::Copy(t) | crate::textedit::Outcome::Cut(t) => {
                        platform.copy_to_clipboard(t)
                    }
                    crate::textedit::Outcome::Paste => platform.request_paste(),
                    _ => {}
                }
                apply_live(app, which, id);
            }
        }
        return;
    }
    let tabs = forms(app, which).tabs.len();
    let active = forms(app, which).active;
    match key.keysym {
        ks::KEY_Page_Up if key.modifiers.ctrl => {
            select_tab(app, which, (active + tabs - 1) % tabs.max(1));
            return;
        }
        ks::KEY_Page_Down if key.modifiers.ctrl => {
            select_tab(app, which, (active + 1) % tabs.max(1));
            return;
        }
        ks::KEY_Page_Up => {
            let line = app.state.metrics.line;
            let f = forms_mut(app, which);
            f.form_state.scroll = (f.form_state.scroll - line * 10.0).max(0.0);
            f.form_state.scroll_target = None;
            return;
        }
        ks::KEY_Page_Down => {
            // Stop at the end of the form (it used to scroll on into empty space, and Page Up
            // then needed as many presses to come back).
            let line = app.state.metrics.line;
            let max = max_scroll(app, which);
            let f = forms_mut(app, which);
            f.form_state.scroll = (f.form_state.scroll + line * 10.0).min(max);
            f.form_state.scroll_target = None;
            return;
        }
        ks::KEY_Tab | ks::KEY_Down | ks::KEY_j if !key.modifiers.shift => {
            let f = forms_mut(app, which);
            let form = f.form.clone();
            f.form_state.focus_next(&form, 1);
            return;
        }
        ks::KEY_ISO_Left_Tab | ks::KEY_Up | ks::KEY_k => {
            let f = forms_mut(app, which);
            let form = f.form.clone();
            f.form_state.focus_next(&form, -1);
            return;
        }
        ks::KEY_Tab => {
            let f = forms_mut(app, which);
            let form = f.form.clone();
            f.form_state.focus_next(&form, -1);
            return;
        }
        _ => {}
    }
    if (ks::KEY_1..=ks::KEY_9).contains(&key.keysym) && key.modifiers.alt {
        let i = (key.keysym - ks::KEY_1) as usize;
        if i < tabs {
            select_tab(app, which, i);
        }
        return;
    }
    let Some(id) = forms(app, which).form_state.focused else {
        return;
    };
    let kind = forms(app, which)
        .form
        .control(id)
        .map(|c| (c.kind.clone(), c.enabled));
    let Some((kind, enabled)) = kind else { return };
    if !enabled {
        return;
    }
    match key.keysym {
        ks::KEY_Left | ks::KEY_h | ks::KEY_minus => match &kind {
            ControlKind::List { items, .. } => {
                let f = forms_mut(app, which);
                let cur = f.form_state.list_cursor(id);
                if !items.is_empty() {
                    f.form_state.set_list_cursor(id, cur.saturating_sub(1));
                    dispatch(
                        app,
                        platform,
                        which,
                        id,
                        Change::ListSelect(cur.saturating_sub(1)),
                    );
                }
            }
            _ => {
                if let Some(ch) = adjust(&forms(app, which).form, id, -1) {
                    dispatch(app, platform, which, id, ch);
                }
            }
        },
        ks::KEY_Right | ks::KEY_l | ks::KEY_plus | ks::KEY_equal => match &kind {
            ControlKind::List { items, .. } => {
                let f = forms_mut(app, which);
                let cur = f.form_state.list_cursor(id);
                if cur + 1 < items.len() {
                    f.form_state.set_list_cursor(id, cur + 1);
                    dispatch(app, platform, which, id, Change::ListSelect(cur + 1));
                }
            }
            _ => {
                if let Some(ch) = adjust(&forms(app, which).form, id, 1) {
                    dispatch(app, platform, which, id, ch);
                }
            }
        },
        ks::KEY_Return | ks::KEY_KP_Enter | ks::KEY_space => match kind {
            ControlKind::Toggle(v) => dispatch(app, platform, which, id, Change::Toggle(!v)),
            ControlKind::Button(_) => dispatch(app, platform, which, id, Change::Button),
            ControlKind::Text { .. } => start_editing(app, which, id, None),
            ControlKind::Choice { .. } => {
                if let Some(ch) = adjust(&forms(app, which).form, id, 1) {
                    dispatch(app, platform, which, id, ch);
                }
            }
            ControlKind::List { .. } => {
                let cur = forms(app, which).form_state.list_cursor(id);
                dispatch(app, platform, which, id, Change::ListAction(cur));
            }
            _ => {}
        },
        _ => {}
    }
}

pub fn click(
    app: &mut App,
    platform: &mut Platform<AppEvent>,
    which: Which,
    target: HitTarget,
    x: f64,
    _y: f64,
) {
    let HitTarget::OverlayItem(raw) = target else {
        return;
    };
    if raw == HIT_CLOSE {
        app.close_overlay(platform);
        return;
    }
    if (HIT_TAB_BASE..HIT_CLOSE).contains(&raw) {
        select_tab(app, which, (raw - HIT_TAB_BASE) as usize);
        return;
    }
    let item_index = (raw >> 24) as usize;
    let (id, part) = decode_hit(raw & 0x00ff_ffff);
    let kind = forms(app, which)
        .form
        .control(id)
        .map(|c| (c.kind.clone(), c.enabled, c.label.clone()));
    let Some((kind, enabled, label)) = kind else {
        return;
    };
    if forms(app, which)
        .form_state
        .editing
        .is_some_and(|e| e != id)
    {
        commit_editing(app, platform, which);
        // Applying the edit can change what was under the pointer (a filter shortens a list, a
        // label names another row): the click was aimed at the old content, so drop it.
        let now = forms(app, which)
            .form
            .control(id)
            .map(|c| (&c.kind, c.enabled, &c.label));
        if now != Some((&kind, enabled, &label)) {
            return;
        }
    }
    forms_mut(app, which).form_state.focused = Some(id);
    if !enabled {
        return;
    }
    match (part, kind) {
        (PART_MAIN, ControlKind::Toggle(v)) => {
            dispatch(app, platform, which, id, Change::Toggle(!v))
        }
        (PART_MAIN, ControlKind::Button(_)) => dispatch(app, platform, which, id, Change::Button),
        (PART_MAIN, ControlKind::Text { value, .. }) => {
            // Put the caret where the click landed (8 px text inset, as drawn).
            let rect = app.hits.values().find_map(|h| h.rect_of(target));
            let caret = rect.map(|r| {
                crate::textedit::index_at(
                    &value,
                    x as f32 - r.x - 8.0,
                    ui::widgets::char_w(&app.state.metrics),
                )
            });
            start_editing(app, which, id, caret);
        }
        (PART_SLIDER, ControlKind::Slider { min, max, step, .. }) => {
            let rect = app.hits.values().find_map(|h| h.rect_of(target));
            let Some(rect) = rect else { return };
            let frac = ((x as f32 - rect.x) / rect.w.max(1.0)).clamp(0.0, 1.0);
            let v = snap(min + frac * (max - min), min, max, step);
            dispatch(app, platform, which, id, Change::Slider(v));
        }
        (p, ControlKind::Choice { options, .. }) if p >= 1 && (p as usize) <= options.len() => {
            dispatch(app, platform, which, id, Change::Choice(p as usize - 1));
        }
        (PART_ACTION, ControlKind::List { .. }) => {
            forms_mut(app, which)
                .form_state
                .set_list_cursor(id, item_index);
            dispatch(app, platform, which, id, Change::ListAction(item_index));
        }
        (p, ControlKind::List { items, .. }) if p >= 1 && (p as usize) <= items.len() => {
            let i = p as usize - 1;
            forms_mut(app, which).form_state.set_list_cursor(id, i);
            dispatch(app, platform, which, id, Change::ListSelect(i));
        }
        _ => {}
    }
}

/// Helpers for building controls.
pub mod build {
    use ui::form::{Control, ControlKind, ListItem};

    pub fn toggle(id: u32, label: &str, v: bool) -> Control {
        Control::new(id, label, ControlKind::Toggle(v))
    }
    pub fn slider(
        id: u32,
        label: &str,
        value: f32,
        min: f32,
        max: f32,
        step: f32,
        unit: &str,
    ) -> Control {
        Control::new(
            id,
            label,
            ControlKind::Slider {
                value,
                min,
                max,
                step,
                unit: unit.into(),
            },
        )
    }
    pub fn choice(id: u32, label: &str, options: &[&str], selected: usize) -> Control {
        Control::new(
            id,
            label,
            ControlKind::Choice {
                options: options.iter().map(|s| s.to_string()).collect(),
                selected,
            },
        )
    }
    pub fn choice_owned(id: u32, label: &str, options: Vec<String>, selected: usize) -> Control {
        Control::new(id, label, ControlKind::Choice { options, selected })
    }
    pub fn button(id: u32, label: &str, text: &str) -> Control {
        Control::new(id, label, ControlKind::Button(text.into()))
    }
    pub fn text(id: u32, label: &str, value: &str, placeholder: &str) -> Control {
        Control::new(
            id,
            label,
            ControlKind::Text {
                value: value.into(),
                secret: false,
                placeholder: placeholder.into(),
            },
        )
    }
    pub fn secret(id: u32, label: &str, value: &str, placeholder: &str) -> Control {
        Control::new(
            id,
            label,
            ControlKind::Text {
                value: value.into(),
                secret: true,
                placeholder: placeholder.into(),
            },
        )
    }
    pub fn info(id: u32, label: &str, value: impl Into<String>) -> Control {
        Control::new(id, label, ControlKind::Info(value.into()))
    }
    pub fn progress(id: u32, label: &str, frac: f32, text: &str) -> Control {
        Control::new(
            id,
            label,
            ControlKind::Progress {
                frac,
                label: text.into(),
            },
        )
    }
    pub fn list(
        id: u32,
        label: &str,
        items: Vec<ListItem>,
        action: Option<&str>,
        empty: &str,
    ) -> Control {
        Control::new(
            id,
            label,
            ControlKind::List {
                items,
                action_label: action.map(|s| s.to_string()),
                empty: empty.into(),
            },
        )
    }
    pub fn note(id: u32, text: &str) -> Control {
        Control::new(id, "", ControlKind::Note(text.into()))
    }
    pub fn item(
        label: impl Into<String>,
        detail: impl Into<String>,
        selected: bool,
        badge: Option<&str>,
    ) -> ListItem {
        ListItem {
            label: label.into(),
            detail: detail.into(),
            selected,
            badge: badge.map(|s| s.to_string()),
            action: None,
        }
    }
    pub fn secs(v: u32) -> String {
        if v == 0 {
            "never".into()
        } else if v.is_multiple_of(60) {
            format!("{} min", v / 60)
        } else {
            format!("{v} s")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form(value: f32, min: f32, max: f32, step: f32) -> Form {
        Form::default().section("s", vec![build::slider(1, "x", value, min, max, step, "")])
    }

    fn adjusted(f: &Form, dir: i32) -> f32 {
        match adjust(f, 1, dir) {
            Some(Change::Slider(v)) => v,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn arrow_keys_keep_sliders_on_their_step() {
        // Ten presses from -1 by 0.1 land on 0 (not a float crumb next to it).
        let mut v = -1.0;
        for _ in 0..10 {
            v = adjusted(&form(v, -1.0, 1.0, 0.1), 1);
        }
        assert!(v.abs() < 1e-6, "{v}");
        // An off-grid value moves onto the grid.
        assert_eq!(adjusted(&form(1.3, 0.25, 3.0, 0.25), 1), 1.5);
        assert_eq!(adjusted(&form(1.3, 0.25, 3.0, 0.25), -1), 1.0);
        // The range still bounds it.
        assert_eq!(adjusted(&form(1.0, 1.0, 100.0, 5.0), -1), 1.0);
        assert_eq!(adjusted(&form(100.0, 1.0, 100.0, 5.0), 1), 100.0);
    }
}
