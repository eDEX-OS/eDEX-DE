//! `edex-link-fake-phone`: the phone side of eDEX Link from a terminal (interop testing).
//!
//!   edex-link-fake-phone pair '<edexlink://pair?… URI>'   pair (state in ~/.cache/edex-link-fake-phone.json)
//!   edex-link-fake-phone run <host> [port]                connect, send battery + a notification,
//!                                                          print everything the laptop sends;
//!                                                          stdin lines `<type> <json>` are sent too
//!   EDEX_LINK_FAKE_PHONE_STATE=<file> keeps the pairing elsewhere (isolated tests)

use std::time::Duration;

use link_daemon::phone::{pair, Phone, PhonePairing};
use link_proto::{Battery, Message, Notification};

fn state_path() -> std::path::PathBuf {
    if let Ok(p) = std::env::var("EDEX_LINK_FAKE_PHONE_STATE") {
        return p.into();
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    std::path::PathBuf::from(home).join(".cache/edex-link-fake-phone.json")
}

fn save(p: &PhonePairing) -> anyhow::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let v = serde_json::json!({"key": link_proto::b64(&p.identity.key_der), "device_id": p.device_id,
        "laptop_fp": p.laptop_fp, "session": p.session});
    let path = state_path();
    std::fs::create_dir_all(path.parent().unwrap())?;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(v.to_string().as_bytes())?;
    Ok(())
}

fn load() -> anyhow::Result<PhonePairing> {
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(state_path())?)?;
    Ok(PhonePairing {
        identity: link_net::Identity::from_pkcs8(
            "fake phone",
            &link_proto::unb64(v["key"].as_str().unwrap_or_default())?,
        )?,
        device_id: v["device_id"].as_str().unwrap_or_default().into(),
        laptop_fp: v["laptop_fp"].as_str().unwrap_or_default().into(),
        session: v["session"].as_str().unwrap_or_default().into(),
    })
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("pair") => {
            let uri = args
                .get(1)
                .ok_or_else(|| anyhow::anyhow!("pair needs the URI"))?;
            let u = link_proto::pairing::PairUri::parse(uri)?;
            let mut last = None;
            for host in &u.hosts {
                match tokio::time::timeout(
                    Duration::from_secs(5),
                    tokio::net::TcpStream::connect((host.as_str(), u.port)),
                )
                .await
                {
                    Ok(Ok(s)) => {
                        println!("connected to {host}:{}", u.port);
                        let p = pair(s, uri, "fake phone", |sas| {
                            println!("SAS {sas} (compare with the laptop)")
                        })
                        .await?;
                        save(&p)?;
                        println!("paired; session {}", p.session);
                        return Ok(());
                    }
                    other => last = Some(format!("{host}: {other:?}")),
                }
            }
            anyhow::bail!("no host reachable: {last:?}")
        }
        Some("pair-relay") => {
            // Pairing with no direct path: meet the laptop on the relay rendezvous for the code.
            let uri = args.get(1).ok_or_else(|| anyhow::anyhow!("pair-relay needs the URI"))?;
            let u = link_proto::pairing::PairUri::parse(uri)?;
            let url = u.relay.clone().ok_or_else(|| anyhow::anyhow!("the URI has no relay"))?;
            let relay = link_daemon::relay::Relay::connect(&url, None).await?;
            let (tx, mut erx) = tokio::sync::mpsc::channel(2);
            let id = link_proto::pairing::rendezvous_id(&u.code);
            let runner = tokio::spawn(async move { relay.run(&id, true, tx).await });
            println!("waiting for the laptop on the relay rendezvous…");
            let e = tokio::time::timeout(Duration::from_secs(60), erx.recv())
                .await?
                .ok_or_else(|| anyhow::anyhow!("relay closed"))?;
            println!("met the laptop on {url} (epoch {})", e.epoch);
            let p = pair(e.stream, uri, "fake phone", |sas| println!("SAS {sas}")).await?;
            save(&p)?;
            println!("paired over the relay; session {}", p.session);
            runner.abort();
            Ok(())
        }
        Some("run-bt") => {
            // The laptop's eDEX Link RFCOMM profile, on its fixed channel.
            let addr: bluer::Address = args
                .get(1)
                .ok_or_else(|| anyhow::anyhow!("run-bt needs the laptop's Bluetooth address"))?
                .parse()?;
            let (phone, rx) = Phone::new(load()?);
            let stream = bluer::rfcomm::Stream::connect(bluer::rfcomm::SocketAddr::new(
                addr,
                link_daemon::bt::RFCOMM_CHANNEL as u8,
            ))
            .await?;
            println!("rfcomm connected to {addr}");
            phone.connect(stream, "bt").await?;
            tokio::time::sleep(Duration::from_millis(500)).await;
            println!("active link: {:?}", phone.active_kind().await);
            session(phone, rx).await
        }
        Some("run-relay") => {
            let url = args.get(1).cloned().unwrap_or_else(|| link_proto::RELAY_URL.to_string());
            let (phone, rx) = Phone::new(load()?);
            let p2 = phone.clone();
            tokio::spawn(async move {
                if let Err(e) = p2.connect_relay(&url).await {
                    eprintln!("relay: {e:#}");
                }
            });
            for _ in 0..150 {
                if phone.active_kind().await.is_some() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            println!("active link: {:?}", phone.active_kind().await);
            session(phone, rx).await
        }
        Some("run") => {
            let host = args
                .get(1)
                .ok_or_else(|| anyhow::anyhow!("run needs a host"))?;
            let port: u16 = args
                .get(2)
                .map(|p| p.parse())
                .transpose()?
                .unwrap_or(link_proto::PORT);
            let (phone, rx) = Phone::new(load()?);
            let s = tokio::net::TcpStream::connect((host.as_str(), port)).await?;
            phone.connect(s, "lan").await?;
            tokio::time::sleep(Duration::from_millis(500)).await;
            session(phone, rx).await
        }
        _ => anyhow::bail!("usage: edex-link-fake-phone pair '<uri>' | pair-relay '<uri>' | run <host> [port] | run-relay [url]"),
    }
}

/// Send battery + a notification, then print everything the laptop sends.
async fn session(
    phone: Phone,
    mut rx: tokio::sync::mpsc::UnboundedReceiver<Message>,
) -> anyhow::Result<()> {
    {
        phone
            .send(Message::StatusBattery(Battery {
                level: 77,
                charging: false,
                plugged: "none".into(),
            }))
            .await;
        phone
            .send(Message::NotifPosted(Notification {
                key: "fake|1".into(),
                pkg: "dev.fake".into(),
                app: "Fake phone".into(),
                title: "Hello from the fake phone".into(),
                text: "interop test".into(),
                time: link_daemon::now_ms(),
                group: String::new(),
                ongoing: false,
                silent: false,
                icon: None,
                actions: vec![],
            }))
            .await;
        // Lines on stdin are sent as feature messages: `<type> <json body>`, e.g.
        // `call.state {"state":"ringing","name":"Sam"}` (scripted interop tests).
        let p2 = phone.clone();
        tokio::spawn(async move {
            use tokio::io::AsyncBufReadExt;
            let mut lines = tokio::io::BufReader::new(tokio::io::stdin()).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                let (t, body) = line.split_once(' ').unwrap_or((line, "{}"));
                match serde_json::from_str(body)
                    .map_err(anyhow::Error::from)
                    .and_then(|b| Message::from_parts(t, b).map_err(anyhow::Error::from))
                {
                    Ok(m) => {
                        p2.send(m).await;
                        println!("-> {t}");
                    }
                    Err(e) => eprintln!("bad line {line:?}: {e}"),
                }
            }
        });
        println!("sent battery + notification; waiting for messages (Ctrl+C to stop)");
        while let Some(m) = rx.recv().await {
            let (t, b) = m.to_parts();
            println!("<- {t} {b}");
        }
        Ok(())
    }
}
