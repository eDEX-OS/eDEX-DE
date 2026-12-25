//! Image loading for the shell: PNG/JPEG decoding and SVG rasterisation into
//! [`ui::scene::ImageData`] (RGBA8, sRGB, straight alpha).
//!
//! This lives in its own crate so that `ui` stays a pure data crate (no decoders) and `renderer`
//! stays a pure GPU crate. Everything here is CPU-only and blocking: call it from a worker thread
//! for wallpapers, then hand the `Arc<ImageData>` to the scene.

pub mod accent;
pub use accent::{accent_color, contrast, ensure_contrast};

use std::io::Cursor;
use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use image::imageops::FilterType;
use image::{DynamicImage, ImageDecoder, ImageReader};
use resvg::{tiny_skia, usvg};
use ui::scene::ImageData;

/// Size limit applied after decoding. Images are only ever scaled **down**, preserving aspect.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Limit {
    /// Keep the decoded size.
    #[default]
    None,
    /// Scale down so the image fits inside `w`×`h` (icons, thumbnails).
    Within(u32, u32),
    /// Scale down to the smallest size that still covers `w`×`h` (wallpapers drawn with
    /// `ImageFit::Cover`): no visible quality loss, much less VRAM for 4K+/photo sources.
    Cover(u32, u32),
}

impl Limit {
    /// Target size for a `w`×`h` source, or `None` when no scaling is needed.
    pub fn target(self, w: u32, h: u32) -> Option<(u32, u32)> {
        if w == 0 || h == 0 {
            return None;
        }
        let scale = match self {
            Limit::None => return None,
            Limit::Within(mw, mh) => (mw as f64 / w as f64).min(mh as f64 / h as f64),
            Limit::Cover(mw, mh) => (mw as f64 / w as f64).max(mh as f64 / h as f64),
        };
        if scale >= 1.0 {
            return None;
        }
        let tw = ((w as f64 * scale).round() as u32).max(1);
        let th = ((h as f64 * scale).round() as u32).max(1);
        Some((tw, th))
    }
}

fn to_image_data(img: DynamicImage, limit: Limit) -> ImageData {
    let img = match limit.target(img.width(), img.height()) {
        Some((w, h)) => img.resize_exact(w, h, FilterType::Triangle),
        None => img,
    };
    let rgba = img.into_rgba8();
    let (w, h) = rgba.dimensions();
    ImageData::new(w, h, rgba.into_raw())
}

/// Decode PNG or JPEG bytes (format sniffed from the content), honouring EXIF orientation.
pub fn decode(bytes: &[u8], limit: Limit) -> Result<ImageData> {
    let reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .context("reading image header")?;
    let mut decoder = reader.into_decoder().context("unsupported image format")?;
    let orientation = decoder.orientation().ok();
    let mut img = DynamicImage::from_decoder(decoder).context("decoding image")?;
    if let Some(o) = orientation {
        img.apply_orientation(o);
    }
    Ok(to_image_data(img, limit))
}

fn looks_like_svg(path: &Path, bytes: &[u8]) -> bool {
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("svg"))
    {
        return true;
    }
    let head = &bytes[..bytes.len().min(512)];
    let text = String::from_utf8_lossy(head);
    let t = text.trim_start_matches('\u{feff}').trim_start();
    t.starts_with("<svg") || (t.starts_with("<?xml") && text.contains("<svg"))
}

/// Load an image file. PNG/JPEG are decoded and scaled down to the limit; SVGs are rendered at
/// exactly the limit's scale (up or down; intrinsic size with [`Limit::None`]).
pub fn load(path: &Path, limit: Limit) -> Result<ImageData> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    if looks_like_svg(path, &bytes) {
        return render_svg_limited(&bytes, limit)
            .with_context(|| format!("rendering {}", path.display()));
    }
    decode(&bytes, limit).with_context(|| format!("decoding {}", path.display()))
}

/// Load a wallpaper for an output of `width`×`height` physical pixels, downscaled so that it
/// still covers the output (draw it with `ImageOptions::wallpaper()`).
pub fn load_wallpaper(path: &Path, width: u32, height: u32) -> Result<ImageData> {
    load(path, Limit::Cover(width.max(1), height.max(1)))
}

/// Load an icon (PNG, JPEG or SVG, e.g. from `launcher::icons::lookup_icon`) at `size`×`size`
/// physical pixels at most. SVGs are rendered onto a `size`×`size` canvas (centered, aspect
/// kept); raster icons are only scaled down.
pub fn load_icon(path: &Path, size: u32) -> Result<ImageData> {
    let size = size.max(1);
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    if looks_like_svg(path, &bytes) {
        return rasterize_svg(&bytes, size)
            .with_context(|| format!("rendering {}", path.display()));
    }
    decode(&bytes, Limit::Within(size, size))
        .with_context(|| format!("decoding {}", path.display()))
}

/// Largest canvas side an SVG is rendered at. SVGs declare arbitrary intrinsic sizes (and a
/// tall, thin one scaled to cover a screen gets enormous), so without a cap a single file could
/// ask for a multi-gigabyte pixmap and abort the shell on allocation failure. Larger requests
/// are scaled down, keeping the aspect ratio; the GPU texture limit is usually this size anyway.
pub const MAX_SVG_SIDE: u32 = 8192;

/// Canvas size for an SVG of `sw`×`sh` drawn at `scale`, capped to [`MAX_SVG_SIDE`] per side.
fn svg_canvas(sw: f32, sh: f32, scale: f32) -> (u32, u32) {
    let (mut w, mut h) = (sw as f64 * scale as f64, sh as f64 * scale as f64);
    if !w.is_finite() || !h.is_finite() {
        (w, h) = (sw as f64, sh as f64);
    }
    let longest = w.max(h);
    if longest > MAX_SVG_SIDE as f64 {
        let k = MAX_SVG_SIDE as f64 / longest;
        w *= k;
        h *= k;
    }
    let side = |v: f64| (v.round() as u32).clamp(1, MAX_SVG_SIDE);
    (side(w), side(h))
}

/// Rasterise an SVG onto a transparent `size`×`size` canvas, scaled to fit and centered.
pub fn rasterize_svg(data: &[u8], size: u32) -> Result<ImageData> {
    let size = size.clamp(1, MAX_SVG_SIDE);
    render_svg(data, size, size)
}

fn parse_svg(data: &[u8]) -> Result<(usvg::Tree, f32, f32)> {
    let tree = usvg::Tree::from_data(data, &usvg::Options::default())
        .map_err(|e| anyhow!("invalid SVG: {e}"))?;
    let size = tree.size();
    let (sw, sh) = (size.width(), size.height());
    if sw <= 0.0 || sh <= 0.0 {
        bail!("SVG has an empty size");
    }
    Ok((tree, sw, sh))
}

/// Render an SVG scaled to the limit (vectors scale up as well as down): `Within` fits inside,
/// `Cover` covers, `None` uses the intrinsic size. The canvas is the scaled image size.
fn render_svg_limited(data: &[u8], limit: Limit) -> Result<ImageData> {
    let (tree, sw, sh) = parse_svg(data)?;
    let scale = match limit {
        Limit::None => 1.0,
        Limit::Within(w, h) => (w as f32 / sw).min(h as f32 / sh),
        Limit::Cover(w, h) => (w as f32 / sw).max(h as f32 / sh),
    };
    let (w, h) = svg_canvas(sw, sh, scale);
    render_tree(&tree, (sw, sh), w, h)
}

/// Render an SVG into a `w`×`h` canvas, scaled to fit and centered.
fn render_svg(data: &[u8], w: u32, h: u32) -> Result<ImageData> {
    let (tree, sw, sh) = parse_svg(data)?;
    render_tree(&tree, (sw, sh), w, h)
}

fn render_tree(tree: &usvg::Tree, (sw, sh): (f32, f32), w: u32, h: u32) -> Result<ImageData> {
    let mut pixmap =
        tiny_skia::Pixmap::new(w, h).ok_or_else(|| anyhow!("invalid canvas {w}x{h}"))?;
    let scale = (w as f32 / sw).min(h as f32 / sh);
    let dx = (w as f32 - sw * scale) * 0.5;
    let dy = (h as f32 - sh * scale) * 0.5;
    let transform = tiny_skia::Transform::from_scale(scale, scale).post_translate(dx, dy);
    resvg::render(tree, transform, &mut pixmap.as_mut());
    // tiny-skia stores premultiplied RGBA; ImageData is straight alpha.
    let mut out = Vec::with_capacity(w as usize * h as usize * 4);
    for p in pixmap.pixels() {
        let c = p.demultiply();
        out.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
    }
    Ok(ImageData::new(w, h, out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, RgbaImage};

    fn png_bytes(img: &RgbaImage) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, ImageFormat::Png).unwrap();
        out.into_inner()
    }

    fn gradient(w: u32, h: u32) -> RgbaImage {
        RgbaImage::from_fn(w, h, |x, y| {
            image::Rgba([
                (x * 7) as u8,
                (y * 11) as u8,
                (x + y) as u8,
                (255 - x) as u8,
            ])
        })
    }

    #[test]
    fn png_round_trip() {
        let src = gradient(13, 7);
        let img = decode(&png_bytes(&src), Limit::None).unwrap();
        assert_eq!((img.width(), img.height()), (13, 7));
        assert_eq!(img.pixels(), src.as_raw().as_slice());
        // Same pixels, same id; the id survives a second decode.
        let again = decode(&png_bytes(&src), Limit::None).unwrap();
        assert_eq!(img.id(), again.id());
    }

    #[test]
    fn jpeg_decodes() {
        let src = image::RgbImage::from_pixel(16, 8, image::Rgb([200, 40, 40]));
        let mut out = Cursor::new(Vec::new());
        src.write_to(&mut out, ImageFormat::Jpeg).unwrap();
        let img = decode(&out.into_inner(), Limit::None).unwrap();
        assert_eq!((img.width(), img.height()), (16, 8));
        let p = &img.pixels()[..4];
        assert!(p[0] > 180 && p[1] < 70 && p[3] == 255, "{p:?}");
    }

    #[test]
    fn limit_math() {
        assert_eq!(Limit::None.target(4000, 3000), None);
        assert_eq!(Limit::Within(64, 64).target(32, 16), None);
        assert_eq!(Limit::Within(64, 64).target(256, 128), Some((64, 32)));
        // 6000x4000 photo on a 1920x1080 output: height 1280 still covers 1080 at width 1920.
        assert_eq!(
            Limit::Cover(1920, 1080).target(6000, 4000),
            Some((1920, 1280))
        );
        // Ultra-wide source on a 16:9 output: height is the binding side.
        assert_eq!(
            Limit::Cover(1920, 1080).target(7680, 2160),
            Some((3840, 1080))
        );
        assert_eq!(Limit::Cover(1920, 1080).target(1920, 1080), None);
        assert_eq!(Limit::Within(10, 10).target(0, 5), None);
    }

    #[test]
    fn wallpaper_and_icon_are_downscaled() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wall.png");
        std::fs::write(&path, png_bytes(&gradient(200, 100))).unwrap();
        let wall = load_wallpaper(&path, 50, 50).unwrap();
        assert_eq!((wall.width(), wall.height()), (100, 50));
        let icon = load_icon(&path, 32).unwrap();
        assert_eq!((icon.width(), icon.height()), (32, 16));
        assert!(load(&dir.path().join("missing.png"), Limit::None).is_err());
    }

    const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="20" viewBox="0 0 10 20">
        <rect width="10" height="20" fill="#ff0000"/></svg>"##;

    #[test]
    fn svg_rasterises_centered_at_requested_size() {
        let img = rasterize_svg(SVG.as_bytes(), 40).unwrap();
        assert_eq!((img.width(), img.height()), (40, 40));
        let px = |x: usize, y: usize| {
            let o = (y * 40 + x) * 4;
            &img.pixels()[o..o + 4]
        };
        // 10x20 scaled by 2 → 20x40 centered horizontally (x 10..30).
        assert_eq!(px(20, 20), &[255, 0, 0, 255]);
        assert_eq!(px(2, 20)[3], 0);
        assert_eq!(px(37, 20)[3], 0);

        let dir = tempfile::tempdir().unwrap();
        // Content sniffing works without the .svg extension too.
        let path = dir.path().join("icon");
        std::fs::write(&path, SVG).unwrap();
        let icon = load_icon(&path, 24).unwrap();
        assert_eq!((icon.width(), icon.height()), (24, 24));
        let intrinsic = load(&path, Limit::None).unwrap();
        assert_eq!((intrinsic.width(), intrinsic.height()), (10, 20));
        let within = load(&path, Limit::Within(100, 100)).unwrap();
        assert_eq!((within.width(), within.height()), (50, 100));
        let cover = load(&path, Limit::Cover(100, 100)).unwrap();
        assert_eq!((cover.width(), cover.height()), (100, 200));
    }

    #[test]
    fn svg_canvas_is_capped() {
        assert_eq!(svg_canvas(10.0, 20.0, 2.0), (20, 40));
        assert_eq!(svg_canvas(100_000.0, 50_000.0, 1.0), (8192, 4096));
        assert_eq!(svg_canvas(1.0, 20_000.0, 1920.0), (1, 8192));
        assert_eq!(svg_canvas(1e30, 1e30, 1e30), (8192, 8192));

        // A thin SVG wallpaper scaled to cover a screen would need a 1920x38_400_000 canvas
        // (~295 GB); it must render capped instead of aborting on allocation failure.
        let thin = r##"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="20000">
            <rect width="1" height="20000" fill="#00ff00"/></svg>"##;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("thin.svg");
        std::fs::write(&path, thin).unwrap();
        let img = load_wallpaper(&path, 1920, 1080).unwrap();
        assert_eq!((img.width(), img.height()), (1, 8192));
        let wide = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100000" height="2">
            <rect width="100000" height="2" fill="#00ff00"/></svg>"##;
        std::fs::write(&path, wide).unwrap();
        let img = load(&path, Limit::None).unwrap();
        assert_eq!((img.width(), img.height()), (8192, 1));
    }

    #[test]
    fn invalid_data_is_an_error() {
        assert!(decode(b"not an image", Limit::None).is_err());
        assert!(rasterize_svg(b"<svg", 16).is_err());
    }
}
