//! Local user accounts (accountsservice with passwd fallback).

use anyhow::Result;

use crate::runner::CommandRunner;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct UserInfo {
    pub name: String,
    pub real_name: String,
    pub uid: u32,
    pub admin: bool,
    pub locked: bool,
    pub shell: String,
    pub home: String,
}

/// Groups whose members may administer the machine: `wheel` (Arch, Fedora) and `sudo`
/// (Debian, Ubuntu).
const ADMIN_GROUPS: [&str; 2] = ["wheel", "sudo"];

/// Members of the admin groups in an /etc/group text.
fn admin_members(group: &str) -> Vec<String> {
    group
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            (f.len() >= 4 && ADMIN_GROUPS.contains(&f[0])).then(|| f[3])
        })
        .flat_map(|m| m.split(',').map(str::trim).filter(|s| !s.is_empty()))
        .map(str::to_string)
        .collect()
}

pub fn query(r: &dyn CommandRunner) -> Vec<UserInfo> {
    let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    let admins = admin_members(&std::fs::read_to_string("/etc/group").unwrap_or_default());
    let mut users: Vec<UserInfo> = passwd
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            if f.len() < 7 {
                return None;
            }
            let uid: u32 = f[2].parse().ok()?;
            if !(1000..60000).contains(&uid) || f[6].ends_with("nologin") || f[6].ends_with("false")
            {
                return None;
            }
            Some(UserInfo {
                name: f[0].into(),
                real_name: f[4].split(',').next().unwrap_or("").into(),
                uid,
                admin: admins.iter().any(|w| w == f[0]),
                locked: false,
                shell: f[6].into(),
                home: f[5].into(),
            })
        })
        .collect();
    for u in &mut users {
        if let Ok(out) = r.run("passwd", &["-S", &u.name]) {
            if out.ok() {
                // "name L 2024-01-01 0 99999 7 -1" → L = locked, P = usable
                u.locked = out.stdout.split_whitespace().nth(1) == Some("L");
            }
        }
    }
    users
}

pub fn set_real_name(r: &dyn CommandRunner, user: &str, name: &str) -> Result<()> {
    r.run_ok("pkexec", &["chfn", "-f", name, user]).map(|_| ())
}

pub fn set_locked(r: &dyn CommandRunner, user: &str, locked: bool) -> Result<()> {
    r.run_ok(
        "pkexec",
        &["passwd", if locked { "-l" } else { "-u" }, user],
    )
    .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::admin_members;

    #[test]
    fn admins_from_wheel_and_sudo() {
        let arch = "root:x:0:root\nwheel:x:998:alice,bob\nusers:x:984:carol\n";
        assert_eq!(admin_members(arch), ["alice", "bob"]);
        let debian = "root:x:0:\nsudo:x:27:dave\nusers:x:100:erin\n";
        assert_eq!(admin_members(debian), ["dave"]);
        let both = "wheel:x:10:\nsudo:x:27:frank\n";
        assert_eq!(admin_members(both), ["frank"]);
        // A group merely starting with the name ("wheelers") is not an admin group.
        assert!(admin_members("wheelers:x:1:gina\nsudoers:x:2:hal\n").is_empty());
        assert!(admin_members("").is_empty());
    }
}
