//! wgpu renderer for eDEX-DE scenes.

mod images;
mod offscreen;
mod rects;
mod text;

use anyhow::{anyhow, Context, Result};
use glyphon::{Cache, FontSystem, SwashCache, TextAtlas, TextRenderer, Viewport};
use raw_window_handle::{RawDisplayHandle, RawWindowHandle};
use tracing::{info, warn};
use ui::{
    layout::Metrics,
    scene::{ImageLayer, Scene},
};

use images::ImagePipeline;
pub use offscreen::{Layer, OffscreenRenderer};
use rects::{RectPipeline, ScanParams, ScanlinePipeline};
use text::TextCache;
pub use text::{measure_avg, measure_mono};

/// Shared GPU device, font system and glyph cache; one per process.
pub struct GpuContext {
    pub instance: wgpu::Instance,
    pub adapter: Option<wgpu::Adapter>,
    pub device: Option<wgpu::Device>,
    pub queue: Option<wgpu::Queue>,
    pub font_system: FontSystem,
    pub swash_cache: SwashCache,
    glyph_cache: Option<Cache>,
    /// The configured family, as given (what [`GpuContext::font_family`] reports).
    font_family: Option<String>,
    /// The family text is actually drawn and measured with: the configured one when it is
    /// installed, `None` (the default monospace) otherwise.
    render_family: Option<String>,
}

impl GpuContext {
    pub fn new(font_family: Option<String>) -> Self {
        // On a hybrid laptop eDEX draws on the integrated GPU, but creating the Vulkan and EGL
        // instances opened the NVIDIA driver too (a context on the discrete GPU that keeps it
        // awake and shows eDEX in nvidia-smi). Hide NVIDIA's drivers from the loaders while
        // the instance is created, unless the discrete GPU was chosen; the variables are
        // restored right after, so terminals and apps started from eDEX still see every GPU.
        let hide = power_preference() == wgpu::PowerPreference::LowPower && hybrid_with_nvidia();
        let saved: Vec<(&str, Option<std::ffi::OsString>)> = if hide {
            let vars = [
                ("VK_LOADER_DRIVERS_DISABLE", "*nvidia*"),
                (
                    "__EGL_VENDOR_LIBRARY_FILENAMES",
                    "/usr/share/glvnd/egl_vendor.d/50_mesa.json",
                ),
            ];
            vars.iter()
                .filter(|(k, v)| {
                    *k != "__EGL_VENDOR_LIBRARY_FILENAMES" || std::path::Path::new(v).exists()
                })
                .map(|(k, v)| {
                    let old = std::env::var_os(k);
                    std::env::set_var(k, v);
                    (*k, old)
                })
                .collect()
        } else {
            Vec::new()
        };
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN | wgpu::Backends::GL,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        for (k, old) in saved {
            match old {
                Some(v) => std::env::set_var(k, v),
                None => std::env::remove_var(k),
            }
        }
        if hide {
            info!("hybrid GPUs: the NVIDIA driver is kept out of eDEX's own renderer");
        }
        let font_system = FontSystem::new();
        let render_family = resolve_family(font_system.db(), font_family.as_deref());
        Self {
            instance,
            adapter: None,
            device: None,
            queue: None,
            font_system,
            swash_cache: SwashCache::new(),
            glyph_cache: None,
            font_family,
            render_family,
        }
    }

    pub fn font_family(&self) -> Option<&str> {
        self.font_family.as_deref()
    }

    pub fn set_font_family(&mut self, family: Option<String>) {
        self.render_family = resolve_family(self.font_system.db(), family.as_deref());
        self.font_family = family;
    }

    /// True when rendering runs on the CPU (llvmpipe/lavapipe: VMs, missing GPU drivers).
    pub fn is_software(&self) -> bool {
        self.adapter
            .as_ref()
            .is_some_and(|a| a.get_info().device_type == wgpu::DeviceType::Cpu)
    }

    /// PCI vendor id of the adapter the shell renders on (0x1002 AMD, 0x10de NVIDIA, 0x8086 Intel).
    pub fn adapter_vendor(&self) -> Option<u32> {
        self.adapter.as_ref().map(|a| a.get_info().vendor)
    }

    /// Adapter description for the About page.
    pub fn adapter_info(&self) -> Option<String> {
        self.adapter.as_ref().map(|a| {
            let i = a.get_info();
            format!("{} ({:?}, {:?})", i.name, i.backend, i.device_type)
        })
    }

    fn ensure_device(&mut self, surface: &wgpu::Surface<'static>) -> Result<()> {
        self.ensure_device_for(Some(surface))
    }

    /// Create the device without a surface (offscreen rendering: previews, thumbnails, CI).
    /// Honours [`power_preference`]; falls back to a software adapter when no GPU qualifies.
    pub fn ensure_headless_device(&mut self) -> Result<()> {
        self.ensure_device_for(None)
    }

    fn ensure_device_for(&mut self, surface: Option<&wgpu::Surface<'static>>) -> Result<()> {
        if self.device.is_some() {
            return Ok(());
        }
        let power_preference = power_preference();
        let Some(surface) = surface else {
            return self.open_headless(power_preference);
        };
        let adapter =
            pollster::block_on(self.instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference,
                force_fallback_adapter: false,
                compatible_surface: Some(surface),
            }))
            .map_err(|e| anyhow!("no compatible GPU adapter: {e}"))?;
        let (device, queue) = open_device(&adapter, power_preference)?;
        self.install(adapter, device, queue);
        Ok(())
    }

    /// Without a surface any adapter will do: try them in order of preference (Vulkan before
    /// GL, then by [`power_preference`], software last) until one gives a device. A GL context
    /// on a proprietary driver without a display can enumerate but fail to open, for instance.
    fn open_headless(&mut self, power_preference: wgpu::PowerPreference) -> Result<()> {
        let mut adapters = pollster::block_on(
            self.instance
                .enumerate_adapters(wgpu::Backends::VULKAN | wgpu::Backends::GL),
        );
        adapters.sort_by_key(|a| {
            let i = a.get_info();
            (
                i.backend != wgpu::Backend::Vulkan,
                device_rank(i.device_type, power_preference),
            )
        });
        let mut last_err = anyhow!("no GPU adapter (not even a software one)");
        for adapter in adapters {
            match open_device(&adapter, power_preference) {
                Ok((device, queue)) => {
                    self.install(adapter, device, queue);
                    return Ok(());
                }
                Err(e) => {
                    let i = adapter.get_info();
                    warn!(name = %i.name, backend = ?i.backend, "adapter unusable: {e:#}");
                    last_err = e;
                }
            }
        }
        Err(last_err)
    }

    fn install(&mut self, adapter: wgpu::Adapter, device: wgpu::Device, queue: wgpu::Queue) {
        self.glyph_cache = Some(Cache::new(&device));
        self.adapter = Some(adapter);
        self.device = Some(device);
        self.queue = Some(queue);
    }

    /// Measure font metrics for the given UI and terminal font sizes.
    pub fn metrics(&mut self, ui_font: f32, term_font: f32) -> Metrics {
        let family = self.render_family.clone();
        let line = (ui_font * 1.45).round();
        let cell_h = (term_font * 1.35).round();
        let (cell_w, _) = measure_mono(&mut self.font_system, family.as_deref(), term_font, cell_h);
        // Widest lowercase and uppercase runs, so UI layout estimates hold for proportional
        // fonts too (for a monospace font both equal the cell width at the UI size).
        let lower = text::measure_avg(
            &mut self.font_system,
            family.as_deref(),
            ui_font,
            "mwqhkbdgoapnuy",
        );
        let upper = text::measure_avg(
            &mut self.font_system,
            family.as_deref(),
            ui_font,
            "MWQHDGOBNKAR08",
        );
        Metrics {
            ui_font,
            line,
            cell_w: (cell_w * 100.0).round() / 100.0,
            cell_h,
            term_font,
            ui_lower_w: (lower * 100.0).round() / 100.0,
            ui_upper_w: (upper * 100.0).round() / 100.0,
        }
    }
}

/// The family to draw with for a configured `family`: itself when the font database has it,
/// otherwise `None` so text uses the default monospace. A missing `Family::Name` does not fall
/// back to a monospace font on its own (cosmic-text picks a proportional sans-serif), which
/// misaligned the terminal grid and every width estimate.
fn resolve_family(db: &glyphon::fontdb::Database, family: Option<&str>) -> Option<String> {
    let fam = family?;
    if db.faces().any(|f| f.families.iter().any(|(n, _)| n == fam)) {
        Some(fam.to_string())
    } else {
        warn!(font = %fam, "configured font not found; falling back to the default monospace");
        None
    }
}

fn open_device(
    adapter: &wgpu::Adapter,
    power_preference: wgpu::PowerPreference,
) -> Result<(wgpu::Device, wgpu::Queue)> {
    let info = adapter.get_info();
    info!(name = %info.name, backend = ?info.backend, kind = ?info.device_type, ?power_preference, gpu_setting = %std::env::var("EDEX_GPU").unwrap_or_default(), "gpu adapter selected");
    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("eDEX-DE device"),
        required_features: wgpu::Features::empty(),
        required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
        experimental_features: wgpu::ExperimentalFeatures::disabled(),
        memory_hints: wgpu::MemoryHints::Performance,
        trace: wgpu::Trace::Off,
    }))
    .context("failed to create GPU device")
}

/// Sort key for headless adapter choice: lower is better.
fn device_rank(kind: wgpu::DeviceType, pref: wgpu::PowerPreference) -> u8 {
    use wgpu::DeviceType::*;
    match (kind, pref) {
        (DiscreteGpu, wgpu::PowerPreference::HighPerformance) => 0,
        (IntegratedGpu, wgpu::PowerPreference::HighPerformance) => 1,
        (IntegratedGpu, _) => 0,
        (DiscreteGpu, _) => 1,
        (Other, _) => 2,
        (VirtualGpu, _) => 3,
        (Cpu, _) => 4,
    }
}

/// An NVIDIA GPU next to an AMD or Intel one (PCI vendor ids under /sys/class/drm).
fn hybrid_with_nvidia() -> bool {
    let vendors: Vec<String> = std::fs::read_dir("/sys/class/drm")
        .map(|d| {
            d.flatten()
                .filter(|e| {
                    let n = e.file_name().to_string_lossy().to_string();
                    n.starts_with("card") && !n.contains('-')
                })
                .filter_map(|e| std::fs::read_to_string(e.path().join("device/vendor")).ok())
                .map(|v| v.trim().to_ascii_lowercase())
                .collect()
        })
        .unwrap_or_default();
    vendors.iter().any(|v| v == "0x10de") && vendors.iter().any(|v| v == "0x1002" || v == "0x8086")
}

/// Adapter preference from the session's GPU choice (`EDEX_GPU`, set by `edex-session` from
/// Settings → Display → GPU): the integrated GPU unless the discrete one was chosen.
pub fn power_preference() -> wgpu::PowerPreference {
    power_preference_for(std::env::var("EDEX_GPU").ok().as_deref())
}

fn power_preference_for(setting: Option<&str>) -> wgpu::PowerPreference {
    match setting {
        Some("dgpu") => wgpu::PowerPreference::HighPerformance,
        _ => wgpu::PowerPreference::LowPower,
    }
}

/// The drawing shared by every render target: rectangle, image, scanline and text pipelines
/// for one texture format.
struct Painter {
    rects: RectPipeline,
    images: ImagePipeline,
    scanlines: ScanlinePipeline,
    atlas: TextAtlas,
    text_renderer: TextRenderer,
    viewport: Viewport,
    text_cache: TextCache,
    srgb: bool,
}

/// Where [`Painter::paint`] draws: a view, the scene's physical size, its physical origin inside
/// the view and what to do with the existing contents.
struct Target<'a> {
    view: &'a wgpu::TextureView,
    physical: (u32, u32),
    origin: (f32, f32),
    load: Load,
}

/// How a pass treats what is already in the target.
#[derive(Clone, Copy)]
enum Load {
    /// Clear to the scene's clear colour.
    Clear,
    /// Draw over the existing contents (compositing layers).
    Keep,
}

impl Painter {
    fn new(ctx: &GpuContext, format: wgpu::TextureFormat) -> Self {
        let device = ctx.device.as_ref().expect("device");
        let queue = ctx.queue.as_ref().expect("queue");
        let cache = ctx.glyph_cache.as_ref().expect("glyph cache");
        let viewport = Viewport::new(device, cache);
        // On a non-sRGB target blending happens in gamma space, as in browsers; glyphon's "web"
        // colour mode matches that for text.
        let mut atlas = if format.is_srgb() {
            TextAtlas::new(device, queue, cache, format)
        } else {
            TextAtlas::with_color_mode(device, queue, cache, format, glyphon::ColorMode::Web)
        };
        let text_renderer =
            TextRenderer::new(&mut atlas, device, wgpu::MultisampleState::default(), None);
        Self {
            rects: RectPipeline::new(device, format),
            images: ImagePipeline::new(device, format),
            scanlines: ScanlinePipeline::new(device, format),
            atlas,
            text_renderer,
            viewport,
            text_cache: TextCache::new(ctx.render_family.clone()),
            srgb: format.is_srgb(),
        }
    }

    /// Upload `scene`, draw it into `target` and submit.
    fn paint(
        &mut self,
        ctx: &mut GpuContext,
        scene: &Scene,
        target: Target,
        scale: f32,
    ) -> Result<()> {
        let Target {
            view,
            physical,
            origin,
            load,
        } = target;
        let device = ctx.device.as_ref().context("no device")?;
        let queue = ctx.queue.as_ref().context("no queue")?;
        self.text_cache.set_family(ctx.render_family.clone());
        let srgb = self.srgb;

        self.rects.upload(device, queue, scene, scale, srgb);
        self.images.upload(device, queue, scene, scale, srgb);

        self.text_cache.begin_frame();
        let keys: Vec<u64> = scene
            .texts
            .iter()
            .map(|t| self.text_cache.prepare(&mut ctx.font_system, t))
            .collect();
        self.viewport.update(
            queue,
            glyphon::Resolution {
                width: physical.0,
                height: physical.1,
            },
        );
        {
            let areas = scene
                .texts
                .iter()
                .zip(keys.iter())
                .filter_map(|(spec, key)| self.text_cache.area(*key, spec, scale, physical));
            if let Err(e) = self.text_renderer.prepare(
                device,
                queue,
                &mut ctx.font_system,
                &mut self.atlas,
                &self.viewport,
                areas,
                &mut ctx.swash_cache,
            ) {
                warn!("text prepare failed: {e:?}");
            }
        }
        self.text_cache.end_frame(240);

        if let Some(s) = scene.scanlines {
            self.scanlines.update(
                queue,
                ScanParams {
                    size: [physical.0 as f32, physical.1 as f32],
                    scale,
                    intensity: s.intensity,
                    color: s.color,
                },
            );
        }

        let load = match load {
            Load::Clear => {
                let clear = to_linear_if(scene.clear, srgb);
                wgpu::LoadOp::Clear(wgpu::Color {
                    r: clear[0] as f64,
                    g: clear[1] as f64,
                    b: clear[2] as f64,
                    a: clear[3] as f64,
                })
            }
            Load::Keep => wgpu::LoadOp::Load,
        };
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("edex frame"),
        });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("edex pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            // Always: a layer smaller than the target (e.g. the desktop bar at the origin of an
            // offscreen screenshot) must not be stretched over the whole attachment.
            pass.set_viewport(
                origin.0,
                origin.1,
                physical.0 as f32,
                physical.1 as f32,
                0.0,
                1.0,
            );
            // Order: wallpapers, rectangles, icons/thumbnails, text, scanlines.
            self.images.draw(&mut pass, ImageLayer::Below);
            self.rects.draw(&mut pass);
            self.images.draw(&mut pass, ImageLayer::Above);
            if let Err(e) = self
                .text_renderer
                .render(&self.atlas, &self.viewport, &mut pass)
            {
                warn!("text render failed: {e:?}");
            }
            if scene.scanlines.is_some() {
                self.scanlines.draw(&mut pass);
            }
        }
        queue.submit(std::iter::once(encoder.finish()));
        Ok(())
    }

    fn trim(&mut self) {
        self.atlas.trim();
    }
}

/// Renderer bound to one Wayland surface.
pub struct SurfaceRenderer {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    painter: Painter,
    scale: f32,
    frames: u64,
}

impl SurfaceRenderer {
    pub fn new(
        ctx: &mut GpuContext,
        handles: (RawDisplayHandle, RawWindowHandle),
        width: u32,
        height: u32,
        scale: f32,
    ) -> Result<Self> {
        let surface = unsafe {
            ctx.instance
                .create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                    raw_display_handle: Some(handles.0),
                    raw_window_handle: handles.1,
                })
        }
        .context("failed to create wgpu surface")?;
        ctx.ensure_device(&surface)?;
        let adapter = ctx.adapter.as_ref().expect("adapter");
        let device = ctx.device.as_ref().expect("device");
        let caps = surface.get_capabilities(adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            // A plain (non-sRGB) format: translucent fills and glows blend in gamma space like a
            // browser does, so a 10 % tint looks like 10 % (in linear light it read as a bright
            // slab), which keeps dark themes calm.
            .find(|f| {
                matches!(
                    f,
                    wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm
                )
            })
            .or_else(|| {
                caps.formats.iter().copied().find(|f| {
                    matches!(
                        f,
                        wgpu::TextureFormat::Bgra8UnormSrgb | wgpu::TextureFormat::Rgba8UnormSrgb
                    )
                })
            })
            .or_else(|| caps.formats.first().copied())
            .ok_or_else(|| anyhow!("surface exposes no texture formats"))?;
        let present_mode = [
            wgpu::PresentMode::Mailbox,
            wgpu::PresentMode::Immediate,
            wgpu::PresentMode::Fifo,
        ]
        .into_iter()
        .find(|m| caps.present_modes.contains(m))
        .unwrap_or(wgpu::PresentMode::Fifo);
        let alpha_mode = if caps
            .alpha_modes
            .contains(&wgpu::CompositeAlphaMode::PreMultiplied)
        {
            wgpu::CompositeAlphaMode::PreMultiplied
        } else if caps
            .alpha_modes
            .contains(&wgpu::CompositeAlphaMode::PostMultiplied)
        {
            wgpu::CompositeAlphaMode::PostMultiplied
        } else {
            caps.alpha_modes
                .first()
                .copied()
                .unwrap_or(wgpu::CompositeAlphaMode::Auto)
        };
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: width.max(1),
            height: height.max(1),
            present_mode,
            desired_maximum_frame_latency: 2,
            alpha_mode,
            view_formats: vec![],
        };
        surface.configure(device, &config);
        info!(
            ?format,
            ?present_mode,
            ?alpha_mode,
            width,
            height,
            "surface configured"
        );
        Ok(Self {
            painter: Painter::new(ctx, format),
            surface,
            config,
            scale,
            frames: 0,
        })
    }

    pub fn resize(&mut self, ctx: &GpuContext, width: u32, height: u32, scale: f32) {
        if width == 0 || height == 0 {
            return;
        }
        if self.config.width != width || self.config.height != height {
            self.config.width = width;
            self.config.height = height;
            if let Some(device) = &ctx.device {
                self.surface.configure(device, &self.config);
            }
        }
        self.scale = scale;
    }

    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    pub fn frames_presented(&self) -> u64 {
        self.frames
    }

    pub fn format(&self) -> wgpu::TextureFormat {
        self.config.format
    }

    /// Render a scene and present it. Returns `Ok(false)` if the swapchain was lost and
    /// reconfigured (the caller should render again next frame).
    pub fn render(&mut self, ctx: &mut GpuContext, scene: &Scene) -> Result<bool> {
        let device = ctx.device.as_ref().context("no device")?;
        let physical = (self.config.width, self.config.height);

        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f)
            | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            wgpu::CurrentSurfaceTexture::Lost | wgpu::CurrentSurfaceTexture::Outdated => {
                self.surface.configure(device, &self.config);
                return Ok(false);
            }
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                return Ok(false)
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                return Err(anyhow!("surface validation error"))
            }
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        self.painter.paint(
            ctx,
            scene,
            Target {
                view: &view,
                physical,
                origin: (0.0, 0.0),
                load: Load::Clear,
            },
            self.scale,
        )?;
        frame.present();
        self.painter.trim();
        self.frames += 1;
        Ok(true)
    }

    pub fn text_cache_len(&self) -> usize {
        self.painter.text_cache.len()
    }

    pub fn rect_capacity(&self) -> usize {
        self.painter.rects.instance_capacity()
    }

    /// Number of image textures currently resident for this surface.
    pub fn image_texture_count(&self) -> usize {
        self.painter.images.cached_textures()
    }
}

fn to_linear_if(c: [f32; 4], srgb: bool) -> [f32; 4] {
    if srgb {
        [c[0].powf(2.2), c[1].powf(2.2), c[2].powf(2.2), c[3]]
    } else {
        c
    }
}

#[cfg(test)]
mod power_tests {
    use super::*;

    #[test]
    fn missing_font_falls_back_to_default_monospace() {
        use glyphon::fontdb::{Database, FaceInfo, Language, Source, Stretch, Style, Weight, ID};
        let mut db = Database::new();
        assert_eq!(resolve_family(&db, None), None);
        assert_eq!(resolve_family(&db, Some("Hack")), None);
        db.push_face_info(FaceInfo {
            id: ID::dummy(),
            source: Source::Binary(std::sync::Arc::new(Vec::<u8>::new())),
            index: 0,
            families: vec![("Hack".into(), Language::English_UnitedStates)],
            post_script_name: "Hack-Regular".into(),
            style: Style::Normal,
            weight: Weight::NORMAL,
            stretch: Stretch::Normal,
            monospaced: true,
        });
        assert_eq!(resolve_family(&db, Some("Hack")), Some("Hack".into()));
        assert_eq!(resolve_family(&db, Some("JetBrains Mono")), None);
    }

    #[test]
    fn integrated_unless_discrete_chosen() {
        assert_eq!(power_preference_for(None), wgpu::PowerPreference::LowPower);
        assert_eq!(
            power_preference_for(Some("auto")),
            wgpu::PowerPreference::LowPower
        );
        assert_eq!(
            power_preference_for(Some("igpu")),
            wgpu::PowerPreference::LowPower
        );
        assert_eq!(
            power_preference_for(Some("dgpu")),
            wgpu::PowerPreference::HighPerformance
        );
    }
}
