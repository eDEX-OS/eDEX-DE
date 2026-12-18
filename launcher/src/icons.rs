//! Freedesktop icon lookup (Icon Theme Specification).
//!
//! Resolves an icon name such as a desktop entry's `Icon=` value to a file. Themes are searched in
//! the order given, each with its `Inherits=` chain, then `hicolor`, then the unthemed pixmap
//! directories. Within one theme the preference is: a PNG (or SVG) in a directory of exactly the
//! requested size, else an SVG from a scalable directory, else the nearest size, preferring
//! larger ones so icons are scaled down rather than up. Only `.png` and `.svg` files are returned
//! (`raster::load_icon` can load both); `.xpm` is ignored.
//!
//! Lookups and parsed `index.theme` files are cached for the life of the process; call
//! [`clear_icon_cache`] after icon themes change.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

const EXTENSIONS: [&str; 2] = ["png", "svg"];

static GLOBAL: OnceLock<Mutex<IconLookup>> = OnceLock::new();

fn global() -> std::sync::MutexGuard<'static, IconLookup> {
    GLOBAL
        .get_or_init(|| Mutex::new(IconLookup::from_env()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Look up `name` at `size` pixels in `themes` (then their parents, then `hicolor`, then
/// pixmaps). Absolute paths are returned as is when the file exists. Results are cached
/// process-wide; the call does blocking filesystem I/O on a cache miss.
pub fn lookup_icon(name: &str, size: u32, themes: &[&str]) -> Option<PathBuf> {
    global().lookup(name, size, themes)
}

/// Forget cached lookups and theme indexes (for example after installing an icon theme).
pub fn clear_icon_cache() {
    global().clear();
}

/// Icon theme base directories in priority order: `~/.icons`, `$XDG_DATA_HOME/icons`
/// (default `~/.local/share/icons`), then `icons` in each of `$XDG_DATA_DIRS`, then the Flatpak
/// export dirs (usually already in `XDG_DATA_DIRS`; added defensively like the app dirs).
pub fn icon_base_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| home.as_ref().map(|h| h.join(".local/share")));
    let data_dirs =
        std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    let mut dirs = Vec::new();
    if let Some(h) = &home {
        dirs.push(h.join(".icons"));
    }
    if let Some(d) = &data_home {
        dirs.push(d.join("icons"));
    }
    for d in data_dirs.split(':').filter(|d| !d.is_empty()) {
        dirs.push(PathBuf::from(d).join("icons"));
    }
    dirs.push(PathBuf::from("/var/lib/flatpak/exports/share/icons"));
    if let Some(d) = &data_home {
        dirs.push(d.join("flatpak/exports/share/icons"));
    }
    dedup(dirs)
}

fn dedup(dirs: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    dirs.into_iter()
        .filter(|d| seen.insert(d.clone()))
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DirType {
    Fixed,
    Scalable,
    Threshold,
}

#[derive(Clone, Debug)]
struct ThemeDir {
    path: String,
    size: u32,
    min: u32,
    max: u32,
    threshold: u32,
    kind: DirType,
}

impl ThemeDir {
    fn matches(&self, size: u32) -> bool {
        match self.kind {
            DirType::Fixed => self.size == size,
            DirType::Scalable => (self.min..=self.max).contains(&size),
            DirType::Threshold => (self.size.saturating_sub(self.threshold)
                ..=self.size + self.threshold)
                .contains(&size),
        }
    }

    /// Spec `DirectorySizeDistance` (scale 1).
    fn distance(&self, size: u32) -> u32 {
        match self.kind {
            DirType::Fixed => self.size.abs_diff(size),
            DirType::Scalable => {
                if size < self.min {
                    self.min - size
                } else {
                    size.saturating_sub(self.max)
                }
            }
            DirType::Threshold => {
                let lo = self.size.saturating_sub(self.threshold);
                let hi = self.size + self.threshold;
                if size < lo {
                    lo - size
                } else {
                    size.saturating_sub(hi)
                }
            }
        }
    }
}

#[derive(Debug)]
struct Theme {
    /// Each listed directory with the paths where it actually exists (one per base dir that has
    /// it, in priority order). Missing directories are dropped up front to save `stat`s.
    dirs: Vec<(ThemeDir, Vec<PathBuf>)>,
    inherits: Vec<String>,
}

type CacheKey = (String, u32, Vec<String>);

/// Icon lookup over explicit directories, with caches. [`lookup_icon`] uses a process-wide
/// instance built from the environment; construct one directly for tests or custom roots.
pub struct IconLookup {
    base_dirs: Vec<PathBuf>,
    pixmap_dirs: Vec<PathBuf>,
    themes: HashMap<String, Option<Arc<Theme>>>,
    results: HashMap<CacheKey, Option<PathBuf>>,
}

impl IconLookup {
    pub fn new(base_dirs: Vec<PathBuf>, pixmap_dirs: Vec<PathBuf>) -> Self {
        Self {
            base_dirs,
            pixmap_dirs,
            themes: HashMap::new(),
            results: HashMap::new(),
        }
    }

    /// Base dirs from [`icon_base_dirs`] and `/usr/share/pixmaps`.
    pub fn from_env() -> Self {
        Self::new(icon_base_dirs(), vec![PathBuf::from("/usr/share/pixmaps")])
    }

    pub fn clear(&mut self) {
        self.themes.clear();
        self.results.clear();
    }

    /// See [`lookup_icon`].
    pub fn lookup(&mut self, name: &str, size: u32, themes: &[&str]) -> Option<PathBuf> {
        let name = name.trim();
        if name.is_empty() {
            return None;
        }
        let path = Path::new(name);
        if path.is_absolute() {
            return path.is_file().then(|| path.to_path_buf());
        }
        if name.contains('/') {
            return None;
        }
        // Some desktop files write `Icon=foo.png`; the spec wants bare names.
        let name = match name.rsplit_once('.') {
            Some((stem, ext))
                if !stem.is_empty()
                    && ["png", "svg", "xpm"].contains(&ext.to_ascii_lowercase().as_str()) =>
            {
                stem
            }
            _ => name,
        };
        let key = (
            name.to_string(),
            size,
            themes.iter().map(|t| t.to_string()).collect(),
        );
        if let Some(hit) = self.results.get(&key) {
            return hit.clone();
        }
        let found = self.resolve(name, size, themes);
        self.results.insert(key, found.clone());
        found
    }

    fn resolve(&mut self, name: &str, size: u32, themes: &[&str]) -> Option<PathBuf> {
        let mut visited = HashSet::new();
        for theme in themes.iter().copied().chain(std::iter::once("hicolor")) {
            if let Some(p) = self.lookup_chain(name, size, theme, &mut visited) {
                return Some(p);
            }
        }
        for dir in &self.pixmap_dirs {
            for ext in EXTENSIONS {
                let p = dir.join(format!("{name}.{ext}"));
                if p.is_file() {
                    return Some(p);
                }
            }
        }
        None
    }

    fn lookup_chain(
        &mut self,
        name: &str,
        size: u32,
        theme: &str,
        visited: &mut HashSet<String>,
    ) -> Option<PathBuf> {
        if theme.is_empty() || !visited.insert(theme.to_string()) {
            return None;
        }
        let t = self.theme(theme)?;
        if let Some(p) = lookup_in_theme(&t, name, size) {
            return Some(p);
        }
        for parent in &t.inherits {
            if let Some(p) = self.lookup_chain(name, size, parent, visited) {
                return Some(p);
            }
        }
        None
    }

    fn theme(&mut self, name: &str) -> Option<Arc<Theme>> {
        if let Some(t) = self.themes.get(name) {
            return t.clone();
        }
        let t = load_theme(&self.base_dirs, name).map(Arc::new);
        self.themes.insert(name.to_string(), t.clone());
        t
    }
}

fn lookup_in_theme(theme: &Theme, name: &str, size: u32) -> Option<PathBuf> {
    // (dir, ext index, path) for every existing file.
    let mut found: Vec<(&ThemeDir, usize, PathBuf)> = Vec::new();
    for (dir, paths) in &theme.dirs {
        for path in paths {
            for (ei, ext) in EXTENSIONS.iter().enumerate() {
                let p = path.join(format!("{name}.{ext}"));
                if p.is_file() {
                    found.push((dir, ei, p));
                }
            }
        }
    }
    if found.is_empty() {
        return None;
    }
    // 1. Exact size in a fixed/threshold directory (PNG before SVG).
    let exact = found
        .iter()
        .filter(|(d, _, _)| d.kind != DirType::Scalable && d.size == size)
        .min_by_key(|(_, ei, _)| *ei);
    if let Some((_, _, p)) = exact {
        return Some(p.clone());
    }
    // 2. An SVG in a scalable directory (one whose range covers the size first).
    let scalable = found
        .iter()
        .filter(|(d, ei, _)| d.kind == DirType::Scalable && EXTENSIONS[*ei] == "svg")
        .min_by_key(|(d, _, _)| d.distance(size));
    if let Some((_, _, p)) = scalable {
        return Some(p.clone());
    }
    // 3. Anything matching by the spec's rules, else the nearest size, preferring sizes at or
    //    above the request (downscaling looks better than upscaling); PNG before SVG.
    found
        .iter()
        .min_by_key(|(d, ei, _)| {
            (
                !d.matches(size),
                d.size < size,
                d.distance(size),
                std::cmp::Reverse(d.size),
                *ei,
            )
        })
        .map(|(_, _, p)| p.clone())
}

fn load_theme(base_dirs: &[PathBuf], name: &str) -> Option<Theme> {
    if name.contains('/') {
        return None;
    }
    let roots: Vec<PathBuf> = base_dirs
        .iter()
        .map(|b| b.join(name))
        .filter(|p| p.is_dir())
        .collect();
    if roots.is_empty() {
        return None;
    }
    let index = roots
        .iter()
        .find_map(|r| std::fs::read_to_string(r.join("index.theme")).ok());
    let (dirs, inherits) = match index {
        Some(text) => parse_index(&text),
        None => (infer_dirs(&roots), Vec::new()),
    };
    let dirs = dirs
        .into_iter()
        .filter_map(|d| {
            let paths: Vec<PathBuf> = roots
                .iter()
                .map(|r| r.join(&d.path))
                .filter(|p| p.is_dir())
                .collect();
            (!paths.is_empty()).then_some((d, paths))
        })
        .collect();
    Some(Theme { dirs, inherits })
}

/// Parse `index.theme`: the directory list with their size rules and `Inherits`.
fn parse_index(text: &str) -> (Vec<ThemeDir>, Vec<String>) {
    let mut sections: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut current: Option<String> = None;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(s) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            current = Some(s.to_string());
            sections.entry(s.to_string()).or_default();
            continue;
        }
        if let (Some(sec), Some((k, v))) = (&current, line.split_once('=')) {
            sections
                .entry(sec.clone())
                .or_default()
                .entry(k.trim().to_string())
                .or_insert_with(|| v.trim().to_string());
        }
    }
    let list = |v: Option<&String>| -> Vec<String> {
        v.map(|s| {
            s.split(',')
                .map(|x| x.trim().to_string())
                .filter(|x| !x.is_empty())
                .collect()
        })
        .unwrap_or_default()
    };
    let head = sections.get("Icon Theme");
    let inherits = list(head.and_then(|h| h.get("Inherits")));
    let mut names = list(head.and_then(|h| h.get("Directories")));
    names.extend(list(head.and_then(|h| h.get("ScaledDirectories"))));
    let mut seen = HashSet::new();
    let dirs = names
        .into_iter()
        .filter(|n| seen.insert(n.clone()))
        .filter_map(|n| {
            let sec = sections.get(&n)?;
            let num = |k: &str| sec.get(k).and_then(|v| v.parse::<u32>().ok());
            let size = num("Size")?;
            if num("Scale").unwrap_or(1) != 1 {
                return None;
            }
            let kind = match sec.get("Type").map(String::as_str) {
                Some("Fixed") => DirType::Fixed,
                Some("Scalable") => DirType::Scalable,
                _ => DirType::Threshold,
            };
            Some(ThemeDir {
                path: n,
                size,
                min: num("MinSize").unwrap_or(size),
                max: num("MaxSize").unwrap_or(size),
                threshold: num("Threshold").unwrap_or(2),
                kind,
            })
        })
        .collect();
    (dirs, inherits)
}

/// Best-effort directory list for a theme without `index.theme` (seen with partial `hicolor`
/// trees): two-level subdirectories where one component is `NxN`, `N` or `scalable`.
fn infer_dirs(roots: &[PathBuf]) -> Vec<ThemeDir> {
    let mut names = Vec::new();
    for root in roots {
        let Ok(top) = std::fs::read_dir(root) else {
            continue;
        };
        for a in top.flatten().filter(|e| e.path().is_dir()) {
            let Ok(sub) = std::fs::read_dir(a.path()) else {
                continue;
            };
            for b in sub.flatten().filter(|e| e.path().is_dir()) {
                names.push(format!(
                    "{}/{}",
                    a.file_name().to_string_lossy(),
                    b.file_name().to_string_lossy()
                ));
            }
        }
    }
    names.sort();
    names.dedup();
    names
        .into_iter()
        .filter_map(|n| {
            let size_of = |c: &str| -> Option<u32> {
                if c.contains('@') {
                    return None;
                }
                let first = c.split('x').next()?;
                first.parse().ok()
            };
            let (a, b) = n.split_once('/')?;
            if a == "scalable" || b == "scalable" {
                return Some(ThemeDir {
                    path: n,
                    size: 128,
                    min: 1,
                    max: 512,
                    threshold: 2,
                    kind: DirType::Scalable,
                });
            }
            let size = size_of(a).or_else(|| size_of(b))?;
            Some(ThemeDir {
                path: n,
                size,
                min: size,
                max: size,
                threshold: 2,
                kind: DirType::Threshold,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(p: &Path) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b"x").unwrap();
    }

    fn write(p: &Path, s: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, s).unwrap();
    }

    const HICOLOR: &str = "[Icon Theme]\nName=Hicolor\nDirectories=16x16/apps,48x48/apps,256x256/apps,scalable/apps\n\n\
        [16x16/apps]\nSize=16\nType=Threshold\n\n[48x48/apps]\nSize=48\nType=Threshold\n\n\
        [256x256/apps]\nSize=256\nType=Threshold\n\n\
        [scalable/apps]\nSize=128\nMinSize=1\nMaxSize=256\nType=Scalable\n";

    /// user: ~/.local/share/icons, sys: /usr/share/icons, pix: /usr/share/pixmaps
    fn tree() -> (tempfile::TempDir, IconLookup) {
        let tmp = tempfile::tempdir().unwrap();
        let user = tmp.path().join("user");
        let sys = tmp.path().join("sys");
        let pix = tmp.path().join("pix");
        write(&sys.join("hicolor/index.theme"), HICOLOR);
        write(
            &sys.join("Fancy/index.theme"),
            "[Icon Theme]\nName=Fancy\nInherits=Base\nDirectories=apps/32,apps/64,apps/scalable,apps/32@2x\n\n\
             [apps/32]\nSize=32\nType=Fixed\n\n[apps/64]\nSize=64\nType=Fixed\n\n\
             [apps/scalable]\nSize=48\nMinSize=16\nMaxSize=512\nType=Scalable\n\n\
             [apps/32@2x]\nSize=32\nScale=2\nType=Fixed\n",
        );
        write(
            &sys.join("Base/index.theme"),
            "[Icon Theme]\nName=Base\nInherits=Fancy\nDirectories=48x48/apps\n\n[48x48/apps]\nSize=48\nType=Fixed\n",
        );
        // Fancy: exact png at 32, svg scalable for "vector", nothing for "parent-only".
        touch(&sys.join("Fancy/apps/32/term.png"));
        touch(&sys.join("Fancy/apps/32/term.svg"));
        touch(&sys.join("Fancy/apps/scalable/term.svg"));
        touch(&sys.join("Fancy/apps/64/term.png"));
        touch(&sys.join("Fancy/apps/scalable/vector.svg"));
        touch(&sys.join("Fancy/apps/64/vector.png"));
        touch(&sys.join("Fancy/apps/64/big.png"));
        touch(&sys.join("Fancy/apps/32@2x/hidpi.png"));
        touch(&sys.join("Base/48x48/apps/parent-only.png"));
        // hicolor split across user and system dirs.
        touch(&sys.join("hicolor/48x48/apps/editor.png"));
        touch(&sys.join("hicolor/256x256/apps/editor.png"));
        touch(&user.join("hicolor/16x16/apps/editor.png"));
        touch(&sys.join("hicolor/scalable/apps/vector-only.svg"));
        touch(&pix.join("legacy.png"));
        touch(&pix.join("old.xpm"));
        let lookup = IconLookup::new(vec![user, sys], vec![pix]);
        (tmp, lookup)
    }

    fn rel(tmp: &tempfile::TempDir, p: Option<PathBuf>) -> Option<String> {
        p.map(|p| {
            p.strip_prefix(tmp.path())
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
    }

    #[test]
    fn exact_png_then_scalable_svg_then_nearest() {
        let (tmp, mut l) = tree();
        assert_eq!(
            rel(&tmp, l.lookup("term", 32, &["Fancy"])),
            Some("sys/Fancy/apps/32/term.png".into())
        );
        // No exact 40: the scalable SVG wins over the 32/64 PNGs.
        assert_eq!(
            rel(&tmp, l.lookup("term", 40, &["Fancy"])),
            Some("sys/Fancy/apps/scalable/term.svg".into())
        );
        assert_eq!(
            rel(&tmp, l.lookup("vector", 64, &["Fancy"])),
            Some("sys/Fancy/apps/64/vector.png".into())
        );
        // Only a 64 PNG: nearest size.
        assert_eq!(
            rel(&tmp, l.lookup("big", 16, &["Fancy"])),
            Some("sys/Fancy/apps/64/big.png".into())
        );
        // Scale=2 directories are ignored.
        assert_eq!(l.lookup("hidpi", 32, &["Fancy"]), None);
    }

    #[test]
    fn inherits_hicolor_and_pixmaps() {
        let (tmp, mut l) = tree();
        // Inherits chain (with a cycle back to Fancy, which must not loop).
        assert_eq!(
            rel(&tmp, l.lookup("parent-only", 48, &["Fancy"])),
            Some("sys/Base/48x48/apps/parent-only.png".into())
        );
        // hicolor fallback, merged across base dirs; nearest size, larger preferred (48 is closer
        // to 128 than 256 by distance, but downscaling 256 looks better).
        assert_eq!(
            rel(&tmp, l.lookup("editor", 16, &["Fancy"])),
            Some("user/hicolor/16x16/apps/editor.png".into())
        );
        assert_eq!(
            rel(&tmp, l.lookup("editor", 47, &[])),
            Some("sys/hicolor/48x48/apps/editor.png".into())
        );
        assert_eq!(
            rel(&tmp, l.lookup("editor", 128, &[])),
            Some("sys/hicolor/256x256/apps/editor.png".into())
        );
        assert_eq!(
            rel(&tmp, l.lookup("vector-only", 512, &["Missing"])),
            Some("sys/hicolor/scalable/apps/vector-only.svg".into())
        );
        // Unthemed pixmaps; xpm is not returned.
        assert_eq!(
            rel(&tmp, l.lookup("legacy", 48, &["Fancy"])),
            Some("pix/legacy.png".into())
        );
        assert_eq!(l.lookup("old", 48, &[]), None);
        assert_eq!(l.lookup("nope", 48, &["Fancy"]), None);
    }

    #[test]
    fn names_paths_and_cache() {
        let (tmp, mut l) = tree();
        let abs = tmp.path().join("pix/legacy.png");
        assert_eq!(l.lookup(abs.to_str().unwrap(), 48, &[]), Some(abs.clone()));
        assert_eq!(l.lookup("/does/not/exist.png", 48, &[]), None);
        assert_eq!(l.lookup("relative/path.png", 48, &[]), None);
        assert_eq!(l.lookup("", 48, &[]), None);
        // `Icon=term.png` is treated as `term`.
        assert_eq!(
            rel(&tmp, l.lookup("term.png", 32, &["Fancy"])),
            Some("sys/Fancy/apps/32/term.png".into())
        );
        // Cached: deleting the file does not change the answer until the cache is cleared.
        let p = l.lookup("legacy", 24, &[]).unwrap();
        std::fs::remove_file(&p).unwrap();
        assert_eq!(l.lookup("legacy", 24, &[]), Some(p));
        l.clear();
        assert_eq!(l.lookup("legacy", 24, &[]), None);
    }

    #[test]
    fn theme_without_index_is_inferred() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().join("icons");
        touch(&base.join("hicolor/32x32/apps/a.png"));
        touch(&base.join("hicolor/scalable/apps/a.svg"));
        touch(&base.join("hicolor/64x64@2/apps/a.png"));
        let mut l = IconLookup::new(vec![base.clone()], vec![]);
        assert_eq!(
            l.lookup("a", 32, &[]),
            Some(base.join("hicolor/32x32/apps/a.png"))
        );
        assert_eq!(
            l.lookup("a", 100, &[]),
            Some(base.join("hicolor/scalable/apps/a.svg"))
        );
    }

    #[test]
    fn global_lookup_handles_absolute_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("x.png");
        touch(&p);
        assert_eq!(lookup_icon(p.to_str().unwrap(), 32, &["hicolor"]), Some(p));
        clear_icon_cache();
        assert_eq!(lookup_icon("", 32, &[]), None);
    }
}
