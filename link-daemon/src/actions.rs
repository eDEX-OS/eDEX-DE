//! What the laptop does by itself when the phone asks (it works without the shell running):
//! the phone's clipboard onto the Wayland clipboard, and "find my laptop" ringing.

use std::io::Write;
use std::process::{Command, Stdio};
use std::time::Duration;

use tokio::sync::watch;
use tracing::{info, warn};

const RING_SOUND: &str = "/usr/share/sounds/freedesktop/stereo/phone-incoming-call.oga";
/// Ringing stops by itself after this long.
pub const RING_MAX: Duration = Duration::from_secs(30);

/// Put `text` on the Wayland clipboard (`wl-copy`, from the eDEX dependencies).
pub fn set_clipboard(text: &str) {
    match Command::new("wl-copy")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(mut child) => {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(text.as_bytes());
            }
            // wl-copy forks to serve the selection; reap the parent without blocking.
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            info!(
                chars = text.chars().count(),
                "phone clipboard set on the laptop"
            );
        }
        Err(e) => warn!("wl-copy: {e}"),
    }
}

/// The ringer: `set(true)` rings until `set(false)` or [`RING_MAX`].
pub struct Ringer {
    on: watch::Sender<bool>,
}

impl Default for Ringer {
    fn default() -> Self {
        let (on, rx) = watch::channel(false);
        tokio::spawn(ring_loop(rx));
        Ringer { on }
    }
}

impl Ringer {
    pub fn set(&self, on: bool) {
        self.on.send_replace(on);
    }

    pub fn ringing(&self) -> bool {
        *self.on.borrow()
    }
}

async fn ring_loop(mut on: watch::Receiver<bool>) {
    loop {
        if !*on.borrow_and_update() {
            if on.changed().await.is_err() {
                return;
            }
            continue;
        }
        info!("find my laptop: ringing");
        let started = tokio::time::Instant::now();
        while *on.borrow() && started.elapsed() < RING_MAX {
            let mut child = match tokio::process::Command::new("paplay")
                .arg(RING_SOUND)
                .kill_on_drop(true)
                .spawn()
            {
                Ok(c) => c,
                Err(e) => {
                    warn!("paplay: {e}");
                    break;
                }
            };
            tokio::select! {
                _ = child.wait() => {}
                _ = on.changed() => { let _ = child.kill().await; }
            }
        }
        if *on.borrow() {
            // Timed out: back to quiet.
            info!("find my laptop: stopped after {} s", RING_MAX.as_secs());
        } else {
            info!("find my laptop: stopped by the phone");
        }
        let _ = on.borrow_and_update();
        // Wait for the next request (a timed-out ring needs a new `on`).
        loop {
            if on.changed().await.is_err() {
                return;
            }
            if *on.borrow() {
                break;
            }
        }
    }
}
