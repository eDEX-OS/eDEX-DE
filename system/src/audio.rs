//! PipeWire audio via `wpctl`.

use anyhow::Result;

use crate::runner::CommandRunner;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AudioDevice {
    pub id: u32,
    pub name: String,
    pub default: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AudioState {
    pub volume: u32,
    pub muted: bool,
    pub mic_volume: u32,
    pub mic_muted: bool,
    pub sinks: Vec<AudioDevice>,
    pub sources: Vec<AudioDevice>,
    pub available: bool,
}

fn parse_volume(s: &str) -> Option<(u32, bool)> {
    // "Volume: 0.42 [MUTED]"
    let rest = s.trim().strip_prefix("Volume:")?.trim();
    let mut parts = rest.split_whitespace();
    let v: f32 = parts.next()?.parse().ok()?;
    let muted = rest.contains("[MUTED]");
    Some(((v * 100.0).round().clamp(0.0, 150.0) as u32, muted))
}

/// Parse the Sinks/Sources sections of `wpctl status`.
fn parse_status(text: &str) -> (Vec<AudioDevice>, Vec<AudioDevice>) {
    let mut sinks = Vec::new();
    let mut sources = Vec::new();
    let mut section = "";
    // Only the top-level "Audio" block: "Video" also has Sinks/Sources (cameras).
    let mut in_audio = false;
    for line in text.lines() {
        let top = line.trim_end();
        if !top.is_empty() && !top.starts_with([' ', '│', '├', '└']) {
            in_audio = top == "Audio";
            section = "";
            continue;
        }
        if !in_audio {
            continue;
        }
        let l = line.trim_start_matches(['│', '├', '└', '─', ' ']).trim();
        if l.starts_with("Sinks:") {
            section = "sinks";
            continue;
        } else if l.starts_with("Sources:") {
            section = "sources";
            continue;
        } else if l.ends_with(':')
            && !l.starts_with('*')
            && !l.chars().next().is_some_and(|c| c.is_ascii_digit())
        {
            section = "";
            continue;
        }
        if section.is_empty() || l.is_empty() {
            continue;
        }
        let default = l.starts_with('*');
        let l = l.trim_start_matches('*').trim();
        let Some((id, rest)) = l.split_once('.') else {
            continue;
        };
        let Ok(id) = id.trim().parse::<u32>() else {
            continue;
        };
        // Drop only the trailing "[vol: …]" (or "[Audio/Sink]"-style tag): a bracket inside the
        // name ("… (HDMI) [LG ULTRAGEAR]") is what tells two outputs of one card apart.
        let rest = rest.trim();
        let name = match rest.rfind(" [vol:") {
            Some(i) => &rest[..i],
            None => rest.split(" [").next().unwrap_or(""),
        }
        .trim()
        .to_string();
        let dev = AudioDevice { id, name, default };
        if section == "sinks" {
            sinks.push(dev);
        } else {
            sources.push(dev);
        }
    }
    (sinks, sources)
}

pub fn query(r: &dyn CommandRunner) -> AudioState {
    let mut state = AudioState::default();
    match r.run("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"]) {
        Ok(out) if out.ok() => {
            if let Some((v, m)) = parse_volume(&out.stdout) {
                state.volume = v;
                state.muted = m;
                state.available = true;
            }
        }
        _ => return state,
    }
    if let Ok(out) = r.run("wpctl", &["get-volume", "@DEFAULT_AUDIO_SOURCE@"]) {
        if let Some((v, m)) = parse_volume(&out.stdout) {
            state.mic_volume = v;
            state.mic_muted = m;
        }
    }
    if let Ok(out) = r.run("wpctl", &["status"]) {
        let (sinks, sources) = parse_status(&out.stdout);
        state.sinks = sinks;
        state.sources = sources;
    }
    state
}

/// Highest volume the shell sets, in percent: the settings slider, the IPC `set` and the OSD all
/// go to 150 %, as PipeWire allows.
pub const MAX_VOLUME: u32 = 150;

pub fn set_volume(r: &dyn CommandRunner, percent: u32) -> Result<()> {
    r.run_ok(
        "wpctl",
        &[
            "set-volume",
            "-l",
            &format!("{:.2}", MAX_VOLUME as f32 / 100.0),
            "@DEFAULT_AUDIO_SINK@",
            &format!("{}%", percent.min(MAX_VOLUME)),
        ],
    )
    .map(|_| ())
}

/// Step the volume. Keys and scrolling stop at 100 %, but a volume already above that (set with
/// the slider or another mixer) is never pulled down to 100 % by a step: wpctl's `-l` limits the
/// final value, so the limit is the current volume when that is higher.
pub fn adjust_volume(r: &dyn CommandRunner, delta: i32) -> Result<()> {
    let arg = if delta >= 0 {
        format!("{delta}%+")
    } else {
        format!("{}%-", -delta)
    };
    let current = r
        .run("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"])
        .ok()
        .and_then(|o| parse_volume(&o.stdout))
        .map_or(0, |(v, _)| v);
    let limit = current.clamp(100, MAX_VOLUME) as f32 / 100.0;
    r.run_ok(
        "wpctl",
        &[
            "set-volume",
            "-l",
            &format!("{limit:.2}"),
            "@DEFAULT_AUDIO_SINK@",
            &arg,
        ],
    )
    .map(|_| ())
}

pub fn toggle_mute(r: &dyn CommandRunner) -> Result<()> {
    r.run_ok("wpctl", &["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"])
        .map(|_| ())
}

pub fn toggle_mic_mute(r: &dyn CommandRunner) -> Result<()> {
    r.run_ok("wpctl", &["set-mute", "@DEFAULT_AUDIO_SOURCE@", "toggle"])
        .map(|_| ())
}

pub fn set_default(r: &dyn CommandRunner, id: u32) -> Result<()> {
    r.run_ok("wpctl", &["set-default", &id.to_string()])
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::FakeRunner;

    #[test]
    fn parses_wpctl() {
        let status = "PipeWire 'pipewire-0' [1.2.0]\nAudio\n ├─ Devices:\n │      44. Built-in Audio [alsa]\n │  \n ├─ Sinks:\n │  *   49. Built-in Audio Analog Stereo [vol: 0.42]\n │      52. HDMI Output [vol: 1.00 MUTED]\n │  \n ├─ Sources:\n │  *   50. Built-in Audio Mic [vol: 0.80]\n │  \nVideo\n ├─ Devices:\n │      57. Cam [v4l2]\n ├─ Sources:\n │  *   82. Cam (V4L2)\n";
        let r = FakeRunner::default()
            .with("wpctl get-volume @DEFAULT_AUDIO_SINK@", "Volume: 0.42\n")
            .with(
                "wpctl get-volume @DEFAULT_AUDIO_SOURCE@",
                "Volume: 0.80 [MUTED]\n",
            )
            .with("wpctl status", status);
        let s = query(&r);
        assert!(s.available);
        assert_eq!(s.volume, 42);
        assert!(s.mic_muted);
        assert_eq!(s.sinks.len(), 2);
        assert!(s.sinks[0].default);
        assert_eq!(s.sinks[1].name, "HDMI Output");
        assert_eq!(s.sources[0].id, 50);
        // Camera sources from the Video block are not microphones.
        assert_eq!(s.sources.len(), 1);
        // A monitor name in brackets is part of the device name; the volume tag is not.
        let (sinks, _) = parse_status("Audio\n ├─ Sinks:\n │  *   61. GB205 Digital Stereo (HDMI) [LG ULTRAGEAR] [vol: 0.10]\n │      62. GB205 Digital Stereo (HDMI 2) [DELL U2720Q] [vol: 0.50 MUTED]\n");
        assert_eq!(sinks[0].name, "GB205 Digital Stereo (HDMI) [LG ULTRAGEAR]");
        assert_eq!(sinks[1].name, "GB205 Digital Stereo (HDMI 2) [DELL U2720Q]");
        adjust_volume(&r, -5).unwrap_err();
        assert!(r.calls().iter().any(|c| c.contains("5%-")));
    }

    #[test]
    fn volume_above_100_is_kept() {
        // The settings slider goes to 150 %: setting 130 % must not be cut to 100 %.
        let r = FakeRunner::default();
        set_volume(&r, 130).unwrap_err();
        set_volume(&r, 400).unwrap_err();
        let calls = r.calls();
        assert_eq!(
            calls[0],
            "wpctl set-volume -l 1.50 @DEFAULT_AUDIO_SINK@ 130%"
        );
        assert_eq!(
            calls[1],
            "wpctl set-volume -l 1.50 @DEFAULT_AUDIO_SINK@ 150%"
        );
        // A step from 130 % stays within 130 %, instead of dropping to the 100 % key limit.
        let r =
            FakeRunner::default().with("wpctl get-volume @DEFAULT_AUDIO_SINK@", "Volume: 1.30\n");
        adjust_volume(&r, 5).unwrap_err();
        assert!(r
            .calls()
            .contains(&"wpctl set-volume -l 1.30 @DEFAULT_AUDIO_SINK@ 5%+".to_string()));
        // Below 100 % keys still stop at 100 %.
        let r =
            FakeRunner::default().with("wpctl get-volume @DEFAULT_AUDIO_SINK@", "Volume: 0.98\n");
        adjust_volume(&r, 5).unwrap_err();
        assert!(r
            .calls()
            .contains(&"wpctl set-volume -l 1.00 @DEFAULT_AUDIO_SINK@ 5%+".to_string()));
    }
}
