//! MPRIS (`org.mpris.MediaPlayer2`) player model.
//!
//! The worker keeps one [`MediaPlayer`] per `org.mpris.MediaPlayer2.*` bus name and updates it from
//! `PropertiesChanged` / `Seeked` signals; this module holds the data types and the pure parts
//! (property parsing, active-player choice).

use std::time::{Duration, Instant};

use crate::value::{self, Props};

pub const NAME_PREFIX: &str = "org.mpris.MediaPlayer2.";
pub const OBJECT_PATH: &str = "/org/mpris/MediaPlayer2";
pub const ROOT_IFACE: &str = "org.mpris.MediaPlayer2";
pub const PLAYER_IFACE: &str = "org.mpris.MediaPlayer2.Player";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlaybackStatus {
    Playing,
    Paused,
    #[default]
    Stopped,
}

impl PlaybackStatus {
    pub fn parse(s: &str) -> Self {
        match s {
            "Playing" => Self::Playing,
            "Paused" => Self::Paused,
            _ => Self::Stopped,
        }
    }
}

/// One media player on the bus.
#[derive(Clone, Debug, PartialEq)]
pub struct MediaPlayer {
    /// Well-known bus name, e.g. `org.mpris.MediaPlayer2.spotify`. Used to address commands.
    pub bus_name: String,
    /// `Identity`, falling back to the bus-name suffix.
    pub identity: String,
    pub desktop_entry: Option<String>,
    pub status: PlaybackStatus,
    pub title: String,
    /// `xesam:artist`, joined with ", ".
    pub artist: String,
    pub album: String,
    pub art_url: Option<String>,
    pub length: Option<Duration>,
    /// `mpris:trackid`, needed for `SetPosition`.
    pub track_id: Option<String>,
    /// Position when it was last read or reported (see [`MediaPlayer::position_now`]).
    pub position: Duration,
    /// When `position` was sampled.
    pub position_at: Instant,
    /// Playback rate (1.0 normally).
    pub rate: f64,
    pub volume: Option<f64>,
    pub can_go_next: bool,
    pub can_go_previous: bool,
    pub can_play: bool,
    pub can_pause: bool,
    pub can_seek: bool,
    pub can_control: bool,
    pub can_raise: bool,
    /// Bumped each time this player starts playing or is selected; the highest value is active.
    pub(crate) activity: u64,
}

impl MediaPlayer {
    pub fn new(bus_name: &str) -> Self {
        Self {
            bus_name: bus_name.to_string(),
            identity: bus_name
                .strip_prefix(NAME_PREFIX)
                .unwrap_or(bus_name)
                .split('.')
                .next()
                .unwrap_or_default()
                .to_string(),
            desktop_entry: None,
            status: PlaybackStatus::Stopped,
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            art_url: None,
            length: None,
            track_id: None,
            position: Duration::ZERO,
            position_at: Instant::now(),
            rate: 1.0,
            volume: None,
            can_go_next: false,
            can_go_previous: false,
            can_play: false,
            can_pause: false,
            can_seek: false,
            can_control: false,
            can_raise: false,
            activity: 0,
        }
    }

    /// Position extrapolated to now while playing (clamped to the track length).
    pub fn position_now(&self) -> Duration {
        self.position_at_instant(Instant::now())
    }

    pub fn position_at_instant(&self, now: Instant) -> Duration {
        if self.status != PlaybackStatus::Playing {
            return self.position;
        }
        let elapsed = now.saturating_duration_since(self.position_at);
        // `Rate` comes from the player: a huge or infinite value must not panic `mul_f64` / `+`.
        let advanced = Duration::try_from_secs_f64(elapsed.as_secs_f64() * self.rate.max(0.0))
            .unwrap_or(Duration::MAX);
        let pos = self.position.saturating_add(advanced);
        match self.length {
            Some(len) if !len.is_zero() => pos.min(len),
            _ => pos,
        }
    }

    pub(crate) fn set_position_us(&mut self, us: i64) {
        self.position = Duration::from_micros(us.max(0) as u64);
        self.position_at = Instant::now();
    }

    /// Apply `org.mpris.MediaPlayer2` properties.
    pub(crate) fn apply_root(&mut self, props: &Props) {
        if let Some(id) = value::get_string(props, "Identity").filter(|s| !s.is_empty()) {
            self.identity = id;
        }
        if let Some(d) = value::get_string(props, "DesktopEntry") {
            self.desktop_entry = Some(d).filter(|s| !s.is_empty());
        }
        if let Some(b) = value::get_bool(props, "CanRaise") {
            self.can_raise = b;
        }
    }

    /// Apply `org.mpris.MediaPlayer2.Player` properties. Returns true when the change makes the
    /// sampled position stale (status, track or rate changed).
    pub(crate) fn apply_player(&mut self, props: &Props) -> bool {
        let mut stale = false;
        if let Some(s) = value::get_string(props, "PlaybackStatus") {
            let status = PlaybackStatus::parse(&s);
            if status != self.status {
                // Freeze the extrapolated position at the transition.
                self.position = self.position_now();
                self.position_at = Instant::now();
                self.status = status;
                stale = true;
            }
        }
        if let Some(meta) = props.get("Metadata") {
            self.apply_metadata(&value::dict(meta));
            stale = true;
        }
        if let Some(p) = value::get_int(props, "Position") {
            self.set_position_us(p);
        }
        if let Some(r) = value::get_float(props, "Rate") {
            if (r - self.rate).abs() > f64::EPSILON {
                self.position = self.position_now();
                self.position_at = Instant::now();
                self.rate = r;
                stale = true;
            }
        }
        if let Some(v) = value::get_float(props, "Volume") {
            self.volume = Some(v);
        }
        let flags: [(&str, &mut bool); 6] = [
            ("CanGoNext", &mut self.can_go_next),
            ("CanGoPrevious", &mut self.can_go_previous),
            ("CanPlay", &mut self.can_play),
            ("CanPause", &mut self.can_pause),
            ("CanSeek", &mut self.can_seek),
            ("CanControl", &mut self.can_control),
        ];
        for (key, slot) in flags {
            if let Some(b) = value::get_bool(props, key) {
                *slot = b;
            }
        }
        stale
    }

    fn apply_metadata(&mut self, meta: &Props) {
        let old_track = (self.track_id.take(), std::mem::take(&mut self.title));
        self.title = value::get_string(meta, "xesam:title").unwrap_or_default();
        self.artist = meta
            .get("xesam:artist")
            .map(|v| value::strings(v).join(", "))
            .unwrap_or_default();
        self.album = value::get_string(meta, "xesam:album").unwrap_or_default();
        self.art_url = value::get_string(meta, "mpris:artUrl").filter(|s| !s.is_empty());
        self.length = value::get_int(meta, "mpris:length")
            .filter(|l| *l > 0)
            .map(|l| Duration::from_micros(l as u64));
        self.track_id = value::get_string(meta, "mpris:trackid").filter(|s| !s.is_empty());
        // A new track starts at 0 unless the player reports a position (applied after this);
        // otherwise a player without a readable `Position` keeps the previous track's progress.
        let changed = match (&old_track.0, &self.track_id) {
            (Some(a), Some(b)) => a != b,
            _ => old_track.1 != self.title,
        };
        if changed {
            self.position = Duration::ZERO;
            self.position_at = Instant::now();
        }
    }

    /// Stopped with no track: a player that is registered but has nothing to show or control.
    fn is_idle(&self) -> bool {
        self.status == PlaybackStatus::Stopped && self.title.is_empty()
    }
}

/// Snapshot of every player plus the one the bar should show.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MprisState {
    pub players: Vec<MediaPlayer>,
    /// Bus name of the active player: the one that most recently started playing (or was
    /// selected with [`crate::MediaCommand::Select`]); otherwise the first player.
    pub active: Option<String>,
}

impl MprisState {
    pub fn active_player(&self) -> Option<&MediaPlayer> {
        let name = self.active.as_deref()?;
        self.players.iter().find(|p| p.bus_name == name)
    }
}

/// Pick the active player: highest activity counter, earliest in the list on ties. Idle players
/// (stopped, no track, e.g. a browser with nothing playing) only count when every player is idle,
/// so they cannot hide a paused player that has a track.
pub(crate) fn choose_active(players: &[MediaPlayer]) -> Option<String> {
    let all_idle = players.iter().all(MediaPlayer::is_idle);
    let mut best: Option<&MediaPlayer> = None;
    for p in players.iter().filter(|p| all_idle || !p.is_idle()) {
        if best.is_none_or(|b| p.activity > b.activity) {
            best = Some(p);
        }
    }
    best.map(|p| p.bus_name.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::{OwnedValue, Value};

    fn ov(v: Value<'_>) -> OwnedValue {
        OwnedValue::try_from(v).unwrap()
    }

    #[test]
    fn identity_defaults_from_bus_name() {
        assert_eq!(
            MediaPlayer::new("org.mpris.MediaPlayer2.firefox.instance_1_2").identity,
            "firefox"
        );
    }

    #[test]
    fn parses_metadata_and_flags() {
        let mut meta = std::collections::HashMap::<String, Value>::new();
        meta.insert("xesam:title".into(), Value::from("Song"));
        meta.insert("xesam:artist".into(), Value::from(vec!["A", "B"]));
        meta.insert("xesam:album".into(), Value::from("Album"));
        meta.insert("mpris:length".into(), Value::U64(180_000_000));
        meta.insert("mpris:artUrl".into(), Value::from("file:///art.png"));
        let mut props = Props::new();
        props.insert("Metadata".into(), ov(Value::from(meta)));
        props.insert("PlaybackStatus".into(), ov(Value::from("Playing")));
        props.insert("Position".into(), ov(Value::I64(5_000_000)));
        props.insert("CanGoNext".into(), ov(Value::Bool(true)));
        let mut p = MediaPlayer::new("org.mpris.MediaPlayer2.test");
        assert!(p.apply_player(&props));
        assert_eq!(p.title, "Song");
        assert_eq!(p.artist, "A, B");
        assert_eq!(p.album, "Album");
        assert_eq!(p.length, Some(Duration::from_secs(180)));
        assert_eq!(p.art_url.as_deref(), Some("file:///art.png"));
        assert_eq!(p.status, PlaybackStatus::Playing);
        assert!(p.can_go_next && !p.can_go_previous);
        assert_eq!(p.position, Duration::from_secs(5));
    }

    #[test]
    fn extrapolates_position_while_playing() {
        let mut p = MediaPlayer::new("org.mpris.MediaPlayer2.test");
        p.position = Duration::from_secs(10);
        p.length = Some(Duration::from_secs(12));
        let t0 = p.position_at;
        assert_eq!(
            p.position_at_instant(t0 + Duration::from_secs(1)),
            Duration::from_secs(10)
        );
        p.status = PlaybackStatus::Playing;
        assert_eq!(
            p.position_at_instant(t0 + Duration::from_secs(1)),
            Duration::from_secs(11)
        );
        assert_eq!(
            p.position_at_instant(t0 + Duration::from_secs(5)),
            Duration::from_secs(12)
        );
    }

    #[test]
    fn active_is_most_recent() {
        let mut a = MediaPlayer::new("org.mpris.MediaPlayer2.a");
        let mut b = MediaPlayer::new("org.mpris.MediaPlayer2.b");
        assert_eq!(
            choose_active(&[a.clone(), b.clone()]).as_deref(),
            Some("org.mpris.MediaPlayer2.a")
        );
        b.activity = 2;
        a.activity = 1;
        assert_eq!(
            choose_active(&[a, b]).as_deref(),
            Some("org.mpris.MediaPlayer2.b")
        );
        assert_eq!(choose_active(&[]), None);
    }

    #[test]
    fn idle_player_does_not_hide_a_paused_one() {
        // A browser that registered MPRIS but is stopped with no track, listed first (or played
        // earlier and then stopped), must not win over a paused player with a track.
        let mut idle = MediaPlayer::new("org.mpris.MediaPlayer2.firefox");
        let mut paused = MediaPlayer::new("org.mpris.MediaPlayer2.spotify");
        paused.status = PlaybackStatus::Paused;
        paused.title = "Song".into();
        assert_eq!(
            choose_active(&[idle.clone(), paused.clone()]).as_deref(),
            Some("org.mpris.MediaPlayer2.spotify")
        );
        idle.activity = 5;
        assert_eq!(
            choose_active(&[idle.clone(), paused.clone()]).as_deref(),
            Some("org.mpris.MediaPlayer2.spotify")
        );
        // When every player is idle the usual order still applies.
        paused.status = PlaybackStatus::Stopped;
        paused.title.clear();
        assert_eq!(
            choose_active(&[idle, paused]).as_deref(),
            Some("org.mpris.MediaPlayer2.firefox")
        );
    }

    #[test]
    fn extreme_rate_does_not_panic() {
        let mut p = MediaPlayer::new("org.mpris.MediaPlayer2.test");
        p.status = PlaybackStatus::Playing;
        let t0 = p.position_at;
        for rate in [f64::INFINITY, 1e300, f64::NAN] {
            p.rate = rate;
            let _ = p.position_at_instant(t0 + Duration::from_secs(3600));
        }
        p.rate = f64::INFINITY;
        p.length = Some(Duration::from_secs(60));
        assert_eq!(
            p.position_at_instant(t0 + Duration::from_secs(1)),
            Duration::from_secs(60)
        );
    }

    #[test]
    fn new_track_resets_position() {
        let meta = |title: &str, id: &str| {
            let mut m = std::collections::HashMap::<String, Value>::new();
            m.insert("xesam:title".into(), Value::from(title.to_string()));
            m.insert(
                "mpris:trackid".into(),
                Value::from(zbus::zvariant::ObjectPath::try_from(id.to_string()).unwrap()),
            );
            let mut props = Props::new();
            props.insert("Metadata".into(), ov(Value::from(m)));
            props
        };
        let mut p = MediaPlayer::new("org.mpris.MediaPlayer2.test");
        p.apply_player(&meta("One", "/t/1"));
        p.position = Duration::from_secs(90);
        // Same track re-sent (e.g. art arriving late): position kept.
        p.apply_player(&meta("One", "/t/1"));
        assert_eq!(p.position, Duration::from_secs(90));
        // Next track without a Position in the update: back to 0.
        p.apply_player(&meta("Two", "/t/2"));
        assert_eq!(p.position, Duration::ZERO);
        // A Position sent alongside the new metadata wins.
        let mut props = meta("Three", "/t/3");
        props.insert("Position".into(), ov(Value::I64(2_000_000)));
        p.apply_player(&props);
        assert_eq!(p.position, Duration::from_secs(2));
    }
}
