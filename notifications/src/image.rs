//! Notification images (spec 1.2 "Icons and Images"): the `image-data` / `image-path` hints,
//! `app_icon`, and the deprecated `image_data` / `image_path` / `icon_data` spellings.
//!
//! Raw pixel data is converted to straight-alpha RGBA8 here, on the D-Bus thread, and scaled
//! down to at most [`MAX_SIDE`] pixels per side so a notification never holds more than a small
//! thumbnail in memory (toasts and history rows draw it at 32-48 logical pixels).

use std::{
    collections::HashMap,
    hash::{Hash, Hasher},
    sync::Arc,
};

use serde::{Deserialize, Serialize};
use zbus::zvariant::{OwnedValue, Value};

/// Largest side of a stored raw image (physical pixels; enough for a 48 px slot at 2x).
pub const MAX_SIDE: u32 = 96;
/// Raw images wider or taller than this are refused instead of converted.
pub const MAX_INPUT_SIDE: u32 = 4096;

/// A converted raw image: RGBA8, straight alpha, `width * height * 4` bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
    /// Hash of the pixels, for caching the decoded texture once per distinct image.
    pub hash: u64,
}

/// The image a notification asked to show, in the spec's priority order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotifImage {
    /// Pixels sent inline (`image-data`, `image_data`, `icon_data`). Never saved to disk.
    #[serde(skip)]
    Raw(RawImage),
    /// A `file://` URI, an absolute path or an icon theme name (`image-path`, `app_icon`).
    Ref(String),
}

impl NotifImage {
    pub fn is_raw(&self) -> bool {
        matches!(self, NotifImage::Raw(_))
    }

    /// Stable key for this image's content: equal images share a cache entry, and a
    /// replacement notification with a different image gets a new one.
    pub fn cache_key(&self) -> u64 {
        match self {
            NotifImage::Raw(r) => r.hash,
            NotifImage::Ref(s) => {
                let mut h = std::collections::hash_map::DefaultHasher::new();
                s.hash(&mut h);
                h.finish()
            }
        }
    }
}

/// Pick the notification image from the hints and `app_icon`. Spec 1.2 order: `image-data`,
/// `image-path`, `app_icon`, then the deprecated `icon_data`. A hint that is present but
/// unusable (bad raw data) falls through to the next source.
pub fn from_hints(hints: &HashMap<String, OwnedValue>, app_icon: &str) -> Option<NotifImage> {
    let raw = |key: &str| hints.get(key).and_then(|v| raw_from_value(v));
    let path = |key: &str| match hints.get(key).map(|v| &**v) {
        Some(Value::Str(s)) => source_ref(s.as_str()),
        _ => None,
    };
    raw("image-data")
        .or_else(|| raw("image_data"))
        .map(NotifImage::Raw)
        .or_else(|| path("image-path"))
        .or_else(|| path("image_path"))
        .or_else(|| source_ref(app_icon))
        .or_else(|| raw("icon_data").map(NotifImage::Raw))
}

/// A path/URI/name source, or `None` when it is empty or uses a scheme other than `file://`.
fn source_ref(s: &str) -> Option<NotifImage> {
    let s = s.trim();
    if s.is_empty() || (s.contains("://") && !s.starts_with("file://")) {
        return None;
    }
    Some(NotifImage::Ref(s.to_string()))
}

/// Decode an `(iiibiiay)` image-data structure.
fn raw_from_value(v: &Value) -> Option<RawImage> {
    let Value::Structure(s) = v else {
        return None;
    };
    let f = s.fields();
    if f.len() != 7 {
        return None;
    }
    let int = |i: usize| match &f[i] {
        Value::I32(n) => Some(*n),
        _ => None,
    };
    let (w, h, stride) = (int(0)?, int(1)?, int(2)?);
    let has_alpha = matches!(f[3], Value::Bool(true));
    let (bits, channels) = (int(4)?, int(5)?);
    let Value::Array(a) = &f[6] else {
        return None;
    };
    // Validate the geometry before copying the bytes out of the D-Bus values.
    let need = needed_len(w, h, stride, bits, channels)?;
    let items = a.inner();
    if items.len() < need {
        return None;
    }
    let data: Vec<u8> = items[..need]
        .iter()
        .map(|v| match v {
            Value::U8(b) => Some(*b),
            _ => None,
        })
        .collect::<Option<_>>()?;
    raw_to_rgba(w, h, stride, has_alpha, bits, channels, &data)
}

/// Bytes a well-formed buffer needs: every row but the last padded to `stride`, the last one
/// at least `width * channels` (GdkPixbuf does not pad the last row).
fn needed_len(w: i32, h: i32, stride: i32, bits: i32, channels: i32) -> Option<usize> {
    if w <= 0 || h <= 0 || w as u32 > MAX_INPUT_SIDE || h as u32 > MAX_INPUT_SIDE {
        return None;
    }
    if bits != 8 || !(channels == 3 || channels == 4) {
        return None;
    }
    let row = w as usize * channels as usize;
    let stride = usize::try_from(stride).ok()?;
    if stride < row {
        return None;
    }
    stride.checked_mul(h as usize - 1)?.checked_add(row)
}

/// Convert raw image-data (`width`, `height`, `rowstride`, `has_alpha`, `bits_per_sample`,
/// `channels`, `data`) to straight-alpha RGBA, scaled down (box filter) to fit [`MAX_SIDE`].
/// Returns `None` for geometry the data cannot hold or formats other than 8-bit RGB/RGBA.
pub fn raw_to_rgba(
    width: i32,
    height: i32,
    rowstride: i32,
    has_alpha: bool,
    bits_per_sample: i32,
    channels: i32,
    data: &[u8],
) -> Option<RawImage> {
    let need = needed_len(width, height, rowstride, bits_per_sample, channels)?;
    if data.len() < need {
        return None;
    }
    let (w, h) = (width as usize, height as usize);
    let (stride, ch) = (rowstride as usize, channels as usize);
    // The channel count decides the layout; a fourth byte is only alpha when the sender says
    // so (spec: has_alpha and channels agree, but be lenient).
    let use_alpha = ch == 4 && has_alpha;
    let scale = (MAX_SIDE as f64 / w as f64)
        .min(MAX_SIDE as f64 / h as f64)
        .min(1.0);
    let tw = ((w as f64 * scale).round() as usize).max(1);
    let th = ((h as f64 * scale).round() as usize).max(1);
    let mut out = Vec::with_capacity(tw * th * 4);
    for ty in 0..th {
        let y0 = ty * h / th;
        let y1 = ((ty + 1) * h / th).max(y0 + 1);
        for tx in 0..tw {
            let x0 = tx * w / tw;
            let x1 = ((tx + 1) * w / tw).max(x0 + 1);
            // Average premultiplied colour so transparent pixels do not darken the edges.
            let (mut r, mut g, mut b, mut a, mut n) = (0u64, 0u64, 0u64, 0u64, 0u64);
            for y in y0..y1 {
                let row = &data[y * stride..];
                for x in x0..x1 {
                    let p = &row[x * ch..x * ch + ch];
                    let pa = if use_alpha { p[3] as u64 } else { 255 };
                    r += p[0] as u64 * pa;
                    g += p[1] as u64 * pa;
                    b += p[2] as u64 * pa;
                    a += pa;
                    n += 1;
                }
            }
            if a == 0 {
                out.extend_from_slice(&[0, 0, 0, 0]);
            } else {
                let c = |v: u64| ((v + a / 2) / a) as u8;
                out.extend_from_slice(&[c(r), c(g), c(b), ((a + n / 2) / n) as u8]);
            }
        }
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (tw, th).hash(&mut hasher);
    out.hash(&mut hasher);
    Some(RawImage {
        width: tw as u32,
        height: th as u32,
        rgba: out.into(),
        hash: hasher.finish(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::StructureBuilder;

    #[test]
    fn rgb_with_row_padding_converts_to_opaque_rgba() {
        // 2x2 RGB, rowstride 8 (2 bytes of padding per row; none after the last row).
        let data = [
            255, 0, 0, 0, 255, 0, 9, 9, //
            0, 0, 255, 10, 20, 30,
        ];
        let img = raw_to_rgba(2, 2, 8, false, 8, 3, &data).unwrap();
        assert_eq!((img.width, img.height), (2, 2));
        assert_eq!(
            &*img.rgba,
            &[255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 10, 20, 30, 255]
        );
    }

    #[test]
    fn alpha_is_kept_only_when_declared() {
        let data = [10, 20, 30, 40];
        let with = raw_to_rgba(1, 1, 4, true, 8, 4, &data).unwrap();
        assert_eq!(&*with.rgba, &[10, 20, 30, 40]);
        let without = raw_to_rgba(1, 1, 4, false, 8, 4, &data).unwrap();
        assert_eq!(&*without.rgba, &[10, 20, 30, 255]);
        assert_ne!(with.hash, without.hash);
    }

    #[test]
    fn malformed_raw_data_is_refused() {
        let px = vec![0u8; 64];
        // Too short for the declared geometry.
        assert!(raw_to_rgba(4, 4, 16, true, 8, 4, &px[..60]).is_none());
        // Stride smaller than a row.
        assert!(raw_to_rgba(4, 1, 8, true, 8, 4, &px).is_none());
        // Unsupported formats and sizes.
        assert!(raw_to_rgba(1, 1, 2, false, 16, 3, &px).is_none());
        assert!(raw_to_rgba(1, 1, 2, false, 8, 2, &px).is_none());
        assert!(raw_to_rgba(0, 1, 4, true, 8, 4, &px).is_none());
        assert!(raw_to_rgba(1, -1, 4, true, 8, 4, &px).is_none());
        assert!(raw_to_rgba(1, 1, -4, true, 8, 4, &px).is_none());
        assert!(raw_to_rgba(5000, 1, 20000, true, 8, 4, &px).is_none());
        // A huge stride cannot overflow the length check.
        assert!(raw_to_rgba(1, 4096, i32::MAX, true, 8, 4, &px).is_none());
    }

    #[test]
    fn large_images_are_scaled_down_with_alpha_weighting() {
        // 192x96: left half opaque white, right half fully transparent red.
        let (w, h) = (192usize, 96usize);
        let mut data = Vec::with_capacity(w * h * 4);
        for _ in 0..h {
            for x in 0..w {
                if x < w / 2 {
                    data.extend_from_slice(&[255, 255, 255, 255]);
                } else {
                    data.extend_from_slice(&[255, 0, 0, 0]);
                }
            }
        }
        let img = raw_to_rgba(w as i32, h as i32, (w * 4) as i32, true, 8, 4, &data).unwrap();
        assert_eq!((img.width, img.height), (96, 48));
        assert_eq!(img.rgba.len(), 96 * 48 * 4);
        assert_eq!(&img.rgba[..4], &[255, 255, 255, 255]);
        let last = img.rgba.len() - 4;
        assert_eq!(img.rgba[last + 3], 0);
    }

    fn image_value(w: i32, h: i32, alpha: bool, ch: i32, data: Vec<u8>) -> OwnedValue {
        let s = StructureBuilder::new()
            .add_field(w)
            .add_field(h)
            .add_field(w * ch)
            .add_field(alpha)
            .add_field(8i32)
            .add_field(ch)
            .add_field(data)
            .build()
            .unwrap();
        OwnedValue::try_from(Value::Structure(s)).unwrap()
    }

    fn str_value(s: &str) -> OwnedValue {
        OwnedValue::try_from(Value::from(s)).unwrap()
    }

    #[test]
    fn hints_follow_the_spec_priority() {
        let mut hints = HashMap::new();
        assert_eq!(from_hints(&hints, ""), None);
        assert_eq!(
            from_hints(&hints, "firefox"),
            Some(NotifImage::Ref("firefox".into()))
        );
        // Remote URIs are not fetched.
        assert_eq!(from_hints(&hints, "https://example.com/a.png"), None);

        hints.insert(
            "icon_data".into(),
            image_value(1, 1, false, 3, vec![1, 2, 3]),
        );
        assert_eq!(
            from_hints(&hints, "firefox"),
            Some(NotifImage::Ref("firefox".into()))
        );
        let Some(NotifImage::Raw(r)) = from_hints(&hints, "") else {
            panic!("icon_data used without app_icon");
        };
        assert_eq!(&*r.rgba, &[1, 2, 3, 255]);

        hints.insert("image_path".into(), str_value("file:///tmp/old.png"));
        assert_eq!(
            from_hints(&hints, "firefox"),
            Some(NotifImage::Ref("file:///tmp/old.png".into()))
        );
        hints.insert("image-path".into(), str_value("/tmp/new.png"));
        assert_eq!(
            from_hints(&hints, "firefox"),
            Some(NotifImage::Ref("/tmp/new.png".into()))
        );

        // Broken image-data falls through to the next source.
        hints.insert("image-data".into(), image_value(4, 4, true, 4, vec![0; 3]));
        assert_eq!(
            from_hints(&hints, "firefox"),
            Some(NotifImage::Ref("/tmp/new.png".into()))
        );
        hints.insert(
            "image-data".into(),
            image_value(1, 1, true, 4, vec![9, 8, 7, 6]),
        );
        let Some(NotifImage::Raw(r)) = from_hints(&hints, "firefox") else {
            panic!("image-data first");
        };
        assert_eq!(&*r.rgba, &[9, 8, 7, 6]);
    }

    #[test]
    fn cache_keys_differ_by_content() {
        let a = NotifImage::Ref("a".into());
        let b = NotifImage::Ref("b".into());
        assert_eq!(a.cache_key(), NotifImage::Ref("a".into()).cache_key());
        assert_ne!(a.cache_key(), b.cache_key());
    }
}
