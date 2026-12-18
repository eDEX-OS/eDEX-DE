//! StatusNotifierItem tray: item model, property parsing and the `org.kde.StatusNotifierWatcher`
//! object we serve when no other watcher owns the name.

use std::sync::{Arc, Mutex};

use zbus::{interface, message::Header, object_server::SignalEmitter, zvariant::Value};

use crate::{
    value::{self, Props},
    worker::Input,
};

pub const WATCHER_NAME: &str = "org.kde.StatusNotifierWatcher";
pub const WATCHER_PATH: &str = "/StatusNotifierWatcher";
pub const WATCHER_IFACE: &str = "org.kde.StatusNotifierWatcher";
pub const ITEM_IFACE: &str = "org.kde.StatusNotifierItem";
pub const DEFAULT_ITEM_PATH: &str = "/StatusNotifierItem";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ItemStatus {
    Passive,
    #[default]
    Active,
    NeedsAttention,
}

impl ItemStatus {
    pub fn parse(s: &str) -> Self {
        match s {
            "Passive" => Self::Passive,
            "NeedsAttention" => Self::NeedsAttention,
            _ => Self::Active,
        }
    }
}

/// An icon converted to straight RGBA8, row-major, `width * height * 4` bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pixmap {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
}

/// One tray item.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrayItem {
    /// Registration key, `<bus name><object path>` (e.g. `:1.42/StatusNotifierItem`). Used to
    /// address commands.
    pub service: String,
    /// `Id`: application-chosen stable identifier.
    pub id: String,
    pub category: String,
    pub title: String,
    pub status: ItemStatus,
    pub icon_name: String,
    /// Extra icon theme directory to search for `icon_name`.
    pub icon_theme_path: String,
    /// Best-sized `IconPixmap`, if the item sends pixels.
    pub icon: Option<Pixmap>,
    pub attention_icon_name: String,
    pub attention_icon: Option<Pixmap>,
    pub overlay_icon_name: String,
    pub tooltip_title: String,
    pub tooltip_body: String,
    /// `com.canonical.dbusmenu` object path, if the item exports a menu.
    pub menu: Option<String>,
    /// The item only supports a menu: show it on primary click instead of `Activate`.
    pub item_is_menu: bool,
}

impl TrayItem {
    /// Apply a `GetAll(org.kde.StatusNotifierItem)` result (or a subset of it).
    pub(crate) fn apply(&mut self, props: &Props, icon_size: u32) {
        let strings: [(&str, &mut String); 7] = [
            ("Id", &mut self.id),
            ("Category", &mut self.category),
            ("Title", &mut self.title),
            ("IconName", &mut self.icon_name),
            ("IconThemePath", &mut self.icon_theme_path),
            ("AttentionIconName", &mut self.attention_icon_name),
            ("OverlayIconName", &mut self.overlay_icon_name),
        ];
        for (key, slot) in strings {
            if let Some(s) = value::get_string(props, key) {
                *slot = s;
            }
        }
        if let Some(s) = value::get_string(props, "Status") {
            self.status = ItemStatus::parse(&s);
        }
        if let Some(v) = props.get("IconPixmap") {
            self.icon = best_pixmap(&parse_pixmaps(v), icon_size);
        }
        if let Some(v) = props.get("AttentionIconPixmap") {
            self.attention_icon = best_pixmap(&parse_pixmaps(v), icon_size);
        }
        if let Some(v) = props.get("ToolTip") {
            let (title, body) = parse_tooltip(v);
            self.tooltip_title = title;
            self.tooltip_body = body;
        }
        if let Some(m) = value::get_string(props, "Menu") {
            self.menu = Some(m).filter(|m| !m.is_empty() && m != "/");
        }
        if let Some(b) = value::get_bool(props, "ItemIsMenu") {
            self.item_is_menu = b;
        }
    }
}

/// Snapshot of the tray.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrayState {
    /// Items in registration order.
    pub items: Vec<TrayItem>,
    /// True when we serve `org.kde.StatusNotifierWatcher`; false when another watcher (e.g.
    /// Plasma) owns it and we only act as a host.
    pub owns_watcher: bool,
}

/// Raw `(width, height, ARGB32 big-endian bytes)` triple.
pub(crate) type RawPixmap = (i32, i32, Vec<u8>);

/// `a(iiay)`.
pub(crate) fn parse_pixmaps(v: &Value<'_>) -> Vec<RawPixmap> {
    let Value::Array(arr) = value::unwrap(v) else {
        return Vec::new();
    };
    arr.inner()
        .iter()
        .filter_map(|e| match value::unwrap(e) {
            Value::Structure(s) => match s.fields() {
                [w, h, data] => Some((
                    value::int(w)? as i32,
                    value::int(h)? as i32,
                    value::bytes(data)?,
                )),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// Choose the smallest pixmap at least `target` pixels on its short side, else the largest, and
/// convert it from ARGB32 in network byte order to RGBA8.
pub fn best_pixmap(pixmaps: &[RawPixmap], target: u32) -> Option<Pixmap> {
    let valid = pixmaps
        .iter()
        .filter(|(w, h, data)| *w > 0 && *h > 0 && data.len() == (*w as usize) * (*h as usize) * 4);
    let mut best: Option<&RawPixmap> = None;
    for p in valid {
        let side = p.0.min(p.1) as u32;
        best = Some(match best {
            None => p,
            Some(b) => {
                let bside = b.0.min(b.1) as u32;
                match (side >= target, bside >= target) {
                    (true, true) if side < bside => p,
                    (true, false) => p,
                    (false, false) if side > bside => p,
                    _ => b,
                }
            }
        });
    }
    let (w, h, data) = best?;
    let mut rgba = Vec::with_capacity(data.len());
    for [a, r, g, b] in data.as_chunks::<4>().0 {
        rgba.extend_from_slice(&[*r, *g, *b, *a]);
    }
    Some(Pixmap {
        width: *w as u32,
        height: *h as u32,
        rgba: rgba.into(),
    })
}

/// `(sa(iiay)ss)` → (title, description).
fn parse_tooltip(v: &Value<'_>) -> (String, String) {
    match value::unwrap(v) {
        Value::Structure(s) => match s.fields() {
            [_, _, title, body] => (
                value::string(title).unwrap_or_default(),
                value::string(body).unwrap_or_default(),
            ),
            _ => Default::default(),
        },
        _ => Default::default(),
    }
}

/// Split a registered service string into (bus name, object path).
///
/// Accepts `bus`, `bus/path` (what watchers publish) and a bare object path (Ayatana-style
/// registration, where the bus name is the caller).
pub fn split_service(service: &str, sender: Option<&str>) -> Option<(String, String)> {
    if service.starts_with('/') {
        return Some((sender?.to_string(), service.to_string()));
    }
    let (bus, path) = match service.find('/') {
        Some(i) => (&service[..i], &service[i..]),
        None => (service, DEFAULT_ITEM_PATH),
    };
    if bus.is_empty() {
        return None;
    }
    Some((bus.to_string(), path.to_string()))
}

/// Canonical registration key.
pub fn service_key(bus: &str, path: &str) -> String {
    format!("{bus}{path}")
}

/// Shared list behind `RegisteredStatusNotifierItems`.
pub(crate) type Registered = Arc<Mutex<Vec<String>>>;

/// The `org.kde.StatusNotifierWatcher` object. It records registrations synchronously (so the
/// property is immediately consistent) and hands them to the worker for validation.
pub(crate) struct Watcher {
    pub registered: Registered,
    pub tx: async_channel::Sender<Input>,
}

#[interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    async fn register_status_notifier_item(
        &self,
        service: String,
        #[zbus(header)] header: Header<'_>,
    ) -> zbus::fdo::Result<()> {
        let sender = header.sender().map(|s| s.to_string());
        let (bus, path) = split_service(&service, sender.as_deref())
            .ok_or_else(|| zbus::fdo::Error::InvalidArgs(format!("bad service {service:?}")))?;
        let key = service_key(&bus, &path);
        {
            let mut list = self.registered.lock().unwrap();
            if !list.contains(&key) {
                list.push(key);
            }
        }
        let _ = self.tx.try_send(Input::ItemRegistered { bus, path });
        Ok(())
    }

    async fn register_status_notifier_host(&self, service: String) {
        let _ = self.tx.try_send(Input::HostRegistered(service));
    }

    #[zbus(property)]
    async fn registered_status_notifier_items(&self) -> Vec<String> {
        self.registered.lock().unwrap().clone()
    }

    #[zbus(property)]
    async fn is_status_notifier_host_registered(&self) -> bool {
        true
    }

    #[zbus(property)]
    async fn protocol_version(&self) -> i32 {
        0
    }

    #[zbus(signal)]
    pub async fn status_notifier_item_registered(
        emitter: &SignalEmitter<'_>,
        service: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    pub async fn status_notifier_item_unregistered(
        emitter: &SignalEmitter<'_>,
        service: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    pub async fn status_notifier_host_registered(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    pub async fn status_notifier_host_unregistered(emitter: &SignalEmitter<'_>)
        -> zbus::Result<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_services() {
        assert_eq!(
            split_service(":1.4/StatusNotifierItem", None),
            Some((":1.4".into(), "/StatusNotifierItem".into()))
        );
        assert_eq!(
            split_service("org.kde.StatusNotifierItem-12-1", None),
            Some((
                "org.kde.StatusNotifierItem-12-1".into(),
                "/StatusNotifierItem".into()
            ))
        );
        assert_eq!(
            split_service("/org/ayatana/NotificationItem/x", Some(":1.9")),
            Some((":1.9".into(), "/org/ayatana/NotificationItem/x".into()))
        );
        assert_eq!(split_service("/x", None), None);
    }

    #[test]
    fn picks_pixmap_and_converts_argb() {
        let px = |n: i32, argb: [u8; 4]| (n, n, argb.repeat((n * n) as usize));
        let list = vec![
            px(16, [255, 1, 2, 3]),
            px(32, [128, 10, 20, 30]),
            px(64, [0, 0, 0, 0]),
            (8, 8, vec![0; 3]), // malformed
        ];
        let p = best_pixmap(&list, 24).unwrap();
        assert_eq!((p.width, p.height), (32, 32));
        assert_eq!(&p.rgba[..4], &[10, 20, 30, 128]);
        // Nothing big enough: take the largest.
        let p = best_pixmap(&list[..2], 48).unwrap();
        assert_eq!(p.width, 32);
        // Exact match wins.
        assert_eq!(best_pixmap(&list, 16).unwrap().width, 16);
        assert_eq!(best_pixmap(&list[3..], 16), None);
    }
}
