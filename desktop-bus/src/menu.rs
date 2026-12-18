//! `com.canonical.dbusmenu` layout model.

use std::{collections::HashMap, sync::Arc};

use serde::{Deserialize, Serialize};
use zbus::zvariant::{OwnedValue, Type, Value};

use crate::value;

pub const MENU_IFACE: &str = "com.canonical.dbusmenu";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MenuItemType {
    #[default]
    Standard,
    Separator,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToggleType {
    #[default]
    None,
    Checkmark,
    Radio,
}

/// A menu entry and its children (the root has id 0 and no label).
#[derive(Clone, Debug, PartialEq)]
pub struct MenuNode {
    pub id: i32,
    /// Label with mnemonic underscores removed (`__` becomes `_`).
    pub label: String,
    /// The character that followed the first single underscore, if any.
    pub mnemonic: Option<char>,
    pub enabled: bool,
    pub visible: bool,
    pub kind: MenuItemType,
    pub toggle_type: ToggleType,
    /// `toggle-state`: `Some(true)` on, `Some(false)` off, `None` indeterminate / not a toggle.
    pub toggle_state: Option<bool>,
    pub icon_name: Option<String>,
    /// PNG bytes from `icon-data`.
    pub icon_data: Option<Arc<[u8]>>,
    /// `children-display` is `submenu` (also true whenever `children` is non-empty).
    pub submenu: bool,
    pub children: Vec<MenuNode>,
}

impl MenuNode {
    pub fn new(id: i32) -> Self {
        Self {
            id,
            label: String::new(),
            mnemonic: None,
            enabled: true,
            visible: true,
            kind: MenuItemType::Standard,
            toggle_type: ToggleType::None,
            toggle_state: None,
            icon_name: None,
            icon_data: None,
            submenu: false,
            children: Vec::new(),
        }
    }

    pub fn find(&self, id: i32) -> Option<&MenuNode> {
        if self.id == id {
            return Some(self);
        }
        self.children.iter().find_map(|c| c.find(id))
    }

    pub fn find_mut(&mut self, id: i32) -> Option<&mut MenuNode> {
        if self.id == id {
            return Some(self);
        }
        self.children.iter_mut().find_map(|c| c.find_mut(id))
    }

    /// Set (`Some`) or reset to default (`None`) one property.
    pub(crate) fn set_prop(&mut self, key: &str, v: Option<&Value<'_>>) {
        match key {
            "label" => {
                let raw = v.and_then(value::string).unwrap_or_default();
                let (label, mnemonic) = strip_mnemonic(&raw);
                self.label = label;
                self.mnemonic = mnemonic;
            }
            "enabled" => self.enabled = v.and_then(value::boolean).unwrap_or(true),
            "visible" => self.visible = v.and_then(value::boolean).unwrap_or(true),
            "type" => {
                self.kind = match v.and_then(value::string).as_deref() {
                    Some("separator") => MenuItemType::Separator,
                    _ => MenuItemType::Standard,
                }
            }
            "toggle-type" => {
                self.toggle_type = match v.and_then(value::string).as_deref() {
                    Some("checkmark") => ToggleType::Checkmark,
                    Some("radio") => ToggleType::Radio,
                    _ => ToggleType::None,
                }
            }
            "toggle-state" => {
                self.toggle_state = match v.and_then(value::int) {
                    Some(0) => Some(false),
                    Some(1) => Some(true),
                    _ => None,
                }
            }
            "icon-name" => self.icon_name = v.and_then(value::string).filter(|s| !s.is_empty()),
            "icon-data" => {
                self.icon_data = v
                    .and_then(value::bytes)
                    .filter(|b| !b.is_empty())
                    .map(Into::into)
            }
            "children-display" => {
                self.submenu = v.and_then(value::string).as_deref() == Some("submenu")
                    || !self.children.is_empty()
            }
            _ => {}
        }
    }
}

/// Remove mnemonic markers: `_File` → (`File`, `F`), `a__b` → `a_b`.
pub fn strip_mnemonic(label: &str) -> (String, Option<char>) {
    let mut out = String::with_capacity(label.len());
    let mut mnemonic = None;
    let mut chars = label.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '_' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('_') => out.push('_'),
            Some(n) => {
                if mnemonic.is_none() {
                    mnemonic = Some(n);
                }
                out.push(n);
            }
            None => {}
        }
    }
    (out, mnemonic)
}

/// Wire form of a layout node, `(ia{sv}av)`; children are variants holding the same structure.
#[derive(Debug, Serialize, Deserialize, Type)]
pub struct RawLayout(
    pub i32,
    pub HashMap<String, OwnedValue>,
    pub Vec<OwnedValue>,
);

impl RawLayout {
    pub(crate) fn into_node(self) -> MenuNode {
        let mut node = MenuNode::new(self.0);
        node.children = self.2.iter().filter_map(|c| node_from_value(c)).collect();
        apply_props(&mut node, &self.1);
        node
    }
}

fn apply_props(node: &mut MenuNode, props: &HashMap<String, OwnedValue>) {
    for (k, v) in props {
        node.set_prop(k, Some(v));
    }
    if !node.children.is_empty() {
        node.submenu = true;
    }
}

fn node_from_value(v: &Value<'_>) -> Option<MenuNode> {
    let Value::Structure(s) = value::unwrap(v) else {
        return None;
    };
    let [id, props, children] = s.fields() else {
        return None;
    };
    let mut node = MenuNode::new(value::int(id)? as i32);
    if let Value::Array(children) = value::unwrap(children) {
        node.children = children
            .inner()
            .iter()
            .filter_map(node_from_value)
            .collect();
    }
    apply_props(&mut node, &value::dict(props));
    Some(node)
}

/// `ItemsPropertiesUpdated` payload: `a(ia{sv})` updated, `a(ias)` removed.
pub(crate) type UpdatedProps = Vec<(i32, HashMap<String, OwnedValue>)>;
pub(crate) type RemovedProps = Vec<(i32, Vec<String>)>;

pub(crate) fn apply_updates(root: &mut MenuNode, updated: &UpdatedProps, removed: &RemovedProps) {
    for (id, props) in updated {
        if let Some(n) = root.find_mut(*id) {
            for (k, v) in props {
                n.set_prop(k, Some(v));
            }
        }
    }
    for (id, keys) in removed {
        if let Some(n) = root.find_mut(*id) {
            for k in keys {
                n.set_prop(k, None);
            }
        }
    }
}

/// Kinds of `Event` sent to the menu owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuEventKind {
    Clicked,
    Hovered,
    Opened,
    Closed,
}

impl MenuEventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Clicked => "clicked",
            Self::Hovered => "hovered",
            Self::Opened => "opened",
            Self::Closed => "closed",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::StructureBuilder;

    #[test]
    fn mnemonics() {
        assert_eq!(strip_mnemonic("_File"), ("File".into(), Some('F')));
        assert_eq!(strip_mnemonic("Save _As"), ("Save As".into(), Some('A')));
        assert_eq!(strip_mnemonic("snake__case"), ("snake_case".into(), None));
        assert_eq!(strip_mnemonic("trailing_"), ("trailing".into(), None));
    }

    fn child(id: i32, props: &[(&str, Value<'static>)], children: Vec<OwnedValue>) -> OwnedValue {
        let props: HashMap<String, OwnedValue> = props
            .iter()
            .map(|(k, v)| (k.to_string(), OwnedValue::try_from(v.clone()).unwrap()))
            .collect();
        let s = StructureBuilder::new()
            .add_field(id)
            .add_field(props)
            .add_field(children)
            .build()
            .unwrap();
        OwnedValue::try_from(Value::from(s)).unwrap()
    }

    #[test]
    fn parses_layout_and_updates() {
        let sub = child(3, &[("label", Value::from("_Inner"))], vec![]);
        let raw = RawLayout(
            0,
            HashMap::new(),
            vec![
                child(
                    1,
                    &[
                        ("label", Value::from("_Open")),
                        ("toggle-type", Value::from("checkmark")),
                        ("toggle-state", Value::I32(1)),
                    ],
                    vec![],
                ),
                child(2, &[("type", Value::from("separator"))], vec![]),
                child(
                    4,
                    &[
                        ("label", Value::from("More")),
                        ("children-display", Value::from("submenu")),
                        ("enabled", Value::Bool(false)),
                    ],
                    vec![sub],
                ),
            ],
        );
        let mut root = raw.into_node();
        assert_eq!(root.children.len(), 3);
        assert!(root.submenu);
        let open = &root.children[0];
        assert_eq!(open.label, "Open");
        assert_eq!(open.toggle_type, ToggleType::Checkmark);
        assert_eq!(open.toggle_state, Some(true));
        assert_eq!(root.children[1].kind, MenuItemType::Separator);
        let more = &root.children[2];
        assert!(more.submenu && !more.enabled);
        assert_eq!(more.children[0].label, "Inner");

        let mut upd = HashMap::new();
        upd.insert(
            "label".to_string(),
            OwnedValue::try_from(Value::from("Close")).unwrap(),
        );
        apply_updates(
            &mut root,
            &vec![(1, upd)],
            &vec![(4, vec!["enabled".to_string()])],
        );
        assert_eq!(root.find(1).unwrap().label, "Close");
        assert!(root.find(4).unwrap().enabled);
    }
}
