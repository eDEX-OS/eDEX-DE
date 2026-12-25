//! Input glue for the Aetheris chat (left sidebar) and the approval card.

use platform::{KeyInput, Platform};
use ui::{
    hit::{AeHit, HitTarget, SidebarItem, AE_CONTROLS},
    overlays::ae_layout::SPLIT_RAIL,
    state::{AeBlock, AeRow, AeScreen},
};
use xkbcommon::xkb::keysyms as ks;

use crate::{app::App, events::AppEvent};

pub fn sidebar_click(app: &mut App, platform: &mut Platform<AppEvent>, item: SidebarItem) {
    crate::aetheris::touch(app);
    match item {
        SidebarItem::AeThread(i) => crate::aetheris::select_thread(app, i),
        SidebarItem::AeInput => {
            let ae = &mut app.state.ae;
            ae.editing = true;
            ae.caret = ae.input.chars().count();
            ae.anchor = None;
        }
        SidebarItem::AeSend => crate::aetheris::send_input(app),
        SidebarItem::AeStop => crate::aetheris::stop_turn(app),
        SidebarItem::AeShare(i) => crate::aetheris::share(app, i),
        SidebarItem::AeMic => crate::aetheris::toggle_dictation(app, platform),
        SidebarItem::AeItem(i) => block_click(app, i),
        SidebarItem::AeOption(i, j) => crate::aetheris::answer_option(app, i, j),
        SidebarItem::AeScrollUp => scroll_chat(&mut app.state.ae, -120.0),
        SidebarItem::AeScrollDown => scroll_chat(&mut app.state.ae, 120.0),
        SidebarItem::Ae(h) => ae_click(app, platform, h),
        _ => {}
    }
    app.mark_overlay_dirty();
    app.mark_canvas_dirty();
}

/// Char index of the message box under (`x`, `y`) when the box was drawn at `rect` (same wrapping
/// and scrolling as the drawing, so the caret lands where the click was).
pub fn caret_at(
    ae: &ui::state::AetherisView,
    metrics: &ui::layout::Metrics,
    rect: ui::geometry::Rect,
    x: f64,
    y: f64,
) -> usize {
    let cw = ui::widgets::char_w(metrics);
    let comp = ui::overlays::aetheris::composer_layout(&ae.input, ae.caret, rect.w, cw);
    ui::overlays::aetheris::composer_index_at(
        &comp,
        x as f32 - rect.x,
        y as f32 - rect.y,
        metrics.line,
        cw,
    )
}

/// A click in the message box of the Aetheris window or the left sidebar's Aetheris tab: focus it
/// with the caret under the pointer (the box is on an overlay surface, found in its hit map).
pub fn overlay_input_click(app: &mut App, platform: &mut Platform<AppEvent>, x: f64, y: f64) {
    let target = HitTarget::Sidebar(SidebarItem::AeInput);
    let rect = app
        .outputs
        .iter()
        .filter_map(|o| o.overlay)
        .filter_map(|s| app.hits.get(&s))
        .filter_map(|h| h.rect_of(target))
        .find(|r| r.contains(x as f32, y as f32));
    // Before `sidebar_click` moves the caret: the layout's scroll follows the current caret.
    let at = rect.map(|r| caret_at(&app.state.ae, &app.state.metrics, r, x, y));
    sidebar_click(app, platform, SidebarItem::AeInput);
    if let Some(i) = at {
        app.state.ae.caret = i;
    }
}

/// A click on transcript block `i`: a turn line expands or collapses its turn, a thinking block
/// opens, a tool call goes to the inspector (a second click shows its whole output), the spinner
/// opens the live thinking.
fn block_click(app: &mut App, i: usize) {
    let Some(b) = app.state.ae.blocks.get(i).cloned() else {
        return;
    };
    let tg = &mut app.ae.toggles;
    let flip = |set: &mut std::collections::HashSet<String>, k: String| {
        if !set.remove(&k) {
            set.insert(k);
        }
    };
    match b {
        AeBlock::TurnLine { turn, .. } => flip(&mut tg.expanded, turn),
        AeBlock::Thinking { key, .. } => flip(&mut tg.thinking, key),
        AeBlock::Spinner { turn, .. } if !turn.is_empty() => {
            flip(&mut tg.thinking, format!("live:{turn}"));
        }
        AeBlock::Tool { call_id, .. } => {
            if tg.selected.as_deref() == Some(call_id.as_str()) {
                flip(&mut tg.full, call_id);
            } else {
                tg.selected = Some(call_id);
            }
            app.state.ae.inspector.tool_tab = true;
            if !app.state.ae.inspector_open {
                app.state.ae.inspector_open = true;
            }
        }
        _ => {}
    }
    crate::aetheris::rebuild(app);
}

fn ae_click(app: &mut App, platform: &mut Platform<AppEvent>, h: AeHit) {
    match h {
        AeHit::Row(i) => match app.state.ae.rows.get(i).cloned() {
            Some(AeRow::Group { gid, .. }) => {
                let c = &mut app.ae.toggles.collapsed;
                if !c.remove(&gid) {
                    c.insert(gid);
                }
                crate::aetheris::rebuild(app);
            }
            Some(AeRow::Archived { .. }) => {
                app.ae.toggles.archived_open = !app.ae.toggles.archived_open;
                crate::aetheris::rebuild(app);
            }
            Some(AeRow::Thread { index, .. }) => crate::aetheris::select_thread(app, index),
            _ => {}
        },
        AeHit::Back => {
            app.state.ae.screen = AeScreen::List;
            app.state.ae.editing = false;
        }
        AeHit::Settings => {
            if app.state.ae.screen == AeScreen::Settings {
                app.state.ae.screen = AeScreen::Thread;
                app.state.ae.editing = true;
            } else {
                app.state.ae.screen = AeScreen::Settings;
                app.state.ae.editing = false;
                crate::forms::ae_settings::open(app);
            }
        }
        AeHit::Target => app.state.ae.to_aetheris = !app.state.ae.to_aetheris,
        AeHit::RailToggle => app.state.ae.rail_open = !app.state.ae.rail_open,
        AeHit::InspectorToggle => app.state.ae.inspector_open = !app.state.ae.inspector_open,
        AeHit::InspectorTab(t) => app.state.ae.inspector.tool_tab = t == 1,
        AeHit::Control(i) => {
            if let Some(action) = AE_CONTROLS.get(i as usize) {
                let thread = app.state.ae.thread.clone();
                if *action == "stop" {
                    // A hard kill of the worker's process tree: asks first.
                    crate::aetheris_control::ask_stop_agent(app, &thread);
                } else {
                    crate::aetheris::control(app, &thread, action);
                }
            }
        }
        AeHit::StopAetheris => crate::aetheris_control::run(app, "hold:stop"),
        AeHit::ResumeAetheris => crate::aetheris_control::run(app, "hold:resume"),
        AeHit::StopAllAgents => crate::aetheris_control::ask_stop_all(app),
        AeHit::ReadNow => crate::aetheris_control::run(app, "read-now"),
        AeHit::ConfirmYes => crate::aetheris_control::confirm(app),
        AeHit::ConfirmNo => app.state.ae.confirm = None,
        AeHit::Usage => app.state.ae.usage_open = !app.state.ae.usage_open,
        AeHit::Worker(i) => crate::aetheris::select_thread(app, i),
        AeHit::InspectorOption(q, j) => {
            if let Some((qid, ..)) = app.state.ae.inspector.questions.get(q).cloned() {
                crate::aetheris::answer_qid(app, qid, j);
            }
        }
        AeHit::CollapseAll => {
            let tg = &mut app.ae.toggles;
            tg.expand_all = !tg.expand_all;
            tg.expanded.clear();
            crate::aetheris::rebuild(app);
        }
        AeHit::ShowInTranscript => {
            // Bring the selected call into view: scroll so its block sits mid-screen.
            if let Some(sel) = app.ae.toggles.selected.clone() {
                if let Some(pos) = app
                    .state
                    .ae
                    .blocks
                    .iter()
                    .position(|b| matches!(b, AeBlock::Tool { call_id, .. } if *call_id == sel))
                {
                    if let Some(s) = ui::overlays::ae::scroll_to_block(&app.state.ae, pos) {
                        app.state.ae.scroll = s;
                    }
                }
            }
        }
        AeHit::CopyOutput => {
            if let Some(t) = &app.state.ae.inspector.tool {
                platform.copy_to_clipboard(format!("{}\n\n{}", t.input, t.output));
                app.state.ae.toast = Some(("Copied".into(), false));
            }
        }
        AeHit::Jump => toggle_jump(app),
        AeHit::RailArea | AeHit::InspectorArea => {}
        // Handled on press with the pointer position (`splitter_press`).
        AeHit::Splitter(_) => {}
    }
}

/// A column drag of the wide window: where it started, and the last press on a handle (for the
/// double-click that resets a width, like the web app's splitter).
#[derive(Default)]
pub struct SplitDrag {
    start_x: f32,
    start_w: f32,
    last_press: Option<(u8, std::time::Instant)>,
}

const SPLIT_DOUBLE_CLICK: std::time::Duration = std::time::Duration::from_millis(400);

/// A press on column handle `id` at window x `x`: starts a drag, or (a second press within the
/// double-click time) resets that column to its default width.
pub fn splitter_press(app: &mut App, id: u8, x: f64) {
    let now = std::time::Instant::now();
    let double = app
        .ae
        .split
        .last_press
        .is_some_and(|(i, t)| i == id && now.duration_since(t) < SPLIT_DOUBLE_CLICK);
    if double {
        app.ae.split.last_press = None;
        app.state.ae.split_drag = None;
        if id == SPLIT_RAIL {
            app.state.ae.rail_w = None;
        } else {
            app.state.ae.insp_w = None;
        }
        save_widths(app);
    } else {
        app.ae.split.last_press = Some((id, now));
        let (_, rail, insp) = app.state.ae.wide_cols.get();
        app.ae.split.start_x = x as f32;
        app.ae.split.start_w = if id == SPLIT_RAIL { rail } else { insp };
        app.state.ae.split_drag = Some(id);
    }
    app.mark_overlay_dirty();
}

/// Pointer motion over the Aetheris window: drags a column, or tracks the handle under the
/// pointer. Returns the cursor to show when a handle is involved.
pub fn splitter_motion(app: &mut App, target: HitTarget, x: f64) -> Option<platform::Cursor> {
    let ae = &mut app.state.ae;
    if let Some(id) = ae.split_drag {
        let (total, rail, insp) = ae.wide_cols.get();
        let s = &app.ae.split;
        let other = if id == SPLIT_RAIL { insp } else { rail };
        let w = ui::overlays::ae_layout::dragged_width(
            id, s.start_w, s.start_x, x as f32, total, other,
        );
        let slot = if id == SPLIT_RAIL {
            &mut ae.rail_w
        } else {
            &mut ae.insp_w
        };
        if *slot != Some(w) {
            *slot = Some(w);
            app.mark_overlay_dirty();
        }
        return Some(platform::Cursor::ColResize);
    }
    let hover = match target {
        HitTarget::Sidebar(SidebarItem::Ae(AeHit::Splitter(id))) => Some(id),
        _ => None,
    };
    if ae.split_hover != hover {
        ae.split_hover = hover;
        app.mark_overlay_dirty();
    }
    hover.map(|_| platform::Cursor::ColResize)
}

/// The button went up: ends a column drag and remembers the widths. True when one was dragged.
pub fn splitter_release(app: &mut App) -> bool {
    if app.state.ae.split_drag.take().is_none() {
        return false;
    }
    save_widths(app);
    app.mark_overlay_dirty();
    true
}

/// Store the dragged widths in the config (`[aetheris]`), so they survive a restart.
fn save_widths(app: &mut App) {
    let (rail, insp) = (app.state.ae.rail_w, app.state.ae.insp_w);
    let a = &mut app.config.aetheris;
    if a.rail_width == rail && a.inspector_width == insp {
        return;
    }
    a.rail_width = rail;
    a.inspector_width = insp;
    if let Err(e) = settings::save(&app.opts.config_path, &app.config) {
        tracing::warn!("cannot save config: {e:#}");
    }
}

/// Keys while the left sidebar shows the Aetheris chat. True when handled.
pub fn chat_key(app: &mut App, platform: &mut Platform<AppEvent>, key: &KeyInput) -> bool {
    if !sidebar_on_chat(app) {
        return false;
    }
    composer_key(app, platform, key)
}

/// Keys for the Aetheris composer (sidebar or classic panel tab). True when handled.
pub fn composer_key(app: &mut App, platform: &mut Platform<AppEvent>, key: &KeyInput) -> bool {
    if !app.state.ae.paired {
        return false;
    }
    crate::aetheris::touch(app);
    if app.state.ae.confirm.is_some() {
        // A "Stop…" confirmation covers the window: the message box under it takes no keys
        // (Enter would send it unseen). Escape and Cancel close the card.
        return true;
    }
    if key.modifiers.ctrl && !key.modifiers.alt && key.keysym == ks::KEY_k {
        toggle_jump(app);
        return true;
    }
    if app.state.ae.jump.is_some() {
        return jump_key(app, key);
    }
    match key.keysym {
        ks::KEY_Return | ks::KEY_KP_Enter if !key.modifiers.shift => {
            crate::aetheris::send_input(app);
            app.state.ae.caret = 0;
            app.state.ae.anchor = None;
            return true;
        }
        ks::KEY_Page_Up => {
            scroll_chat(&mut app.state.ae, -300.0);
            app.mark_canvas_dirty();
            return true;
        }
        ks::KEY_Page_Down => {
            scroll_chat(&mut app.state.ae, 300.0);
            app.mark_canvas_dirty();
            return true;
        }
        ks::KEY_Tab => return false,
        _ => {}
    }
    let ae = &mut app.state.ae;
    let mut cur = crate::textedit::Cursor {
        caret: ae.caret,
        anchor: ae.anchor,
    };
    let outcome = if matches!(key.keysym, ks::KEY_Return | ks::KEY_KP_Enter) {
        // Shift+Enter: a new line in the message.
        crate::textedit::insert(&mut ae.input, &mut cur, "\n");
        crate::textedit::Outcome::Changed
    } else {
        crate::textedit::key(&mut ae.input, &mut cur, key)
    };
    let moved = (cur.caret, cur.anchor) != (ae.caret, ae.anchor);
    ae.caret = cur.caret;
    ae.anchor = cur.anchor;
    if !moved {
        end_to_newest(ae, key);
    }
    match outcome {
        crate::textedit::Outcome::Unhandled => return false,
        crate::textedit::Outcome::Copy(t) | crate::textedit::Outcome::Cut(t) => {
            platform.copy_to_clipboard(t)
        }
        crate::textedit::Outcome::Paste => platform.request_paste(),
        _ => ae.editing = true,
    }
    true
}

/// End that did not move the caret (already at the end of its line, or an empty box): the
/// transcript jumps to the newest message, as its "▼ newer below (scroll, or End)" hint says.
fn end_to_newest(ae: &mut ui::state::AetherisView, key: &KeyInput) {
    if matches!(key.keysym, ks::KEY_End | ks::KEY_KP_End) && !key.modifiers.shift {
        ae.scroll = 0.0;
    }
}

/// Open or close "Jump to…".
pub fn toggle_jump(app: &mut App) {
    let ae = &mut app.state.ae;
    if ae.jump.take().is_none() {
        ae.jump = Some(String::new());
        ae.rail_scroll = 0.0;
        ae.rail_open = true;
        if ae.screen == AeScreen::Thread {
            // narrow layouts: the picker lives on the list screen
            ae.screen = AeScreen::List;
        }
    }
    crate::aetheris::rebuild(app);
}

/// Keys while "Jump to…" is open: typing filters, Enter opens the first match.
fn jump_key(app: &mut App, key: &KeyInput) -> bool {
    let ae = &mut app.state.ae;
    let Some(q) = ae.jump.as_mut() else {
        return false;
    };
    match key.keysym {
        ks::KEY_Return | ks::KEY_KP_Enter => {
            let first = ae.rows.iter().find_map(|r| match r {
                AeRow::Thread { index, .. } => Some(*index),
                _ => None,
            });
            ae.jump = None;
            match first {
                Some(i) => crate::aetheris::select_thread(app, i),
                None => crate::aetheris::rebuild(app),
            }
            return true;
        }
        ks::KEY_BackSpace => {
            q.pop();
        }
        _ => match key.text.as_deref() {
            Some(t)
                if !t.is_empty() && !key.modifiers.ctrl && t.chars().all(|c| !c.is_control()) =>
            {
                q.push_str(t)
            }
            _ => return false,
        },
    }
    crate::aetheris::rebuild(app);
    true
}

/// Text pasted or dictated (Wispr Flow) into the Aetheris app: the "Jump to…" query while it is
/// open, else the message box, whose conversation is brought on screen (a narrow layout may be
/// on its list). `false` when nothing can take it (the settings screen), so the caller puts it on
/// the clipboard instead of claiming it was typed.
pub fn paste(app: &mut App, text: &str) -> bool {
    let pasted = paste_into(&mut app.state.ae, text);
    finish_paste(app, pasted)
}

/// Text pasted or dictated while the Aetheris app or the SUPER+A sidebar overlay is open (see
/// [`overlay_paste_into`]).
pub fn paste_overlay(app: &mut App, text: &str) -> bool {
    let pasted = overlay_paste_into(&mut app.state, text);
    finish_paste(app, pasted)
}

fn finish_paste(app: &mut App, pasted: Pasted) -> bool {
    match pasted {
        Pasted::Jump => {
            crate::aetheris::rebuild(app);
            true
        }
        Pasted::Composer => true,
        Pasted::Refused => false,
    }
}

/// The state part of [`paste_overlay`]: the full Aetheris app always takes text; the sidebar
/// only on its Aetheris tab (its other tabs have no text field).
pub fn overlay_paste_into(state: &mut ui::state::ShellState, text: &str) -> Pasted {
    match state.overlay {
        Some(ui::state::OverlayKind::AetherisApp) => paste_into(&mut state.ae, text),
        Some(ui::state::OverlayKind::LeftSidebar) if sidebar_chat_tab(state) => {
            paste_into(&mut state.ae, text)
        }
        _ => Pasted::Refused,
    }
}

/// Where [`paste_into`] put the text.
#[derive(Debug, PartialEq, Eq)]
pub enum Pasted {
    /// The "Jump to…" query (the thread list needs a rebuild).
    Jump,
    /// The message box, at the caret.
    Composer,
    /// Nothing takes text (Settings screen, or not paired).
    Refused,
}

/// The state part of [`paste`].
pub fn paste_into(ae: &mut ui::state::AetherisView, text: &str) -> Pasted {
    if let Some(q) = ae.jump.as_mut() {
        q.push_str(text);
        return Pasted::Jump;
    }
    if ae.screen == AeScreen::Settings || !ae.paired {
        return Pasted::Refused;
    }
    ae.screen = AeScreen::Thread;
    let mut cur = crate::textedit::Cursor {
        caret: ae.caret.min(ae.input.chars().count()),
        anchor: ae.anchor,
    };
    crate::textedit::insert(&mut ae.input, &mut cur, text);
    ae.caret = cur.caret;
    ae.anchor = cur.anchor;
    ae.editing = true;
    ae.scroll = 0.0;
    Pasted::Composer
}

/// Escape inside the Aetheris app: closes "Jump to…", the usage panel or Settings first. True when
/// used.
pub fn escape(app: &mut App) -> bool {
    let ae = &mut app.state.ae;
    if ae.confirm.take().is_some() {
        return true;
    }
    if ae.jump.is_some() {
        ae.jump = None;
        crate::aetheris::rebuild(app);
        return true;
    }
    if ae.usage_open {
        ae.usage_open = false;
        return true;
    }
    if ae.screen == AeScreen::Settings {
        ae.screen = AeScreen::Thread;
        ae.editing = true;
        return true;
    }
    false
}

pub fn decide(app: &mut App, platform: &mut Platform<AppEvent>, choice: u8) {
    crate::aetheris::decide(app, platform, choice);
}

/// Pixels one mouse-wheel click moves the chat (a fixed, small distance).
pub const WHEEL_PX: f32 = 36.0;

/// Scroll the chat by `dy` pixels (positive = towards newer messages), linearly.
pub fn scroll_chat(ae: &mut ui::state::AetherisView, dy: f32) {
    let max = ae.scroll_max.get().max(0.0);
    // From where it is drawn: after the transcript shrank, `scroll` may be past the end.
    ae.scroll = (ae.scroll.min(max) - dy).clamp(0.0, max);
}

/// The wheel over the Aetheris app: the list, the settings form or the transcript, whichever
/// is under the pointer.
pub fn wheel(app: &mut App, platform: &mut Platform<AppEvent>, over: HitTarget, px: f32) {
    use ui::hit::SidebarItem as S;
    match over {
        HitTarget::Sidebar(S::Ae(AeHit::RailArea | AeHit::Row(_)))
        | HitTarget::Sidebar(S::AeThread(_)) => {
            let ae = &mut app.state.ae;
            let max = ae.rail_scroll_max.get().max(0.0);
            ae.rail_scroll = (ae.rail_scroll.min(max) + px).clamp(0.0, max);
        }
        HitTarget::Sidebar(S::Ae(AeHit::InspectorArea)) => {}
        HitTarget::FormArea | HitTarget::OverlayItem(_)
            if app.state.ae.screen == AeScreen::Settings =>
        {
            crate::forms::ae_settings::wheel(app, platform, px);
        }
        _ => {
            scroll_chat(&mut app.state.ae, px);
            // At the top: the page before.
            let ae = &app.state.ae;
            if px < 0.0 && ae.scroll >= ae.scroll_max.get() - 1.0 {
                crate::aetheris::load_older(app);
            }
        }
    }
}

/// Whether the left sidebar overlay is open on its Aetheris tab.
pub fn sidebar_on_chat(app: &App) -> bool {
    app.state.overlay == Some(ui::state::OverlayKind::LeftSidebar) && sidebar_chat_tab(&app.state)
}

/// Whether the left sidebar's selected tab is the Aetheris chat.
fn sidebar_chat_tab(state: &ui::state::ShellState) -> bool {
    state
        .look
        .left_sidebar
        .get(state.left_tab)
        .is_some_and(|w| w == "aetheris")
}

#[cfg(test)]
pub(crate) mod paste_tests {
    use super::*;
    use ui::state::{AetherisView, OverlayKind, ShellState};

    fn paired() -> AetherisView {
        AetherisView {
            paired: true,
            ..Default::default()
        }
    }

    #[test]
    fn dictation_lands_in_the_message_box() {
        // The full app or the sidebar's chat on its thread: at the caret, the box in focus.
        let mut ae = paired();
        ae.input = "Hi ".into();
        ae.caret = 3;
        assert_eq!(paste_into(&mut ae, "there."), Pasted::Composer);
        assert_eq!((ae.input.as_str(), ae.caret), ("Hi there.", 9));
        assert!(ae.editing);

        // A narrow layout on its thread list: the conversation comes back on screen.
        let mut ae = paired();
        ae.screen = AeScreen::List;
        assert_eq!(paste_into(&mut ae, "hello"), Pasted::Composer);
        assert_eq!((ae.screen, ae.input.as_str()), (AeScreen::Thread, "hello"));

        // "Jump to…" open: the query takes it.
        let mut ae = paired();
        ae.jump = Some("ma".into());
        assert_eq!(paste_into(&mut ae, "in"), Pasted::Jump);
        assert_eq!((ae.jump.as_deref(), ae.input.as_str()), (Some("main"), ""));

        // Nothing to type into: refused, so the caller copies it to the clipboard.
        let mut ae = paired();
        ae.screen = AeScreen::Settings;
        assert_eq!(paste_into(&mut ae, "x"), Pasted::Refused);
        let mut ae = AetherisView::default();
        assert_eq!(paste_into(&mut ae, "x"), Pasted::Refused);
        assert!(ae.input.is_empty());
    }

    pub(crate) fn shell(overlay: OverlayKind) -> ShellState {
        let mut s = ShellState::new(ui::theme::builtin_edex(), ui::layout::Metrics::default());
        s.overlay = Some(overlay);
        s.ae.paired = true;
        s.look.left_sidebar = vec!["sysmon".into(), "aetheris".into(), "files".into()];
        s
    }

    #[test]
    fn dictation_into_the_full_app_lands_in_its_message_box() {
        for wide in [true, false] {
            let mut s = shell(OverlayKind::AetherisApp);
            // A narrow window shows the thread list or the conversation, a wide one both.
            if !wide {
                s.ae.screen = AeScreen::List;
            }
            assert_eq!(
                overlay_paste_into(&mut s, "Dictated words."),
                Pasted::Composer
            );
            assert_eq!(s.ae.input, "Dictated words.");
            assert_eq!(s.ae.screen, AeScreen::Thread);
            assert!(s.ae.editing);
        }
    }

    #[test]
    fn dictation_into_the_sidebar_lands_in_its_message_box_on_the_chat_tab_only() {
        let mut s = shell(OverlayKind::LeftSidebar);
        s.left_tab = 1;
        assert_eq!(overlay_paste_into(&mut s, "Hello."), Pasted::Composer);
        assert_eq!((s.ae.input.as_str(), s.ae.caret), ("Hello.", 6));

        // Another tab: no text field, so nothing is claimed as typed.
        let mut s = shell(OverlayKind::LeftSidebar);
        s.left_tab = 0;
        assert_eq!(overlay_paste_into(&mut s, "Hello."), Pasted::Refused);
        assert!(s.ae.input.is_empty());

        // Any other overlay never writes into the Aetheris message box.
        let mut s = shell(OverlayKind::Launcher);
        assert_eq!(overlay_paste_into(&mut s, "Hello."), Pasted::Refused);
        assert!(s.ae.input.is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn click_in_message_box_puts_caret_under_pointer() {
        let metrics = ui::layout::Metrics {
            cell_w: 10.0,
            term_font: 14.0,
            ..Default::default()
        };
        let cw = ui::widgets::char_w(&metrics);
        let ae = ui::state::AetherisView {
            input: "hello world".into(),
            caret: 11,
            ..Default::default()
        };
        let r = ui::geometry::Rect::new(100.0, 500.0, 400.0, 40.0);
        let y = 500.0 + metrics.line * 0.5;
        // Between "hell" and "o": index 4, not the end of the text.
        let x = 100.0 + 8.0 + 4.0 * cw;
        assert_eq!(caret_at(&ae, &metrics, r, x as f64, y as f64), 4);
        assert_eq!(caret_at(&ae, &metrics, r, 90.0, y as f64), 0);
        assert_eq!(caret_at(&ae, &metrics, r, 499.0, y as f64), 11);
    }

    #[test]
    fn end_jumps_to_the_newest_message() {
        let key = |keysym, shift| KeyInput {
            keysym,
            raw_code: 0,
            text: None,
            pressed: true,
            repeat: false,
            modifiers: platform::Modifiers {
                shift,
                ..Default::default()
            },
        };
        let mut ae = ui::state::AetherisView {
            scroll: 500.0,
            ..Default::default()
        };
        // Shift+End selects; other keys leave the transcript where it is.
        end_to_newest(&mut ae, &key(ks::KEY_End, true));
        end_to_newest(&mut ae, &key(ks::KEY_Home, false));
        assert_eq!(ae.scroll, 500.0);
        end_to_newest(&mut ae, &key(ks::KEY_End, false));
        assert_eq!(ae.scroll, 0.0);
    }

    #[test]
    fn scrolling_back_after_the_transcript_shrank_moves_at_once() {
        let mut ae = ui::state::AetherisView {
            scroll: 900.0,
            ..Default::default()
        };
        // The transcript got shorter (a turn collapsed): it is drawn at 200 px.
        ae.scroll_max.set(200.0);
        scroll_chat(&mut ae, 36.0);
        assert_eq!(ae.scroll, 164.0);
        scroll_chat(&mut ae, -1000.0);
        assert_eq!(ae.scroll, 200.0);
    }
}
