//! Notification images for toasts and history rows: resolve the image a notification asked for
//! (inline pixels, a file or `file://` URI, or an icon theme name), load it at a small, bounded
//! size and keep it in `ShellState::icons` under a content key while a toast or row shows it.
//!
//! Loading happens when the toast list is rebuilt so the image is there for the first frame
//! (and the toast's layout never changes under the pointer). Inline pixels are already scaled
//! down on the D-Bus thread; files are refused when large enough to stall the shell.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use notifications::NotifImage;
use ui::scene::ImageData;

use crate::icons::{art_source, IconSource, ICON_THEMES};

/// Prefix of notification image keys in `ShellState::icons`.
pub const PREFIX: &str = "notif:";
/// Size images are loaded at (physical pixels; drawn at 32-48 logical).
const SIZE: u32 = notifications::image::MAX_SIDE;
/// Image files larger than this are not shown.
const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
/// Raster images wider or taller than this are not decoded (a 4K screenshot still fits).
const MAX_FILE_SIDE: u32 = 4096;
/// Only the newest history rows get their image loaded (the list shows a screenful).
pub const HISTORY_IMAGES: usize = 64;

/// Keys that failed to load, so a missing file is not retried on every toast refresh.
static FAILED: Mutex<Option<HashSet<String>>> = Mutex::new(None);

/// The `ShellState::icons` key for an image.
pub fn key(img: &NotifImage) -> String {
    format!("{PREFIX}{:016x}", img.cache_key())
}

/// What an image reference names.
#[derive(Debug, PartialEq)]
enum Target {
    File(PathBuf),
    Name(String),
}

/// Spec 1.2: `image-path` and `app_icon` are a `file://` URI, an absolute path or an icon
/// theme name. Relative paths and other schemes are not shown.
fn resolve(s: &str) -> Option<Target> {
    if s.starts_with("file://") {
        return match art_source(s)? {
            IconSource::File(p) => Some(Target::File(p)),
            _ => None,
        };
    }
    if s.starts_with('/') {
        return Some(Target::File(PathBuf::from(s)));
    }
    if s.is_empty() || s.contains('/') || s.contains("://") {
        return None;
    }
    Some(Target::Name(s.to_string()))
}

fn load_file(path: &Path) -> Option<ImageData> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        return None;
    }
    // Header only; SVGs fail here and are rasterised straight at `SIZE` by `load_icon`.
    if let Ok((w, h)) = image::image_dimensions(path) {
        if w > MAX_FILE_SIDE || h > MAX_FILE_SIDE {
            return None;
        }
    }
    raster::load_icon(path, SIZE).ok()
}

fn load(img: &NotifImage) -> Option<ImageData> {
    match img {
        NotifImage::Raw(r) => Some(ImageData::new(r.width, r.height, r.rgba.clone())),
        NotifImage::Ref(s) => match resolve(s)? {
            Target::File(p) => load_file(&p),
            Target::Name(n) => load_file(&launcher::lookup_icon(&n, SIZE, ICON_THEMES)?),
        },
    }
}

/// The icons key under which `img` is drawable, loading it first if needed; `None` when it
/// cannot be shown (missing file, unknown icon, too large).
pub fn ensure(icons: &mut HashMap<String, Arc<ImageData>>, img: &NotifImage) -> Option<String> {
    ensure_with(icons, img, load)
}

fn ensure_with(
    icons: &mut HashMap<String, Arc<ImageData>>,
    img: &NotifImage,
    load: impl FnOnce(&NotifImage) -> Option<ImageData>,
) -> Option<String> {
    let k = key(img);
    if icons.contains_key(&k) {
        return Some(k);
    }
    let mut failed = FAILED.lock().unwrap_or_else(|e| e.into_inner());
    let failed = failed.get_or_insert_with(HashSet::new);
    if failed.contains(&k) {
        return None;
    }
    match load(img) {
        Some(data) => {
            icons.insert(k.clone(), Arc::new(data));
            Some(k)
        }
        None => {
            if failed.len() >= 1024 {
                failed.clear();
            }
            failed.insert(k);
            None
        }
    }
}

/// Drop notification images no toast or history row uses any more.
pub fn prune<'a>(
    icons: &mut HashMap<String, Arc<ImageData>>,
    live: impl IntoIterator<Item = &'a str>,
) {
    let live: HashSet<&str> = live.into_iter().collect();
    icons.retain(|k, _| !k.starts_with(PREFIX) || live.contains(k.as_str()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use notifications::image::raw_to_rgba;

    #[test]
    fn references_resolve_to_files_or_icon_names() {
        assert_eq!(
            resolve("file:///tmp/My%20Pic.png"),
            Some(Target::File("/tmp/My Pic.png".into()))
        );
        assert_eq!(
            resolve("/usr/share/pixmaps/a.png"),
            Some(Target::File("/usr/share/pixmaps/a.png".into()))
        );
        assert_eq!(
            resolve("dialog-information"),
            Some(Target::Name("dialog-information".into()))
        );
        assert_eq!(resolve("icons/a.png"), None);
        assert_eq!(resolve("https://example.com/a.png"), None);
        assert_eq!(resolve(""), None);
    }

    #[test]
    fn raw_images_load_and_are_cached_by_content() {
        let raw = raw_to_rgba(1, 1, 3, false, 8, 3, &[1, 2, 3]).unwrap();
        let img = NotifImage::Raw(raw);
        let mut icons = HashMap::new();
        let k = ensure(&mut icons, &img).unwrap();
        assert!(k.starts_with(PREFIX));
        assert_eq!(icons[&k].pixels(), &[1, 2, 3, 255]);
        // Cached: a second call does not load again.
        assert_eq!(
            ensure_with(&mut icons, &img, |_| panic!("loaded twice")),
            Some(k.clone())
        );
        // Unused images are pruned; other icons stay.
        icons.insert("app:firefox".into(), icons[&k].clone());
        prune(&mut icons, [k.as_str()]);
        assert_eq!(icons.len(), 2);
        prune(&mut icons, []);
        assert_eq!(icons.keys().collect::<Vec<_>>(), ["app:firefox"]);
    }

    #[test]
    fn files_load_bounded_and_failures_are_not_retried() {
        let dir = std::env::temp_dir().join(format!("edex-notif-image-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("pic.png");
        image::RgbaImage::from_pixel(200, 100, image::Rgba([0, 255, 0, 255]))
            .save(&png)
            .unwrap();
        let mut icons = HashMap::new();
        let img = NotifImage::Ref(format!("file://{}", png.display()));
        let k = ensure(&mut icons, &img).unwrap();
        assert_eq!((icons[&k].width(), icons[&k].height()), (SIZE, SIZE / 2));

        // Too large to decode on the UI thread: refused from the header alone.
        let big = dir.join("big.png");
        image::GrayImage::new(MAX_FILE_SIDE + 1, 1)
            .save(&big)
            .unwrap();
        assert!(load_file(&big).is_none());

        let missing = NotifImage::Ref(dir.join("gone.png").display().to_string());
        assert_eq!(ensure(&mut icons, &missing), None);
        assert_eq!(
            ensure_with(&mut icons, &missing, |_| panic!("retried")),
            None
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
