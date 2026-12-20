//! Identities and pairing math (PROTOCOL.md §1, §7, §10.4, §10.5).

use sha2::{Digest, Sha256};

use crate::{b64, hex, unb64, unhex, Error, Result, CODE_ALPHABET, CODE_LEN};

/// `fp` of a certificate: SHA-256 of its SubjectPublicKeyInfo DER, base64url.
pub fn fingerprint(spki_der: &[u8]) -> String {
    b64(&Sha256::digest(spki_der))
}

fn fp_raw(fp: &str) -> Result<[u8; 32]> {
    unb64(fp)?
        .try_into()
        .map_err(|_| Error::Value("fingerprint must be 32 bytes".into()))
}

/// `pair_id`: hex SHA-256 of the two raw fingerprints, sorted and concatenated.
pub fn pair_id(fp_a: &str, fp_b: &str) -> Result<String> {
    let (a, b) = (fp_raw(fp_a)?, fp_raw(fp_b)?);
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    let mut h = Sha256::new();
    h.update(lo);
    h.update(hi);
    Ok(hex(&h.finalize()))
}

/// The 6-digit check both screens show (§7.3).
pub fn sas(fp_laptop: &str, fp_phone: &str, code: &str) -> Result<String> {
    let mut h = Sha256::new();
    h.update(b"edexlink-sas-v1");
    h.update(fp_raw(fp_laptop)?);
    h.update(fp_raw(fp_phone)?);
    h.update(code.as_bytes());
    let d = h.finalize();
    let n = u32::from_be_bytes([d[0], d[1], d[2], d[3]]) % 1_000_000;
    Ok(format!("{n:06}"))
}

/// Relay rendezvous id for a pairing code (§10.4).
pub fn rendezvous_id(code: &str) -> String {
    let mut h = Sha256::new();
    h.update(b"edexlink-pair-v1");
    h.update(code.as_bytes());
    hex(&h.finalize())
}

fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut ipad = Sha256::new();
    ipad.update(k.map(|b| b ^ 0x36));
    ipad.update(msg);
    let inner = ipad.finalize();
    let mut opad = Sha256::new();
    opad.update(k.map(|b| b ^ 0x5c));
    opad.update(inner);
    opad.finalize().into()
}

/// The 8-byte BLE rotating id for `pair_id` at `unix_seconds` (15-minute epochs, §10.5).
pub fn ble_rotating_id(pair_id: &str, unix_seconds: u64) -> Result<[u8; 8]> {
    let key = unhex(pair_id)?;
    let mut msg = b"edexlink-ble-v1".to_vec();
    msg.extend_from_slice(&(unix_seconds / 900).to_be_bytes());
    let mac = hmac_sha256(&key, &msg);
    Ok(mac[..8].try_into().expect("8 bytes"))
}

/// Whether `code` has the pairing-code shape (§7.1).
pub fn valid_code(code: &str) -> bool {
    code.len() == CODE_LEN && code.chars().all(|c| CODE_ALPHABET.contains(c))
}

/// A pairing code from 16 random bytes (callers supply the randomness).
pub fn code_from_random(random: &[u8; 16]) -> String {
    let alphabet: Vec<char> = CODE_ALPHABET.chars().collect();
    random[..CODE_LEN]
        .iter()
        .map(|b| alphabet[*b as usize % alphabet.len()])
        .collect()
}

/// The pairing QR code (§7.1).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PairUri {
    pub device_id: String,
    pub name: String,
    pub fp: String,
    pub code: String,
    pub port: u16,
    pub hosts: Vec<String>,
    pub bt: Option<String>,
    pub relay: Option<String>,
}

fn pct(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn unpct(s: &str) -> Result<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' => {
                let hexpair = b
                    .get(i + 1..i + 3)
                    .and_then(|h| std::str::from_utf8(h).ok())
                    .and_then(|h| u8::from_str_radix(h, 16).ok())
                    .ok_or_else(|| Error::Value("bad percent escape".into()))?;
                out.push(hexpair);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8(out).map_err(|_| Error::Value("not UTF-8".into()))
}

impl PairUri {
    pub fn to_uri(&self) -> String {
        let mut s = format!(
            "edexlink://pair?v=1&id={}&n={}&fp={}&c={}&p={}",
            pct(&self.device_id),
            pct(&self.name),
            pct(&self.fp),
            pct(&self.code),
            self.port
        );
        if !self.hosts.is_empty() {
            let hs: Vec<String> = self.hosts.iter().map(|h| pct(h)).collect();
            s.push_str(&format!("&h={}", hs.join(",")));
        }
        if let Some(bt) = &self.bt {
            s.push_str(&format!("&bt={}", pct(bt)));
        }
        if let Some(r) = &self.relay {
            s.push_str(&format!("&r={}", pct(r)));
        }
        s
    }

    pub fn parse(uri: &str) -> Result<PairUri> {
        let q = uri
            .strip_prefix("edexlink://pair?")
            .ok_or_else(|| Error::Value("not an edexlink://pair URI".into()))?;
        let mut u = PairUri {
            port: crate::PORT,
            ..Default::default()
        };
        let mut version = None;
        for kv in q.split('&').filter(|s| !s.is_empty()) {
            let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
            match k {
                "v" => version = Some(v.to_string()),
                "id" => u.device_id = unpct(v)?,
                "n" => u.name = unpct(v)?,
                "fp" => u.fp = unpct(v)?,
                "c" => u.code = unpct(v)?,
                "p" => u.port = v.parse().map_err(|_| Error::Value("bad port".into()))?,
                "h" => {
                    u.hosts = v
                        .split(',')
                        .filter(|h| !h.is_empty())
                        .map(unpct)
                        .collect::<Result<_>>()?
                }
                "bt" => u.bt = Some(unpct(v)?),
                "r" => u.relay = Some(unpct(v)?),
                _ => {} // newer fields are ignored
            }
        }
        if version.as_deref() != Some("1") {
            return Err(Error::Value(format!(
                "unsupported pairing version {version:?}"
            )));
        }
        if u.fp.is_empty() || u.code.is_empty() || u.device_id.is_empty() {
            return Err(Error::Value("missing id, fp or code".into()));
        }
        fp_raw(&u.fp)?;
        Ok(u)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_matches_rfc4231_case2() {
        let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(
            hex(&mac),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn pair_id_is_symmetric() {
        let a = fingerprint(b"a");
        let b = fingerprint(b"b");
        assert_eq!(pair_id(&a, &b).unwrap(), pair_id(&b, &a).unwrap());
    }

    #[test]
    fn uri_round_trip_and_rejects() {
        let u = PairUri {
            device_id: "0123456789abcdef0123456789abcdef".into(),
            name: "null sector & co".into(),
            fp: fingerprint(b"laptop"),
            code: "7k3mq9xw2p".into(),
            port: 47820,
            hosts: vec!["192.168.25.77".into(), "nullsector.tail1234.ts.net".into()],
            bt: Some("AA:BB:CC:DD:EE:FF".into()),
            relay: Some("wss://link-relay.aricummings.com/v1".into()),
        };
        assert_eq!(PairUri::parse(&u.to_uri()).unwrap(), u);
        assert!(PairUri::parse("edexlink://pair?v=2&id=x&fp=y&c=z").is_err());
        assert!(PairUri::parse("https://example.com").is_err());
        assert!(valid_code("7k3mq9xw2p") && !valid_code("7k3mq9xw2l"));
    }
}
