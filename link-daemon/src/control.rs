//! The control socket (`$XDG_RUNTIME_DIR/edex-link.sock`, mode 0600): JSON lines.
//!
//! Requests: `{"cmd":"status"}`, `{"cmd":"pair.start"}`, `{"cmd":"pair.confirm"}`,
//! `{"cmd":"pair.reject"}`, `{"cmd":"unpair"}`, `{"cmd":"send","t":"find.ring","b":{"on":true}}`,
//! `{"cmd":"find.stop"}` (stop "find my laptop" ringing here).
//! Each gets one JSON answer line. `{"cmd":"subscribe"}` turns the connection into an event
//! stream (`{"event":"phone","t":…,"b":…}`, `link`, `pair.sas`, `paired`, `unpaired`, …).

use std::path::PathBuf;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::oneshot;
use tracing::warn;

use crate::{Ev, Shared};

pub async fn serve(
    path: PathBuf,
    shared: Shared,
) -> anyhow::Result<impl std::future::Future<Output = ()>> {
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(async move {
        loop {
            match listener.accept().await {
                Ok((s, _)) => {
                    let shared = shared.clone();
                    tokio::spawn(async move {
                        if let Err(e) = client(s, shared).await {
                            warn!("control client: {e:#}");
                        }
                    });
                }
                Err(e) => warn!("control accept: {e}"),
            }
        }
    })
}

async fn client(s: UnixStream, shared: Shared) -> anyhow::Result<()> {
    let (rd, mut wr) = s.into_split();
    let mut lines = BufReader::new(rd).lines();
    while let Some(line) = lines.next_line().await? {
        let req: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                wr.write_all(
                    format!("{}\n", json!({"ok": false, "error": e.to_string()})).as_bytes(),
                )
                .await?;
                continue;
            }
        };
        if req["cmd"] == "subscribe" {
            let mut events = shared.events.subscribe();
            wr.write_all(b"{\"ok\":true}\n").await?;
            loop {
                match events.recv().await {
                    Ok(e) => wr.write_all(format!("{e}\n").as_bytes()).await?,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                        wr.write_all(
                            format!("{}\n", json!({"event": "lagged", "missed": n})).as_bytes(),
                        )
                        .await?
                    }
                    Err(_) => return Ok(()),
                }
            }
        }
        // Texts go to the texts hub (they can wait on the phone; the manager must not).
        if let Some(cmd) = req["cmd"].as_str().and_then(|c| c.strip_prefix("texts.")) {
            let answer = texts_command(&shared, cmd, req.clone()).await;
            wr.write_all(format!("{answer}\n").as_bytes()).await?;
            continue;
        }
        let (tx, rx) = oneshot::channel();
        shared.tx.send(Ev::Control { req, reply: tx }).await?;
        let answer = rx
            .await
            .unwrap_or_else(|_| json!({"ok": false, "error": "daemon stopping"}));
        wr.write_all(format!("{answer}\n").as_bytes()).await?;
    }
    Ok(())
}

async fn texts_command(shared: &Shared, cmd: &str, req: Value) -> Value {
    match &shared.texts {
        Some(hub) => hub.command(cmd, req).await,
        None => json!({"ok": false, "error": "texts are off: the texts cache could not be opened"}),
    }
}
