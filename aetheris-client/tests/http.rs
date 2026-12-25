//! Integration tests against a tiny HTTP/1.1 server on 127.0.0.1 that plays the instance.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use aetheris_client::{ChannelEvent, Client, DeviceResult, Error};
use serde_json::{json, Value};

#[derive(Debug, Clone)]
struct Req {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

impl Req {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }
    fn header(&self, k: &str) -> Option<&str> {
        self.headers.get(k).map(String::as_str)
    }
}

type Handler = dyn Fn(&Req, &mut TcpStream) + Send + Sync;

fn read_req(stream: &TcpStream) -> Option<Req> {
    let mut r = BufReader::new(stream.try_clone().ok()?);
    let mut line = String::new();
    r.read_line(&mut line).ok()?;
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();
    let mut headers = HashMap::new();
    loop {
        let mut h = String::new();
        r.read_line(&mut h).ok()?;
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        let (k, v) = h.split_once(':')?;
        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
    }
    let len: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0; len];
    r.read_exact(&mut body).ok()?;
    Some(Req {
        method,
        path,
        headers,
        body,
    })
}

fn respond(s: &mut TcpStream, status: u16, ctype: &str, body: &[u8]) {
    let head = format!(
        "HTTP/1.1 {status} X\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = s.write_all(head.as_bytes());
    let _ = s.write_all(body);
    let _ = s.flush();
}

fn respond_json(s: &mut TcpStream, status: u16, v: Value) {
    respond(s, status, "application/json", v.to_string().as_bytes());
}

fn sse_head(s: &mut TcpStream) {
    let _ = s.write_all(
        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n",
    );
    let _ = s.flush();
}

/// Starts the server; every request is also sent to the returned receiver.
fn serve(handler: Arc<Handler>) -> (String, mpsc::Receiver<Req>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let handler = handler.clone();
            let tx = tx.clone();
            std::thread::spawn(move || {
                if let Some(req) = read_req(&stream) {
                    let _ = tx.send(req.clone());
                    handler(&req, &mut stream);
                }
            });
        }
    });
    (base, rx)
}

const TOKEN: &str = "adv_secret";

fn authed(req: &Req) -> bool {
    req.header("authorization") == Some(&format!("Bearer {TOKEN}"))
}

#[test]
fn pairing_flow() {
    let (base, rx) = serve(Arc::new(|req: &Req, s: &mut TcpStream| {
        match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/api/instance") => respond_json(
                s,
                200,
                json!({"name": "Aetheris", "url": "https://a.example", "setup": false, "version": "2.0"}),
            ),
            ("POST", "/api/device/pair") => respond_json(
                s,
                200,
                json!({"token": TOKEN, "device": {"id": 12, "name": "desk", "kind": "desktop",
                       "scopes": ["chat", "status", "notify"], "expires_at": 1797400800.0},
                       "instance": {"name": "Aetheris", "url": "https://a.example"}}),
            ),
            ("GET", "/api/device/me") if authed(req) => respond_json(
                s,
                200,
                json!({"device": {"id": 12, "name": "desk", "kind": "desktop", "scopes": ["chat"],
                       "caps": ["exec"], "expires_at": null}, "instance": {}, "settings": {}}),
            ),
            ("POST", "/api/device/rotate") if authed(req) => {
                respond_json(s, 200, json!({"token": "adv_new", "expires_at": null}))
            }
            _ => respond_json(s, 401, json!({"error": "unauthorized"})),
        }
    }));
    let mut c = Client::new(&base, None);
    let inst = c.instance().unwrap();
    assert_eq!(inst.version, "2.0");
    let req = rx.recv().unwrap();
    assert!(req
        .header("user-agent")
        .unwrap()
        .starts_with(&format!("eDEX-DE/{}", env!("CARGO_PKG_VERSION"))));
    assert_eq!(req.header("authorization"), None);

    let p = c.pair(" AB12CD34 ", "my-host").unwrap();
    // The server sends the device id as an integer (Ari's first pairing failed on this).
    assert_eq!(p.device.id, "12");
    let req = rx.recv().unwrap();
    assert_eq!(
        req.json(),
        json!({"code": "AB12CD34", "name": "my-host", "kind": "desktop"})
    );
    assert_eq!(req.header("content-type"), Some("application/json"));
    assert_eq!(p.token, TOKEN);
    assert_eq!(p.device.kind, "desktop");
    assert_eq!(p.device.expires_at, Some(1797400800.0));
    assert_eq!(p.instance.url, "https://a.example");

    assert_eq!(c.me(), Err(Error::Unauthorized));
    c.set_token(Some(p.token));
    let me = c.me().unwrap();
    assert_eq!(me.caps, vec!["exec"]);
    assert_eq!(c.rotate().unwrap(), ("adv_new".to_string(), None));
}

#[test]
fn threads_events_and_errors() {
    let (base, rx) = serve(Arc::new(|req: &Req, s: &mut TcpStream| {
        if !authed(req) {
            return respond_json(s, 401, json!({"error": "bad token"}));
        }
        match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/api/a/threads?rooms=1") => respond_json(
                s,
                200,
                json!({"threads": [
                    {"id": "main", "kind": "main", "title": "Aetheris", "worker": null, "paused": false,
                     "pending_questions": 0, "last": {"ts": 1.0, "preview": "hi", "event_id": 3}},
                    {"id": "project:lapboard", "kind": "project", "title": "Lapboard", "project": "lapboard",
                     "worker": {"id": "w1", "kind": "builder", "state": "background", "activity": "Waiting on cargo test",
                                "background": {"jobs": 1, "waiting_on": ["cargo test"]}, "last_activity": 2.0},
                     "paused": false, "pending_questions": 2, "state": "active"}
                ]}),
            ),
            ("GET", p) if p.starts_with("/api/a/threads/project%3Alapboard/events") => {
                respond_json(
                    s,
                    200,
                    json!({"events": [
                    {"id": 10, "ts": 1.0, "thread": "project:lapboard", "kind": "message",
                     "data": {"role": "user", "text": "go", "source": "app"}},
                    {"id": 11, "ts": 2.0, "thread": "project:lapboard", "kind": "turn_start", "turn": "t1",
                     "data": {"actor": "w1", "label": "builder w1"}}
                ], "more": true}),
                )
            }
            ("GET", "/api/a/status") => respond_json(
                s,
                403,
                json!({"error": "this device lacks the status scope", "scope": "status"}),
            ),
            ("GET", "/api/a/usage") => respond_json(s, 503, json!({"error": "backend not ready"})),
            ("GET", "/api/settings") => {
                respond_json(s, 200, json!({"voiceReplies": false, "dictation": true}))
            }
            ("GET", "/api/a/threads/nope/events?limit=200") => {
                respond_json(s, 404, json!({"error": "unknown thread"}))
            }
            _ => respond_json(s, 500, json!({"error": "unexpected"})),
        }
    }));
    let c = Client::new(&base, Some(TOKEN.into()));
    let threads = c.threads().unwrap();
    assert_eq!(
        rx.recv().unwrap().header("authorization"),
        Some("Bearer adv_secret")
    );
    assert_eq!(threads.len(), 2);
    assert_eq!(threads[0].last_preview.as_deref(), Some("hi"));
    assert_eq!(threads[1].title, "Lapboard");
    assert_eq!(threads[1].worker.as_ref().unwrap().state, "background");
    assert_eq!(threads[1].pending_questions, 2);

    let (events, more) = c.events("project:lapboard", Some(12), 1000).unwrap();
    let req = rx.recv().unwrap();
    assert_eq!(
        req.path,
        "/api/a/threads/project%3Alapboard/events?limit=500&before=12"
    );
    assert!(more);
    assert_eq!(
        events.iter().map(|e| e.id).collect::<Vec<_>>(),
        vec![Some(10), Some(11)]
    );
    assert_eq!(events[1].turn.as_deref(), Some("t1"));

    assert_eq!(c.events("nope", None, 200), Err(Error::NotFound));
    assert_eq!(
        c.status(),
        Err(Error::Forbidden {
            scope: Some("status".into())
        })
    );
    assert_eq!(c.usage(), Err(Error::Http(503, "backend not ready".into())));
    assert_eq!(c.settings().unwrap()["dictation"], true);

    let bad = Client::new(&base, Some("adv_wrong".into()));
    assert_eq!(bad.threads(), Err(Error::Unauthorized));

    // Nothing listening: a network error.
    let dead = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://{}", l.local_addr().unwrap())
    };
    assert!(matches!(
        Client::new(&dead, None).instance(),
        Err(Error::Network(_))
    ));
}

#[test]
fn writing_answering_and_control() {
    let answered = Arc::new(AtomicBool::new(false));
    let a2 = answered.clone();
    let (base, rx) = serve(Arc::new(move |req: &Req, s: &mut TcpStream| {
        match (req.method.as_str(), req.path.as_str()) {
            ("POST", "/api/a/threads/project%3Alapboard/messages") => {
                respond_json(s, 202, json!({"ok": true, "event_id": 1044}))
            }
            ("POST", "/api/a/threads/main/messages") => {
                respond_json(s, 422, json!({"error": "text is required"}))
            }
            // An older server that rejects the surface field; a newer one that takes it.
            ("POST", "/api/a/threads/old/messages") => {
                if req.json().get("surface").is_some() {
                    respond_json(s, 422, json!({"error": "unknown field surface"}))
                } else {
                    respond_json(s, 202, json!({"ok": true, "event_id": 7}))
                }
            }
            ("POST", "/api/a/threads/new/messages") => {
                respond_json(s, 202, json!({"ok": true, "event_id": 8}))
            }
            ("POST", "/api/a/questions/q1/answer") => {
                if a2.swap(true, Ordering::SeqCst) {
                    respond_json(s, 409, json!({"error": "already answered"}))
                } else {
                    respond_json(s, 200, json!({"ok": true}))
                }
            }
            ("POST", "/api/a/threads/project%3Alapboard/control") => {
                respond_json(s, 200, json!({"ok": true, "text": "Interrupted lapboard"}))
            }
            ("POST", "/api/a/threads/main/control") => {
                respond_json(s, 409, json!({"error": "not for main"}))
            }
            _ => respond_json(s, 500, json!({})),
        }
    }));
    let c = Client::new(&base, Some(TOKEN.into()));
    let id = c
        .send_message(
            "project:lapboard",
            "look at this",
            "c-1",
            Some("aetheris"),
            &["att_1".to_string(), "att_2".to_string()],
            None,
        )
        .unwrap();
    assert_eq!(id, 1044);
    assert_eq!(
        rx.recv().unwrap().json(),
        json!({"text": "look at this", "client_id": "c-1", "to": "aetheris",
               "attachments": ["att_1", "att_2"]})
    );
    assert_eq!(
        c.send_message("main", "", "c-2", None, &[], None),
        Err(Error::Http(422, "text is required".into()))
    );
    assert_eq!(
        rx.recv().unwrap().json(),
        json!({"text": "", "client_id": "c-2"})
    );

    // The surface goes in the body; an older server's 422 gets the message again without it.
    assert_eq!(
        c.send_message("new", "hi", "c-3", None, &[], Some("desktop-sidebar"))
            .unwrap(),
        8
    );
    assert_eq!(
        rx.recv().unwrap().json(),
        json!({"text": "hi", "client_id": "c-3", "surface": "desktop-sidebar"})
    );
    assert_eq!(
        c.send_message("old", "hi", "c-4", None, &[], Some("desktop-app"))
            .unwrap(),
        7
    );
    assert_eq!(rx.recv().unwrap().json()["surface"], "desktop-app");
    assert_eq!(
        rx.recv().unwrap().json(),
        json!({"text": "hi", "client_id": "c-4"})
    );

    c.answer("q1", "2").unwrap();
    assert_eq!(rx.recv().unwrap().json(), json!({"answer": "2"}));
    assert_eq!(
        c.answer("q1", "2"),
        Err(Error::Conflict("already answered".into()))
    );

    assert_eq!(
        c.control("project:lapboard", "interrupt").unwrap(),
        "Interrupted lapboard"
    );
    let _ = rx.recv();
    assert_eq!(rx.recv().unwrap().json(), json!({"action": "interrupt"}));
    assert_eq!(
        c.control("main", "stop"),
        Err(Error::Conflict("not for main".into()))
    );
}

#[test]
fn upload_and_voice() {
    let (base, rx) = serve(Arc::new(|req: &Req, s: &mut TcpStream| {
        match (req.method.as_str(), req.path.as_str()) {
            ("POST", "/api/a/attachments") if req.body.len() > 3 * 1024 * 1024 => {
                respond_json(s, 413, json!({"error": "too large"}))
            }
            ("POST", "/api/a/attachments") => respond_json(
                s,
                201,
                json!({"attachment": {"id": "att_9f", "name": "my screen.png", "mime": "image/png",
                       "size": req.body.len(), "width": 2, "height": 1}}),
            ),
            ("GET", "/api/a/attachments/att_9f") => respond(s, 200, "image/png", b"\x89PNG"),
            ("POST", "/api/a/stt") => respond_json(
                s,
                200,
                json!({"text": "hello there", "seconds": 1.2, "provider": "x"}),
            ),
            ("POST", "/api/a/tts") => respond(s, 200, "audio/mpeg; charset=binary", b"ID3abc"),
            _ => respond_json(s, 500, json!({})),
        }
    }));
    let c = Client::new(&base, Some(TOKEN.into()));
    let bytes = b"\x89PNG\r\n\x1a\nrest".to_vec();
    let att = c
        .upload(bytes.clone(), "image/png", "my screen.png")
        .unwrap();
    let req = rx.recv().unwrap();
    assert_eq!(req.header("content-type"), Some("image/png"));
    assert_eq!(req.header("x-filename"), Some("my%20screen.png"));
    assert_eq!(req.body, bytes);
    assert_eq!(att.id, "att_9f");
    assert_eq!(att.size, bytes.len() as u64);
    assert!(att.is_image());

    let big = vec![b'a'; 3 * 1024 * 1024 + 1];
    assert_eq!(
        c.upload(big, "text/plain", "clipboard.txt"),
        Err(Error::Http(413, "too large".into()))
    );
    let _ = rx.recv();

    assert_eq!(
        c.attachment("att_9f").unwrap(),
        (b"\x89PNG".to_vec(), "image/png".to_string())
    );
    let _ = rx.recv();

    assert_eq!(
        c.stt(b"OggS....".to_vec(), "audio/ogg").unwrap(),
        "hello there"
    );
    let req = rx.recv().unwrap();
    assert_eq!(req.header("content-type"), Some("audio/ogg"));
    assert_eq!(req.body, b"OggS....");

    assert_eq!(
        c.tts("Hi").unwrap(),
        (b"ID3abc".to_vec(), "audio/mpeg".to_string())
    );
    assert_eq!(rx.recv().unwrap().json(), json!({"text": "Hi"}));
}

#[test]
fn stream_with_ping_and_stop() {
    let (base, rx) = serve(Arc::new(|req: &Req, s: &mut TcpStream| {
        assert_eq!(req.header("accept"), Some("text/event-stream"));
        sse_head(s);
        let _ = s.write_all(
            b"id: 5\r\nevent: message\r\ndata: {\"id\":5,\"ts\":1.0,\"thread\":\"main\",\"kind\":\"message\",\r\n\
              data: \"data\":{\"role\":\"assistant\",\"text\":\"hi\",\"source\":\"aetheris\"}}\r\n\r\n",
        );
        let _ = s.write_all(b": ping\n\n");
        let _ = s.write_all(
            b"event: text_delta\ndata: {\"ts\":2.0,\"thread\":\"main\",\"kind\":\"text_delta\",\"turn\":\"t1\",\"data\":{\"block\":1,\"text\":\"On it\"}}\n\n",
        );
        let _ = s.flush();
        // Keep pinging (more often than the server's 15 s) until the client goes away.
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(50));
            if s.write_all(b": ping\n\n").and_then(|_| s.flush()).is_err() {
                break;
            }
        }
    }));
    let c = Client::new(&base, Some(TOKEN.into()));
    let stop = AtomicBool::new(false);
    let mut seen = Vec::new();
    let t = Instant::now();
    let last = c
        .stream(Some(4), &stop, &mut |ev| {
            seen.push(ev);
            if seen.len() == 2 {
                stop.store(true, Ordering::SeqCst);
            }
        })
        .unwrap();
    assert!(t.elapsed() < Duration::from_secs(5));
    assert_eq!(last, Some(5));
    assert_eq!(rx.recv().unwrap().path, "/api/a/stream?since=4");
    assert_eq!(seen[0].data["text"], "hi");
    assert_eq!(seen[0].id, Some(5));
    assert_eq!(seen[1].id, None);
    assert_eq!(seen[1].kind, "text_delta");
    assert_eq!(seen[1].data["text"], "On it");
}

#[test]
fn stream_ends_with_connection_and_keeps_since() {
    let (base, rx) = serve(Arc::new(|req: &Req, s: &mut TcpStream| {
        if req.path == "/api/a/stream" {
            sse_head(s);
            let _ = s.write_all(b": ping\n\nevent: threads_changed\ndata: {\"ts\":1,\"thread\":\"main\",\"kind\":\"threads_changed\",\"data\":{}}\n\ndata: junk\n\n");
        } else if req.path == "/api/a/stream?since=7" {
            sse_head(s);
            let _ = s.write_all(b"id: 9\nevent: reset\ndata: {\"id\":9,\"ts\":1,\"thread\":\"main\",\"kind\":\"reset\",\"data\":{}}\n\n");
        } else {
            respond_json(s, 401, json!({"error": "expired"}));
        }
    }));
    let c = Client::new(&base, Some(TOKEN.into()));
    let stop = AtomicBool::new(false);
    let mut kinds = Vec::new();
    // Live only: no persisted events, returns None when the server closes.
    assert_eq!(
        c.stream(None, &stop, &mut |e| kinds.push(e.kind)).unwrap(),
        None
    );
    assert_eq!(kinds, vec!["threads_changed"]);
    assert_eq!(rx.recv().unwrap().path, "/api/a/stream");
    // A reset carries the newest id.
    assert_eq!(
        c.stream(Some(7), &stop, &mut |e| kinds.push(e.kind))
            .unwrap(),
        Some(9)
    );
    assert_eq!(kinds.last().unwrap(), "reset");
    let _ = rx.recv();
    // Opening fails: the error comes back.
    assert_eq!(
        c.stream(Some(1), &stop, &mut |_| {}),
        Err(Error::Unauthorized)
    );
    // Already stopped: returns at once with `since`.
    stop.store(true, Ordering::SeqCst);
    assert_eq!(
        c.stream(Some(7), &stop, &mut |_| panic!()).unwrap(),
        Some(7)
    );
}

#[test]
fn device_channel_and_results() {
    let (base, rx) = serve(Arc::new(|req: &Req, s: &mut TcpStream| {
        match (req.method.as_str(), req.path.as_str()) {
            ("GET", p) if p.starts_with("/api/device/channel") => {
                sse_head(s);
                let _ = s.write_all(
                    br#"event: hello
data: {"ts": 1.0, "thread": "device", "kind": "hello", "data": {"device": {"id": 12, "name": "desk", "kind": "desktop", "caps": ["exec", "notify"], "scopes": ["chat", "status", "notify", "exec"], "actions": ["exec", "notify"], "since": 1.0}, "ping_s": 15}}

: ping

event: request
data: {"ts": 2.0, "thread": "device", "kind": "request", "data": {"rid": "dr_ab", "action": "exec", "args": {"command": "uptime"}, "reason": "load check", "timeout": 60, "ts": 2.0}}

event: unknown
data: {"ts": 2.5, "thread": "device", "kind": "unknown", "data": {}}

event: cancel
data: {"ts": 3.0, "thread": "device", "kind": "cancel", "data": {"rid": "dr_ab"}}

"#,
                );
            }
            ("POST", "/api/device/results") => {
                if req.json()["rid"] == "dr_ab" {
                    respond_json(s, 200, json!({"ok": true}))
                } else {
                    respond_json(s, 404, json!({"error": "unknown request"}))
                }
            }
            _ => respond_json(s, 500, json!({})),
        }
    }));
    let c = Client::new(&base, Some(TOKEN.into()));
    let stop = AtomicBool::new(false);
    let mut evs = Vec::new();
    c.channel(&["exec", "notify", "open_url"], &stop, &mut |e| evs.push(e))
        .unwrap();
    let req = rx.recv().unwrap();
    assert_eq!(req.path, "/api/device/channel?caps=exec,notify,open_url");
    assert_eq!(req.header("authorization"), Some("Bearer adv_secret"));
    assert_eq!(evs.len(), 3);
    assert_eq!(
        evs[0],
        ChannelEvent::Hello {
            actions: vec!["exec".into(), "notify".into()],
            scopes: vec![
                "chat".into(),
                "status".into(),
                "notify".into(),
                "exec".into()
            ],
        }
    );
    match &evs[1] {
        ChannelEvent::Request(r) => {
            assert_eq!(r.rid, "dr_ab");
            assert_eq!(r.action, "exec");
            assert_eq!(r.args["command"], "uptime");
            assert_eq!(r.reason, "load check");
            assert_eq!(r.timeout, 60);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        evs[2],
        ChannelEvent::Cancel {
            rid: "dr_ab".into()
        }
    );

    let result = DeviceResult {
        rid: "dr_ab".into(),
        status: "approved".into(),
        output: Some("up 3 days".into()),
        exit_code: Some(0),
        ..Default::default()
    };
    c.post_result(&result).unwrap();
    assert_eq!(
        rx.recv().unwrap().json(),
        json!({"rid": "dr_ab", "status": "approved", "output": "up 3 days", "exit_code": 0})
    );
    let missing = DeviceResult {
        rid: "dr_zz".into(),
        status: "denied".into(),
        ..Default::default()
    };
    assert_eq!(c.post_result(&missing), Err(Error::NotFound));
}
