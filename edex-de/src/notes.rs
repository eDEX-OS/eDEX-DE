//! Quick notes: load, edit (classic side panel tab) and save `~/.local/share/edex-de/notes.md`.

use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};

use platform::{KeyInput, Platform};
use ui::state::PanelFocus;
use xkbcommon::xkb::keysyms as ks;

use crate::{app::App, events::AppEvent};

pub fn path() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("edex-de/notes.md")
}

/// Set when the notes file exists but could not be read: saving would replace it with only
/// what was typed since.
static SAVE_BLOCKED: AtomicBool = AtomicBool::new(false);

/// The notes in `p` and whether saving over `p` is safe. A file that is not valid UTF-8 is
/// shown with replacement characters after its original bytes are copied to `notes.md.bak`;
/// a file that cannot be read (or backed up) is shown empty and never overwritten.
fn read_notes(p: &Path) -> (String, bool) {
    match std::fs::read(p) {
        Ok(bytes) => match String::from_utf8(bytes) {
            Ok(text) => (text, true),
            Err(e) => {
                let backup = p.with_extension("md.bak");
                let saved = std::fs::write(&backup, e.as_bytes()).is_ok();
                tracing::warn!(
                    "{} is not UTF-8; original kept in {} ({})",
                    p.display(),
                    backup.display(),
                    if saved { "ok" } else { "FAILED" }
                );
                (String::from_utf8_lossy(e.as_bytes()).into_owned(), saved)
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (String::new(), true),
        Err(e) => {
            tracing::warn!("cannot read notes {}: {e}", p.display());
            (String::new(), false)
        }
    }
}

pub fn load(app: &mut App) {
    let (text, can_save) = read_notes(&path());
    SAVE_BLOCKED.store(!can_save, Ordering::Relaxed);
    app.state.notes.text = text;
    app.state.notes.caret = app.state.notes.text.chars().count();
}

/// Write pending edits about a second after the last keystroke (and at exit).
pub fn autosave(app: &mut App, force: bool) {
    if !app.state.notes.unsaved {
        return;
    }
    if !force
        && app
            .notes_edited
            .is_some_and(|t| t.elapsed().as_millis() < 900)
    {
        return;
    }
    if SAVE_BLOCKED.load(Ordering::Relaxed) {
        // Stays "saving…": the file on disk could not be read, so it is not replaced.
        return;
    }
    let p = path();
    let tmp = p.with_extension("md.tmp");
    let ok = p
        .parent()
        .is_some_and(|d| std::fs::create_dir_all(d).is_ok())
        && std::fs::write(&tmp, &app.state.notes.text).is_ok()
        && std::fs::rename(&tmp, &p).is_ok();
    if ok {
        app.state.notes.unsaved = false;
        app.mark_canvas_dirty();
    } else {
        tracing::warn!("cannot save notes to {}", p.display());
    }
}

fn edited(app: &mut App) {
    app.state.notes.unsaved = true;
    app.notes_edited = Some(Instant::now());
}

/// Whether a classic side panel shows the notes tab.
pub fn shown(app: &App) -> bool {
    !app.state.look.is_desktop()
        && [true, false]
            .into_iter()
            .any(|left| app.state.look.active_panel(left) == "notes")
}

/// The notes editor rect on the canvas (from the last frame's hit map).
fn editor_rect(app: &App) -> Option<ui::geometry::Rect> {
    let target = ui::hit::HitTarget::Sidebar(ui::hit::SidebarItem::NotesArea);
    app.hits.values().find_map(|h| h.rect_of(target))
}

/// Click in the editor: focus it and put the caret under the pointer.
pub fn click(app: &mut App, platform: &mut Platform<AppEvent>, x: f64, y: f64) {
    if let Some(r) = editor_rect(app) {
        let comp = ui::panels::notes::layout(&app.state, r);
        let cw = ui::widgets::char_w(&app.state.metrics);
        app.state.notes.caret = ui::overlays::aetheris::composer_index_at(
            &comp,
            x as f32 - r.x,
            y as f32 - r.y,
            app.state.metrics.line,
            cw,
        );
    }
    app.state.notes.anchor = None;
    app.state.focus = PanelFocus::Notes;
    app.focus_canvas(platform);
    app.mark_canvas_dirty();
}

/// Keys while the notes editor has the keyboard. Escape gives it back to the terminal.
pub fn key(app: &mut App, platform: &mut Platform<AppEvent>, key: &KeyInput) {
    if key.keysym == ks::KEY_Escape || !shown(app) {
        app.state.focus = PanelFocus::Terminal;
        autosave(app, true);
        app.mark_canvas_dirty();
        if key.keysym != ks::KEY_Escape {
            crate::input::shell_key(app, platform, key);
        }
        return;
    }
    // Up/Down move between wrapped lines, keeping the column.
    if matches!(key.keysym, ks::KEY_Up | ks::KEY_Down) {
        if let Some(r) = editor_rect(app) {
            let comp = ui::panels::notes::layout(&app.state, r);
            let n = &mut app.state.notes;
            let li = ui::rich::caret_line(&comp.lines, n.caret);
            let col = n.caret - comp.lines[li].0;
            let target = if key.keysym == ks::KEY_Up {
                li.checked_sub(1)
            } else {
                (li + 1 < comp.lines.len()).then_some(li + 1)
            };
            if let Some(t) = target {
                let (s, e) = comp.lines[t];
                if key.modifiers.shift {
                    n.anchor.get_or_insert(n.caret);
                } else {
                    n.anchor = None;
                }
                n.caret = (s + col).min(e);
            }
        }
        app.mark_canvas_dirty();
        return;
    }
    let n = &mut app.state.notes;
    let mut cur = crate::textedit::Cursor {
        caret: n.caret.min(n.text.chars().count()),
        anchor: n.anchor,
    };
    let outcome = if matches!(key.keysym, ks::KEY_Return | ks::KEY_KP_Enter) {
        crate::textedit::insert(&mut n.text, &mut cur, "\n");
        crate::textedit::Outcome::Changed
    } else if key.keysym == ks::KEY_Tab {
        crate::textedit::insert(&mut n.text, &mut cur, "    ");
        crate::textedit::Outcome::Changed
    } else {
        crate::textedit::key(&mut n.text, &mut cur, key)
    };
    n.caret = cur.caret;
    n.anchor = cur.anchor;
    match outcome {
        crate::textedit::Outcome::Copy(t) => platform.copy_to_clipboard(t),
        crate::textedit::Outcome::Cut(t) => {
            platform.copy_to_clipboard(t);
            edited(app);
        }
        crate::textedit::Outcome::Paste => platform.request_paste(),
        crate::textedit::Outcome::Changed => edited(app),
        _ => {}
    }
    app.mark_canvas_dirty();
}

pub fn paste(app: &mut App, text: &str) {
    // Keep newlines and tabs; drop other control characters.
    let text: String = text
        .chars()
        .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
        .collect();
    let n = &mut app.state.notes;
    let mut cur = crate::textedit::Cursor {
        caret: n.caret.min(n.text.chars().count()),
        anchor: n.anchor,
    };
    crate::textedit::insert(&mut n.text, &mut cur, &text);
    n.caret = cur.caret;
    n.anchor = cur.anchor;
    edited(app);
    app.mark_canvas_dirty();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unreadable_or_non_utf8_notes_are_not_lost() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("notes.md");
        assert_eq!(read_notes(&p), (String::new(), true), "no file yet");
        std::fs::write(&p, "caf\u{e9} \u{1f600}\n").unwrap();
        assert_eq!(read_notes(&p), ("caf\u{e9} \u{1f600}\n".into(), true));
        // Latin-1 from another editor: shown lossily, original bytes backed up.
        std::fs::write(&p, b"caf\xe9\n").unwrap();
        let (text, ok) = read_notes(&p);
        assert!(ok);
        assert_eq!(text, "caf\u{fffd}\n");
        assert_eq!(
            std::fs::read(dir.path().join("notes.md.bak")).unwrap(),
            b"caf\xe9\n"
        );
        // A directory where the file should be cannot be read: never saved over.
        let d = dir.path().join("dir.md");
        std::fs::create_dir(&d).unwrap();
        assert_eq!(read_notes(&d), (String::new(), false));
    }
}
