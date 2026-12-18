//! Application launcher: XDG desktop entry scanning, fuzzy search, detached launching, and the
//! result providers (calculator, commands, emoji, clipboard history, files, web, Aetheris).

pub mod calc;
pub mod clipboard;
pub mod desktop;
pub mod emoji;
pub mod files;
pub mod history;
pub mod icons;
pub mod providers;
pub mod runner;
pub mod search;
pub mod web;

pub use desktop::{scan_applications, AppEntry};
pub use history::LaunchHistory;
pub use icons::{clear_icon_cache, lookup_icon};
pub use providers::{Action, Item, Kind, Providers};
pub use runner::{launch, LaunchOptions};
pub use search::AppSearch;
