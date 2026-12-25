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
