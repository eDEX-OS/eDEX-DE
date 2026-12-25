//! The owner's controls over Aetheris itself, as the web app has them (`Controls.tsx`,
//! `lib/control.ts`): "Stop Aetheris" (a hard kill of its running turn, at once), "Resume" while it
//! is on hold, "Stop all agents" (after a confirmation listing them), "N messages waiting · Read
//! now", and a project's "Stop" (after a confirmation). `GET control` is polled every 10 s while
//! the chat is on screen; `control` events on `main` update it sooner. A backend without the
//! routes (404) hides the controls.

use aetheris_client::control::{self, ControlState};
use aetheris_client::{Event, Thread};
use ui::state::{AeConfirm, AeConfirmKind, AeControl};

use crate::aetheris::{job, AeEvent};
use crate::app::App;

const POLL: std::time::Duration = std::time::Duration::from_secs(10);

/// Once a second: poll `GET control` every 10 s while the chat is on screen.
pub fn tick(app: &mut App) {
    if app.ae.client.is_none() || !app.state.ae.paired || !crate::aetheris::chat_visible(app) {
        return;
    }
    let now = std::time::Instant::now();
    if app
        .ae
        .control_polled
        .is_some_and(|t| now.duration_since(t) < POLL)
    {
        return;
    }
    app.ae.control_polled = Some(now);
    poll(app);
}

fn poll(app: &App) {
    crate::aetheris::job(app, |c| match c.control_state() {
        Ok(s) => Some(AeEvent::Control(s)),
        // Offline or a blip: keep the last known state.
        Err(e) => {
            tracing::debug!("aetheris control: {e}");
            None
        }
    });
}

pub fn on_state(app: &mut App, s: Option<ControlState>) {
    app.ae.control = s;
    if app.ae.control.is_none() {
        app.state.ae.confirm = None;
    }
    rebuild(app);
}

/// A live event: `control` on `main` folds into the state; a live-only `notice` on `main`
/// acknowledges a control ("Got it — …").
pub fn on_event(app: &mut App, e: &Event) {
    if e.thread != "main" {
        return;
    }
    if e.kind == "control" {
        let s = app.ae.control.get_or_insert_with(ControlState::default);
        control::apply_control_event(s, &e.data);
    } else if e.kind == "notice" && e.id.is_none() {
        if let Some(t) = e.data.get("text").and_then(|v| v.as_str()) {
            app.state.ae.toast = Some((t.to_string(), false));
        }
    }
}

pub fn on_done(app: &mut App, text: String, err: bool) {
    app.ae.control_working = None;
    // The confirmation closes on success; on failure it stays with the error in the status bar.
    if !err {
        app.state.ae.confirm = None;
    }
    app.state.ae.toast = Some((text, err));
    poll(app);
    crate::aetheris::rebuild(app);
}

/// The view's `control` from the state, the thread list and the request in flight.
pub fn rebuild(app: &mut App) {
    app.state.ae.control = view(
        app.ae.control.as_ref(),
        &app.ae.raw_threads,
        app.ae.control_working.as_deref(),
    );
}

/// A worker with a live process (the web's `stoppable`).
fn stoppable(t: &Thread) -> bool {
    t.worker
        .as_ref()
        .is_some_and(|w| matches!(w.state.as_str(), "running" | "background" | "idle"))
}

/// The agents "Stop all agents" would end: live project workers, not archived.
pub fn running_agents(threads: &[Thread]) -> Vec<String> {
    threads
        .iter()
        .filter(|t| t.kind == "project" && !t.archived && stoppable(t))
        .map(|t| t.title.clone())
        .collect()
}

pub fn view(
    s: Option<&ControlState>,
    threads: &[Thread],
    working: Option<&str>,
) -> Option<AeControl> {
    let s = s?;
    let agents = running_agents(threads);
    Some(AeControl {
        held: s.hold.active,
        hold_text: control::hold_text(&s.hold),
        hold_reason: s.hold.reason.clone(),
        hold_by: s.hold.by.clone(),
        busy: s.busy,
        activity: s.activity.clone(),
        waiting: control::waiting_text(s.pending),
        live: s.live.max(agents.len() as u32),
        agents,
        cap: s.cap,
        working: working.map(str::to_string),
    })
}

pub fn stop_all_confirm(names: Vec<String>) -> AeConfirm {
    AeConfirm {
        kind: AeConfirmKind::StopAll,
        title: match names.len() {
            0 => "Stop all agents?".into(),
            1 => "Stop 1 agent?".into(),
            n => format!("Stop {n} agents?"),
        },
        body: control::stop_all_text(&names),
        list: names,
        yes: "Stop them".into(),
    }
}

pub fn stop_agent_confirm(thread: &str, title: &str) -> AeConfirm {
    AeConfirm {
        kind: AeConfirmKind::StopAgent(thread.to_string()),
        title: format!("Stop {title}?"),
        body: "Kills its process tree now. A new message resumes it.".into(),
        list: Vec::new(),
        yes: "Stop agent".into(),
    }
}

/// "Stop all agents": asks first.
pub fn ask_stop_all(app: &mut App) {
    let names = app
        .state
        .ae
        .control
        .as_ref()
        .map(|c| c.agents.clone())
        .unwrap_or_default();
    app.state.ae.confirm = Some(stop_all_confirm(names));
}

/// A project's "Stop": asks first.
pub fn ask_stop_agent(app: &mut App, thread: &str) {
    let title = app
        .state
        .ae
        .threads
        .iter()
        .find(|t| t.id == thread)
        .map(|t| t.title.clone())
        .unwrap_or_else(|| thread.to_string());
    app.state.ae.confirm = Some(stop_agent_confirm(thread, &title));
}

/// The confirmation's "Stop them" / "Stop agent".
pub fn confirm(app: &mut App) {
    let Some(c) = app.state.ae.confirm.clone() else {
        return;
    };
    match c.kind {
        AeConfirmKind::StopAll => run(app, "stop-agents"),
        AeConfirmKind::StopAgent(thread) => {
            app.state.ae.confirm = None;
            crate::aetheris::control(app, &thread, "stop");
        }
    }
}

/// Runs an owner control (`hold:stop`, `hold:resume`, `stop-agents`, `read-now`); one at a time.
pub fn run(app: &mut App, what: &'static str) {
    if app.ae.control_working.is_some() || app.ae.client.is_none() {
        return;
    }
    app.ae.control_working = Some(what.to_string());
    app.state.ae.toast = Some((
        match what {
            "hold:stop" => "Stopping Aetheris…",
            "hold:resume" => "Resuming Aetheris…",
            "stop-agents" => "Stopping all agents…",
            _ => "Reading the waiting messages now…",
        }
        .into(),
        false,
    ));
    job(app, move |c| {
        let r = match what {
            "hold:stop" => c.hold("stop", None).map(|d| control::stop_result(&d)),
            "hold:resume" => c.hold("resume", None).map(|_| "Resumed.".to_string()),
            "stop-agents" => c
                .stop_agents()
                .map(|t| if t.is_empty() { "Stopped.".into() } else { t }),
            _ => c.read_now().map(|t| {
                if t.is_empty() {
                    "Reading them now.".into()
                } else {
                    t
                }
            }),
        };
        Some(match r {
            Ok(t) => AeEvent::ControlDone(t, false),
            Err(e) => AeEvent::ControlDone(
                match what {
                    "hold:stop" => format!("Couldn't stop Aetheris: {e}"),
                    "hold:resume" => format!("Couldn't resume: {e}"),
                    "stop-agents" => format!("Couldn't stop the agents: {e}"),
                    _ => format!("Read now: {e}"),
                },
                true,
            ),
        })
    });
    rebuild(app);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn thread(id: &str, kind: &str, state: Option<&str>, archived: bool) -> Thread {
        let mut v = json!({"id": id, "kind": kind, "title": id, "archived": archived});
        if let Some(s) = state {
            v["worker"] = json!({"id": 1, "state": s});
        }
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn running_agents_are_live_unarchived_projects() {
        let threads = vec![
            thread("main", "main", None, false),
            thread("a", "project", Some("running"), false),
            thread("b", "project", Some("background"), false),
            thread("c", "project", Some("idle"), false),
            thread("d", "project", Some("suspended"), false),
            thread("e", "project", Some("running"), true),
            thread("f", "project", None, false),
        ];
        assert_eq!(running_agents(&threads), ["a", "b", "c"]);
    }

    #[test]
    fn view_follows_the_state() {
        assert_eq!(view(None, &[], None), None);
        let s = control::parse_control(&json!({
            "hold": {"active": true, "reason": "looping", "by": "Ari"},
            "main": {"busy": true, "pending": 3, "activity": "mail"},
            "agents": {"live": 1, "cap": 6}
        }));
        let threads = vec![
            thread("a", "project", Some("running"), false),
            thread("b", "project", Some("idle"), false),
        ];
        let v = view(Some(&s), &threads, Some("read-now")).unwrap();
        assert!(v.held && v.busy);
        assert_eq!(v.hold_text, "Aetheris is on hold — looping");
        assert_eq!(v.waiting.as_deref(), Some("3 messages waiting"));
        // The larger of the list and the server's count.
        assert_eq!((v.live, v.cap), (2, 6));
        assert_eq!(v.working.as_deref(), Some("read-now"));
        let idle = view(Some(&ControlState::default()), &[], None).unwrap();
        assert_eq!((idle.waiting, idle.live), (None, 0));
    }

    #[test]
    fn confirmations_name_what_they_stop() {
        let c = stop_all_confirm(vec!["aurora".into(), "edex".into()]);
        assert_eq!(c.kind, AeConfirmKind::StopAll);
        assert_eq!(c.title, "Stop 2 agents?");
        assert!(c
            .body
            .starts_with("This ends all 2 agents now: aurora, edex."));
        assert_eq!(c.list.len(), 2);
        let c = stop_agent_confirm("project:edex", "edex-de");
        assert_eq!(c.kind, AeConfirmKind::StopAgent("project:edex".into()));
        assert_eq!(c.title, "Stop edex-de?");
    }
}
