//! Blocking client used by `edex-de ipc …` and by scripts.

use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::Path,
    time::Duration,
};

use anyhow::{Context, Result};

use crate::proto::{Request, Response};

pub fn send(path: &Path, request: &Request) -> Result<Response> {
    let mut stream = UnixStream::connect(path)
        .with_context(|| format!("edex-de is not running (no socket at {})", path.display()))?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut line = serde_json::to_string(request)?;
    line.push('\n');
    stream.write_all(line.as_bytes())?;
    stream.flush()?;
    let mut reader = BufReader::new(stream);
    let mut reply = String::new();
    reader.read_line(&mut reply)?;
    serde_json::from_str(reply.trim()).context("malformed reply")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::IpcServer;

    #[test]
    fn roundtrip_over_unix_socket() {
        let dir = std::env::temp_dir().join(format!("edex-ipc-test-{}", std::process::id()));
        let path = dir.join("ipc.sock");
        let server = IpcServer::bind(path.clone()).unwrap();
        let p2 = path.clone();
        let client = std::thread::spawn(move || send(&p2, &Request::Ping).unwrap());
        let mut got = None;
        for _ in 0..200 {
            let pending = server.accept_all();
            if let Some(p) = pending.into_iter().next() {
                assert_eq!(p.request, Request::Ping);
                p.reply(&Response::with_data(serde_json::json!({"pong": true})));
                got = Some(());
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(got.is_some());
        let resp = client.join().unwrap();
        assert!(resp.ok);
        assert_eq!(resp.data.unwrap()["pong"], true);
        drop(server);
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_client_that_never_reads_does_not_block_the_reply() {
        let dir = std::env::temp_dir().join(format!("edex-ipc-stall-{}", std::process::id()));
        let path = dir.join("ipc.sock");
        let server = IpcServer::bind(path.clone()).unwrap();
        let mut stalled = UnixStream::connect(&path).unwrap();
        stalled.write_all(b"{\"cmd\":\"state\"}\n").unwrap();
        let pending = (0..200)
            .find_map(|_| {
                let p = server.accept_all().into_iter().next();
                if p.is_none() {
                    std::thread::sleep(Duration::from_millis(10));
                }
                p
            })
            .expect("request accepted");
        let start = std::time::Instant::now();
        pending.reply(&Response::with_data(serde_json::json!("x".repeat(8 << 20))));
        assert!(start.elapsed() < Duration::from_secs(4));
        drop(stalled);
        drop(server);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_silent_client_does_not_stall_the_event_loop() {
        let dir = std::env::temp_dir().join(format!("edex-ipc-silent-{}", std::process::id()));
        let path = dir.join("ipc.sock");
        let server = IpcServer::bind(path.clone()).unwrap();
        // Connects, never sends a byte.
        let silent: Vec<_> = (0..4)
            .map(|_| UnixStream::connect(&path).unwrap())
            .collect();
        let start = std::time::Instant::now();
        assert!(server.accept_all().is_empty());
        assert!(start.elapsed() < Duration::from_millis(100));
        // A real client is still served, and the wake socket says so.
        let p2 = path.clone();
        let client = std::thread::spawn(move || send(&p2, &Request::Ping).unwrap());
        let mut served = false;
        for _ in 0..200 {
            let start = std::time::Instant::now();
            let pending = server.accept_all();
            assert!(start.elapsed() < Duration::from_millis(100));
            if let Some(p) = pending.into_iter().next() {
                assert_eq!(p.request, Request::Ping);
                p.reply(&Response::ok());
                served = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(served);
        assert!(client.join().unwrap().ok);
        drop(silent);
        drop(server);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_finished_request_makes_the_wake_fd_readable() {
        use std::io::Read;
        let dir = std::env::temp_dir().join(format!("edex-ipc-wake-{}", std::process::id()));
        let path = dir.join("ipc.sock");
        let server = IpcServer::bind(path.clone()).unwrap();
        let mut c = UnixStream::connect(&path).unwrap();
        assert!(server.accept_all().is_empty());
        // Send the request in two pieces after the connection was accepted.
        c.write_all(b"{\"cmd\":").unwrap();
        std::thread::sleep(Duration::from_millis(20));
        c.write_all(b"\"ping\"}\n").unwrap();
        // The fd stays non-blocking (it shares flags with the server's), so poll it.
        let mut b = [0u8; 1];
        let woke = (0..300).any(|_| {
            let r = server.wake_fd().read(&mut b);
            if !matches!(r, Ok(1)) {
                std::thread::sleep(Duration::from_millis(10));
            }
            matches!(r, Ok(1))
        });
        assert!(woke);
        let got: Vec<_> = (0..200)
            .find_map(|_| {
                let v = server.accept_all();
                if v.is_empty() {
                    std::thread::sleep(Duration::from_millis(10));
                    None
                } else {
                    Some(v)
                }
            })
            .unwrap();
        assert_eq!(got[0].request, Request::Ping);
        drop(server);
        let _ = std::fs::remove_dir_all(dir);
    }
}
