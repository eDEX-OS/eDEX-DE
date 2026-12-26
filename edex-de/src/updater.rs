//! Updates: compare the installed eDEX-DE with the latest AUR release, install it through the
//! AUR helper in a terminal tab, and offer (never force) a restart afterwards.

use std::time::{Duration, Instant};

use platform::Platform;

use crate::{app::App, events::AppEvent};

/// How often automatic checks run.
const CHECK_EVERY: Duration = Duration::from_secs(6 * 3600);
/// How soon a failed automatic check is retried (the first one at login often runs before the
/// network is up).
const RETRY_AFTER_ERROR: Duration = Duration::from_secs(10 * 60);
const AUR_INFO: &str = "https://aur.archlinux.org/rpc/v5/info?arg[]=edex-de";

#[derive(Debug, Default)]
pub struct Updates {
    /// The newest version on the AUR (`4.7.4`, without the pkgrel), once known.
    pub latest: Option<String>,
    pub checking: bool,
    pub last_check: Option<Instant>,
    pub error: Option<String>,
    /// A newer version was installed while this eDEX keeps running (restart to use it).
    pub installed: Option<String>,
    /// The version the owner was last told about (one notice per version).
    notified: Option<String>,
}

/// Result of a background check.
#[derive(Debug)]
pub enum UpdateEvent {
    Checked(Result<String, String>),
}

pub fn running() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Whether version `a` is newer than `b` (dotted numbers; anything unparsable compares as 0;
/// missing trailing parts count as 0, so `4.15` and `4.15.0` are the same version).
pub fn newer(a: &str, b: &str) -> bool {
    let parse = |v: &str| -> Vec<u64> {
        let mut n: Vec<u64> = v
            .split(['.', '-'])
            .map(|p| p.trim().parse().unwrap_or(0))
            .collect();
        while n.last() == Some(&0) {
            n.pop();
        }
        n
    };
    parse(a) > parse(b)
}

/// The AUR helper that can install the update, if any.
pub fn helper() -> Option<&'static str> {
    ["paru", "yay"]
        .into_iter()
        .find(|h| launcher::desktop::executable_exists(h))
}

/// Start a check in the background.
pub fn check(app: &mut App) {
    if app.updates.checking {
        return;
    }
    app.updates.checking = true;
    app.updates.error = None;
    let tx = app.tx.clone();
    std::thread::spawn(move || {
        let res = fetch_latest();
        if let Ok(t) = tx.lock() {
            let _ = t.send(AppEvent::Update(UpdateEvent::Checked(res)));
        }
    });
}

fn fetch_latest() -> Result<String, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .user_agent(format!("eDEX-DE/{}", running()))
        .build()
        .into();
    let body = agent
        .get(AUR_INFO)
        .call()
        .map_err(|e| format!("cannot reach the AUR: {e}"))?
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("bad answer from the AUR: {e}"))?;
    let v: serde_json::Value =
        serde_json::from_str(&body).map_err(|e| format!("bad answer from the AUR: {e}"))?;
    let full = v["results"][0]["Version"]
        .as_str()
        .ok_or("edex-de is not on the AUR")?;
    // "4.7.4-1" → "4.7.4"; an epoch ("1:4.7.4-1") is dropped too.
    let ver = full.rsplit(':').next().unwrap_or(full);
    Ok(ver.split('-').next().unwrap_or(ver).to_string())
}

pub fn on_event(app: &mut App, platform: &mut Platform<AppEvent>, ev: UpdateEvent) {
    match ev {
        UpdateEvent::Checked(res) => {
            let u = &mut app.updates;
            u.checking = false;
            u.last_check = Some(Instant::now());
            match res {
                Ok(v) => {
                    u.latest = Some(v.clone());
                    let have = u.installed.clone().unwrap_or_else(|| running().to_string());
                    if newer(&v, &have) && u.notified.as_deref() != Some(v.as_str()) {
                        u.notified = Some(v.clone());
                        notify(
                            app,
                            platform,
                            "eDEX-DE update available",
                            &format!("{v} is out (you have {have})."),
                            vec![("edex:update".into(), "Update".into())],
                        );
                    }
                }
                Err(e) => u.error = Some(e),
            }
        }
    }
    if app.forms_shown() == Some(crate::forms::Which::Settings) {
        crate::forms::settings::rebuild(app);
    }
}

/// Once a minute: the automatic check, when enabled.
pub fn tick(app: &mut App) {
    if !app.config.updates.auto_check {
        return;
    }
    if check_due(&app.updates) && !app.updates.checking {
        check(app);
    }
}

/// Whether the automatic check should run now: never checked, six hours since the last check,
/// or ten minutes after a failed one.
fn check_due(u: &Updates) -> bool {
    let every = if u.error.is_some() {
        RETRY_AFTER_ERROR
    } else {
        CHECK_EVERY
    };
    u.last_check.is_none_or(|t| t.elapsed() >= every)
}

/// Install the latest version with the AUR helper in a terminal tab (the helper asks for the
/// password there). When it finishes it tells this eDEX, which offers the restart.
pub fn install(app: &mut App, platform: &mut Platform<AppEvent>) -> Result<(), String> {
    let Some(h) = helper() else {
        return Err("no AUR helper found (install paru or yay)".into());
    };
    let script = install_script(h);
    let idx = app
        .terminal
        .new_command_tab("sh", vec!["-c".into(), script], None)
        .map_err(|e| format!("{e:#}"))?;
    app.terminal.set_label(idx, "Update");
    app.state.focus = ui::state::PanelFocus::Terminal;
    app.bring_terminal_forward(platform);
    Ok(())
}

/// The shell script the update tab runs. `-S` without `-y`: the AUR helper always asks the AUR
/// for the current edex-de PKGBUILD, so no refresh is needed to get the new version, while
/// refreshing the repo databases (`-Sy`) and then installing only edex-de is an Arch partial
/// upgrade (its repo dependencies would come from the new databases while the rest of the
/// system stays old). Without the refresh the dependencies match the installed system; if the
/// new version needs newer ones the install fails and the tab says to update the whole system.
fn install_script(h: &str) -> String {
    format!(
        "echo 'Updating eDEX-DE with {h}…'; echo; \
         if {h} -S --needed --noconfirm edex-de; then edex-de ipc action update-installed; \
         echo; echo 'Done. eDEX keeps running the old version until you restart it (Settings → About).'; \
         else echo; echo 'The update failed (see above). If it needs newer system packages, \
         update the whole system first ({h} -Syu), then try again.'; fi; \
         echo; read -r -p 'Press Enter to close this tab. ' _"
    )
}

/// The installed package changed (called by the update tab through `edex-de ipc`).
pub fn installed(app: &mut App, platform: &mut Platform<AppEvent>) {
    // An unreadable version (the new binary fails to start, or prints nothing) is not recorded:
    // a placeholder would compare as version 0 and keep the Update button up for good.
    let Some(v) = installed_version() else {
        tracing::warn!("update finished but `edex-de --version` gave no version");
        return;
    };
    if v == running() {
        return;
    }
    app.updates.installed = Some(v.clone());
    notify(
        app,
        platform,
        "eDEX-DE updated",
        &format!("{v} is installed. Restarting eDEX closes its terminal tabs; restart when it suits you."),
        vec![("edex:restart".into(), "Restart eDEX".into())],
    );
    if app.forms_shown() == Some(crate::forms::Which::Settings) {
        crate::forms::settings::rebuild(app);
    }
}

/// The version of the installed binary (`edex-de --version` → "edex-de 4.7.4").
fn installed_version() -> Option<String> {
    let out = std::process::Command::new("edex-de")
        .arg("--version")
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    parse_version_output(&String::from_utf8_lossy(&out.stdout))
}

/// "edex-de 4.7.4\n" → "4.7.4"; anything that does not end in a version number → None.
fn parse_version_output(s: &str) -> Option<String> {
    let v = s.split_whitespace().last()?;
    (v.starts_with(|c: char| c.is_ascii_digit())
        && v.chars()
            .all(|c| c.is_ascii_alphanumeric() || ".-+_".contains(c)))
    .then(|| v.to_string())
}

/// Restart eDEX through its user service (a detached job, so it outlives this process).
pub fn restart() {
    let _ = std::process::Command::new("systemd-run")
        .args([
            "--user",
            "--no-block",
            "--collect",
            "systemctl",
            "--user",
            "restart",
            "edex-de.service",
        ])
        .spawn();
}

fn notify(
    app: &mut App,
    platform: &mut Platform<AppEvent>,
    summary: &str,
    body: &str,
    actions: Vec<(String, String)>,
) {
    crate::status::push_local_notification_with(app, platform, summary, body, actions);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions() {
        assert!(newer("4.7.10", "4.7.9"));
        assert!(newer("4.8.0", "4.7.4"));
        assert!(!newer("4.7.4", "4.7.4"));
        assert!(!newer("4.7.3", "4.7.4"));
        assert!(newer("4.10.0", "4.9.12"));
        assert!(!newer("4.9.12", "4.10.0"));
        assert!(newer("4.14.1", "4.14"));
        // Same version written with or without a trailing ".0": no update offered.
        assert!(!newer("4.15.0", "4.15"));
        assert!(!newer("4.15", "4.15.0"));
    }

    #[test]
    fn update_is_not_a_partial_upgrade() {
        for h in ["paru", "yay"] {
            let s = install_script(h);
            assert!(s.contains(&format!("{h} -S --needed --noconfirm edex-de;")));
            // Refreshing the databases while installing one package is a partial upgrade.
            assert!(!s.contains(&format!("{h} -Sy ")));
            assert!(!s.contains(&format!("{h} -Syu --")));
        }
    }

    #[test]
    fn reads_installed_version() {
        assert_eq!(
            parse_version_output("edex-de 4.15.3\n").as_deref(),
            Some("4.15.3")
        );
        assert_eq!(
            parse_version_output("edex-de 4.16.0-rc1").as_deref(),
            Some("4.16.0-rc1")
        );
        // A failing or broken binary gives no version (nothing recorded, no stale button).
        assert_eq!(parse_version_output(""), None);
        assert_eq!(parse_version_output("error: something\n"), None);
        assert_eq!(parse_version_output("edex-de"), None);
    }

    #[test]
    fn failed_checks_are_retried_soon() {
        let mut u = Updates::default();
        assert!(check_due(&u), "first check runs at once");
        let Some(ago) = Instant::now().checked_sub(RETRY_AFTER_ERROR + Duration::from_secs(1))
        else {
            return;
        };
        u.last_check = Some(ago);
        assert!(!check_due(&u), "a good check waits six hours");
        // The login check failed (no network yet): retried after minutes, not hours.
        u.error = Some("cannot reach the AUR".into());
        assert!(check_due(&u));
        u.last_check = Some(Instant::now());
        assert!(!check_due(&u));
    }
}
