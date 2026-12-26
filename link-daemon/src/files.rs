//! File transfer (PROTOCOL.md §9.6): resumable both ways, identified by SHA-256.
//!
//! - **Incoming**: `file.offer` → `file.accept {offset}` (bytes already held in a `.part` file with
//!   the same name, size and hash) → binary chunks written in order → `file.progress` every MiB →
//!   SHA-256 check → rename into the download folder → `file.done`.
//! - **Outgoing**: `file.offer` with the hash → on `file.accept`, a sender task streams chunks
//!   from the offset, at most [`WINDOW`] ahead of the receiver's `file.progress`, over the link the
//!   manager gives it; after a link switch it restarts from the last acknowledged byte.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use tokio::sync::{mpsc, watch};

use link_proto::frame::Frame;
use link_proto::{ChunkHeader, FileAccept, FileDone, FileOffer, FileProgress, FileReject, Message};

use crate::LinkOut;

/// How far a sender may run ahead of the receiver's acknowledged bytes.
pub const WINDOW: u64 = 8 * 1024 * 1024;
/// The window on the relay: everything in flight there sits in the relay's and the phone's
/// WebSocket buffers ahead of control messages, at a fraction of LAN speed. Two `file.progress`
/// intervals, so the sender still never waits for each acknowledgement.
pub const RELAY_WINDOW: u64 = 2 * 1024 * 1024;

/// Where a file's chunks go: the link's queue, the chunk size and the send window.
pub type Lane = (mpsc::Sender<LinkOut>, usize, u64);
/// `file.progress` at least this often.
const PROGRESS_EVERY: u64 = 1024 * 1024;

pub fn download_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    let dl = std::process::Command::new("xdg-user-dir")
        .arg("DOWNLOAD")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        // XDG_DOWNLOAD_DIR set to $HOME (xdg-user-dir prints it with a trailing slash) means
        // "no download folder": use ~/Downloads.
        .filter(|s| !s.is_empty() && s.trim_end_matches('/') != home.trim_end_matches('/'))
        .unwrap_or_else(|| format!("{home}/Downloads"));
    PathBuf::from(dl).join("eDEX Link")
}

/// A file name safe to create: no path parts, no leading dots, not empty.
pub fn safe_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = base.chars().filter(|c| !c.is_control()).collect();
    let cleaned = cleaned.trim().trim_start_matches('.').to_string();
    if cleaned.is_empty() {
        return "file".into();
    }
    // Linux file names are at most 255 *bytes*, and the `.part` name adds up to ~45: cap the
    // name by bytes (not chars, or a long CJK/emoji name could not be created), keeping a short
    // extension.
    const MAX: usize = 200;
    if cleaned.len() <= MAX {
        return cleaned;
    }
    let ext = match cleaned.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && e.len() <= 16 => &cleaned[cleaned.len() - e.len() - 1..],
        _ => "",
    };
    let mut cut = MAX - ext.len();
    while !cleaned.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}{ext}", cleaned[..cut].trim_end())
}

pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(link_proto::hex(&h.finalize()))
}

struct Incoming {
    offer: FileOffer,
    part: PathBuf,
    file: std::fs::File,
    received: u64,
    last_progress: u64,
}

/// Outgoing transfer state shared with its sender task.
struct Outgoing {
    path: PathBuf,
    size: u64,
    /// The receiver's acknowledged bytes; `None` until `file.accept`.
    acked: watch::Sender<Option<u64>>,
    /// The link to send chunks on (changes on a switch: the task restarts from `acked`).
    link: watch::Sender<Option<Lane>>,
    task: Option<tokio::task::JoinHandle<()>>,
}

/// What a transfer step produced for the manager.
pub enum Out {
    /// Reliable messages to send to the phone.
    Send(Message),
    /// A user-facing event.
    Event(serde_json::Value),
}

#[derive(Default)]
pub struct Files {
    dir: Option<PathBuf>,
    incoming: HashMap<String, Incoming>,
    outgoing: HashMap<String, Outgoing>,
    /// Files we asked the phone for (`file.get`, e.g. text attachments): xfer_id → the exact
    /// destination. They land there (not in Downloads) and end with `file.fetched`.
    expected: HashMap<String, PathBuf>,
}

impl Files {
    pub fn with_dir(dir: PathBuf) -> Files {
        Files {
            dir: Some(dir),
            ..Default::default()
        }
    }

    fn dir(&self) -> PathBuf {
        self.dir.clone().unwrap_or_else(download_dir)
    }

    /// The phone will offer `xfer_id` (we sent `file.get`); store it at `dest`.
    pub fn expect(&mut self, xfer_id: &str, dest: PathBuf) {
        self.expected.insert(xfer_id.to_string(), dest);
    }

    /// Where an offer goes: its folder and the final file name.
    fn target(&self, o: &FileOffer) -> (PathBuf, String) {
        match self.expected.get(&o.xfer_id) {
            Some(dest) => (
                dest.parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| self.dir()),
                dest.file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| safe_name(&o.name)),
            ),
            None => (self.dir(), safe_name(&o.name)),
        }
    }

    /// `file.offer` from the phone.
    pub fn on_offer(&mut self, o: FileOffer) -> Vec<Out> {
        let reject = |reason: &str| {
            vec![Out::Send(Message::FileReject(FileReject {
                xfer_id: o.xfer_id.clone(),
                reason: reason.into(),
            }))]
        };
        let (dir, name) = self.target(&o);
        if std::fs::create_dir_all(&dir).is_err() {
            return reject("space");
        }
        // The .part file carries name, size and hash, so a re-offer of the same content resumes.
        // `sha256` comes from the phone: only its hex digits may reach the path (no `/` or `..`).
        let tag: String = o
            .sha256
            .chars()
            .filter(char::is_ascii_hexdigit)
            .take(16)
            .collect();
        let part = dir.join(format!(".{name}.{}.{tag}.part", o.size));
        let file = match std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&part)
        {
            Ok(f) => f,
            Err(_) => return reject("space"),
        };
        let held = file.metadata().map(|m| m.len()).unwrap_or(0).min(o.size);
        let _ = file.set_len(held);
        let offset = held;
        let xfer = o.xfer_id.clone();
        let mut out = vec![
            Out::Event(
                serde_json::json!({"event": "file.incoming", "xfer_id": xfer, "name": name, "size": o.size, "offset": offset}),
            ),
            Out::Send(Message::FileAccept(FileAccept {
                xfer_id: xfer.clone(),
                offset,
            })),
        ];
        let done_now = offset == o.size;
        self.incoming.insert(
            xfer.clone(),
            Incoming {
                offer: o,
                part,
                file,
                received: offset,
                last_progress: offset,
            },
        );
        if done_now {
            out.extend(self.finish(&xfer));
        }
        out
    }

    /// A binary chunk frame.
    pub fn on_chunk(&mut self, header: &serde_json::Value, data: &[u8]) -> Vec<Out> {
        let Ok(h) = serde_json::from_value::<ChunkHeader>(header.clone()) else {
            return vec![];
        };
        let Some(t) = self.incoming.get_mut(&h.xfer_id) else {
            return vec![];
        };
        // Only contiguous data counts: an early chunk is resent later and one wholly held is
        // stale. A chunk overlapping the end of what is held is used from `received` on: after a
        // link switch the sender resumes from the last `file.progress` with that link's chunk
        // size, so its chunk edges need not line up with ours (else the transfer would stall).
        let end = h.offset.saturating_add(data.len() as u64);
        if h.offset > t.received || end <= t.received || end > t.offer.size {
            return vec![];
        }
        let data = &data[(t.received - h.offset) as usize..];
        if t.file
            .seek(SeekFrom::Start(t.received))
            .and_then(|_| t.file.write_all(data))
            .is_err()
        {
            let x = h.xfer_id.clone();
            self.incoming.remove(&x);
            return vec![Out::Send(Message::FileDone(FileDone {
                xfer_id: x,
                ok: false,
                error: Some("write".into()),
            }))];
        }
        t.received += data.len() as u64;
        let mut out = Vec::new();
        if t.received - t.last_progress >= PROGRESS_EVERY || t.received == t.offer.size {
            t.last_progress = t.received;
            out.push(Out::Send(Message::FileProgress(FileProgress {
                xfer_id: h.xfer_id.clone(),
                received: t.received,
            })));
            out.push(Out::Event(serde_json::json!({"event": "file.receiving",
                "xfer_id": h.xfer_id, "received": t.received, "size": t.offer.size})));
        }
        if t.received == t.offer.size {
            out.extend(self.finish(&h.xfer_id));
        }
        out
    }

    fn finish(&mut self, xfer: &str) -> Vec<Out> {
        let Some(t) = self.incoming.remove(xfer) else {
            return vec![];
        };
        let _ = t.file.sync_all();
        drop(t.file);
        let ok = sha256_file(&t.part).ok().as_deref() == Some(t.offer.sha256.as_str());
        let expected = self.expected.remove(xfer);
        if !ok {
            let _ = std::fs::remove_file(&t.part);
            return vec![
                Out::Send(Message::FileDone(FileDone {
                    xfer_id: xfer.into(),
                    ok: false,
                    error: Some("sha256".into()),
                })),
                Out::Event(
                    serde_json::json!({"event": "file.failed", "xfer_id": xfer, "error": "sha256"}),
                ),
            ];
        }
        if let Some(dest) = expected {
            let _ = std::fs::rename(&t.part, &dest);
            return vec![
                Out::Send(Message::FileDone(FileDone {
                    xfer_id: xfer.into(),
                    ok: true,
                    error: None,
                })),
                Out::Event(
                    serde_json::json!({"event": "file.fetched", "xfer_id": xfer, "path": dest, "size": t.offer.size}),
                ),
            ];
        }
        let name = safe_name(&t.offer.name);
        let mut dest = self.dir().join(&name);
        let mut n = 1;
        while dest.exists() {
            let (stem, ext) = match name.rsplit_once('.') {
                Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
                _ => (name.clone(), String::new()),
            };
            dest = self.dir().join(format!("{stem} ({n}){ext}"));
            n += 1;
        }
        if let Err(e) = std::fs::rename(&t.part, &dest) {
            // Keep the verified .part (a re-offer completes from it) and say it failed.
            return vec![
                Out::Send(Message::FileDone(FileDone {
                    xfer_id: xfer.into(),
                    ok: false,
                    error: Some("write".into()),
                })),
                Out::Event(
                    serde_json::json!({"event": "file.failed", "xfer_id": xfer, "error": e.to_string()}),
                ),
            ];
        }
        vec![
            Out::Send(Message::FileDone(FileDone {
                xfer_id: xfer.into(),
                ok: true,
                error: None,
            })),
            Out::Event(
                serde_json::json!({"event": "file.received", "xfer_id": xfer, "path": dest, "size": t.offer.size}),
            ),
        ]
    }

    /// Start sending `path`: the offer to send (hashing happens here, call it off the hot path
    /// for big files).
    pub fn offer(&mut self, path: &Path) -> std::io::Result<Message> {
        let meta = std::fs::metadata(path)?;
        if !meta.is_file() {
            return Err(std::io::Error::other("not a file"));
        }
        let sha = sha256_file(path)?;
        let xfer = crate::store::random_hex(16);
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis() as i64);
        let (acked, _) = watch::channel(None);
        let (link, _) = watch::channel(None);
        self.outgoing.insert(
            xfer.clone(),
            Outgoing {
                path: path.into(),
                size: meta.len(),
                acked,
                link,
                task: None,
            },
        );
        Ok(Message::FileOffer(FileOffer {
            xfer_id: xfer,
            name: path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "file".into()),
            size: meta.len(),
            mime: String::new(),
            sha256: sha,
            mtime,
        }))
    }

    /// Every outgoing transfer that was accepted: `(xfer_id, size, started)`, `started` once the
    /// receiver confirmed some bytes.
    pub fn outgoing(&self) -> Vec<(String, u64, bool)> {
        self.outgoing
            .iter()
            .filter_map(|(x, o)| {
                let acked = (*o.acked.borrow())?;
                Some((x.clone(), o.size, acked > 0))
            })
            .collect()
    }

    /// The link `xfer`'s chunks go on now, with its chunk size (`None`: the sender pauses). An
    /// unchanged link doesn't disturb the sender; a new one restarts it from the acknowledged
    /// offset.
    pub fn set_link_for(&mut self, xfer: &str, link: Option<Lane>) {
        if let Some(o) = self.outgoing.get(xfer) {
            o.link.send_if_modified(|cur| {
                let same = match (&*cur, &link) {
                    (Some((a, n, w)), Some((b, m, v))) => a.same_channel(b) && n == m && w == v,
                    (None, None) => true,
                    _ => false,
                };
                if !same {
                    *cur = link;
                }
                !same
            });
        }
    }

    /// The same link for every outgoing transfer.
    pub fn set_all_links(&mut self, link: Option<Lane>) {
        let ids: Vec<String> = self.outgoing.keys().cloned().collect();
        for x in ids {
            self.set_link_for(&x, link.clone());
        }
    }

    /// Bulk data is moving (or waiting to): a transfer is in progress either way.
    pub fn active(&self) -> bool {
        !self.incoming.is_empty() || self.outgoing.values().any(|o| o.task.is_some())
    }

    /// `file.accept`: start the sender (on no link until the manager picks one).
    pub fn on_accept(&mut self, a: FileAccept) -> Vec<Out> {
        let Some(o) = self.outgoing.get_mut(&a.xfer_id) else {
            return vec![];
        };
        o.acked.send_replace(Some(a.offset));
        if o.task.is_none() {
            o.task = Some(tokio::spawn(sender(
                a.xfer_id.clone(),
                o.path.clone(),
                o.size,
                o.acked.subscribe(),
                o.link.subscribe(),
            )));
        }
        vec![Out::Event(
            serde_json::json!({"event": "file.sending", "xfer_id": a.xfer_id, "offset": a.offset, "size": o.size,
                "name": o.path.file_name().map(|n| n.to_string_lossy().to_string())}),
        )]
    }

    pub fn on_progress(&mut self, p: FileProgress) -> Vec<Out> {
        if let Some(o) = self.outgoing.get(&p.xfer_id) {
            o.acked.send_replace(Some(p.received));
            return vec![Out::Event(
                serde_json::json!({"event": "file.progress", "xfer_id": p.xfer_id, "received": p.received, "size": o.size}),
            )];
        }
        vec![]
    }

    pub fn on_done(&mut self, d: FileDone) -> Vec<Out> {
        self.end_outgoing(&d.xfer_id);
        vec![Out::Event(
            serde_json::json!({"event": if d.ok { "file.sent" } else { "file.failed" }, "xfer_id": d.xfer_id, "error": d.error}),
        )]
    }

    pub fn on_reject(&mut self, r: FileReject) -> Vec<Out> {
        self.end_outgoing(&r.xfer_id);
        vec![Out::Event(
            serde_json::json!({"event": "file.rejected", "xfer_id": r.xfer_id, "reason": r.reason}),
        )]
    }

    pub fn on_cancel(&mut self, xfer: &str) -> Vec<Out> {
        self.end_outgoing(xfer);
        self.expected.remove(xfer);
        if let Some(t) = self.incoming.remove(xfer) {
            drop(t.file);
            // The .part stays: a later offer of the same file resumes from it.
        }
        vec![Out::Event(
            serde_json::json!({"event": "file.cancelled", "xfer_id": xfer}),
        )]
    }

    fn end_outgoing(&mut self, xfer: &str) {
        if let Some(o) = self.outgoing.remove(xfer) {
            if let Some(t) = o.task {
                t.abort();
            }
        }
    }
}

/// Stream `path` from the acknowledged offset over the current link, within its window; restart
/// from the acknowledged offset whenever the link changes.
async fn sender(
    xfer: String,
    path: PathBuf,
    size: u64,
    mut acked: watch::Receiver<Option<u64>>,
    mut link: watch::Receiver<Option<Lane>>,
) {
    let Ok(mut file) = std::fs::File::open(&path) else {
        return;
    };
    let mut next = acked.borrow().unwrap_or(0);
    let mut current: Option<Lane> = None;
    loop {
        // Always follow the manager's current link; on a change, resend from what the receiver
        // confirmed (waiting on `changed()` marks a change seen, so compare the channel itself).
        let latest = link.borrow_and_update().clone();
        let same = match (&latest, &current) {
            (Some((a, ..)), Some((b, ..))) => a.same_channel(b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            current = latest;
            next = acked.borrow().unwrap_or(0);
        }
        let confirmed = acked.borrow().unwrap_or(0);
        if confirmed >= size {
            return;
        }
        let Some((tx, chunk, window)) = current.clone() else {
            if link.changed().await.is_err() {
                return;
            }
            continue;
        };
        if next >= size || next >= confirmed + window {
            // Wait for progress (or a link change).
            tokio::select! {
                r = acked.changed() => if r.is_err() { return },
                r = link.changed() => if r.is_err() { return },
            }
            continue;
        }
        let len = (chunk as u64).min(size - next) as usize;
        let mut buf = vec![0u8; len];
        if file
            .seek(SeekFrom::Start(next))
            .and_then(|_| file.read_exact(&mut buf))
            .is_err()
        {
            return;
        }
        let header = serde_json::json!({"xfer_id": xfer, "offset": next});
        if tx
            .send(LinkOut::Frame(Frame::Binary { header, data: buf }))
            .await
            .is_err()
        {
            // The link went away: wait for the manager to give another one.
            if link.changed().await.is_err() {
                return;
            }
            continue;
        }
        next += len as u64;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_made_safe() {
        assert_eq!(safe_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_name(".bashrc"), "bashrc");
        assert_eq!(safe_name(""), "file");
        assert_eq!(safe_name("C:\\x\\photo.jpg"), "photo.jpg");
        assert_eq!(safe_name(".."), "file");
        // Long multi-byte names fit a Linux file name (255 bytes) with the .part decoration.
        let long = format!("{}.jpg", "写真".repeat(100));
        let s = safe_name(&long);
        assert!(
            s.len() <= 200 && s.ends_with(".jpg") && s.starts_with("写真"),
            "{s}"
        );
    }

    fn offer_of(xfer: &str, name: &str, data: &[u8], sha: &str) -> FileOffer {
        FileOffer {
            xfer_id: xfer.into(),
            name: name.into(),
            size: data.len() as u64,
            mime: String::new(),
            sha256: sha.into(),
            mtime: 0,
        }
    }

    #[test]
    fn hostile_hash_and_long_names_stay_in_the_folder() {
        let d = tempfile::tempdir().unwrap();
        let out = d.path().join("out");
        let mut f = Files::with_dir(out.clone());
        // A `sha256` with path parts must not place the .part outside the download folder.
        let r = f.on_offer(offer_of("x", "a", b"hi", "/../../../../evil"));
        assert!(r
            .iter()
            .any(|o| matches!(o, Out::Send(Message::FileAccept(_)))));
        assert_eq!(f.incoming["x"].part.parent(), Some(out.as_path()));
        // A long CJK name is accepted and lands under a shortened name.
        let data = b"hello".to_vec();
        let src = d.path().join("s");
        std::fs::write(&src, &data).unwrap();
        let sha = sha256_file(&src).unwrap();
        let name = format!("{}.txt", "長".repeat(120));
        let r = f.on_offer(offer_of("y", &name, &data, &sha));
        assert!(r
            .iter()
            .any(|o| matches!(o, Out::Send(Message::FileAccept(_)))));
        let r = f.on_chunk(&serde_json::json!({"xfer_id":"y","offset":0}), &data);
        assert!(r
            .iter()
            .any(|o| matches!(o, Out::Send(Message::FileDone(d)) if d.ok)));
        assert_eq!(std::fs::read(out.join(safe_name(&name))).unwrap(), data);
    }

    #[test]
    fn resume_with_a_different_chunk_size_completes() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("src.bin");
        let data: Vec<u8> = (0..1_000_000u32).map(|i| (i * 13) as u8).collect();
        std::fs::write(&src, &data).unwrap();
        let sha = sha256_file(&src).unwrap();
        let mut f = Files::with_dir(d.path().join("out"));
        f.on_offer(offer_of("x", "b.bin", &data, &sha));
        // 3 x 16 KiB on Bluetooth, but the sender last heard `received` = 16 KiB...
        let bt = 16 * 1024;
        for off in (0..3 * bt).step_by(bt) {
            f.on_chunk(
                &serde_json::json!({"xfer_id":"x","offset":off}),
                &data[off..off + bt],
            );
        }
        // ...so after a switch to LAN it resumes from there in 256 KiB chunks.
        let mut done = false;
        let mut off = bt;
        while off < data.len() {
            let end = (off + 256 * 1024).min(data.len());
            for o in f.on_chunk(
                &serde_json::json!({"xfer_id":"x","offset":off}),
                &data[off..end],
            ) {
                if let Out::Send(Message::FileDone(d)) = o {
                    assert!(d.ok);
                    done = true;
                }
            }
            off = end;
        }
        assert!(done);
        assert_eq!(std::fs::read(d.path().join("out/b.bin")).unwrap(), data);
    }

    #[tokio::test]
    async fn receive_resume_and_verify() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("src.bin");
        let data: Vec<u8> = (0..3_000_000u32).map(|i| (i * 7) as u8).collect();
        std::fs::write(&src, &data).unwrap();
        let sha = sha256_file(&src).unwrap();
        let out = d.path().join("out");
        let mut f = Files::with_dir(out.clone());
        let offer = FileOffer {
            xfer_id: "x1".into(),
            name: "photo.bin".into(),
            size: data.len() as u64,
            mime: String::new(),
            sha256: sha.clone(),
            mtime: 0,
        };
        let r = f.on_offer(offer.clone());
        assert!(r
            .iter()
            .any(|o| matches!(o, Out::Send(Message::FileAccept(a)) if a.offset == 0)));
        // Half, then the link drops (the transfer is forgotten), then a re-offer resumes.
        for off in (0..1_500_000).step_by(100_000) {
            f.on_chunk(
                &serde_json::json!({"xfer_id":"x1","offset":off}),
                &data[off..off + 100_000],
            );
        }
        f.on_cancel("x1");
        let mut f = Files::with_dir(out.clone());
        let r = f.on_offer(FileOffer {
            xfer_id: "x2".into(),
            ..offer
        });
        let resume = r
            .iter()
            .find_map(|o| match o {
                Out::Send(Message::FileAccept(a)) => Some(a.offset),
                _ => None,
            })
            .unwrap();
        assert_eq!(resume, 1_500_000);
        // A stale chunk is ignored; the rest completes and verifies.
        assert!(f
            .on_chunk(
                &serde_json::json!({"xfer_id":"x2","offset":0}),
                &data[..100]
            )
            .is_empty());
        let mut done = false;
        for off in (1_500_000..3_000_000).step_by(100_000) {
            for o in f.on_chunk(
                &serde_json::json!({"xfer_id":"x2","offset":off}),
                &data[off..off + 100_000],
            ) {
                if let Out::Send(Message::FileDone(d)) = o {
                    assert!(d.ok);
                    done = true;
                }
            }
        }
        assert!(done);
        assert_eq!(std::fs::read(out.join("photo.bin")).unwrap(), data);
    }
}
