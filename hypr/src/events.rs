//! `.socket2.sock` event stream parsing.

use std::{
    io::{BufRead, BufReader},
    os::unix::net::UnixStream,
    path::Path,
};

use anyhow::{Context, Result};

#[derive(Clone, Debug, PartialEq)]
pub enum HyprEvent {
    Workspace {
        id: Option<i32>,
        name: String,
    },
    FocusedMonitor {
        monitor: String,
        workspace: String,
    },
    ActiveWindow {
        class: String,
        title: String,
    },
    /// `activewindowv2`: address of the focused window (empty when none).
    ActiveWindowAddress(String),
    /// `minimized>>ADDRESS,1|0`: a window asked to be minimized (its own button) or restored.
    /// Hyprland itself does nothing with the request; the shell parks the window.
    Minimized {
        address: String,
        minimized: bool,
    },
    FloatingMode {
        address: String,
        floating: bool,
    },
    Fullscreen(bool),
    MonitorAdded(String),
    MonitorRemoved(String),
    CreateWorkspace {
        id: Option<i32>,
        name: String,
    },
    DestroyWorkspace {
        id: Option<i32>,
        name: String,
    },
    MoveWorkspace {
        name: String,
        monitor: String,
    },
    RenameWorkspace {
        id: i32,
        name: String,
    },
    ActiveLayout {
        keyboard: String,
        layout: String,
    },
    OpenWindow {
        address: String,
        workspace: String,
        class: String,
        title: String,
    },
    CloseWindow(String),
    MoveWindow {
        address: String,
        workspace: String,
    },
    OpenLayer(String),
    CloseLayer(String),
    Submap(String),
    Urgent(String),
    WindowTitle {
        address: String,
        title: Option<String>,
    },
    ConfigReloaded,
    Screencast {
        active: bool,
        owner: String,
    },
    Bell(Option<String>),
    Other {
        name: String,
        data: String,
    },
}

/// Parse one `EVENT>>DATA` line.
pub fn parse_line(line: &str) -> Option<HyprEvent> {
    let (name, data) = line.trim_end_matches(['\n', '\r']).split_once(">>")?;
    let fields = |n: usize| -> Vec<String> { data.splitn(n, ',').map(|s| s.to_string()).collect() };
    let ev = match name {
        "workspacev2" => {
            let f = fields(2);
            HyprEvent::Workspace {
                id: f.first().and_then(|s| s.parse().ok()),
                name: f.get(1).cloned().unwrap_or_default(),
            }
        }
        "workspace" => HyprEvent::Workspace {
            id: None,
            name: data.to_string(),
        },
        "focusedmon" => {
            let f = fields(2);
            HyprEvent::FocusedMonitor {
                monitor: f.first().cloned().unwrap_or_default(),
                workspace: f.get(1).cloned().unwrap_or_default(),
            }
        }
        "activewindow" => {
            let f = fields(2);
            HyprEvent::ActiveWindow {
                class: f.first().cloned().unwrap_or_default(),
                title: f.get(1).cloned().unwrap_or_default(),
            }
        }
        "activewindowv2" => HyprEvent::ActiveWindowAddress(data.trim().to_string()),
        "changefloatingmode" => {
            let f = fields(2);
            HyprEvent::FloatingMode {
                address: f.first().cloned().unwrap_or_default(),
                floating: f.get(1).is_some_and(|s| s == "1"),
            }
        }
        "fullscreen" => HyprEvent::Fullscreen(data == "1"),
        "monitoradded" => HyprEvent::MonitorAdded(data.to_string()),
        "monitorremoved" => HyprEvent::MonitorRemoved(data.to_string()),
        "createworkspacev2" => {
            let f = fields(2);
            HyprEvent::CreateWorkspace {
                id: f.first().and_then(|s| s.parse().ok()),
                name: f.get(1).cloned().unwrap_or_default(),
            }
        }
        "createworkspace" => HyprEvent::CreateWorkspace {
            id: None,
            name: data.to_string(),
        },
        "destroyworkspacev2" => {
            let f = fields(2);
            HyprEvent::DestroyWorkspace {
                id: f.first().and_then(|s| s.parse().ok()),
                name: f.get(1).cloned().unwrap_or_default(),
            }
        }
        "destroyworkspace" => HyprEvent::DestroyWorkspace {
            id: None,
            name: data.to_string(),
        },
        // `WORKSPACENAME,MONNAME`: a workspace name may contain commas, a monitor name not.
        "moveworkspace" => {
            let (name, monitor) = data.rsplit_once(',').unwrap_or((data, ""));
            HyprEvent::MoveWorkspace {
                name: name.to_string(),
                monitor: monitor.to_string(),
            }
        }
        "renameworkspace" => {
            let f = fields(2);
            HyprEvent::RenameWorkspace {
                id: f.first().and_then(|s| s.parse().ok()).unwrap_or(0),
                name: f.get(1).cloned().unwrap_or_default(),
            }
        }
        "activelayout" => {
            let f = fields(2);
            HyprEvent::ActiveLayout {
                keyboard: f.first().cloned().unwrap_or_default(),
                layout: f.get(1).cloned().unwrap_or_default(),
            }
        }
        "openwindow" => {
            let f = fields(4);
            HyprEvent::OpenWindow {
                address: f.first().cloned().unwrap_or_default(),
                workspace: f.get(1).cloned().unwrap_or_default(),
                class: f.get(2).cloned().unwrap_or_default(),
                title: f.get(3).cloned().unwrap_or_default(),
            }
        }
        "closewindow" => HyprEvent::CloseWindow(data.to_string()),
        "movewindow" => {
            let f = fields(2);
            HyprEvent::MoveWindow {
                address: f.first().cloned().unwrap_or_default(),
                workspace: f.get(1).cloned().unwrap_or_default(),
            }
        }
        "openlayer" => HyprEvent::OpenLayer(data.to_string()),
        "closelayer" => HyprEvent::CloseLayer(data.to_string()),
        "submap" => HyprEvent::Submap(data.to_string()),
        "urgent" => HyprEvent::Urgent(data.to_string()),
        "windowtitlev2" => {
            let f = fields(2);
            HyprEvent::WindowTitle {
                address: f.first().cloned().unwrap_or_default(),
                title: f.get(1).cloned(),
            }
        }
        "windowtitle" => HyprEvent::WindowTitle {
            address: data.to_string(),
            title: None,
        },
        "configreloaded" => HyprEvent::ConfigReloaded,
        "minimized" => {
            let f = fields(2);
            let address = f.first().cloned().unwrap_or_default();
            HyprEvent::Minimized {
                address: if address.starts_with("0x") {
                    address
                } else {
                    format!("0x{address}")
                },
                minimized: f.get(1).map(|s| s == "1").unwrap_or(true),
            }
        }
        "screencast" => {
            let f = fields(2);
            HyprEvent::Screencast {
                active: f.first().map(|s| s == "1").unwrap_or(false),
                owner: f.get(1).cloned().unwrap_or_default(),
            }
        }
        "bell" => HyprEvent::Bell(if data.is_empty() {
            None
        } else {
            Some(data.to_string())
        }),
        // v2 variants we do not need separately are folded into their v1 handling above.
        "workspacev1" | "focusedmonv2" | "monitoraddedv2" | "monitorremovedv2"
        | "moveworkspacev2" | "movewindowv2" | "activespecial" | "activespecialv2" | "pin"
        | "screencastv2" | "kill" | "togglegroup" | "moveintogroup" | "moveoutofgroup"
        | "ignoregrouplock" | "lockgroups" => {
            return None;
        }
        other => HyprEvent::Other {
            name: other.to_string(),
            data: data.to_string(),
        },
    };
    Some(ev)
}

/// Buffered reader over the event socket.
pub struct EventStream {
    reader: BufReader<UnixStream>,
    /// Bytes of a line whose end has not arrived yet (the socket is non-blocking, so a read
    /// can stop in the middle of an event).
    pending: Vec<u8>,
}

impl EventStream {
    pub fn connect(instance_dir: &Path) -> Result<Self> {
        let path = instance_dir.join(".socket2.sock");
        let stream = UnixStream::connect(&path)
            .with_context(|| format!("connecting to {}", path.display()))?;
        stream.set_nonblocking(true)?;
        Ok(Self {
            reader: BufReader::new(stream),
            pending: Vec::new(),
        })
    }

    /// The underlying stream (for registering with calloop).
    pub fn stream(&self) -> &UnixStream {
        self.reader.get_ref()
    }

    /// Read every complete line currently available. Returns `Ok(false)` on EOF.
    pub fn drain(&mut self, out: &mut Vec<HyprEvent>) -> Result<bool> {
        drain_lines(&mut self.reader, &mut self.pending, out)
    }
}

/// Parse every complete line `reader` has ready; a trailing partial line stays in `pending`
/// until the rest of it arrives. Returns `Ok(false)` on EOF.
fn drain_lines(
    reader: &mut impl BufRead,
    pending: &mut Vec<u8>,
    out: &mut Vec<HyprEvent>,
) -> Result<bool> {
    loop {
        match reader.read_until(b'\n', pending) {
            Ok(0) => {
                if !pending.is_empty() {
                    flush_line(pending, out);
                }
                return Ok(false);
            }
            // Without a newline the line is incomplete: keep it (EOF flushes it next round).
            Ok(_) if pending.last() != Some(&b'\n') => {}
            Ok(_) => flush_line(pending, out),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.into()),
        }
    }
}

fn flush_line(pending: &mut Vec<u8>, out: &mut Vec<HyprEvent>) {
    // Titles are not guaranteed to be valid UTF-8; never drop the whole event for that.
    if let Some(ev) = parse_line(&String::from_utf8_lossy(pending)) {
        out.push(ev);
    }
    pending.clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_events() {
        assert_eq!(
            parse_line("workspacev2>>3,three\n"),
            Some(HyprEvent::Workspace {
                id: Some(3),
                name: "three".into()
            })
        );
        assert_eq!(
            parse_line("activewindow>>kitty,~ — fish"),
            Some(HyprEvent::ActiveWindow {
                class: "kitty".into(),
                title: "~ — fish".into()
            })
        );
        assert_eq!(
            parse_line("openwindow>>5f0a,2,firefox,Mozilla, Firefox"),
            Some(HyprEvent::OpenWindow {
                address: "5f0a".into(),
                workspace: "2".into(),
                class: "firefox".into(),
                title: "Mozilla, Firefox".into()
            })
        );
        assert_eq!(
            parse_line("configreloaded>>"),
            Some(HyprEvent::ConfigReloaded)
        );
        assert_eq!(
            parse_line("activelayout>>at-translated-set-2-keyboard,English (US)"),
            Some(HyprEvent::ActiveLayout {
                keyboard: "at-translated-set-2-keyboard".into(),
                layout: "English (US)".into()
            })
        );
        assert_eq!(parse_line("garbage"), None);
        assert_eq!(
            parse_line("activewindowv2>>5f0a"),
            Some(HyprEvent::ActiveWindowAddress("5f0a".into()))
        );
        assert_eq!(
            parse_line("changefloatingmode>>5f0a,1"),
            Some(HyprEvent::FloatingMode {
                address: "5f0a".into(),
                floating: true
            })
        );
        assert_eq!(
            parse_line("moveworkspace>>web, mail,HDMI-A-1"),
            Some(HyprEvent::MoveWorkspace {
                name: "web, mail".into(),
                monitor: "HDMI-A-1".into()
            })
        );
    }

    /// Hands out its chunks one per read, then `WouldBlock` (a non-blocking socket).
    struct Chunks(std::collections::VecDeque<Vec<u8>>, bool);

    impl std::io::Read for Chunks {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            match self.0.pop_front() {
                Some(c) => {
                    buf[..c.len()].copy_from_slice(&c);
                    Ok(c.len())
                }
                None if self.1 => Ok(0),
                None => Err(std::io::ErrorKind::WouldBlock.into()),
            }
        }
    }

    #[test]
    fn an_event_split_across_reads_is_not_lost() {
        let mut reader = BufReader::new(Chunks(
            [&b"workspacev2>>3,three\nopenwindow>>5f0a,2,fire"[..]]
                .iter()
                .map(|c| c.to_vec())
                .collect(),
            false,
        ));
        let mut pending = Vec::new();
        let mut out = Vec::new();
        assert!(drain_lines(&mut reader, &mut pending, &mut out).unwrap());
        assert_eq!(out.len(), 1);
        reader
            .get_mut()
            .0
            .push_back(b"fox,Mozilla Firefox\n".to_vec());
        assert!(drain_lines(&mut reader, &mut pending, &mut out).unwrap());
        assert_eq!(
            out[1],
            HyprEvent::OpenWindow {
                address: "5f0a".into(),
                workspace: "2".into(),
                class: "firefox".into(),
                title: "Mozilla Firefox".into()
            }
        );
        // Invalid UTF-8 in a title still yields the event; EOF is reported.
        reader
            .get_mut()
            .0
            .push_back(b"windowtitlev2>>5f0a,caf\xe9\n".to_vec());
        reader.get_mut().1 = true;
        assert!(!drain_lines(&mut reader, &mut pending, &mut out).unwrap());
        assert!(
            matches!(&out[2], HyprEvent::WindowTitle { title: Some(t), .. } if t.starts_with("caf"))
        );
    }
}
