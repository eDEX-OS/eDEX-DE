//! Token storage against a real Secret Service, hermetically: a private `dbus-daemon` (no service
//! activation, so the user's own keyring is never started or touched) with a throwaway
//! `gnome-keyring-daemon` unlocked with a test password. Skipped when either binary is missing.

use std::io::Write;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use aetheris_client::secret;

struct Kill(Vec<Child>);

impl Drop for Kill {
    fn drop(&mut self) {
        for c in &mut self.0 {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

fn have(bin: &str) -> bool {
    Command::new(bin)
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok()
}

#[test]
fn store_load_replace_delete() {
    if !have("dbus-daemon") || !have("gnome-keyring-daemon") {
        eprintln!("skipped: dbus-daemon or gnome-keyring-daemon not available");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let run = d.join("run");
    let home = d.join("home");
    std::fs::create_dir_all(&run).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let socket = d.join("bus");
    let address = format!("unix:path={}", socket.display());
    let conf = d.join("bus.conf");
    std::fs::write(
        &conf,
        format!(
            r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>session</type><listen>{address}</listen><auth>EXTERNAL</auth>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy>
</busconfig>"#
        ),
    )
    .unwrap();

    let mut guard = Kill(Vec::new());
    let Ok(bus) = Command::new("dbus-daemon")
        .arg(format!("--config-file={}", conf.display()))
        .arg("--nofork")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        eprintln!("skipped: dbus-daemon did not start");
        return;
    };
    guard.0.push(bus);
    let t = Instant::now();
    while !socket.exists() && t.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(20));
    }

    let Ok(mut keyring) = Command::new("gnome-keyring-daemon")
        .args(["--foreground", "--components=secrets", "--unlock"])
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("DBUS_SESSION_BUS_ADDRESS", &address)
        .env("HOME", &home)
        .env("XDG_DATA_HOME", home.join("data"))
        .env("XDG_RUNTIME_DIR", &run)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        eprintln!("skipped: gnome-keyring-daemon did not start");
        return;
    };
    {
        let mut stdin = keyring.stdin.take().unwrap();
        let _ = stdin.write_all(b"test-password");
    }
    guard.0.push(keyring);

    let Ok(conn) =
        zbus::blocking::connection::Builder::address(address.as_str()).and_then(|b| b.build())
    else {
        eprintln!("skipped: private bus not reachable");
        return;
    };
    let dbus = zbus::blocking::fdo::DBusProxy::new(&conn).unwrap();
    let name = zbus::names::BusName::try_from("org.freedesktop.secrets").unwrap();
    let t = Instant::now();
    while !dbus.name_has_owner(name.clone()).unwrap_or(false) {
        if t.elapsed() > Duration::from_secs(5) {
            eprintln!("skipped: the test keyring did not appear on the bus");
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }

    let url = "https://aetheris.example.com";
    let other = "https://other.example.com";
    assert_eq!(secret::load_on(&conn, url).unwrap(), None);
    secret::store_on(&conn, url, "adv_one").unwrap();
    secret::store_on(&conn, other, "adv_other").unwrap();
    assert_eq!(
        secret::load_on(&conn, url).unwrap().as_deref(),
        Some("adv_one")
    );
    // Replacing keeps one item per URL.
    secret::store_on(&conn, url, "adv_two").unwrap();
    assert_eq!(
        secret::load_on(&conn, url).unwrap().as_deref(),
        Some("adv_two")
    );
    secret::delete_on(&conn, url).unwrap();
    assert_eq!(secret::load_on(&conn, url).unwrap(), None);
    assert_eq!(
        secret::load_on(&conn, other).unwrap().as_deref(),
        Some("adv_other")
    );
    // Deleting nothing is fine.
    secret::delete_on(&conn, url).unwrap();
}
