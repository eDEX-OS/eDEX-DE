//! Events → what a thread shows: messages, turns with their activity, questions and notices.
//!
//! A port of the Aetheris web app's `lib/timeline.ts` (the rules the web UI and the Android app
//! share), so eDEX shows a thread exactly the way the website does. Pure: no I/O.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use crate::{Attachment, Event};

/// One tool call of a turn, with its result once it came.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolStep {
    pub call_id: String,
    pub name: String,
    /// `bash`, `tool`, `mcp` or `agent`.
    pub kind: String,
    pub summary: String,
    pub input: Value,
    pub parent: Option<String>,
    pub result: Option<ToolResult>,
    pub ts: f64,
    /// Made from a result whose call is not loaded yet (an older page); the call replaces it.
    pub placeholder: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToolResult {
    pub output: String,
    pub is_error: bool,
    pub truncated: bool,
    pub attachments: Vec<Attachment>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ThinkingStep {
    pub text: String,
    pub seconds: f64,
    pub ts: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Tool(ToolStep),
    Thinking(ThinkingStep),
}

impl Step {
    pub fn ts(&self) -> f64 {
        match self {
            Step::Tool(t) => t.ts,
            Step::Thinking(t) => t.ts,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TurnEnd {
    pub seconds: f64,
    pub thinking_seconds: f64,
    pub tool_calls: u64,
    pub bash_calls: u64,
    /// `done`, `error` or `interrupted`.
    pub status: String,
    pub cost_usd: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Turn {
    pub id: String,
    pub actor: String,
    pub label: String,
    pub started: f64,
    /// The newest event of this turn (deltas too): a quiet open turn has stalled.
    pub last_ts: f64,
    pub steps: Vec<Step>,
    /// Thinking streaming right now, cleared when the block is persisted.
    pub live_thinking: String,
    /// Reply text streaming right now, cleared when its message arrives.
    pub live_text: String,
    pub end: Option<TurnEnd>,
    /// The turn's assistant messages, oldest first.
    pub messages: Vec<Message>,
    /// The smallest persisted event id seen for this turn (paging).
    pub first_id: Option<u64>,
}

impl Turn {
    fn new(id: &str, ts: f64) -> Turn {
        Turn {
            id: id.to_string(),
            actor: String::new(),
            label: String::new(),
            started: ts,
            last_ts: ts,
            steps: Vec::new(),
            live_thinking: String::new(),
            live_text: String::new(),
            end: None,
            messages: Vec::new(),
            first_id: None,
        }
    }

    /// Steps stay in time order: an older page's steps go before the newer ones already shown.
    fn push_step(&mut self, step: Step) {
        let ts = step.ts();
        let i = self
            .steps
            .iter()
            .rposition(|x| x.ts() <= ts)
            .map_or(0, |i| i + 1);
        self.steps.insert(i, step);
    }

    pub fn running(&self) -> bool {
        self.end.is_none()
    }

    /// Counts of a turn still running (from its steps so far): (tool calls, bash calls).
    pub fn live_counts(&self) -> (u64, u64) {
        let mut tools = 0;
        let mut bash = 0;
        for s in &self.steps {
            if let Step::Tool(t) = s {
                if t.kind == "bash" {
                    bash += 1;
                } else {
                    tools += 1;
                }
            }
        }
        (tools, bash)
    }

    /// A tool call without its result yet.
    pub fn open_tool(&self) -> bool {
        self.steps
            .iter()
            .any(|s| matches!(s, Step::Tool(t) if t.result.is_none()))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub key: String,
    pub id: Option<u64>,
    pub ts: f64,
    /// `user`, `assistant` or `system`.
    pub role: String,
    pub text: String,
    pub source: String,
    pub turn: Option<String>,
    pub client_id: Option<String>,
    pub pending: bool,
    pub failed: bool,
    pub urgency: Option<String>,
    pub attachments: Vec<Attachment>,
    /// Group rooms: who wrote it ("Andrew", "Ari", "Launcher (agent)").
    pub sender_tag: Option<String>,
    /// `owner`, `guest`, `guest_agent`, `agent` or `aetheris`.
    pub actor_type: Option<String>,
}

impl Message {
    /// In a room, a message someone other than the owner wrote shows as theirs, not "You".
    pub fn from_others(&self) -> bool {
        matches!(self.actor_type.as_deref(), Some("guest" | "guest_agent"))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    pub qid: String,
    pub worker_id: String,
    pub project: String,
    pub question: String,
    pub options: Vec<String>,
    pub urgency: String,
    pub ts: f64,
    pub answer: Option<String>,
    pub by: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub key: String,
    pub ts: f64,
    pub text: String,
    /// `info`, `warn` or `error`.
    pub level: String,
}

/// One entry of a thread, oldest first. Turn-bound assistant messages live inside their turn.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Message(Message),
    /// A turn, by id (see [`ThreadState::turns`]).
    Turn(String),
    /// A question, by qid (see [`ThreadState::questions`]).
    Question(String),
    Notice(Notice),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ThreadState {
    pub items: Vec<Item>,
    pub turns: HashMap<String, Turn>,
    pub questions: HashMap<String, Question>,
    /// Event ids already applied (dedupe across paging, replay and live).
    pub seen: HashSet<u64>,
    pub oldest_id: Option<u64>,
    pub newest_id: Option<u64>,
    pub more: bool,
    /// Every answer seen, by qid (answer, by): an answer on a newer page arrives before its
    /// question from an older one, and a question paged in again after [`ThreadState::trim`] must
    /// still show as answered (its answer's event id is already seen).
    pub answers: HashMap<String, (String, String)>,
}

fn s(v: &Value, k: &str) -> String {
    v.get(k)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn n(v: &Value, k: &str) -> f64 {
    v.get(k)
        .and_then(Value::as_f64)
        .filter(|x| x.is_finite())
        .unwrap_or(0.0)
}

fn opt(v: &Value, k: &str) -> Option<String> {
    Some(s(v, k)).filter(|x| !x.is_empty())
}

/// Image attachments in an event (at most 16).
pub fn attachments_of(v: Option<&Value>) -> Vec<Attachment> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter(|x| x.get("id").and_then(Value::as_str).is_some())
                .filter_map(|x| serde_json::from_value::<Attachment>(x.clone()).ok())
                .take(16)
                .collect()
        })
        .unwrap_or_default()
}

impl Default for ThreadState {
    fn default() -> ThreadState {
        ThreadState {
            items: Vec::new(),
            turns: HashMap::new(),
            questions: HashMap::new(),
            seen: HashSet::new(),
            oldest_id: None,
            newest_id: None,
            more: true,
            answers: HashMap::new(),
        }
    }
}

impl ThreadState {
    pub fn new() -> ThreadState {
        ThreadState::default()
    }

    fn item_ts(&self, i: &Item) -> f64 {
        match i {
            Item::Message(m) => m.ts,
            Item::Turn(id) => self.turns.get(id).map(|t| t.started).unwrap_or(0.0),
            Item::Question(q) => self.questions.get(q).map(|q| q.ts).unwrap_or(0.0),
            Item::Notice(n) => n.ts,
        }
    }

    /// Items stay in time order; an older page inserts before newer items.
    fn insert_by_ts(&mut self, item: Item) {
        let ts = self.item_ts(&item);
        let mut i = self.items.len();
        while i > 0 && self.item_ts(&self.items[i - 1]) > ts {
            i -= 1;
        }
        self.items.insert(i, item);
    }

    /// The turn `id`, made (at its place in time) when missing.
    fn turn_mut(&mut self, id: &str, ts: f64) -> &mut Turn {
        if !self.turns.contains_key(id) {
            self.turns.insert(id.to_string(), Turn::new(id, ts));
            self.insert_by_ts(Item::Turn(id.to_string()));
        }
        self.turns.get_mut(id).expect("just inserted")
    }

    /// The open turn (the newest without an end), if any.
    pub fn open_turn(&self) -> Option<&Turn> {
        self.items.iter().rev().find_map(|i| match i {
            Item::Turn(id) => self.turns.get(id).filter(|t| t.running()),
            _ => None,
        })
    }

    /// Questions still waiting for an answer, oldest first.
    pub fn open_questions(&self) -> Vec<&Question> {
        self.items
            .iter()
            .filter_map(|i| match i {
                Item::Question(q) => self.questions.get(q).filter(|q| q.answer.is_none()),
                _ => None,
            })
            .collect()
    }

    /// Applies one event.
    pub fn apply(&mut self, e: &Event) {
        self.apply_one(e);
        if let Some(t) = e.turn.as_deref().and_then(|id| self.turns.get_mut(id)) {
            if e.ts > t.last_ts {
                t.last_ts = e.ts;
            }
            if let Some(id) = e.id {
                t.first_id = Some(t.first_id.map_or(id, |f| f.min(id)));
            }
        }
    }

    fn apply_one(&mut self, e: &Event) {
        if let Some(id) = e.id {
            if !self.seen.insert(id) {
                return;
            }
            if self.oldest_id.is_none_or(|o| id < o) {
                self.oldest_id = Some(id);
            }
            if self.newest_id.is_none_or(|o| id > o) {
                self.newest_id = Some(id);
            }
        }
        let d = &e.data;
        let turn = e.turn.clone().filter(|t| !t.is_empty());
        match e.kind.as_str() {
            "message" => {
                let role = match s(d, "role").as_str() {
                    r @ ("user" | "assistant" | "system") => r.to_string(),
                    _ => "assistant".to_string(),
                };
                let m = Message {
                    key: e
                        .id
                        .map(|i| format!("m:{i}"))
                        .unwrap_or_else(|| format!("m:{}", e.ts)),
                    id: e.id,
                    ts: e.ts,
                    role,
                    text: s(d, "text"),
                    source: s(d, "source"),
                    turn: turn.clone(),
                    client_id: opt(d, "client_id"),
                    pending: false,
                    failed: false,
                    urgency: opt(d, "urgency"),
                    attachments: attachments_of(d.get("attachments")),
                    sender_tag: opt(d, "sender_tag"),
                    actor_type: d
                        .get("actor")
                        .and_then(|a| a.get("type"))
                        .and_then(Value::as_str)
                        .filter(|t| {
                            ["owner", "guest", "guest_agent", "agent", "aetheris"].contains(t)
                        })
                        .map(str::to_string),
                };
                // The echo of an optimistic message replaces it.
                if let Some(cid) = &m.client_id {
                    if let Some(i) = self.items.iter().position(|x| {
                        matches!(x, Item::Message(p) if p.pending && p.client_id.as_ref() == Some(cid))
                    }) {
                        self.items.remove(i);
                    }
                }
                match (&turn, m.role.as_str()) {
                    (Some(tid), "assistant") => {
                        let t = self.turn_mut(tid, e.ts);
                        t.messages.push(m);
                        t.messages.sort_by(|a, b| a.ts.total_cmp(&b.ts));
                        t.live_text.clear();
                    }
                    _ => self.insert_by_ts(Item::Message(m)),
                }
            }
            "turn_start" => {
                let Some(tid) = turn else { return };
                if let Some(t) = self.turns.get_mut(&tid) {
                    let actor = s(d, "actor");
                    if !actor.is_empty() {
                        t.actor = actor;
                    }
                    let label = s(d, "label");
                    if !label.is_empty() {
                        t.label = label;
                    }
                    t.started = t.started.min(e.ts);
                    // Re-sort: the turn may have been made late by an earlier-arriving step.
                    if let Some(i) = self
                        .items
                        .iter()
                        .position(|x| matches!(x, Item::Turn(id) if *id == tid))
                    {
                        let it = self.items.remove(i);
                        self.insert_by_ts(it);
                    }
                } else {
                    let mut t = Turn::new(&tid, e.ts);
                    t.actor = s(d, "actor");
                    t.label = s(d, "label");
                    self.turns.insert(tid.clone(), t);
                    self.insert_by_ts(Item::Turn(tid));
                }
            }
            "thinking_delta" => {
                let Some(tid) = turn else { return };
                self.turn_mut(&tid, e.ts)
                    .live_thinking
                    .push_str(&s(d, "text"));
            }
            "text_delta" => {
                let Some(tid) = turn else { return };
                self.turn_mut(&tid, e.ts).live_text.push_str(&s(d, "text"));
            }
            "thinking" => {
                let Some(tid) = turn else { return };
                let t = self.turn_mut(&tid, e.ts);
                t.push_step(Step::Thinking(ThinkingStep {
                    text: s(d, "text"),
                    seconds: n(d, "seconds"),
                    ts: e.ts,
                }));
                t.live_thinking.clear();
            }
            "tool_call" => {
                let Some(tid) = turn else { return };
                let t = self.turn_mut(&tid, e.ts);
                let call_id = s(d, "call_id");
                // A result that came first (a newer page, or live before history) left a placeholder:
                // the call fills it in and keeps the result.
                let earlier = t.steps.iter().position(
                    |x| matches!(x, Step::Tool(t) if t.call_id == call_id && !call_id.is_empty()),
                );
                let result = match earlier {
                    Some(i) => match t.steps.remove(i) {
                        Step::Tool(x) if x.placeholder => x.result,
                        st => {
                            t.steps.insert(i, st);
                            return;
                        }
                    },
                    None => None,
                };
                let kind = match s(d, "kind").as_str() {
                    k @ ("bash" | "tool" | "mcp" | "agent") => k.to_string(),
                    _ => "tool".to_string(),
                };
                let name = Some(s(d, "name"))
                    .filter(|x| !x.is_empty())
                    .unwrap_or_else(|| "tool".into());
                t.push_step(Step::Tool(ToolStep {
                    call_id,
                    name,
                    kind,
                    summary: s(d, "summary"),
                    input: d
                        .get("input")
                        .cloned()
                        .unwrap_or(Value::Object(Default::default())),
                    parent: opt(d, "parent"),
                    result,
                    ts: e.ts,
                    placeholder: false,
                }));
            }
            "tool_result" => {
                let Some(tid) = turn else { return };
                let t = self.turn_mut(&tid, e.ts);
                let call_id = s(d, "call_id");
                let result = ToolResult {
                    output: s(d, "output"),
                    is_error: d.get("is_error").and_then(Value::as_bool) == Some(true),
                    truncated: d.get("truncated").and_then(Value::as_bool) == Some(true),
                    attachments: attachments_of(d.get("attachments")),
                };
                let step = t.steps.iter_mut().find_map(|st| match st {
                    Step::Tool(x) if x.call_id == call_id => Some(x),
                    _ => None,
                });
                match step {
                    Some(x) => x.result = Some(result),
                    // Its call is older than what is loaded so far: keep the result until it comes.
                    None if !call_id.is_empty() => t.push_step(Step::Tool(ToolStep {
                        call_id,
                        name: "tool".into(),
                        kind: "tool".into(),
                        summary: String::new(),
                        input: Value::Object(Default::default()),
                        parent: None,
                        result: Some(result),
                        ts: e.ts,
                        placeholder: true,
                    })),
                    None => {}
                }
            }
            "turn_end" => {
                let Some(tid) = turn else { return };
                let t = self.turn_mut(&tid, e.ts);
                let status = match s(d, "status").as_str() {
                    st @ ("done" | "error" | "interrupted") => st.to_string(),
                    _ => "done".to_string(),
                };
                t.end = Some(TurnEnd {
                    seconds: n(d, "seconds"),
                    thinking_seconds: n(d, "thinking_seconds"),
                    tool_calls: n(d, "tool_calls") as u64,
                    bash_calls: n(d, "bash_calls") as u64,
                    status,
                    cost_usd: d.get("cost_usd").and_then(Value::as_f64),
                });
                t.live_thinking.clear();
                t.live_text.clear();
            }
            "question" => {
                let qid = s(d, "qid");
                if qid.is_empty() || self.questions.contains_key(&qid) {
                    return;
                }
                let q = Question {
                    qid: qid.clone(),
                    worker_id: s(d, "worker_id"),
                    project: s(d, "project"),
                    question: s(d, "question"),
                    options: d
                        .get("options")
                        .and_then(Value::as_array)
                        .map(|o| {
                            o.iter()
                                .filter_map(|x| x.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default(),
                    urgency: opt(d, "urgency").unwrap_or_else(|| "normal".into()),
                    ts: e.ts,
                    answer: self.answers.get(&qid).map(|(a, _)| a.clone()),
                    by: self.answers.get(&qid).map(|(_, b)| b.clone()),
                };
                self.questions.insert(qid.clone(), q);
                self.insert_by_ts(Item::Question(qid));
            }
            "question_answered" => {
                let qid = s(d, "qid");
                if qid.is_empty() {
                    return;
                }
                let answer = s(d, "answer");
                let by = opt(d, "by").unwrap_or_else(|| "owner".into());
                if let Some(q) = self.questions.get_mut(&qid) {
                    q.answer = Some(answer.clone());
                    q.by = Some(by.clone());
                }
                self.answers.insert(qid, (answer, by));
            }
            "notice" => {
                let level = match s(d, "level").as_str() {
                    l @ ("info" | "warn" | "error") => l.to_string(),
                    _ => "info".to_string(),
                };
                let key =
                    e.id.map(|i| format!("n:{i}"))
                        .unwrap_or_else(|| format!("n:{}", e.ts));
                self.insert_by_ts(Item::Notice(Notice {
                    key,
                    ts: e.ts,
                    text: s(d, "text"),
                    level,
                }));
            }
            _ => {}
        }
    }

    /// A message the owner just sent, shown until its echo (same client id) arrives.
    pub fn add_pending(
        &mut self,
        text: &str,
        client_id: &str,
        ts: f64,
        attachments: Vec<Attachment>,
    ) {
        self.items.push(Item::Message(Message {
            key: format!("p:{client_id}"),
            id: None,
            ts,
            role: "user".into(),
            text: text.to_string(),
            source: "app".into(),
            turn: None,
            client_id: Some(client_id.to_string()),
            pending: true,
            failed: false,
            urgency: None,
            attachments,
            sender_tag: None,
            actor_type: None,
        }));
    }

    pub fn mark_failed(&mut self, client_id: &str) {
        for i in &mut self.items {
            if let Item::Message(m) = i {
                if m.pending && m.client_id.as_deref() == Some(client_id) {
                    m.failed = true;
                }
            }
        }
    }

    /// Keep at most `max` items (the oldest go; their turns and questions too).
    pub fn trim(&mut self, max: usize) {
        if self.items.len() <= max {
            return;
        }
        let gone: Vec<Item> = self.items.drain(..self.items.len() - max).collect();
        for g in gone {
            match g {
                Item::Turn(id) => {
                    self.turns.remove(&id);
                }
                Item::Question(q) => {
                    self.questions.remove(&q);
                }
                _ => {}
            }
        }
        // Paging restarts below what is left, and those ids may come again.
        let first = self
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Message(m) => m.id,
                Item::Turn(id) => self.turns.get(id).and_then(|t| t.first_id),
                Item::Notice(n) => n.key.strip_prefix("n:").and_then(|k| k.parse().ok()),
                Item::Question(_) => None,
            })
            .min();
        if let Some(f) = first {
            self.oldest_id = Some(f);
            self.seen.retain(|i| *i >= f);
        }
        self.more = true;
    }
}

fn plural(n: u64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// "1 s", "12 s", "1 min 4 s".
pub fn fmt_seconds(sec: f64) -> String {
    let s = sec.round().max(1.0) as u64;
    if s < 60 {
        return format!("{s} s");
    }
    let (m, r) = (s / 60, s % 60);
    if r > 0 {
        format!("{m} min {r} s")
    } else {
        format!("{m} min")
    }
}

/// The collapsed line of a finished turn: "Thought for 12 s, ran 3 tool calls and 1 bash script".
pub fn turn_summary(end: &TurnEnd) -> String {
    let mut ran = Vec::new();
    if end.tool_calls > 0 {
        ran.push(plural(end.tool_calls, "tool call", "tool calls"));
    }
    if end.bash_calls > 0 {
        ran.push(plural(end.bash_calls, "bash script", "bash scripts"));
    }
    let ran = ran.join(" and ");
    let thought = if end.thinking_seconds > 0.0 {
        format!("Thought for {}", fmt_seconds(end.thinking_seconds))
    } else {
        String::new()
    };
    let mut out = match (thought.is_empty(), ran.is_empty()) {
        (false, false) => format!("{thought}, ran {ran}"),
        (false, true) => thought,
        (true, false) => format!("Ran {ran}"),
        (true, true) => format!("Worked for {}", fmt_seconds(end.seconds)),
    };
    match end.status.as_str() {
        "interrupted" => out.push_str(" · interrupted"),
        "error" => out.push_str(" · failed"),
        _ => {}
    }
    out
}

/// Claude Code's whimsical gerunds; "Combobulating" first.
pub const GERUNDS: [&str; 12] = [
    "Combobulating",
    "Pondering",
    "Noodling",
    "Percolating",
    "Ruminating",
    "Cogitating",
    "Mulling",
    "Tinkering",
    "Synthesizing",
    "Marinating",
    "Brewing",
    "Untangling",
];

pub fn gerund_at(elapsed: f64) -> &'static str {
    GERUNDS[((elapsed.max(0.0) / 8.0) as usize) % GERUNDS.len()]
}

/// Claude Code's spinner glyphs.
pub const FRAMES: [&str; 10] = ["·", "✢", "✳", "✶", "✻", "✽", "✻", "✶", "✳", "✢"];

/// A running turn with no new events for this long stops claiming progress.
pub const STALL_S: f64 = 120.0;

/// "Waiting on a tool…" / "Stalled?" for a quiet open turn, else `None`.
pub fn stall_text(last_ts: f64, open_tool: bool, now: f64) -> Option<&'static str> {
    if now - last_ts < STALL_S {
        None
    } else if open_tool {
        Some("Waiting on a long tool call…")
    } else {
        Some("No news for a while…")
    }
}

/// The one-line form of a tool call when the backend sent no summary.
pub fn tool_line(t: &ToolStep) -> String {
    if !t.summary.is_empty() {
        return t.summary.clone();
    }
    for k in [
        "description",
        "command",
        "file_path",
        "pattern",
        "url",
        "query",
        "prompt",
    ] {
        if let Some(v) = t.input.get(k).and_then(Value::as_str) {
            return v
                .lines()
                .next()
                .unwrap_or_default()
                .chars()
                .take(140)
                .collect();
        }
    }
    String::new()
}

/// The command of a bash call, if it has one.
pub fn bash_command(t: &ToolStep) -> Option<String> {
    t.input
        .get("command")
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// The display name of a tool: "Bash", or `mcp__pass__get` → "pass · get".
pub fn tool_name(t: &ToolStep) -> String {
    if t.kind == "bash" {
        return "Bash".into();
    }
    if let Some(rest) = t.name.strip_prefix("mcp__") {
        if let Some((server, tool)) = rest.split_once("__") {
            return format!("{server} · {tool}");
        }
    }
    t.name.clone()
}

/// Sub-agent calls nest under the call that started them: (top-level step, its children).
pub fn nest_steps(steps: &[Step]) -> Vec<(Step, Vec<Step>)> {
    let mut top: Vec<(Step, Vec<Step>)> = Vec::new();
    let mut by_call: HashMap<String, usize> = HashMap::new();
    for st in steps {
        if let Step::Tool(t) = st {
            if let Some(i) = t.parent.as_ref().and_then(|p| by_call.get(p)) {
                top[*i].1.push(st.clone());
                continue;
            }
            by_call.insert(t.call_id.clone(), top.len());
        }
        top.push((st.clone(), Vec::new()));
    }
    top
}

/// The first `max` lines of an output and how many more there are.
pub fn output_preview(out: &str, max: usize) -> (Vec<String>, usize) {
    let mut it = out.trim_end_matches('\n').lines();
    let shown: Vec<String> = it.by_ref().take(max).map(str::to_string).collect();
    (shown, it.count())
}

/// "now", "4m", "3h", "2d".
pub fn ago(ts: f64, now: f64) -> String {
    let s = (now - ts).max(0.0);
    if s < 60.0 {
        "now".into()
    } else if s < 3600.0 {
        format!("{}m", (s / 60.0) as u64)
    } else if s < 86400.0 {
        format!("{}h", (s / 3600.0) as u64)
    } else {
        format!("{}d", (s / 86400.0) as u64)
    }
}

/// A one-line preview of markdown: no markers, one space between words.
pub fn plain(md: &str) -> String {
    let mut out = String::new();
    let mut in_fence = false;
    for line in md.lines() {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
            out.push(' ');
            continue;
        }
        if in_fence {
            continue;
        }
        let l = line.trim_start();
        let l = l
            .strip_prefix("- ")
            .or_else(|| l.strip_prefix("+ "))
            .unwrap_or(l);
        out.push_str(l);
        out.push(' ');
    }
    let cleaned: String = out
        .chars()
        .filter(|c| !matches!(c, '*' | '_' | '`' | '#' | '>' | '|'))
        .collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ev(id: u64, ts: f64, kind: &str, turn: Option<&str>, data: Value) -> Event {
        Event {
            id: Some(id),
            ts,
            thread: "main".into(),
            kind: kind.into(),
            turn: turn.map(str::to_string),
            data,
        }
    }

    #[test]
    fn a_turn_collects_steps_results_and_its_reply() {
        let mut s = ThreadState::new();
        s.apply(&ev(
            1,
            1.0,
            "message",
            None,
            json!({"role":"user","text":"hi","client_id":"c1"}),
        ));
        s.apply(&ev(
            2,
            2.0,
            "turn_start",
            Some("t1"),
            json!({"actor":"aetheris","label":"Aetheris"}),
        ));
        s.apply(&ev(3, 3.0, "tool_call", Some("t1"), json!({"call_id":"a","name":"Bash","kind":"bash","summary":"ls","input":{"command":"ls -la"}})));
        s.apply(&ev(
            4,
            4.0,
            "tool_result",
            Some("t1"),
            json!({"call_id":"a","output":"x\ny","is_error":false}),
        ));
        s.apply(&ev(
            5,
            5.0,
            "message",
            Some("t1"),
            json!({"role":"assistant","text":"done"}),
        ));
        assert!(s.open_turn().is_some());
        s.apply(&ev(6, 6.0, "turn_end", Some("t1"), json!({"seconds":5,"thinking_seconds":2,"tool_calls":0,"bash_calls":1,"status":"done","cost_usd":0.01})));
        assert_eq!(s.items.len(), 2);
        let t = &s.turns["t1"];
        assert_eq!(t.messages.len(), 1);
        assert_eq!(t.label, "Aetheris");
        let Step::Tool(tool) = &t.steps[0] else {
            panic!()
        };
        assert_eq!(tool.result.as_ref().unwrap().output, "x\ny");
        assert_eq!(bash_command(tool).as_deref(), Some("ls -la"));
        assert_eq!(
            turn_summary(t.end.as_ref().unwrap()),
            "Thought for 2 s, ran 1 bash script"
        );
        assert!(s.open_turn().is_none());
    }

    #[test]
    fn a_result_before_its_call_keeps_the_result_and_the_order() {
        // An older page (or live events before history): the result arrives before its call.
        let mut s = ThreadState::new();
        s.apply(&ev(
            9,
            9.0,
            "tool_result",
            Some("t1"),
            json!({"call_id":"b","output":"two"}),
        ));
        s.apply(&ev(
            10,
            10.0,
            "turn_end",
            Some("t1"),
            json!({"status":"done"}),
        ));
        s.apply(&ev(
            4,
            4.0,
            "tool_result",
            Some("t1"),
            json!({"call_id":"a","output":"one"}),
        ));
        s.apply(&ev(
            3,
            3.0,
            "tool_call",
            Some("t1"),
            json!({"call_id":"a","name":"Bash","kind":"bash","input":{"command":"ls"}}),
        ));
        s.apply(&ev(
            8,
            8.0,
            "tool_call",
            Some("t1"),
            json!({"call_id":"b","name":"Read","kind":"tool"}),
        ));
        s.apply(&ev(
            2,
            2.0,
            "thinking",
            Some("t1"),
            json!({"text":"hm","seconds":1}),
        ));
        let t = &s.turns["t1"];
        let got: Vec<(String, Option<String>, bool)> = t
            .steps
            .iter()
            .map(|st| match st {
                Step::Tool(x) => (
                    x.name.clone(),
                    x.result.as_ref().map(|r| r.output.clone()),
                    x.placeholder,
                ),
                Step::Thinking(x) => (x.text.clone(), None, false),
            })
            .collect();
        assert_eq!(
            got,
            vec![
                ("hm".into(), None, false),
                ("Bash".into(), Some("one".into()), false),
                ("Read".into(), Some("two".into()), false),
            ]
        );
        assert!(!t.open_tool());
    }

    #[test]
    fn replays_are_deduplicated_and_pending_messages_replaced() {
        let mut s = ThreadState::new();
        s.add_pending("hello", "c9", 1.0, vec![]);
        let e = ev(
            7,
            1.5,
            "message",
            None,
            json!({"role":"user","text":"hello","client_id":"c9"}),
        );
        s.apply(&e);
        s.apply(&e);
        assert_eq!(s.items.len(), 1);
        assert!(matches!(&s.items[0], Item::Message(m) if !m.pending && m.id == Some(7)));
    }

    #[test]
    fn older_pages_insert_in_time_order() {
        let mut s = ThreadState::new();
        s.apply(&ev(10, 10.0, "notice", None, json!({"text":"late"})));
        s.apply(&ev(
            3,
            3.0,
            "notice",
            None,
            json!({"text":"early","level":"warn"}),
        ));
        assert!(matches!(&s.items[0], Item::Notice(n) if n.text == "early" && n.level == "warn"));
    }

    #[test]
    fn questions_and_answers() {
        let mut s = ThreadState::new();
        s.apply(&ev(
            1,
            1.0,
            "question",
            None,
            json!({"qid":"q1","question":"Ship?","options":["Yes","No"],"project":"edex"}),
        ));
        assert_eq!(s.open_questions().len(), 1);
        s.apply(&ev(
            2,
            2.0,
            "question_answered",
            None,
            json!({"qid":"q1","answer":"Yes"}),
        ));
        assert!(s.open_questions().is_empty());
        assert_eq!(s.questions["q1"].by.as_deref(), Some("owner"));
    }

    #[test]
    fn an_answer_on_a_newer_page_still_closes_its_question() {
        let q = |id| {
            ev(
                id,
                1.0,
                "question",
                None,
                json!({"qid":"q1","question":"Ship?"}),
            )
        };
        let mut s = ThreadState::new();
        // The newest page holds only the answer; the question comes with the older page.
        s.apply(&ev(
            9,
            5.0,
            "question_answered",
            None,
            json!({"qid":"q1","answer":"No","by":"Ari"}),
        ));
        s.apply(&q(1));
        assert!(s.open_questions().is_empty());
        assert_eq!(s.questions["q1"].answer.as_deref(), Some("No"));
        assert_eq!(s.questions["q1"].by.as_deref(), Some("Ari"));
        // Trimmed away and paged in again: still answered.
        s.apply(&ev(10, 6.0, "notice", None, json!({"text":"x"})));
        s.trim(1);
        assert!(s.questions.is_empty());
        s.apply(&q(1));
        assert!(s.open_questions().is_empty());
    }

    #[test]
    fn summaries_and_helpers_match_the_web() {
        let end = |th: f64, tc: u64, bc: u64, st: &str| TurnEnd {
            seconds: 61.0,
            thinking_seconds: th,
            tool_calls: tc,
            bash_calls: bc,
            status: st.into(),
            cost_usd: None,
        };
        assert_eq!(
            turn_summary(&end(0.0, 0, 0, "done")),
            "Worked for 1 min 1 s"
        );
        assert_eq!(
            turn_summary(&end(0.0, 3, 0, "interrupted")),
            "Ran 3 tool calls · interrupted"
        );
        assert_eq!(
            turn_summary(&end(12.0, 1, 2, "error")),
            "Thought for 12 s, ran 1 tool call and 2 bash scripts · failed"
        );
        assert_eq!(fmt_seconds(120.0), "2 min");
        assert_eq!(gerund_at(0.0), "Combobulating");
        assert_eq!(gerund_at(9.0), "Pondering");
        assert_eq!(ago(100.0, 100.0 + 3700.0), "1h");
        assert_eq!(
            plain("**Hi** `x`\n- item\n```\ncode\n```\n> q"),
            "Hi x item q"
        );
    }

    #[test]
    fn sub_agent_calls_nest() {
        let mk = |id: &str, parent: Option<&str>| {
            Step::Tool(ToolStep {
                call_id: id.into(),
                name: "Task".into(),
                kind: "agent".into(),
                summary: String::new(),
                input: json!({"description":"look"}),
                parent: parent.map(str::to_string),
                result: None,
                ts: 0.0,
                placeholder: false,
            })
        };
        let tree = nest_steps(&[mk("a", None), mk("b", Some("a")), mk("c", None)]);
        assert_eq!(tree.len(), 2);
        assert_eq!(tree[0].1.len(), 1);
        let Step::Tool(t) = &tree[0].0 else { panic!() };
        assert_eq!(tool_line(t), "look");
        assert_eq!(
            tool_name(&ToolStep {
                name: "mcp__pass__get".into(),
                ..t.clone()
            }),
            "pass · get"
        );
    }
}
