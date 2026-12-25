//! Non-blocking IPC server. The event loop accepts connections; each request line is read on a
//! short-lived reader thread, so a client that connects and stays silent never stalls the shell.
//! Finished requests come back over a channel, and a byte on the wake socket (see
//! [`IpcServer::wake_fd`]) tells the event loop to collect them.

use std::{
    io::{BufRead, BufReader, ErrorKind, Read, Write},
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc, Arc,
    },
    time::Duration,
};

use anyhow::{Context, Result};
use tracing::{debug, warn};

use crate::proto::{Request, Response};

/// A parsed request waiting for a reply.
pub struct Pending {
    pub request: Request,
    stream: UnixStream,
}

impl Pending {
    pub fn reply(mut self, response: &Response) {
        let mut line = serde_json::to_string(response).unwrap_or_else(|_| "{\"ok\":false}".into());
        line.push('\n');
        let _ = self.stream.set_nonblocking(false);
        // The reply is written on the shell's event loop: a client that never reads must not
        // freeze the desktop once the reply outgrows the socket buffer.
        let _ = self
            .stream
            .set_write_timeout(Some(std::time::Duration::from_secs(1)));
        let _ = self.stream.write_all(line.as_bytes());
        let _ = self.stream.flush();
    }
}

/// How long a client may take to send its request line.
const READ_DEADLINE: Duration = Duration::from_secs(2);
/// Connections being read at once; more are refused rather than spawning unbounded threads.
const MAX_READERS: usize = 64;

pub struct IpcServer {
    listener: UnixListener,
    path: PathBuf,
    ready_tx: mpsc::Sender<Pending>,
    ready_rx: mpsc::Receiver<Pending>,
    wake_tx: Arc<UnixStream>,
    wake_rx: UnixStream,
    readers: Arc<AtomicUsize>,
}

impl IpcServer {
    /// Bind the socket, replacing a stale one left by a crashed instance.
    pub fn bind(path: PathBuf) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        }
        if path.exists() {
            match UnixStream::connect(&path) {
                Ok(_) => anyhow::bail!(
                    "another edex-de instance is already listening on {}",
                    path.display()
                ),
                Err(_) => {
                    std::fs::remove_file(&path).ok();
                }
            }
        }
        let listener =
            UnixListener::bind(&path).with_context(|| format!("binding {}", path.display()))?;
        listener.set_nonblocking(true)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        let (wake_tx, wake_rx) = UnixStream::pair().context("creating ipc wake socket")?;
        wake_tx.set_nonblocking(true)?;
        wake_rx.set_nonblocking(true)?;
        let (ready_tx, ready_rx) = mpsc::channel();
        debug!(path = %path.display(), "ipc listening");
        Ok(Self {
            listener,
            path,
            ready_tx,
            ready_rx,
            wake_tx: Arc::new(wake_tx),
            wake_rx,
            readers: Arc::new(AtomicUsize::new(0)),
        })
    }

    pub fn listener(&self) -> &UnixListener {
        &self.listener
    }

    /// Becomes readable when a request finished reading; register it with the event loop next
    /// to [`Self::listener`] and call [`Self::accept_all`] on either.
    pub fn wake_fd(&self) -> &UnixStream {
        &self.wake_rx
    }

    /// Accept every waiting connection (its request is read off the event loop) and return the
    /// requests that have arrived completely so far. Never blocks.
    pub fn accept_all(&self) -> Vec<Pending> {
        loop {
            match self.listener.accept() {
                Ok((stream, _)) => self.spawn_reader(stream),
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) => {
                    warn!("ipc accept failed: {e}");
                    break;
                }
            }
        }
        // Clear the wake bytes before collecting, so a request finishing now wakes us again.
        let mut buf = [0u8; 64];
        while matches!((&self.wake_rx).read(&mut buf), Ok(n) if n > 0) {}
        self.ready_rx.try_iter().collect()
    }

    fn spawn_reader(&self, stream: UnixStream) {
        if self.readers.fetch_add(1, Ordering::SeqCst) >= MAX_READERS {
            self.readers.fetch_sub(1, Ordering::SeqCst);
            warn!("ipc: too many connections still sending, dropping one");
            return;
        }
        let tx = self.ready_tx.clone();
        let wake = self.wake_tx.clone();
        let readers = self.readers.clone();
        let spawned = std::thread::Builder::new()
            .name("ipc-read".into())
            .spawn(move || {
                if let Some(p) = read_request(stream) {
                    if tx.send(p).is_ok() {
                        let _ = (&*wake).write(&[1]);
                    }
                }
                readers.fetch_sub(1, Ordering::SeqCst);
            });
        if let Err(e) = spawned {
            self.readers.fetch_sub(1, Ordering::SeqCst);
            warn!("ipc: cannot spawn reader: {e}");
        }
    }
}

fn read_request(stream: UnixStream) -> Option<Pending> {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(READ_DEADLINE));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
    // A request is one short JSON line; cap what a client can make us buffer.
    let mut reader = BufReader::new(stream.try_clone().ok()?.take(1 << 20));
    let mut line = String::new();
    if reader.read_line(&mut line).ok()? == 0 {
        return None;
    }
    match serde_json::from_str::<Request>(line.trim()) {
        Ok(request) => Some(Pending { request, stream }),
        Err(e) => {
            let mut s = stream;
            let _ = s.write_all(
                format!(
                    "{}\n",
                    serde_json::to_string(&Response::err(format!("bad request: {e}"))).unwrap()
                )
                .as_bytes(),
            );
            None
        }
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}
