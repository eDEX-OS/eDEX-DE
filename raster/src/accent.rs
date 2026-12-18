//! Accent colour from an image ("Material You"-style, much simpler): a saturation-weighted hue
//! histogram picks the dominant vivid hue, and the result is lifted until it contrasts with the
//! theme background.

use ui::scene::ImageData;

fn rgb_to_hsv(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        60.0 * (((g - b) / d).rem_euclid(6.0))
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    let s = if max == 0.0 { 0.0 } else { d / max };
    (h, s, max)
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> [f32; 3] {
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [r + m, g + m, b + m]
}

/// The dominant vivid colour of `img` (sRGB 0..1), or `None` for a greyscale image.
pub fn accent_color(img: &ImageData) -> Option<[f32; 3]> {
    const BINS: usize = 36;
    let px = img.pixels();
    let n = (img.width() * img.height()) as usize;
    if n == 0 {
        return None;
    }
    let step = (n / 40_000).max(1);
    let mut weight = [0f32; BINS];
    let mut sum_s = [0f32; BINS];
    let mut sum_v = [0f32; BINS];
    let mut sum_h = [(0f32, 0f32); BINS];
    for i in (0..n).step_by(step) {
        let p = &px[i * 4..i * 4 + 4];
        if p[3] < 128 {
            continue;
        }
        let (h, s, v) = rgb_to_hsv(
            p[0] as f32 / 255.0,
            p[1] as f32 / 255.0,
            p[2] as f32 / 255.0,
        );
        if s < 0.2 || v < 0.15 {
            continue;
        }
        let w = s * s * v;
        let bin = ((h / 360.0 * BINS as f32) as usize).min(BINS - 1);
        weight[bin] += w;
        sum_s[bin] += s * w;
        sum_v[bin] += v * w;
        let rad = h.to_radians();
        sum_h[bin].0 += rad.cos() * w;
        sum_h[bin].1 += rad.sin() * w;
    }
    // Smooth across neighbouring bins so a hue split over two bins still wins.
    let (best, score) = (0..BINS)
        .map(|i| {
            (
                i,
                weight[i] + 0.5 * (weight[(i + BINS - 1) % BINS] + weight[(i + 1) % BINS]),
            )
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))?;
    if score <= 0.0 || weight[best] <= 0.0 {
        return None;
    }
    let w = weight[best];
    let h = sum_h[best]
        .1
        .atan2(sum_h[best].0)
        .to_degrees()
        .rem_euclid(360.0);
    let s = (sum_s[best] / w).clamp(0.55, 0.95);
    let v = (sum_v[best] / w).clamp(0.75, 1.0);
    Some(hsv_to_rgb(h, s, v))
}

fn lin(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// WCAG relative luminance of an sRGB colour.
pub fn luminance(c: [f32; 4]) -> f32 {
    0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
}

/// WCAG contrast ratio.
pub fn contrast(a: [f32; 4], b: [f32; 4]) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// Mix `fg` towards white (on a dark background) or black until it reaches `ratio` against `bg`.
pub fn ensure_contrast(fg: [f32; 4], bg: [f32; 4], ratio: f32) -> [f32; 4] {
    let target = if luminance(bg) < 0.5 { 1.0 } else { 0.0 };
    let mut c = fg;
    for _ in 0..40 {
        if contrast(c, bg) >= ratio {
            break;
        }
        for v in c.iter_mut().take(3) {
            *v += (target - *v) * 0.08;
        }
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(r: u8, g: u8, b: u8) -> ImageData {
        let mut px = Vec::new();
        for i in 0..64 * 64 {
            // A quarter grey, the rest the colour.
            if i % 4 == 0 {
                px.extend_from_slice(&[128, 128, 128, 255]);
            } else {
                px.extend_from_slice(&[r, g, b, 255]);
            }
        }
        ImageData::new(64, 64, px)
    }

    #[test]
    fn picks_the_vivid_hue() {
        let c = accent_color(&solid(200, 40, 40)).unwrap();
        assert!(c[0] > c[1] * 2.0 && c[0] > c[2] * 2.0, "{c:?}");
        let c = accent_color(&solid(30, 90, 220)).unwrap();
        assert!(c[2] > c[0] && c[2] > c[1], "{c:?}");
        assert!(accent_color(&solid(120, 120, 120)).is_none());
    }

    #[test]
    fn contrast_is_enforced() {
        let bg = [0.04, 0.055, 0.1, 1.0];
        let dim = [0.2, 0.1, 0.4, 1.0];
        assert!(contrast(dim, bg) < 4.5);
        let fixed = ensure_contrast(dim, bg, 4.5);
        assert!(contrast(fixed, bg) >= 4.5);
        // Tron cyan on the Tron background is already fine and stays put.
        let cyan = [0.0, 0.83, 1.0, 1.0];
        assert_eq!(ensure_contrast(cyan, bg, 4.5), cyan);
    }
}
