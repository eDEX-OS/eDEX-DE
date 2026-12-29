//! Protocol state → what the Aetheris app shows (`ui::state::AetherisView`): thread rows, the
//! sidebar tree, the transcript blocks, the inspector and the status bar — the website's rules
//! (`aetheris_client::timeline`, `aetheris_client::tree`) folded with the owner's toggles.

use std::collections::{HashMap, HashSet};

use aetheris_client::{
    timeline::{self, Item, Step, ThreadState},
    tree, Thread,
};
use chrono::TimeZone;
use ui::state::{AeBlock, AeRow, AeThreadView, AeToolDetail, AeUsage};

/// The owner's view toggles (kept across rebuilds).
#[derive(Clone, Debug, Default)]
pub struct Toggles {
    /// Finished turns shown expanded (all flipped by "collapse all").
    pub expanded: HashSet<String>,
    /// Every finished turn expanded unless listed in `expanded` (after "expand all").
    pub expand_all: bool,
    /// Thinking blocks opened (or, for live thinking when `show_thinking`, closed).
    pub thinking: HashSet<String>,
    /// Tool calls shown with their whole output.
    pub full: HashSet<String>,
    pub show_thinking: bool,
    pub show_system: bool,
    /// The tool call in the inspector (call id).
    pub selected: Option<String>,
    /// Groups folded in the sidebar, and the archived section open.
    pub collapsed: HashSet<String>,
    pub archived_open: bool,
}

pub fn clock(ts: f64) -> String {
    chrono::Local
        .timestamp_opt(ts as i64, 0)
        .single()
        .map(|d| d.format("%I:%M %p").to_string())
        .unwrap_or_default()
}

/// "05:54:05 PM" (the status bar's last event).
pub fn clock_s(ts: f64) -> String {
    chrono::Local
        .timestamp_opt(ts as i64, 0)
        .single()
        .map(|d| d.format("%I:%M:%S %p").to_string())
        .unwrap_or_default()
}

pub fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// The sidebar rows.
pub fn rows(threads: &[Thread], t: &Toggles) -> Vec<AeRow> {
    tree::rail_rows(threads, &t.collapsed, t.archived_open)
        .into_iter()
        .map(|r| match r {
            tree::Row::Label(s) => AeRow::Label(s),
            tree::Row::Group {
                gid,
                name,
                depth,
                collapsed,
            } => AeRow::Group {
                gid,
                name,
                depth,
                collapsed,
            },
            tree::Row::Thread { index, depth } => AeRow::Thread { index, depth },
            tree::Row::Missing { project, depth } => AeRow::Missing { project, depth },
            tree::Row::Archived { count, open } => AeRow::Archived { count, open },
        })
        .collect()
}

/// "Jump to…": the threads whose title, project or folder matches every word of `q`, live ones
/// first (main first), archived last.
pub fn jump_rows(threads: &[Thread], q: &str) -> Vec<AeRow> {
    let words: Vec<String> = q.split_whitespace().map(str::to_lowercase).collect();
    let hay = |t: &Thread| {
        format!(
            "{} {} {} {}",
            if t.kind == "main" {
                "aetheris main"
            } else {
                &t.title
            },
            t.project.as_deref().unwrap_or(""),
            t.cwd.as_deref().unwrap_or(""),
            t.kind
        )
        .to_lowercase()
    };
    let mut hits: Vec<usize> = threads
        .iter()
        .enumerate()
        .filter(|(_, t)| words.iter().all(|w| hay(t).contains(w.as_str())))
        .map(|(i, _)| i)
        .collect();
    hits.sort_by_key(|i| (threads[*i].archived, threads[*i].kind != "main"));
    let mut rows = vec![AeRow::Label(format!("Threads · {}", hits.len()))];
    rows.extend(
        hits.into_iter()
            .map(|index| AeRow::Thread { index, depth: 0 }),
    );
    rows
}

/// One thread as the list and the inspector show it.
pub fn thread_view(
    th: &Thread,
    seen: &HashMap<String, u64>,
    current: &str,
    now: f64,
) -> AeThreadView {
    let st = tree::thread_state(th);
    let live_line = if st == "running" || st == "background" {
        tree::row_line(th.worker.as_ref(), now)
    } else {
        None
    };
    let line = match &live_line {
        Some(l) => l.clone(),
        None => th
            .last_preview
            .as_deref()
            .map(preview_line)
            .unwrap_or_else(|| {
                if th.archived {
                    "archived".into()
                } else {
                    String::new()
                }
            }),
    };
    let unread = th.id != current
        && th
            .last_event_id
            .is_some_and(|id| seen.get(&th.id).is_some_and(|s| id > *s));
    let mut facts = Vec::new();
    if th.kind == "project" {
        match &th.worker {
            Some(w) => {
                facts.push((
                    "Worker".into(),
                    format!("{} {}", w.kind, w.id).trim().to_string(),
                ));
                match tree::normalize_state(&w.state) {
                    Some("running") => facts.push((
                        "Doing".into(),
                        Some(tree::plain_activity(&w.activity))
                            .filter(|a| !a.is_empty())
                            .unwrap_or_else(|| "Working".into()),
                    )),
                    Some("background") => {
                        facts.push(("Doing".into(), tree::background_line(w, now)))
                    }
                    _ => {}
                }
                let waits = tree::waiting_on(w);
                if !waits.is_empty() {
                    facts.push(("Waits on".into(), waits.join(", ")));
                }
                if let Some(j) = w
                    .background
                    .as_ref()
                    .and_then(|b| b.get("jobs"))
                    .and_then(|v| v.as_u64())
                    .filter(|j| *j > 0)
                {
                    facts.push(("Jobs".into(), format!("{j} background")));
                }
            }
            None => facts.push(("Worker".into(), "none (a message starts one)".into())),
        }
        if let Some(c) = &th.cwd {
            facts.push(("cwd".into(), c.clone()));
        }
        if let Some(w) = &th.worker {
            if !w.task.is_empty() {
                facts.push(("Task".into(), w.task.clone()));
            }
            facts.push((
                "Totals".into(),
                format!("{} turns · {} steps", w.turns, w.steps),
            ));
            if let Some(la) = w.last_activity {
                let a = timeline::ago(la, now);
                facts.push((
                    "Active".into(),
                    if a == "now" {
                        "just now".into()
                    } else {
                        format!("{a} ago")
                    },
                ));
            }
        }
        if th.paused {
            facts.push(("Project".into(), "paused".into()));
        }
        // The status tag's explanation (the web app shows it on a click on the tag).
        if let Some(st) = th.status.as_ref().filter(|s| !s.detail.is_empty()) {
            facts.insert(0, ("Status".into(), format!("{}: {}", st.label, st.detail)));
        }
    }
    AeThreadView {
        id: th.id.clone(),
        kind: th.kind.clone(),
        title: if th.kind == "main" {
            "Aetheris".into()
        } else {
            th.title.clone()
        },
        state: st.to_string(),
        state_word: tree::state_word(st).to_string(),
        pending_questions: th.pending_questions,
        line,
        line_live: live_line.is_some(),
        ago: th
            .last_ts
            .map(|ts| timeline::ago(ts, now))
            .unwrap_or_default(),
        unread,
        archived: th.archived,
        paused: th.paused,
        facts,
        activity: th
            .worker
            .as_ref()
            .map(|w| tree::plain_activity(&w.activity))
            .unwrap_or_default(),
        has_worker: th.worker.is_some(),
        tag: th
            .status
            .as_ref()
            .map(|s| s.label.clone())
            .unwrap_or_default(),
        tag_tone: th
            .status
            .as_ref()
            .map(|s| s.tone.clone())
            .unwrap_or_default(),
        tag_kind: th
            .status
            .as_ref()
            .map(|s| s.kind.clone())
            .unwrap_or_default(),
        tag_detail: th
            .status
            .as_ref()
            .map(|s| s.detail.clone())
            .unwrap_or_default(),
        shared: if th.shared_with.is_empty() {
            String::new()
        } else {
            format!("shared with {}", th.shared_with.join(", "))
        },
    }
}

/// A preview line: system inputs read "Worker events · …", markdown flattened.
fn preview_line(p: &str) -> String {
    if p.trim_start().to_lowercase().starts_with("(system:") {
        let rest = timeline::plain(p);
        let short: String = rest.chars().take(80).collect();
        return format!("Worker events · {short}");
    }
    timeline::plain(p)
}

/// The weekly usage widget from `main`'s usage object.
pub fn usage(threads: &[Thread]) -> Option<AeUsage> {
    let u = threads.iter().find(|t| t.kind == "main")?.usage.as_ref()?;
    if u.get("enabled").and_then(|v| v.as_bool()) != Some(true) {
        return None;
    }
    let num = |k: &str| u.get(k).and_then(|v| v.as_f64());
    let used = num("used");
    let pace = num("budget");
    let resets = num("resets_at").map(|ts| {
        chrono::Local
            .timestamp_opt(ts as i64, 0)
            .single()
            .map(|d| d.format("%a %-I:%M %p").to_string())
            .unwrap_or_default()
    });
    let pct = |n: Option<f64>| n.map(|x| format!("{x:.0}%")).unwrap_or_else(|| "–%".into());
    let max_running = num("max_running").unwrap_or(0.0) as u64;
    let mut label = format!("week {}", pct(used));
    if let Some(r) = &resets {
        label.push_str(&format!(" · resets {r}"));
    }
    if max_running > 0 {
        label.push_str(&format!(" · ≤{max_running} agents"));
    }
    let level = u.get("level").and_then(|v| v.as_str()).unwrap_or("green");
    let mut lines = vec![format!(
        "{} · {} used, pace {}",
        match level {
            "yellow" => "A little ahead",
            "orange" => "Ahead of pace",
            "red" => "Over pace",
            _ => "On pace",
        },
        pct(used),
        pct(pace)
    )];
    if let Some(r) = &resets {
        lines.push(format!("Resets {r}"));
    }
    lines.push(format!(
        "Up to {max_running} {} at once{}",
        if max_running == 1 { "agent" } else { "agents" },
        match num("queued").unwrap_or(0.0) as u64 {
            0 => String::new(),
            q => format!(" · {q} queued"),
        }
    ));
    let list = |k: &str| -> Vec<String> {
        u.get(k)
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    };
    let pri = list("priority_projects");
    if !pri.is_empty() {
        lines.push(format!("Priorities: {}", pri.join(", ")));
    }
    let paused = list("budget_paused");
    if !paused.is_empty() {
        lines.push(format!("Paused by the budget: {}", paused.join(", ")));
    }
    if let Some(l) = u
        .get("line")
        .and_then(|v| v.as_str())
        .filter(|l| !l.is_empty())
    {
        lines.push(l.to_string());
    }
    Some(AeUsage {
        used: (used.unwrap_or(0.0) / 100.0) as f32,
        pace: (pace.unwrap_or(0.0) / 100.0) as f32,
        label,
        lines,
    })
}

/// Who wrote a turn's messages.
fn who_of(th: Option<&Thread>, turn_label: &str, source: &str) -> String {
    match th {
        Some(t) if t.kind == "main" => "AETHERIS".into(),
        _ if source == "aetheris" => "AETHERIS".into(),
        Some(t) if t.kind == "project" => {
            if turn_label.is_empty() {
                t.title.clone()
            } else {
                turn_label.to_string()
            }
        }
        _ if !turn_label.is_empty() => turn_label.to_string(),
        _ => "AETHERIS".into(),
    }
}

fn attachment_names(a: &[aetheris_client::Attachment]) -> Vec<String> {
    a.iter().map(|x| x.name.clone()).collect()
}

fn tool_block(
    turn: &str,
    t: &timeline::ToolStep,
    depth: usize,
    ended: bool,
    tg: &Toggles,
) -> AeBlock {
    let state = match &t.result {
        None if ended => "lost",
        None => "running",
        Some(r) if r.is_error => "error",
        Some(_) => "ok",
    };
    let (preview, more) = match &t.result {
        Some(r) if !r.output.is_empty() => {
            let n = if tg.full.contains(&t.call_id) { 60 } else { 4 };
            timeline::output_preview(&r.output, n)
        }
        Some(r) if r.is_error => (vec!["Error (no output)".into()], 0),
        _ => (Vec::new(), 0),
    };
    let arg = match timeline::bash_command(t) {
        Some(c) if t.kind == "bash" => c.lines().next().unwrap_or_default().to_string(),
        _ => timeline::tool_line(t),
    };
    AeBlock::Tool {
        turn: turn.to_string(),
        call_id: t.call_id.clone(),
        name: timeline::tool_name(t),
        arg,
        state: state.into(),
        preview,
        more,
        depth,
        selected: tg.selected.as_deref() == Some(t.call_id.as_str()),
    }
}

fn thinking_block(key: String, step: &timeline::ThinkingStep, tg: &Toggles) -> AeBlock {
    let open = tg.thinking.contains(&key) != tg.show_thinking;
    AeBlock::Thinking {
        key,
        title: if step.seconds > 0.0 {
            format!("Thought for {}", timeline::fmt_seconds(step.seconds))
        } else {
            "Thinking".into()
        },
        text: step.text.clone(),
        open,
        live: false,
    }
}

/// The transcript of `ts` (thread `th`), oldest first.
pub fn blocks(ts: &ThreadState, th: Option<&Thread>, tg: &Toggles, now: f64) -> Vec<AeBlock> {
    let mut out = Vec::new();
    let mut last_role = String::new();
    let mut last_user_block: Option<usize> = None;
    let mut background = false;
    for item in &ts.items {
        match item {
            Item::Message(m) => {
                last_role = m.role.clone();
                match m.role.as_str() {
                    "system" => {
                        background = true;
                        if tg.show_system {
                            out.push(AeBlock::System {
                                text: m.text.clone(),
                                time: clock(m.ts),
                            });
                        }
                    }
                    "user" => {
                        background = false;
                        let sender = if m.from_others()
                            || (th.is_some_and(|t| t.kind == "group")
                                && m.sender_tag.is_some()
                                && m.actor_type.as_deref() != Some("owner"))
                        {
                            m.sender_tag.clone()
                        } else {
                            None
                        };
                        out.push(AeBlock::User {
                            text: m.text.clone(),
                            time: clock(m.ts),
                            pending: m.pending,
                            failed: m.failed,
                            sender,
                            attachments: attachment_names(&m.attachments),
                            seen: false,
                        });
                        last_user_block = Some(out.len() - 1);
                    }
                    _ => {
                        let who = m
                            .sender_tag
                            .clone()
                            .filter(|_| th.is_some_and(|t| t.kind == "group"))
                            .unwrap_or_else(|| who_of(th, "", &m.source));
                        out.push(AeBlock::Said {
                            who,
                            time: clock(m.ts),
                            text: m.text.clone(),
                            attachments: attachment_names(&m.attachments),
                            streaming: false,
                        });
                    }
                }
            }
            Item::Turn(id) => {
                let Some(turn) = ts.turns.get(id) else {
                    continue;
                };
                // A turn answering a background system input buries the replies: hidden unless asked.
                let bg = background && last_role == "system";
                if bg && !tg.show_system && !turn.running() {
                    continue;
                }
                if let Some(u) = last_user_block.take() {
                    if let AeBlock::User { seen, pending, .. } = &mut out[u] {
                        *seen = !*pending;
                    }
                }
                turn_blocks(&mut out, turn, th, tg, now);
            }
            Item::Question(qid) => {
                let Some(q) = ts.questions.get(qid) else {
                    continue;
                };
                let mut head = "Question".to_string();
                if !q.project.is_empty() {
                    head.push_str(&format!(" · {}", q.project));
                }
                if q.urgency != "normal" {
                    head.push_str(&format!(" · {}", q.urgency));
                }
                head.push_str(&format!(" · {}", clock(q.ts)));
                out.push(AeBlock::Question {
                    qid: q.qid.clone(),
                    head,
                    text: q.question.clone(),
                    options: q.options.clone(),
                    answer: q.answer.clone().map(|a| {
                        if q.by.as_deref() == Some("aetheris") {
                            format!("{a} (by Aetheris)")
                        } else {
                            a
                        }
                    }),
                });
            }
            Item::Notice(n) => out.push(AeBlock::Notice {
                text: n.text.clone(),
                level: n.level.clone(),
            }),
        }
    }
    // The worker runs but no open turn is in the window: a working row (the website's live row).
    if let Some(w) = th.and_then(|t| t.worker.as_ref()) {
        let open = ts.open_turn().is_some();
        match tree::normalize_state(&w.state) {
            Some("running") if !open => out.push(AeBlock::Spinner {
                turn: String::new(),
                since: w.last_activity.unwrap_or(now),
                last_ts: now,
                open_tool: false,
                steps: 0,
                label: String::new(),
                activity: tree::plain_activity(&w.activity),
            }),
            Some("background") => {
                let waits = tree::waiting_on(w);
                out.push(AeBlock::Hint(if waits.is_empty() {
                    tree::background_line(w, now)
                } else {
                    format!("Waiting on background work: {}", waits.join(", "))
                }));
            }
            _ => {}
        }
    }
    out
}

fn turn_blocks(
    out: &mut Vec<AeBlock>,
    turn: &timeline::Turn,
    th: Option<&Thread>,
    tg: &Toggles,
    now: f64,
) {
    let label = turn.label.as_str();
    let said = |m: &timeline::Message| AeBlock::Said {
        who: who_of(th, label, &m.source),
        time: clock(m.ts),
        text: m.text.clone(),
        attachments: attachment_names(&m.attachments),
        streaming: false,
    };
    let has_steps = !turn.steps.is_empty();
    if let Some(end) = &turn.end {
        let expanded = tg.expanded.contains(&turn.id) != tg.expand_all;
        let summary = timeline::turn_summary(end);
        let mark = match end.status.as_str() {
            "done" => "✓",
            "interrupted" => "■",
            _ => "✗",
        };
        let mut foot = format!(" · {}", timeline::fmt_seconds(end.seconds));
        if let Some(c) = end.cost_usd {
            foot.push_str(&format!(" · ${c:.2}"));
        }
        let line = |expanded: bool| AeBlock::TurnLine {
            turn: turn.id.clone(),
            summary: summary.clone(),
            foot: foot.clone(),
            mark: mark.into(),
            time: clock(turn.started),
            expanded,
            failed: end.status == "error",
            has_steps,
        };
        if !expanded {
            out.push(line(false));
            out.extend(turn.messages.iter().map(said));
            return;
        }
        flow(out, turn, tg, true, &said, usize::MAX);
        out.push(line(true));
        return;
    }
    // Running: the newest steps (all when expanded), live thinking, live text, the spinner.
    let limit = if tg.expanded.contains(&turn.id) {
        usize::MAX
    } else {
        6
    };
    flow(out, turn, tg, false, &said, limit);
    // Live thinking: while it streams, or (before any thought arrived) when the owner opened it
    // from the spinner. A persisted thought already shows as its own "Thought for N s" row.
    let key = format!("live:{}", turn.id);
    let open = tg.thinking.contains(&key) != tg.show_thinking;
    let any_thought = turn.steps.iter().any(|s| matches!(s, Step::Thinking(_)));
    if !turn.live_thinking.is_empty() || (open && !any_thought && tg.thinking.contains(&key)) {
        out.push(AeBlock::Thinking {
            key,
            title: "Thinking…".into(),
            text: turn.live_thinking.clone(),
            open,
            live: true,
        });
    }
    if !turn.live_text.is_empty() {
        out.push(AeBlock::Said {
            who: who_of(th, label, ""),
            time: String::new(),
            text: turn.live_text.clone(),
            attachments: Vec::new(),
            streaming: true,
        });
    }
    let (tc, bc) = turn.live_counts();
    out.push(AeBlock::Spinner {
        turn: turn.id.clone(),
        since: turn.started,
        last_ts: turn
            .last_ts
            .max(now - 1.0)
            .min(turn.last_ts.max(turn.started)),
        open_tool: turn.open_tool(),
        steps: tc + bc,
        label: turn.label.clone(),
        activity: String::new(),
    });
}

/// Steps (nested) and messages of a turn in time order; at most `limit` steps (the newest).
fn flow(
    out: &mut Vec<AeBlock>,
    turn: &timeline::Turn,
    tg: &Toggles,
    ended: bool,
    said: &dyn Fn(&timeline::Message) -> AeBlock,
    limit: usize,
) {
    // Nest only the tail that shows (a long running turn has hundreds of steps).
    let from = if limit == usize::MAX {
        0
    } else {
        turn.steps.len().saturating_sub(limit * 3)
    };
    let nested = timeline::nest_steps(&turn.steps[from..]);
    let skip = nested.len().saturating_sub(limit) + from;
    let skip_nested = nested.len().saturating_sub(limit);
    if skip > 0 {
        out.push(AeBlock::Hint(format!(
            "… {skip} earlier steps (click the spinner to show all)"
        )));
    }
    let mut msgs = turn.messages.iter().peekable();
    for (k, (step, children)) in nested.iter().enumerate().skip(skip_nested) {
        while let Some(m) = msgs.peek() {
            if m.ts < step.ts() {
                out.push(said(m));
                msgs.next();
            } else {
                break;
            }
        }
        match step {
            Step::Tool(t) => {
                out.push(tool_block(&turn.id, t, 0, ended, tg));
                for c in children {
                    match c {
                        Step::Tool(ct) => out.push(tool_block(&turn.id, ct, 1, ended, tg)),
                        Step::Thinking(th) => {
                            out.push(thinking_block(format!("{}:{k}:c", turn.id), th, tg))
                        }
                    }
                }
            }
            Step::Thinking(th) => out.push(thinking_block(format!("{}:{k}", turn.id), th, tg)),
        }
    }
    for m in msgs {
        out.push(said(m));
    }
}

/// The selected tool call in full, for the inspector.
pub fn tool_detail(ts: &ThreadState, call_id: &str) -> Option<AeToolDetail> {
    for turn in ts.turns.values() {
        for s in &turn.steps {
            let Step::Tool(t) = s else { continue };
            if t.call_id != call_id {
                continue;
            }
            let input = match timeline::bash_command(t) {
                Some(c) => format!("$ {c}"),
                None => serde_json::to_string_pretty(&t.input).unwrap_or_default(),
            };
            let (output, is_error) = match &t.result {
                Some(r) => (
                    if r.truncated {
                        format!("{}\n(cut)", r.output)
                    } else {
                        r.output.clone()
                    },
                    r.is_error,
                ),
                None => (
                    if turn.running() {
                        "Running…".into()
                    } else {
                        "No result came back.".into()
                    },
                    false,
                ),
            };
            return Some(AeToolDetail {
                call_id: t.call_id.clone(),
                name: format!(
                    "{}({})",
                    timeline::tool_name(t),
                    timeline::tool_line(t).chars().take(60).collect::<String>()
                ),
                state: match &t.result {
                    None => "running".into(),
                    Some(r) if r.is_error => "error".into(),
                    Some(_) => "ok".into(),
                },
                facts: vec![
                    ("Kind".into(), t.kind.clone()),
                    ("Started".into(), clock(t.ts)),
                    ("Call".into(), t.call_id.clone()),
                ],
                input,
                output,
                is_error,
            });
        }
    }
    None
}

/// Open questions (qid, text, options) and image names of a thread, for the inspector.
/// An open question for the inspector: (qid, text, options).
pub type OpenQuestion = (String, String, Vec<String>);

pub fn inspector_lists(ts: &ThreadState) -> (Vec<OpenQuestion>, Vec<String>) {
    let qs = ts
        .open_questions()
        .into_iter()
        .map(|q| (q.qid.clone(), q.question.clone(), q.options.clone()))
        .collect();
    let mut imgs = Vec::new();
    for i in &ts.items {
        match i {
            Item::Message(m) => imgs.extend(
                m.attachments
                    .iter()
                    .filter(|a| a.is_image())
                    .map(|a| a.name.clone()),
            ),
            Item::Turn(id) => {
                if let Some(t) = ts.turns.get(id) {
                    for m in &t.messages {
                        imgs.extend(
                            m.attachments
                                .iter()
                                .filter(|a| a.is_image())
                                .map(|a| a.name.clone()),
                        );
                    }
                    for s in &t.steps {
                        if let Step::Tool(tl) = s {
                            if let Some(r) = &tl.result {
                                imgs.extend(
                                    r.attachments
                                        .iter()
                                        .filter(|a| a.is_image())
                                        .map(|a| a.name.clone()),
                                );
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    (qs, imgs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aetheris_client::Event;
    use serde_json::json;

    fn ev(id: u64, ts: f64, kind: &str, turn: Option<&str>, data: serde_json::Value) -> Event {
        Event {
            id: Some(id),
            ts,
            thread: "main".into(),
            kind: kind.into(),
            turn: turn.map(str::to_string),
            data,
        }
    }

    fn sample() -> ThreadState {
        let mut s = ThreadState::new();
        s.apply(&ev(
            1,
            100.0,
            "message",
            None,
            json!({"role":"user","text":"check the build"}),
        ));
        s.apply(&ev(
            2,
            101.0,
            "turn_start",
            Some("t1"),
            json!({"label":"Aetheris"}),
        ));
        s.apply(&ev(
            3,
            102.0,
            "tool_call",
            Some("t1"),
            json!({"call_id":"a","name":"Bash","kind":"bash","input":{"command":"cargo test"}}),
        ));
        s.apply(&ev(
            4,
            103.0,
            "tool_result",
            Some("t1"),
            json!({"call_id":"a","output":"1\n2\n3\n4\n5\n6"}),
        ));
        s.apply(&ev(
            5,
            104.0,
            "message",
            Some("t1"),
            json!({"role":"assistant","text":"All green."}),
        ));
        s.apply(&ev(
            6,
            105.0,
            "turn_end",
            Some("t1"),
            json!({"seconds":4,"tool_calls":0,"bash_calls":1,"status":"done","cost_usd":0.02}),
        ));
        s
    }

    #[test]
    fn finished_turns_collapse_to_their_summary_and_expand_to_tool_calls() {
        let s = sample();
        let tg = Toggles::default();
        let b = blocks(&s, None, &tg, 200.0);
        assert!(matches!(&b[0], AeBlock::User { seen: true, .. }));
        assert!(
            matches!(&b[1], AeBlock::TurnLine { expanded: false, summary, .. } if summary == "Ran 1 bash script")
        );
        assert!(matches!(&b[2], AeBlock::Said { text, .. } if text == "All green."));
        assert_eq!(b.len(), 3);
        let mut tg = Toggles::default();
        tg.expanded.insert("t1".into());
        let b = blocks(&s, None, &tg, 200.0);
        match &b[1] {
            AeBlock::Tool {
                name,
                arg,
                preview,
                more,
                state,
                ..
            } => {
                assert_eq!(
                    (name.as_str(), arg.as_str(), state.as_str()),
                    ("Bash", "cargo test", "ok")
                );
                assert_eq!(preview.len(), 4);
                assert_eq!(*more, 2);
            }
            other => panic!("{other:?}"),
        }
        assert!(
            matches!(b.last(), Some(AeBlock::TurnLine { expanded: true, foot, .. }) if foot.contains("$0.02"))
        );
        let d = tool_detail(&s, "a").unwrap();
        assert_eq!(d.input, "$ cargo test");
    }

    #[test]
    fn a_running_turn_shows_steps_live_thinking_and_the_spinner() {
        let mut s = ThreadState::new();
        s.apply(&ev(
            2,
            101.0,
            "turn_start",
            Some("t1"),
            json!({"label":"Aetheris"}),
        ));
        s.apply(&ev(
            3,
            102.0,
            "tool_call",
            Some("t1"),
            json!({"call_id":"a","name":"Read","kind":"tool","summary":"src/main.rs"}),
        ));
        s.apply(&Event {
            id: None,
            ts: 103.0,
            thread: "main".into(),
            kind: "thinking_delta".into(),
            turn: Some("t1".into()),
            data: json!({"text":"hmm"}),
        });
        let tg = Toggles {
            show_thinking: true,
            ..Default::default()
        };
        let b = blocks(&s, None, &tg, 104.0);
        assert!(matches!(&b[0], AeBlock::Tool { state, .. } if state == "running"));
        assert!(
            matches!(&b[1], AeBlock::Thinking { live: true, open: true, text, .. } if text == "hmm")
        );
        assert!(matches!(&b[2], AeBlock::Spinner { steps: 1, label, .. } if label == "Aetheris"));
    }

    #[test]
    fn system_inputs_and_their_turns_hide_unless_asked() {
        let mut s = ThreadState::new();
        s.apply(&ev(
            1,
            1.0,
            "message",
            None,
            json!({"role":"system","text":"(system: worker events)"}),
        ));
        s.apply(&ev(2, 2.0, "turn_start", Some("t9"), json!({})));
        s.apply(&ev(3, 3.0, "turn_end", Some("t9"), json!({"seconds":1})));
        assert!(blocks(&s, None, &Toggles::default(), 4.0).is_empty());
        let tg = Toggles {
            show_system: true,
            ..Default::default()
        };
        assert_eq!(blocks(&s, None, &tg, 4.0).len(), 2);
    }
}
