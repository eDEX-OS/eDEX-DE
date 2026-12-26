//! Active toasts, history and policy (DND, per-app mute, timeouts).

use std::{
    collections::{HashSet, VecDeque},
    path::Path,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::image::NotifImage;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
pub enum Urgency {
    Low = 0,
    #[default]
    Normal = 1,
    Critical = 2,
}

impl From<u8> for Urgency {
    fn from(v: u8) -> Self {
        match v {
            0 => Urgency::Low,
            2 => Urgency::Critical,
            _ => Urgency::Normal,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Notification {
    pub id: u32,
    pub app: String,
    pub icon: String,
    pub summary: String,
    pub body: String,
    /// (action key, label) pairs.
    pub actions: Vec<(String, String)>,
    pub urgency: Urgency,
    /// `None` = server default; `Some(0)` = never expires.
    pub timeout_ms: Option<u32>,
    /// Progress from the `value` hint.
    pub progress: Option<f32>,
    pub transient: bool,
    /// `resident` hint: stays on screen after one of its actions is invoked.
    pub resident: bool,
    pub desktop_entry: Option<String>,
    /// Image to draw on the toast (from the image hints or `app_icon`).
    pub image: Option<NotifImage>,
    pub created: Instant,
    pub wall_time: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct HistoryEntry {
    pub id: u32,
    pub app: String,
    pub summary: String,
    pub body: String,
    pub urgency: Urgency,
    pub time: u64,
    /// The notification's image. Paths and icon names are saved with the history; inline
    /// pixels only live for this session.
    #[serde(default, skip_serializing_if = "not_saved")]
    pub image: Option<NotifImage>,
}

fn not_saved(image: &Option<NotifImage>) -> bool {
    image.as_ref().is_none_or(NotifImage::is_raw)
}

pub struct NotificationStore {
    pub active: Vec<Notification>,
    /// Notifications kept out of sight by Do Not Disturb or an app mute. They still exist (in
    /// the history) until they would have expired, and are then closed like a shown toast, so
    /// the sender gets its `NotificationClosed`.
    pub hidden: Vec<Notification>,
    pub history: VecDeque<HistoryEntry>,
    pub dnd: bool,
    pub muted_apps: Vec<String>,
    pub default_timeout: Duration,
    pub max_visible: usize,
    pub history_limit: usize,
    pub unread: usize,
    /// Ids recorded since startup: a notification reusing one replaces that entry (spec
    /// `replaces_id`). Ids loaded from disk belong to an earlier session and are never replaced.
    session_ids: HashSet<u32>,
    /// Sequence for `local_id`.
    local_seq: u32,
    /// Ids pushed out by a newer notification (too many toasts, or too many hidden ones),
    /// awaiting their `NotificationClosed`; see `take_evicted`.
    evicted: Vec<u32>,
}

impl Default for NotificationStore {
    fn default() -> Self {
        Self {
            active: Vec::new(),
            hidden: Vec::new(),
            history: VecDeque::new(),
            dnd: false,
            muted_apps: Vec::new(),
            default_timeout: Duration::from_millis(5000),
            max_visible: 4,
            history_limit: 200,
            unread: 0,
            session_ids: HashSet::new(),
            local_seq: 0,
            evicted: Vec::new(),
        }
    }
}

impl NotificationStore {
    /// Record a notification. Returns whether a toast should be shown.
    pub fn push(&mut self, n: Notification) -> bool {
        self.push_with(n, true)
    }

    /// Record a notification in the history only, without a toast (it is held elsewhere).
    pub fn push_quiet(&mut self, n: Notification) {
        self.push_with(n, false);
    }

    fn push_with(&mut self, mut n: Notification, may_show: bool) -> bool {
        // Replace an existing notification with the same id.
        self.active.retain(|a| a.id != n.id);
        self.hidden.retain(|a| a.id != n.id);
        n.wall_time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let muted = self
            .muted_apps
            .iter()
            .any(|m| m.eq_ignore_ascii_case(&n.app));
        let show = may_show && !muted && (!self.dnd || n.urgency == Urgency::Critical);
        if !n.transient {
            // A replacement (same id as one shown this session) updates its history entry
            // rather than adding another: a progress or now-playing notification updated 50
            // times is one entry, not 50, and counts as unread once.
            let mut was_unread = false;
            if self.session_ids.contains(&n.id) {
                if let Some(pos) = self.history.iter().position(|h| h.id == n.id) {
                    was_unread = pos < self.unread;
                    self.history.remove(pos);
                }
            }
            self.history.push_front(HistoryEntry {
                id: n.id,
                app: n.app.clone(),
                summary: n.summary.clone(),
                body: n.body.clone(),
                urgency: n.urgency,
                time: n.wall_time,
                image: n.image.clone(),
            });
            while self.history.len() > self.history_limit {
                self.history.pop_back();
            }
            if !was_unread {
                self.unread += 1;
            }
        }
        self.session_ids.insert(n.id);
        if show {
            self.active.push(n);
            while self.active.len() > self.max_visible {
                // Drop the oldest non-critical toast first.
                if let Some(pos) = self
                    .active
                    .iter()
                    .position(|a| a.urgency != Urgency::Critical)
                {
                    self.evicted.push(self.active.remove(pos).id);
                } else {
                    self.evicted.push(self.active.remove(0).id);
                }
            }
        } else if may_show {
            // Suppressed by policy: kept (unseen) until it would have expired.
            self.hidden.push(n);
            while self.hidden.len() > self.history_limit.max(1) {
                self.evicted.push(self.hidden.remove(0).id);
            }
        }
        show
    }

    /// Ids of notifications that a newer one pushed out since the last call. They are gone
    /// and should be reported closed (reason 4, undefined) to their senders.
    pub fn take_evicted(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.evicted)
    }

    /// A fresh id in `base`'s range (`base` + up to 0x00ff_ffff) for a notification eDEX raises
    /// itself, never one held by a live toast or a history entry, so it cannot replace or be
    /// deleted together with another notification.
    pub fn local_id(&mut self, base: u32) -> u32 {
        loop {
            let id = base.wrapping_add(self.local_seq % 0x00ff_ffff);
            self.local_seq = self.local_seq.wrapping_add(1);
            let taken = self.active.iter().any(|n| n.id == id)
                || self.hidden.iter().any(|n| n.id == id)
                || self.history.iter().any(|h| h.id == id);
            if !taken {
                return id;
            }
        }
    }

    /// Remove expired toasts (and hidden notifications past their timeout); returns their ids.
    pub fn expire(&mut self, now: Instant) -> Vec<u32> {
        let default = self.default_timeout;
        let mut expired = Vec::new();
        let mut keep = |n: &Notification| {
            let timeout = match (n.timeout_ms, n.urgency) {
                (_, Urgency::Critical) => None,
                (Some(0), _) => None,
                (Some(ms), _) => Some(Duration::from_millis(ms as u64)),
                (None, _) => Some(default),
            };
            match timeout {
                Some(t) if now.duration_since(n.created) >= t => {
                    expired.push(n.id);
                    false
                }
                _ => true,
            }
        };
        self.active.retain(&mut keep);
        self.hidden.retain(&mut keep);
        expired
    }

    /// Remove notification `id` (a live toast or a hidden one); whether it existed.
    pub fn dismiss(&mut self, id: u32) -> bool {
        let before = self.active.len() + self.hidden.len();
        self.active.retain(|n| n.id != id);
        self.hidden.retain(|n| n.id != id);
        before != self.active.len() + self.hidden.len()
    }

    pub fn dismiss_all(&mut self) -> Vec<u32> {
        let mut ids: Vec<u32> = self.active.drain(..).map(|n| n.id).collect();
        ids.extend(self.hidden.drain(..).map(|n| n.id));
        ids
    }

    pub fn clear_history(&mut self) {
        self.history.clear();
        self.unread = 0;
    }

    pub fn mark_read(&mut self) {
        self.unread = 0;
    }

    pub fn active_action(&self, id: u32, index: usize) -> Option<String> {
        self.active
            .iter()
            .find(|n| n.id == id)
            .and_then(|n| n.actions.get(index))
            .map(|(k, _)| k.clone())
    }

    /// Whether live toast `id` asked (`resident` hint) to stay after an action is invoked.
    pub fn is_resident(&self, id: u32) -> bool {
        self.active.iter().any(|n| n.id == id && n.resident)
    }

    /// Persist the history to disk (JSON).
    pub fn save_history(&self, path: &Path) {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_string(&self.history.iter().collect::<Vec<_>>()) {
            let _ = std::fs::write(path, json);
        }
    }

    pub fn load_history(&mut self, path: &Path) {
        if let Ok(text) = std::fs::read_to_string(path) {
            if let Ok(entries) = serde_json::from_str::<Vec<HistoryEntry>>(&text) {
                self.history = entries.into_iter().take(self.history_limit).collect();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(id: u32, app: &str, urgency: Urgency, timeout: Option<u32>) -> Notification {
        Notification {
            id,
            app: app.into(),
            icon: String::new(),
            summary: "s".into(),
            body: "b".into(),
            actions: vec![],
            urgency,
            timeout_ms: timeout,
            progress: None,
            transient: false,
            resident: false,
            desktop_entry: None,
            image: None,
            created: Instant::now(),
            wall_time: 0,
        }
    }

    #[test]
    fn dnd_mute_and_expiry_policy() {
        let mut s = NotificationStore {
            default_timeout: Duration::from_millis(10),
            ..Default::default()
        };
        assert!(s.push(n(1, "a", Urgency::Normal, None)));
        s.dnd = true;
        assert!(!s.push(n(2, "a", Urgency::Normal, None)));
        assert!(s.push(n(3, "a", Urgency::Critical, None)));
        s.dnd = false;
        s.muted_apps.push("spam".into());
        assert!(!s.push(n(4, "Spam", Urgency::Normal, None)));
        assert_eq!(s.history.len(), 4);
        assert_eq!(s.unread, 4);
        std::thread::sleep(Duration::from_millis(20));
        let expired = s.expire(Instant::now());
        // The hidden ones (DND, mute) expire too, so their senders hear they were closed.
        assert_eq!(expired, vec![1, 2, 4]);
        assert_eq!(s.active.len(), 1);
        assert!(s.hidden.is_empty());
        assert!(s.dismiss(3));
        assert!(s.active.is_empty());
    }

    #[test]
    fn toasts_pushed_out_are_reported_evicted() {
        let mut s = NotificationStore {
            max_visible: 2,
            ..Default::default()
        };
        s.push(n(1, "a", Urgency::Normal, None));
        s.push(n(2, "a", Urgency::Critical, None));
        assert!(s.take_evicted().is_empty());
        s.push(n(3, "a", Urgency::Normal, None));
        // The oldest non-critical toast made room.
        assert_eq!(s.take_evicted(), vec![1]);
        assert!(s.take_evicted().is_empty());
        // A replacement is not an eviction.
        s.push(n(3, "a", Urgency::Normal, None));
        assert!(s.take_evicted().is_empty());
        assert_eq!(s.active.len(), 2);
    }

    #[test]
    fn hidden_notifications_can_be_closed_and_never_expiring_ones_stay() {
        let mut s = NotificationStore {
            dnd: true,
            history_limit: 2,
            ..Default::default()
        };
        assert!(!s.push(n(1, "a", Urgency::Normal, Some(0))));
        assert!(!s.push(n(2, "a", Urgency::Normal, Some(0))));
        assert!(s
            .expire(Instant::now() + Duration::from_secs(3600))
            .is_empty());
        // CloseNotification on a hidden one finds it.
        assert!(s.dismiss(1));
        assert!(!s.dismiss(1));
        // The hidden list is bounded; overflow is an eviction.
        s.push(n(3, "a", Urgency::Normal, Some(0)));
        s.push(n(4, "a", Urgency::Normal, Some(0)));
        assert_eq!(s.take_evicted(), vec![2]);
        assert_eq!(s.dismiss_all(), vec![3, 4]);
        // Local ids never collide with a hidden notification.
        s.push(n(0x7e00_0000, "a", Urgency::Normal, Some(0)));
        s.clear_history();
        assert_eq!(s.local_id(0x7e00_0000), 0x7e00_0001);
    }

    #[test]
    fn resident_flag_is_per_live_toast() {
        let mut s = NotificationStore::default();
        let mut player = n(1, "player", Urgency::Normal, None);
        player.resident = true;
        s.push(player);
        s.push(n(2, "mail", Urgency::Normal, None));
        assert!(s.is_resident(1));
        assert!(!s.is_resident(2));
        s.dismiss(1);
        assert!(!s.is_resident(1));
    }

    #[test]
    fn replacement_updates_history_instead_of_duplicating() {
        let mut s = NotificationStore::default();
        s.push(n(7, "player", Urgency::Normal, None));
        s.push(n(8, "mail", Urgency::Normal, None));
        let mut update = n(7, "player", Urgency::Normal, None);
        update.summary = "track 2".into();
        s.push(update);
        assert_eq!(s.history.len(), 2);
        assert_eq!(s.history[0].summary, "track 2");
        assert_eq!(s.history[1].id, 8);
        assert_eq!(s.unread, 2);
        assert_eq!(s.active.len(), 2);
        // Once read, a replacement is news again.
        s.mark_read();
        s.push(n(7, "player", Urgency::Normal, None));
        assert_eq!(s.history.len(), 2);
        assert_eq!(s.unread, 1);
    }

    #[test]
    fn ids_from_an_earlier_session_are_not_replaced() {
        let mut s = NotificationStore::default();
        s.history.push_back(HistoryEntry {
            id: 1,
            app: "old".into(),
            summary: "yesterday".into(),
            body: String::new(),
            urgency: Urgency::Normal,
            time: 0,
            image: None,
        });
        s.push(n(1, "new", Urgency::Normal, None));
        assert_eq!(s.history.len(), 2);
        assert_eq!(s.history[1].summary, "yesterday");
    }

    #[test]
    fn local_ids_stay_unique_with_a_full_history() {
        let mut s = NotificationStore {
            history_limit: 3,
            ..Default::default()
        };
        let base = 0x7e00_0000;
        let mut seen = HashSet::new();
        for _ in 0..10 {
            let id = s.local_id(base);
            assert!(seen.insert(id), "id {id:#x} reused");
            s.push(n(id, "Aetheris", Urgency::Critical, Some(0)));
        }
        assert_eq!(s.history.len(), 3);
        // Two live question toasts both survive: neither replaced the other.
        assert_eq!(s.active.len(), 4);
        // Never collides with an entry loaded from disk.
        let mut fresh = NotificationStore::default();
        fresh.history.push_back(HistoryEntry {
            id: base,
            app: "a".into(),
            summary: String::new(),
            body: String::new(),
            urgency: Urgency::Normal,
            time: 0,
            image: None,
        });
        assert_eq!(fresh.local_id(base), base + 1);
    }

    #[test]
    fn history_saves_image_refs_but_not_pixels() {
        use crate::image::{raw_to_rgba, NotifImage};
        let dir = std::env::temp_dir().join(format!("edex-notif-img-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("history.json");
        let mut s = NotificationStore::default();
        let mut a = n(1, "a", Urgency::Normal, None);
        a.image = Some(NotifImage::Ref("dialog-information".into()));
        let mut b = n(2, "b", Urgency::Normal, None);
        b.image = raw_to_rgba(1, 1, 3, false, 8, 3, &[1, 2, 3]).map(NotifImage::Raw);
        s.push(a);
        s.push(b);
        assert!(s.history[0].image.as_ref().is_some_and(NotifImage::is_raw));
        s.save_history(&path);
        let mut loaded = NotificationStore::default();
        loaded.load_history(&path);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(loaded.history.len(), 2);
        assert_eq!(loaded.history[0].image, None);
        assert_eq!(
            loaded.history[1].image,
            Some(NotifImage::Ref("dialog-information".into()))
        );
    }
}
