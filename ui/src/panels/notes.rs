//! Quick notes: a plain-text scratchpad in a classic side panel tab.

use crate::{
    geometry::Rect,
    hit::{HitTarget, SidebarItem},
    overlays::aetheris::{draw_text_editor, text_layout, ComposerLayout},
    scene::Align,
    state::ShellState,
    widgets::{char_w, Ctx},
};

/// The editor's rectangle inside the panel body (shared with click handling).
pub fn editor_rect(body: Rect, line: f32) -> Rect {
    Rect::new(
        body.x,
        body.y + line * 1.2,
        body.w,
        (body.h - line * 1.2).max(line * 2.0),
    )
}

/// Layout of the notes text in `editor`.
pub fn layout(state: &ShellState, editor: Rect) -> ComposerLayout {
    let line = state.metrics.line;
    let lines = ((editor.h - line * 0.6) / line).floor().max(1.0) as usize;
    text_layout(
        &state.notes.text,
        state.notes.caret,
        editor.w,
        char_w(&state.metrics),
        lines,
    )
}

pub fn draw(ctx: &mut Ctx, body: Rect, state: &ShellState, editing: bool) {
    let t = ctx.theme;
    let line = ctx.line();
    let n = &state.notes;
    let words = n.text.split_whitespace().count();
    let lines = n.text.lines().count().max(1);
    let status = format!(
        "{lines} line{} · {words} word{} · {}",
        if lines == 1 { "" } else { "s" },
        if words == 1 { "" } else { "s" },
        if n.unsaved { "saving…" } else { "saved" }
    );
    let status = ctx.fit_text(&status, body.w, ctx.small());
    ctx.scene.text_aligned(
        Rect::new(body.x, body.y, body.w, line),
        ctx.small(),
        t.text_dim,
        Align::Right,
        status,
    );
    let editor = editor_rect(body, line);
    let comp = layout(state, editor);
    draw_text_editor(
        ctx,
        editor,
        &n.text,
        &comp,
        n.caret.min(n.text.chars().count()),
        n.anchor,
        editing,
        "click and type: notes save by themselves",
        HitTarget::Sidebar(SidebarItem::NotesArea),
    );
}
