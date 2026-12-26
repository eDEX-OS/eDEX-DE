//! The Aetheris app's Settings screen: the website's Settings (the app, devices and pairing,
//! guests and groups, permissions, the audit log, signing in, this instance) plus this desktop's
//! own Aetheris options, as a tabbed form inside the app.
//!
//! The owner sections call the very endpoints the website's Settings pages call (see
//! `docs/aetheris-owner-settings-spec.md`); they need the `admin` ("Owner settings") grant on
//! this desktop. Controls get ids from their position (see [`ids`]); a table built alongside the
//! form maps each id to an [`Action`]. Secrets the server hands out once (invite links, agent
//! tokens, pairing codes) are shown with a COPY button and never logged.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use aetheris_client::{admin, Client};
use platform::Platform;
use serde::Deserialize;
use serde_json::{json, Value};
use ui::form::{Control, Form, ListItem};

use super::{build::*, Change};
use crate::{aetheris::AeEvent, app::App, events::AppEvent};

pub const TABS: [&str; 8] = [
    "The app",
    "Devices",
    "Guests & groups",
    "Permissions",
    "Audit log",
    "Signing in",
    "This instance",
    "This desktop",
];
pub const TAB_APP: usize = 0;
pub const TAB_DEVICES: usize = 1;
pub const TAB_GUESTS: usize = 2;
pub const TAB_PERMS: usize = 3;
pub const TAB_AUDIT: usize = 4;
pub const TAB_SIGNIN: usize = 5;
pub const TAB_INSTANCE: usize = 6;
pub const TAB_DESKTOP: usize = 7;

/// The website's app settings (`GET/PUT /api/settings`) in its order.
const APP_KEYS: [(&str, &str); 6] = [
    ("voiceReplies", "Voice replies"),
    ("dictation", "Dictation"),
    ("showThinking", "Show thinking while it runs"),
    ("notifyQuestions", "Notify me about questions"),
    ("notifyMessages", "Notify me about messages"),
    ("notifyMilestones", "Notify me about milestones"),
];

const TTL_DAYS: [Option<u32>; 4] = [None, Some(30), Some(90), Some(365)];
const MODES: [&str; 3] = ["allow", "ask", "deny"];
/// A pairing code is valid this long (the server's limit).
const PAIR_VALID: Duration = Duration::from_secs(600);
/// The device list refreshes this often while the Devices tab is on screen (presence dots).
const DEVICES_EVERY: Duration = Duration::from_secs(10);
const AUDIT_PAGE: u32 = 200;

fn action_hint(a: &str) -> &'static str {
    match a {
        "answer" => "read the repo, explain, answer",
        "edit" => "change files, commit on a branch",
        "push" => "push, open PRs, merge",
        "deploy" => "releases, deploys, servers",
        "outward" => "contact anyone, publish, email",
        "spend" => "anything that costs money",
        "new_work" => "start new work, wake a paused agent",
        _ => "",
    }
}

/// Control ids: fixed ones for the page-level controls, the rest derived from list positions
/// (kept below 2^16: the form's hit ids carry a list row index in their top byte). The range
/// 3000..3100 belongs to the "This desktop" tab ([`super::aetheris`]).
pub mod ids {
    pub const OPEN_WEB: u32 = 1;
    pub const COPY_SECRET: u32 = 2;
    pub const DISMISS_SECRET: u32 = 3;
    pub const RELOAD: u32 = 4;
    pub const APP: u32 = 100;
    pub const PAIR_KIND: u32 = 200;
    pub const PAIR_TTL: u32 = 201;
    pub const PAIR: u32 = 202;
    pub const COPY_CODE: u32 = 203;
    pub const COPY_LINK: u32 = 204;
    pub const NEW_GROUP: u32 = 300;
    pub const CREATE_GROUP: u32 = 301;
    pub const NEW_GUEST: u32 = 400;
    pub const NEW_GUEST_EMAIL: u32 = 401;
    pub const NEW_GUEST_GROUPS: u32 = 402;
    pub const CREATE_GUEST: u32 = 403;
    pub const AUDIT_GUEST: u32 = 500;
    pub const AUDIT_GROUP: u32 = 501;
    pub const AUDIT_REFRESH: u32 = 502;
    pub const AUDIT_OLDER: u32 = 503;
    pub const AUDIT_ROWS: u32 = 504;

    pub const MAX_DEVICES: usize = 100;
    pub const MAX_GROUPS: usize = 100;
    pub const MAX_GUESTS: usize = 200;
    pub const MAX_MEMBERS: usize = 63;

    pub fn device(i: usize, slot: u32) -> u32 {
        4000 + i as u32 * 10 + slot
    }
    pub fn group(i: usize, slot: u32) -> u32 {
        5000 + i as u32 * 20 + slot
    }
    pub fn guest(i: usize, slot: u32) -> u32 {
        7000 + i as u32 * 20 + slot
    }
    /// Group `g`, column `col` (0: group default, then members), action `a`.
    pub fn perm(g: usize, col: usize, a: usize) -> u32 {
        12000 + g as u32 * 512 + col as u32 * 8 + a as u32
    }
}

/// What a control does.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    OpenWebsite,
    CopySecret,
    DismissSecret,
    Reload,
    SetSetting(&'static str),
    PairKind,
    PairTtl,
    Pair,
    CopyPairCode,
    CopyPairLink,
    Unpair(u64),
    Grant(u64, &'static str),
    NewGroupName,
    CreateGroup,
    GroupName(String),
    GroupRename(String),
    /// A list of agent choices: the row's button adds or removes it.
    GroupAgents(String),
    GroupAgentKey(String),
    GroupAddAgent(String),
    GroupParent(String),
    GroupDefault(String),
    GroupRules(String),
    GroupSaveRules(String),
    GroupSync(String),
    GroupDelete(String),
    NewGuestName,
    NewGuestEmail,
    NewGuestGroups,
    CreateGuest,
    GuestGroups(u64),
    GuestInvite(u64),
    GuestRevokeInvite(u64),
    GuestSuspend(u64),
    GuestReactivate(u64),
    GuestRevoke(u64),
    /// A guest's agent tokens: the row's button revokes it ([`Action::TokenRevoke`]).
    GuestTokens(u64),
    TokenRevoke(u64),
    TokenName(u64),
    TokenGroups(u64),
    TokenTtl(u64),
    TokenCreate(u64),
    Permission {
        gid: String,
        subject: String,
        perm: String,
    },
    AuditGuest,
    AuditGroup,
    AuditRefresh,
    AuditOlder,
}

impl Action {
    /// Text fields: what is typed is kept as a draft until a button sends it.
    fn is_text(&self) -> bool {
        matches!(
            self,
            Action::NewGroupName
                | Action::GroupName(_)
                | Action::GroupAgentKey(_)
                | Action::GroupRules(_)
                | Action::NewGuestName
                | Action::NewGuestEmail
                | Action::TokenName(_)
                | Action::TokenTtl(_)
        )
    }

    /// Destructive: the first click turns the button into "CONFIRM …".
    fn destructive(&self) -> bool {
        matches!(
            self,
            Action::Unpair(_)
                | Action::GroupDelete(_)
                | Action::GuestRevoke(_)
                | Action::TokenRevoke(_)
        )
    }
}

// ---------------------------------------------------------------------------------------------
// Model
// ---------------------------------------------------------------------------------------------

/// One server answer the screen shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Load {
    #[default]
    Idle,
    Loading,
    Ready(Value),
    /// The server wants the `admin` grant first.
    Grant,
    Failed(String),
}

impl Load {
    fn ready(&self) -> Option<&Value> {
        match self {
            Load::Ready(v) => Some(v),
            _ => None,
        }
    }
}

/// A secret shown once (invite link, agent token), on the tab that made it.
#[derive(Clone, PartialEq)]
pub struct Secret {
    pub tab: usize,
    pub title: String,
    pub value: String,
}

/// A fresh pairing code.
#[derive(Clone, PartialEq)]
pub struct PairShown {
    pub code: String,
    pub link: String,
    pub desktop: bool,
    pub at: Instant,
}

/// The screen's state (on the app; the form is rebuilt from it).
#[derive(Default)]
pub struct Model {
    pub settings: Load,
    pub devices: Load,
    pub admin: Load,
    pub instance: Load,
    pub audit: Load,
    /// The last audit page was full (there may be older rows).
    pub audit_more: bool,
    /// Bumped by every fresh audit load (filter, refresh): answers for an older one are dropped.
    pub audit_gen: u64,
    /// An "Older" page is on its way (a second click would append the same page twice).
    pub audit_older_busy: bool,
    pub audit_guest: usize,
    pub audit_group: usize,
    /// This desktop's own device (id, name), from `/api/device/me`.
    pub me: Option<(u64, String)>,
    pub secret: Option<Secret>,
    pub pair: Option<PairShown>,
    pub pair_kind: usize,
    pub pair_ttl: usize,
    /// The destructive action waiting for its CONFIRM click.
    pub confirm: Option<Action>,
    /// Typed text per field, until sent.
    pub drafts: HashMap<Action, String>,
    /// Picked groups for the new guest and for new agent tokens.
    pub picks: HashMap<Action, Vec<String>>,
    /// Control id → action for the form on screen.
    pub actions: Vec<(u32, Action)>,
    devices_at: Option<Instant>,
    devices_busy: bool,
}

impl Model {
    fn draft(&self, a: &Action) -> Option<&str> {
        self.drafts.get(a).map(String::as_str)
    }

    /// Whether `a` (with `ch`) asks for a CONFIRM click first: the destructive buttons, and
    /// taking "Owner settings" away from this desktop itself (it can't be given back from here:
    /// that needs the passkey on the website).
    fn needs_confirm(&self, a: &Action, ch: &Change) -> bool {
        a.destructive()
            || matches!(
                (a, ch),
                (Action::Grant(id, admin::ADMIN_SCOPE), Change::Toggle(false))
                    if self.me.as_ref().map(|(me, _)| *me) == Some(*id)
            )
    }

    /// An audit page arrived (`gen`: the load it answers). Answers for a load that a newer one
    /// replaced are dropped, so an "Older" page never lands under another filter's rows.
    fn audit_result(&mut self, gen: u64, append: bool, r: Result<Value, Fail>) {
        if gen != self.audit_gen {
            return;
        }
        if append {
            self.audit_older_busy = false;
        }
        match r {
            Ok(v) => {
                let rows = v
                    .get("rows")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                if append {
                    let Some(mut all) = self
                        .audit
                        .ready()
                        .and_then(|v| v.get("rows"))
                        .and_then(Value::as_array)
                        .cloned()
                    else {
                        return;
                    };
                    self.audit_more = rows.len() >= AUDIT_PAGE as usize;
                    all.extend(rows);
                    self.audit = Load::Ready(json!({ "rows": all }));
                } else {
                    self.audit_more = rows.len() >= AUDIT_PAGE as usize;
                    self.audit = Load::Ready(v);
                }
            }
            Err(f) => {
                tracing::warn!("aetheris settings: audit: {}", f.msg);
                self.audit = if f.grant {
                    Load::Grant
                } else {
                    Load::Failed(f.msg)
                };
            }
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Member {
    pub id: u64,
    pub name: String,
    pub status: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct SyncState {
    pub ok: bool,
    pub at: f64,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Group {
    pub id: String,
    pub name: String,
    pub rules: String,
    pub default_agent: Option<String>,
    pub parent_id: Option<String>,
    pub agents: Vec<String>,
    pub members: Vec<Member>,
    pub permissions: HashMap<String, HashMap<String, String>>,
    pub sync: Option<SyncState>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Token {
    pub id: u64,
    pub name: String,
    pub status: String,
    pub groups: Vec<String>,
    pub last_used: Option<f64>,
    pub expires_at: Option<f64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Invite {
    pub expires_at: f64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Guest {
    pub id: u64,
    pub name: String,
    pub email: Option<String>,
    pub status: String,
    pub last_seen: Option<f64>,
    pub has_password: bool,
    pub passkeys: u32,
    pub groups: Vec<String>,
    pub invite: Option<Invite>,
    pub tokens: Vec<Token>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Project {
    pub project: String,
    pub title: String,
    pub archived: bool,
}

/// `GET /api/guests`: the Guests & groups page's whole state.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct AdminState {
    pub groups: Vec<Group>,
    pub guests: Vec<Guest>,
    pub projects: Vec<Project>,
    pub actions: Vec<String>,
    pub builtin: HashMap<String, String>,
    pub clashes: Vec<String>,
}

pub fn admin_state(v: &Value) -> AdminState {
    serde_json::from_value(v.clone()).unwrap_or_default()
}

impl AdminState {
    fn group(&self, gid: &str) -> Option<&Group> {
        self.groups.iter().find(|g| g.id == gid)
    }
    fn guest(&self, id: u64) -> Option<&Guest> {
        self.guests.iter().find(|g| g.id == id)
    }
    fn group_name<'a>(&'a self, gid: &'a str) -> &'a str {
        self.group(gid).map(|g| g.name.as_str()).unwrap_or(gid)
    }
    /// A group's agent choices: the live projects plus whatever it already has.
    fn agent_choices(&self, g: &Group) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for p in self.projects.iter().filter(|p| !p.archived) {
            if !out.contains(&p.project) {
                out.push(p.project.clone());
            }
        }
        for a in &g.agents {
            if !out.contains(a) {
                out.push(a.clone());
            }
        }
        out
    }
    fn project_title<'a>(&'a self, key: &'a str) -> Option<&'a str> {
        self.projects.iter().find(|p| p.project == key).map(|p| {
            if p.title.is_empty() {
                key
            } else {
                p.title.as_str()
            }
        })
    }
    /// The group's permission columns: the group default, then each member guest.
    fn columns(&self, g: &Group) -> Vec<(String, String)> {
        let mut cols = vec![("default".to_string(), "Group default".to_string())];
        for m in self.guests.iter().filter(|x| x.groups.contains(&g.id)) {
            cols.push((format!("guest:{}", m.id), m.name.clone()));
        }
        cols
    }
    fn actions(&self) -> Vec<String> {
        if self.actions.is_empty() {
            [
                "answer", "edit", "push", "deploy", "outward", "spend", "new_work",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect()
        } else {
            self.actions.clone()
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Formatting
// ---------------------------------------------------------------------------------------------

fn local(ts: f64) -> Option<chrono::DateTime<chrono::Local>> {
    chrono::DateTime::from_timestamp(ts as i64, 0).map(|d| d.with_timezone(&chrono::Local))
}

/// "Mar 4, 2026", or "never".
fn date(ts: Option<f64>) -> String {
    ts.filter(|t| *t > 0.0)
        .and_then(local)
        .map(|d| d.format("%b %-d, %Y").to_string())
        .unwrap_or_else(|| "never".into())
}

/// "Mar 4, 14:05", or "never".
fn when(ts: Option<f64>) -> String {
    ts.filter(|t| *t > 0.0)
        .and_then(local)
        .map(|d| d.format("%b %-d, %H:%M").to_string())
        .unwrap_or_else(|| "never".into())
}

/// "ABCD EFGH".
pub fn spaced_code(code: &str) -> String {
    let chars: Vec<char> = code.chars().collect();
    if chars.len() <= 4 {
        return code.to_string();
    }
    let (a, b) = chars.split_at(4);
    format!(
        "{} {}",
        a.iter().collect::<String>(),
        b.iter().collect::<String>()
    )
}

fn grant_text(me: Option<&(u64, String)>) -> String {
    let name = me
        .map(|(_, n)| n.as_str())
        .filter(|n| !n.is_empty())
        .unwrap_or("this desktop");
    format!(
        "Grant “Owner settings” to this desktop on the website (Settings → Devices → {name} → Owner settings), then reopen this tab."
    )
}

fn str_of<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

// ---------------------------------------------------------------------------------------------
// Building the form
// ---------------------------------------------------------------------------------------------

/// What the builder needs from outside the model.
pub struct Ctx {
    pub paired: bool,
    /// The instance's address (no trailing slash).
    pub site: String,
}

struct B {
    form: Form,
    title: String,
    cur: Vec<Control>,
    actions: Vec<(u32, Action)>,
}

impl B {
    fn new() -> B {
        B {
            form: Form::default(),
            title: String::new(),
            cur: Vec::new(),
            actions: Vec::new(),
        }
    }
    fn section(&mut self, title: impl Into<String>) {
        self.flush();
        self.title = title.into();
    }
    fn flush(&mut self) {
        if !self.cur.is_empty() || !self.title.is_empty() {
            let controls = std::mem::take(&mut self.cur);
            let title = std::mem::take(&mut self.title);
            self.form = std::mem::take(&mut self.form).section(title, controls);
        }
    }
    fn act(&mut self, c: Control, a: Action) {
        self.actions.push((c.id, a));
        self.cur.push(c);
    }
    fn note(&mut self, text: impl AsRef<str>) {
        self.cur.push(note(0, text.as_ref()));
    }
    fn info(&mut self, label: &str, value: impl Into<String>) {
        self.cur.push(info(0, label, value));
    }
    fn finish(mut self) -> (Form, Vec<(u32, Action)>) {
        self.flush();
        (self.form, self.actions)
    }
}

/// The open-the-website button.
fn web_button(b: &mut B, label: &str) {
    b.act(
        button(ids::OPEN_WEB, label, "OPEN IN BROWSER"),
        Action::OpenWebsite,
    );
}

/// What an owner section shows before (or instead of) its data; the data when it is there.
fn guard<'a>(b: &mut B, load: &'a Load, m: &Model, ctx: &Ctx) -> Option<&'a Value> {
    if !ctx.paired {
        b.note("Pair this desktop first (the This desktop tab → Pairing).");
        return None;
    }
    match load {
        Load::Ready(v) => Some(v),
        Load::Idle | Load::Loading => {
            b.note("Loading…");
            None
        }
        Load::Grant => {
            b.note(grant_text(m.me.as_ref()));
            web_button(b, "The website's Settings");
            None
        }
        Load::Failed(msg) => {
            b.note(format!("Couldn't load this: {msg}"));
            b.act(
                button(ids::RELOAD, "Ask the server again", "RETRY"),
                Action::Reload,
            );
            None
        }
    }
}

fn secret_block(b: &mut B, m: &Model, tab: usize) {
    let Some(s) = m.secret.as_ref().filter(|s| s.tab == tab) else {
        return;
    };
    b.section("Shown only now");
    b.note(format!(
        "{}\n\n{}\n\nCopy it and send it yourself; Aetheris never sends it.",
        s.title, s.value
    ));
    b.act(
        button(ids::COPY_SECRET, "Copy it to the clipboard", "COPY"),
        Action::CopySecret,
    );
    b.act(
        button(
            ids::DISMISS_SECRET,
            "Hide it (it can't be shown again)",
            "DONE",
        ),
        Action::DismissSecret,
    );
}

/// The form for tab `tab` (the "This desktop" tab is built from the app, see [`rebuild`]).
pub fn build(m: &Model, ctx: &Ctx, tab: usize) -> (Form, Vec<(u32, Action)>) {
    let mut b = B::new();
    match tab {
        TAB_APP => tab_app(&mut b, m, ctx),
        TAB_DEVICES => tab_devices(&mut b, m, ctx),
        TAB_GUESTS => tab_guests(&mut b, m, ctx),
        TAB_PERMS => tab_perms(&mut b, m, ctx),
        TAB_AUDIT => tab_audit(&mut b, m, ctx),
        TAB_SIGNIN => tab_signin(&mut b, m, ctx),
        TAB_INSTANCE => tab_instance(&mut b, m, ctx),
        _ => {}
    }
    b.finish()
}

fn tab_app(b: &mut B, m: &Model, ctx: &Ctx) {
    b.section("The app");
    if !ctx.paired {
        b.note("Pair this desktop first (the This desktop tab → Pairing).");
        return;
    }
    let s = match &m.settings {
        Load::Ready(v) => v,
        Load::Failed(msg) => {
            b.note(format!("Couldn't load the settings: {msg}"));
            b.act(
                button(ids::RELOAD, "Ask the server again", "RETRY"),
                Action::Reload,
            );
            return;
        }
        _ => {
            b.note("Loading…");
            return;
        }
    };
    b.note("Shared with the website and the phone app.");
    let backend = m
        .instance
        .ready()
        .and_then(|v| v.get("backend"))
        .filter(|v| v.is_object());
    let tts = backend.and_then(|v| v.get("tts")).and_then(Value::as_bool);
    let provider = backend.map(|v| str_of(v, "provider")).unwrap_or("");
    for (i, (key, label)) in APP_KEYS.iter().enumerate() {
        let on = s.get(*key).and_then(Value::as_bool).unwrap_or(false);
        let hint = match *key {
            "voiceReplies" => match tts {
                Some(true) => format!(
                    "New replies in the open thread are read aloud ({}).",
                    if provider.is_empty() { "the backend's voice" } else { provider }
                ),
                Some(false) => "Needs voice turned on in the Aetheris backend (ElevenLabs or local).".into(),
                None => "New replies in the open thread are read aloud (needs voice in the Aetheris backend).".into(),
            },
            "dictation" => "A microphone button in the message box: speak instead of typing.".into(),
            "showThinking" => "Open the live thinking under the spinner by default. You can always open it with a tap.".into(),
            "notifyQuestions" => "Phones get a notification (high importance) when an agent asks you something.".into(),
            "notifyMessages" => "Every message Aetheris writes to you, unless that chat is open on the phone.".into(),
            _ => "Agents' own progress notes: releases, builds done, blockers.".into(),
        };
        let mut c = toggle(ids::APP + i as u32, &format!("{label}: {hint}"), on);
        if *key == "voiceReplies" && tts == Some(false) && !on {
            c = c.disabled();
        }
        b.act(c, Action::SetSetting(key));
    }
}

fn tab_devices(b: &mut B, m: &Model, ctx: &Ctx) {
    b.section("Pair a device");
    let Some(v) = guard(b, &m.devices, m, ctx) else {
        return;
    };
    b.note(format!(
        "Pair the Android app, or a desktop (eDEX-DE): enter this instance's address ({}) there, then this code. Devices can read and send messages and get notifications; running commands or sharing the screen is granted separately below.",
        ctx.site
    ));
    b.act(
        choice(
            ids::PAIR_KIND,
            "Device kind",
            &["Phone", "Desktop"],
            m.pair_kind,
        ),
        Action::PairKind,
    );
    b.act(
        choice(
            ids::PAIR_TTL,
            "Token expiry",
            &["Never expires", "30 days", "90 days", "A year"],
            m.pair_ttl,
        ),
        Action::PairTtl,
    );
    let desktop = m.pair_kind == 1;
    let label = if m.pair.is_some() {
        "NEW CODE"
    } else if desktop {
        "PAIR A DESKTOP"
    } else {
        "PAIR A PHONE"
    };
    b.act(
        button(ids::PAIR, "Make a pairing code", label),
        Action::Pair,
    );
    if let Some(p) = &m.pair {
        b.info(
            &format!(
                "Pairing code · {}",
                if p.desktop { "desktop" } else { "phone" }
            ),
            spaced_code(&p.code),
        );
        let how = if p.desktop {
            "On the desktop: eDEX-DE → Settings → Aetheris, this instance's address, then the code."
        } else {
            "On the phone: open the link (or scan it on the website), or enter the address and the code."
        };
        b.note(format!("Valid for 10 minutes, once. {how}\n{}", p.link));
        b.act(
            button(ids::COPY_CODE, "Copy the code", "COPY CODE"),
            Action::CopyPairCode,
        );
        b.act(
            button(ids::COPY_LINK, "Copy the aetheris://pair link", "COPY LINK"),
            Action::CopyPairLink,
        );
    }
    let rows = admin::device_rows(v);
    if rows.is_empty() {
        b.section("Devices");
        b.note("No devices paired.");
    }
    let me = m.me.as_ref().map(|(id, _)| *id);
    for (i, d) in rows.iter().enumerate().take(ids::MAX_DEVICES) {
        b.section(format!(
            "{} {} · {}{}{}",
            if d.online { "●" } else { "○" },
            d.name,
            admin::kind_label(&d.kind),
            if d.online { " · online" } else { "" },
            if me == Some(d.id) {
                " · this desktop"
            } else {
                ""
            },
        ));
        let mut seen = format!(
            "Paired {} · last seen {}",
            date(d.created_at),
            date(d.last_seen)
        );
        if d.expires_at.is_some() {
            seen.push_str(&format!(" · token expires {}", date(d.expires_at)));
        }
        b.info("Seen", seen);
        if !d.caps.is_empty() {
            b.info("Can", d.caps.join(", "));
        }
        b.info(
            "Scopes",
            if d.scopes.is_empty() {
                "none".into()
            } else {
                d.scopes.join(", ")
            },
        );
        let confirming = m.confirm == Some(Action::Unpair(d.id));
        b.act(
            button(
                ids::device(i, 0),
                "Unpair: it signs out at once",
                if confirming {
                    "CONFIRM UNPAIR"
                } else {
                    "UNPAIR"
                },
            ),
            Action::Unpair(d.id),
        );
        for (k, (scope, label, hint)) in admin::grants_for(&d.kind).iter().enumerate().take(8) {
            let on = d.scopes.iter().any(|s| s == scope);
            let extra = if on {
                ""
            } else {
                " Turning this on needs your passkey: do it on the website."
            };
            b.act(
                toggle(
                    ids::device(i, 1 + k as u32),
                    &format!("{label}: {hint}{extra}"),
                    on,
                ),
                Action::Grant(d.id, scope),
            );
        }
    }
}

/// A list of checkable names: the row's button adds or removes it.
fn check_items(items: impl Iterator<Item = (String, String, bool)>) -> Vec<ListItem> {
    items
        .map(|(label, detail, on)| {
            let mut it = item(label, detail, on, None);
            it.action = Some(if on { "REMOVE" } else { "ADD" }.into());
            it
        })
        .collect()
}

fn tab_guests(b: &mut B, m: &Model, ctx: &Ctx) {
    secret_block(b, m, TAB_GUESTS);
    b.section("Groups");
    let Some(v) = guard(b, &m.admin, m, ctx) else {
        return;
    };
    let s = admin_state(v);
    if !s.clashes.is_empty() {
        b.note(format!(
            "One agent can be in only one of a person's groups. Fix these by removing the agent from one group:\n{}",
            s.clashes.join("\n")
        ));
    }
    b.note("Invite people to talk to some of your agents, in shared rooms. Their own AI can join through an agent token.");
    b.act(
        text(
            ids::NEW_GROUP,
            "New group name",
            m.draft(&Action::NewGroupName).unwrap_or(""),
            "name",
        ),
        Action::NewGroupName,
    );
    b.act(
        button(
            ids::CREATE_GROUP,
            "A set of agents with one shared room",
            "CREATE GROUP",
        ),
        Action::CreateGroup,
    );
    if s.groups.is_empty() {
        b.note("No groups yet. A group is a set of agents with one shared room.");
    }
    for (gi, g) in s.groups.iter().enumerate().take(ids::MAX_GROUPS) {
        let gid = g.id.clone();
        b.section(format!("Group · {}  ({})", g.name, g.id));
        let name_a = Action::GroupName(gid.clone());
        b.act(
            text(
                ids::group(gi, 0),
                "Group name",
                m.draft(&name_a).unwrap_or(&g.name),
                "name",
            ),
            name_a,
        );
        b.act(
            button(ids::group(gi, 1), "Rename the group", "RENAME"),
            Action::GroupRename(gid.clone()),
        );
        let choices = s.agent_choices(g);
        let items = check_items(choices.iter().map(|p| {
            let title = match s.project_title(p) {
                Some(t) => t.to_string(),
                None => format!("{p} (not set up yet)"),
            };
            (title, p.clone(), g.agents.contains(p))
        }));
        b.act(
            list(ids::group(gi, 2), "Agents", items, None, "No projects yet"),
            Action::GroupAgents(gid.clone()),
        );
        let key_a = Action::GroupAgentKey(gid.clone());
        b.act(
            text(
                ids::group(gi, 3),
                "Add by project key (it can come online later)",
                m.draft(&key_a).unwrap_or(""),
                "project key",
            ),
            key_a,
        );
        b.act(
            button(ids::group(gi, 4), "Add that agent", "ADD"),
            Action::GroupAddAgent(gid.clone()),
        );
        let others: Vec<&Group> = s.groups.iter().filter(|x| x.id != g.id).collect();
        let mut opts = vec!["None (top level)".to_string()];
        opts.extend(others.iter().map(|x| x.name.clone()));
        let sel = g
            .parent_id
            .as_ref()
            .and_then(|p| others.iter().position(|x| &x.id == p))
            .map_or(0, |i| i + 1);
        b.act(
            choice_owned(
                ids::group(gi, 5),
                "Inside group (a subgroup shows nested in its parent in guests' left nav)",
                opts,
                sel,
            ),
            Action::GroupParent(gid.clone()),
        );
        let none = if g.agents.len() == 1 {
            format!("Only agent ({})", g.agents[0])
        } else {
            "None: unaddressed messages stay in the room".to_string()
        };
        let mut opts = vec![none];
        opts.extend(
            g.agents
                .iter()
                .map(|p| s.project_title(p).unwrap_or(p).to_string()),
        );
        let sel = g
            .default_agent
            .as_ref()
            .and_then(|d| g.agents.iter().position(|x| x == d))
            .map_or(0, |i| i + 1);
        b.act(
            choice_owned(
                ids::group(gi, 6),
                "Default agent (gets messages that name nobody)",
                opts,
                sel,
            ),
            Action::GroupDefault(gid.clone()),
        );
        let rules_a = Action::GroupRules(gid.clone());
        b.act(
            text(
                ids::group(gi, 7),
                "Group rules (only for this group's conversations; your global rules apply too)",
                m.draft(&rules_a).unwrap_or(&g.rules),
                "rules",
            ),
            rules_a,
        );
        b.act(
            button(ids::group(gi, 8), "Save the rules", "SAVE RULES"),
            Action::GroupSaveRules(gid.clone()),
        );
        let members = if g.members.is_empty() {
            "none".to_string()
        } else {
            g.members
                .iter()
                .map(|x| {
                    if x.status == "active" {
                        x.name.clone()
                    } else {
                        format!("{} ({})", x.name, x.status)
                    }
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        b.info("Members", members);
        let sync = match &g.sync {
            Some(x) if x.ok => format!("Sent to the backend {}", when(Some(x.at))),
            Some(x) => format!(
                "Not sent to the backend: {}",
                x.error.as_deref().unwrap_or("unknown error")
            ),
            None => "Not sent yet".to_string(),
        };
        b.act(
            button(ids::group(gi, 9), &sync, "SYNC"),
            Action::GroupSync(gid.clone()),
        );
        let confirming = m.confirm == Some(Action::GroupDelete(gid.clone()));
        b.act(
            button(
                ids::group(gi, 10),
                "Delete the group: members lose access; the room's history is archived, the agents are untouched",
                if confirming { "CONFIRM DELETE" } else { "DELETE GROUP" },
            ),
            Action::GroupDelete(gid),
        );
    }

    b.section("Guests");
    b.act(
        text(
            ids::NEW_GUEST,
            "Guest's name (their sender tag)",
            m.draft(&Action::NewGuestName).unwrap_or(""),
            "name",
        ),
        Action::NewGuestName,
    );
    b.act(
        text(
            ids::NEW_GUEST_EMAIL,
            "Email (optional, for you)",
            m.draft(&Action::NewGuestEmail).unwrap_or(""),
            "email",
        ),
        Action::NewGuestEmail,
    );
    let picked = m
        .picks
        .get(&Action::NewGuestGroups)
        .cloned()
        .unwrap_or_default();
    let items = check_items(
        s.groups
            .iter()
            .map(|g| (g.name.clone(), g.id.clone(), picked.contains(&g.id))),
    );
    b.act(
        list(
            ids::NEW_GUEST_GROUPS,
            "Their groups",
            items,
            None,
            "No groups yet",
        ),
        Action::NewGuestGroups,
    );
    b.act(
        button(
            ids::CREATE_GUEST,
            "Add the guest and make an invite link",
            "ADD GUEST",
        ),
        Action::CreateGuest,
    );
    for (ui_, g) in s.guests.iter().enumerate().take(ids::MAX_GUESTS) {
        let id = g.id;
        b.section(format!("Guest · {} · {}", g.name, g.status));
        let mut seen = format!(
            "last seen {} · {} passkey{}",
            when(g.last_seen),
            g.passkeys,
            if g.passkeys == 1 { "" } else { "s" }
        );
        if g.has_password {
            seen.push_str(" · password");
        }
        if let Some(e) = g.email.as_deref().filter(|e| !e.is_empty()) {
            seen.push_str(&format!(" · {e}"));
        }
        b.info("Seen", seen);
        let revoked = g.status == "revoked";
        let items = check_items(
            s.groups
                .iter()
                .map(|x| (x.name.clone(), x.id.clone(), g.groups.contains(&x.id))),
        );
        let mut c = list(ids::guest(ui_, 0), "Groups", items, None, "No groups yet");
        if revoked {
            c = c.disabled();
        }
        b.act(c, Action::GuestGroups(id));
        b.act(
            button(
                ids::guest(ui_, 1),
                "Invite link (single use, 7 days)",
                if g.invite.is_some() {
                    "RE-ISSUE INVITE"
                } else {
                    "MAKE INVITE"
                },
            ),
            Action::GuestInvite(id),
        );
        if let Some(inv) = &g.invite {
            b.info(
                "Invite",
                format!(
                    "An invite link is open until {}",
                    when(Some(inv.expires_at))
                ),
            );
            b.act(
                button(
                    ids::guest(ui_, 2),
                    "Revoke the open invite link",
                    "REVOKE INVITE",
                ),
                Action::GuestRevokeInvite(id),
            );
        }
        if g.status == "active" {
            b.act(
                button(
                    ids::guest(ui_, 3),
                    "Suspend (they can't sign in)",
                    "SUSPEND",
                ),
                Action::GuestSuspend(id),
            );
        } else if g.status == "suspended" {
            b.act(
                button(ids::guest(ui_, 3), "Let them sign in again", "REACTIVATE"),
                Action::GuestReactivate(id),
            );
        }
        if !revoked {
            let confirming = m.confirm == Some(Action::GuestRevoke(id));
            b.act(
                button(
                    ids::guest(ui_, 4),
                    "Revoke: signed out everywhere; passkeys, password, invites, groups and agent tokens removed. Room history stays",
                    if confirming { "CONFIRM REVOKE" } else { "REVOKE" },
                ),
                Action::GuestRevoke(id),
            );
        }
        let tokens: Vec<ListItem> = g
            .tokens
            .iter()
            .map(|t| {
                let groups = t
                    .groups
                    .iter()
                    .map(|x| s.group_name(x))
                    .collect::<Vec<_>>()
                    .join(", ");
                let mut detail = format!(
                    "{} · {} · last used {}",
                    t.status,
                    if groups.is_empty() {
                        "no groups".to_string()
                    } else {
                        groups
                    },
                    when(t.last_used)
                );
                if t.expires_at.is_some() {
                    detail.push_str(&format!(" · expires {}", when(t.expires_at)));
                }
                let mut it = item(t.name.clone(), detail, false, None);
                if t.status == "active" {
                    let confirming = m.confirm == Some(Action::TokenRevoke(t.id));
                    it.action = Some(if confirming { "CONFIRM" } else { "REVOKE" }.into());
                }
                it
            })
            .collect();
        b.act(
            list(
                ids::guest(ui_, 5),
                "Agent tokens (their own AI, through the MCP server)",
                tokens,
                None,
                "No agent tokens",
            ),
            Action::GuestTokens(id),
        );
        if g.status == "active" && !g.groups.is_empty() {
            let name_a = Action::TokenName(id);
            let default_name = format!("{}'s Claude", g.name);
            b.act(
                text(
                    ids::guest(ui_, 6),
                    "New agent token: name",
                    m.draft(&name_a).unwrap_or(&default_name),
                    "name",
                ),
                name_a,
            );
            let picked = m
                .picks
                .get(&Action::TokenGroups(id))
                .cloned()
                .unwrap_or_else(|| g.groups.clone());
            let items = check_items(
                g.groups
                    .iter()
                    .map(|x| (s.group_name(x).to_string(), x.clone(), picked.contains(x))),
            );
            b.act(
                list(ids::guest(ui_, 7), "Its groups", items, None, ""),
                Action::TokenGroups(id),
            );
            let ttl_a = Action::TokenTtl(id);
            b.act(
                text(
                    ids::guest(ui_, 8),
                    "Expires after days (blank: never)",
                    m.draft(&ttl_a).unwrap_or(""),
                    "days",
                ),
                ttl_a,
            );
            b.act(
                button(
                    ids::guest(ui_, 9),
                    "Make the token (shown once)",
                    "ADD AGENT TOKEN",
                ),
                Action::TokenCreate(id),
            );
        }
    }
}

fn tab_perms(b: &mut B, m: &Model, ctx: &Ctx) {
    b.section("Permissions");
    let Some(v) = guard(b, &m.admin, m, ctx) else {
        return;
    };
    let s = admin_state(v);
    b.note("What a guest's request may make an agent do. Inherit: a guest from the group default, the group default from the built-in one. Ask pauses for your approval; deny is blocked.");
    if s.groups.is_empty() {
        b.note("No groups yet (Guests & groups).");
    }
    let actions = s.actions();
    for (gi, g) in s.groups.iter().enumerate().take(ids::MAX_GROUPS) {
        for (ci, (subject, label)) in s
            .columns(g)
            .into_iter()
            .enumerate()
            .take(ids::MAX_MEMBERS + 1)
        {
            b.section(format!("{} · {}", g.name, label));
            for (ai, a) in actions.iter().enumerate().take(8) {
                let builtin = s.builtin.get(a).map(String::as_str).unwrap_or("ask");
                let inherited = if subject == "default" {
                    builtin
                } else {
                    g.permissions
                        .get("default")
                        .and_then(|p| p.get(a))
                        .map(String::as_str)
                        .unwrap_or(builtin)
                };
                let cur = g.permissions.get(&subject).and_then(|p| p.get(a));
                let sel = cur
                    .and_then(|c| MODES.iter().position(|x| x == c))
                    .map_or(0, |i| i + 1);
                let mut opts = vec![format!("inherit ({inherited})")];
                opts.extend(MODES.iter().map(|x| x.to_string()));
                let hint = action_hint(a);
                let lab = if hint.is_empty() {
                    a.clone()
                } else {
                    format!("{a}: {hint}")
                };
                b.act(
                    choice_owned(ids::perm(gi, ci, ai), &lab, opts, sel),
                    Action::Permission {
                        gid: g.id.clone(),
                        subject: subject.clone(),
                        perm: a.clone(),
                    },
                );
            }
        }
    }
}

fn tab_audit(b: &mut B, m: &Model, ctx: &Ctx) {
    b.section("Audit log");
    if !ctx.paired {
        b.note("Pair this desktop first (the This desktop tab → Pairing).");
        return;
    }
    let s = m.admin.ready().map(admin_state).unwrap_or_default();
    let mut guests = vec!["Everyone".to_string()];
    guests.extend(s.guests.iter().map(|g| g.name.clone()));
    let mut groups = vec!["All groups".to_string()];
    groups.extend(s.groups.iter().map(|g| g.name.clone()));
    b.act(
        choice_owned(
            ids::AUDIT_GUEST,
            "Guest",
            guests,
            m.audit_guest.min(s.guests.len()),
        ),
        Action::AuditGuest,
    );
    b.act(
        choice_owned(
            ids::AUDIT_GROUP,
            "Group",
            groups,
            m.audit_group.min(s.groups.len()),
        ),
        Action::AuditGroup,
    );
    b.act(
        button(ids::AUDIT_REFRESH, "Newest first", "REFRESH"),
        Action::AuditRefresh,
    );
    let Some(v) = guard(b, &m.audit, m, ctx) else {
        return;
    };
    let rows = v
        .get("rows")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let actor_name = |a: &str| -> String {
        if let Some(id) = a.strip_prefix("guest:").and_then(|x| x.parse::<u64>().ok()) {
            if let Some(g) = s.guest(id) {
                return g.name.clone();
            }
        }
        a.to_string()
    };
    let items: Vec<ListItem> = rows
        .iter()
        .map(|r| {
            let ts = r.get("ts").and_then(Value::as_f64);
            let stamp = ts
                .and_then(local)
                .map(|d| d.format("%b %-d %H:%M:%S").to_string())
                .unwrap_or_default();
            let backend = if str_of(r, "source") == "backend" {
                " ·b"
            } else {
                ""
            };
            let mut parts = Vec::new();
            let who = actor_name(str_of(r, "actor"));
            if !who.is_empty() {
                parts.push(who);
            }
            let group = str_of(r, "group");
            if !group.is_empty() {
                parts.push(s.group_name(group).to_string());
            }
            let detail = str_of(r, "detail");
            if !detail.is_empty() {
                parts.push(detail.to_string());
            }
            let ip = str_of(r, "ip");
            if !ip.is_empty() {
                parts.push(ip.to_string());
            }
            item(
                format!("{stamp}  {}{backend}", str_of(r, "action")),
                parts.join(" · "),
                false,
                None,
            )
        })
        .collect();
    b.act(
        list(
            ids::AUDIT_ROWS,
            "",
            items,
            None,
            "Nothing logged for this filter.",
        ),
        Action::AuditRefresh,
    );
    if m.audit_more && !rows.is_empty() {
        b.act(
            button(ids::AUDIT_OLDER, "Older rows", "OLDER"),
            Action::AuditOlder,
        );
    }
}

fn tab_signin(b: &mut B, m: &Model, ctx: &Ctx) {
    b.section("Signing in");
    b.note("Passkeys, the authenticator app and the password are changed in a browser (they need your passkey or password). This shows what is set up.");
    web_button(b, "The website's Settings → Signing in");
    let Some(v) = guard(b, &m.instance, m, ctx) else {
        return;
    };
    b.section("Passkeys");
    let keys = v
        .get("passkeys")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if keys.is_empty() {
        b.note("No passkeys.");
    }
    for k in &keys {
        let name = str_of(k, "name");
        b.info(
            if name.is_empty() { "Passkey" } else { name },
            format!(
                "Added {} · last used {}",
                date(k.get("created_at").and_then(Value::as_f64)),
                date(k.get("last_used").and_then(Value::as_f64))
            ),
        );
    }
    b.section("Authenticator app");
    let totp = v.get("totp").and_then(Value::as_bool).unwrap_or(false);
    b.info("Authenticator", if totp { "on" } else { "off" });
    if totp {
        let left = v.get("recoveryLeft").and_then(Value::as_u64).unwrap_or(0);
        b.info("Recovery codes left", left.to_string());
    }
    b.section("Password");
    b.note("Change it on the website (10+ characters; other browsers are signed out).");
}

fn tab_instance(b: &mut B, m: &Model, ctx: &Ctx) {
    b.section("This instance");
    match m.instance.ready() {
        Some(v) => {
            let url = str_of(v, "url");
            b.info(
                "Address",
                if url.is_empty() {
                    ctx.site.as_str()
                } else {
                    url
                },
            );
            b.info("Owner", str_of(v, "owner"));
            b.info("Web", str_of(v, "version"));
            let backend = v.get("backend").filter(|x| x.is_object());
            b.info(
                "Backend",
                backend.map_or("not reachable".to_string(), |x| {
                    str_of(x, "version").to_string()
                }),
            );
            b.info(
                "Discord",
                match backend.map(|x| x.get("discord").and_then(Value::as_bool).unwrap_or(false)) {
                    Some(true) => "on (optional)",
                    Some(false) => "off",
                    None => "?",
                },
            );
        }
        None => {
            b.info("Address", ctx.site.as_str());
            let _ = guard(b, &m.instance, m, ctx);
        }
    }
    b.note("Aetheris is free software under the GNU Affero General Public License v3 (AGPL-3.0-or-later). Source: https://github.com/0xnullsect0r/aetheris-app and https://github.com/0xnullsect0r/aetheris.");
    b.note("Signing out browsers is done on the website.");
    web_button(b, "The website's Settings");
}

// ---------------------------------------------------------------------------------------------
// Requests
// ---------------------------------------------------------------------------------------------

/// A change the server makes, with the body exactly as the website sends it.
#[derive(Clone, Debug, PartialEq)]
pub enum Req {
    Settings(Value),
    Devices(Value),
    Groups(Value),
    Guests(Value),
}

/// A request to send, and what to do with its answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Pending {
    pub req: Req,
    /// The status line on success.
    pub done: String,
    /// When the answer carries a secret (invite link, token): its title.
    pub secret_title: Option<String>,
    /// Drafts and picks to forget on success.
    pub clear: Vec<Action>,
}

fn pending(req: Req, done: impl Into<String>) -> Option<Pending> {
    Some(Pending {
        req,
        done: done.into(),
        secret_title: None,
        clear: Vec::new(),
    })
}

fn toggled(list: &[String], x: &str) -> Vec<String> {
    if list.iter().any(|y| y == x) {
        list.iter().filter(|y| *y != x).cloned().collect()
    } else {
        let mut v = list.to_vec();
        v.push(x.to_string());
        v
    }
}

/// The request `action` (with `change`) makes, if any. Pure: the bodies match the website's.
pub fn request(m: &Model, action: &Action, change: &Change) -> Option<Pending> {
    let s = m.admin.ready().map(admin_state).unwrap_or_default();
    match (action, change) {
        (Action::SetSetting(key), Change::Toggle(on)) => {
            let mut patch = serde_json::Map::new();
            patch.insert(key.to_string(), Value::Bool(*on));
            pending(Req::Settings(Value::Object(patch)), "Saved.")
        }
        (Action::Pair, _) => {
            let desktop = m.pair_kind == 1;
            pending(
                Req::Devices(json!({
                    "action": "pair",
                    "name": if desktop { "Desktop" } else { "Phone" },
                    "kind": if desktop { "desktop" } else { "android" },
                    "ttlDays": TTL_DAYS.get(m.pair_ttl).copied().flatten(),
                })),
                "Pairing code made.",
            )
        }
        (Action::Unpair(id), _) => pending(
            Req::Devices(json!({"action": "revoke", "id": id})),
            "Unpaired.",
        ),
        (Action::Grant(id, scope), Change::Toggle(on)) => {
            let rows = m
                .devices
                .ready()
                .map(admin::device_rows)
                .unwrap_or_default();
            let d = rows.iter().find(|d| d.id == *id)?;
            let next: Vec<String> = if *on {
                let mut v = d.scopes.clone();
                if !v.iter().any(|x| x == scope) {
                    v.push(scope.to_string());
                }
                v
            } else {
                d.scopes.iter().filter(|x| x != scope).cloned().collect()
            };
            let done = if *on {
                let what = match *scope {
                    "exec" => "run commands",
                    "ui" => "drive its interface",
                    "phone" => "act on the phone",
                    "admin" => "manage the owner settings",
                    _ => "share its screen or clipboard",
                };
                format!("{} may now be asked to {what}.", d.name)
            } else {
                "Removed.".to_string()
            };
            pending(
                Req::Devices(json!({"action": "scopes", "id": id, "scopes": next})),
                done,
            )
        }
        (Action::CreateGroup, _) => {
            let name = m
                .draft(&Action::NewGroupName)
                .unwrap_or("")
                .trim()
                .to_string();
            if name.is_empty() {
                return None;
            }
            let mut p = pending(
                Req::Groups(json!({"action": "create", "name": name})),
                format!("Group {name} created."),
            )?;
            p.clear = vec![Action::NewGroupName];
            Some(p)
        }
        (Action::GroupRename(gid), _) => {
            let g = s.group(gid)?;
            let name = m.draft(&Action::GroupName(gid.clone()))?.trim().to_string();
            if name.is_empty() || name == g.name {
                return None;
            }
            let mut p = pending(
                Req::Groups(json!({"action": "rename", "gid": gid, "name": name})),
                "Renamed.",
            )?;
            p.clear = vec![Action::GroupName(gid.clone())];
            Some(p)
        }
        (Action::GroupAgents(gid), Change::ListAction(i)) => {
            let g = s.group(gid)?;
            let p = s.agent_choices(g).get(*i)?.clone();
            pending(
                Req::Groups(
                    json!({"action": "agents", "gid": gid, "projects": toggled(&g.agents, &p)}),
                ),
                "Agents saved.",
            )
        }
        (Action::GroupAddAgent(gid), _) => {
            let g = s.group(gid)?;
            let key = m
                .draft(&Action::GroupAgentKey(gid.clone()))?
                .trim()
                .to_string();
            if key.is_empty() {
                return None;
            }
            let mut projects = g.agents.clone();
            projects.push(key);
            let mut p = pending(
                Req::Groups(json!({"action": "agents", "gid": gid, "projects": projects})),
                "Agent added.",
            )?;
            p.clear = vec![Action::GroupAgentKey(gid.clone())];
            Some(p)
        }
        (Action::GroupParent(gid), Change::Choice(i)) => {
            let others: Vec<&Group> = s.groups.iter().filter(|x| &x.id != gid).collect();
            let parent = if *i == 0 {
                Value::Null
            } else {
                Value::String(others.get(i - 1)?.id.clone())
            };
            pending(
                Req::Groups(json!({"action": "parent", "gid": gid, "parent": parent})),
                "Saved.",
            )
        }
        (Action::GroupDefault(gid), Change::Choice(i)) => {
            let g = s.group(gid)?;
            let project = if *i == 0 {
                Value::Null
            } else {
                Value::String(g.agents.get(i - 1)?.clone())
            };
            pending(
                Req::Groups(json!({"action": "default", "gid": gid, "project": project})),
                "Default agent saved.",
            )
        }
        (Action::GroupSaveRules(gid), _) => {
            let g = s.group(gid)?;
            let rules = m
                .draft(&Action::GroupRules(gid.clone()))
                .unwrap_or(&g.rules)
                .to_string();
            let mut p = pending(
                Req::Groups(json!({"action": "rules", "gid": gid, "rules": rules})),
                "Rules saved.",
            )?;
            p.clear = vec![Action::GroupRules(gid.clone())];
            Some(p)
        }
        (Action::GroupSync(gid), _) => {
            pending(Req::Groups(json!({"action": "sync", "gid": gid})), "Sent.")
        }
        (Action::GroupDelete(gid), _) => pending(
            Req::Groups(json!({"action": "delete", "gid": gid})),
            "Group deleted.",
        ),
        (Action::CreateGuest, _) => {
            let name = m
                .draft(&Action::NewGuestName)
                .unwrap_or("")
                .trim()
                .to_string();
            if name.is_empty() {
                return None;
            }
            let email = m
                .draft(&Action::NewGuestEmail)
                .unwrap_or("")
                .trim()
                .to_string();
            let groups = m
                .picks
                .get(&Action::NewGuestGroups)
                .cloned()
                .unwrap_or_default();
            let mut body = json!({"action": "create", "name": name});
            if !email.is_empty() {
                body["email"] = Value::String(email);
            }
            body["groups"] = json!(groups);
            Some(Pending {
                req: Req::Guests(body),
                done: format!("{name} added."),
                secret_title: Some(format!("Invite link for {name} (single use, 7 days)")),
                clear: vec![
                    Action::NewGuestName,
                    Action::NewGuestEmail,
                    Action::NewGuestGroups,
                ],
            })
        }
        (Action::GuestGroups(id), Change::ListAction(i)) => {
            let g = s.guest(*id)?;
            let gid = s.groups.get(*i)?.id.clone();
            pending(
                Req::Guests(
                    json!({"action": "groups", "id": id, "groups": toggled(&g.groups, &gid)}),
                ),
                "Groups saved.",
            )
        }
        (Action::GuestInvite(id), _) => {
            let g = s.guest(*id)?;
            Some(Pending {
                req: Req::Guests(json!({"action": "invite", "id": id})),
                done: "New invite link made.".into(),
                secret_title: Some(format!(
                    "Invite link for {} (single use, 7 days; signing in with it resets their passkeys and password)",
                    g.name
                )),
                clear: Vec::new(),
            })
        }
        (Action::GuestRevokeInvite(id), _) => pending(
            Req::Guests(json!({"action": "revoke-invite", "id": id})),
            "Invite link revoked.",
        ),
        (Action::GuestSuspend(id), _) => {
            let name = s.guest(*id).map(|g| g.name.clone()).unwrap_or_default();
            pending(
                Req::Guests(json!({"action": "suspend", "id": id})),
                format!("{name} suspended."),
            )
        }
        (Action::GuestReactivate(id), _) => {
            let name = s.guest(*id).map(|g| g.name.clone()).unwrap_or_default();
            pending(
                Req::Guests(json!({"action": "reactivate", "id": id})),
                format!("{name} reactivated."),
            )
        }
        (Action::GuestRevoke(id), _) => {
            let name = s.guest(*id).map(|g| g.name.clone()).unwrap_or_default();
            pending(
                Req::Guests(json!({"action": "revoke", "id": id})),
                format!("{name} revoked."),
            )
        }
        (Action::TokenRevoke(tid), _) => pending(
            Req::Guests(json!({"action": "token-revoke", "token": tid})),
            "Token revoked.",
        ),
        (Action::TokenCreate(id), _) => {
            let g = s.guest(*id)?;
            let default_name = format!("{}'s Claude", g.name);
            let name = m
                .draft(&Action::TokenName(*id))
                .unwrap_or(&default_name)
                .trim()
                .to_string();
            let picked = m
                .picks
                .get(&Action::TokenGroups(*id))
                .cloned()
                .unwrap_or_else(|| g.groups.clone());
            let groups: Vec<String> = picked
                .into_iter()
                .filter(|x| g.groups.contains(x))
                .collect();
            if name.is_empty() || groups.is_empty() {
                return None;
            }
            let digits: String = m
                .draft(&Action::TokenTtl(*id))
                .unwrap_or("")
                .chars()
                .filter(char::is_ascii_digit)
                .collect();
            let ttl = digits.parse::<u32>().ok().filter(|d| *d > 0);
            Some(Pending {
                req: Req::Guests(json!({
                    "action": "token-create",
                    "id": id,
                    "name": name,
                    "groups": groups,
                    "ttlDays": ttl,
                })),
                done: "Token made.".into(),
                secret_title: Some(format!(
                    "Agent token \"{name}\" (send it to {} for their AI's MCP settings)",
                    g.name
                )),
                clear: vec![
                    Action::TokenName(*id),
                    Action::TokenTtl(*id),
                    Action::TokenGroups(*id),
                ],
            })
        }
        (Action::Permission { gid, subject, perm }, Change::Choice(i)) => {
            let mode = if *i == 0 {
                Value::Null
            } else {
                Value::String(MODES.get(i - 1)?.to_string())
            };
            pending(
                Req::Groups(json!({
                    "action": "permission",
                    "gid": gid,
                    "subject": subject,
                    "perm": perm,
                    "mode": mode,
                })),
                "Saved.",
            )
        }
        _ => None,
    }
}

/// A list row's button resolved to what it does (a token row → revoking that token).
pub fn resolve(m: &Model, action: Action, change: &Change) -> Action {
    if let (Action::GuestTokens(gid), Change::ListAction(i)) = (&action, change) {
        let s = m.admin.ready().map(admin_state).unwrap_or_default();
        if let Some(t) = s.guest(*gid).and_then(|g| g.tokens.get(*i)) {
            if t.status == "active" {
                return Action::TokenRevoke(t.id);
            }
        }
    }
    action
}

/// The question the first click on a destructive button asks.
fn confirm_text(m: &Model, a: &Action) -> String {
    let s = m.admin.ready().map(admin_state).unwrap_or_default();
    let me = m.me.as_ref().map(|(id, _)| *id);
    match a {
        Action::Unpair(id) => {
            let name = m
                .devices
                .ready()
                .map(admin::device_rows)
                .and_then(|r| r.into_iter().find(|d| d.id == *id).map(|d| d.name))
                .unwrap_or_else(|| "the device".into());
            if me == Some(*id) {
                format!("Unpair {name}? That is this desktop: Aetheris signs out here at once and it has to be paired again. Click CONFIRM UNPAIR.")
            } else {
                format!("Unpair {name}? It signs out at once. Click CONFIRM UNPAIR.")
            }
        }
        Action::Grant(_, _) => "Take Owner settings away from this desktop? This Settings screen stops working here, and giving it back needs your passkey on the website. Switch it off again to confirm.".into(),
        Action::GroupDelete(gid) => format!(
            "Delete the group {}? Members lose access; the room's history is archived, the agents are untouched. Click CONFIRM DELETE.",
            s.group_name(gid)
        ),
        Action::GuestRevoke(id) => format!(
            "Revoke {}? Signed out everywhere; passkeys, password, invites, groups and agent tokens removed. Room history stays. Click CONFIRM REVOKE.",
            s.guest(*id).map(|g| g.name.as_str()).unwrap_or("the guest")
        ),
        Action::TokenRevoke(_) => "Revoke this agent token? Click CONFIRM.".into(),
        _ => String::new(),
    }
}

fn run(c: &Client, req: &Req) -> aetheris_client::Result<Value> {
    match req {
        Req::Settings(v) => c.put_settings(v),
        Req::Devices(v) => c.devices_action(v),
        Req::Groups(v) => c.groups_action(v),
        Req::Guests(v) => c.guests_action(v),
    }
}

// ---------------------------------------------------------------------------------------------
// Results
// ---------------------------------------------------------------------------------------------

/// What a load is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Settings,
    Devices,
    Admin,
    Instance,
    Audit,
}

/// A failed request, as the screen shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Fail {
    /// "Grant Owner settings first".
    pub grant: bool,
    /// The server asked for a passkey confirmation (a device can't give one).
    pub reauth: bool,
    pub msg: String,
}

impl Fail {
    fn from(e: &aetheris_client::Error, owner: bool) -> Fail {
        let reauth = matches!(e, aetheris_client::Error::Http(403, _));
        let msg = match e {
            aetheris_client::Error::Http(403, m) => m.clone(),
            e => e.to_string(),
        };
        Fail {
            grant: owner && admin::needs_grant(e),
            reauth,
            msg,
        }
    }
}

/// Results of owner-settings requests, back on the main thread.
pub enum AdminResult {
    Loaded(Part, Result<Value, Fail>),
    /// An audit page (`append`: the "Older" page).
    Audit {
        append: bool,
        /// The load it answers ([`Model::audit_gen`]).
        gen: u64,
        r: Result<Value, Fail>,
    },
    Me(Option<(u64, String)>),
    Done(Pending, Result<Value, Fail>),
}

// Answers can carry secrets (invite links, tokens, pairing codes): never print them.
impl std::fmt::Debug for AdminResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AdminResult::Loaded(p, r) => write!(f, "Loaded({p:?}, ok={})", r.is_ok()),
            AdminResult::Audit { append, r, .. } => {
                write!(f, "Audit(append={append}, ok={})", r.is_ok())
            }
            AdminResult::Me(m) => write!(f, "Me({:?})", m.as_ref().map(|x| x.0)),
            AdminResult::Done(_, r) => write!(f, "Done(ok={})", r.is_ok()),
        }
    }
}

fn spawn(app: &App, f: impl FnOnce(&Client) -> AdminResult + Send + 'static) {
    let Some(c) = app.ae.client.clone() else {
        return;
    };
    let tx = app.tx.clone();
    std::thread::spawn(move || {
        let r = f(&c);
        if let Ok(t) = tx.lock() {
            let _ = t.send(AppEvent::Ae(AeEvent::Admin(r)));
        }
    });
}

fn paired(app: &App) -> bool {
    app.state.ae.paired && app.ae.client.is_some()
}

fn load(app: &mut App, part: Part) {
    if !paired(app) {
        return;
    }
    let m = &mut app.ae_admin;
    let slot = match part {
        Part::Settings => &mut m.settings,
        Part::Devices => &mut m.devices,
        Part::Admin => &mut m.admin,
        Part::Instance => &mut m.instance,
        Part::Audit => return load_audit(app, false),
    };
    // A refresh keeps showing what is there.
    if !matches!(slot, Load::Ready(_)) {
        *slot = Load::Loading;
    }
    if part == Part::Devices {
        m.devices_busy = true;
        m.devices_at = Some(Instant::now());
    }
    spawn(app, move |c| {
        let r = match part {
            Part::Settings => c.settings(),
            Part::Devices => c.devices(),
            Part::Admin => c.admin_state(),
            _ => c.owner_instance(),
        };
        AdminResult::Loaded(part, r.map_err(|e| Fail::from(&e, part != Part::Settings)))
    });
}

fn load_audit(app: &mut App, append: bool) {
    if !paired(app) {
        return;
    }
    let m = &mut app.ae_admin;
    let s = m.admin.ready().map(admin_state).unwrap_or_default();
    let guest = m
        .audit_guest
        .checked_sub(1)
        .and_then(|i| s.guests.get(i))
        .map(|g| g.id);
    let group = m
        .audit_group
        .checked_sub(1)
        .and_then(|i| s.groups.get(i))
        .map(|g| g.id.clone());
    let before = if append {
        m.audit
            .ready()
            .and_then(|v| v.get("rows"))
            .and_then(Value::as_array)
            .and_then(|r| r.last())
            .and_then(|r| r.get("ts"))
            .and_then(Value::as_f64)
    } else {
        None
    };
    if append && (before.is_none() || m.audit_older_busy) {
        return;
    }
    if append {
        m.audit_older_busy = true;
    } else {
        m.audit_gen += 1;
        m.audit_older_busy = false;
        m.audit = Load::Loading;
    }
    let gen = m.audit_gen;
    spawn(app, move |c| AdminResult::Audit {
        append,
        gen,
        r: c.audit_page(guest, group.as_deref(), before, AUDIT_PAGE)
            .map_err(|e| Fail::from(&e, true)),
    });
}

fn load_all(app: &mut App) {
    for p in [Part::Settings, Part::Devices, Part::Admin, Part::Instance] {
        load(app, p);
    }
    if app.state.ae.settings.active == TAB_AUDIT {
        load_audit(app, false);
    }
    if app.ae_admin.me.is_none() && paired(app) {
        spawn(app, |c| {
            AdminResult::Me(
                c.me()
                    .ok()
                    .and_then(|d| d.id.parse::<u64>().ok().map(|id| (id, d.name))),
            )
        });
    }
}

fn status(app: &mut App, s: impl Into<String>) {
    app.state.ae.settings.status = Some(s.into());
}

fn failed(app: &mut App, f: &Fail) {
    let text = if f.grant {
        grant_text(app.ae_admin.me.as_ref())
    } else if f.reauth {
        format!(
            "{} A device can't confirm with a passkey: do this on the website (Settings → Devices).",
            f.msg
        )
    } else {
        f.msg.clone()
    };
    status(app, text);
}

pub fn on_result(app: &mut App, platform: &mut Platform<AppEvent>, r: AdminResult) {
    let _ = &platform;
    match r {
        AdminResult::Loaded(part, r) => {
            let m = &mut app.ae_admin;
            if part == Part::Devices {
                m.devices_busy = false;
            }
            let load = match r {
                Ok(v) => Load::Ready(v),
                Err(f) => {
                    tracing::warn!("aetheris settings: loading {part:?}: {}", f.msg);
                    if f.grant {
                        Load::Grant
                    } else {
                        Load::Failed(f.msg)
                    }
                }
            };
            match part {
                Part::Settings => m.settings = load,
                Part::Devices => m.devices = load,
                Part::Admin => m.admin = load,
                Part::Instance => m.instance = load,
                Part::Audit => m.audit = load,
            }
        }
        AdminResult::Audit { append, gen, r } => app.ae_admin.audit_result(gen, append, r),
        AdminResult::Me(me) => app.ae_admin.me = me,
        AdminResult::Done(p, r) => match r {
            Ok(v) => {
                let m = &mut app.ae_admin;
                for a in &p.clear {
                    m.drafts.remove(a);
                    m.picks.remove(a);
                }
                let mut done = p.done.clone();
                match &p.req {
                    Req::Settings(_) => m.settings = Load::Ready(v.clone()),
                    Req::Devices(body) => {
                        if body.get("action").and_then(Value::as_str) == Some("pair") {
                            let code = str_of(&v, "code").to_string();
                            if !code.is_empty() {
                                m.pair = Some(PairShown {
                                    code,
                                    link: str_of(&v, "link").to_string(),
                                    desktop: str_of(body, "kind") == "desktop",
                                    at: Instant::now(),
                                });
                            }
                        } else {
                            load(app, Part::Devices);
                        }
                    }
                    Req::Groups(_) | Req::Guests(_) => {
                        if let Some(st) = v.get("state").filter(|s| s.is_object()) {
                            m.admin = Load::Ready(st.clone());
                        }
                        if v.get("synced").and_then(Value::as_bool) == Some(false) {
                            done = format!(
                                "{} (not yet sent to the backend: see the group's status)",
                                done.trim_end_matches('.')
                            );
                        }
                        let secret = v
                            .get("invite")
                            .and_then(|i| i.get("url"))
                            .and_then(Value::as_str)
                            .or_else(|| v.get("token").and_then(Value::as_str));
                        if let (Some(value), Some(title)) = (secret, p.secret_title.clone()) {
                            app.ae_admin.secret = Some(Secret {
                                tab: TAB_GUESTS,
                                title,
                                value: value.to_string(),
                            });
                            app.state.ae.settings.form_state.scroll = 0.0;
                            app.state.ae.settings.form_state.scroll_target = None;
                        }
                    }
                }
                status(app, done);
            }
            Err(f) => {
                tracing::warn!("aetheris settings: change failed: {}", f.msg);
                if f.grant {
                    let m = &mut app.ae_admin;
                    match &p.req {
                        Req::Devices(_) => m.devices = Load::Grant,
                        Req::Groups(_) | Req::Guests(_) => m.admin = Load::Grant,
                        Req::Settings(_) => {}
                    }
                }
                if let Req::Settings(_) = &p.req {
                    status(app, format!("Couldn't save the setting: {}", f.msg));
                    load(app, Part::Settings);
                } else {
                    failed(app, &f);
                }
            }
        },
    }
    rebuild(app);
}

// ---------------------------------------------------------------------------------------------
// The screen
// ---------------------------------------------------------------------------------------------

fn site(app: &App) -> String {
    let from_instance = app
        .ae_admin
        .instance
        .ready()
        .map(|v| str_of(v, "url").to_string())
        .filter(|u| !u.is_empty());
    from_instance
        .or_else(|| app.ae.client.as_ref().map(|c| c.base_url().to_string()))
        .unwrap_or_else(|| app.config.aetheris.url.clone())
        .trim_end_matches('/')
        .to_string()
}

/// The website's settings page for the active tab.
fn web_page(app: &App) -> String {
    let path = match app.state.ae.settings.active {
        TAB_GUESTS | TAB_PERMS => "/settings/guests",
        TAB_AUDIT => "/settings/audit",
        _ => "/settings",
    };
    let base = site(app);
    let base = if base.contains("://") {
        base
    } else {
        format!("https://{base}")
    };
    format!("{base}{path}")
}

fn open_in_browser(app: &mut App, url: &str) {
    let cmd = format!("xdg-open {}", launcher::desktop::shell_quote(url));
    if let Err(e) = launcher::runner::spawn_detached(&cmd, app.hypr.is_some()) {
        tracing::warn!("open {url}: {e:#}");
        status(app, format!("Couldn't open the browser: {e}"));
    } else {
        status(app, format!("Opened {url} in the browser."));
    }
}

/// Fill `app.state.ae.settings` (tabs and the active tab's form).
pub fn rebuild(app: &mut App) {
    let f = &mut app.state.ae.settings;
    if f.tabs.is_empty() {
        f.tabs = TABS.iter().map(|s| s.to_string()).collect();
    }
    f.title = "Settings".into();
    let tab = f.active.min(TABS.len() - 1);
    let (form, actions) = if tab == TAB_DESKTOP {
        (super::aetheris::form(app), Vec::new())
    } else {
        let ctx = Ctx {
            paired: paired(app),
            site: site(app),
        };
        build(&app.ae_admin, &ctx, tab)
    };
    app.ae_admin.actions = actions;
    let f = &mut app.state.ae.settings;
    let mut form = form;
    // Keep what is being typed in the field being edited.
    if let Some(editing) = f.form_state.editing {
        match f.form.control(editing).cloned() {
            Some(old)
                if matches!(
                    form.control(editing).map(|c| &c.kind),
                    Some(ui::form::ControlKind::Text { .. })
                ) =>
            {
                if let Some(c) = form.control_mut(editing) {
                    c.kind = old.kind;
                }
            }
            _ => f.form_state.editing = None,
        }
    }
    f.form = form;
    app.mark_overlay_dirty();
    app.mark_canvas_dirty();
}

pub fn select_tab(app: &mut App, tab: usize) {
    let f = &mut app.state.ae.settings;
    f.active = tab.min(TABS.len() - 1);
    f.form_state = Default::default();
    app.ae_admin.confirm = None;
    match f.active {
        TAB_AUDIT => {
            if app.ae_admin.admin.ready().is_none() {
                load(app, Part::Admin);
            }
            load_audit(app, false);
        }
        TAB_DEVICES => load(app, Part::Devices),
        TAB_GUESTS | TAB_PERMS if !matches!(app.ae_admin.admin, Load::Ready(_)) => {
            load(app, Part::Admin)
        }
        _ => {}
    }
    rebuild(app);
}

/// The settings screen opened: load what it shows.
pub fn open(app: &mut App) {
    let m = &mut app.ae_admin;
    // Secrets and pending confirmations don't outlive the screen.
    m.secret = None;
    m.pair = None;
    m.confirm = None;
    m.devices_busy = false;
    app.state.ae.settings.status = None;
    app.state.ae.settings.form_state.editing = None;
    load_all(app);
    rebuild(app);
}

/// The settings screen is on screen (the Aetheris app or a chat panel showing it).
fn visible(app: &App) -> bool {
    app.state.ae.screen == ui::state::AeScreen::Settings && crate::aetheris::chat_visible(app)
}

/// Once a second: refresh the devices (presence) while their tab is on screen; drop a pairing
/// code once it has expired.
pub fn tick(app: &mut App) {
    if app
        .ae_admin
        .pair
        .as_ref()
        .is_some_and(|p| p.at.elapsed() >= PAIR_VALID)
    {
        app.ae_admin.pair = None;
        if visible(app) {
            rebuild(app);
        }
    }
    if !visible(app) || app.state.ae.settings.active != TAB_DEVICES {
        return;
    }
    let m = &app.ae_admin;
    if matches!(m.devices, Load::Ready(_))
        && !m.devices_busy
        && m.devices_at.is_none_or(|t| t.elapsed() >= DEVICES_EVERY)
    {
        load(app, Part::Devices);
    }
}

pub fn on_change(app: &mut App, platform: &mut Platform<AppEvent>, id: u32, ch: Change) {
    if app.state.ae.settings.active == TAB_DESKTOP {
        super::aetheris::on_change(app, platform, id, ch);
        return;
    }
    let Some(action) = app
        .ae_admin
        .actions
        .iter()
        .find(|(i, _)| *i == id)
        .map(|(_, a)| a.clone())
    else {
        return;
    };
    let action = resolve(&app.ae_admin, action, &ch);
    let confirm_first = app.ae_admin.needs_confirm(&action, &ch);
    if !confirm_first {
        app.ae_admin.confirm = None;
    }
    let m = &mut app.ae_admin;
    match (&action, &ch) {
        (a, Change::Text(t)) if a.is_text() => {
            m.drafts.insert(a.clone(), t.clone());
            return;
        }
        (Action::PairKind, Change::Choice(i)) => {
            m.pair_kind = *i;
            return;
        }
        (Action::PairTtl, Change::Choice(i)) => {
            m.pair_ttl = *i;
            return;
        }
        (Action::NewGuestGroups, Change::ListAction(i)) => {
            let s = m.admin.ready().map(admin_state).unwrap_or_default();
            if let Some(g) = s.groups.get(*i) {
                let cur = m.picks.get(&action).cloned().unwrap_or_default();
                m.picks.insert(action.clone(), toggled(&cur, &g.id));
            }
            return;
        }
        (Action::TokenGroups(gid), Change::ListAction(i)) => {
            let s = m.admin.ready().map(admin_state).unwrap_or_default();
            if let Some(g) = s.guest(*gid) {
                if let Some(x) = g.groups.get(*i) {
                    let cur = m
                        .picks
                        .get(&action)
                        .cloned()
                        .unwrap_or_else(|| g.groups.clone());
                    m.picks.insert(action.clone(), toggled(&cur, x));
                }
            }
            return;
        }
        (Action::AuditGuest, Change::Choice(i)) => {
            m.audit_guest = *i;
            load_audit(app, false);
            return;
        }
        (Action::AuditGroup, Change::Choice(i)) => {
            m.audit_group = *i;
            load_audit(app, false);
            return;
        }
        (Action::AuditRefresh, Change::Button) => {
            load_audit(app, false);
            return;
        }
        (Action::AuditOlder, _) => {
            load_audit(app, true);
            return;
        }
        (Action::OpenWebsite, _) => {
            let url = web_page(app);
            open_in_browser(app, &url);
            return;
        }
        (Action::CopySecret, _) => {
            if let Some(v) = m.secret.as_ref().map(|s| s.value.clone()) {
                platform.copy_to_clipboard(v);
                status(app, "Copied.");
            }
            return;
        }
        (Action::DismissSecret, _) => {
            m.secret = None;
            return;
        }
        (Action::CopyPairCode, _) | (Action::CopyPairLink, _) => {
            let v = m.pair.as_ref().map(|p| {
                if action == Action::CopyPairCode {
                    p.code.clone()
                } else {
                    p.link.clone()
                }
            });
            if let Some(v) = v {
                platform.copy_to_clipboard(v);
                status(app, "Copied.");
            }
            return;
        }
        (Action::Reload, _) => {
            status(app, "Loading…");
            load_all(app);
            return;
        }
        _ => {}
    }
    if confirm_first && m.confirm.as_ref() != Some(&action) {
        let text = confirm_text(m, &action);
        m.confirm = Some(action);
        status(app, text);
        return;
    }
    m.confirm = None;
    let Some(p) = request(m, &action, &ch) else {
        return;
    };
    if !paired(app) {
        status(app, "Pair this desktop first (the This desktop tab).");
        return;
    }
    // The switches move at once (the website does the same); a failure reloads.
    if let (Req::Settings(Value::Object(patch)), Load::Ready(Value::Object(cur))) =
        (&p.req, &mut app.ae_admin.settings)
    {
        for (k, v) in patch {
            cur.insert(k.clone(), v.clone());
        }
    }
    status(app, "Working…");
    spawn(app, move |c| {
        let r = run(c, &p.req).map_err(|e| Fail::from(&e, !matches!(p.req, Req::Settings(_))));
        AdminResult::Done(p, r)
    });
}

/// The wheel over the settings form (`px` positive: down).
pub fn wheel(app: &mut App, platform: &mut Platform<AppEvent>, px: f32) {
    let _ = &platform;
    scroll_px(app, px);
}

/// Scroll the form by `px` (eased in an overlay, at once in a panel, which has no frame loop
/// for it).
pub fn scroll_px(app: &mut App, px: f32) {
    let max = super::max_scroll(app, super::Which::Aetheris);
    let animate = app.state.animations && app.state.overlay.is_some();
    let fs = &mut app.state.ae.settings.form_state;
    let from = fs.scroll_target.unwrap_or(fs.scroll);
    let to = (from + px).clamp(0.0, max.max(0.0));
    if animate {
        fs.scroll_target = Some(to);
    } else {
        fs.scroll = to;
        fs.scroll_target = None;
    }
}

#[cfg(test)]
mod tests;
