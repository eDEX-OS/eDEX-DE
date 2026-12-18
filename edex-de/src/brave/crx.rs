//! CRX3 packing for the extensions eDEX installs into Brave: a stored (uncompressed) zip, an
//! RSA-2048 key and the `Cr24` v3 header with its SHA256-with-RSA proof, the same format
//! `brave --pack-extension` writes.
//!
//! Format (components/crx_file/crx3.proto in Chromium):
//! `"Cr24"`, `u32le 3`, `u32le header_len`, `CrxFileHeader`, zip. The header holds
//! `sha256_with_rsa = 2 { public_key = 1, signature = 2 }` and
//! `signed_header_data = 10000` (a serialized `SignedData { crx_id = 1 }`). The signature covers
//! `"CRX3 SignedData\0" || u32le len(signed_header_data) || signed_header_data || zip`.

use std::path::Path;

use anyhow::{anyhow, Context, Result};
use aws_lc_rs::{
    encoding::AsDer,
    rand::SystemRandom,
    rsa::{KeyPair, KeySize},
    signature::{KeyPair as _, RSA_PKCS1_SHA256},
};

/// An extension signing key (PKCS#8 DER on disk).
pub struct Key {
    pair: KeyPair,
}

impl Key {
    pub fn generate() -> Result<Key> {
        let pair = KeyPair::generate(KeySize::Rsa2048).map_err(|_| anyhow!("RSA keygen failed"))?;
        Ok(Key { pair })
    }

    pub fn from_pkcs8(der: &[u8]) -> Result<Key> {
        let pair = KeyPair::from_pkcs8(der).map_err(|e| anyhow!("bad extension key: {e}"))?;
        Ok(Key { pair })
    }

    pub fn to_pkcs8(&self) -> Result<Vec<u8>> {
        let der: aws_lc_rs::encoding::Pkcs8V1Der = self
            .pair
            .as_der()
            .map_err(|_| anyhow!("cannot encode the extension key"))?;
        Ok(der.as_ref().to_vec())
    }

    /// SubjectPublicKeyInfo DER: what the manifest `key` field holds (base64) and what the
    /// extension id is derived from.
    pub fn public_der(&self) -> Result<Vec<u8>> {
        let der: aws_lc_rs::encoding::PublicKeyX509Der = self
            .pair
            .public_key()
            .as_der()
            .map_err(|_| anyhow!("cannot encode the public key"))?;
        Ok(der.as_ref().to_vec())
    }

    /// Load the key at `path`, or create it (mode 0600) when missing.
    pub fn load_or_create(path: &Path) -> Result<Key> {
        if let Ok(der) = std::fs::read(path) {
            return Key::from_pkcs8(&der).with_context(|| path.display().to_string());
        }
        let key = Key::generate()?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .with_context(|| format!("creating {}", path.display()))?;
        std::io::Write::write_all(&mut f, &key.to_pkcs8()?)?;
        Ok(key)
    }

    fn sign(&self, msg: &[u8]) -> Result<Vec<u8>> {
        let mut sig = vec![0u8; self.pair.public_modulus_len()];
        self.pair
            .sign(&RSA_PKCS1_SHA256, &SystemRandom::new(), msg, &mut sig)
            .map_err(|_| anyhow!("signing the CRX failed"))?;
        Ok(sig)
    }
}

/// The 16 raw id bytes: the first half of SHA-256 over the public key.
fn id_bytes(public_der: &[u8]) -> [u8; 16] {
    let digest = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, public_der);
    let mut out = [0u8; 16];
    out.copy_from_slice(&digest.as_ref()[..16]);
    out
}

/// The extension id for a public key: 32 letters `a`..`p` (hex digits shifted).
pub fn extension_id(public_der: &[u8]) -> String {
    id_bytes(public_der)
        .iter()
        .flat_map(|b| [b >> 4, b & 0xf])
        .map(|n| (b'a' + n) as char)
        .collect()
}

fn varint(mut v: u64, out: &mut Vec<u8>) {
    while v >= 0x80 {
        out.push((v as u8 & 0x7f) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

/// A length-delimited protobuf field.
fn field(num: u64, data: &[u8], out: &mut Vec<u8>) {
    varint((num << 3) | 2, out);
    varint(data.len() as u64, out);
    out.extend_from_slice(data);
}

/// A zip archive with every file stored uncompressed (`files` are relative `/` paths).
pub fn zip_store(files: &[(String, Vec<u8>)]) -> Vec<u8> {
    const DOS_DATE: u16 = 0x21; // 1980-01-01
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in files {
        let crc = crc32fast::hash(data);
        let offset = out.len() as u32;
        let le16 = |v: u16, o: &mut Vec<u8>| o.extend_from_slice(&v.to_le_bytes());
        let le32 = |v: u32, o: &mut Vec<u8>| o.extend_from_slice(&v.to_le_bytes());
        le32(0x0403_4b50, &mut out);
        le16(20, &mut out); // version needed
        le16(0, &mut out); // flags
        le16(0, &mut out); // stored
        le16(0, &mut out); // time
        le16(DOS_DATE, &mut out);
        le32(crc, &mut out);
        le32(data.len() as u32, &mut out);
        le32(data.len() as u32, &mut out);
        le16(name.len() as u16, &mut out);
        le16(0, &mut out);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);

        le32(0x0201_4b50, &mut central);
        le16(20, &mut central); // made by
        le16(20, &mut central);
        le16(0, &mut central);
        le16(0, &mut central);
        le16(0, &mut central);
        le16(DOS_DATE, &mut central);
        le32(crc, &mut central);
        le32(data.len() as u32, &mut central);
        le32(data.len() as u32, &mut central);
        le16(name.len() as u16, &mut central);
        le16(0, &mut central); // extra
        le16(0, &mut central); // comment
        le16(0, &mut central); // disk
        le16(0, &mut central); // internal attrs
        le32(0, &mut central); // external attrs
        le32(offset, &mut central);
        central.extend_from_slice(name.as_bytes());
    }
    let cd_offset = out.len() as u32;
    let cd_len = central.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&[0, 0, 0, 0]);
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_len.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&[0, 0]);
    out
}

/// Pack `files` into a signed CRX3.
pub fn pack(key: &Key, files: &[(String, Vec<u8>)]) -> Result<Vec<u8>> {
    let archive = zip_store(files);
    let public = key.public_der()?;
    let mut signed_data = Vec::new();
    field(1, &id_bytes(&public), &mut signed_data);
    let mut msg = Vec::with_capacity(archive.len() + 64);
    msg.extend_from_slice(b"CRX3 SignedData\0");
    msg.extend_from_slice(&(signed_data.len() as u32).to_le_bytes());
    msg.extend_from_slice(&signed_data);
    msg.extend_from_slice(&archive);
    let signature = key.sign(&msg)?;
    let mut proof = Vec::new();
    field(1, &public, &mut proof);
    field(2, &signature, &mut proof);
    let mut header = Vec::new();
    field(2, &proof, &mut header);
    field(10000, &signed_data, &mut header);
    let mut out = Vec::with_capacity(12 + header.len() + archive.len());
    out.extend_from_slice(b"Cr24");
    out.extend_from_slice(&3u32.to_le_bytes());
    out.extend_from_slice(&(header.len() as u32).to_le_bytes());
    out.extend_from_slice(&header);
    out.extend_from_slice(&archive);
    Ok(out)
}

/// Every file under `dir` as (relative path, contents), sorted.
pub fn read_tree(dir: &Path) -> Result<Vec<(String, Vec<u8>)>> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) -> Result<()> {
        for e in std::fs::read_dir(dir).with_context(|| dir.display().to_string())? {
            let path = e?.path();
            if path.is_dir() {
                walk(base, &path, out)?;
            } else {
                let rel = path
                    .strip_prefix(base)
                    .map_err(|_| anyhow!("bad path"))?
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push((rel, std::fs::read(&path)?));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out)?;
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aws_lc_rs::signature::{UnparsedPublicKey, RSA_PKCS1_2048_8192_SHA256};

    fn read_varint(b: &[u8], i: &mut usize) -> u64 {
        let mut v = 0u64;
        let mut shift = 0;
        loop {
            let byte = b[*i];
            *i += 1;
            v |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return v;
            }
            shift += 7;
        }
    }

    /// (field number, bytes) for every length-delimited field.
    fn fields(b: &[u8]) -> Vec<(u64, Vec<u8>)> {
        let mut i = 0;
        let mut out = Vec::new();
        while i < b.len() {
            let tag = read_varint(b, &mut i);
            assert_eq!(tag & 7, 2);
            let len = read_varint(b, &mut i) as usize;
            out.push((tag >> 3, b[i..i + len].to_vec()));
            i += len;
        }
        out
    }

    #[test]
    fn id_uses_letters_a_to_p() {
        // The committed new-tab extension key and the id Brave shows for it.
        let b64 = include_str!("../../../share/brave/extension/manifest.json")
            .split("\"key\": \"")
            .nth(1)
            .and_then(|s| s.split('"').next())
            .unwrap();
        let der = base64_decode(b64);
        assert_eq!(extension_id(&der), super::super::UNPACKED_ID);
    }

    fn base64_decode(s: &str) -> Vec<u8> {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.decode(s).unwrap()
    }

    #[test]
    fn crx3_header_verifies() {
        let key = Key::generate().unwrap();
        let files = vec![
            ("manifest.json".to_string(), b"{\"a\":1}".to_vec()),
            ("x/y.txt".to_string(), b"hello".to_vec()),
        ];
        let crx = pack(&key, &files).unwrap();
        assert_eq!(&crx[..4], b"Cr24");
        assert_eq!(u32::from_le_bytes(crx[4..8].try_into().unwrap()), 3);
        let hlen = u32::from_le_bytes(crx[8..12].try_into().unwrap()) as usize;
        let header = &crx[12..12 + hlen];
        let archive = &crx[12 + hlen..];
        assert_eq!(archive, zip_store(&files).as_slice());
        let hf = fields(header);
        let proof = &hf.iter().find(|(n, _)| *n == 2).unwrap().1;
        let signed = &hf.iter().find(|(n, _)| *n == 10000).unwrap().1;
        let pf = fields(proof);
        let public = &pf[0].1;
        let signature = &pf[1].1;
        assert_eq!(public, &key.public_der().unwrap());
        assert_eq!(fields(signed)[0].1, id_bytes(public).to_vec());
        let mut msg = b"CRX3 SignedData\0".to_vec();
        msg.extend_from_slice(&(signed.len() as u32).to_le_bytes());
        msg.extend_from_slice(signed);
        msg.extend_from_slice(archive);
        // The public key in the header is SPKI; verification wants the inner RSAPublicKey,
        // which aws-lc parses from either form.
        UnparsedPublicKey::new(&RSA_PKCS1_2048_8192_SHA256, public)
            .verify(&msg, signature)
            .expect("signature verifies");
    }

    #[test]
    fn zip_entries_are_stored() {
        let z = zip_store(&[("a.txt".into(), b"abc".to_vec())]);
        assert_eq!(&z[..4], &[0x50, 0x4b, 0x03, 0x04]);
        assert_eq!(&z[30..35], b"a.txt");
        assert_eq!(&z[35..38], b"abc");
        let eocd = &z[z.len() - 22..];
        assert_eq!(&eocd[..4], &[0x50, 0x4b, 0x05, 0x06]);
        assert_eq!(u16::from_le_bytes([eocd[10], eocd[11]]), 1);
    }

    #[test]
    fn keys_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("k/theme.der");
        let a = Key::load_or_create(&p).unwrap();
        let b = Key::load_or_create(&p).unwrap();
        assert_eq!(a.public_der().unwrap(), b.public_der().unwrap());
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&p).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}
