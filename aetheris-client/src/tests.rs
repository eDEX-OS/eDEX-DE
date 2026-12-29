//! Unit tests: URL normalising, turn summaries and the documented JSON shapes.

use super::*;
use serde_json::json;

#[test]
fn normalise_url_accepts() {
    let ok = |i: &str| normalise_url(i).unwrap();
    assert_eq!(ok("aetheris.example.com/"), "https://aetheris.example.com");
    assert_eq!(
        ok("  Aetheris.Example.COM  "),
        "https://aetheris.example.com"
    );
    assert_eq!(
        ok("https://aetheris.example.com"),
        "https://aetheris.example.com"
    );
    assert_eq!(
        ok("HTTPS://aetheris.example.com///"),
        "https://aetheris.example.com"
    );
    assert_eq!(
        ok("http://aetheris.example.com"),
        "https://aetheris.example.com"
    );
    assert_eq!(
        ok("aetheris.example.com:8443"),
        "https://aetheris.example.com:8443"
    );
    assert_eq!(ok("example.com/aetheris/"), "https://example.com/aetheris");
    assert_eq!(ok("example.com/?x=1#y"), "https://example.com");
    assert_eq!(ok("http://localhost:3000/"), "http://localhost:3000");
    assert_eq!(ok("localhost:3000"), "http://localhost:3000");
    assert_eq!(ok("https://localhost"), "https://localhost");
    assert_eq!(ok("http://127.0.0.1:8080"), "http://127.0.0.1:8080");
    assert_eq!(ok("http://[::1]:3000"), "http://[::1]:3000");
    assert_eq!(ok("http://10.0.0.5:3000"), "https://10.0.0.5:3000");
    assert_eq!(ok("my-host"), "https://my-host");
}

#[test]
fn normalise_url_rejects() {
    for bad in [
        "",
        "   ",
        "https://",
        "ftp://example.com",
        "aetheris://pair?server=x",
        "exa mple.com",
        "user:pw@example.com",
        "example..com",
        "-example.com",
        "example.com:0",
        "example.com:99999",
        "example.com:abc",
        "exa_mple.com",
        "[::1",
        "[nope]:80",
        "https://example.com//x",
        "://example.com",
    ] {
        assert!(normalise_url(bad).is_err(), "{bad:?} should be rejected");
    }
}

#[test]
fn pair_link() {
    assert_eq!(
        parse_pair_link("aetheris://pair?server=https%3A%2F%2Faetheris.example.com&code=AB12CD34"),
        Some(("https://aetheris.example.com".into(), "AB12CD34".into()))
    );
    assert_eq!(
        parse_pair_link("aetheris://pair?code=X&server=aetheris.example.com/"),
        Some(("https://aetheris.example.com".into(), "X".into()))
    );
    assert_eq!(parse_pair_link("aetheris://pair?server=x.y"), None);
    assert_eq!(parse_pair_link("https://x.y/?code=1"), None);
}

#[test]
fn turn_summary_doc_example() {
    let d = json!({"seconds": 20.0, "thinking_seconds": 12.2, "tool_calls": 3, "bash_calls": 1,
                   "status": "done", "cost_usd": 0.12});
    assert_eq!(
        turn_summary(&d),
        "Thought for 12 s, ran 3 tool calls and 1 bash script"
    );
    // The whole event works too.
    let ev =
        json!({"id": 5, "ts": 1.0, "thread": "main", "kind": "turn_end", "turn": "t1", "data": d});
    assert_eq!(
        turn_summary(&ev),
        "Thought for 12 s, ran 3 tool calls and 1 bash script"
    );
}

#[test]
fn turn_summary_variants() {
    let s = |v: Value| turn_summary(&v);
    assert_eq!(
        s(json!({"thinking_seconds": 1, "tool_calls": 1, "bash_calls": 2})),
        "Thought for 1 s, ran 1 tool call and 2 bash scripts"
    );
    assert_eq!(s(json!({"thinking_seconds": 4.4})), "Thought for 4 s");
    assert_eq!(s(json!({"thinking_seconds": 0.2})), "Thought for 1 s");
    assert_eq!(s(json!({"thinking_seconds": 125})), "Thought for 2 min 5 s");
    assert_eq!(s(json!({"thinking_seconds": 120})), "Thought for 2 min");
    assert_eq!(s(json!({"tool_calls": 1})), "Ran 1 tool call");
    assert_eq!(
        s(json!({"bash_calls": 3, "tool_calls": 0})),
        "Ran 3 bash scripts"
    );
    assert_eq!(
        s(json!({"thinking_seconds": 3, "bash_calls": 1})),
        "Thought for 3 s, ran 1 bash script"
    );
    assert_eq!(s(json!({"seconds": 3.0})), "Finished in 3 s");
    assert_eq!(s(json!({})), "Finished");
    assert_eq!(
        s(json!({"tool_calls": null, "thinking_seconds": null})),
        "Finished"
    );
    assert_eq!(
        s(json!({"seconds": 9, "tool_calls": 2, "status": "interrupted"})),
        "Ran 2 tool calls · interrupted"
    );
    assert_eq!(
        s(json!({"thinking_seconds": 2, "status": "error"})),
        "Thought for 2 s · error"
    );
}

#[test]
fn parse_thread_project_example() {
    let v = json!({"id": "project:lapboard", "kind": "project", "title": "lapboard", "project": "lapboard",
     "cwd": "~/Projects/lapboard",
     "worker": {"id": "w1a2b", "kind": "builder", "state": "running", "turns": 12, "steps": 340,
                "activity": "9 steps this turn, last activity 0 min ago: `Bash` pnpm test", "task": "…",
                "background": {"jobs": 0, "waiting_on": []}, "last_activity": 1765600000.0},
     "paused": false, "pending_questions": 1,
     "last": {"ts": 1765600000.0, "preview": "Tests pass; pushing v0.18.0", "event_id": 991}});
    let t: Thread = serde_json::from_value(v).unwrap();
    assert_eq!(
        t,
        Thread {
            id: "project:lapboard".into(),
            kind: "project".into(),
            title: "lapboard".into(),
            project: Some("lapboard".into()),
            worker: Some(Worker {
                id: "w1a2b".into(),
                kind: "builder".into(),
                state: "running".into(),
                activity: "9 steps this turn, last activity 0 min ago: `Bash` pnpm test".into(),
                task: "…".into(),
                turns: 12,
                steps: 340,
                last_activity: Some(1765600000.0),
                background: Some(serde_json::json!({"jobs": 0, "waiting_on": []})),
            }),
            paused: false,
            pending_questions: 1,
            archived: false,
            last_preview: Some("Tests pass; pushing v0.18.0".into()),
            usage: None,
            last_ts: Some(1765600000.0),
            last_event_id: Some(991),
            cwd: Some("~/Projects/lapboard".into()),
            group: None,
            status: None,
            folder: None,
            shared_with: Vec::new(),
            archive: None,
        }
    );
}

#[test]
fn parse_thread_main_with_usage_and_archived() {
    let usage = json!({"enabled": true, "known": true, "level": "yellow", "used": 58.0, "budget": 51.0, "day": 4,
     "resets_at": 1797400800.0, "source": "claude", "fable": 31.0, "as_of": 1797210000.0,
     "max_running": 3, "queued": 1, "queue": [{"kind": "start", "project": "infra", "why": "…", "at": 1797209000.0}],
     "priority_projects": ["lapboard", "enclave"], "priority_chosen": true, "overrides": {"infra": 1797300000.0},
     "non_priority": "run", "budget_paused": [], "throttle_order": [], "line": "…", "error": null});
    let body = json!({"threads": [
        {"id": "main", "kind": "main", "title": "Aetheris", "worker": null, "paused": false,
         "pending_questions": 0, "last": null, "usage": usage},
        {"id": "project:infra", "project": "infra", "state": "done", "archived": true, "worker": null},
    ]});
    let threads: Vec<Thread> = serde_json::from_value(body["threads"].clone()).unwrap();
    assert_eq!(threads[0].kind, "main");
    assert_eq!(threads[0].worker, None);
    assert_eq!(threads[0].last_preview, None);
    assert_eq!(threads[0].usage.as_ref().unwrap()["level"], "yellow");
    // Missing kind/title are derived.
    assert_eq!(threads[1].kind, "project");
    assert_eq!(threads[1].title, "infra");
    assert!(threads[1].archived);
    assert_eq!(threads[1].pending_questions, 0);
}

#[test]
fn parse_worker_unknown_state_and_nulls() {
    let w: Worker = serde_json::from_value(
        json!({"id": "w", "kind": "planner", "state": "hibernating", "activity": null}),
    )
    .unwrap();
    assert_eq!(w.state, "hibernating");
    assert_eq!(w.activity, "");
}

#[test]
fn parse_event_shapes() {
    let e = parse_event(
        r#"{"id": 1042, "ts": 1765600000.5, "thread": "main", "kind": "tool_call", "turn": "t7f3a",
            "data": {"call_id": "c1", "name": "Bash", "input": {"command": "ls"}, "kind": "bash",
                     "summary": "ls", "parent": null}}"#,
    )
    .unwrap();
    assert_eq!(e.id, Some(1042));
    assert_eq!(e.turn.as_deref(), Some("t7f3a"));
    assert_eq!(e.data["kind"], "bash");
    assert!(e.is_persisted());

    let d = parse_event(
        r#"{"ts":1.5,"thread":"main","kind":"text_delta","turn":"t7f3a","data":{"block":1,"text":"On it"}}"#,
    )
    .unwrap();
    assert_eq!(d.id, None);
    assert!(!d.is_persisted());
    assert_eq!(d.data["text"], "On it");

    let m = parse_event(
        r#"{"id": 7, "ts": 2.0, "thread": "project:lapboard", "kind": "message",
            "data": {"role": "user", "text": "hi", "source": "app", "client_id": "c-1",
                     "attachments": [{"id": "att_ab", "name": "screen.png", "mime": "image/png",
                                      "size": 123456, "width": 1080, "height": 2400}]}}"#,
    )
    .unwrap();
    assert_eq!(m.turn, None);
    let atts: Vec<Attachment> = serde_json::from_value(m.data["attachments"].clone()).unwrap();
    assert!(atts[0].is_image());
    assert_eq!(atts[0].width, Some(1080));

    let reset =
        parse_event(r#"{"id":99,"ts":3.0,"thread":"main","kind":"reset","data":{}}"#).unwrap();
    assert_eq!(reset.kind, "reset");
    let tc = parse_event(r#"{"ts":3.0,"thread":"main","kind":"threads_changed"}"#).unwrap();
    assert_eq!(tc.data, Value::Null);

    assert!(matches!(parse_event("{\"kind\": 1}"), Err(Error::Parse(_))));

    // Round trip keeps the shape (no id/turn keys when absent).
    let s = serde_json::to_value(&d).unwrap();
    assert!(s.get("id").is_none());
    assert_eq!(serde_json::from_value::<Event>(s).unwrap(), d);
}

#[test]
fn parse_documents_attachment() {
    let a: Attachment = serde_json::from_value(json!({"id": "att_1", "name": "notes.md",
        "mime": "text/markdown", "size": 812, "width": null, "height": null}))
    .unwrap();
    assert!(!a.is_image());
    assert_eq!(a.width, None);
}

#[test]
fn parse_pairing_and_me() {
    let p: Paired = serde_json::from_value(json!({"token": "adv_123",
        "device": {"id": "d1", "name": "desk", "kind": "desktop", "scopes": ["chat", "status", "notify"],
                   "expires_at": null},
        "instance": {"name": "Aetheris", "url": "https://aetheris.example.com"}}))
    .unwrap();
    assert_eq!(p.token, "adv_123");
    assert_eq!(p.device.scopes, vec!["chat", "status", "notify"]);
    assert!(p.device.caps.is_empty());
    assert_eq!(p.device.expires_at, None);
    assert_eq!(p.instance.version, "");

    let i: Instance = serde_json::from_value(json!({"name": "Aetheris",
        "url": "https://aetheris.example.com", "setup": false, "version": "1.2.3"}))
    .unwrap();
    assert_eq!(i.version, "1.2.3");

    let d: DeviceInfo =
        serde_json::from_value(json!({"id": "d1", "name": "desk", "kind": "desktop",
        "scopes": ["chat"], "caps": ["exec", "notify"], "expires_at": 1797400800.0}))
        .unwrap();
    assert_eq!(d.caps, vec!["exec", "notify"]);
    assert_eq!(d.expires_at, Some(1797400800.0));
}

#[test]
fn parse_channel_events() {
    let hello = r#"{"ts": 1.0, "thread": "device", "kind": "hello", "data": {"device": {"id": "d1",
        "name": "desk", "kind": "desktop", "caps": ["exec", "notify", "screenshot"],
        "scopes": ["chat", "status", "notify", "exec"], "actions": ["exec", "notify"], "since": 1.0},
        "ping_s": 15}}"#;
    assert_eq!(
        parse_channel_event("hello", hello),
        Some(ChannelEvent::Hello {
            actions: vec!["exec".into(), "notify".into()],
            scopes: vec![
                "chat".into(),
                "status".into(),
                "notify".into(),
                "exec".into()
            ],
        })
    );
    let req = r#"{"ts": 2.0, "thread": "device", "kind": "request", "data": {"rid": "dr_ab12",
        "action": "exec", "args": {"command": "uptime", "cwd": "~"}, "reason": "check load",
        "timeout": 120, "ts": 2.0}}"#;
    assert_eq!(
        parse_channel_event("request", req),
        Some(ChannelEvent::Request(DeviceRequest {
            rid: "dr_ab12".into(),
            action: "exec".into(),
            args: json!({"command": "uptime", "cwd": "~"}),
            reason: "check load".into(),
            timeout: 120,
        }))
    );
    // Defaults: timeout 300, empty reason; a float timeout is accepted.
    let r = parse_channel_event(
        "request",
        r#"{"kind":"request","data":{"rid":"dr_1","action":"clipboard","args":{}}}"#,
    );
    assert!(matches!(
        r,
        Some(ChannelEvent::Request(DeviceRequest { timeout: 300, .. }))
    ));
    let r = parse_channel_event(
        "request",
        r#"{"kind":"request","data":{"rid":"dr_1","action":"notify","args":{"title":"t","body":"b"},"timeout":30.0}}"#,
    );
    assert!(matches!(
        r,
        Some(ChannelEvent::Request(DeviceRequest { timeout: 30, .. }))
    ));
    assert_eq!(
        parse_channel_event(
            "cancel",
            r#"{"ts":3,"thread":"device","kind":"cancel","data":{"rid":"dr_ab12"}}"#
        ),
        Some(ChannelEvent::Cancel {
            rid: "dr_ab12".into()
        })
    );
    // Event name used when the payload has no kind; unknown kinds and junk are skipped.
    assert_eq!(
        parse_channel_event("cancel", r#"{"data":{"rid":"x"}}"#),
        Some(ChannelEvent::Cancel { rid: "x".into() })
    );
    assert_eq!(
        parse_channel_event("other", r#"{"kind":"other","data":{}}"#),
        None
    );
    assert_eq!(parse_channel_event("request", "not json"), None);
    assert_eq!(
        parse_channel_event("request", r#"{"kind":"request","data":{}}"#),
        None
    );
}

#[test]
fn device_result_serialisation() {
    let r = DeviceResult {
        rid: "dr_1".into(),
        status: "approved".into(),
        output: Some("ok\n".into()),
        stderr: Some(String::new()),
        exit_code: Some(0),
        ..Default::default()
    };
    assert_eq!(
        serde_json::to_value(&r).unwrap(),
        json!({"rid": "dr_1", "status": "approved", "output": "ok\n", "stderr": "", "exit_code": 0})
    );
    let d = DeviceResult {
        rid: "dr_2".into(),
        status: "denied".into(),
        ..Default::default()
    };
    assert_eq!(
        serde_json::to_value(&d).unwrap(),
        json!({"rid": "dr_2", "status": "denied"})
    );
}

#[test]
fn error_display() {
    assert_eq!(
        Error::Forbidden {
            scope: Some("chat".into())
        }
        .to_string(),
        "this device lacks the chat scope"
    );
    assert_eq!(
        Error::Http(502, "backend unreachable".into()).to_string(),
        "HTTP 502: backend unreachable"
    );
    let _: &dyn std::error::Error = &Error::NotFound;
}

#[test]
fn parse_presence_documented_and_lenient() {
    let doc = json!({"ok": true, "hold": true, "held_until": 1797600180, "pushes_held_until": null,
        "active": [{"client": "web", "kind": "browser", "device_id": null, "self": false, "until": 1797600180},
                   {"client": "android", "kind": "phone", "device_id": 7, "self": false, "until": 1797600100.4}]});
    let p = parse_presence(&doc).unwrap();
    assert!(p.hold);
    assert_eq!(p.held_until, Some(1797600180));
    assert_eq!(p.pushes_held_until, None);
    assert_eq!(p.active.len(), 2);
    assert_eq!(p.active[0].client, "web");
    assert_eq!(p.active[0].device_id, None);
    assert_eq!(p.active[1].device_id, Some(7));
    assert_eq!(p.active[1].until, Some(1797600100));
    assert!(p.holds_at(1797600179));
    assert!(!p.holds_at(1797600180));

    // Older servers: only pushes_held_until. Odd types fall back instead of failing.
    let old = parse_presence(&json!({"ok": true, "pushes_held_until": 1797600000.5})).unwrap();
    assert!(!old.hold && old.held_until.is_none() && old.active.is_empty());
    assert_eq!(old.pushes_held_until, Some(1797600000.5));
    let odd = parse_presence(&json!({"hold": "true", "held_until": "1797600180", "active": [1, {"device_id": "3", "self": 1}]})).unwrap();
    assert!(odd.hold);
    assert_eq!(odd.held_until, Some(1797600180));
    assert_eq!(odd.active.len(), 1);
    assert_eq!(odd.active[0].device_id, Some(3));
    assert!(odd.active[0].is_self);
    // hold without held_until holds.
    assert!(parse_presence(&json!({"hold": true}))
        .unwrap()
        .holds_at(u64::MAX));
    assert!(parse_presence(&json!([1])).is_none());
}

#[test]
fn parse_channel_presence() {
    let data = r#"{"ts": 1.0, "thread": "device", "kind": "presence", "data": {"ok": true, "hold": false, "held_until": null, "pushes_held_until": 1797600180, "active": []}}"#;
    match parse_channel_event("presence", data) {
        Some(ChannelEvent::Presence(p)) => {
            assert!(!p.hold);
            assert_eq!(p.pushes_held_until, Some(1797600180.0));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        parse_channel_event("presence", r#"{"kind": "presence", "data": "x"}"#),
        None
    );
}

#[test]
fn parse_thread_status_tag() {
    let v = serde_json::json!({"id": "project:edex", "kind": "project",
        "status": {"kind": "blocked", "label": "blocked · paused", "detail": "You paused this project.",
                   "tone": "warn", "alert": false}});
    let t: Thread = serde_json::from_value(v).unwrap();
    let st = t.status.unwrap();
    assert_eq!(
        (st.kind.as_str(), st.label.as_str(), st.tone.as_str()),
        ("blocked", "blocked · paused", "warn")
    );
    // A malformed status drops the tag, not the thread.
    let v = serde_json::json!({"id": "project:x", "status": "weird"});
    let t: Thread = serde_json::from_value(v).unwrap();
    assert!(t.status.is_none());
}
