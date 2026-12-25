//! Request/response schema.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Target {
    Launcher,
    Settings,
    Privacy,
    Notifications,
    Power,
    /// Desktop mode: left sidebar.
    #[serde(rename = "sidebar-left")]
    SidebarLeft,
    /// Desktop mode: right sidebar.
    #[serde(rename = "sidebar-right")]
    SidebarRight,
    /// Desktop mode: drop-down terminal.
    Terminal,
    Cheatsheet,
    Overview,
    Gallery,
    /// The full Aetheris app (threads, chat, live activity).
    #[serde(rename = "aetheris")]
    Aetheris,
    /// The full eDEX Link (phone) app.
    #[serde(rename = "link")]
    Link,
}

impl std::str::FromStr for Target {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_ascii_lowercase().as_str() {
            "launcher" => Ok(Target::Launcher),
            "settings" => Ok(Target::Settings),
            "privacy" => Ok(Target::Privacy),
            "notifications" => Ok(Target::Notifications),
            "power" => Ok(Target::Power),
            "sidebar-left" | "left" => Ok(Target::SidebarLeft),
            "sidebar-right" | "right" => Ok(Target::SidebarRight),
            "terminal" => Ok(Target::Terminal),
            "cheatsheet" | "keys" => Ok(Target::Cheatsheet),
            "overview" => Ok(Target::Overview),
            "gallery" | "looks" => Ok(Target::Gallery),
            "aetheris" | "aetheris-app" => Ok(Target::Aetheris),
            "link" | "phone" => Ok(Target::Link),
            other => Err(format!(
                "unknown target `{other}` (launcher|settings|privacy|notifications|power|sidebar-left|sidebar-right|terminal|cheatsheet|overview|gallery|aetheris|link)"
            )),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "kebab-case")]
pub enum Request {
    Ping,
    Toggle {
        target: Target,
    },
    Show {
        target: Target,
    },
    Hide {
        target: Target,
    },
    /// Focus the terminal or filesystem panel of the shell.
    Focus {
        target: String,
    },
    /// `op`: "volume" with `delta` or `set`, "mute", "mic-mute".
    Audio {
        op: String,
        #[serde(default)]
        delta: Option<i32>,
        #[serde(default)]
        set: Option<u32>,
    },
    Brightness {
        delta: i32,
    },
    Theme {
        name: String,
    },
    Reload,
    State,
    ScreenshotScene,
    /// Show an OSD/toast from scripts.
    Notify {
        summary: String,
        #[serde(default)]
        body: String,
    },
    /// Open ranger in a new terminal tab, in `path` or the file panel's directory.
    Files {
        #[serde(default)]
        path: Option<String>,
    },
    /// Run the eDEX-OS installer or another shell-integrated action.
    Action {
        name: String,
    },
    /// List the look presets (no name) or switch to one live.
    Preset {
        #[serde(default)]
        name: Option<String>,
    },
    Quit,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
}

impl Response {
    pub fn ok() -> Self {
        Self {
            ok: true,
            error: None,
            data: None,
        }
    }

    pub fn with_data(data: serde_json::Value) -> Self {
        Self {
            ok: true,
            error: None,
            data: Some(data),
        }
    }

    pub fn err(msg: impl Into<String>) -> Self {
        Self {
            ok: false,
            error: Some(msg.into()),
            data: None,
        }
    }
}

/// `edex-de ipc help`: every command `parse_args` accepts. Each indented line starts with the
/// command word (a test keeps this list and the parser in step).
pub const USAGE: &str = "\
usage: edex-de ipc <command> [args]

commands:
  ping                               version and uptime
  toggle <target>                    open or close an overlay
  show <target>                      open an overlay
  hide <target>                      close it if it is open
  focus terminal|filesystem          focus a shell panel
  audio volume +N|-N|N               change or set the volume (max 150)
  audio mute|mic-mute                toggle output / microphone mute
  brightness +N|-N                   change the screen brightness
  theme <name>                       switch and save the theme
  preset [id]                        list the look presets, or switch to one
  notify <summary> [body…]           show a local notification
  files [path]                       open ranger in a new terminal tab
  action <name>                      run a shell action (lock, new-tab, install, keyboard, …)
  state                              JSON snapshot of the shell
  screenshot-scene                   rects and visible text of the primary canvas
  reload                             re-read the config, regenerate the Hyprland files
  quit                               exit the shell
  help                               this text

targets: launcher settings privacy notifications power sidebar-left sidebar-right terminal
         cheatsheet overview gallery aetheris link

Replies are one JSON object on stdout ({\"ok\":true,…} or {\"ok\":false,\"error\":…}).
Exit status: 0 ok, 1 the shell refused the request, 2 bad arguments, 3 the shell is not running.";

/// Parse a command line such as `toggle launcher` or `audio volume +5` into a request.
pub fn parse_args(args: &[String]) -> Result<Request, String> {
    let mut it = args.iter().map(String::as_str);
    let cmd = it.next().ok_or("missing command")?;
    let arg = |it: &mut dyn Iterator<Item = &str>, name: &str| -> Result<String, String> {
        it.next()
            .map(|s| s.to_string())
            .ok_or_else(|| format!("missing {name}"))
    };
    let request = match cmd {
        "ping" => Request::Ping,
        "toggle" => Request::Toggle {
            target: arg(&mut it, "target")?.parse()?,
        },
        "show" => Request::Show {
            target: arg(&mut it, "target")?.parse()?,
        },
        "hide" => Request::Hide {
            target: arg(&mut it, "target")?.parse()?,
        },
        "focus" => Request::Focus {
            target: arg(&mut it, "target")?,
        },
        "audio" => {
            let op = arg(&mut it, "op")?;
            let value = it.next();
            match op.as_str() {
                "volume" => {
                    let v = value.ok_or("missing volume delta (+5/-5) or value")?;
                    if let Some(rest) = v.strip_prefix('+') {
                        Request::Audio {
                            op,
                            delta: Some(rest.parse().map_err(|_| "bad delta")?),
                            set: None,
                        }
                    } else if v.starts_with('-') {
                        Request::Audio {
                            op,
                            delta: Some(v.parse().map_err(|_| "bad delta")?),
                            set: None,
                        }
                    } else {
                        Request::Audio {
                            op,
                            delta: None,
                            set: Some(v.parse().map_err(|_| "bad value")?),
                        }
                    }
                }
                "mute" | "mic-mute" if value.is_none() => Request::Audio {
                    op,
                    delta: None,
                    set: None,
                },
                "mute" | "mic-mute" => {
                    return Err(format!(
                        "unexpected extra argument `{}`",
                        value.unwrap_or("")
                    ))
                }
                other => return Err(format!("unknown audio op `{other}`")),
            }
        }
        "brightness" => {
            let v = arg(&mut it, "delta")?;
            Request::Brightness {
                delta: v.trim_start_matches('+').parse().map_err(|_| "bad delta")?,
            }
        }
        "theme" => Request::Theme {
            name: arg(&mut it, "name")?,
        },
        "reload" => Request::Reload,
        "state" => Request::State,
        "screenshot-scene" => Request::ScreenshotScene,
        "notify" => {
            let summary = arg(&mut it, "summary")?;
            let body = it.by_ref().collect::<Vec<_>>().join(" ");
            Request::Notify { summary, body }
        }
        "files" => Request::Files {
            path: {
                let p = it.by_ref().collect::<Vec<_>>().join(" ");
                (!p.is_empty()).then_some(p)
            },
        },
        "action" => Request::Action {
            name: arg(&mut it, "name")?,
        },
        "preset" => Request::Preset {
            name: it.next().map(|s| s.to_string()),
        },
        "quit" => Request::Quit,
        other => return Err(format!("unknown command `{other}`")),
    };
    // `show settings extra` must not silently act as `show settings`.
    if let Some(extra) = it.next() {
        return Err(format!("unexpected extra argument `{extra}`"));
    }
    Ok(request)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cli_and_roundtrips_json() {
        let r = parse_args(&["audio".into(), "volume".into(), "+5".into()]).unwrap();
        assert_eq!(
            r,
            Request::Audio {
                op: "volume".into(),
                delta: Some(5),
                set: None
            }
        );
        let r = parse_args(&["toggle".into(), "launcher".into()]).unwrap();
        let json = serde_json::to_string(&r).unwrap();
        assert_eq!(json, r#"{"cmd":"toggle","target":"launcher"}"#);
        let back: Request = serde_json::from_str(&json).unwrap();
        assert!(parse_args(&[]).is_err());
        assert_eq!(back, r);
        assert!(parse_args(&["toggle".into(), "nope".into()]).is_err());
        assert_eq!(
            parse_args(&["brightness".into(), "-10".into()]).unwrap(),
            Request::Brightness { delta: -10 }
        );
    }

    #[test]
    fn usage_lists_exactly_the_parsed_commands() {
        let listed: Vec<&str> = USAGE
            .lines()
            .filter(|l| l.starts_with("  ") && !l.starts_with("   "))
            .filter_map(|l| l.split_whitespace().next())
            .collect();
        assert!(listed.len() > 15, "{listed:?}");
        for cmd in &listed {
            if *cmd == "help" {
                continue; // handled by the CLI before parsing
            }
            let err = parse_args(&[cmd.to_string()]).err().unwrap_or_default();
            assert!(!err.starts_with("unknown command"), "{cmd}: {err}");
        }
        for target in USAGE
            .split("targets:")
            .nth(1)
            .unwrap()
            .split("\n\n")
            .next()
            .unwrap()
            .split_whitespace()
        {
            assert!(target.parse::<Target>().is_ok(), "{target}");
        }
    }

    #[test]
    fn trailing_words_are_rejected() {
        let p = |s: &str| parse_args(&s.split_whitespace().map(String::from).collect::<Vec<_>>());
        for bad in [
            "show settings extra",
            "ping now",
            "toggle launcher x",
            "audio volume +5 6",
            "audio mute now",
            "brightness +5 x",
            "preset modern extra",
            "quit please",
        ] {
            assert!(
                p(bad).unwrap_err().contains("unexpected extra argument"),
                "{bad}"
            );
        }
        // Free-text commands still take the rest of the line.
        assert_eq!(
            p("notify hi there you").unwrap(),
            Request::Notify {
                summary: "hi".into(),
                body: "there you".into()
            }
        );
        assert_eq!(
            p("files /a b").unwrap(),
            Request::Files {
                path: Some("/a b".into())
            }
        );
        assert!(p("audio mute").is_ok() && p("preset").is_ok());
    }
}
