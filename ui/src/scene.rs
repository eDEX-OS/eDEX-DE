//! Render-agnostic description of a frame: rectangles, images, text runs and effects.

use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use crate::geometry::{Color, Rect};

/// How a rectangle instance is shaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum RectKind {
    /// Filled rectangle with an optional border and glow.
    Plain = 0,
    /// Beveled key cap (octagonal cut corners).
    KeyCap = 1,
    /// Filled circle inscribed in the rectangle.
    Circle = 2,
    /// Hexagon inscribed in the rectangle (flat top).
    Hexagon = 3,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RectInstance {
    pub rect: Rect,
    pub fill: Color,
    pub border: Color,
    pub border_width: f32,
    pub radius: f32,
    /// 0..=1 glow intensity applied to the border.
    pub glow: f32,
    pub kind: RectKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextSpan {
    pub text: String,
    pub color: Color,
    pub bold: bool,
    pub italic: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextSpec {
    /// Bounds in logical pixels; text is clipped to this rectangle.
    pub bounds: Rect,
    pub size: f32,
    pub line_height: f32,
    pub spans: Vec<TextSpan>,
    pub align: Align,
    pub wrap: bool,
    pub mono: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scanlines {
    pub color: Color,
    pub intensity: f32,
}

/// Decoded raster image shared between the UI model and the renderer.
///
/// Pixels are **RGBA8, sRGB-encoded, straight (non-premultiplied) alpha**, row-major with no
/// padding (`pixels.len() == width * height * 4`). That is what PNG/JPEG decoders produce; the
/// renderer premultiplies on upload.
///
/// `id` identifies the content: the renderer keys its texture cache by it, and two `ImageData`
/// with the same id are assumed to hold the same pixels. [`ImageData::new`] derives it from a hash
/// of the dimensions and pixels; [`ImageData::with_id`] lets callers that already have a stable key
/// (for example a hash of a path and its mtime) skip hashing. Content hashes are only stable within
/// one process; do not persist them.
#[derive(Clone)]
pub struct ImageData {
    id: u64,
    width: u32,
    height: u32,
    pixels: Arc<[u8]>,
}

impl ImageData {
    /// Wrap RGBA8 straight-alpha pixels; the id is a content hash.
    ///
    /// Panics if `pixels.len() != width * height * 4`.
    pub fn new(width: u32, height: u32, pixels: impl Into<Arc<[u8]>>) -> Self {
        let pixels = pixels.into();
        let mut h = std::collections::hash_map::DefaultHasher::new();
        width.hash(&mut h);
        height.hash(&mut h);
        h.write(&pixels);
        Self::with_id(h.finish(), width, height, pixels)
    }

    /// Wrap RGBA8 straight-alpha pixels with a caller-chosen id (must be unique per content).
    ///
    /// Panics if `pixels.len() != width * height * 4`.
    pub fn with_id(id: u64, width: u32, height: u32, pixels: impl Into<Arc<[u8]>>) -> Self {
        let pixels = pixels.into();
        assert_eq!(
            pixels.len(),
            width as usize * height as usize * 4,
            "ImageData: pixel buffer does not match {width}x{height} RGBA8"
        );
        Self {
            id,
            width,
            height,
            pixels,
        }
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// RGBA8, sRGB, straight alpha, `width * 4` bytes per row.
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// True when every pixel is fully opaque.
    pub fn is_opaque(&self) -> bool {
        self.pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 255)
    }
}

impl PartialEq for ImageData {
    /// Images compare by id (content identity), not by pixels.
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl fmt::Debug for ImageData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "ImageData {{ id: {:#018x}, {}x{} }}",
            self.id, self.width, self.height
        )
    }
}

/// How an image is mapped onto its destination rectangle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImageFit {
    /// Scale uniformly to fill the rectangle, cropping the overflow (centered).
    Cover,
    /// Scale uniformly to fit inside the rectangle, centered (letterboxed).
    #[default]
    Contain,
    /// Scale each axis independently to exactly fill the rectangle.
    Stretch,
}

impl ImageFit {
    /// Resolve the fit for an image of `img_w`×`img_h` pixels into `rect`.
    ///
    /// Returns the rectangle actually covered on screen and the texture coordinates
    /// `[u0, v0, u1, v1]` (0..=1) sampled across it. `None` if nothing would be drawn.
    pub fn resolve(self, rect: Rect, img_w: u32, img_h: u32) -> Option<(Rect, [f32; 4])> {
        if rect.w <= 0.0 || rect.h <= 0.0 || img_w == 0 || img_h == 0 {
            return None;
        }
        let (iw, ih) = (img_w as f32, img_h as f32);
        let img_aspect = iw / ih;
        let rect_aspect = rect.w / rect.h;
        match self {
            ImageFit::Stretch => Some((rect, [0.0, 0.0, 1.0, 1.0])),
            ImageFit::Contain => {
                let (w, h) = if img_aspect > rect_aspect {
                    (rect.w, rect.w / img_aspect)
                } else {
                    (rect.h * img_aspect, rect.h)
                };
                let dest = Rect::new(
                    rect.x + (rect.w - w) * 0.5,
                    rect.y + (rect.h - h) * 0.5,
                    w,
                    h,
                );
                Some((dest, [0.0, 0.0, 1.0, 1.0]))
            }
            ImageFit::Cover => {
                let uv = if img_aspect > rect_aspect {
                    // Image is wider: crop left/right.
                    let frac = rect_aspect / img_aspect;
                    let u0 = (1.0 - frac) * 0.5;
                    [u0, 0.0, u0 + frac, 1.0]
                } else {
                    // Image is taller: crop top/bottom.
                    let frac = img_aspect / rect_aspect;
                    let v0 = (1.0 - frac) * 0.5;
                    [0.0, v0, 1.0, v0 + frac]
                };
                Some((rect, uv))
            }
        }
    }
}

/// When an image is drawn relative to the rest of the scene.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImageLayer {
    /// Before rectangles (wallpapers, backdrops).
    Below,
    /// After rectangles, before text (icons, thumbnails).
    #[default]
    Above,
}

/// Drawing options for [`Scene::image`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImageOptions {
    /// 0..=1 multiplier on the image's alpha.
    pub opacity: f32,
    /// Corner radius (logical px) of the rounded clip applied to the drawn image.
    pub radius: f32,
    pub fit: ImageFit,
    pub layer: ImageLayer,
}

impl Default for ImageOptions {
    fn default() -> Self {
        Self {
            opacity: 1.0,
            radius: 0.0,
            fit: ImageFit::Contain,
            layer: ImageLayer::Above,
        }
    }
}

impl ImageOptions {
    /// Full-bleed background: `Cover`, drawn below everything else.
    pub fn wallpaper() -> Self {
        Self {
            fit: ImageFit::Cover,
            layer: ImageLayer::Below,
            ..Self::default()
        }
    }

    /// Icon or thumbnail: `Contain`, drawn above rectangles.
    pub fn icon() -> Self {
        Self::default()
    }

    pub fn opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }

    pub fn radius(mut self, radius: f32) -> Self {
        self.radius = radius;
        self
    }

    pub fn fit(mut self, fit: ImageFit) -> Self {
        self.fit = fit;
        self
    }

    pub fn layer(mut self, layer: ImageLayer) -> Self {
        self.layer = layer;
        self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImageInstance {
    /// Destination rectangle in logical pixels (before fitting).
    pub rect: Rect,
    pub image: Arc<ImageData>,
    pub opacity: f32,
    pub radius: f32,
    pub fit: ImageFit,
    pub layer: ImageLayer,
}

/// One frame's worth of drawing commands in logical pixels.
///
/// Draw order: `Below` images, rectangles, `Above` images, text, scanlines.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    pub width: f32,
    pub height: f32,
    pub clear: Color,
    pub rects: Vec<RectInstance>,
    pub images: Vec<ImageInstance>,
    pub texts: Vec<TextSpec>,
    pub scanlines: Option<Scanlines>,
}

impl Scene {
    pub fn new(width: f32, height: f32, clear: Color) -> Self {
        Self {
            width,
            height,
            clear,
            ..Default::default()
        }
    }

    pub fn fill(&mut self, rect: Rect, color: Color) {
        self.rects.push(RectInstance {
            rect,
            fill: color,
            border: [0.0; 4],
            border_width: 0.0,
            radius: 0.0,
            glow: 0.0,
            kind: RectKind::Plain,
        });
    }

    pub fn fill_rounded(&mut self, rect: Rect, color: Color, radius: f32) {
        self.rects.push(RectInstance {
            rect,
            fill: color,
            border: [0.0; 4],
            border_width: 0.0,
            radius,
            glow: 0.0,
            kind: RectKind::Plain,
        });
    }

    pub fn stroke(&mut self, rect: Rect, color: Color, width: f32) {
        self.rects.push(RectInstance {
            rect,
            fill: [0.0; 4],
            border: color,
            border_width: width,
            radius: 0.0,
            glow: 0.0,
            kind: RectKind::Plain,
        });
    }

    pub fn panel(&mut self, rect: Rect, fill: Color, border: Color, width: f32, glow: f32) {
        self.rects.push(RectInstance {
            rect,
            fill,
            border,
            border_width: width,
            radius: 0.0,
            glow,
            kind: RectKind::Plain,
        });
    }

    pub fn shape(&mut self, kind: RectKind, rect: Rect, fill: Color, border: Color, width: f32) {
        self.rects.push(RectInstance {
            rect,
            fill,
            border,
            border_width: width,
            radius: 0.0,
            glow: 0.0,
            kind,
        });
    }

    /// Draw `image` into `rect` (see [`ImageOptions`] for fit, layer, opacity and rounding).
    pub fn image(&mut self, rect: Rect, image: &Arc<ImageData>, opts: ImageOptions) {
        self.images.push(ImageInstance {
            rect,
            image: Arc::clone(image),
            opacity: opts.opacity,
            radius: opts.radius,
            fit: opts.fit,
            layer: opts.layer,
        });
    }

    pub fn hline(&mut self, x: f32, y: f32, w: f32, color: Color) {
        self.fill(Rect::new(x, y, w, 1.0), color);
    }

    pub fn vline(&mut self, x: f32, y: f32, h: f32, color: Color) {
        self.fill(Rect::new(x, y, 1.0, h), color);
    }

    pub fn text(&mut self, bounds: Rect, size: f32, color: Color, text: impl Into<String>) {
        self.texts.push(TextSpec {
            bounds,
            size,
            line_height: (size * 1.3).round(),
            spans: vec![TextSpan {
                text: text.into(),
                color,
                bold: false,
                italic: false,
            }],
            align: Align::Left,
            wrap: false,
            mono: true,
        });
    }

    pub fn text_aligned(
        &mut self,
        bounds: Rect,
        size: f32,
        color: Color,
        align: Align,
        text: impl Into<String>,
    ) {
        self.texts.push(TextSpec {
            bounds,
            size,
            line_height: (size * 1.3).round(),
            spans: vec![TextSpan {
                text: text.into(),
                color,
                bold: false,
                italic: false,
            }],
            align,
            wrap: false,
            mono: true,
        });
    }

    pub fn text_bold(
        &mut self,
        bounds: Rect,
        size: f32,
        color: Color,
        align: Align,
        text: impl Into<String>,
    ) {
        self.texts.push(TextSpec {
            bounds,
            size,
            line_height: (size * 1.3).round(),
            spans: vec![TextSpan {
                text: text.into(),
                color,
                bold: true,
                italic: false,
            }],
            align,
            wrap: false,
            mono: true,
        });
    }

    pub fn paragraph(&mut self, bounds: Rect, size: f32, color: Color, text: impl Into<String>) {
        self.texts.push(TextSpec {
            bounds,
            size,
            line_height: (size * 1.4).round(),
            spans: vec![TextSpan {
                text: text.into(),
                color,
                bold: false,
                italic: false,
            }],
            align: Align::Left,
            wrap: true,
            mono: true,
        });
    }

    pub fn spans(&mut self, bounds: Rect, size: f32, line_height: f32, spans: Vec<TextSpan>) {
        self.texts.push(TextSpec {
            bounds,
            size,
            line_height,
            spans,
            align: Align::Left,
            wrap: false,
            mono: true,
        });
    }

    /// Horizontal progress bar.
    pub fn bar(&mut self, rect: Rect, frac: f32, track: Color, fill: Color) {
        self.fill(rect, track);
        let w = (rect.w * frac.clamp(0.0, 1.0)).round();
        if w > 0.0 {
            self.fill(Rect::new(rect.x, rect.y, w, rect.h), fill);
        }
    }

    /// Sparkline of `values` (0..=1) drawn as vertical bars.
    pub fn sparkline(&mut self, rect: Rect, values: &[f32], color: Color, track: Color) {
        self.fill(rect, track);
        if values.is_empty() || rect.w <= 0.0 {
            return;
        }
        let n = values.len() as f32;
        let bw = rect.w / n;
        for (i, v) in values.iter().enumerate() {
            let h = (rect.h * v.clamp(0.0, 1.0)).round();
            if h > 0.0 {
                let x = rect.x + i as f32 * bw;
                self.fill(
                    Rect::new(x, rect.bottom() - h, (bw - 1.0).max(1.0), h),
                    color,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx(a: [f32; 4], b: [f32; 4]) -> bool {
        a.iter().zip(b.iter()).all(|(x, y)| (x - y).abs() < 1e-5)
    }

    fn rect_approx(a: Rect, b: Rect) -> bool {
        approx([a.x, a.y, a.w, a.h], [b.x, b.y, b.w, b.h])
    }

    #[test]
    fn stretch_uses_full_texture() {
        let r = Rect::new(10.0, 20.0, 300.0, 100.0);
        let (dest, uv) = ImageFit::Stretch.resolve(r, 50, 50).unwrap();
        assert_eq!(dest, r);
        assert_eq!(uv, [0.0, 0.0, 1.0, 1.0]);
    }

    #[test]
    fn contain_letterboxes_wide_and_tall() {
        let r = Rect::new(0.0, 0.0, 200.0, 100.0);
        // Square image in a wide rect: pillarbox.
        let (dest, uv) = ImageFit::Contain.resolve(r, 64, 64).unwrap();
        assert!(rect_approx(dest, Rect::new(50.0, 0.0, 100.0, 100.0)));
        assert_eq!(uv, [0.0, 0.0, 1.0, 1.0]);
        // 4:1 image in a 2:1 rect: letterbox.
        let (dest, _) = ImageFit::Contain.resolve(r, 400, 100).unwrap();
        assert!(rect_approx(dest, Rect::new(0.0, 25.0, 200.0, 50.0)));
        // Same aspect: exact fit.
        let (dest, _) = ImageFit::Contain.resolve(r, 20, 10).unwrap();
        assert!(rect_approx(dest, r));
    }

    #[test]
    fn cover_crops_centered() {
        let r = Rect::new(5.0, 5.0, 100.0, 100.0);
        // 2:1 image into a square: keep the middle half horizontally.
        let (dest, uv) = ImageFit::Cover.resolve(r, 200, 100).unwrap();
        assert_eq!(dest, r);
        assert!(approx(uv, [0.25, 0.0, 0.75, 1.0]));
        // 1:4 image into a square: keep the middle quarter vertically.
        let (_, uv) = ImageFit::Cover.resolve(r, 100, 400).unwrap();
        assert!(approx(uv, [0.0, 0.375, 1.0, 0.625]));
        // 16:9 wallpaper on a 16:10 output.
        let (_, uv) = ImageFit::Cover
            .resolve(Rect::new(0.0, 0.0, 1920.0, 1200.0), 1920, 1080)
            .unwrap();
        let frac = (1920.0 / 1200.0) / (1920.0 / 1080.0);
        assert!(approx(
            uv,
            [(1.0 - frac) / 2.0, 0.0, (1.0 + frac) / 2.0, 1.0]
        ));
    }

    #[test]
    fn degenerate_inputs_draw_nothing() {
        assert!(ImageFit::Cover
            .resolve(Rect::new(0.0, 0.0, 0.0, 10.0), 4, 4)
            .is_none());
        assert!(ImageFit::Contain
            .resolve(Rect::new(0.0, 0.0, 10.0, 10.0), 0, 4)
            .is_none());
    }

    #[test]
    fn images_compare_by_id() {
        let a = Arc::new(ImageData::new(1, 1, vec![1, 2, 3, 4]));
        let b = Arc::new(ImageData::new(1, 1, vec![1, 2, 3, 4]));
        let c = Arc::new(ImageData::new(1, 1, vec![1, 2, 3, 5]));
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_ne!(a.id(), c.id());
        let d = ImageData::with_id(7, 1, 1, vec![0, 0, 0, 0]);
        assert_eq!(d.id(), 7);
        assert!(!d.is_opaque());
        assert!(!a.is_opaque());
        assert!(ImageData::new(1, 1, vec![0, 0, 0, 255]).is_opaque());

        let mut s1 = Scene::new(10.0, 10.0, [0.0; 4]);
        let mut s2 = s1.clone();
        s1.image(Rect::new(0.0, 0.0, 5.0, 5.0), &a, ImageOptions::icon());
        s2.image(Rect::new(0.0, 0.0, 5.0, 5.0), &b, ImageOptions::icon());
        assert_eq!(s1, s2);
        assert_eq!(s1.images[0].layer, ImageLayer::Above);
        let dbg = format!("{s1:?}");
        assert!(dbg.contains("1x1"), "{dbg}");
    }

    #[test]
    #[should_panic]
    fn rejects_wrong_buffer_size() {
        let _ = ImageData::new(2, 2, vec![0u8; 4]);
    }
}
