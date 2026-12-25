//! BLE presence (PROTOCOL.md §6.2, §10.5): while a pair exists the laptop advertises the eDEX
//! Link service UUID with the 8-byte rotating id as service data, re-advertising at every 15-minute
//! epoch boundary, and serves a GATT service of the same UUID whose read-only characteristic is
//! `{"v":1,"psm":N}` (the L2CAP CoC fallback's PSM).
//!
//! The advert carries the id as *service data keyed by the service UUID* and no separate UUID
//! list: a 128-bit UUID list (18 bytes) plus 128-bit service data (26 bytes) doesn't fit a legacy
//! 31-byte advert, and Android's default scanner only sees legacy adverts. A scan filter on the
//! service data UUID finds it.
//!
//! No BlueZ, no adapter, adapter off, advertising refused → logged once, retried quietly.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::Ordering;
use std::time::Duration;

use tracing::{info, warn};

use crate::Shared;

/// Rotating-id epoch length (§10.5).
pub const EPOCH_S: u64 = 900;

/// The epoch number at `unix_s`.
pub fn epoch(unix_s: u64) -> u64 {
    unix_s / EPOCH_S
}

/// Time from `unix_ms` to the next epoch boundary (never zero: right on a boundary, a full epoch).
pub fn until_next_epoch(unix_ms: u64) -> Duration {
    let next = (unix_ms / 1000 / EPOCH_S + 1) * EPOCH_S * 1000;
    Duration::from_millis(next - unix_ms)
}

/// The advert's service data for `pair_id` at `unix_s`.
pub fn service_data(pair_id: &str, unix_s: u64) -> Option<Vec<u8>> {
    link_proto::pairing::ble_rotating_id(pair_id, unix_s)
        .ok()
        .map(|id| id.to_vec())
}

/// The GATT characteristic value.
pub fn gatt_payload(psm: u16) -> Vec<u8> {
    format!("{{\"v\":1,\"psm\":{psm}}}").into_bytes()
}

fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn current_pair_id(shared: &Shared) -> Option<String> {
    let fp = shared
        .policy
        .read()
        .expect("policy")
        .paired
        .first()
        .cloned()?;
    link_proto::pairing::pair_id(&shared.identity.fp, &fp).ok()
}

/// Advertise and serve GATT until the daemon stops.
pub async fn serve(shared: Shared) {
    let mut logged = false;
    let mut resume = shared.radio.resume.subscribe();
    loop {
        match run(&shared, &mut resume, &mut logged).await {
            Ok(()) => {}
            Err(e) => {
                if !logged {
                    info!("ble: presence advert not offered: {e}");
                    logged = true;
                }
            }
        }
        // BlueZ gone or refused: try again later (or right after a resume).
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(60)) => {}
            _ = resume.changed() => {}
        }
    }
}

async fn run(
    shared: &Shared,
    resume: &mut tokio::sync::watch::Receiver<u64>,
    logged: &mut bool,
) -> bluer::Result<()> {
    let session = bluer::Session::new().await?;
    let adapter = session.default_adapter().await?;
    let service: bluer::Uuid = link_proto::BLE_SERVICE_UUID.parse().expect("uuid");
    let chr: bluer::Uuid = link_proto::BLE_INFO_CHAR_UUID.parse().expect("uuid");
    let radio = shared.radio.clone();
    let _gatt = {
        use bluer::gatt::local::*;
        let app = Application {
            services: vec![Service {
                uuid: service,
                primary: true,
                characteristics: vec![Characteristic {
                    uuid: chr,
                    read: Some(CharacteristicRead {
                        read: true,
                        fun: Box::new(move |_req| {
                            let v = gatt_payload(radio.psm.load(Ordering::Relaxed));
                            Box::pin(async move { Ok(v) })
                        }),
                        ..Default::default()
                    }),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        };
        match adapter.serve_gatt_application(app).await {
            Ok(h) => {
                info!("ble: GATT service registered");
                Some(h)
            }
            Err(e) => {
                warn!("ble: GATT service not registered: {e}");
                None
            }
        }
    };
    loop {
        let Some(pair_id) = current_pair_id(shared) else {
            // Only while a pair exists.
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(2)) => continue,
                _ = resume.changed() => return Ok(()),
            }
        };
        let now = unix_ms();
        let Some(data) = service_data(&pair_id, now / 1000) else {
            tokio::time::sleep(Duration::from_secs(10)).await;
            continue;
        };
        let adv = bluer::adv::Advertisement {
            advertisement_type: bluer::adv::Type::Peripheral,
            service_data: BTreeMap::from([(service, data)]),
            service_uuids: BTreeSet::new(),
            ..Default::default()
        };
        let handle = match adapter.advertise(adv).await {
            Ok(h) => {
                *logged = false;
                tracing::debug!(epoch = epoch(now / 1000), "ble: advertising");
                Some(h)
            }
            Err(e) => {
                if !*logged {
                    info!("ble: can't advertise now ({e}); retrying");
                    *logged = true;
                }
                None
            }
        };
        let wait = if handle.is_some() {
            until_next_epoch(now)
        } else {
            Duration::from_secs(30)
        };
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            tokio::select! {
                _ = tokio::time::sleep_until(deadline) => break,
                _ = resume.changed() => return Ok(()),
                _ = tokio::time::sleep(Duration::from_secs(2)) => {
                    if current_pair_id(shared).as_deref() != Some(pair_id.as_str()) {
                        break;
                    }
                }
            }
        }
        drop(handle);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch_scheduling() {
        assert_eq!(epoch(0), 0);
        assert_eq!(epoch(899), 0);
        assert_eq!(epoch(900), 1);
        assert_eq!(until_next_epoch(0), Duration::from_secs(900));
        assert_eq!(until_next_epoch(899_500), Duration::from_millis(500));
        assert_eq!(until_next_epoch(900_000), Duration::from_secs(900));
        let t = 1_766_000_123_456u64;
        let wait = until_next_epoch(t);
        assert!(wait > Duration::ZERO && wait <= Duration::from_secs(900));
        // Right after the wait, a new epoch (and so a new id) begins.
        let after = t + wait.as_millis() as u64;
        assert_eq!(epoch(after / 1000), epoch(t / 1000) + 1);
        assert_eq!(after % (EPOCH_S * 1000), 0);
    }

    #[test]
    fn rotating_id_changes_per_epoch() {
        let pid = "00".repeat(32);
        let a = service_data(&pid, 1000).unwrap();
        assert_eq!(a.len(), 8);
        assert_eq!(service_data(&pid, 1799).unwrap(), a, "same epoch, same id");
        assert_ne!(service_data(&pid, 1800).unwrap(), a, "next epoch, new id");
        assert_eq!(
            a,
            link_proto::pairing::ble_rotating_id(&pid, 1000)
                .unwrap()
                .to_vec()
        );
        assert!(service_data("zz", 0).is_none());
    }

    #[test]
    fn gatt_value() {
        assert_eq!(gatt_payload(0x0081), br#"{"v":1,"psm":129}"#.to_vec());
        let v: serde_json::Value = serde_json::from_slice(&gatt_payload(0)).unwrap();
        assert_eq!(v, serde_json::json!({"v": 1, "psm": 0}));
    }

    /// Real BlueZ: registers the GATT service, advertises a rotating id for a few seconds and
    /// binds an L2CAP CoC listener, then removes everything. `EDEX_LINK_HW_TESTS=1 cargo test`.
    #[tokio::test]
    async fn real_advert_gatt_and_l2cap() {
        if std::env::var("EDEX_LINK_HW_TESTS").is_err() {
            return;
        }
        let session = bluer::Session::new().await.expect("bluez");
        let adapter = session.default_adapter().await.expect("adapter");
        let service: bluer::Uuid = link_proto::BLE_SERVICE_UUID.parse().unwrap();
        let chr: bluer::Uuid = link_proto::BLE_INFO_CHAR_UUID.parse().unwrap();
        let l2 = bluer::l2cap::StreamListener::bind(bluer::l2cap::SocketAddr::any_le())
            .await
            .expect("l2cap bind");
        let psm = l2.as_ref().local_addr().expect("local addr").psm;
        eprintln!("L2CAP CoC psm: {psm}");
        assert!(psm >= 0x80, "dynamic LE PSM");
        use bluer::gatt::local::*;
        let app = Application {
            services: vec![Service {
                uuid: service,
                primary: true,
                characteristics: vec![Characteristic {
                    uuid: chr,
                    read: Some(CharacteristicRead {
                        read: true,
                        fun: Box::new(move |_| Box::pin(async move { Ok(gatt_payload(psm)) })),
                        ..Default::default()
                    }),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        };
        let gatt = adapter.serve_gatt_application(app).await.expect("gatt");
        let data = service_data(&"ab".repeat(32), unix_ms() / 1000).unwrap();
        let adv = bluer::adv::Advertisement {
            advertisement_type: bluer::adv::Type::Peripheral,
            service_data: BTreeMap::from([(service, data.clone())]),
            ..Default::default()
        };
        let h = adapter.advertise(adv).await.expect("advertise");
        eprintln!("advertising {data:02x?}; GATT up");
        tokio::time::sleep(Duration::from_secs(3)).await;
        drop(h);
        drop(gatt);
    }
}
