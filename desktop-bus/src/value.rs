//! Lenient conversions from D-Bus variants. Clients disagree on integer widths and sometimes wrap
//! values in an extra variant, so every accessor accepts the reasonable spellings.

use std::collections::HashMap;

use zbus::zvariant::{OwnedValue, Value};

pub type Props = HashMap<String, OwnedValue>;

/// Strip any number of `Value::Value` wrappers.
pub fn unwrap<'a, 'b>(v: &'b Value<'a>) -> &'b Value<'a> {
    match v {
        Value::Value(inner) => unwrap(inner),
        other => other,
    }
}

pub fn string(v: &Value<'_>) -> Option<String> {
    match unwrap(v) {
        Value::Str(s) => Some(s.to_string()),
        Value::ObjectPath(p) => Some(p.to_string()),
        Value::Signature(s) => Some(s.to_string()),
        _ => None,
    }
}

pub fn boolean(v: &Value<'_>) -> Option<bool> {
    match unwrap(v) {
        Value::Bool(b) => Some(*b),
        other => int(other).map(|i| i != 0),
    }
}

pub fn int(v: &Value<'_>) -> Option<i64> {
    match unwrap(v) {
        Value::U8(i) => Some(i64::from(*i)),
        Value::I16(i) => Some(i64::from(*i)),
        Value::U16(i) => Some(i64::from(*i)),
        Value::I32(i) => Some(i64::from(*i)),
        Value::U32(i) => Some(i64::from(*i)),
        Value::I64(i) => Some(*i),
        Value::U64(i) => Some(i64::try_from(*i).unwrap_or(i64::MAX)),
        Value::F64(f) => Some(*f as i64),
        _ => None,
    }
}

pub fn float(v: &Value<'_>) -> Option<f64> {
    match unwrap(v) {
        Value::F64(f) => Some(*f),
        other => int(other).map(|i| i as f64),
    }
}

/// `as` (or a lone `s`, which some players send for `xesam:artist`).
pub fn strings(v: &Value<'_>) -> Vec<String> {
    match unwrap(v) {
        Value::Array(a) => a.inner().iter().filter_map(string).collect(),
        other => string(other).into_iter().collect(),
    }
}

/// `ay`.
pub fn bytes(v: &Value<'_>) -> Option<Vec<u8>> {
    match unwrap(v) {
        Value::Array(a) => Some(
            a.inner()
                .iter()
                .filter_map(|b| match b {
                    Value::U8(b) => Some(*b),
                    _ => None,
                })
                .collect(),
        ),
        _ => None,
    }
}

/// `a{sv}` as an owned map.
pub fn dict(v: &Value<'_>) -> Props {
    let mut out = Props::new();
    if let Value::Dict(d) = unwrap(v) {
        for (k, v) in d.iter() {
            if let (Some(k), Ok(v)) = (string(k), OwnedValue::try_from(unwrap(v))) {
                out.insert(k, v);
            }
        }
    }
    out
}

pub fn get_string(props: &Props, key: &str) -> Option<String> {
    props.get(key).and_then(|v| string(v))
}

pub fn get_bool(props: &Props, key: &str) -> Option<bool> {
    props.get(key).and_then(|v| boolean(v))
}

pub fn get_int(props: &Props, key: &str) -> Option<i64> {
    props.get(key).and_then(|v| int(v))
}

pub fn get_float(props: &Props, key: &str) -> Option<f64> {
    props.get(key).and_then(|v| float(v))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lenient_accessors() {
        assert_eq!(int(&Value::U64(5)), Some(5));
        assert_eq!(int(&Value::Value(Box::new(Value::I32(-3)))), Some(-3));
        assert_eq!(boolean(&Value::I32(1)), Some(true));
        assert_eq!(strings(&Value::from("solo")), vec!["solo".to_string()]);
        assert_eq!(
            strings(&Value::from(vec!["a", "b"])),
            vec!["a".to_string(), "b".to_string()]
        );
        assert_eq!(bytes(&Value::from(vec![1u8, 2])), Some(vec![1, 2]));
    }
}
