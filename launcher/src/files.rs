//! File search under `$HOME` for the `/` provider.
//!
//! An index of relative paths is built on a background thread (breadth first, skipping hidden
//! directories and build/dependency trees, bounded in depth and size) and cached for a few
//! minutes. Queries go to a worker thread that fuzzy matches the latest one against the index and
//! drops superseded queries, so typing never waits on the disk or on matching.

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};

use fuzzy_matcher::{skim::SkimMatcherV2, FuzzyMatcher};

/// Directory names never descended into (besides every dot-directory).
pub const SKIP_DIRS: [&str; 4] = ["node_modules", "target", "__pycache__", "venv"];
pub const MAX_DEPTH: usize = 8;
pub const MAX_ENTRIES: usize = 150_000;
/// Entries kept from a single directory (huge flat directories are mostly noise).
pub const MAX_PER_DIR: usize = 5_000;
/// The index is rebuilt in the background when older than this.
pub const INDEX_TTL: Duration = Duration::from_secs(300);
pub const MAX_HITS: usize = 40;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexEntry {
    /// Path relative to the root, `/`-separated.
    pub rel: String,
    pub is_dir: bool,
}

impl IndexEntry {
    pub fn name(&self) -> &str {
        self.rel.rsplit('/').next().unwrap_or(&self.rel)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileHit {
    pub path: PathBuf,
    /// Path relative to the root (`~/` is prepended for display).
    pub rel: String,
    pub is_dir: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileResults {
    /// Query these hits are for.
    pub query: String,
    pub hits: Vec<FileHit>,
    /// The first index build is still running.
    pub indexing: bool,
    /// Entries in the index.
    pub indexed: usize,
}

/// Walk `root` breadth first and collect the index.
pub fn build_index(root: &Path) -> Vec<IndexEntry> {
    let mut out = Vec::new();
    let mut queue: VecDeque<(PathBuf, String, usize)> = VecDeque::new();
    queue.push_back((root.to_path_buf(), String::new(), 0));
    while let Some((dir, rel, depth)) = queue.pop_front() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut names: Vec<(String, bool)> = rd
            .flatten()
            .take(MAX_PER_DIR)
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                if name.starts_with('.') {
                    return None;
                }
                // `file_type` does not follow symlinks: linked directories are listed, not walked.
                let ft = e.file_type().ok()?;
                Some((name, ft.is_dir()))
            })
            .collect();
        names.sort();
        for (name, is_dir) in names {
            if out.len() >= MAX_ENTRIES {
                return out;
            }
            let child_rel = if rel.is_empty() {
                name.clone()
            } else {
                format!("{rel}/{name}")
            };
            if is_dir {
                if SKIP_DIRS.contains(&name.as_str()) {
                    continue;
                }
                if depth + 1 < MAX_DEPTH {
                    queue.push_back((dir.join(&name), child_rel.clone(), depth + 1));
                }
            }
            out.push(IndexEntry {
                rel: child_rel,
                is_dir,
            });
        }
    }
    out
}

/// Fuzzy match `query` against the index; `cancelled` is polled to drop superseded searches.
pub fn search_index(
    index: &[IndexEntry],
    root: &Path,
    query: &str,
    limit: usize,
    cancelled: &dyn Fn() -> bool,
) -> Option<Vec<FileHit>> {
    let query = query.trim();
    if query.is_empty() {
        return Some(Vec::new());
    }
    let matcher = SkimMatcherV2::default().ignore_case();
    let q_lower = query.to_lowercase();
    // Queries with a slash match against the whole path; otherwise the name matters most.
    let path_query = query.contains('/');
    let mut scored: Vec<(i64, usize)> = Vec::new();
    for (i, e) in index.iter().enumerate() {
        if i % 4096 == 0 && cancelled() {
            return None;
        }
        let Some(path_score) = matcher.fuzzy_match(&e.rel, query) else {
            continue;
        };
        let mut score = path_score;
        if !path_query {
            let name = e.name().to_lowercase();
            if name == q_lower {
                score += 200;
            } else if name.starts_with(&q_lower) {
                score += 150;
            } else if name.contains(&q_lower) {
                score += 100;
            } else if let Some(s) = matcher.fuzzy_match(e.name(), query) {
                score += s / 2;
            }
        }
        // Prefer shallow, short paths among equals.
        score -= e.rel.matches('/').count() as i64 * 2;
        scored.push((score, i));
    }
    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| index[a.1].rel.len().cmp(&index[b.1].rel.len()))
    });
    Some(
        scored
            .into_iter()
            .take(limit)
            .map(|(_, i)| {
                let e = &index[i];
                FileHit {
                    path: root.join(&e.rel),
                    rel: e.rel.clone(),
                    is_dir: e.is_dir,
                }
            })
            .collect(),
    )
}

type Notify = Arc<dyn Fn() + Send + Sync>;

struct Shared {
    root: PathBuf,
    index: Mutex<Option<(Instant, Arc<Vec<IndexEntry>>)>>,
    building: AtomicBool,
    generation: AtomicU64,
    results: Mutex<FileResults>,
    notify: Notify,
}

/// Background file index plus a query worker.
pub struct FileSearch {
    shared: Arc<Shared>,
    tx: mpsc::Sender<Msg>,
    last_query: Option<String>,
}

enum Msg {
    Query(String),
    /// The index changed: rerun the latest query.
    Rerun,
}

impl FileSearch {
    /// Start the worker. `notify` runs (on a worker thread) whenever new results are available.
    pub fn new(root: PathBuf, notify: Notify) -> Self {
        let shared = Arc::new(Shared {
            root,
            index: Mutex::new(None),
            building: AtomicBool::new(false),
            generation: AtomicU64::new(0),
            results: Mutex::new(FileResults::default()),
            notify,
        });
        let (tx, rx) = mpsc::channel::<Msg>();
        let worker_shared = shared.clone();
        let worker_tx = tx.clone();
        std::thread::Builder::new()
            .name("launcher-files".into())
            .spawn(move || worker(worker_shared, rx, worker_tx))
            .ok();
        Self {
            shared,
            tx,
            last_query: None,
        }
    }

    /// The search root (`$HOME`).
    pub fn root(&self) -> &Path {
        &self.shared.root
    }

    /// Search for `query` in the background (no-op when it is the current query).
    pub fn submit(&mut self, query: &str) {
        if self.last_query.as_deref() == Some(query) {
            return;
        }
        self.last_query = Some(query.to_string());
        self.shared.generation.fetch_add(1, Ordering::SeqCst);
        let _ = self.tx.send(Msg::Query(query.to_string()));
    }

    /// Forget the current query so the next `submit` always searches (the launcher reopened).
    pub fn reset(&mut self) {
        self.last_query = None;
    }

    pub fn results(&self) -> FileResults {
        self.shared
            .results
            .lock()
            .map(|r| r.clone())
            .unwrap_or_default()
    }
}

fn ensure_index(shared: &Arc<Shared>, tx: &mpsc::Sender<Msg>) -> Option<Arc<Vec<IndexEntry>>> {
    let current = shared.index.lock().ok().and_then(|g| g.clone());
    let stale = current
        .as_ref()
        .is_none_or(|(built, _)| built.elapsed() > INDEX_TTL);
    if stale && !shared.building.swap(true, Ordering::SeqCst) {
        let s = shared.clone();
        let tx = tx.clone();
        let spawned = std::thread::Builder::new()
            .name("launcher-index".into())
            .spawn(move || {
                let start = Instant::now();
                let index = build_index(&s.root);
                tracing::debug!(
                    entries = index.len(),
                    ms = start.elapsed().as_millis() as u64,
                    "file index built"
                );
                if let Ok(mut g) = s.index.lock() {
                    *g = Some((Instant::now(), Arc::new(index)));
                }
                s.building.store(false, Ordering::SeqCst);
                let _ = tx.send(Msg::Rerun);
            });
        if spawned.is_err() {
            shared.building.store(false, Ordering::SeqCst);
        }
    }
    current.map(|(_, idx)| idx)
}

fn worker(shared: Arc<Shared>, rx: mpsc::Receiver<Msg>, tx: mpsc::Sender<Msg>) {
    let mut query: Option<String> = None;
    while let Ok(msg) = rx.recv() {
        let mut msgs = vec![msg];
        msgs.extend(rx.try_iter());
        for m in msgs {
            if let Msg::Query(q) = m {
                query = Some(q);
            }
        }
        let Some(q) = query.clone() else {
            continue;
        };
        let generation = shared.generation.load(Ordering::SeqCst);
        let index = ensure_index(&shared, &tx);
        let Some(index) = index else {
            if let Ok(mut r) = shared.results.lock() {
                *r = FileResults {
                    query: q,
                    hits: Vec::new(),
                    indexing: true,
                    indexed: 0,
                };
            }
            (shared.notify)();
            continue;
        };
        let cancelled = || shared.generation.load(Ordering::SeqCst) != generation;
        let Some(hits) = search_index(&index, &shared.root, &q, MAX_HITS, &cancelled) else {
            continue;
        };
        if let Ok(mut r) = shared.results.lock() {
            *r = FileResults {
                query: q,
                hits,
                indexing: false,
                indexed: index.len(),
            };
        }
        (shared.notify)();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        for d in [
            "Documents/reports",
            ".config/secret",
            "code/app/node_modules/pkg",
            "code/app/target/debug",
            "code/app/src",
            "code/app/.git/objects",
        ] {
            std::fs::create_dir_all(r.join(d)).unwrap();
        }
        for f in [
            "Documents/reports/budget-2026.ods",
            "Documents/notes.txt",
            ".config/secret/token",
            "code/app/node_modules/pkg/index.js",
            "code/app/target/debug/app",
            "code/app/src/main.rs",
            "code/app/.git/objects/abc",
            ".hidden-file",
        ] {
            std::fs::write(r.join(f), "x").unwrap();
        }
        dir
    }

    #[test]
    fn index_skips_hidden_and_build_dirs() {
        let dir = tree();
        let idx = build_index(dir.path());
        let rels: Vec<&str> = idx.iter().map(|e| e.rel.as_str()).collect();
        assert!(rels.contains(&"Documents/reports/budget-2026.ods"));
        assert!(rels.contains(&"code/app/src/main.rs"));
        assert!(rels.contains(&"code/app"));
        for bad in ["secret", "node_modules/pkg", "debug", ".git", ".hidden"] {
            assert!(
                !rels.iter().any(|r| r.contains(bad)),
                "{bad} should be skipped: {rels:?}"
            );
        }
        // Breadth first: shallow entries come before deep ones.
        let docs = rels.iter().position(|r| *r == "Documents").unwrap();
        let main = rels
            .iter()
            .position(|r| *r == "code/app/src/main.rs")
            .unwrap();
        assert!(docs < main);
    }

    #[test]
    fn fuzzy_search_prefers_names() {
        let dir = tree();
        let idx = build_index(dir.path());
        let hits = search_index(&idx, dir.path(), "budget", 10, &|| false).unwrap();
        assert_eq!(hits[0].rel, "Documents/reports/budget-2026.ods");
        assert_eq!(hits[0].path, dir.path().join(&hits[0].rel));
        let hits = search_index(&idx, dir.path(), "main.rs", 10, &|| false).unwrap();
        assert_eq!(hits[0].rel, "code/app/src/main.rs");
        let hits = search_index(&idx, dir.path(), "app/src", 10, &|| false).unwrap();
        assert_eq!(hits[0].rel, "code/app/src");
        assert!(search_index(&idx, dir.path(), "zzqqxx", 10, &|| false)
            .unwrap()
            .is_empty());
        assert!(search_index(&idx, dir.path(), "notes", 10, &|| true).is_none());
    }

    #[test]
    fn worker_delivers_results_in_background() {
        let dir = tree();
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let notify: Notify = Arc::new(move || {
            let _ = tx.lock().unwrap().send(());
        });
        let mut fs = FileSearch::new(dir.path().to_path_buf(), notify);
        fs.submit("notes");
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let _ = rx.recv_timeout(Duration::from_millis(200));
            let r = fs.results();
            if !r.indexing && r.query == "notes" && !r.hits.is_empty() {
                assert_eq!(r.hits[0].rel, "Documents/notes.txt");
                break;
            }
            assert!(Instant::now() < deadline, "no results: {r:?}");
        }
    }
}
