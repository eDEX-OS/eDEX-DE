//! Bluetooth link (PROTOCOL.md §6.2): an RFCOMM server profile registered with BlueZ under the
//! eDEX Link service UUID, on a fixed channel. Android phones find it by UUID (SDP record);
//! each accepted connection runs the same TLS + session code as every other link, as `bt`.
//! If BlueZ or the adapter is missing, Bluetooth simply isn't offered.

use futures_util::StreamExt;
use tracing::{info, warn};

use crate::{LinkKind, Shared};

/// The RFCOMM channel of the eDEX Link profile.
pub const RFCOMM_CHANNEL: u16 = 23;

/// This laptop's Bluetooth address, for `link.candidates` (`None` without an adapter).
pub fn local_address() -> Option<String> {
    let out = std::process::Command::new("bluetoothctl")
        .arg("show")
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().find(|l| l.starts_with("Controller "))?;
    line.split_whitespace().nth(1).map(str::to_string)
}

/// Register the profile and accept connections until the daemon stops.
pub async fn serve(shared: Shared) {
    if let Err(e) = run(shared).await {
        warn!("bluetooth: not offered: {e}");
    }
}

async fn run(shared: Shared) -> bluer::Result<()> {
    let session = bluer::Session::new().await?;
    let adapter = session.default_adapter().await?;
    if !adapter.is_powered().await? {
        info!("bluetooth: the adapter is off; the eDEX Link profile waits for it");
    }
    let profile = bluer::rfcomm::Profile {
        uuid: link_proto::BT_RFCOMM_UUID.parse().expect("valid UUID"),
        name: Some("eDEX Link".into()),
        role: Some(bluer::rfcomm::Role::Server),
        channel: Some(RFCOMM_CHANNEL),
        // Pairing keys already authenticate the peer inside TLS; the link layer needn't bond.
        require_authentication: Some(false),
        require_authorization: Some(false),
        auto_connect: Some(false),
        ..Default::default()
    };
    let mut handle = session.register_profile(profile).await?;
    let address = adapter.address().await?;
    info!(%address, channel = RFCOMM_CHANNEL, "bluetooth: eDEX Link profile registered");
    while let Some(req) = handle.next().await {
        let device = req.device();
        match req.accept() {
            Ok(stream) => {
                info!(%device, "bluetooth: connection");
                let s = shared.clone();
                let dev = adapter.device(device);
                tokio::spawn(async move {
                    // The paired phone is a known Bluetooth device from now on: trusted, so
                    // BlueZ lets it reconnect (and use audio or hands-free) without asking.
                    let trust = move || {
                        tokio::spawn(async move {
                            if let Ok(dev) = dev {
                                if !dev.is_trusted().await.unwrap_or(true) {
                                    match dev.set_trusted(true).await {
                                        Ok(()) => {
                                            info!(device = %dev.address(), "bluetooth: phone trusted")
                                        }
                                        Err(e) => warn!("bluetooth: trust: {e}"),
                                    }
                                }
                            }
                        });
                    };
                    if let Err(e) =
                        crate::net::accept_link_then(stream, LinkKind::Bt, s, trust).await
                    {
                        info!(%device, "bluetooth link ended: {e:#}");
                    }
                });
            }
            Err(e) => warn!(%device, "bluetooth: accept: {e}"),
        }
    }
    Ok(())
}
