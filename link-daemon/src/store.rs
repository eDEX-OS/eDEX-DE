//! Persistent state: this laptop's identity and the paired phone(s), with each pair's session
//! snapshot (seq, last_rx, outbox) so nothing is lost across daemon restarts.
//! Written atomically to `<state>/state.json`, mode 0600.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use link_proto::session::Snapshot;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Pair {
    pub fp: String,
    pub device_id: String,
    pub name: String,
    pub pair_id: String,
    pub session: Snapshot,
    /// Unix ms of the last time the phone was connected.
    #[serde(default)]
    pub last_seen: i64,
    /// The phone's Bluetooth address, once it connected over Bluetooth (to remove the bond on
    /// unpair).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bt_addr: Option<String>,
    /// The relay has reported this pair active (both sides registered). If it later reports it
    /// inactive, the phone unregistered: it unpaired or forgot this laptop.
    #[serde(default)]
    pub relay_active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct State {
    pub device_id: String,
    pub name: String,
    /// PKCS#8 DER of the device key, base64url. (Kept here with 0600 until the Secret Service
    /// store lands.)
    pub key: String,
    #[serde(default)]
    pub pairs: Vec<Pair>,
}

pub fn random_hex(bytes: usize) -> String {
    let mut b = vec![0u8; bytes];
    getrandom::getrandom(&mut b).expect("system randomness");
    link_proto::hex(&b)
}

pub fn hostname() -> String {
    std::fs::read_to_string("/etc/hostname")
        .map(|s| s.trim().to_string())
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "eDEX laptop".into())
}

pub struct Store {
    path: PathBuf,
    pub state: State,
    pub identity: link_net::Identity,
}

impl Store {
    /// Load `<dir>/state.json`, creating a new identity on first run.
    pub fn open(dir: &Path) -> anyhow::Result<Store> {
        std::fs::create_dir_all(dir)?;
        let path = dir.join("state.json");
        let state = match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str::<State>(&text)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let name = hostname();
                let id = link_net::Identity::generate(&name)?;
                State {
                    device_id: random_hex(16),
                    name,
                    key: link_proto::b64(&id.key_der),
                    pairs: Vec::new(),
                }
            }
            Err(e) => return Err(e.into()),
        };
        let identity =
            link_net::Identity::from_pkcs8(&state.name, &link_proto::unb64(&state.key)?)?;
        let s = Store {
            path,
            state,
            identity,
        };
        s.save()?;
        Ok(s)
    }

    pub fn save(&self) -> anyhow::Result<()> {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let tmp = self.path.with_extension("tmp");
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(serde_json::to_string_pretty(&self.state)?.as_bytes())?;
        f.sync_all()?;
        std::fs::rename(&tmp, &self.path)?;
        Ok(())
    }

    pub fn pair_by_fp(&self, fp: &str) -> Option<&Pair> {
        self.state.pairs.iter().find(|p| p.fp == fp)
    }

    pub fn pair_by_fp_mut(&mut self, fp: &str) -> Option<&mut Pair> {
        self.state.pairs.iter_mut().find(|p| p.fp == fp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_survives_reopen() {
        let d = tempfile::tempdir().unwrap();
        let a = Store::open(d.path()).unwrap();
        let b = Store::open(d.path()).unwrap();
        assert_eq!(a.identity.fp, b.identity.fp);
        assert_eq!(a.state.device_id, b.state.device_id);
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(d.path().join("state.json"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
