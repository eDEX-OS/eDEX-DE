//! `edex-link`: command line for the eDEX Link daemon (also used by Hyprland binds).
//!
//!   edex-link status | pair [--ttl SECONDS] | confirm | reject | unpair | ring | clip <text> | events
//!   edex-link stop-ring                (stop "find my laptop" ringing on this laptop)
//!   edex-link send <type> '<json body>'

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;

use serde_json::{json, Value};

fn socket() -> String {
    std::env::var("EDEX_LINK_SOCKET").unwrap_or_else(|_| {
        format!(
            "{}/edex-link.sock",
            std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".into())
        )
    })
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let req = match args.first().map(String::as_str) {
        Some("status") | None => json!({"cmd": "status"}),
        Some("pair") => match (
            args.get(1).map(String::as_str),
            args.get(2).and_then(|s| s.parse::<u64>().ok()),
        ) {
            (Some("--ttl"), Some(ttl)) => json!({"cmd": "pair.start", "ttl_s": ttl}),
            _ => json!({"cmd": "pair.start"}),
        },
        Some("confirm") => json!({"cmd": "pair.confirm"}),
        Some("reject") => json!({"cmd": "pair.reject"}),
        Some("unpair") => json!({"cmd": "unpair"}),
        Some("ring") => {
            json!({"cmd": "send", "t": "find.ring", "b": {"on": args.get(1).map(|s| s != "off").unwrap_or(true)}})
        }
        Some("clip") => {
            let text = args[1..].join(" ");
            json!({"cmd": "send", "t": "clip.set", "b": {"text": text, "time": now_ms()}})
        }
        Some("events") => json!({"cmd": "subscribe"}),
        Some("stop-ring") => json!({"cmd": "find.stop"}),
        Some("send-file") if args.len() >= 2 => {
            let p = std::fs::canonicalize(&args[1])?;
            json!({"cmd": "file.send", "path": p})
        }
        Some("send") if args.len() >= 2 => {
            let body: Value = args
                .get(2)
                .map(|b| serde_json::from_str(b))
                .transpose()?
                .unwrap_or_else(|| json!({}));
            json!({"cmd": "send", "t": args[1], "b": body})
        }
        Some(other) => anyhow::bail!("unknown command {other}"),
    };
    let mut s = UnixStream::connect(socket())?;
    writeln!(s, "{req}")?;
    let rd = BufReader::new(s.try_clone()?);
    for line in rd.lines() {
        let line = line?;
        println!("{line}");
        if req["cmd"] != "subscribe" {
            break;
        }
    }
    Ok(())
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
