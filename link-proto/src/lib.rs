//! eDEX Link wire protocol, version 1 — the reference implementation of `docs/link/PROTOCOL.md`.
//!
//! - [`frame`]: the `u32 length + kind` framing inside TLS (§4).
//! - [`Envelope`] / [`Message`]: the session envelope and every message body (§5, §8, §9).
//! - [`pairing`]: fingerprints, `pair_id`, SAS, relay rendezvous id, BLE rotating id, the QR URI (§1, §7, §10).
//!
//! The vectors in `vectors/` are checked by this crate's tests and by the phone's.

pub mod frame;
pub mod messages;
pub mod pairing;
pub mod session;

pub use messages::*;

/// Protocol version spoken by this implementation.
pub const PROTO: u32 = 1;
/// Lowest version this implementation accepts.
pub const MIN_PROTO: u32 = 1;
/// TLS ALPN id.
pub const ALPN: &str = "edexlink/1";
/// TCP port the laptop listens on (LAN, tailnet, Wi-Fi Direct).
pub const PORT: u16 = 47820;
/// mDNS service type.
pub const MDNS_SERVICE: &str = "_edexlink._tcp.local.";
/// Bluetooth RFCOMM service UUID.
pub const BT_RFCOMM_UUID: &str = "8f3c0f5e-4c1a-4f2b-9d0e-6e1d2a7b3c10";
/// BLE presence service UUID (advert service data = rotating id; GATT service).
pub const BLE_SERVICE_UUID: &str = "8f3c0f5e-4c1a-4f2b-9d0e-6e1d2a7b3c11";
/// GATT characteristic: `{"v":1,"psm":n}`.
pub const BLE_INFO_CHAR_UUID: &str = "8f3c0f5e-4c1a-4f2b-9d0e-6e1d2a7b3c12";
/// The self-hosted relay.
pub const RELAY_URL: &str = "wss://link-relay.aricummings.com/v1";
/// Largest JSON frame payload.
pub const MAX_JSON: usize = 1 << 20;
/// Largest binary frame payload.
pub const MAX_BINARY: usize = (1 << 20) + 4096;
/// File chunk size on fast links and on Bluetooth.
pub const CHUNK: usize = 256 * 1024;
pub const CHUNK_BT: usize = 16 * 1024;
/// Keepalive intervals (seconds).
pub const KEEPALIVE_ACTIVE_S: u64 = 25;
pub const KEEPALIVE_IDLE_S: u64 = 240;
/// Pairing code alphabet (no 0/1/i/l/o) and length; codes live 10 minutes.
pub const CODE_ALPHABET: &str = "23456789abcdefghjkmnpqrstuvwxyz";
pub const CODE_LEN: usize = 10;

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum Error {
    #[error("frame too large ({0} bytes)")]
    TooLarge(usize),
    #[error("unknown frame kind 0x{0:02x}")]
    Kind(u8),
    #[error("truncated frame")]
    Truncated,
    #[error("bad JSON: {0}")]
    Json(String),
    #[error("bad value: {0}")]
    Value(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// base64url without padding (the protocol's binary-in-JSON encoding).
pub fn b64(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

pub fn unb64(s: &str) -> Result<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(s.trim_end_matches('='))
        .map_err(|e| Error::Value(format!("base64url: {e}")))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn unhex(s: &str) -> Result<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return Err(Error::Value("odd hex length".into()));
    }
    (0..s.len())
        .step_by(2)
        .map(|i| {
            u8::from_str_radix(&s[i..i + 2], 16).map_err(|e| Error::Value(format!("hex: {e}")))
        })
        .collect()
}

#[cfg(test)]
mod vectors;
