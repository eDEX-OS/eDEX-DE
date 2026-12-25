//! The owner's controls over Aetheris itself (the protocol's "Owner controls"; the web app's
//! `lib/control.ts`): hold (stop / resume Aetheris), stop every agent, read the waiting messages
//! now. Pure parsing and wording; the requests are on [`crate::Client`].

use serde_json::Value;

/// `hold` of `GET control`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hold {
    pub active: bool,
    pub since: Option<f64>,
    pub by: String,
    pub reason: String,
    /// `flag`, `directive` or empty.
    pub source: String,
}

/// `GET control`: missing parts read as "nothing going on".
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ControlState {
    pub hold: Hold,
    /// Aetheris (`main`) is in a turn, how many messages wait for it, what it is doing.
    pub busy: bool,
    pub pending: u32,
    pub activity: String,
    /// Live agents and the cap.
    pub live: u32,
    pub cap: u32,
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}

fn count(v: &Value, k: &str) -> u32 {
    v.get(k)
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite())
        .map(|n| n.max(0.0).floor().min(u32::MAX as f64) as u32)
        .unwrap_or(0)
}

pub fn parse_hold(v: &Value) -> Hold {
    let source = s(v, "source");
    Hold {
        active: v.get("active").and_then(Value::as_bool) == Some(true),
        since: v
            .get("since")
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite()),
        by: s(v, "by"),
        reason: s(v, "reason"),
        source: if source == "flag" || source == "directive" {
            source
        } else {
            String::new()
        },
    }
}

/// `GET control` → the state.
pub fn parse_control(v: &Value) -> ControlState {
    let null = Value::Null;
    let main = v.get("main").unwrap_or(&null);
    let agents = v.get("agents").unwrap_or(&null);
    ControlState {
        hold: parse_hold(v.get("hold").unwrap_or(&null)),
        busy: main.get("busy").and_then(Value::as_bool) == Some(true),
        pending: count(main, "pending"),
        activity: s(main, "activity"),
        live: count(agents, "live"),
        cap: count(agents, "cap"),
    }
}

/// A `control` event on thread `main` (`{hold}` and/or `{inbox: {pending, busy}}`) folded in.
pub fn apply_control_event(state: &mut ControlState, data: &Value) {
    if let Some(h) = data.get("hold") {
        state.hold = parse_hold(h);
    }
    if let Some(i) = data.get("inbox") {
        if i.get("pending").is_some() {
            state.pending = count(i, "pending");
        }
        if let Some(b) = i.get("busy") {
            state.busy = b.as_bool() == Some(true);
        }
    }
}

/// "Aetheris is on hold — <reason>" (no reason: just the first part).
pub fn hold_text(h: &Hold) -> String {
    let r = h.reason.trim();
    if r.is_empty() {
        "Aetheris is on hold".into()
    } else {
        format!("Aetheris is on hold — {r}")
    }
}

/// "1 message waiting", "3 messages waiting"; `None` when nothing waits.
pub fn waiting_text(pending: u32) -> Option<String> {
    match pending {
        0 => None,
        1 => Some("1 message waiting".into()),
        n => Some(format!("{n} messages waiting")),
    }
}

/// The warning before "Stop all agents", naming the agents it ends.
pub fn stop_all_text(names: &[String]) -> String {
    if names.is_empty() {
        return "No agent shows as running here; the server stops any it still has.".into();
    }
    let n = if names.len() == 1 {
        "1 agent".to_string()
    } else {
        format!("all {} agents", names.len())
    };
    format!(
        "This ends {n} now: {}. Their sessions end; a new message starts them again.",
        names.join(", ")
    )
}

/// The short result of "Stop Aetheris" (`POST control/hold {action: "stop"}` →
/// `{killed, tools, dropped}`).
pub fn stop_result(d: &Value) -> String {
    let Some(killed) = d.get("killed").and_then(Value::as_bool) else {
        return "Stopped.".into(); // an older backend: a hold, no kill report
    };
    if !killed {
        return "Nothing was running.".into();
    }
    let plural = |n: u32, one: &str, many: &str| {
        if n == 1 {
            format!("1 {one}")
        } else {
            format!("{n} {many}")
        }
    };
    let mut out = vec!["Stopped.".to_string()];
    let tools = count(d, "tools");
    if tools > 0 {
        out.push(format!(
            "{} aborted.",
            plural(tools, "tool call", "tool calls")
        ));
    }
    let dropped = count(d, "dropped");
    if dropped > 0 {
        out.push(format!(
            "{} dropped.",
            plural(dropped, "queued message", "queued messages")
        ));
    }
    out.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_control_with_defaults() {
        assert_eq!(parse_control(&json!({})), ControlState::default());
        let c = parse_control(&json!({
            "hold": {"active": true, "since": 1.5, "by": "Ari", "reason": "looping", "source": "flag"},
            "main": {"busy": true, "pending": 3.7, "activity": "reading mail"},
            "agents": {"live": 2, "cap": -4}
        }));
        assert!(c.hold.active && c.busy);
        assert_eq!(c.hold.since, Some(1.5));
        assert_eq!(c.hold.source, "flag");
        assert_eq!((c.pending, c.live, c.cap), (3, 2, 0));
        assert_eq!(c.activity, "reading mail");
        assert_eq!(parse_hold(&json!({"source": "x"})).source, "");
    }

    #[test]
    fn control_events_fold_in() {
        let mut c = ControlState {
            busy: true,
            pending: 2,
            ..Default::default()
        };
        apply_control_event(&mut c, &json!({"inbox": {"pending": 5}}));
        assert_eq!((c.pending, c.busy), (5, true));
        apply_control_event(
            &mut c,
            &json!({"hold": {"active": true}, "inbox": {"busy": false}}),
        );
        assert!(c.hold.active && !c.busy);
        assert_eq!(c.pending, 5);
    }

    #[test]
    fn wording() {
        assert_eq!(hold_text(&Hold::default()), "Aetheris is on hold");
        let h = Hold {
            reason: " looping ".into(),
            ..Default::default()
        };
        assert_eq!(hold_text(&h), "Aetheris is on hold — looping");
        assert_eq!(waiting_text(0), None);
        assert_eq!(waiting_text(1).unwrap(), "1 message waiting");
        assert_eq!(waiting_text(4).unwrap(), "4 messages waiting");
        assert_eq!(
            stop_all_text(&["a".into()]),
            "This ends 1 agent now: a. Their sessions end; a new message starts them again."
        );
        assert!(stop_all_text(&["a".into(), "b".into()])
            .starts_with("This ends all 2 agents now: a, b."));
        assert_eq!(stop_result(&json!({"ok": true})), "Stopped.");
        assert_eq!(
            stop_result(&json!({"killed": false})),
            "Nothing was running."
        );
        assert_eq!(
            stop_result(&json!({"killed": true, "tools": 1, "dropped": 2})),
            "Stopped. 1 tool call aborted. 2 queued messages dropped."
        );
    }
}
