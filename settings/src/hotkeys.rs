//! Editable shortcuts: user key bindings (Hyprland level, written into generated.lua), the
//! eDEX shell's own shortcuts (terminal tabs, copy/paste, …) and the theme pair that
//! SUPER+Left Alt switches between.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// One user shortcut: a new binding or an override of a default one.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HotkeyBind {
    /// "SUPER+S", "SUPER+SHIFT+Return", "Print", …
    pub keys: String,
    /// An action id from [`ACTIONS`], "run" (command) or "macro" (steps).
    pub action: String,
    /// Shell command for "run".
    pub command: String,
    /// Macro steps, run in order: `run:<command>`, `edex:<ipc action or toggle>`,
    /// `wait:<ms>`.
    pub steps: Vec<String>,
    /// Shown in the cheatsheet and the Hotkeys tab.
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hotkeys {
    pub binds: Vec<HotkeyBind>,
    /// Default bindings switched off ("SUPER+V", …).
    pub disabled: Vec<String>,
    /// The two look presets SUPER+Left Alt switches between.
    pub theme_pair: Vec<String>,
    /// eDEX shell shortcuts: action id ([`SHELL_ACTIONS`]) → keys ("CTRL+SHIFT+C").
    pub shell: BTreeMap<String, String>,
}

impl Default for Hotkeys {
    fn default() -> Self {
        Self {
            binds: Vec::new(),
            disabled: Vec::new(),
            theme_pair: vec!["classic".into(), "hybrid".into()],
            shell: BTreeMap::new(),
        }
    }
}

/// Actions a shortcut can run: (id, label, Lua dispatcher expression).
pub const ACTIONS: &[(&str, &str, &str)] = &[
    ("settings", "Open Settings", "ipc(\"toggle settings\")"),
    (
        "privacy",
        "Open the Privacy panel",
        "ipc(\"toggle privacy\")",
    ),
    (
        "notifications",
        "Open Notifications",
        "ipc(\"toggle notifications\")",
    ),
    ("launcher", "Open the launcher", "ipc(\"toggle launcher\")"),
    (
        "aetheris",
        "Open the Aetheris panel",
        "ipc(\"toggle sidebar-left\")",
    ),
    (
        "aetheris-app",
        "Open the Aetheris app",
        "ipc(\"toggle aetheris\")",
    ),
    ("overview", "Workspace overview", "ipc(\"toggle overview\")"),
    (
        "cheatsheet",
        "Keybinding cheatsheet",
        "ipc(\"toggle cheatsheet\")",
    ),
    ("power", "Power menu", "ipc(\"toggle power\")"),
    (
        "theme-pair",
        "Switch between the two themes",
        "ipc(\"action theme-pair\")",
    ),
    (
        "next-preset",
        "Next look preset",
        "ipc(\"action next-preset\")",
    ),
    (
        "clipboard",
        "Clipboard history",
        "ipc(\"action clipboard\")",
    ),
    (
        "record",
        "Start/stop screen recording",
        "ipc(\"action record\")",
    ),
    (
        "exclusive",
        "Exclusive fullscreen on/off",
        "ipc(\"action exclusive\")",
    ),
    (
        "terminal",
        "Focus the eDEX terminal",
        "ipc(\"focus terminal\")",
    ),
    ("lock", "Lock the screen", "ipc(\"action lock\")"),
    ("close-window", "Close window", "hl.dsp.window.close()"),
    (
        "fullscreen",
        "Fullscreen window",
        "hl.dsp.window.fullscreen({ action = \"toggle\", mode = \"fullscreen\" })",
    ),
    (
        "maximize",
        "Maximize window",
        "hl.dsp.window.fullscreen({ action = \"toggle\", mode = \"maximized\" })",
    ),
    (
        "float",
        "Float / tile window",
        "hl.dsp.window.float({ action = \"toggle\" })",
    ),
    ("run", "Run a command", ""),
    ("macro", "Macro (several steps)", ""),
];

/// eDEX's own shortcuts (handled by the shell, not Hyprland): (id, label, default keys).
pub const SHELL_ACTIONS: &[(&str, &str, &str)] = &[
    ("new-tab", "New terminal tab", "CTRL+SHIFT+T"),
    ("close-tab", "Close terminal tab", "CTRL+SHIFT+W"),
    ("copy", "Copy (terminal selection)", "CTRL+SHIFT+C"),
    ("paste", "Paste", "CTRL+SHIFT+V"),
    (
        "switch-panel",
        "Switch between terminal and file panel",
        "CTRL+SHIFT+F",
    ),
    (
        "keyboard",
        "Show/hide the on-screen keyboard",
        "CTRL+SHIFT+K",
    ),
    ("next-tab", "Next terminal tab", "CTRL+Tab"),
    ("prev-tab", "Previous terminal tab", "CTRL+SHIFT+Tab"),
];

impl Hotkeys {
    /// Keys for a shell action (configured or default).
    pub fn shell_keys(&self, id: &str) -> String {
        self.shell.get(id).cloned().unwrap_or_else(|| {
            SHELL_ACTIONS
                .iter()
                .find(|(a, _, _)| *a == id)
                .map(|(_, _, k)| k.to_string())
                .unwrap_or_default()
        })
    }

    /// The shell action bound to `combo` (normalised), if any. Key names compare without case:
    /// a typed "ctrl+shift+tab" or "ctrl+return" must match the keysyms "Tab" and "Return".
    pub fn shell_action_for(&self, combo: &str) -> Option<&'static str> {
        let combo = normalize(combo);
        SHELL_ACTIONS
            .iter()
            .map(|(id, _, _)| *id)
            .find(|id| normalize(&self.shell_keys(id)).eq_ignore_ascii_case(&combo))
    }
}

/// "super + shift+s" → "SUPER+SHIFT+S" (modifiers upper case and ordered, the key as typed).
pub fn normalize(keys: &str) -> String {
    let parts: Vec<String> = keys
        .split('+')
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect();
    let Some((key, mods)) = parts.split_last() else {
        return String::new();
    };
    let order = ["SUPER", "CTRL", "ALT", "SHIFT"];
    let mut ms: Vec<String> = mods
        .iter()
        .map(|m| {
            let u = m.to_ascii_uppercase();
            match u.as_str() {
                "WIN" | "MOD" | "LOGO" | "META" | "MOD4" => "SUPER".to_string(),
                "CONTROL" => "CTRL".to_string(),
                _ => u,
            }
        })
        .collect();
    ms.sort_by_key(|m| order.iter().position(|o| o == m).unwrap_or(9));
    ms.dedup();
    let fkey = key.len() > 1
        && key[..1].eq_ignore_ascii_case("f")
        && key[1..].chars().all(|c| c.is_ascii_digit());
    let key = if key.chars().count() == 1 || fkey {
        key.to_ascii_uppercase()
    } else {
        key.clone()
    };
    ms.push(key);
    ms.join("+")
}

/// "SUPER+SHIFT+S" → Hyprland's "SUPER + SHIFT + S".
pub fn hypr_keys(keys: &str) -> String {
    normalize(keys).replace('+', " + ")
}

use crate::hypr_export::lua_str;

/// The generated.lua section for the user's shortcuts.
pub fn render_lua(h: &Hotkeys) -> String {
    let mut out = String::new();
    if h.binds.is_empty() && h.disabled.is_empty() {
        return out;
    }
    out.push_str("\n-- Shortcuts from Settings → Hotkeys.\n");
    out.push_str(
        "local ipc = function(args) return hl.dsp.exec_cmd(\"edex-de ipc \" .. args) end\n",
    );
    for k in &h.disabled {
        out.push_str(&format!("pcall(hl.unbind, {})\n", lua_str(&hypr_keys(k))));
    }
    for (i, b) in h.binds.iter().enumerate() {
        if normalize(&b.keys).is_empty() {
            continue;
        }
        let expr = match b.action.as_str() {
            "run" if !b.command.trim().is_empty() => {
                format!("hl.dsp.exec_cmd({})", lua_str(b.command.trim()))
            }
            "macro" if !b.steps.is_empty() => format!("ipc(\"action macro:{i}\")"),
            id => match ACTIONS.iter().find(|(a, _, e)| *a == id && !e.is_empty()) {
                Some((_, _, e)) => e.to_string(),
                None => continue,
            },
        };
        let desc = if b.description.trim().is_empty() {
            action_label(&b.action, &b.command)
        } else {
            b.description.trim().to_string()
        };
        let keys = lua_str(&hypr_keys(&b.keys));
        out.push_str(&format!("pcall(hl.unbind, {keys})\n"));
        out.push_str(&format!(
            "hl.bind({keys}, {expr}, {{ description = {} }})\n",
            lua_str(&desc)
        ));
    }
    out
}

/// Human label of an action.
pub fn action_label(action: &str, command: &str) -> String {
    match action {
        "run" => format!("Run: {command}"),
        "macro" => "Macro".to_string(),
        id => ACTIONS
            .iter()
            .find(|(a, _, _)| *a == id)
            .map(|(_, l, _)| l.to_string())
            .unwrap_or_else(|| id.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes() {
        assert_eq!(normalize("super + shift+s"), "SUPER+SHIFT+S");
        assert_eq!(normalize("shift+super+Return"), "SUPER+SHIFT+Return");
        assert_eq!(normalize("ctrl+shift+c"), "CTRL+SHIFT+C");
        assert_eq!(normalize("super+f9"), "SUPER+F9");
        assert_eq!(hypr_keys("super+alt_l"), "SUPER + alt_l");
    }

    #[test]
    fn renders_overrides_and_macros() {
        let h = Hotkeys {
            binds: vec![
                HotkeyBind {
                    keys: "SUPER+S".into(),
                    action: "settings".into(),
                    ..Default::default()
                },
                HotkeyBind {
                    keys: "SUPER+F9".into(),
                    action: "run".into(),
                    command: "kitty -e htop".into(),
                    ..Default::default()
                },
                HotkeyBind {
                    keys: "SUPER+F10".into(),
                    action: "macro".into(),
                    steps: vec!["edex:toggle settings".into(), "wait:200".into()],
                    ..Default::default()
                },
            ],
            disabled: vec!["SUPER+V".into()],
            ..Default::default()
        };
        let lua = render_lua(&h);
        assert!(lua.contains("pcall(hl.unbind, \"SUPER + V\")"));
        assert!(lua.contains("hl.bind(\"SUPER + S\", ipc(\"toggle settings\")"));
        assert!(lua.contains("hl.dsp.exec_cmd(\"kitty -e htop\")"));
        assert!(lua.contains("ipc(\"action macro:2\")"));
    }

    #[test]
    fn shell_lookup() {
        let mut h = Hotkeys::default();
        assert_eq!(h.shell_action_for("ctrl+shift+c"), Some("copy"));
        h.shell.insert("copy".into(), "CTRL+C".into());
        assert_eq!(h.shell_action_for("CTRL+C"), Some("copy"));
        assert_eq!(h.shell_action_for("CTRL+SHIFT+C"), None);
        // Typed in lower case in Settings, matched against the keysym names of real presses.
        h.shell.insert("next-tab".into(), "ctrl+shift+tab".into());
        h.shell.insert("keyboard".into(), "ctrl+return".into());
        assert_eq!(h.shell_action_for("CTRL+SHIFT+Tab"), Some("next-tab"));
        assert_eq!(h.shell_action_for("CTRL+Return"), Some("keyboard"));
    }

    #[test]
    fn lua_strings_stay_valid() {
        let h = Hotkeys {
            binds: vec![HotkeyBind {
                keys: "SUPER+F9".into(),
                action: "run".into(),
                command: "notify-send \"a\\b\"\nrm".into(),
                description: "caf\u{e9} \u{200d}".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let lua = render_lua(&h);
        assert!(
            lua.contains(r#"hl.dsp.exec_cmd("notify-send \"a\\b\"\nrm")"#),
            "{lua}"
        );
        // No Rust-only escapes such as \u{200d}: UTF-8 goes through as is.
        assert!(
            lua.contains("description = \"caf\u{e9} \u{200d}\""),
            "{lua}"
        );
    }
}
