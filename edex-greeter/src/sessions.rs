//! Session entries from /usr/share/wayland-sessions (and xsessions, marked as X11).

use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    pub id: String,
    pub name: String,
    pub exec: Vec<String>,
    pub x11: bool,
}

fn parse_desktop(id: &str, text: &str, x11: bool) -> Option<Session> {
    let mut name = None;
    let mut exec = None;
    let mut in_entry = false;
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with('[') {
            in_entry = l == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        if let Some(v) = l.strip_prefix("Name=") {
            name.get_or_insert(v.trim().to_string());
        } else if let Some(v) = l.strip_prefix("Exec=") {
            exec = Some(v.trim().to_string());
        } else if l == "Hidden=true" || l == "NoDisplay=true" {
            return None;
        }
    }
    let mut cmd = split_exec(&exec?);
    if cmd.is_empty() {
        return None;
    }
    if x11 {
        // startx only treats its first argument as the client program when it is an
        // absolute path; `startx i3` would run ~/.xinitrc (or xterm) instead of i3.
        cmd = ["startx", "/usr/bin/env"]
            .into_iter()
            .map(String::from)
            .chain(cmd)
            .collect();
    }
    Some(Session {
        id: id.to_string(),
        name: name.unwrap_or_else(|| id.to_string()),
        exec: cmd,
        x11,
    })
}

/// Split a desktop-entry `Exec` value into arguments: double quotes group words, a
/// backslash escapes the next character, and field codes (`%f`, `%U`, ...) are dropped.
fn split_exec(exec: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut has_arg = false;
    let mut quoted = false;
    let mut chars = exec.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                has_arg = true;
            }
            '\\' => {
                if let Some(n) = chars.next() {
                    cur.push(n);
                    has_arg = true;
                }
            }
            // Anything but `%%` is a field code; no files or URLs are passed to a session.
            '%' if !quoted => {
                if chars.next() == Some('%') {
                    cur.push('%');
                    has_arg = true;
                }
            }
            c if c.is_whitespace() && !quoted => {
                if has_arg {
                    args.push(std::mem::take(&mut cur));
                    has_arg = false;
                }
            }
            c => {
                cur.push(c);
                has_arg = true;
            }
        }
    }
    if has_arg {
        args.push(cur);
    }
    args
}

pub fn scan(dirs: &[(PathBuf, bool)]) -> Vec<Session> {
    let mut out = Vec::new();
    for (dir, x11) in dirs {
        let Ok(rd) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut files: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "desktop"))
            .collect();
        files.sort();
        for f in files {
            let id = f
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();
            if out.iter().any(|s: &Session| s.id == id) {
                continue;
            }
            if let Ok(text) = std::fs::read_to_string(&f) {
                if let Some(s) = parse_desktop(&id, &text, *x11) {
                    out.push(s);
                }
            }
        }
    }
    out
}

pub fn default_dirs() -> Vec<(PathBuf, bool)> {
    vec![
        (PathBuf::from("/usr/share/wayland-sessions"), false),
        (PathBuf::from("/usr/local/share/wayland-sessions"), false),
        (PathBuf::from("/usr/share/xsessions"), true),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_session_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("edex-de.desktop"),
            "[Desktop Entry]\nName=eDEX-DE\nExec=edex-session\nType=Application\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("hidden.desktop"),
            "[Desktop Entry]\nName=Hidden\nExec=x\nHidden=true\n",
        )
        .unwrap();
        let s = scan(&[(dir.path().to_path_buf(), false)]);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].exec, vec!["edex-session"]);
        assert_eq!(s[0].name, "eDEX-DE");
    }

    #[test]
    fn x11_sessions_run_the_client_through_startx() {
        let s = parse_desktop("i3", "[Desktop Entry]\nName=i3\nExec=i3\n", true).unwrap();
        assert_eq!(s.exec, vec!["startx", "/usr/bin/env", "i3"]);
        assert!(s.x11);
    }

    #[test]
    fn exec_quotes_and_field_codes() {
        assert_eq!(
            split_exec(r#"sh -c "exec my-wm --flag"  %U"#),
            vec!["sh", "-c", "exec my-wm --flag"]
        );
        assert_eq!(
            split_exec(r#""/opt/My WM/bin/wm" "" 100%%"#),
            vec!["/opt/My WM/bin/wm", "", "100%"]
        );
        assert_eq!(split_exec(r#"a\ b c"#), vec!["a b", "c"]);
        assert!(split_exec("   ").is_empty());
    }
}
