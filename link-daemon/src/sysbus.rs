//! System events from the system D-Bus (PLAN §3.3):
//! - logind `PrepareForSleep`: before sleep the manager flushes state and closes links cleanly
//!   (a `delay` inhibitor lock gives it a moment); after resume it re-announces candidates and
//!   restarts mDNS/BLE and the relay without backoff.
//! - NetworkManager `StateChanged`: candidates are re-checked at once (the 10 s address poll stays
//!   as the fallback).
//!
//! Without a system bus, logind or NetworkManager, the matching watcher just isn't there.

use std::time::Duration;

use futures_util::StreamExt;
use tokio::sync::{mpsc, oneshot};
use tracing::info;

use crate::Ev;

pub async fn watch(tx: mpsc::Sender<Ev>) {
    let conn = match zbus::Connection::system().await {
        Ok(c) => c,
        Err(e) => {
            info!("sysbus: no system bus ({e}); sleep and network events not watched");
            return;
        }
    };
    let (a, b) = tokio::join!(logind(&conn, tx.clone()), network(&conn, tx));
    if let Err(e) = a {
        info!("sysbus: logind not watched: {e}");
    }
    if let Err(e) = b {
        info!("sysbus: NetworkManager not watched: {e}");
    }
}

async fn inhibit(p: &zbus::Proxy<'_>) -> Option<zbus::zvariant::OwnedFd> {
    p.call(
        "Inhibit",
        &("sleep", "eDEX Link", "Close phone links cleanly", "delay"),
    )
    .await
    .ok()
}

async fn logind(conn: &zbus::Connection, tx: mpsc::Sender<Ev>) -> zbus::Result<()> {
    let p = zbus::Proxy::new(
        conn,
        "org.freedesktop.login1",
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )
    .await?;
    let mut sleeps = p.receive_signal("PrepareForSleep").await?;
    let mut lock = inhibit(&p).await;
    while let Some(msg) = sleeps.next().await {
        let Ok(going) = msg.body().deserialize::<bool>() else {
            continue;
        };
        if going {
            info!("sysbus: going to sleep");
            let (done, wait) = oneshot::channel();
            if tx.send(Ev::Sleep { done }).await.is_err() {
                break;
            }
            let _ = tokio::time::timeout(Duration::from_secs(3), wait).await;
            lock = None; // let the system sleep
        } else {
            info!("sysbus: resumed");
            if tx.send(Ev::Resume).await.is_err() {
                break;
            }
            if lock.is_none() {
                lock = inhibit(&p).await;
            }
        }
    }
    drop(lock);
    Ok(())
}

async fn network(conn: &zbus::Connection, tx: mpsc::Sender<Ev>) -> zbus::Result<()> {
    let p = zbus::Proxy::new(
        conn,
        "org.freedesktop.NetworkManager",
        "/org/freedesktop/NetworkManager",
        "org.freedesktop.NetworkManager",
    )
    .await?;
    let mut changes = p.receive_signal("StateChanged").await?;
    while changes.next().await.is_some() {
        if tx.send(Ev::NetChanged).await.is_err() {
            break;
        }
    }
    Ok(())
}
