//! Shell IPC: newline-delimited JSON over a Unix socket in `$XDG_RUNTIME_DIR/edex-de/`.

pub mod client;
pub mod proto;
pub mod server;

pub use client::send;
pub use proto::{Request, Response, Target};
pub use server::{IpcServer, Pending};

use std::path::PathBuf;

/// Path of the IPC socket for this user.
pub fn socket_path() -> PathBuf {
    socket_path_in(std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from))
}

/// An unset, empty or relative `XDG_RUNTIME_DIR` is invalid (XDG basedir spec): fall back to a
/// per-user directory in /tmp instead of a socket relative to whatever the cwd happens to be,
/// which would make the shell and `edex-de ipc` (started from another directory) miss each other.
fn socket_path_in(runtime_dir: Option<PathBuf>) -> PathBuf {
    let base = runtime_dir
        .filter(|d| d.is_absolute())
        .unwrap_or_else(|| std::env::temp_dir().join(format!("edex-de-{}", whoami_uid())));
    base.join("edex-de").join("ipc.sock")
}

fn whoami_uid() -> u32 {
    // SAFETY: getuid has no preconditions.
    unsafe { libc_getuid() }
}

extern "C" {
    #[link_name = "getuid"]
    fn libc_getuid() -> u32;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn socket_path_ignores_an_empty_or_relative_runtime_dir() {
        assert_eq!(
            socket_path_in(Some("/run/user/1000".into())),
            PathBuf::from("/run/user/1000/edex-de/ipc.sock")
        );
        for bad in [None, Some(PathBuf::new()), Some("run".into())] {
            let p = socket_path_in(bad);
            assert!(p.is_absolute(), "{}", p.display());
            assert!(p.starts_with(std::env::temp_dir()));
        }
    }
}
