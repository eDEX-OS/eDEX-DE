//! XDG paths used by the shell.

use std::path::PathBuf;

fn home() -> PathBuf {
    std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/tmp"))
}

pub fn config_dir() -> PathBuf {
    std::env::var("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| home().join(".config"))
        .join("edex-de")
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.toml")
}

pub fn state_dir() -> PathBuf {
    std::env::var("XDG_STATE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| home().join(".local/state"))
        .join("edex-de")
}

pub fn user_theme_dir() -> PathBuf {
    config_dir().join("themes")
}

/// System data directory (`/usr/share/edex-de`), overridable for development.
pub fn system_share_dir() -> PathBuf {
    std::env::var("EDEX_SHARE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/usr/share/edex-de"))
}

/// The eDEX-only Hyprland config directory (`~/.config/edex-de/hypr`). The session starts
/// Hyprland with `--config` pointing here, so `~/.config/hypr` stays untouched for other sessions.
pub fn hypr_config_dir() -> PathBuf {
    config_dir().join("hypr")
}

/// The themed hyprlock configuration shipped with the package.
pub fn hyprlock_config() -> PathBuf {
    system_share_dir().join("hypr/hyprlock.conf")
}

/// Command that locks the screen with the eDEX hyprlock theme (no-op when already locked).
pub fn lock_command() -> String {
    format!(
        "pidof hyprlock || hyprlock --config {}",
        hyprlock_config().display()
    )
}

/// Shell-sourceable environment read by `edex-session` at the next login (GPU choice).
pub fn session_env_path() -> PathBuf {
    config_dir().join("session.env")
}
