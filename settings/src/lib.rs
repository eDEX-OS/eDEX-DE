//! eDEX-DE configuration: `~/.config/edex-de/config.toml`, live reload and Hyprland export.

pub mod config;
pub mod hotkeys;
pub mod hypr_export;
pub mod io;
pub mod paths;
pub mod preset;

pub use config::*;
pub use io::{load, save, watch, ConfigWatcher};
pub use paths::{config_dir, config_path, state_dir, system_share_dir, user_theme_dir};
