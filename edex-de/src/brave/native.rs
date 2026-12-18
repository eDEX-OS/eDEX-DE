//! Chrome native messaging framing: each message is UTF-8 JSON preceded by its length as a
//! 32-bit unsigned integer in native byte order, on stdin (browser → host) and stdout.

use std::io::{self, Read, Write};

/// Largest message accepted from the browser (the protocol allows 64 MiB; ours are tiny).
pub const MAX_IN: u32 = 1024 * 1024;

/// Read one message. `Ok(None)` on a clean end of input (the browser closed the port).
pub fn read_message(r: &mut impl Read) -> io::Result<Option<serde_json::Value>> {
    let mut len = [0u8; 4];
    match r.read_exact(&mut len) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_ne_bytes(len);
    if len > MAX_IN {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("message of {len} bytes is too large"),
        ));
    }
    let mut buf = vec![0u8; len as usize];
    r.read_exact(&mut buf)?;
    serde_json::from_slice(&buf)
        .map(Some)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Write one message and flush.
pub fn write_message(w: &mut impl Write, msg: &serde_json::Value) -> io::Result<()> {
    let body = serde_json::to_vec(msg).map_err(io::Error::other)?;
    w.write_all(&(body.len() as u32).to_ne_bytes())?;
    w.write_all(&body)?;
    w.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn round_trips_messages() {
        let mut buf = Vec::new();
        write_message(&mut buf, &json!({"cmd": "theme"})).unwrap();
        write_message(&mut buf, &json!({"cmd": "watch"})).unwrap();
        assert_eq!(&buf[..4], &15u32.to_ne_bytes());
        assert_eq!(&buf[4..19], br#"{"cmd":"theme"}"#);
        let mut r = buf.as_slice();
        assert_eq!(read_message(&mut r).unwrap(), Some(json!({"cmd": "theme"})));
        assert_eq!(read_message(&mut r).unwrap(), Some(json!({"cmd": "watch"})));
        assert_eq!(read_message(&mut r).unwrap(), None);
    }

    #[test]
    fn rejects_oversized_and_broken_messages() {
        let mut big = (MAX_IN + 1).to_ne_bytes().to_vec();
        big.extend_from_slice(b"{}");
        assert!(read_message(&mut big.as_slice()).is_err());
        let mut bad = 3u32.to_ne_bytes().to_vec();
        bad.extend_from_slice(b"{x}");
        assert!(read_message(&mut bad.as_slice()).is_err());
        // Truncated body.
        let mut short = 10u32.to_ne_bytes().to_vec();
        short.extend_from_slice(b"{}");
        assert!(read_message(&mut short.as_slice()).is_err());
    }
}
