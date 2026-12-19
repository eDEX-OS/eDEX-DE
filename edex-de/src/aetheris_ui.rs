//! Input glue for the Aetheris chat (left sidebar) and the approval card.

use platform::{KeyInput, Platform};
use ui::{hit::SidebarItem, state::AeItem};
use xkbcommon::xkb::keysyms as ks;

use crate::{app::App, events::AppEvent};

pub fn sidebar_click(app: &mut App, platform: &mut Platform<AppEvent>, item: SidebarItem) {
    crate::aetheris::touch(app);
    let ae = &mut app.state.ae;
    match item {
        SidebarItem::AeThread(i) => crate::aetheris::select_thread(app, i),
        SidebarItem::AeInput => {
            ae.editing = true;
            ae.caret = ae.input.chars().count();
            ae.anchor = None;
        }
        SidebarItem::AeSend => crate::aetheris::send_input(app),
        SidebarItem::AeStop => crate::aetheris::stop_turn(app),
        SidebarItem::AeShare(i) => crate::aetheris::share(app, i),
        SidebarItem::AeMic => crate::aetheris::toggle_dictation(app, platform),
        SidebarItem::AeItem(i) => {
            if let Some(AeItem::Turn { expanded, .. }) = ae.items.get_mut(i) {
                *expanded = !*expanded;
            }
        }
        SidebarItem::AeOption(i, j) => crate::aetheris::answer_option(app, i, j),
        SidebarItem::AeScrollUp => crate::aetheris_ui::scroll_chat(ae, -120.0),
        SidebarItem::AeScrollDown => crate::aetheris_ui::scroll_chat(ae, 120.0),
        _ => {}
    }
    app.mark_overlay_dirty();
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
    ae.caret = cur.caret;
    ae.anchor = cur.anchor;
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

pub fn decide(app: &mut App, platform: &mut Platform<AppEvent>, choice: u8) {
    crate::aetheris::decide(app, platform, choice);
}

/// Pixels one mouse-wheel click moves the chat (a fixed, small distance).
pub const WHEEL_PX: f32 = 36.0;

/// Scroll the chat by `dy` pixels (positive = towards newer messages), linearly.
pub fn scroll_chat(ae: &mut ui::state::AetherisView, dy: f32) {
    let max = ae.scroll_max.get().max(0.0);
    ae.scroll = (ae.scroll - dy).clamp(0.0, max);
}

/// Whether the left sidebar overlay is open on its Aetheris tab.
pub fn sidebar_on_chat(app: &App) -> bool {
    app.state.overlay == Some(ui::state::OverlayKind::LeftSidebar)
        && app
            .state
            .look
            .left_sidebar
            .get(app.state.left_tab)
            .is_some_and(|w| w == "aetheris")
}
