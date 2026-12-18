//! Result providers mixed into one ranked list: apps, calculator, shell commands, emoji,
//! clipboard history, files, web search and the Aetheris hook.
//!
//! [`build`] is pure (everything it needs is in [`Sources`]); [`Providers`] owns the background
//! parts (clipboard history, file index) and feeds them in. Activation of an [`Action`] is up to
//! the shell.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use fuzzy_matcher::{skim::SkimMatcherV2, FuzzyMatcher};

use crate::{
    calc,
    clipboard::{ClipState, ClipStatus, ClipboardHistory},
    desktop::AppEntry,
    emoji,
    files::{FileResults, FileSearch},
    history::LaunchHistory,
    search::AppSearch,
    web,
};

/// Rows produced for one query at most.
pub const MAX_RESULTS: usize = 40;

/// What a row is; shown as its badge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    App,
    Calc,
    Command,
    Emoji,
    Clipboard,
    File,
    Web,
    Url,
    Aetheris,
    Terminal,
    /// Status or help text; not actionable.
    Info,
}

impl Kind {
    pub fn badge(self) -> &'static str {
        match self {
            Kind::App => "APP",
            Kind::Calc => "CALC",
            Kind::Command => "RUN",
            Kind::Emoji => "EMOJI",
            Kind::Clipboard => "CLIP",
            Kind::File => "FILE",
            Kind::Web => "WEB",
            Kind::Url => "URL",
            Kind::Aetheris => "ASK",
            Kind::Terminal => "TERM",
            Kind::Info => "",
        }
    }
}

/// What activating a row does. The shell implements these.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Launch the desktop entry with this id (Ctrl+Enter: in a terminal).
    LaunchApp(String),
    /// Put the text on the clipboard.
    Copy(String),
    /// Run a shell command detached (Ctrl+Enter: in a new eDEX terminal tab).
    RunCommand(String),
    /// Restore a cliphist entry (by id) to the clipboard.
    RestoreClipboard(String),
    /// Open a path or URL with `xdg-open`.
    Open(String),
    /// Ask the Aetheris assistant. The pairing lands in a later milestone.
    AskAetheris(String),
    /// Type the text into the active eDEX terminal tab and press Enter.
    TypeInTerminal(String),
    None,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub kind: Kind,
    pub title: String,
    pub subtitle: Option<String>,
    /// Extra right-aligned text next to the badge (an app's category).
    pub detail: Option<String>,
    pub action: Action,
    /// Ranking score (higher first); only meaningful within one result list.
    pub score: f64,
}

impl Item {
    fn new(kind: Kind, title: impl Into<String>, action: Action, score: f64) -> Self {
        Self {
            kind,
            title: title.into(),
            subtitle: None,
            detail: None,
            action,
            score,
        }
    }

    fn info(title: impl Into<String>, subtitle: Option<&str>) -> Self {
        let mut i = Self::new(Kind::Info, title, Action::None, 0.0);
        i.subtitle = subtitle.map(str::to_string);
        i
    }

    fn sub(mut self, s: impl Into<String>) -> Self {
        self.subtitle = Some(s.into());
        self
    }
}

/// The provider a query goes to, picked by its first character.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Apps, mixed with calculator, URL and fallback rows.
    Default,
    /// `>`
    Command,
    /// `:`
    Emoji,
    /// `;`
    Clipboard,
    /// `/`
    Files,
    /// `!`
    Web,
    /// `?`
    Ask,
    /// `=`
    Calc,
}

/// Prefix characters and what they do, for the hint line.
pub const PREFIXES: [(char, &str); 7] = [
    ('>', "run"),
    (':', "emoji"),
    (';', "clipboard"),
    ('/', "files"),
    ('!', "web"),
    ('?', "ask"),
    ('=', "calc"),
];

/// Split a query into its mode and the text after the prefix.
pub fn parse(query: &str) -> (Mode, &str) {
    let q = query.trim_start();
    let mode = match q.chars().next() {
        Some('>') => Mode::Command,
        Some(':') => Mode::Emoji,
        Some(';') => Mode::Clipboard,
        Some('/') => Mode::Files,
        Some('!') => Mode::Web,
        Some('?') => Mode::Ask,
        Some('=') => Mode::Calc,
        _ => return (Mode::Default, q.trim()),
    };
    (mode, q[1..].trim())
}

/// The hint line under the results.
pub fn hint(query: &str) -> String {
    if query.trim().is_empty() {
        return PREFIXES
            .iter()
            .map(|(c, what)| format!("{c} {what}"))
            .collect::<Vec<_>>()
            .join("   ");
    }
    match parse(query).0 {
        Mode::Default => "Enter launch  ·  Ctrl+Enter launch in a terminal",
        Mode::Command => "Enter run detached  ·  Ctrl+Enter run in a new terminal tab",
        Mode::Emoji => "Enter copy the emoji",
        Mode::Clipboard => "Enter restore to the clipboard",
        Mode::Files => "Enter open  ·  searching ~ (hidden and build dirs skipped)",
        Mode::Web => "Enter open in the browser",
        Mode::Ask => "Enter ask Aetheris",
        Mode::Calc => "Enter copy the result",
    }
    .to_string()
}

/// Everything [`build`] reads.
pub struct Sources<'a> {
    pub apps: &'a [AppEntry],
    pub history: &'a LaunchHistory,
    pub search: &'a AppSearch,
    pub clipboard: &'a ClipState,
    pub files: &'a FileResults,
    pub home: &'a Path,
    pub aetheris_paired: bool,
}

/// Results for `query`, best first.
pub fn build(query: &str, src: &Sources) -> Vec<Item> {
    let (mode, rest) = parse(query);
    let mut items = match mode {
        Mode::Default => default_items(rest, src),
        Mode::Command => command_items(rest),
        Mode::Emoji => emoji_items(rest),
        Mode::Clipboard => clipboard_items(rest, src.clipboard),
        Mode::Files => file_items(rest, src.files, src.home),
        Mode::Web => web_items(rest),
        Mode::Ask => vec![aetheris_item(rest, src.aetheris_paired)],
        Mode::Calc => match calc::evaluate_any(rest) {
            Some(c) => vec![calc_item(rest, &c)],
            None if rest.is_empty() => vec![Item::info(
                "type an expression",
                Some("+ - * / % ^ ( )  sqrt sin cos tan log ln abs round  pi e  0xff"),
            )],
            None => vec![Item::info("not a valid expression", None)],
        },
    };
    // Stable: providers hand rows over in their own order, scores only interleave them.
    items.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    items.truncate(MAX_RESULTS);
    items
}

fn calc_item(expr: &str, c: &calc::Calculation) -> Item {
    let mut sub = expr.to_string();
    if let Some(hex) = calc::hex_of(c.value).filter(|_| c.value.abs() >= 10.0) {
        sub = format!("{sub}  ·  {hex}");
    }
    Item::new(
        Kind::Calc,
        format!("= {}", c.text),
        Action::Copy(c.text.clone()),
        10_000.0,
    )
    .sub(format!("{sub}  ·  Enter copies"))
}

fn default_items(q: &str, src: &Sources) -> Vec<Item> {
    let mut items = Vec::new();
    if !q.is_empty() {
        if let Some(c) = calc::evaluate(q) {
            items.push(calc_item(q, &c));
        }
        if let Some(url) = web::as_url_strict(q) {
            items.push(
                Item::new(Kind::Url, format!("Open {url}"), Action::Open(url), 5_000.0)
                    .sub("in the default browser"),
            );
        }
    }
    let apps = src
        .search
        .search_scored(q, src.apps, src.history, MAX_RESULTS);
    let n = apps.len();
    for (i, (score, app)) in apps.into_iter().enumerate() {
        // Empty query: keep the recent-first order.
        let score = if q.is_empty() { (n - i) as f64 } else { score };
        let mut item = Item::new(
            Kind::App,
            &app.name,
            Action::LaunchApp(app.id.clone()),
            score,
        );
        item.subtitle = app.comment.clone();
        item.detail = app.category().map(|c| c.to_ascii_uppercase());
        items.push(item);
    }
    if !q.is_empty() {
        items.push(
            Item::new(
                Kind::Terminal,
                format!("Run “{q}” in the terminal"),
                Action::TypeInTerminal(q.to_string()),
                -1.0,
            )
            .sub("types it into the active eDEX terminal tab"),
        );
        items.push(
            Item::new(
                Kind::Web,
                format!("Search the web for “{q}”"),
                Action::Open(web::search_url(q)),
                -2.0,
            )
            .sub("DuckDuckGo"),
        );
    }
    items
}

fn command_items(cmd: &str) -> Vec<Item> {
    if cmd.is_empty() {
        return vec![Item::info(
            "type a shell command",
            Some("Enter runs it detached, Ctrl+Enter in a new terminal tab"),
        )];
    }
    vec![
        Item::new(Kind::Command, cmd, Action::RunCommand(cmd.to_string()), 0.0)
            .sub("sh -c, detached  ·  Ctrl+Enter: new terminal tab"),
    ]
}

fn emoji_items(q: &str) -> Vec<Item> {
    let found = emoji::search(q, MAX_RESULTS);
    if found.is_empty() {
        return vec![Item::info("no emoji match", None)];
    }
    found
        .into_iter()
        .map(|e| {
            let mut item = Item::new(
                Kind::Emoji,
                format!("{}   {}", e.emoji, e.name),
                Action::Copy(e.emoji.to_string()),
                0.0,
            );
            if !e.keywords.is_empty() {
                item.subtitle = Some(e.keywords.join(", "));
            }
            item
        })
        .collect()
}

fn clipboard_items(q: &str, clip: &ClipState) -> Vec<Item> {
    match &clip.status {
        ClipStatus::Unavailable => {
            return vec![Item::info(
                "cliphist is not installed",
                Some(
                    "install cliphist and run `wl-paste --watch cliphist store` to keep a history",
                ),
            )]
        }
        ClipStatus::Failed(e) => {
            return vec![Item::info("clipboard history unavailable", Some(e))];
        }
        ClipStatus::Idle | ClipStatus::Loading if clip.entries.is_empty() => {
            return vec![Item::info("loading clipboard history…", None)];
        }
        _ => {}
    }
    if clip.entries.is_empty() {
        return vec![Item::info("clipboard history is empty", None)];
    }
    let matcher = SkimMatcherV2::default().ignore_case();
    let mut rows: Vec<(i64, usize)> = clip
        .entries
        .iter()
        .enumerate()
        .filter_map(|(i, e)| {
            if q.is_empty() {
                Some((0, i))
            } else {
                matcher.fuzzy_match(&e.preview, q).map(|s| (s, i))
            }
        })
        .collect();
    rows.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    if rows.is_empty() {
        return vec![Item::info("no clipboard entries match", None)];
    }
    rows.into_iter()
        .take(MAX_RESULTS)
        .map(|(_, i)| {
            let e = &clip.entries[i];
            let title: String = e.preview.chars().take(120).collect();
            let mut item = Item::new(
                Kind::Clipboard,
                title,
                Action::RestoreClipboard(e.id.clone()),
                0.0,
            );
            if e.binary {
                item.subtitle = Some("image".into());
            }
            item
        })
        .collect()
}

fn file_items(q: &str, files: &FileResults, home: &Path) -> Vec<Item> {
    if q.is_empty() {
        return vec![Item::info(
            format!("type to search files in {}", home.display()),
            Some("dot-directories, node_modules and target are skipped"),
        )];
    }
    if files.indexing && files.hits.is_empty() {
        return vec![Item::info(format!("indexing {}…", home.display()), None)];
    }
    if files.hits.is_empty() {
        return vec![Item::info(
            if files.query == q {
                "no files match"
            } else {
                "searching…"
            },
            None,
        )];
    }
    files
        .hits
        .iter()
        .map(|h| {
            let name = h.rel.rsplit('/').next().unwrap_or(&h.rel);
            let title = if h.is_dir {
                format!("{name}/")
            } else {
                name.to_string()
            };
            Item::new(
                Kind::File,
                title,
                Action::Open(h.path.to_string_lossy().into_owned()),
                0.0,
            )
            .sub(format!("~/{}", h.rel))
        })
        .collect()
}

fn web_items(q: &str) -> Vec<Item> {
    if q.is_empty() {
        return vec![Item::info("type a web search or a URL", None)];
    }
    let mut items = Vec::new();
    if let Some(url) = web::as_url(q) {
        items.push(Item::new(
            Kind::Url,
            format!("Open {url}"),
            Action::Open(url),
            1.0,
        ));
    }
    items.push(
        Item::new(
            Kind::Web,
            format!("Search DuckDuckGo for “{q}”"),
            Action::Open(web::search_url(q)),
            0.0,
        )
        .sub("duckduckgo.com"),
    );
    items
}

fn aetheris_item(q: &str, paired: bool) -> Item {
    let title = if q.is_empty() {
        "Ask Aetheris".to_string()
    } else {
        format!("Ask Aetheris: {q}")
    };
    Item::new(
        Kind::Aetheris,
        title,
        Action::AskAetheris(q.to_string()),
        0.0,
    )
    .sub(if paired {
        "Enter sends the question"
    } else {
        "Aetheris is not paired yet"
    })
}

/// The stateful side: owns the app matcher, clipboard history and file search, and turns a query
/// into rows.
pub struct Providers {
    search: AppSearch,
    clipboard: ClipboardHistory,
    clipboard_loaded: bool,
    files: FileSearch,
    home: PathBuf,
    notify: Arc<dyn Fn() + Send + Sync>,
    /// Set once the Aetheris assistant is paired (later milestone).
    pub aetheris_paired: bool,
}

impl Providers {
    /// `notify` is called from background threads when async results (clipboard history, file
    /// hits) arrive; the shell should then call [`query`](Self::query) again.
    pub fn new(home: PathBuf, notify: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self {
            search: AppSearch::new(),
            clipboard: ClipboardHistory::default(),
            clipboard_loaded: false,
            files: FileSearch::new(home.clone(), notify.clone()),
            home,
            notify,
            aetheris_paired: false,
        }
    }

    /// Reload the clipboard history now (for the clipboard popover); `notify` fires when done.
    pub fn refresh_clipboard(&mut self) {
        self.clipboard_loaded = true;
        self.clipboard.refresh(self.notify.clone());
    }

    /// The clipboard history as last loaded.
    pub fn clipboard(&self) -> ClipState {
        self.clipboard.snapshot()
    }

    /// The launcher opened: reload the clipboard history lazily and re-run file searches.
    pub fn opened(&mut self) {
        self.clipboard_loaded = false;
        self.files.reset();
    }

    pub fn query(&mut self, query: &str, apps: &[AppEntry], history: &LaunchHistory) -> Vec<Item> {
        let (mode, rest) = parse(query);
        if mode == Mode::Clipboard && !self.clipboard_loaded {
            self.clipboard_loaded = true;
            self.clipboard.refresh(self.notify.clone());
        }
        if mode == Mode::Files {
            self.files.submit(rest);
        }
        let clip = if mode == Mode::Clipboard {
            self.clipboard.snapshot()
        } else {
            ClipState::default()
        };
        let files = if mode == Mode::Files {
            self.files.results()
        } else {
            FileResults::default()
        };
        build(
            query,
            &Sources {
                apps,
                history,
                search: &self.search,
                clipboard: &clip,
                files: &files,
                home: &self.home,
                aetheris_paired: self.aetheris_paired,
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{clipboard::ClipEntry, files::FileHit};

    fn app(id: &str, name: &str) -> AppEntry {
        AppEntry {
            id: id.into(),
            name: name.into(),
            generic_name: None,
            exec: id.into(),
            icon: None,
            categories: vec!["Utility".into()],
            keywords: vec![],
            comment: Some(format!("{name} app")),
            terminal: false,
            path: None,
            startup_wm_class: None,
            file: PathBuf::from("/dev/null"),
        }
    }

    struct Fixture {
        apps: Vec<AppEntry>,
        history: LaunchHistory,
        search: AppSearch,
        clip: ClipState,
        files: FileResults,
    }

    impl Fixture {
        fn new() -> Self {
            Self {
                apps: vec![
                    app("firefox", "Firefox"),
                    app("kitty", "kitty"),
                    app("calc", "Calculator"),
                ],
                history: LaunchHistory::default(),
                search: AppSearch::new(),
                clip: ClipState::default(),
                files: FileResults::default(),
            }
        }

        fn run(&self, q: &str) -> Vec<Item> {
            build(
                q,
                &Sources {
                    apps: &self.apps,
                    history: &self.history,
                    search: &self.search,
                    clipboard: &self.clip,
                    files: &self.files,
                    home: Path::new("/home/u"),
                    aetheris_paired: false,
                },
            )
        }
    }

    #[test]
    fn parses_prefixes() {
        assert_eq!(parse("fire"), (Mode::Default, "fire"));
        assert_eq!(parse(" > ls -la "), (Mode::Command, "ls -la"));
        assert_eq!(parse(":smile"), (Mode::Emoji, "smile"));
        assert_eq!(parse(";"), (Mode::Clipboard, ""));
        assert_eq!(parse("/notes"), (Mode::Files, "notes"));
        assert_eq!(parse("!rust"), (Mode::Web, "rust"));
        assert_eq!(parse("?hi"), (Mode::Ask, "hi"));
        assert_eq!(parse("=2"), (Mode::Calc, "2"));
        assert_eq!(parse(""), (Mode::Default, ""));
    }

    #[test]
    fn empty_query_lists_apps_and_hint_shows_prefixes() {
        let f = Fixture::new();
        let r = f.run("");
        assert_eq!(r.len(), 3);
        assert!(r.iter().all(|i| i.kind == Kind::App));
        let h = hint("");
        for p in ['>', ':', ';', '/', '!', '?'] {
            assert!(h.contains(p), "{h}");
        }
    }

    #[test]
    fn default_mixes_calc_apps_and_fallbacks() {
        let f = Fixture::new();
        let r = f.run("2+2");
        assert_eq!(r[0].kind, Kind::Calc);
        assert_eq!(r[0].title, "= 4");
        assert_eq!(r[0].action, Action::Copy("4".into()));
        let r = f.run("fire");
        assert_eq!(r[0].kind, Kind::App);
        assert_eq!(r[0].action, Action::LaunchApp("firefox".into()));
        assert_eq!(r[0].detail.as_deref(), Some("UTILITY"));
        let n = r.len();
        assert_eq!(r[n - 2].action, Action::TypeInTerminal("fire".into()));
        assert_eq!(r[n - 1].kind, Kind::Web);
        // Nothing matches: the terminal fallback is first, as before.
        let r = f.run("zzzz");
        assert_eq!(r[0].action, Action::TypeInTerminal("zzzz".into()));
        let r = f.run("kernel.org");
        assert_eq!(r[0].action, Action::Open("https://kernel.org".into()));
    }

    #[test]
    fn command_mode() {
        let f = Fixture::new();
        let r = f.run(">notify-send hi");
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].kind, Kind::Command);
        assert_eq!(r[0].action, Action::RunCommand("notify-send hi".into()));
        assert_eq!(f.run(">")[0].action, Action::None);
    }

    #[test]
    fn emoji_mode() {
        let f = Fixture::new();
        let r = f.run(":thumbs up");
        assert_eq!(r[0].kind, Kind::Emoji);
        assert_eq!(r[0].action, Action::Copy("👍".into()));
        assert!(r[0].title.contains("thumbs up"));
        assert_eq!(f.run(":").len(), MAX_RESULTS);
        assert_eq!(f.run(":qqqqzzz")[0].kind, Kind::Info);
    }

    #[test]
    fn clipboard_mode_states() {
        let mut f = Fixture::new();
        f.clip.status = ClipStatus::Unavailable;
        assert!(f.run(";")[0].title.contains("not installed"));
        f.clip.status = ClipStatus::Loading;
        assert_eq!(f.run(";")[0].kind, Kind::Info);
        f.clip.status = ClipStatus::Ready;
        assert!(f.run(";")[0].title.contains("empty"));
        f.clip.entries = vec![
            ClipEntry {
                id: "3".into(),
                preview: "hello world".into(),
                binary: false,
            },
            ClipEntry {
                id: "2".into(),
                preview: "[image] png 10x10".into(),
                binary: true,
            },
            ClipEntry {
                id: "1".into(),
                preview: "git push origin".into(),
                binary: false,
            },
        ];
        let r = f.run(";");
        assert_eq!(r.len(), 3);
        assert_eq!(r[0].action, Action::RestoreClipboard("3".into()));
        assert_eq!(r[1].subtitle.as_deref(), Some("image"));
        let r = f.run(";push");
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].action, Action::RestoreClipboard("1".into()));
    }

    #[test]
    fn file_mode_states() {
        let mut f = Fixture::new();
        assert_eq!(f.run("/")[0].kind, Kind::Info);
        f.files.indexing = true;
        assert!(f.run("/notes")[0].title.starts_with("indexing"));
        f.files = FileResults {
            query: "notes".into(),
            hits: vec![FileHit {
                path: "/home/u/Documents/notes.txt".into(),
                rel: "Documents/notes.txt".into(),
                is_dir: false,
            }],
            indexing: false,
            indexed: 10,
        };
        let r = f.run("/notes");
        assert_eq!(r[0].title, "notes.txt");
        assert_eq!(r[0].subtitle.as_deref(), Some("~/Documents/notes.txt"));
        assert_eq!(
            r[0].action,
            Action::Open("/home/u/Documents/notes.txt".into())
        );
        f.files.hits.clear();
        assert_eq!(f.run("/notes")[0].title, "no files match");
        assert_eq!(f.run("/other")[0].title, "searching…");
    }

    #[test]
    fn web_mode() {
        let f = Fixture::new();
        let r = f.run("!rust lang");
        assert_eq!(r.len(), 1);
        assert_eq!(
            r[0].action,
            Action::Open("https://duckduckgo.com/?q=rust%20lang".into())
        );
        let r = f.run("!example.dev/x");
        assert_eq!(r[0].kind, Kind::Url);
        assert_eq!(r[0].action, Action::Open("https://example.dev/x".into()));
        assert_eq!(r[1].kind, Kind::Web);
    }

    #[test]
    fn ask_and_calc_modes() {
        let f = Fixture::new();
        let r = f.run("?what time is it");
        assert_eq!(r[0].kind, Kind::Aetheris);
        assert_eq!(r[0].action, Action::AskAetheris("what time is it".into()));
        assert_eq!(f.run("=42")[0].title, "= 42");
        assert_eq!(f.run("=0xff")[0].title, "= 255");
        assert_eq!(f.run("=nope")[0].kind, Kind::Info);
    }

    #[test]
    fn providers_query_end_to_end() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("report.pdf"), "x").unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let tx = std::sync::Mutex::new(tx);
        let mut p = Providers::new(
            dir.path().to_path_buf(),
            Arc::new(move || {
                let _ = tx.lock().unwrap().send(());
            }),
        );
        let apps = vec![app("kitty", "kitty")];
        let history = LaunchHistory::default();
        assert_eq!(p.query("kit", &apps, &history)[0].kind, Kind::App);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let r = p.query("/report", &apps, &history);
            if r[0].kind == Kind::File {
                assert_eq!(r[0].title, "report.pdf");
                break;
            }
            assert!(std::time::Instant::now() < deadline, "{r:?}");
            let _ = rx.recv_timeout(std::time::Duration::from_millis(200));
        }
    }
}
