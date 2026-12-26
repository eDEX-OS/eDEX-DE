//! Background icon loading: theme lookup + decode/rasterise on a worker thread, results
//! delivered as `AppEvent::Icon` into `ShellState::icons`.

use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{mpsc, Arc, Mutex},
};

use calloop::channel;
use ui::scene::ImageData;

use crate::events::AppEvent;

/// What to load.
#[derive(Clone, Debug)]
pub enum IconSource {
    /// Icon theme name (or absolute path), with extra search directories.
    Named {
        name: String,
        extra_dirs: Vec<PathBuf>,
    },
    /// An image file at its natural aspect (wallpapers use `raster::load_wallpaper` instead).
    File(PathBuf),
    /// An image on the web (album art), cached under `~/.cache/edex-de/art`.
    Url(String),
}

/// Icon themes searched for named icons, before their parents and hicolor.
pub const ICON_THEMES: &[&str] = &["Papirus-Dark", "breeze-dark", "Adwaita"];

/// Requests icons once per key; a single worker thread does the lookups.
pub struct IconLoader {
    tx: mpsc::Sender<(String, IconSource, u32)>,
    requested: HashSet<String>,
}

impl IconLoader {
    pub fn new(events: Arc<Mutex<channel::Sender<AppEvent>>>) -> Self {
        let (tx, rx) = mpsc::channel::<(String, IconSource, u32)>();
        std::thread::Builder::new()
            .name("edex-icons".into())
            .spawn(move || {
                for (key, src, size) in rx {
                    let img = load(&src, size).map(Arc::new);
                    if let Ok(t) = events.lock() {
                        let _ = t.send(AppEvent::Icon(key, img));
                    }
                }
            })
            .ok();
        Self {
            tx,
            requested: HashSet::new(),
        }
    }

    /// Queue `key` unless it was already requested.
    pub fn request(&mut self, key: &str, src: IconSource, size: u32) {
        if self.requested.insert(key.to_string()) {
            let _ = self.tx.send((key.to_string(), src, size));
        }
    }
}

fn load(src: &IconSource, size: u32) -> Option<ImageData> {
    let path = match src {
        IconSource::File(p) => p.clone(),
        IconSource::Url(url) => fetch_cached(url)?,
        IconSource::Named { name, extra_dirs } => {
            let direct = extra_dirs
                .iter()
                .flat_map(|d| ["png", "svg"].map(|ext| d.join(format!("{name}.{ext}"))))
                .find(|p| p.exists());
            match direct {
                Some(p) => p,
                None => launcher::lookup_icon(name, size, ICON_THEMES)?,
            }
        }
    };
    raster::load_icon(&path, size).ok()
}

/// Download `url` once into the art cache (at most 8 MiB, 5 s timeout) and return the file.
fn fetch_cached(url: &str) -> Option<PathBuf> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    url.hash(&mut h);
    let dir = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?
        .join("edex-de/art");
    let file = dir.join(format!("{:016x}", h.finish()));
    if file.exists() {
        return Some(file);
    }
    std::fs::create_dir_all(&dir).ok()?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(5)))
        .build()
        .into();
    let mut resp = agent.get(url).call().ok()?;
    let bytes = resp
        .body_mut()
        .with_config()
        .limit(8 * 1024 * 1024)
        .read_to_vec()
        .ok()?;
    let tmp = file.with_extension("part");
    std::fs::write(&tmp, &bytes).ok()?;
    std::fs::rename(&tmp, &file).ok()?;
    Some(file)
}

/// Turn an MPRIS `artUrl` into an icon source (file:// paths are decoded; http(s) is fetched).
pub fn art_source(url: &str) -> Option<IconSource> {
    if let Some(rest) = url.strip_prefix("file://") {
        let mut out = Vec::with_capacity(rest.len());
        let b = rest.as_bytes();
        let mut i = 0;
        while i < b.len() {
            // Only `%` + two hex digits is an escape (checked on bytes: slicing the str could
            // split a multibyte character and panic, and `from_str_radix` takes a `+` sign).
            if b[i] == b'%' && i + 2 < b.len() {
                if let (Some(h), Some(l)) = (hex_val(b[i + 1]), hex_val(b[i + 2])) {
                    out.push(h << 4 | l);
                    i += 3;
                    continue;
                }
            }
            out.push(b[i]);
            i += 1;
        }
        let path = PathBuf::from(std::ffi::OsStr::from_bytes(&out));
        return Some(IconSource::File(path));
    }
    if url.starts_with("https://") || url.starts_with("http://") {
        return Some(IconSource::Url(url.to_string()));
    }
    None
}

fn hex_val(b: u8) -> Option<u8> {
    (b as char).to_digit(16).map(|d| d as u8)
}

use std::os::unix::ffi::OsStrExt;

#[cfg(test)]
mod art_tests {
    use super::*;

    #[test]
    fn art_urls() {
        match art_source("file:///tmp/My%20Cover.png") {
            Some(IconSource::File(p)) => assert_eq!(p, PathBuf::from("/tmp/My Cover.png")),
            _ => panic!("file url"),
        }
        assert!(matches!(
            art_source("https://i.scdn.co/image/ab67"),
            Some(IconSource::Url(_))
        ));
        assert!(art_source("data:image/png;base64,xx").is_none());
        // A `%` before a multibyte character used to panic (str slice off a char boundary).
        match art_source("file:///tmp/%a\u{e9}t\u{e9}.png") {
            Some(IconSource::File(p)) => assert_eq!(p, PathBuf::from("/tmp/%a\u{e9}t\u{e9}.png")),
            _ => panic!("file url"),
        }
        // `%+5` is not an escape.
        match art_source("file:///tmp/a%+5b") {
            Some(IconSource::File(p)) => assert_eq!(p, PathBuf::from("/tmp/a%+5b")),
            _ => panic!("file url"),
        }
    }
}
