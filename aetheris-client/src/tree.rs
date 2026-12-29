//! The sidebar's shape, as the Aetheris web app draws it (`lib/group-tree.ts`, `lib/worker-status.ts`
//! and the owner's rail): main first, the projects in no group, the groups as a tree with their agents
//! nested (each agent shown once, under the deepest group that has it), archived ones folded away.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use crate::{Thread, Worker};

/// A group as the tree needs it.
#[derive(Clone, Debug, PartialEq)]
pub struct TreeGroup {
    pub id: String,
    pub name: String,
    pub parent_id: Option<String>,
    pub agents: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TreeNode {
    pub group: TreeGroup,
    pub children: Vec<TreeNode>,
}

/// A group sits inside its parent when the parent is in the list too, else at the top; siblings by name.
/// Groups whose parents form a cycle (A in B, B in A, or A in A) sit at the top, so none vanish.
pub fn build_tree(groups: &[TreeGroup]) -> Vec<TreeNode> {
    let ids: HashSet<&str> = groups.iter().map(|g| g.id.as_str()).collect();
    let parent: HashMap<&str, &str> = groups
        .iter()
        .filter_map(|g| {
            g.parent_id
                .as_deref()
                .filter(|p| !p.is_empty())
                .map(|p| (g.id.as_str(), p))
        })
        .collect();
    let in_cycle = |id: &str| {
        let mut cur = id;
        for _ in 0..groups.len() {
            match parent.get(cur) {
                Some(p) if *p == id => return true,
                Some(p) => cur = p,
                None => return false,
            }
        }
        false
    };
    let top: HashSet<&str> = groups
        .iter()
        .map(|g| g.id.as_str())
        .filter(|id| parent.get(id).is_none_or(|p| !ids.contains(p)) || in_cycle(id))
        .collect();
    fn kids(
        groups: &[TreeGroup],
        top: &HashSet<&str>,
        pid: Option<&str>,
        seen: &HashSet<String>,
    ) -> Vec<TreeNode> {
        let mut v: Vec<&TreeGroup> = groups
            .iter()
            .filter(|g| match pid {
                None => top.contains(g.id.as_str()),
                Some(p) => g.parent_id.as_deref() == Some(p) && !top.contains(g.id.as_str()),
            })
            .filter(|g| !seen.contains(&g.id))
            .collect();
        v.sort_by_key(|g| g.name.to_lowercase());
        v.into_iter()
            .map(|g| {
                let mut s = seen.clone();
                s.insert(g.id.clone());
                TreeNode {
                    group: g.clone(),
                    children: kids(groups, top, Some(&g.id), &s),
                }
            })
            .collect()
    }
    kids(groups, &top, None, &HashSet::new())
}

/// Every project that is an agent of some group.
pub fn grouped_projects(groups: &[TreeGroup]) -> HashSet<String> {
    groups
        .iter()
        .flat_map(|g| g.agents.iter().cloned())
        .collect()
}

/// For each agent, the one group it shows under: the deepest that has it (ties: the first in tree order).
pub fn home_groups(groups: &[TreeGroup]) -> HashMap<String, String> {
    let mut home: HashMap<String, (String, usize)> = HashMap::new();
    fn walk(n: &TreeNode, depth: usize, home: &mut HashMap<String, (String, usize)>) {
        for p in &n.group.agents {
            match home.get(p) {
                Some((_, d)) if *d >= depth => {}
                _ => {
                    home.insert(p.clone(), (n.group.id.clone(), depth));
                }
            }
        }
        for c in &n.children {
            walk(c, depth + 1, home);
        }
    }
    for r in build_tree(groups) {
        walk(&r, 0, &mut home);
    }
    home.into_iter().map(|(p, (g, _))| (p, g)).collect()
}

/// The groups of a thread list (its `group:<gid>` rooms).
pub fn groups_of(threads: &[Thread]) -> Vec<TreeGroup> {
    let mut groups = room_groups(threads);
    // The owner's sidebar folders (each project's `folder`: the chain from the top folder),
    // as the web app groups its project list. A group room with the same id wins.
    for t in threads.iter().filter(|t| t.kind == "project") {
        let (Some(f), Some(p)) = (&t.folder, &t.project) else {
            continue;
        };
        for (k, (id, name)) in f.ids.iter().zip(&f.path).enumerate() {
            let idx = match groups.iter().position(|g| &g.id == id) {
                Some(i) => i,
                None => {
                    groups.push(TreeGroup {
                        id: id.clone(),
                        name: name.clone(),
                        parent_id: k.checked_sub(1).map(|j| f.ids[j].clone()),
                        agents: Vec::new(),
                    });
                    groups.len() - 1
                }
            };
            if k + 1 == f.ids.len() && !groups[idx].agents.contains(p) {
                groups[idx].agents.push(p.clone());
            }
        }
    }
    groups
}

fn room_groups(threads: &[Thread]) -> Vec<TreeGroup> {
    threads
        .iter()
        .filter(|t| t.kind == "group")
        .map(|t| TreeGroup {
            id: t.id.strip_prefix("group:").unwrap_or(&t.id).to_string(),
            name: t.title.clone(),
            parent_id: t.group.as_ref().and_then(|g| g.parent_id.clone()),
            agents: t
                .group
                .as_ref()
                .map(|g| g.agents.clone())
                .unwrap_or_default(),
        })
        .collect()
}

/// One row of the sidebar, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    /// A section label: "Projects · 9", "Groups · 2".
    Label(String),
    /// A group heading (collapsible) at `depth`.
    Group {
        gid: String,
        name: String,
        depth: usize,
        collapsed: bool,
    },
    /// A thread (index into the thread list), indented under its group at `depth` (0: top level).
    Thread { index: usize, depth: usize },
    /// A group's agent with no thread yet.
    Missing { project: String, depth: usize },
    /// The folded archived section and whether it is open.
    Archived { count: usize, open: bool },
}

/// The owner's rail (Rail.tsx / ChatApp.tsx): main, "Projects · N", the projects in no group, "Groups ·
/// N" and the tree (each agent once), then "Archived · N" (rows only when `archived_open`).
pub fn rail_rows(threads: &[Thread], collapsed: &HashSet<String>, archived_open: bool) -> Vec<Row> {
    let groups = groups_of(threads);
    let grouped = grouped_projects(&groups);
    let in_group =
        |t: &Thread| t.kind == "project" && t.project.as_ref().is_some_and(|p| grouped.contains(p));
    let by_project: HashMap<&str, usize> = threads
        .iter()
        .enumerate()
        .filter(|(_, t)| t.kind == "project")
        .filter_map(|(i, t)| t.project.as_deref().map(|p| (p, i)))
        .collect();
    let mut rows = Vec::new();
    let live: Vec<usize> = threads
        .iter()
        .enumerate()
        .filter(|(_, t)| !t.archived && t.kind != "group" && !in_group(t))
        .map(|(i, _)| i)
        .collect();
    let projects = live
        .iter()
        .filter(|i| threads[**i].kind == "project")
        .count();
    // main first even when the server forgot it
    let main = live.iter().copied().find(|i| threads[*i].kind == "main");
    if let Some(m) = main {
        rows.push(Row::Thread { index: m, depth: 0 });
    }
    if projects > 0 {
        rows.push(Row::Label(format!("Projects · {projects}")));
    }
    for i in live.iter().copied().filter(|i| Some(*i) != main) {
        rows.push(Row::Thread { index: i, depth: 0 });
    }
    if !groups.is_empty() {
        rows.push(Row::Label(format!("Groups · {}", groups.len())));
        let home = home_groups(&groups);
        fn node(
            n: &TreeNode,
            depth: usize,
            home: &HashMap<String, String>,
            by_project: &HashMap<&str, usize>,
            collapsed: &HashSet<String>,
            rows: &mut Vec<Row>,
        ) {
            let shut = collapsed.contains(&n.group.id);
            rows.push(Row::Group {
                gid: n.group.id.clone(),
                name: n.group.name.clone(),
                depth,
                collapsed: shut,
            });
            if shut {
                return;
            }
            for p in &n.group.agents {
                if home.get(p) != Some(&n.group.id) {
                    continue;
                }
                match by_project.get(p.as_str()) {
                    Some(i) => rows.push(Row::Thread {
                        index: *i,
                        depth: depth + 1,
                    }),
                    None => rows.push(Row::Missing {
                        project: p.clone(),
                        depth: depth + 1,
                    }),
                }
            }
            for c in &n.children {
                node(c, depth + 1, home, by_project, collapsed, rows);
            }
        }
        for r in build_tree(&groups) {
            node(&r, 0, &home, &by_project, collapsed, &mut rows);
        }
    }
    let archived: Vec<usize> = threads
        .iter()
        .enumerate()
        .filter(|(_, t)| t.archived && !in_group(t))
        .map(|(i, _)| i)
        .collect();
    if !archived.is_empty() {
        rows.push(Row::Archived {
            count: archived.len(),
            open: archived_open,
        });
        if archived_open {
            // As the web app: "Done" and "Saved for later" (older servers: one plain list).
            let of = |k: Option<&str>| -> Vec<usize> {
                archived
                    .iter()
                    .copied()
                    .filter(|i| match k {
                        Some(k) => threads[*i].archive.as_deref() == Some(k),
                        None => !matches!(threads[*i].archive.as_deref(), Some("done" | "later")),
                    })
                    .collect()
            };
            let (done, later, rest) = (of(Some("done")), of(Some("later")), of(None));
            rows.extend(rest.into_iter().map(|i| Row::Thread { index: i, depth: 0 }));
            for (label, list) in [("Done", done), ("Saved for later", later)] {
                if !list.is_empty() {
                    rows.push(Row::Label(format!("{label} · {}", list.len())));
                    rows.extend(list.into_iter().map(|i| Row::Thread { index: i, depth: 0 }));
                }
            }
        }
    }
    rows
}

/// States this client knows; anything else reads as idle.
pub const KNOWN_STATES: [&str; 7] = [
    "running",
    "background",
    "idle",
    "suspended",
    "exited",
    "stopped",
    "new",
];

/// The state to show: `None` for no worker, an unknown value as `idle`.
pub fn normalize_state(state: &str) -> Option<&'static str> {
    if state.is_empty() {
        return None;
    }
    Some(
        KNOWN_STATES
            .iter()
            .copied()
            .find(|s| *s == state)
            .unwrap_or("idle"),
    )
}

/// The badge word state of a thread: "archived", "paused", the worker state, or "" (main / none).
pub fn thread_state(t: &Thread) -> &'static str {
    if t.kind == "main" {
        return "";
    }
    if t.archived {
        return "archived";
    }
    if t.paused {
        return "paused";
    }
    t.worker
        .as_ref()
        .and_then(|w| normalize_state(&w.state))
        .unwrap_or("none")
}

/// The word shown for a state ("background" reads "waiting").
pub fn state_word(st: &str) -> &str {
    if st == "background" {
        "waiting"
    } else {
        st
    }
}

/// Busy for counts: a turn in flight, or background work.
pub fn is_working(state: &str) -> bool {
    matches!(normalize_state(state), Some("running" | "background"))
}

/// An activity line without its markdown backticks.
pub fn plain_activity(s: &str) -> String {
    s.replace('`', "").trim().to_string()
}

/// Up to three short command names the worker waits on.
pub fn waiting_on(w: &Worker) -> Vec<String> {
    w.background
        .as_ref()
        .and_then(|b| b.get("waiting_on"))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .take(3)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// What a background worker is doing: "Waiting on cargo test" or "Active 1 min ago".
pub fn background_line(w: &Worker, now: f64) -> String {
    let waiting = waiting_on(w);
    if !waiting.is_empty() {
        return format!("Waiting on {}", waiting.join(", "));
    }
    let a = plain_activity(&w.activity);
    if !a.is_empty() {
        return a;
    }
    let jobs = w
        .background
        .as_ref()
        .and_then(|b| b.get("jobs"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    if jobs > 0 {
        return format!(
            "Waiting on {jobs} background {}",
            if jobs == 1 { "job" } else { "jobs" }
        );
    }
    if let Some(t) = w.last_activity {
        let m = ((now - t) / 60.0).max(0.0) as u64;
        return if m < 1 {
            "Active just now".into()
        } else {
            format!("Active {m} min ago")
        };
    }
    "Background work".into()
}

/// The list row's status line, or `None` when the row shows its preview instead.
pub fn row_line(w: Option<&Worker>, now: f64) -> Option<String> {
    let w = w?;
    match normalize_state(&w.state) {
        Some("running") => Some(
            Some(plain_activity(&w.activity))
                .filter(|a| !a.is_empty())
                .unwrap_or_else(|| "Working".into()),
        ),
        Some("background") => {
            let l = background_line(w, now);
            let mut c = l.chars();
            let lower = match c.next() {
                Some(f) => f.to_lowercase().collect::<String>() + c.as_str(),
                None => l,
            };
            Some(format!("In background · {lower}"))
        }
        _ => None,
    }
}

/// Counts for the status bar: (running, background, idle, other, questions).
pub fn worker_counts(threads: &[Thread]) -> (usize, usize, usize, usize, u32) {
    let (mut r, mut b, mut i, mut o, mut q) = (0, 0, 0, 0, 0);
    for t in threads
        .iter()
        .filter(|t| t.kind == "project" && !t.archived)
    {
        q += t.pending_questions;
        match t.worker.as_ref().and_then(|w| normalize_state(&w.state)) {
            Some("running") => r += 1,
            Some("background") => b += 1,
            Some("idle") => i += 1,
            Some(_) => o += 1,
            None => {}
        }
    }
    (r, b, i, o, q)
}

/// The web app's status-bar order of status kinds, with their words.
pub const STATUS_ORDER: [(&str, &str); 9] = [
    ("working", "working"),
    ("reviewing", "reviewing"),
    ("between", "between turns"),
    ("restarting", "restarting"),
    ("awaiting", "awaiting approval"),
    ("scheduled", "scheduled"),
    ("watching", "watching"),
    ("blocked", "blocked"),
    ("alert", "alert"),
];

/// The status bar's counts as the web app shows them: active (not archived) projects grouped by
/// the server's `status.kind`, in [`STATUS_ORDER`], non-zero only, each with its tone. Kinds the
/// list doesn't know yet come last under their own name. Empty when the server sends no statuses.
pub fn status_counts(threads: &[Thread]) -> Vec<(String, usize, String)> {
    let mut counts: Vec<(String, usize, String)> = Vec::new();
    for st in threads
        .iter()
        .filter(|t| t.kind == "project" && !t.archived)
        .filter_map(|t| t.status.as_ref())
        .filter(|st| st.kind != "archived")
    {
        match counts.iter_mut().find(|c| c.0 == st.kind) {
            Some(c) => c.1 += 1,
            None => counts.push((st.kind.clone(), 1, st.tone.clone())),
        }
    }
    let rank = |k: &str| {
        STATUS_ORDER
            .iter()
            .position(|(o, _)| *o == k)
            .unwrap_or(STATUS_ORDER.len())
    };
    counts.sort_by_key(|c| rank(&c.0));
    counts
        .into_iter()
        .map(|(k, n, tone)| {
            let word = STATUS_ORDER
                .iter()
                .find(|(o, _)| *o == k)
                .map_or(k.clone(), |(_, w)| w.to_string());
            (word, n, tone)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_group_projects_like_the_web_app() {
        let mut a = thread("project:cei", "project", Some("cei"), false);
        a.folder = Some(crate::FolderRef {
            id: "andrew".into(),
            path: vec!["Andrew".into()],
            ids: vec!["andrew".into()],
        });
        let mut b = thread(
            "project:lackner-boot",
            "project",
            Some("lackner-boot"),
            false,
        );
        b.folder = Some(crate::FolderRef {
            id: "lgi".into(),
            path: vec!["Andrew".into(), "Lackner/LGI".into()],
            ids: vec!["andrew".into(), "lgi".into()],
        });
        let c = thread("project:edex", "project", Some("edex"), false);
        let ts = vec![thread("main", "main", None, false), a, b, c];
        let rows = rail_rows(&ts, &HashSet::new(), false);
        let names: Vec<String> = rows
            .iter()
            .map(|r| match r {
                Row::Thread { index, depth } => format!("{}@{depth}", ts[*index].id),
                Row::Group { name, depth, .. } => format!("[{name}]@{depth}"),
                Row::Label(l) => l.clone(),
                other => format!("{other:?}"),
            })
            .collect();
        assert_eq!(
            names,
            [
                "main@0",
                "Projects · 1",
                "project:edex@0",
                "Groups · 2",
                "[Andrew]@0",
                "project:cei@1",
                "[Lackner/LGI]@1",
                "project:lackner-boot@2",
            ]
        );
    }

    #[test]
    fn archived_splits_into_done_and_saved_for_later() {
        let mut a = thread("project:a", "project", Some("a"), true);
        a.archive = Some("later".into());
        let mut b = thread("project:b", "project", Some("b"), true);
        b.archive = Some("done".into());
        let ts = vec![thread("main", "main", None, false), a, b];
        let rows = rail_rows(&ts, &HashSet::new(), true);
        let labels: Vec<String> = rows
            .iter()
            .filter_map(|r| match r {
                Row::Label(l) => Some(l.clone()),
                Row::Thread { index, .. } => Some(ts[*index].id.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(
            labels,
            [
                "main",
                "Done · 1",
                "project:b",
                "Saved for later · 1",
                "project:a"
            ]
        );
    }

    #[test]
    fn status_counts_follow_the_web_order() {
        let p = |id: &str, kind: &str, tone: &str, archived: bool| Thread {
            id: id.into(),
            kind: "project".into(),
            archived,
            status: Some(crate::ThreadStatus {
                kind: kind.into(),
                label: kind.into(),
                tone: tone.into(),
                ..Default::default()
            }),
            ..thread(id, "project", Some(id), archived)
        };
        let ts = vec![
            p("a", "blocked", "warn", false),
            p("b", "working", "ok", false),
            p("c", "between", "info", false),
            p("d", "working", "ok", false),
            p("e", "archived", "muted", true),
            p("f", "alert", "danger", false),
        ];
        let c = status_counts(&ts);
        let words: Vec<(&str, usize)> = c.iter().map(|(w, n, _)| (w.as_str(), *n)).collect();
        assert_eq!(
            words,
            [
                ("working", 2),
                ("between turns", 1),
                ("blocked", 1),
                ("alert", 1)
            ]
        );
        assert_eq!(c[0].2, "ok");
    }

    fn g(id: &str, name: &str, parent: Option<&str>, agents: &[&str]) -> TreeGroup {
        TreeGroup {
            id: id.into(),
            name: name.into(),
            parent_id: parent.map(str::to_string),
            agents: agents.iter().map(|s| s.to_string()).collect(),
        }
    }

    fn thread(id: &str, kind: &str, project: Option<&str>, archived: bool) -> Thread {
        Thread {
            id: id.into(),
            kind: kind.into(),
            title: project.unwrap_or(id).into(),
            project: project.map(str::to_string),
            worker: None,
            paused: false,
            pending_questions: 0,
            archived,
            last_preview: None,
            usage: None,
            last_ts: None,
            last_event_id: None,
            cwd: None,
            group: None,
            status: None,
            folder: None,
            shared_with: Vec::new(),
            archive: None,
        }
    }

    fn room(gid: &str, name: &str, parent: Option<&str>, agents: &[&str]) -> Thread {
        let mut t = thread(&format!("group:{gid}"), "group", None, false);
        t.title = name.into();
        t.group = Some(crate::GroupInfo {
            agents: agents.iter().map(|s| s.to_string()).collect(),
            parent_id: parent.map(str::to_string),
            ..Default::default()
        });
        t
    }

    #[test]
    fn subgroups_nest_and_agents_show_once_under_the_deepest_group() {
        let groups = vec![
            g("andrew", "Andrew", None, &["cei", "lackner-boot"]),
            g("lgi", "Lackner/LGI", Some("andrew"), &["lackner-boot"]),
        ];
        let tree = build_tree(&groups);
        assert_eq!(tree.len(), 1);
        assert_eq!(tree[0].children[0].group.id, "lgi");
        let home = home_groups(&groups);
        assert_eq!(home["lackner-boot"], "lgi");
        assert_eq!(home["cei"], "andrew");
    }

    #[test]
    fn groups_in_a_parent_cycle_stay_visible_at_the_top() {
        let groups = vec![
            g("a", "A", Some("b"), &["x"]),
            g("b", "B", Some("a"), &["y"]),
            g("c", "C", Some("a"), &[]),
            g("s", "Self", Some("s"), &[]),
        ];
        let tree = build_tree(&groups);
        let tops: Vec<&str> = tree.iter().map(|n| n.group.id.as_str()).collect();
        assert_eq!(tops, ["a", "b", "s"]);
        // c still nests under a, and b is not repeated under a
        let under_a: Vec<&str> = tree[0]
            .children
            .iter()
            .map(|n| n.group.id.as_str())
            .collect();
        assert_eq!(under_a, ["c"]);
        assert!(tree[1].children.is_empty());
        let home = home_groups(&groups);
        assert_eq!(home["x"], "a");
        assert_eq!(home["y"], "b");
    }

    #[test]
    fn the_rail_matches_the_website() {
        let threads = vec![
            thread("main", "main", None, false),
            thread("project:edex-de", "project", Some("edex-de"), false),
            thread("project:cei", "project", Some("cei"), false),
            thread("project:aa", "project", Some("andrew-aetheris"), false),
            thread("project:old", "project", Some("old"), true),
            room(
                "andrew",
                "Andrew",
                None,
                &["cei", "andrew-aetheris", "ghost"],
            ),
        ];
        let rows = rail_rows(&threads, &HashSet::new(), false);
        assert_eq!(
            rows,
            vec![
                Row::Thread { index: 0, depth: 0 },
                Row::Label("Projects · 1".into()),
                Row::Thread { index: 1, depth: 0 },
                Row::Label("Groups · 1".into()),
                Row::Group {
                    gid: "andrew".into(),
                    name: "Andrew".into(),
                    depth: 0,
                    collapsed: false
                },
                Row::Thread { index: 2, depth: 1 },
                Row::Thread { index: 3, depth: 1 },
                Row::Missing {
                    project: "ghost".into(),
                    depth: 1
                },
                Row::Archived {
                    count: 1,
                    open: false
                },
            ]
        );
        let shut: HashSet<String> = ["andrew".to_string()].into();
        let rows = rail_rows(&threads, &shut, true);
        assert!(rows.contains(&Row::Group {
            gid: "andrew".into(),
            name: "Andrew".into(),
            depth: 0,
            collapsed: true
        }));
        assert!(!rows.contains(&Row::Thread { index: 2, depth: 1 }));
        assert_eq!(rows.last(), Some(&Row::Thread { index: 4, depth: 0 }));
    }

    #[test]
    fn worker_lines() {
        let w = Worker {
            state: "background".into(),
            background: Some(serde_json::json!({"waiting_on": ["sleep", " ", "gh run"]})),
            ..Default::default()
        };
        assert_eq!(
            row_line(Some(&w), 0.0).as_deref(),
            Some("In background · waiting on sleep, gh run")
        );
        let r = Worker {
            state: "running".into(),
            activity: "`Bash` ls".into(),
            ..Default::default()
        };
        assert_eq!(row_line(Some(&r), 0.0).as_deref(), Some("Bash ls"));
        assert_eq!(normalize_state("weird"), Some("idle"));
        assert_eq!(state_word("background"), "waiting");
    }
}
