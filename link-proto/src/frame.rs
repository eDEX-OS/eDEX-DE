//! Framing inside TLS (PROTOCOL.md §4): `u32 length (BE)`, `u8 kind`, payload.
//! `J` (0x4A): a JSON envelope. `B` (0x42): `u32 header_len (BE)`, JSON header, raw bytes.

use crate::{Error, Result, MAX_BINARY, MAX_JSON};

pub const KIND_JSON: u8 = b'J';
pub const KIND_BINARY: u8 = b'B';

/// One decoded frame.
#[derive(Debug, Clone, PartialEq)]
pub enum Frame {
    /// The JSON text of an envelope (parse with [`crate::Envelope::parse`]).
    Json(String),
    /// A binary frame: its JSON header and the raw data.
    Binary {
        header: serde_json::Value,
        data: Vec<u8>,
    },
}

impl Frame {
    /// The bytes on the wire.
    pub fn encode(&self) -> Result<Vec<u8>> {
        let (kind, payload) = match self {
            Frame::Json(text) => {
                if text.len() > MAX_JSON {
                    return Err(Error::TooLarge(text.len()));
                }
                (KIND_JSON, text.as_bytes().to_vec())
            }
            Frame::Binary { header, data } => {
                let h = serde_json::to_vec(header).map_err(|e| Error::Json(e.to_string()))?;
                let mut p = Vec::with_capacity(4 + h.len() + data.len());
                p.extend_from_slice(&(h.len() as u32).to_be_bytes());
                p.extend_from_slice(&h);
                p.extend_from_slice(data);
                if p.len() > MAX_BINARY {
                    return Err(Error::TooLarge(p.len()));
                }
                (KIND_BINARY, p)
            }
        };
        let mut out = Vec::with_capacity(5 + payload.len());
        out.extend_from_slice(&((payload.len() + 1) as u32).to_be_bytes());
        out.push(kind);
        out.extend_from_slice(&payload);
        Ok(out)
    }

    /// Decode one frame from the start of `buf`: `Ok(None)` if more bytes are needed, else the
    /// frame and how many bytes it used. Errors mean the link must be closed.
    pub fn decode(buf: &[u8]) -> Result<Option<(Frame, usize)>> {
        if buf.len() < 4 {
            return Ok(None);
        }
        let len = u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
        if len == 0 {
            return Err(Error::Truncated);
        }
        if len - 1 > MAX_BINARY {
            return Err(Error::TooLarge(len - 1));
        }
        if buf.len() < 4 + len {
            return Ok(None);
        }
        let kind = buf[4];
        let payload = &buf[5..4 + len];
        let frame = match kind {
            KIND_JSON => {
                if payload.len() > MAX_JSON {
                    return Err(Error::TooLarge(payload.len()));
                }
                let text = std::str::from_utf8(payload).map_err(|e| Error::Json(e.to_string()))?;
                Frame::Json(text.to_string())
            }
            KIND_BINARY => {
                if payload.len() < 4 {
                    return Err(Error::Truncated);
                }
                let hl =
                    u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]) as usize;
                if payload.len() < 4 + hl {
                    return Err(Error::Truncated);
                }
                let header = serde_json::from_slice(&payload[4..4 + hl])
                    .map_err(|e| Error::Json(e.to_string()))?;
                Frame::Binary {
                    header,
                    data: payload[4 + hl..].to_vec(),
                }
            }
            k => return Err(Error::Kind(k)),
        };
        Ok(Some((frame, 4 + len)))
    }
}

/// Accumulates bytes from a link and yields complete frames.
#[derive(Default)]
pub struct Decoder {
    buf: Vec<u8>,
}

impl Decoder {
    pub fn push(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    /// The next complete frame, if any.
    pub fn next_frame(&mut self) -> Result<Option<Frame>> {
        match Frame::decode(&self.buf)? {
            Some((f, used)) => {
                self.buf.drain(..used);
                Ok(Some(f))
            }
            None => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_and_joined_input() {
        let a = Frame::Json(r#"{"t":"ping","b":{"n":1}}"#.into())
            .encode()
            .unwrap();
        let b = Frame::Binary {
            header: serde_json::json!({"xfer_id":"x","offset":0}),
            data: vec![1, 2, 3],
        }
        .encode()
        .unwrap();
        let mut all = a.clone();
        all.extend_from_slice(&b);
        let mut d = Decoder::default();
        for byte in &all {
            d.push(&[*byte]);
        }
        assert!(matches!(d.next_frame().unwrap(), Some(Frame::Json(_))));
        assert!(matches!(
            d.next_frame().unwrap(),
            Some(Frame::Binary { .. })
        ));
        assert_eq!(d.next_frame().unwrap(), None);
    }

    #[test]
    fn rejects_bad_frames() {
        assert_eq!(Frame::decode(&[0, 0, 0, 0]), Err(Error::Truncated));
        assert_eq!(
            Frame::decode(&[0, 0, 0, 2, b'X', 0]),
            Err(Error::Kind(b'X'))
        );
        assert!(matches!(
            Frame::decode(&[0x7f, 0, 0, 0, b'J']),
            Err(Error::TooLarge(_))
        ));
        assert_eq!(Frame::decode(&[0, 0, 0, 5, b'J']).unwrap(), None);
    }
}
