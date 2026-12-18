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
}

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
        IconSource::Named { name, extra_dirs } => {
            let direct = extra_dirs
                .iter()
                .flat_map(|d| ["png", "svg"].map(|ext| d.join(format!("{name}.{ext}"))))
                .find(|p| p.exists());
            match direct {
                Some(p) => p,
                None => {
                    launcher::lookup_icon(name, size, &["Papirus-Dark", "breeze-dark", "Adwaita"])?
                }
            }
        }
    };
    raster::load_icon(&path, size).ok()
}
