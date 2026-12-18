//! Clipboard history from `cliphist` for the `;` provider.
//!
//! `cliphist list` prints `<id>\t<preview>` per entry, newest first; binary entries have a
//! preview like `[[ binary data 12 KiB png 640x480 ]]`. Loading runs on a background thread so
//! the launcher never waits for the subprocess.

use std::{
    process::{Command, Stdio},
    sync::{Arc, Mutex},
};

/// Most entries listed.
pub const MAX_ENTRIES: usize = 300;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipEntry {
    /// cliphist id (digits only).
    pub id: String,
    /// One-line preview; `[image] png 640x480` for binary entries.
    pub preview: String,
    pub binary: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ClipStatus {
    /// Not loaded yet.
    #[default]
    Idle,
    Loading,
    Ready,
    /// `cliphist` is not installed.
    Unavailable,
    Failed(String),
}

#[derive(Clone, Debug, Default)]
pub struct ClipState {
    pub status: ClipStatus,
    pub entries: Vec<ClipEntry>,
}

/// Parse `cliphist list` output.
pub fn parse_list(output: &str) -> Vec<ClipEntry> {
    output
        .lines()
        .filter_map(|line| {
            let (id, preview) = line.split_once('\t')?;
            let id = id.trim();
            if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let p = preview.trim();
            if let Some(inner) = p
                .strip_prefix("[[ binary data")
                .and_then(|s| s.strip_suffix("]]"))
            {
                // " 12 KiB png 640x480 " -> "png 640x480"
                let words: Vec<&str> = inner.split_whitespace().collect();
                let desc = if words.len() > 2 {
                    words[2..].join(" ")
                } else {
                    String::new()
                };
                let preview = if desc.is_empty() {
                    "[image]".to_string()
                } else {
                    format!("[image] {desc}")
                };
                return Some(ClipEntry {
                    id: id.to_string(),
                    preview,
                    binary: true,
                });
            }
            let preview: String = p
                .chars()
                .map(|c| if c.is_control() { ' ' } else { c })
                .take(200)
                .collect();
            if preview.trim().is_empty() {
                return None;
            }
            Some(ClipEntry {
                id: id.to_string(),
                preview,
                binary: false,
            })
        })
        .take(MAX_ENTRIES)
        .collect()
}

/// Shell command that puts entry `id` back on the clipboard.
pub fn restore_command(id: &str) -> Option<String> {
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
        .then(|| format!("cliphist decode {id} | wl-copy"))
}

/// Shared, background-loaded clipboard history.
#[derive(Clone, Default)]
pub struct ClipboardHistory {
    state: Arc<Mutex<ClipState>>,
}

impl ClipboardHistory {
    pub fn snapshot(&self) -> ClipState {
        self.state.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// Reload in the background; `notify` runs when the result is in.
    pub fn refresh(&self, notify: Arc<dyn Fn() + Send + Sync>) {
        if !crate::desktop::executable_exists("cliphist") {
            if let Ok(mut s) = self.state.lock() {
                s.status = ClipStatus::Unavailable;
                s.entries.clear();
            }
            return;
        }
        if let Ok(mut s) = self.state.lock() {
            if s.status == ClipStatus::Loading {
                return;
            }
            s.status = ClipStatus::Loading;
        }
        let state = self.state.clone();
        std::thread::Builder::new()
            .name("cliphist".into())
            .spawn(move || {
                let result = Command::new("cliphist")
                    .arg("list")
                    .stdin(Stdio::null())
                    .stderr(Stdio::null())
                    .output();
                if let Ok(mut s) = state.lock() {
                    match result {
                        Ok(out) if out.status.success() => {
                            s.entries = parse_list(&String::from_utf8_lossy(&out.stdout));
                            s.status = ClipStatus::Ready;
                        }
                        Ok(out) => {
                            s.entries.clear();
                            s.status =
                                ClipStatus::Failed(format!("cliphist exited {}", out.status));
                        }
                        Err(e) => {
                            s.entries.clear();
                            s.status = ClipStatus::Failed(e.to_string());
                        }
                    }
                }
                notify();
            })
            .ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_text_and_binary_entries() {
        let out = "12\thello world\n11\t[[ binary data 52 KiB png 640x480 ]]\nbad line\nx\tno\n9\t  \n8\tmulti\u{7}ctl\n";
        let e = parse_list(out);
        assert_eq!(e.len(), 3);
        assert_eq!(e[0].id, "12");
        assert_eq!(e[0].preview, "hello world");
        assert!(!e[0].binary);
        assert_eq!(e[1].preview, "[image] png 640x480");
        assert!(e[1].binary);
        assert_eq!(e[2].preview, "multi ctl");
    }

    #[test]
    fn restore_command_only_takes_numeric_ids() {
        assert_eq!(
            restore_command("42").as_deref(),
            Some("cliphist decode 42 | wl-copy")
        );
        assert!(restore_command("1; rm -rf ~").is_none());
        assert!(restore_command("").is_none());
    }
}
