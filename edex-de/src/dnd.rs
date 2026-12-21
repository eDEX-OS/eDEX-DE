//! Drag and drop of files: out of the file panel into other apps (Wayland data-device DnD,
//! `text/uri-list`), and into the panel (or the eDEX terminal) from other apps.

use std::path::{Path, PathBuf};

use platform::{DragRequest, Platform, SurfaceId};
use ui::hit::HitTarget;

use crate::{app::App, events::AppEvent};

/// Pointer travel (logical px) before a press on a file becomes a drag.
const DRAG_THRESHOLD: f64 = 6.0;

/// A press on a file-panel entry that may turn into a drag.
#[derive(Debug, Clone)]
pub struct Press {
    pub surface: SurfaceId,
    pub x: f64,
    pub y: f64,
    pub path: PathBuf,
}

/// A copy or move waiting for the owner's answer about files that already exist.
#[derive(Debug, Clone)]
pub struct PendingOp {
    pub sources: Vec<PathBuf>,
    pub dest: PathBuf,
    pub moved: bool,
}

/// Result of a background file operation.
#[derive(Debug)]
pub struct OpDone {
    pub summary: String,
    pub error: Option<String>,
}

/// Left press on a file entry: remember it (a drag starts once the pointer moves).
pub fn press(app: &mut App, surface: SurfaceId, x: f64, y: f64, path: PathBuf) {
    app.fs_press = Some(Press {
        surface,
        x,
        y,
        path,
    });
}

pub fn release(app: &mut App) {
    app.fs_press = None;
}

/// Pointer motion with the button held: start the drag past the threshold.
pub fn motion(
    app: &mut App,
    platform: &mut Platform<AppEvent>,
    surface: SurfaceId,
    x: f64,
    y: f64,
) {
    let Some(p) = app.fs_press.clone() else {
        return;
    };
    if p.surface != surface || platform.dragging() {
        return;
    }
    if (x - p.x).hypot(y - p.y) < DRAG_THRESHOLD {
        return;
    }
    app.fs_press = None;
    let fs = &app.state.filesystem;
    // Dragging a marked file takes all marked files; otherwise just the pressed one.
    let paths: Vec<PathBuf> = if fs.marked.contains(&p.path) {
        fs.entries
            .iter()
            .filter(|e| fs.marked.contains(&e.path))
            .map(|e| e.path.clone())
            .collect()
    } else {
        vec![p.path.clone()]
    };
    // Twice the logical size: crisp at the usual 1–2× output scales.
    let icon = drag_icon(&paths, 2);
    if platform.start_drag(
        surface,
        DragRequest {
            paths: paths.clone(),
            icon,
        },
    ) {
        tracing::info!(files = paths.len(), "file drag started");
    }
}

/// The drag we started ended.
pub fn drag_ended(app: &mut App, dropped: bool, moved: bool) {
    tracing::info!(dropped, moved, "file drag ended");
    // The target moves the files itself (file managers do); just show what is left.
    if dropped {
        app.state.filesystem.refresh();
        app.mark_canvas_dirty();
        app.mark_overlay_dirty();
    }
}

/// Files over one of our surfaces: highlight the folder they would land in.
pub fn drag_motion(app: &mut App, surface: SurfaceId, x: f64, y: f64) {
    // Some(Some(i)): onto folder row i; Some(None): into the panel's folder; None: elsewhere.
    let new = match crate::input::hit_at(app, surface, x, y) {
        HitTarget::FsEntry(i) => Some(
            app.state
                .filesystem
                .visible_entries()
                .get(i)
                .filter(|e| e.is_dir)
                .map(|_| i),
        ),
        HitTarget::FilesystemArea | HitTarget::FsParent | HitTarget::FsBreadcrumb(_) => Some(None),
        _ => None,
    };
    if app.state.filesystem.drop_target != new {
        app.state.filesystem.drop_target = new;
        app.mark_canvas_dirty();
        app.mark_overlay_dirty();
    }
}

pub fn drag_left(app: &mut App) {
    if app.state.filesystem.drop_target.take().is_some() {
        app.mark_canvas_dirty();
        app.mark_overlay_dirty();
    }
}

/// Files dropped on one of our surfaces.
pub fn dropped(
    app: &mut App,
    platform: &mut Platform<AppEvent>,
    surface: SurfaceId,
    x: f64,
    y: f64,
    paths: Vec<PathBuf>,
    moved: bool,
) {
    drag_left(app);
    let target = crate::input::hit_at(app, surface, x, y);
    tracing::info!(files = paths.len(), moved, ?target, "files dropped");
    match target {
        HitTarget::TerminalArea => {
            // Like other terminals: the dropped paths, shell-quoted, typed at the prompt.
            let text = paths
                .iter()
                .map(|p| shell_quote(&p.display().to_string()))
                .collect::<Vec<_>>()
                .join(" ");
            app.terminal.paste(&format!("{text} "));
            app.state.focus = ui::state::PanelFocus::Terminal;
        }
        HitTarget::FsEntry(_)
        | HitTarget::FilesystemArea
        | HitTarget::FsParent
        | HitTarget::FsBreadcrumb(_) => {
            let fs = &app.state.filesystem;
            let dest = match target {
                HitTarget::FsEntry(i) => fs
                    .visible_entries()
                    .get(i)
                    .filter(|e| e.is_dir)
                    .map(|e| e.path.clone())
                    .unwrap_or_else(|| fs.cwd.clone()),
                _ => fs.cwd.clone(),
            };
            start_op(app, platform, paths, dest, moved);
        }
        // Onto the PHONE panel: to the phone over eDEX Link.
        HitTarget::Panel(ui::hit::PanelItem::Link(_)) => crate::link::send_files(app, &paths),
        _ => {}
    }
}

/// Copy or move `sources` into `dest`, asking first when something would be overwritten.
pub fn start_op(
    app: &mut App,
    platform: &mut Platform<AppEvent>,
    sources: Vec<PathBuf>,
    dest: PathBuf,
    moved: bool,
) {
    // Nothing to do for files already there, and a folder can't go inside itself.
    let sources: Vec<PathBuf> = sources
        .into_iter()
        .filter(|s| s.parent() != Some(dest.as_path()) && !dest.starts_with(s))
        .collect();
    if sources.is_empty() {
        return;
    }
    let clashes: Vec<String> = sources
        .iter()
        .filter_map(|s| s.file_name())
        .filter(|n| dest.join(n).exists())
        .map(|n| n.to_string_lossy().to_string())
        .collect();
    let op = PendingOp {
        sources,
        dest,
        moved,
    };
    if clashes.is_empty() {
        run_op(app, op, false);
        return;
    }
    let what = if clashes.len() == 1 {
        format!("\"{}\" already exists", clashes[0])
    } else {
        format!("{} items already exist", clashes.len())
    };
    let dest_name = op.dest.display().to_string();
    app.dnd_pending = Some(op);
    crate::status::push_local_notification_with(
        app,
        platform,
        "Replace files?",
        &format!("{what} in {dest_name}."),
        vec![
            ("edex:dnd-overwrite".into(), "Replace".into()),
            ("edex:dnd-skip".into(), "Skip existing".into()),
            ("edex:dnd-cancel".into(), "Cancel".into()),
        ],
    );
}

/// The owner answered the overwrite question (`overwrite`, `skip` or `cancel`).
pub fn answer(app: &mut App, choice: &str) {
    let Some(op) = app.dnd_pending.take() else {
        return;
    };
    match choice {
        "overwrite" => run_op(app, op, true),
        "skip" => run_op(app, op, false),
        _ => {}
    }
}

/// Run `cp -a` / `mv` in the background (`replace`: overwrite existing files, else keep them).
fn run_op(app: &mut App, op: PendingOp, replace: bool) {
    let tx = app.tx.clone();
    std::thread::spawn(move || {
        let mut cmd = std::process::Command::new(if op.moved { "mv" } else { "cp" });
        if !op.moved {
            cmd.arg("-a");
        }
        cmd.arg(if replace { "-f" } else { "-n" });
        cmd.arg("-t").arg(&op.dest).arg("--").args(&op.sources);
        let out = cmd.output();
        let n = op.sources.len();
        let summary = format!(
            "{} {} to {}",
            if op.moved { "Moved" } else { "Copied" },
            if n == 1 {
                op.sources[0]
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default()
            } else {
                format!("{n} items")
            },
            op.dest.display()
        );
        let error = match out {
            Ok(o) if o.status.success() => None,
            Ok(o) => Some(String::from_utf8_lossy(&o.stderr).trim().to_string()),
            Err(e) => Some(e.to_string()),
        };
        if let Ok(t) = tx.lock() {
            let _ = t.send(AppEvent::FileOp(OpDone { summary, error }));
        }
    });
}

pub fn op_done(app: &mut App, platform: &mut Platform<AppEvent>, done: OpDone) {
    app.state.filesystem.refresh();
    app.mark_canvas_dirty();
    app.mark_overlay_dirty();
    match done.error {
        None => crate::ipc_handler::show_osd(app, platform, &done.summary, -1.0, false),
        Some(e) => crate::status::push_local_notification(
            app,
            platform,
            "File operation failed",
            &format!("{}: {e}", done.summary),
        ),
    }
}

fn shell_quote(s: &str) -> String {
    if s.chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._-+,:@%".contains(c))
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// The drag icon: the file (or folder) icon from the theme, with a count badge for several.
fn drag_icon(paths: &[PathBuf], scale: i32) -> Option<(Vec<u8>, u32, u32, i32)> {
    let scale = scale.clamp(1, 3);
    let size = 48 * scale as u32;
    let name = if paths.len() == 1 && paths[0].is_dir() {
        "folder"
    } else {
        mime_icon(&paths[0])
    };
    let themes = [
        "breeze-dark",
        "breeze",
        "Papirus-Dark",
        "Adwaita",
        "hicolor",
    ];
    let path = launcher::icons::lookup_icon(name, size, &themes)
        .or_else(|| launcher::icons::lookup_icon("text-x-generic", size, &themes))?;
    let img = raster::load_icon(&path, size).ok()?;
    let (w, h) = (img.width(), img.height());
    let mut px = img.pixels().to_vec();
    if paths.len() > 1 {
        draw_badge(&mut px, w, h, paths.len(), scale as u32);
    }
    Some((px, w, h, scale))
}

fn mime_icon(p: &Path) -> &'static str {
    match p
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .as_deref()
    {
        Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "svg") => "image-x-generic",
        Some("mp4" | "mkv" | "webm" | "mov") => "video-x-generic",
        Some("mp3" | "flac" | "ogg" | "wav" | "opus") => "audio-x-generic",
        Some("pdf") => "application-pdf",
        Some("zip" | "tar" | "gz" | "xz" | "zst" | "7z") => "package-x-generic",
        _ => "text-x-generic",
    }
}

/// 3×5 pixel digits for the count badge.
const DIGITS: [[u8; 5]; 10] = [
    [7, 5, 5, 5, 7],
    [2, 6, 2, 2, 7],
    [7, 1, 7, 4, 7],
    [7, 1, 7, 1, 7],
    [5, 5, 7, 1, 1],
    [7, 4, 7, 1, 7],
    [7, 4, 7, 5, 7],
    [7, 1, 1, 1, 1],
    [7, 5, 7, 5, 7],
    [7, 5, 7, 1, 7],
];

fn draw_badge(px: &mut [u8], w: u32, h: u32, n: usize, scale: u32) {
    let text: Vec<usize> = n
        .min(99)
        .to_string()
        .chars()
        .filter_map(|c| c.to_digit(10).map(|d| d as usize))
        .collect();
    let dot = 2 * scale;
    let tw = text.len() as u32 * 4 * dot;
    let bw = (tw + 4 * dot).max(9 * dot);
    let bh = 9 * dot;
    let (bx, by) = (w.saturating_sub(bw), h.saturating_sub(bh));
    let mut put = |x: u32, y: u32, c: [u8; 4]| {
        if x < w && y < h {
            let i = ((y * w + x) * 4) as usize;
            px[i..i + 4].copy_from_slice(&c);
        }
    };
    // Rounded badge in the eDEX cyan, digits in near-black.
    let r = (bh / 2) as i32;
    for y in 0..bh {
        for x in 0..bw {
            let (cx, cy) = (x as i32, y as i32);
            let inside = if cx < r {
                (cx - r).pow(2) + (cy - r).pow(2) <= r * r
            } else if cx > bw as i32 - r {
                (cx - (bw as i32 - r)).pow(2) + (cy - r).pow(2) <= r * r
            } else {
                true
            };
            if inside {
                put(bx + x, by + y, [0, 212, 255, 255]);
            }
        }
    }
    let x0 = bx + (bw - tw) / 2 + dot / 2;
    let y0 = by + 2 * dot;
    for (k, d) in text.iter().enumerate() {
        for (row, bits) in DIGITS[*d].iter().enumerate() {
            for col in 0..3u32 {
                if bits & (4 >> col) != 0 {
                    for yy in 0..dot {
                        for xx in 0..dot {
                            put(
                                x0 + k as u32 * 4 * dot + col * dot + xx,
                                y0 + row as u32 * dot + yy,
                                [8, 12, 16, 255],
                            );
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_paths_for_the_shell() {
        assert_eq!(shell_quote("/tmp/a.txt"), "/tmp/a.txt");
        assert_eq!(shell_quote("/tmp/my file"), "'/tmp/my file'");
        assert_eq!(shell_quote("/tmp/it's"), "'/tmp/it'\\''s'");
    }

    #[test]
    fn badge_draws_inside_the_icon() {
        let (w, h) = (48, 48);
        let mut px = vec![0u8; (w * h * 4) as usize];
        draw_badge(&mut px, w, h, 12, 1);
        assert!(px.chunks(4).any(|c| c == [0, 212, 255, 255]));
    }
}
