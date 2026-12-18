//! The root side of the optional Brave theme-colour policy bridge.
//!
//! Users can only write one value: `/var/lib/edex-de/brave-accent` (mode 0666, created by
//! tmpfiles) holds `#rrggbb` or `off`. `edex-brave-policy.path` runs `edex-de brave-policy` as
//! root when it changes; that validates the value and writes exactly
//! `{"BrowserThemeColor": "#rrggbb"}` to `/etc/brave/policies/managed/edex-de.json`, or removes
//! that file for `off`. Nothing else can reach the policy directory. Chromium's policy loader
//! watches the directory, so Brave picks the colour up while running.

use std::{
    io::Read,
    path::{Path, PathBuf},
};

use anyhow::{bail, Context, Result};

pub const ACCENT_FILE: &str = "/var/lib/edex-de/brave-accent";
pub const POLICY_DIR: &str = "/etc/brave/policies/managed";
pub const POLICY_FILE: &str = "edex-de.json";

/// Accept only `#rrggbb` (surrounding whitespace ignored); returns it lowercased.
pub fn validate_accent(s: &str) -> Option<String> {
    let s = s.trim();
    let hex = s.strip_prefix('#')?;
    (hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| format!("#{}", hex.to_ascii_lowercase()))
}

/// What the accent file asks for.
#[derive(Debug, PartialEq, Eq)]
pub enum Request {
    Color(String),
    Off,
}

pub fn parse_request(s: &str) -> Option<Request> {
    let t = s.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("off") {
        return Some(Request::Off);
    }
    validate_accent(t).map(Request::Color)
}

/// The only policy document the bridge ever writes.
pub fn policy_json(accent: &str) -> String {
    serde_json::json!({ "BrowserThemeColor": accent }).to_string() + "\n"
}

/// Read at most 64 bytes of a regular file without following a symlink.
fn read_small(path: &Path) -> Result<String> {
    use std::os::unix::fs::OpenOptionsExt;
    let f = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .with_context(|| format!("opening {}", path.display()))?;
    if !f.metadata()?.is_file() {
        bail!("{} is not a regular file", path.display());
    }
    let mut buf = Vec::new();
    f.take(64).read_to_end(&mut buf)?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// Apply the accent file to the policy directory. Returns what was done.
pub fn apply(accent_file: &Path, policy_dir: &Path) -> Result<String> {
    let raw = read_small(accent_file)?;
    let target: PathBuf = policy_dir.join(POLICY_FILE);
    match parse_request(&raw) {
        Some(Request::Off) => match std::fs::remove_file(&target) {
            Ok(()) => Ok(format!("removed {}", target.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok("nothing to remove".into()),
            Err(e) => Err(e).with_context(|| format!("removing {}", target.display())),
        },
        Some(Request::Color(c)) => {
            let body = policy_json(&c);
            if std::fs::read_to_string(&target).ok().as_deref() == Some(body.as_str()) {
                return Ok(format!("{} already {c}", target.display()));
            }
            std::fs::create_dir_all(policy_dir)?;
            let tmp = policy_dir.join(".edex-de.json.tmp");
            let _ = std::fs::remove_file(&tmp);
            {
                use std::os::unix::fs::OpenOptionsExt;
                let mut f = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o644)
                    .open(&tmp)?;
                std::io::Write::write_all(&mut f, body.as_bytes())?;
            }
            std::fs::rename(&tmp, &target)?;
            Ok(format!("{} = {c}", target.display()))
        }
        None => bail!(
            "ignoring {}: not #rrggbb or off: {:?}",
            accent_file.display(),
            raw.trim()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_accents() {
        assert_eq!(validate_accent("#00D4FF\n"), Some("#00d4ff".into()));
        assert_eq!(validate_accent("  #a1b2c3 "), Some("#a1b2c3".into()));
        for bad in [
            "00d4ff",
            "#00d4f",
            "#00d4ffaa",
            "#00d4fg",
            "#00d4ff\"}",
            "#00d4ff,\"x\":1",
            "",
            "#",
            "#ｆｆｆｆｆｆ",
        ] {
            assert_eq!(validate_accent(bad), None, "{bad:?}");
        }
        assert_eq!(parse_request("off\n"), Some(Request::Off));
        assert_eq!(parse_request(""), Some(Request::Off));
        assert_eq!(parse_request("{\"x\":1}"), None);
    }

    #[test]
    fn writes_only_the_theme_colour() {
        assert_eq!(
            policy_json("#00d4ff"),
            "{\"BrowserThemeColor\":\"#00d4ff\"}\n"
        );
        let v: serde_json::Value = serde_json::from_str(&policy_json("#123456")).unwrap();
        assert_eq!(v.as_object().unwrap().len(), 1);
    }

    #[test]
    fn applies_and_removes_the_policy() {
        let dir = tempfile::tempdir().unwrap();
        let accent = dir.path().join("brave-accent");
        let policies = dir.path().join("policies/managed");
        std::fs::write(&accent, "#FF00AA\n").unwrap();
        apply(&accent, &policies).unwrap();
        let file = policies.join(POLICY_FILE);
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "{\"BrowserThemeColor\":\"#ff00aa\"}\n"
        );
        // Garbage leaves the last good policy in place.
        std::fs::write(&accent, "{\"ExtensionInstallForcelist\":[\"x\"]}").unwrap();
        assert!(apply(&accent, &policies).is_err());
        assert!(std::fs::read_to_string(&file).unwrap().contains("#ff00aa"));
        std::fs::write(&accent, "off").unwrap();
        apply(&accent, &policies).unwrap();
        assert!(!file.exists());
    }

    #[test]
    fn refuses_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real");
        std::fs::write(&real, "#00d4ff").unwrap();
        let link = dir.path().join("brave-accent");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(apply(&link, &dir.path().join("p")).is_err());
    }
}
