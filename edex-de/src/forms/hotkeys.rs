//! Settings → Hotkeys: every shortcut (Hyprland key bindings and eDEX's own), editable, plus
//! user shortcuts, macros and the theme pair for SUPER+Left Alt.

use platform::Platform;
use settings::hotkeys::{action_label, normalize, HotkeyBind, ACTIONS, SHELL_ACTIONS};
use ui::form::Form;

use super::{build::*, Change};
use crate::{app::App, events::AppEvent};

pub const FIRST_ID: u32 = 4000;

mod id {
    pub const LIST: u32 = 4000;
    pub const NEW: u32 = 4001;
    pub const KEYS: u32 = 4010;
    pub const ACTION: u32 = 4011;
    pub const COMMAND: u32 = 4012;
    pub const STEPS: u32 = 4013;
    pub const DESCRIPTION: u32 = 4014;
    pub const SAVE: u32 = 4015;
    pub const REMOVE: u32 = 4016;
    pub const PAIR_A: u32 = 4020;
    pub const PAIR_B: u32 = 4021;
    pub const KIND: u32 = 4022;
}

/// The editor first asks what kind of action, then shows only that group's actions.
const KINDS: [&str; 5] = [
    "Open a panel",
    "Looks & modes",
    "Window",
    "Command / macro",
    "eDEX terminal",
];

/// Group of an editor action (index into ACTIONS, then SHELL_ACTIONS).
fn kind_of(action: usize) -> usize {
    if action >= ACTIONS.len() {
        return 4;
    }
    match ACTIONS[action].0 {
        "theme-pair" | "next-preset" | "record" | "exclusive" | "lock" => 1,
        "close-window" | "fullscreen" | "maximize" | "float" => 2,
        "run" | "macro" => 3,
        _ => 0,
    }
}

/// The editor actions of one group.
fn actions_of(kind: usize) -> Vec<usize> {
    (0..ACTIONS.len() + SHELL_ACTIONS.len())
        .filter(|a| kind_of(*a) == kind)
        .collect()
}

/// The editor's working copy (what the fields show until SAVE).
#[derive(Debug, Clone, Default)]
pub struct HotkeyScratch {
    /// Row of the list being edited (None = a new shortcut).
    pub row: Option<usize>,
    pub keys: String,
    /// Index into the editor's action list (Hyprland actions, then eDEX shell actions).
    pub action: usize,
    pub command: String,
    pub steps: String,
    pub description: String,
    /// The original keys of the edited row (to replace it on save).
    pub original: String,
}

/// One row of the list.
#[derive(Debug, Clone)]
struct Row {
    keys: String,
    label: String,
    source: Source,
}

#[derive(Debug, Clone, PartialEq)]
enum Source {
    /// A Hyprland binding (default or the user's): editing writes a user override.
    Hypr,
    /// One of eDEX's shell shortcuts (index into SHELL_ACTIONS).
    Shell(usize),
}

fn rows(app: &App) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    if let Some(binds) = app.hypr.as_ref().and_then(|h| h.binds().ok()) {
        for b in binds {
            let keys = normalize(&format!(
                "{}{}",
                crate::forms::settings::modmask_name(b.modmask),
                b.key
            ));
            if keys.is_empty() || rows.iter().any(|r| r.keys == keys) {
                continue;
            }
            rows.push(Row {
                keys,
                label: crate::forms::settings::bind_action(&b.description, &b.dispatcher, &b.arg),
                source: Source::Hypr,
            });
        }
    }
    // Without Hyprland (or before it answers) list the user's own shortcuts at least.
    for b in &app.config.hotkeys.binds {
        let keys = normalize(&b.keys);
        if !rows.iter().any(|r| r.keys == keys) {
            rows.push(Row {
                keys,
                label: action_label(&b.action, &b.command),
                source: Source::Hypr,
            });
        }
    }
    for (i, (aid, label, _)) in SHELL_ACTIONS.iter().enumerate() {
        rows.push(Row {
            keys: app.config.hotkeys.shell_keys(aid),
            label: format!("{label} (eDEX)"),
            source: Source::Shell(i),
        });
    }
    rows
}

/// Labels of the editor's action choice: Hyprland actions, then the eDEX shell ones.
fn action_choices() -> Vec<String> {
    ACTIONS
        .iter()
        .map(|(_, l, _)| l.to_string())
        .chain(SHELL_ACTIONS.iter().map(|(_, l, _)| format!("{l} (eDEX)")))
        .collect()
}

pub fn form(app: &App) -> Form {
    let s = &app.hkscratch;
    let items = rows(app)
        .iter()
        .enumerate()
        .map(|(i, r)| item(r.keys.clone(), r.label.clone(), Some(i) == s.row, None))
        .collect();
    let presets: Vec<String> = app
        .desktop
        .store
        .as_ref()
        .map(|st| st.list())
        .unwrap_or_default()
        .into_iter()
        .map(|i| i.id)
        .collect();
    let pair = &app.config.hotkeys.theme_pair;
    let pick = |n: usize| {
        presets
            .iter()
            .position(|p| Some(p) == pair.get(n))
            .unwrap_or(0)
    };
    let (pick_a, pick_b) = (pick(0), pick(1));
    let choices = action_choices();
    let is_run = s.action < ACTIONS.len() && ACTIONS[s.action].0 == "run";
    let is_macro = s.action < ACTIONS.len() && ACTIONS[s.action].0 == "macro";
    let mut editor = vec![
        text(
            id::KEYS,
            "Keys (for example SUPER+S, CTRL+SHIFT+T)",
            &s.keys,
            "SUPER+…",
        ),
        choice(id::KIND, "Kind", &KINDS, kind_of(s.action)),
        {
            let group = actions_of(kind_of(s.action));
            let labels = group.iter().map(|a| choices[*a].clone()).collect();
            let sel = group.iter().position(|a| *a == s.action).unwrap_or(0);
            choice_owned(id::ACTION, "Action", labels, sel)
        },
    ];
    if is_run {
        editor.push(text(id::COMMAND, "Command", &s.command, "kitty -e htop"));
    }
    if is_macro {
        editor.push(text(
            id::STEPS,
            "Macro steps, separated by ;",
            &s.steps,
            "edex:toggle settings; wait:300; run:notify-send hi",
        ));
        editor.push(note(
            0,
            "Steps run in order: run:<command> starts a program, edex:<words> sends an eDEX command (toggle settings, action theme-pair, …), wait:<ms> pauses.",
        ));
    }
    if s.action < ACTIONS.len() {
        editor.push(text(
            id::DESCRIPTION,
            "Description (optional)",
            &s.description,
            "",
        ));
    }
    editor.push(button(
        id::SAVE,
        if s.row.is_some() {
            "Save this shortcut"
        } else {
            "Add this shortcut"
        },
        "SAVE",
    ));
    if s.row.is_some() {
        editor.push(button(
            id::REMOVE,
            "Remove this shortcut (or reset an eDEX one)",
            "REMOVE",
        ));
    }
    Form::default()
        .section(
            "Theme switch (SUPER + Left Alt)",
            vec![
                choice_owned(id::PAIR_A, "First look", presets.clone(), pick_a),
                choice_owned(id::PAIR_B, "Second look", presets, pick_b),
            ],
        )
        .section(
            if s.row.is_some() {
                "Edit shortcut"
            } else {
                "New shortcut"
            },
            editor,
        )
        .section(
            "Shortcuts",
            vec![
                button(id::NEW, "Create a new shortcut or macro", "NEW"),
                list(
                    id::LIST,
                    "All shortcuts (click one to edit it)",
                    items,
                    None,
                    "no shortcuts reported yet",
                ),
            ],
        )
}

/// The list row of a shortcut: an eDEX one by its action, a Hyprland one by its keys.
fn row_of(rows: &[Row], keys: &str, action: usize) -> Option<usize> {
    let want = action.checked_sub(ACTIONS.len()).map(Source::Shell);
    rows.iter().position(|r| match &want {
        Some(src) => r.source == *src,
        None => r.source == Source::Hypr && r.keys == keys,
    })
}

fn load_row(app: &mut App, i: usize) {
    let all = rows(app);
    let Some(r) = all.get(i).cloned() else { return };
    let mut s = HotkeyScratch {
        row: Some(i),
        keys: r.keys.clone(),
        original: r.keys.clone(),
        ..Default::default()
    };
    match r.source {
        Source::Shell(si) => s.action = ACTIONS.len() + si,
        Source::Hypr => {
            if let Some(b) = app
                .config
                .hotkeys
                .binds
                .iter()
                .find(|b| normalize(&b.keys) == r.keys)
            {
                s.action = ACTIONS
                    .iter()
                    .position(|(a, _, _)| *a == b.action)
                    .unwrap_or(0);
                s.command = b.command.clone();
                s.steps = b.steps.join("; ");
                s.description = b.description.clone();
            } else {
                // A default binding: guess the action from its description, else "run".
                s.action = ACTIONS
                    .iter()
                    .position(|(_, l, _)| *l == r.label)
                    .unwrap_or_else(|| {
                        ACTIONS
                            .iter()
                            .position(|(a, _, _)| *a == "run")
                            .unwrap_or(0)
                    });
                s.description = r.label.clone();
            }
        }
    }
    app.hkscratch = s;
}

fn save(app: &mut App, platform: &mut Platform<AppEvent>) -> Result<String, String> {
    let s = app.hkscratch.clone();
    let keys = normalize(&s.keys);
    if keys.is_empty() {
        return Err("type the keys first, for example SUPER+S".into());
    }
    if s.action >= ACTIONS.len() {
        // An eDEX shell shortcut.
        let (aid, label, _) = SHELL_ACTIONS[s.action - ACTIONS.len()];
        app.config
            .hotkeys
            .shell
            .insert(aid.to_string(), keys.clone());
        app.commit_config(platform, false);
        return Ok(format!("{label}: {keys}"));
    }
    let action = ACTIONS[s.action].0.to_string();
    if action == "run" && s.command.trim().is_empty() {
        return Err("type the command to run".into());
    }
    let steps: Vec<String> = s
        .steps
        .split(';')
        .map(|x| x.trim().to_string())
        .filter(|x| !x.is_empty())
        .collect();
    if action == "macro" && steps.is_empty() {
        return Err("add at least one macro step".into());
    }
    let hk = &mut app.config.hotkeys;
    // Moving a shortcut to other keys frees the old ones.
    let original = normalize(&s.original);
    if !original.is_empty() && original != keys {
        hk.binds.retain(|b| normalize(&b.keys) != original);
        if !hk.disabled.iter().any(|d| normalize(d) == original) {
            hk.disabled.push(original);
        }
    }
    hk.disabled.retain(|d| normalize(d) != keys);
    hk.binds.retain(|b| normalize(&b.keys) != keys);
    hk.binds.push(HotkeyBind {
        keys: keys.clone(),
        action,
        command: s.command.trim().to_string(),
        steps,
        description: s.description.trim().to_string(),
    });
    app.commit_config(platform, true);
    Ok(format!("saved {keys}"))
}

fn remove(app: &mut App, platform: &mut Platform<AppEvent>) -> String {
    let s = app.hkscratch.clone();
    let keys = normalize(&s.original);
    if s.action >= ACTIONS.len() {
        let (aid, label, default) = SHELL_ACTIONS[s.action - ACTIONS.len()];
        app.config.hotkeys.shell.remove(aid);
        app.commit_config(platform, false);
        return format!("{label}: back to {default}");
    }
    let hk = &mut app.config.hotkeys;
    hk.binds.retain(|b| normalize(&b.keys) != keys);
    if !hk.disabled.iter().any(|d| normalize(d) == keys) {
        hk.disabled.push(keys.clone());
    }
    app.commit_config(platform, true);
    app.hkscratch = HotkeyScratch::default();
    format!("removed {keys}")
}

pub fn on_change(app: &mut App, platform: &mut Platform<AppEvent>, id: u32, ch: Change) {
    match id {
        id::LIST => {
            if let Change::ListSelect(i) | Change::ListAction(i) = ch {
                load_row(app, i);
                // The editor sits above the list: bring it into view.
                app.state.settings.form_state.scroll_target = Some(0.0);
            }
        }
        id::NEW => app.hkscratch = HotkeyScratch::default(),
        id::KEYS => {
            if let Change::Text(t) = ch {
                app.hkscratch.keys = t;
            }
        }
        id::KIND => {
            if let Change::Choice(k) = ch {
                if let Some(first) = actions_of(k).first() {
                    app.hkscratch.action = *first;
                }
            }
        }
        id::ACTION => {
            if let Change::Choice(i) = ch {
                if let Some(a) = actions_of(kind_of(app.hkscratch.action)).get(i) {
                    app.hkscratch.action = *a;
                }
            }
        }
        id::COMMAND => {
            if let Change::Text(t) = ch {
                app.hkscratch.command = t;
            }
        }
        id::STEPS => {
            if let Change::Text(t) = ch {
                app.hkscratch.steps = t;
            }
        }
        id::DESCRIPTION => {
            if let Change::Text(t) = ch {
                app.hkscratch.description = t;
            }
        }
        id::SAVE => {
            let msg = match save(app, platform) {
                Ok(m) => {
                    // The editor now holds the saved shortcut: REMOVE (or a second SAVE that
                    // moves it) acts on the new keys, and the highlight follows the row.
                    let keys = normalize(&app.hkscratch.keys);
                    app.hkscratch.keys = keys.clone();
                    app.hkscratch.original = keys.clone();
                    let row = row_of(&rows(app), &keys, app.hkscratch.action);
                    app.hkscratch.row = row.or(app.hkscratch.row);
                    m
                }
                Err(e) => e,
            };
            app.state.settings.status = Some(msg);
        }
        id::REMOVE => {
            let msg = remove(app, platform);
            app.state.settings.status = Some(msg);
        }
        id::PAIR_A | id::PAIR_B => {
            if let Change::Choice(i) = ch {
                let presets: Vec<String> = app
                    .desktop
                    .store()
                    .list()
                    .into_iter()
                    .map(|p| p.id)
                    .collect();
                if let Some(p) = presets.get(i) {
                    let pair = &mut app.config.hotkeys.theme_pair;
                    while pair.len() < 2 {
                        pair.push(String::new());
                    }
                    pair[if id == id::PAIR_A { 0 } else { 1 }] = p.clone();
                    app.commit_config(platform, false);
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_shortcut_keeps_its_row() {
        let row = |keys: &str, source| Row {
            keys: keys.into(),
            label: String::new(),
            source,
        };
        let rows = [
            row("SUPER+Q", Source::Hypr),
            row("SUPER+T", Source::Hypr),
            row("SUPER+T", Source::Shell(0)),
        ];
        assert_eq!(row_of(&rows, "SUPER+T", 0), Some(1));
        assert_eq!(row_of(&rows, "SUPER+T", ACTIONS.len()), Some(2));
        assert_eq!(row_of(&rows, "SUPER+Z", 0), None);
    }
}
