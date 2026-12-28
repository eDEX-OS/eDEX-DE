//! M1 acceptance with the fake phone, in-process: pairing, then links of every tier killed and
//! restored mid-session with zero lost or duplicated frames, failover to the next tier, and
//! migration back to LAN when it returns.

use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::sync::oneshot;

use link_daemon::phone::{pair, Phone};
use link_daemon::{Config, Ev, LinkKind, Manager, Shared};
use link_proto::{Clip, Message, Notification};

async fn control(shared: &Shared, req: Value) -> Value {
    let (tx, rx) = oneshot::channel();
    shared
        .tx
        .send(Ev::Control { req, reply: tx })
        .await
        .unwrap();
    rx.await.unwrap()
}

/// A link of `kind` between the phone and the daemon, over an in-memory pipe.
async fn link(phone: &Phone, shared: &Shared, kind: LinkKind) -> u64 {
    let (a, b) = tokio::io::duplex(1 << 20);
    let s = shared.clone();
    tokio::spawn(async move {
        let _ = link_daemon::net::accept_link(a, kind, s).await;
    });
    phone.connect(b, kind.as_str()).await.unwrap()
}

async fn wait_for(mut cond: impl AsyncFnMut() -> bool, secs: u64) -> Duration {
    let t = Instant::now();
    while !cond().await {
        assert!(t.elapsed() < Duration::from_secs(secs), "timed out");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    t.elapsed()
}

async fn active(shared: &Shared) -> Option<String> {
    control(shared, json!({"cmd":"status"})).await["pairs"][0]["link"]
        .as_str()
        .map(str::to_string)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pair_then_survive_link_failures() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config {
        state_dir: dir.path().join("state"),
        control_socket: dir.path().join("sock"),
        listen: "127.0.0.1:0".parse().unwrap(),
        relay: None,
        keepalive: Duration::from_secs(25),
        candidates: Some(Default::default()),
        auto_confirm: false,
        download_dir: None,
        desktop_actions: false,
        disable: Default::default(),
    };
    let (mgr, shared, rx) = Manager::new(cfg).unwrap();
    let mut events = shared.events.subscribe();
    tokio::spawn(mgr.run(rx));

    // Pairing: open the window, the phone scans the URI, the user confirms the SAS.
    let start = control(&shared, json!({"cmd":"pair.start"})).await;
    let uri = start["uri"].as_str().unwrap().to_string();
    let (a, b) = tokio::io::duplex(1 << 16);
    let s2 = shared.clone();
    tokio::spawn(async move {
        let _ = link_daemon::net::accept_link(a, LinkKind::Lan, s2).await;
    });
    let mut phone_sas = String::new();
    let pairing = tokio::spawn(async move {
        let mut sas = String::new();
        let p = pair(b, &uri, "Pixel test", |s| sas = s.to_string()).await;
        (p, sas)
    });
    // Wait for the laptop to show the SAS, then confirm.
    let laptop_sas = loop {
        let e: Value = serde_json::from_str(&events.recv().await.unwrap()).unwrap();
        if e["event"] == "pair.sas" {
            break e["sas"].as_str().unwrap().to_string();
        }
    };
    assert_eq!(
        control(&shared, json!({"cmd":"pair.confirm"})).await["ok"],
        true
    );
    let (pairing, sas) = pairing.await.unwrap();
    phone_sas.push_str(&sas);
    assert_eq!(phone_sas, laptop_sas, "both screens show the same check");
    let pairing = pairing.unwrap();
    let (phone, mut got) = Phone::new(pairing);

    // LAN + tailnet + relay links at once: LAN becomes active.
    let lan = link(&phone, &shared, LinkKind::Lan).await;
    let _tail = link(&phone, &shared, LinkKind::Tailnet).await;
    let _relay = link(&phone, &shared, LinkKind::Relay).await;
    wait_for(async || active(&shared).await.as_deref() == Some("lan"), 5).await;

    // Phone → laptop: 300 notifications while the active link is killed twice mid-burst.
    let mut seen = Vec::new();
    let mut lan = Some(lan);
    for i in 0..300 {
        phone
            .send(Message::NotifPosted(Notification {
                key: format!("k{i}"),
                pkg: "app".into(),
                app: "App".into(),
                title: format!("n{i}"),
                text: String::new(),
                time: i,
                group: String::new(),
                ongoing: false,
                silent: false,
                icon: None,
                actions: vec![],
            }))
            .await;
        if i == 100 {
            // LAN dies: failover to tailnet must be immediate (well under 3 s).
            phone.kill(lan.take().unwrap()).await;
            let took = wait_for(
                async || active(&shared).await.as_deref() == Some("tailnet"),
                3,
            )
            .await;
            assert!(took < Duration::from_secs(3), "failover took {took:?}");
        }
        if i == 200 {
            // LAN returns: migration back within 10 s.
            lan = Some(link(&phone, &shared, LinkKind::Lan).await);
            let took = wait_for(async || active(&shared).await.as_deref() == Some("lan"), 10).await;
            assert!(
                took < Duration::from_secs(10),
                "migration back took {took:?}"
            );
        }
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while seen.len() < 300 && Instant::now() < deadline {
        if let Ok(Ok(e)) = tokio::time::timeout(Duration::from_millis(200), events.recv()).await {
            let e: Value = serde_json::from_str(&e).unwrap();
            if e["event"] == "phone" && e["t"] == "notif.posted" {
                seen.push(e["b"]["time"].as_i64().unwrap());
            }
        }
    }
    assert_eq!(
        seen,
        (0..300).collect::<Vec<_>>(),
        "every notification exactly once, in order"
    );
    wait_for(async || phone.pending().await == 0, 5).await;

    // Laptop → phone: 100 clipboard updates, with the relay as the only link for the second half.
    let mut clips = Vec::new();
    for i in 0..100 {
        let r = control(
            &shared,
            json!({"cmd":"send","t":"clip.set","b":{"text": format!("c{i}"), "time": i}}),
        )
        .await;
        assert_eq!(r["ok"], true);
        if i == 50 {
            phone.kill(lan.take().unwrap()).await;
            wait_for(
                async || active(&shared).await.as_deref() == Some("tailnet"),
                3,
            )
            .await;
            phone.kill(_tail).await;
            wait_for(
                async || active(&shared).await.as_deref() == Some("relay"),
                3,
            )
            .await;
        }
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while clips.len() < 100 && Instant::now() < deadline {
        if let Ok(Some(Message::ClipSet(Clip { time, .. }))) =
            tokio::time::timeout(Duration::from_millis(200), got.recv()).await
        {
            clips.push(time);
        }
    }
    assert_eq!(
        clips,
        (0..100).collect::<Vec<_>>(),
        "every clip exactly once, in order"
    );
    assert_eq!(phone.active_kind().await.as_deref(), Some("relay"));
}

/// Through the real relay only (WebSocket, TLS inside): the phone and laptop meet, messages flow
/// both ways exactly once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn relay_only_session() {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let relay_url = format!("ws://{}/v1", l.local_addr().unwrap());
    tokio::spawn(link_relay::Server::new(None, Default::default()).serve_on(l));

    let dir = tempfile::tempdir().unwrap();
    let cfg = Config {
        state_dir: dir.path().join("state"),
        control_socket: dir.path().join("sock"),
        listen: "127.0.0.1:0".parse().unwrap(),
        relay: Some(relay_url.clone()),
        keepalive: Duration::from_secs(25),
        candidates: Some(Default::default()),
        auto_confirm: false,
        download_dir: None,
        desktop_actions: false,
        disable: Default::default(),
    };
    let (mgr, shared, rx) = Manager::new(cfg).unwrap();
    let mut events = shared.events.subscribe();
    tokio::spawn(mgr.run(rx));
    tokio::spawn(link_daemon::relay::laptop_task(
        relay_url.clone(),
        shared.clone(),
    ));

    // Pair over a direct pipe first (the rendezvous path is covered by the relay crate's tests).
    let uri = control(&shared, json!({"cmd":"pair.start"})).await["uri"]
        .as_str()
        .unwrap()
        .to_string();
    let (a, b) = tokio::io::duplex(1 << 16);
    let s2 = shared.clone();
    tokio::spawn(async move {
        let _ = link_daemon::net::accept_link(a, LinkKind::Lan, s2).await;
    });
    let pairing = tokio::spawn(async move { pair(b, &uri, "Pixel relay", |_| {}).await });
    loop {
        let e: Value = serde_json::from_str(&events.recv().await.unwrap()).unwrap();
        if e["event"] == "pair.sas" {
            break;
        }
    }
    control(&shared, json!({"cmd":"pair.confirm"})).await;
    let (phone, mut got) = Phone::new(pairing.await.unwrap().unwrap());
    let p2 = phone.clone();
    let url2 = relay_url.clone();
    tokio::spawn(async move {
        let _ = p2.connect_relay(&url2).await;
    });
    wait_for(
        async || active(&shared).await.as_deref() == Some("relay"),
        15,
    )
    .await;

    for i in 0..50 {
        phone
            .send(Message::ClipSet(Clip {
                text: format!("p{i}"),
                time: i,
            }))
            .await;
        control(
            &shared,
            json!({"cmd":"send","t":"clip.set","b":{"text": format!("l{i}"), "time": i}}),
        )
        .await;
    }
    let (mut from_phone, mut from_laptop) = (Vec::new(), Vec::new());
    let deadline = Instant::now() + Duration::from_secs(15);
    while (from_phone.len() < 50 || from_laptop.len() < 50) && Instant::now() < deadline {
        tokio::select! {
            Ok(e) = events.recv() => {
                let e: Value = serde_json::from_str(&e).unwrap();
                if e["event"] == "phone" && e["t"] == "clip.set" {
                    from_phone.push(e["b"]["time"].as_i64().unwrap());
                }
            }
            Some(m) = got.recv() => {
                if let Message::ClipSet(c) = m {
                    from_laptop.push(c.time);
                }
            }
            _ = tokio::time::sleep(Duration::from_millis(100)) => {}
        }
    }
    assert_eq!(from_phone, (0..50).collect::<Vec<_>>());
    assert_eq!(from_laptop, (0..50).collect::<Vec<_>>());
}

/// Pairing a second phone replaces the first: commands go to the new one only.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn new_pairing_replaces_the_old_one() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config {
        state_dir: dir.path().join("state"),
        control_socket: dir.path().join("sock"),
        listen: "127.0.0.1:0".parse().unwrap(),
        relay: None,
        keepalive: Duration::from_secs(25),
        candidates: Some(Default::default()),
        auto_confirm: true,
        download_dir: None,
        desktop_actions: false,
        disable: Default::default(),
    };
    let (mgr, shared, rx) = Manager::new(cfg).unwrap();
    tokio::spawn(mgr.run(rx));
    let mut phones = Vec::new();
    for name in ["first", "second"] {
        let uri = control(&shared, json!({"cmd":"pair.start"})).await["uri"]
            .as_str()
            .unwrap()
            .to_string();
        let (a, b) = tokio::io::duplex(1 << 16);
        let s2 = shared.clone();
        tokio::spawn(async move {
            let _ = link_daemon::net::accept_link(a, LinkKind::Lan, s2).await;
        });
        phones.push(pair(b, &uri, name, |_| {}).await.unwrap());
    }
    let st = control(&shared, json!({"cmd":"status"})).await;
    let pairs = st["pairs"].as_array().unwrap();
    assert_eq!(pairs.len(), 1);
    assert_eq!(pairs[0]["name"], "second");
    let (phone, mut got) = Phone::new(phones.pop().unwrap());
    link(&phone, &shared, LinkKind::Tailnet).await;
    wait_for(
        async || active(&shared).await.as_deref() == Some("tailnet"),
        5,
    )
    .await;
    let r = control(
        &shared,
        json!({"cmd":"send","t":"find.ring","b":{"on":true}}),
    )
    .await;
    assert_eq!(r["queued"], false);
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut rang = false;
    while !rang && Instant::now() < deadline {
        if let Ok(Some(Message::FindRing(_))) =
            tokio::time::timeout(Duration::from_millis(200), got.recv()).await
        {
            rang = true;
        }
    }
    assert!(rang, "the command reached the phone paired last");
}

/// Files both ways (PROTOCOL.md §9.6): phone→laptop lands in the download folder with a matching
/// hash; laptop→phone survives the active link dying mid-transfer (resumes on the next link).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn files_both_ways_with_a_link_switch() {
    let dir = tempfile::tempdir().unwrap();
    let dl = dir.path().join("downloads");
    let cfg = Config {
        state_dir: dir.path().join("state"),
        control_socket: dir.path().join("sock"),
        listen: "127.0.0.1:0".parse().unwrap(),
        relay: None,
        keepalive: Duration::from_secs(25),
        candidates: Some(Default::default()),
        auto_confirm: true,
        download_dir: Some(dl.clone()),
        desktop_actions: false,
        disable: Default::default(),
    };
    let (mgr, shared, rx) = Manager::new(cfg).unwrap();
    let mut events = shared.events.subscribe();
    tokio::spawn(mgr.run(rx));
    let uri = control(&shared, json!({"cmd":"pair.start"})).await["uri"]
        .as_str()
        .unwrap()
        .to_string();
    let (a, b) = tokio::io::duplex(1 << 16);
    let s2 = shared.clone();
    tokio::spawn(async move {
        let _ = link_daemon::net::accept_link(a, LinkKind::Lan, s2).await;
    });
    let (phone, mut got) = Phone::new(pair(b, &uri, "files", |_| {}).await.unwrap());
    let lan = link(&phone, &shared, LinkKind::Lan).await;
    let _tail = link(&phone, &shared, LinkKind::Tailnet).await;
    wait_for(async || active(&shared).await.as_deref() == Some("lan"), 5).await;

    // Phone → laptop: 5 MB.
    let data: Vec<u8> = (0..5_000_000u32)
        .map(|i| (i.wrapping_mul(2654435761) >> 13) as u8)
        .collect();
    phone.send_file("photo.jpg", data.clone()).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut saved = None;
    while saved.is_none() && Instant::now() < deadline {
        if let Ok(Ok(e)) = tokio::time::timeout(Duration::from_millis(200), events.recv()).await {
            let e: Value = serde_json::from_str(&e).unwrap();
            if e["event"] == "file.received" {
                saved = Some(e["path"].as_str().unwrap().to_string());
            }
        }
    }
    let saved = saved.expect("the laptop received the file");
    assert_eq!(std::fs::read(&saved).unwrap(), data);
    assert!(saved.starts_with(dl.to_str().unwrap()));

    // Laptop → phone: 20 MB; the LAN link dies part-way, the rest goes over tailnet.
    let src = dir.path().join("big.bin");
    let big: Vec<u8> = (0..20_000_000u32)
        .map(|i| (i.wrapping_mul(40503) >> 7) as u8)
        .collect();
    std::fs::write(&src, &big).unwrap();
    let r = control(&shared, json!({"cmd":"file.send","path": src})).await;
    assert_eq!(r["ok"], true, "{r}");
    // Wait until some progress, then kill the active link.
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        assert!(Instant::now() < deadline, "no progress");
        if let Ok(Ok(e)) = tokio::time::timeout(Duration::from_millis(200), events.recv()).await {
            let e: Value = serde_json::from_str(&e).unwrap();
            if e["event"] == "file.progress" && e["received"].as_u64().unwrap() >= 2 * 1024 * 1024 {
                break;
            }
        }
    }
    phone.kill(lan).await;
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut ok = None;
    while ok.is_none() && Instant::now() < deadline {
        while let Ok(e) = events.try_recv() {
            if std::env::var("LINK_DEBUG").is_ok() {
                eprintln!("laptop event: {e}");
            }
        }
        if let Ok(Some(Message::Unknown { t, b })) =
            tokio::time::timeout(Duration::from_millis(200), got.recv()).await
        {
            if t == "fake.file_received" {
                assert_eq!(b["size"], 20_000_000);
                ok = b["ok"].as_bool();
            }
        }
    }
    assert_eq!(
        ok,
        Some(true),
        "the phone got the whole file with a matching hash"
    );
    assert_eq!(active(&shared).await.as_deref(), Some("tailnet"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn confirming_after_the_phone_gave_up_does_not_pair() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config {
        state_dir: dir.path().join("state"),
        control_socket: dir.path().join("sock"),
        listen: "127.0.0.1:0".parse().unwrap(),
        relay: None,
        keepalive: Duration::from_secs(25),
        candidates: Some(Default::default()),
        auto_confirm: false,
        download_dir: None,
        desktop_actions: false,
        disable: Default::default(),
    };
    let (mgr, shared, rx) = Manager::new(cfg).unwrap();
    tokio::spawn(mgr.run(rx));
    control(&shared, json!({"cmd":"pair.start"})).await;
    // A pairing request whose link already timed out (nobody waits for the answer any more).
    let (reply, gone) = oneshot::channel();
    drop(gone);
    shared
        .tx
        .send(Ev::PairPending {
            fp: link_net::Identity::generate("phone").unwrap().fp,
            req: link_proto::PairRequest {
                code: "x".into(),
                device_id: "d".into(),
                name: "Pixel".into(),
                model: String::new(),
                os: String::new(),
                app: String::new(),
            },
            sas: "123456".into(),
            reply,
        })
        .await
        .unwrap();
    assert_eq!(
        control(&shared, json!({"cmd":"pair.confirm"})).await["ok"],
        false
    );
    let st = control(&shared, json!({"cmd":"status"})).await;
    assert_eq!(st["pairs"].as_array().unwrap().len(), 0);
}

/// A Wi-Fi Direct backend that "raises" a group and "joins" hotspots instantly.
struct FakeRadio {
    go: bool,
    calls: std::sync::Mutex<Vec<&'static str>>,
}

impl link_daemon::p2p::Backend for FakeRadio {
    fn caps(&self) -> link_daemon::p2p::BoxFut<'_, link_daemon::p2p::Caps> {
        self.calls.lock().unwrap().push("caps");
        let go = self.go;
        Box::pin(async move { link_daemon::p2p::Caps { go, join: true } })
    }
    fn start_group(
        &self,
    ) -> link_daemon::p2p::BoxFut<'_, anyhow::Result<link_daemon::p2p::GroupInfo>> {
        self.calls.lock().unwrap().push("start_group");
        Box::pin(async {
            Ok(link_daemon::p2p::GroupInfo {
                ssid: "DIRECT-zz-eDEX".into(),
                passphrase: "fakepassphrase".into(),
                freq: Some(5180),
                host: "192.168.49.1".parse().unwrap(),
            })
        })
    }
    fn join(
        &self,
        _ssid: String,
        _passphrase: String,
    ) -> link_daemon::p2p::BoxFut<'_, anyhow::Result<std::net::IpAddr>> {
        self.calls.lock().unwrap().push("join");
        Box::pin(async { Ok("10.0.0.7".parse().unwrap()) })
    }
    fn teardown(&self) -> link_daemon::p2p::BoxFut<'_, ()> {
        self.calls.lock().unwrap().push("teardown");
        Box::pin(async {})
    }
}

/// A paired daemon (with the fake radio) and phone, without links yet.
async fn paired_with_radio(
    dir: &std::path::Path,
    radio: std::sync::Arc<FakeRadio>,
) -> (Shared, Phone, tokio::sync::mpsc::UnboundedReceiver<Message>) {
    let cfg = Config {
        state_dir: dir.join("state"),
        control_socket: dir.join("sock"),
        listen: "127.0.0.1:47820".parse().unwrap(),
        relay: None,
        keepalive: Duration::from_secs(25),
        candidates: Some(Default::default()),
        auto_confirm: true,
        download_dir: Some(dir.join("dl")),
        desktop_actions: false,
        disable: Default::default(),
    };
    let (mut mgr, shared, rx) = Manager::new(cfg).unwrap();
    mgr.set_p2p_backend(radio);
    tokio::spawn(mgr.run(rx));
    let uri = control(&shared, json!({"cmd":"pair.start"})).await["uri"]
        .as_str()
        .unwrap()
        .to_string();
    let (a, b) = tokio::io::duplex(1 << 16);
    let s2 = shared.clone();
    tokio::spawn(async move {
        let _ = link_daemon::net::accept_link(a, LinkKind::Bt, s2).await;
    });
    let (phone, got) = Phone::new(pair(b, &uri, "radio", |_| {}).await.unwrap());
    (shared, phone, got)
}

async fn next_matching(
    got: &mut tokio::sync::mpsc::UnboundedReceiver<Message>,
    secs: u64,
    mut f: impl FnMut(&Message) -> bool,
) -> Message {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        assert!(!left.is_zero(), "timed out");
        if let Ok(Some(m)) = tokio::time::timeout(left, got.recv()).await {
            if f(&m) {
                return m;
            }
        }
    }
}

fn write_file(dir: &std::path::Path, name: &str, size: u32) -> std::path::PathBuf {
    let p = dir.join(name);
    let data: Vec<u8> = (0..size)
        .map(|i| (i.wrapping_mul(2654435761) >> 11) as u8)
        .collect();
    std::fs::write(&p, data).unwrap();
    p
}

/// The bulk rule (§6.4): a file over the phone's `bulk_max_bt_bytes` with only `bt` is held, the
/// laptop offers a Wi-Fi Direct group; the phone refuses, so the laptop asks for its hotspot,
/// joins, announces `p2p` candidates; once a `p2p` link is up the file goes over it, not `bt`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn big_file_on_bt_raises_p2p() {
    let dir = tempfile::tempdir().unwrap();
    let radio = std::sync::Arc::new(FakeRadio {
        go: true,
        calls: Default::default(),
    });
    let (shared, phone, mut got) = paired_with_radio(dir.path(), radio.clone()).await;
    let _bt = link(&phone, &shared, LinkKind::Bt).await;
    wait_for(async || active(&shared).await.as_deref() == Some("bt"), 5).await;
    // The phone's policy: 1 MiB is the most it wants over Bluetooth.
    phone
        .send(Message::LinkPolicy(link_proto::LinkPolicy {
            keepalive_s: 25,
            bulk_max_bt_bytes: 1 << 20,
        }))
        .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let src = write_file(dir.path(), "video.mp4", 3_000_000);
    let r = control(&shared, json!({"cmd":"file.send","path": src})).await;
    assert_eq!(r["ok"], true, "{r}");

    let offer = next_matching(&mut got, 10, |m| matches!(m, Message::LinkP2pOffer(_))).await;
    let Message::LinkP2pOffer(o) = offer else {
        unreachable!()
    };
    assert_eq!(o.mode, "p2p");
    assert_eq!(o.ssid, "DIRECT-zz-eDEX");
    assert_eq!(o.host.as_deref(), Some("192.168.49.1"));
    assert_eq!(o.port, Some(47820));
    // Held off Bluetooth meanwhile.
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        phone.chunk_bytes("bt").await,
        0,
        "a big file must not start on bt alone"
    );

    // The phone can't join the group: the laptop asks for the hotspot instead.
    phone
        .send(Message::LinkP2pResult(link_proto::OkResult {
            ok: false,
            error: Some("p2p busy".into()),
        }))
        .await;
    next_matching(
        &mut got,
        10,
        |m| matches!(m, Message::LinkP2pRequest(r) if r.mode == "hotspot"),
    )
    .await;
    phone
        .send(Message::LinkP2pOffer(link_proto::P2pOffer {
            mode: "hotspot".into(),
            ssid: "AndroidShare_42".into(),
            passphrase: "hotspotpw".into(),
            freq: None,
            host: None,
            port: None,
        }))
        .await;
    let c = next_matching(
        &mut got,
        10,
        |m| matches!(m, Message::LinkCandidates(c) if !c.p2p.is_empty()),
    )
    .await;
    let Message::LinkCandidates(c) = c else {
        unreachable!()
    };
    assert_eq!(c.p2p[0].host, "10.0.0.7");
    assert_eq!(c.p2p[0].port, 47820);
    {
        let calls = radio.calls.lock().unwrap().clone();
        assert_eq!(
            &calls[..4],
            &["caps", "start_group", "teardown", "join"],
            "{calls:?}"
        );
    }

    // The phone dials the candidate: the file goes over p2p.
    let _p2p = link(&phone, &shared, LinkKind::P2p).await;
    let done = next_matching(
        &mut got,
        30,
        |m| matches!(m, Message::Unknown { t, .. } if t == "fake.file_received"),
    )
    .await;
    let Message::Unknown { b, .. } = done else {
        unreachable!()
    };
    assert_eq!(b["ok"], true);
    assert_eq!(phone.chunk_bytes("p2p").await, 3_000_000);
    assert_eq!(phone.chunk_bytes("bt").await, 0);
    // Control stays on bt; p2p is for bulk.
    assert_eq!(active(&shared).await.as_deref(), Some("bt"));
}

/// Chunks go on the fastest authenticated link, not the active (control) one, and switch when a
/// faster link appears mid-transfer, resuming from the acknowledged offset.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fastest_link_carries_the_chunks() {
    let dir = tempfile::tempdir().unwrap();
    let radio = std::sync::Arc::new(FakeRadio {
        go: false,
        calls: Default::default(),
    });
    let (shared, phone, mut got) = paired_with_radio(dir.path(), radio).await;
    let _bt = link(&phone, &shared, LinkKind::Bt).await;
    let _tail = link(&phone, &shared, LinkKind::Tailnet).await;
    wait_for(async || active(&shared).await.as_deref() == Some("bt"), 5).await;
    // Small (under the default 25 MB) but tailnet is faster than bt: chunks go there.
    let src = write_file(dir.path(), "a.bin", 4_000_000);
    assert_eq!(
        control(&shared, json!({"cmd":"file.send","path": src})).await["ok"],
        true
    );
    next_matching(
        &mut got,
        30,
        |m| matches!(m, Message::Unknown { t, b } if t == "fake.file_received" && b["ok"] == true),
    )
    .await;
    assert_eq!(phone.chunk_bytes("tailnet").await, 4_000_000);
    assert_eq!(phone.chunk_bytes("bt").await, 0);
    assert_eq!(
        active(&shared).await.as_deref(),
        Some("bt"),
        "control stays on bt"
    );

    // A p2p link appears during the next file: the rest of it moves there. (The phone holds its
    // progress reports so the send window stalls on tailnet until p2p is up.)
    phone.hold_progress(true).await;
    let src = write_file(dir.path(), "b.bin", 20_000_000);
    assert_eq!(
        control(&shared, json!({"cmd":"file.send","path": src})).await["ok"],
        true
    );
    wait_for(
        async || phone.chunk_bytes("tailnet").await >= 4_000_000 + (1 << 20),
        20,
    )
    .await;
    let _p2p = link(&phone, &shared, LinkKind::P2p).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    phone.hold_progress(false).await;
    next_matching(&mut got, 30, |m| {
        matches!(m, Message::Unknown { t, b } if t == "fake.file_received" && b["size"] == 20_000_000)
    })
    .await;
    let (t, p) = (
        phone.chunk_bytes("tailnet").await,
        phone.chunk_bytes("p2p").await,
    );
    assert!(
        p >= 10_000_000,
        "p2p carried the rest (tailnet {t}, p2p {p})"
    );
    assert!(t + p >= 24_000_000);
    assert_eq!(phone.chunk_bytes("bt").await, 0);
}

// ---------------------------------------------------------------------------------------------
// Texts (M2 + M5): the phone's SMS database over the session, Google Messages through a stand-in
// sidecar, one cache and one set of `texts.*` commands in front of both.

use link_daemon::texts_hub::Hub;
use link_proto::{TextMessage, TextSendResult, Thread, Threads};

/// A paired fake phone on a LAN link.
async fn paired_phone(
    dir: &std::path::Path,
) -> (Shared, Phone, tokio::sync::mpsc::UnboundedReceiver<Message>) {
    let cfg = Config {
        state_dir: dir.join("state"),
        control_socket: dir.join("sock"),
        listen: "127.0.0.1:0".parse().unwrap(),
        relay: None,
        keepalive: Duration::from_secs(25),
        candidates: Some(Default::default()),
        auto_confirm: true,
        download_dir: Some(dir.join("downloads")),
        desktop_actions: false,
        disable: Default::default(),
    };
    let (mgr, shared, rx) = Manager::new(cfg).unwrap();
    tokio::spawn(mgr.run(rx));
    let uri = control(&shared, json!({"cmd":"pair.start"})).await["uri"]
        .as_str()
        .unwrap()
        .to_string();
    let (a, b) = tokio::io::duplex(1 << 16);
    let s2 = shared.clone();
    tokio::spawn(async move {
        let _ = link_daemon::net::accept_link(a, LinkKind::Lan, s2).await;
    });
    let (phone, got) = Phone::new(pair(b, &uri, "texts", |_| {}).await.unwrap());
    link(&phone, &shared, LinkKind::Lan).await;
    wait_for(async || active(&shared).await.as_deref() == Some("lan"), 5).await;
    (shared, phone, got)
}

fn sms(id: &str, time: i64, body: &str) -> TextMessage {
    TextMessage {
        id: id.into(),
        thread: "7".into(),
        from_me: false,
        address: "+1555".into(),
        body: body.into(),
        time,
        status: "received".into(),
        attachments: vec![],
    }
}

async fn next_event(
    events: &mut tokio::sync::broadcast::Receiver<String>,
    secs: u64,
    mut want: impl FnMut(&Value) -> bool,
) -> Value {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        assert!(!left.is_zero(), "timed out waiting for an event");
        if let Ok(Ok(e)) = tokio::time::timeout(left, events.recv()).await {
            let v: Value = serde_json::from_str(&e).unwrap();
            if want(&v) {
                return v;
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn texts_from_the_phone_sms_database() {
    let dir = tempfile::tempdir().unwrap();
    let (shared, phone, mut got) = paired_phone(dir.path()).await;
    let mut events = shared.events.subscribe();
    let hub = Hub::start(&dir.path().join("state"), &shared, None).unwrap();

    // The fake phone answers §9.3 from a tiny SMS database (m1..m4 in thread 7).
    let (seen_tx, mut seen) = tokio::sync::mpsc::unbounded_channel::<Message>();
    let p = phone.clone();
    tokio::spawn(async move {
        let db: Vec<TextMessage> = (1..=4)
            .map(|i| sms(&format!("{i}"), i * 1000, &format!("m{i}")))
            .collect();
        while let Some(m) = got.recv().await {
            match &m {
                Message::TextThreadsGet(_) => {
                    p.send(Message::TextThreads(Threads {
                        threads: vec![Thread {
                            id: "7".into(),
                            addresses: vec!["+1555".into()],
                            names: vec!["Sam".into()],
                            snippet: "m4".into(),
                            time: 4000,
                            unread: 1,
                        }],
                        more: false,
                    }))
                    .await
                }
                Message::TextMessagesGet(g) => {
                    let older: Vec<TextMessage> = db
                        .iter()
                        .filter(|m| g.before.is_none_or(|b| m.time < b))
                        .cloned()
                        .collect();
                    let n = older.len().saturating_sub(g.limit as usize);
                    p.send(Message::TextMessages(link_proto::Messages {
                        thread: g.thread.clone(),
                        messages: older[n..].iter().rev().cloned().collect(),
                        more: n > 0,
                    }))
                    .await
                }
                Message::TextSend(s) => {
                    let mut sent = sms("5", 5000, &s.body);
                    sent.from_me = true;
                    sent.status = "sent".into();
                    p.send(Message::TextSendResult(TextSendResult {
                        client_id: s.client_id.clone(),
                        ok: true,
                        message: Some(sent),
                        error: None,
                    }))
                    .await
                }
                Message::FileGet(g) => {
                    assert_eq!(g.reference, "mms-part-9");
                    p.send_file_as(&g.xfer_id, "IMG_1.jpg", b"jpeg bytes".to_vec())
                        .await;
                }
                _ => {}
            }
            let _ = seen_tx.send(m);
        }
    });

    // The phone advertises `texts` and Google is not paired: the SMS database serves.
    wait_for(
        async || hub.command("status", json!({})).await["source"] == "phone",
        5,
    )
    .await;
    let st = hub.command("status", json!({})).await;
    assert_eq!(st["paired"], true, "{st}");
    assert_eq!(st["connected"], true);
    assert_eq!(st["google_paired"], false);

    let convs = hub.command("conversations", json!({"limit": 10})).await;
    assert_eq!(convs["ok"], true, "{convs}");
    assert_eq!(convs["source"], "phone");
    assert_eq!(convs["items"][0]["name"], "Sam");
    assert_eq!(convs["items"][0]["unread"], 1);

    // History paging by `before` (ms on the wire): newest 2, then the 2 before them.
    let p1 = hub
        .command("messages", json!({"conversation": "7", "limit": 2}))
        .await;
    assert_eq!(p1["ok"], true, "{p1}");
    let ids: Vec<&str> = p1["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["3", "4"], "oldest first");
    assert_eq!(p1["more"], true);
    assert_eq!(p1["items"][0]["sender_name"], "Sam");
    let p2 = hub
        .command(
            "messages",
            json!({"conversation": "7", "limit": 2, "before": p1["cursor"]}),
        )
        .await;
    let ids: Vec<&str> = p2["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["1", "2"], "{p2}");
    assert_eq!(p2["more"], false);
    // Now contiguous in the cache: served from it, by cursor or by ms.
    let again = hub
        .command(
            "messages",
            json!({"conversation": "7", "limit": 10, "before": 5000}),
        )
        .await;
    assert_eq!(again["cached"], true, "{again}");
    assert_eq!(again["items"].as_array().unwrap().len(), 4);
    assert_eq!(again["more"], false);

    // Send into the conversation: the phone gets the thread's address.
    let sent = hub
        .command("send", json!({"conversation": "7", "text": "hello"}))
        .await;
    assert_eq!(sent["ok"], true, "{sent}");
    assert_eq!(sent["source"], "phone");
    let send = loop {
        if let Some(Message::TextSend(s)) = seen.recv().await {
            break s;
        }
    };
    assert_eq!(send.addresses, ["+1555"]);
    assert_eq!(send.body, "hello");
    let cached = hub
        .command("messages", json!({"conversation": "7", "limit": 1}))
        .await;
    assert_eq!(cached["items"][0]["id"], "5");
    assert_eq!(cached["items"][0]["from_me"], true);

    // An incoming MMS: a texts.message with what a reply toast needs, then the attachment
    // fetched with file.get into the cache dir.
    let mut mms = sms("6", 6000, "look");
    mms.attachments.push(link_proto::Attachment {
        id: "mms-part-9".into(),
        mime: "image/jpeg".into(),
        size: 10,
        name: "IMG_1.jpg".into(),
    });
    phone
        .send(Message::TextReceived(link_proto::TextReceived {
            message: mms.clone(),
        }))
        .await;
    let ev = next_event(&mut events, 5, |e| {
        e["event"] == "texts.message" && e["message"]["id"] == "6"
    })
    .await;
    assert_eq!(ev["source"], "phone");
    assert_eq!(ev["new"], true);
    assert_eq!(ev["message"]["conversation"], "7");
    assert_eq!(ev["message"]["conversation_name"], "Sam");
    assert_eq!(ev["message"]["sender_name"], "Sam");
    let att = next_event(&mut events, 10, |e| e["event"] == "texts.attachment").await;
    let path = att["attachment"]["path"].as_str().unwrap().to_string();
    assert!(
        path.starts_with(dir.path().join("state/attachments").to_str().unwrap()),
        "{path}"
    );
    assert!(path.ends_with(".jpg"));
    assert_eq!(std::fs::read(&path).unwrap(), b"jpeg bytes");
    let page = hub
        .command("messages", json!({"conversation": "7", "limit": 1}))
        .await;
    assert_eq!(page["items"][0]["attachments"][0]["path"], path.as_str());
    assert!(page["items"][0]["attachments"][0].get("key").is_none());
    // The same message again (a status re-send) is not a new event.
    phone
        .send(Message::TextReceived(link_proto::TextReceived {
            message: mms,
        }))
        .await;

    // Read sync: text.read to the phone, unread cleared in the cache.
    let r = hub.command("read", json!({"conversation": "7"})).await;
    assert_eq!(r["ok"], true, "{r}");
    loop {
        if let Some(Message::TextRead(t)) = seen.recv().await {
            assert_eq!(t.thread, "7");
            break;
        }
    }
    let convs = hub.command("conversations", json!({"limit": 10})).await;
    assert_eq!(convs["items"][0]["unread"], 0, "{convs}");
    // Reactions need Google Messages.
    let re = hub
        .command(
            "react",
            json!({"conversation": "7", "message": "6", "emoji": "👍"}),
        )
        .await;
    assert_eq!(re["ok"], false);
}

const FAKE_GM: &str = r#"#!/usr/bin/env python3
import json, sys
def out(**kw):
    print(json.dumps(kw), flush=True)
def msg(i, **kw):
    m = {"id": "g%d" % i, "conversation": "c1", "conversation_name": "Sam", "from_me": False,
         "sender": "p1", "sender_name": "Sam", "text": "t%d" % i, "time": i * 1000,
         "ts": i * 1000000, "status": "received", "attachments": [], "reactions": []}
    m.update(kw)
    return m
out(event="hello")
for line in sys.stdin:
    r = json.loads(line)
    c = r["cmd"]
    if c == "load":
        out(event="ready")
    elif c == "conversations":
        out(event="conversations", id=r["id"], items=[{"id": "c1", "name": "Sam", "unread": True, "rcs": True}])
    elif c == "messages":
        if r.get("cursor_id") == "k3":
            # Google's own cursor, not the oldest message's id.
            assert r["cursor_ts"] == 3000001
            out(event="messages", id=r["id"], conversation="c1", items=[msg(2), msg(1)], more=False)
        else:
            out(event="messages", id=r["id"], conversation="c1",
                items=[msg(4, reactions=[{"emoji": "❤️", "count": 1, "from_me": True}]), msg(3)],
                more=True, cursor_id="k3", cursor_ts=3000001)
    elif c == "send":
        out(event="sent", id=r["id"], ok=True, status="SUCCESS", conversation="c1", tmp_id="tmp_1")
        out(event="message", message=msg(5, from_me=True, tmp_id="tmp_1", text=r["text"], status="sending"))
        out(event="message", message=msg(5, from_me=True, tmp_id="tmp_1", text=r["text"], status="delivered"))
    elif c == "react":
        out(event="reacted", id=r["id"], ok=r["emoji"] == "👍")
    elif c == "read":
        out(event="read", id=r["id"], ok=r["message"] == "g5", conversation="c1")
    elif c == "download":
        assert r["key"] == "a2V5" and r["media_id"] == "med1"
        open(r["path"], "wb").write(b"png bytes")
        out(event="downloaded", id=r["id"], ok=True, path=r["path"], size=9)
    elif c == "push":
        out(event="message", message=msg(6, text="from google", sender_name="",
            attachments=[{"id": "med1", "key": "a2V5", "mime": "image/png", "size": 9, "name": ""}]))
    elif c == "push_read":
        # Already read on the phone: the sidecar says not to notify.
        out(event="message", message=msg(7, text="read there", notify=False))
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn texts_through_google_messages_win_and_dedupe_notifications() {
    let dir = tempfile::tempdir().unwrap();
    let (shared, phone, _got) = paired_phone(dir.path()).await;
    let mut events = shared.events.subscribe();
    let bin = dir.path().join("fake-gm");
    std::fs::write(&bin, FAKE_GM).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let store = link_daemon::texts::MemoryStore::default();
    use link_daemon::texts::SessionStore;
    store.store(r#"{"s": 1}"#);
    let hub = Hub::start(
        &dir.path().join("state"),
        &shared,
        Some((bin, std::sync::Arc::new(store))),
    )
    .unwrap();
    // The phone offers `texts` too, but Google Messages is paired and connected: Google wins.
    wait_for(
        async || {
            let s = hub.command("status", json!({})).await;
            s["source"] == "google" && s["connected"] == true
        },
        10,
    )
    .await;
    let st = hub.command("status", json!({})).await;
    assert_eq!(st["phone_texts"], true, "{st}");

    let convs = hub.command("conversations", json!({})).await;
    assert_eq!(convs["items"][0]["id"], "c1", "{convs}");
    assert_eq!(convs["items"][0]["unread"], 1);

    // Paging with Google's cursor.
    let p1 = hub
        .command("messages", json!({"conversation": "c1", "limit": 2}))
        .await;
    assert_eq!(p1["more"], true, "{p1}");
    assert_eq!(p1["cursor"], "g3");
    assert_eq!(p1["items"][1]["reactions"][0]["emoji"], "❤️");
    let p2 = hub
        .command(
            "messages",
            json!({"conversation": "c1", "limit": 2, "before": "g3"}),
        )
        .await;
    assert_eq!(p2["ok"], true, "{p2}");
    assert_eq!(p2["items"][0]["id"], "g1");
    assert_eq!(p2["more"], false);
    assert!(
        p2["items"][0].get("ts").is_none(),
        "cursor internals stay inside"
    );

    // Send: two status updates of one message (tmp id → real id) leave one cached entry.
    let sent = hub
        .command("send", json!({"conversation": "c1", "text": "yo"}))
        .await;
    assert_eq!(sent["ok"], true, "{sent}");
    next_event(&mut events, 5, |e| {
        e["event"] == "texts.message" && e["message"]["status"] == "delivered"
    })
    .await;
    let all = hub
        .command("messages", json!({"conversation": "c1", "limit": 50}))
        .await;
    let ids: Vec<&str> = all["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids.iter().filter(|i| **i == "g5").count(), 1, "{all}");

    // Read sync names the newest message; reactions go through.
    let r = hub.command("read", json!({"conversation": "c1"})).await;
    assert_eq!(r["ok"], true, "{r}");
    let re = hub
        .command(
            "react",
            json!({"conversation": "c1", "message": "g4", "emoji": "👍"}),
        )
        .await;
    assert_eq!(re["ok"], true, "{re}");

    // An incoming RCS photo: decrypted by the sidecar into the cache dir.
    let google = hub.command("status", json!({})).await;
    assert_eq!(google["source"], "google");
    shared
        .texts_google
        .load(std::sync::atomic::Ordering::Relaxed)
        .then_some(())
        .expect("notification dedupe armed");
    // (push: the stand-in emits a live message)
    hub.google_send_raw(json!({"cmd": "push"})).await;
    let ev = next_event(&mut events, 5, |e| {
        e["event"] == "texts.message" && e["message"]["id"] == "g6"
    })
    .await;
    assert_eq!(ev["message"]["sender_name"], "Sam", "{ev}");
    assert_eq!(ev["new"], true, "{ev}");
    let att = next_event(&mut events, 5, |e| e["event"] == "texts.attachment").await;
    let path = att["attachment"]["path"].as_str().unwrap();
    assert!(path.ends_with("google_med1.png"), "{path}");
    assert_eq!(std::fs::read(path).unwrap(), b"png bytes");
    assert_eq!(
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
        0o600
    );

    // The sidecar's notify=false (read on the phone, a replay) is cached but not new.
    hub.google_send_raw(json!({"cmd": "push_read"})).await;
    let ev = next_event(&mut events, 5, |e| {
        e["event"] == "texts.message" && e["message"]["id"] == "g7"
    })
    .await;
    assert_eq!(ev["new"], false, "{ev}");

    // Notification mirroring: Google Messages' own notifications are dropped, others pass.
    for pkg in [link_daemon::GOOGLE_MESSAGES_PKG, "org.other"] {
        phone
            .send(Message::NotifPosted(Notification {
                key: pkg.into(),
                pkg: pkg.into(),
                app: "x".into(),
                title: "t".into(),
                text: String::new(),
                time: 1,
                group: String::new(),
                ongoing: false,
                silent: false,
                icon: None,
                actions: vec![],
            }))
            .await;
    }
    let n = next_event(&mut events, 5, |e| {
        e["event"] == "phone" && e["t"] == "notif.posted"
    })
    .await;
    assert_eq!(
        n["b"]["pkg"], "org.other",
        "Messages' notification was dropped"
    );
}

/// The phone unpaired while away (its pair.revoke never arrived): once the relay, which had
/// reported the pair active, reports it inactive, the laptop drops the pair so a fresh pairing
/// is offered. A pair the relay never saw active is kept (the phone may not have registered yet).
#[tokio::test(flavor = "multi_thread")]
async fn a_pair_the_phone_unregistered_from_the_relay_is_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config {
        state_dir: dir.path().join("state"),
        control_socket: dir.path().join("sock"),
        listen: "127.0.0.1:0".parse().unwrap(),
        relay: None,
        keepalive: Duration::from_secs(25),
        candidates: Some(Default::default()),
        auto_confirm: true,
        download_dir: Some(dir.path().join("downloads")),
        desktop_actions: false,
        disable: Default::default(),
    };
    let (mgr, shared, rx) = Manager::new(cfg).unwrap();
    tokio::spawn(mgr.run(rx));
    let uri = control(&shared, json!({"cmd":"pair.start"})).await["uri"]
        .as_str()
        .unwrap()
        .to_string();
    let (a, b) = tokio::io::duplex(1 << 16);
    let s2 = shared.clone();
    tokio::spawn(async move {
        let _ = link_daemon::net::accept_link(a, LinkKind::Lan, s2).await;
    });
    let pairing = pair(b, &uri, "Pixel", |_| {}).await.unwrap();
    let fp = pairing.identity.fp.clone();
    let pairs = async |s: &Shared| {
        control(s, json!({"cmd":"status"})).await["pairs"]
            .as_array()
            .map_or(0, Vec::len)
    };
    let relay = async |active: bool| {
        shared
            .tx
            .send(Ev::RelayRegistered {
                fp: fp.clone(),
                active,
            })
            .await
            .unwrap();
    };
    assert_eq!(pairs(&shared).await, 1);
    relay(false).await;
    assert_eq!(pairs(&shared).await, 1, "never active on the relay: kept");
    relay(true).await;
    assert_eq!(pairs(&shared).await, 1);
    relay(false).await;
    wait_for(async || pairs(&shared).await == 0, 5).await;
}
