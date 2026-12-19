//! Hotkey macros: a shortcut that runs several steps in order, off the main thread.
//!
//! Steps: `run:<shell command>` (started detached), `edex:<ipc words>` (for example
//! `edex:toggle settings`, `edex:action theme-pair`; sent to this shell through its IPC socket)
//! and `wait:<milliseconds>`.

use crate::app::App;

pub fn run_macro(app: &App, index: usize) {
    let Some(bind) = app.config.hotkeys.binds.get(index) else {
        tracing::warn!(index, "macro: no such shortcut");
        return;
    };
    let steps = bind.steps.clone();
    let via_hypr = app.hypr.is_some();
    tracing::info!(keys = %bind.keys, steps = steps.len(), "macro");
    std::thread::spawn(move || {
        for step in steps {
            let step = step.trim();
            if let Some(cmd) = step.strip_prefix("run:") {
                if let Err(e) = launcher::runner::spawn_detached(cmd.trim(), via_hypr) {
                    tracing::warn!("macro run `{cmd}`: {e:#}");
                }
            } else if let Some(words) = step.strip_prefix("edex:") {
                let args: Vec<&str> = words.split_whitespace().collect();
                let _ = std::process::Command::new("edex-de")
                    .arg("ipc")
                    .args(&args)
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status();
            } else if let Some(ms) = step.strip_prefix("wait:") {
                let ms = ms.trim().parse::<u64>().unwrap_or(0).min(60_000);
                std::thread::sleep(std::time::Duration::from_millis(ms));
            } else if !step.is_empty() {
                tracing::warn!("macro: unknown step `{step}`");
            }
        }
    });
}
