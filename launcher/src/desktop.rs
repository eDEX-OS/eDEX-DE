//! XDG desktop entry scanning per the Desktop Entry Specification.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AppEntry {
    /// Desktop file id (relative path with `/` → `-`, without `.desktop`).
    pub id: String,
    pub name: String,
    pub generic_name: Option<String>,
    pub exec: String,
    pub icon: Option<String>,
    pub categories: Vec<String>,
    pub keywords: Vec<String>,
    pub comment: Option<String>,
    pub terminal: bool,
    pub path: Option<String>,
    pub startup_wm_class: Option<String>,
    pub file: PathBuf,
}

impl AppEntry {
    /// The primary category for display.
    pub fn category(&self) -> Option<String> {
        const MAIN: [&str; 13] = [
            "AudioVideo",
            "Audio",
            "Video",
            "Development",
            "Education",
            "Game",
            "Graphics",
            "Network",
            "Office",
            "Science",
            "Settings",
            "System",
            "Utility",
        ];
        self.categories
            .iter()
            .find(|c| MAIN.contains(&c.as_str()))
            .cloned()
    }
}

/// Directories searched in priority order (highest first).
pub fn application_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let home = std::env::var("HOME").unwrap_or_default();
    let data_home = std::env::var("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(&home).join(".local/share"));
    dirs.push(data_home.join("applications"));
    let data_dirs =
        std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    for d in data_dirs.split(':').filter(|d| !d.is_empty()) {
        dirs.push(PathBuf::from(d).join("applications"));
    }
    // Flatpak exports are usually in XDG_DATA_DIRS already; add them defensively.
    dirs.push(PathBuf::from("/var/lib/flatpak/exports/share/applications"));
    dirs.push(data_home.join("flatpak/exports/share/applications"));
    dirs.dedup();
    dirs
}

/// Scan every application directory. Entries with the same desktop id in a
/// higher-priority directory shadow lower ones, per the spec.
pub fn scan_applications() -> Vec<AppEntry> {
    let current_desktop: Vec<String> = std::env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .split(':')
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect();
    let locale = messages_locale();
    let mut by_id: HashMap<String, AppEntry> = HashMap::new();
    // Ids already decided by a higher-priority file that is not shown (Hidden, NoDisplay,
    // OnlyShowIn, ...). Per the spec the highest-priority file wins outright, so a user copy
    // with `NoDisplay=true` hides the system entry instead of letting it show through.
    let mut hidden_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
    for dir in application_dirs() {
        let mut files = Vec::new();
        collect_desktop_files(&dir, &dir, &mut files);
        for (id, path) in files {
            if by_id.contains_key(&id) || hidden_ids.contains(&id) {
                continue;
            }
            match parse_desktop_file(&path, &id, &current_desktop, &locale) {
                Parsed::Entry(app) => {
                    by_id.insert(id, app);
                }
                Parsed::Hidden => {
                    hidden_ids.insert(id);
                }
                Parsed::Skip => {}
            }
        }
    }
    let mut apps: Vec<AppEntry> = by_id.into_values().collect();
    apps.sort_by_key(|a| a.name.to_lowercase());
    apps
}

fn collect_desktop_files(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_desktop_files(root, &path, out);
        } else if path.extension().is_some_and(|e| e == "desktop") {
            let rel = path.strip_prefix(root).unwrap_or(&path);
            let id = rel.with_extension("").to_string_lossy().replace('/', "-");
            out.push((id, path));
        }
    }
}

#[allow(clippy::large_enum_variant)]
enum Parsed {
    Entry(AppEntry),
    /// A valid file that is not shown (`Hidden`, `NoDisplay`, `OnlyShowIn`, `TryExec`, not an
    /// application...). It still shadows lower-priority entries with the same id.
    Hidden,
    /// The file could not be read; lower-priority entries with the same id may be used.
    Skip,
}

fn parse_bool(v: &str) -> bool {
    v.trim().eq_ignore_ascii_case("true")
}

fn parse_list(v: &str) -> Vec<String> {
    v.split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect()
}

/// The locale used for messages (`LC_ALL`, then `LC_MESSAGES`, then `LANG`).
fn messages_locale() -> String {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|v| std::env::var(v).ok())
        .find(|v| !v.is_empty())
        .unwrap_or_default()
}

/// How well a `Key[loc]` suffix matches `locale` (e.g. `sr_RS.UTF-8@latin`), per the spec's
/// order: `lang_COUNTRY@MODIFIER` (4), `lang_COUNTRY` (3), `lang@MODIFIER` (2), `lang` (1);
/// 0 means no match.
fn locale_rank(loc: &str, locale: &str) -> u8 {
    let (base, modifier) = match locale.split_once('@') {
        Some((b, m)) => (b, Some(m)),
        None => (locale, None),
    };
    let base = base.split('.').next().unwrap_or("");
    let (lang, country) = match base.split_once('_') {
        Some((l, c)) => (l, Some(c)),
        None => (base, None),
    };
    if lang.is_empty() {
        return 0;
    }
    let mut candidates: Vec<(String, u8)> = Vec::new();
    if let (Some(c), Some(m)) = (country, modifier) {
        candidates.push((format!("{lang}_{c}@{m}"), 4));
    }
    if let Some(c) = country {
        candidates.push((format!("{lang}_{c}"), 3));
    }
    if let Some(m) = modifier {
        candidates.push((format!("{lang}@{m}"), 2));
    }
    candidates.push((lang.to_string(), 1));
    candidates
        .into_iter()
        .find(|(c, _)| c == loc)
        .map_or(0, |(_, r)| r)
}

fn parse_desktop_file(path: &Path, id: &str, current_desktop: &[String], locale: &str) -> Parsed {
    let Ok(content) = std::fs::read_to_string(path) else {
        return Parsed::Skip;
    };
    let mut fields: HashMap<String, String> = HashMap::new();
    let mut in_entry = false;
    for line in content.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry || line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let k = k.trim();
        let v = v.trim();
        // Localised keys: prefer exact locale, then language only.
        if let Some((base, loc)) = k.split_once('[') {
            let loc = loc.trim_end_matches(']');
            let prio = locale_rank(loc, locale);
            if prio > 0 {
                let key = format!("{base}\u{0}{prio}");
                fields.insert(key, v.to_string());
            }
            continue;
        }
        fields.insert(k.to_string(), v.to_string());
    }
    let get = |key: &str| -> Option<String> {
        (1..=4)
            .rev()
            .find_map(|p| fields.get(&format!("{key}\u{0}{p}")))
            .or_else(|| fields.get(key))
            .cloned()
    };
    if fields.get("Hidden").is_some_and(|v| parse_bool(v)) {
        return Parsed::Hidden;
    }
    if fields.get("Type").map(String::as_str) != Some("Application") {
        return Parsed::Hidden;
    }
    if fields.get("NoDisplay").is_some_and(|v| parse_bool(v)) {
        return Parsed::Hidden;
    }
    if let Some(only) = fields.get("OnlyShowIn") {
        let list = parse_list(only);
        if !list
            .iter()
            .any(|d| current_desktop.iter().any(|c| c.eq_ignore_ascii_case(d)))
        {
            return Parsed::Hidden;
        }
    }
    if let Some(not) = fields.get("NotShowIn") {
        let list = parse_list(not);
        if list
            .iter()
            .any(|d| current_desktop.iter().any(|c| c.eq_ignore_ascii_case(d)))
        {
            return Parsed::Hidden;
        }
    }
    if let Some(try_exec) = fields.get("TryExec") {
        if !executable_exists(try_exec) {
            return Parsed::Hidden;
        }
    }
    let Some(exec) = fields.get("Exec").cloned() else {
        return Parsed::Hidden;
    };
    let Some(name) = get("Name") else {
        return Parsed::Hidden;
    };
    Parsed::Entry(AppEntry {
        id: id.to_string(),
        name,
        generic_name: get("GenericName"),
        exec,
        icon: fields.get("Icon").cloned(),
        categories: fields
            .get("Categories")
            .map(|c| parse_list(c))
            .unwrap_or_default(),
        keywords: get("Keywords").map(|k| parse_list(&k)).unwrap_or_default(),
        comment: get("Comment"),
        terminal: fields.get("Terminal").is_some_and(|v| parse_bool(v)),
        path: fields.get("Path").cloned().filter(|p| !p.is_empty()),
        startup_wm_class: fields.get("StartupWMClass").cloned(),
        file: path.to_path_buf(),
    })
}

pub fn executable_exists(name: &str) -> bool {
    let p = Path::new(name);
    if p.is_absolute() {
        return p.exists();
    }
    std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).any(|dir| dir.join(name).is_file()))
        .unwrap_or(false)
}

/// Undo the escapes of a desktop-file `string` value (`\s`, `\n`, `\t`, `\r`, `\\`). The
/// `Exec` key gets this first; what remains uses shell-compatible quoting.
fn unescape_string(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    let mut chars = v.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('s') => out.push(' '),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// Expand the `Exec=` line into a shell-ready command: unescapes per the spec, strips field
/// codes and expands `%c` (name), `%k` (file path) and `%i` (`--icon <Icon>`).
pub fn expand_exec(app: &AppEntry) -> String {
    let mut out = String::new();
    let exec = unescape_string(&app.exec);
    let mut chars = exec.chars();
    while let Some(c) = chars.next() {
        if c == '%' {
            match chars.next() {
                Some('%') => out.push('%'),
                Some('c') => out.push_str(&shell_quote(&app.name)),
                Some('k') => out.push_str(&shell_quote(&app.file.to_string_lossy())),
                Some('i') => {
                    if let Some(icon) = app.icon.as_deref().filter(|i| !i.is_empty()) {
                        out.push_str("--icon ");
                        out.push_str(&shell_quote(icon));
                    }
                }
                // %f %F %u %U %d %D %n %N %v %m: no argument to substitute when launched from a menu.
                Some(_) => {}
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_entries_and_respects_hidden_and_onlyshowin() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("a.desktop"), "[Desktop Entry]\nType=Application\nName=Alpha\nName[de]=Alfa\nExec=alpha %U --flag\nCategories=Utility;\nKeywords=one;two;\nTerminal=true\n").unwrap();
        std::fs::write(
            root.join("b.desktop"),
            "[Desktop Entry]\nType=Application\nName=Beta\nExec=beta\nOnlyShowIn=GNOME;\n",
        )
        .unwrap();
        std::fs::write(
            root.join("c.desktop"),
            "[Desktop Entry]\nType=Application\nName=Gamma\nExec=gamma\nHidden=true\n",
        )
        .unwrap();
        std::fs::write(root.join("d.desktop"), "[Desktop Entry]\nType=Application\nName=Delta\nExec=delta\nTryExec=/definitely/not/here\n").unwrap();
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(
            root.join("sub/e.desktop"),
            "[Desktop Entry]\nType=Application\nName=Epsilon\nExec=eps %c\n",
        )
        .unwrap();
        let mut files = Vec::new();
        collect_desktop_files(root, root, &mut files);
        let desktop = vec!["eDEX-DE".to_string()];
        let parsed: Vec<(String, Parsed)> = files
            .into_iter()
            .map(|(id, p)| (id.clone(), parse_desktop_file(&p, &id, &desktop, "")))
            .collect();
        let entries: Vec<&AppEntry> = parsed
            .iter()
            .filter_map(|(_, p)| {
                if let Parsed::Entry(e) = p {
                    Some(e)
                } else {
                    None
                }
            })
            .collect();
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert!(names.contains(&"Alpha"));
        assert!(names.contains(&"Epsilon"));
        assert!(!names.contains(&"Beta"));
        assert!(!names.contains(&"Delta"));
        assert!(parsed
            .iter()
            .any(|(id, p)| id == "c" && matches!(p, Parsed::Hidden)));
        assert!(parsed.iter().any(|(id, _)| id == "sub-e"));
        let alpha = entries.iter().find(|e| e.name == "Alpha").unwrap();
        assert!(alpha.terminal);
        assert_eq!(alpha.keywords, vec!["one", "two"]);
        assert_eq!(expand_exec(alpha), "alpha --flag");
        let eps = entries.iter().find(|e| e.name == "Epsilon").unwrap();
        assert_eq!(expand_exec(eps), "eps 'Epsilon'");
    }

    fn parse(content: &str, locale: &str) -> Parsed {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.desktop");
        std::fs::write(&path, content).unwrap();
        parse_desktop_file(&path, "x", &["Hyprland".to_string()], locale)
    }

    fn entry(content: &str, locale: &str) -> AppEntry {
        match parse(content, locale) {
            Parsed::Entry(e) => e,
            _ => panic!("expected an entry"),
        }
    }

    #[test]
    fn non_displayed_entries_shadow_lower_priority_ones() {
        // A user copy with NoDisplay/OnlyShowIn must hide the system entry of the same id.
        for extra in ["NoDisplay=true", "OnlyShowIn=GNOME;", "NotShowIn=Hyprland;"] {
            let c = format!("[Desktop Entry]\nType=Application\nName=A\nExec=a\n{extra}\n");
            assert!(matches!(parse(&c, ""), Parsed::Hidden), "{extra}");
        }
        assert!(matches!(
            parse("[Desktop Entry]\nType=Link\nName=A\nURL=x\n", ""),
            Parsed::Hidden
        ));
    }

    #[test]
    fn most_specific_locale_wins_regardless_of_order() {
        let c = "[Desktop Entry]\nType=Application\nName=Base\nName[pt_BR]=Brasil\nName[pt]=Portugal\nExec=a\n";
        assert_eq!(entry(c, "pt_BR.UTF-8").name, "Brasil");
        assert_eq!(entry(c, "pt_PT.UTF-8").name, "Portugal");
        assert_eq!(entry(c, "en_US.UTF-8").name, "Base");
        let c = "[Desktop Entry]\nType=Application\nName=Base\nName[sr]=Cyr\nName[sr@latin]=Lat\nExec=a\n";
        assert_eq!(entry(c, "sr_RS.UTF-8@latin").name, "Lat");
        assert_eq!(entry(c, "sr_RS.UTF-8").name, "Cyr");
        // `Name[e]` is not a prefix match for `en_US`.
        let c = "[Desktop Entry]\nType=Application\nName=Base\nName[e]=Nope\nExec=a\n";
        assert_eq!(entry(c, "en_US.UTF-8").name, "Base");
    }

    #[test]
    fn exec_string_escapes_and_icon_code() {
        // Wine writes Windows paths with escaped backslashes.
        let c = "[Desktop Entry]\nType=Application\nName=W\nIcon=wine-app\nExec=wine C:\\\\\\\\x.lnk %i\n";
        let e = entry(c, "");
        // The shell then turns `C:\\x.lnk` into `C:\x.lnk`, as glib would.
        assert_eq!(expand_exec(&e), "wine C:\\\\x.lnk --icon 'wine-app'");
    }
}
