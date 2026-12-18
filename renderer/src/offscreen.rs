//! Offscreen rendering into a texture read back to CPU memory (previews, thumbnails, CI).

use anyhow::{anyhow, bail, Context, Result};
use ui::scene::Scene;

use crate::{GpuContext, Load, Painter, Target};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// A scene placed on the offscreen target at a logical-pixel offset (like a layer surface on
/// an output).
pub struct Layer<'a> {
    pub scene: &'a Scene,
    pub x: f32,
    pub y: f32,
}

/// Renders scenes into an RGBA8 (sRGB) texture of a fixed size and reads the pixels back.
/// Uses the same pipelines as [`crate::SurfaceRenderer`].
pub struct OffscreenRenderer {
    painter: Painter,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    readback: wgpu::Buffer,
    /// Physical size.
    width: u32,
    height: u32,
    padded_row: u32,
    scale: f32,
}

impl OffscreenRenderer {
    /// `width`/`height` are physical pixels; scenes are laid out in logical pixels
    /// (physical / `scale`). Creates the GPU device without a surface if there is none yet.
    pub fn new(ctx: &mut GpuContext, width: u32, height: u32, scale: f32) -> Result<Self> {
        if width == 0 || height == 0 {
            bail!("offscreen target must not be empty ({width}x{height})");
        }
        if scale.is_nan() || scale <= 0.0 {
            bail!("scale must be positive");
        }
        ctx.ensure_headless_device()?;
        let device = ctx.device.as_ref().context("no device")?;
        let max = device.limits().max_texture_dimension_2d;
        if width > max || height > max {
            bail!("{width}x{height} exceeds the GPU texture limit ({max})");
        }
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("edex offscreen target"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded_row = (width * 4).div_ceil(align) * align;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("edex offscreen readback"),
            size: padded_row as u64 * height as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        Ok(Self {
            painter: Painter::new(ctx, FORMAT),
            texture,
            view,
            readback,
            width,
            height,
            padded_row,
            scale,
        })
    }

    /// Physical size of the target.
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Logical size of the target (what a full-screen scene should be built for).
    pub fn logical_size(&self) -> (f32, f32) {
        (
            self.width as f32 / self.scale,
            self.height as f32 / self.scale,
        )
    }

    /// Render one scene covering the target and return its pixels: tightly packed RGBA8,
    /// sRGB-encoded, alpha premultiplied, `width * height * 4` bytes.
    pub fn render(&mut self, ctx: &mut GpuContext, scene: &Scene) -> Result<Vec<u8>> {
        self.render_layers(
            ctx,
            &[Layer {
                scene,
                x: 0.0,
                y: 0.0,
            }],
        )
    }

    /// Render `layers` bottom to top (the first clears the target to its clear colour, the rest
    /// are blended over it as a compositor would) and return the pixels as [`Self::render`].
    pub fn render_layers(&mut self, ctx: &mut GpuContext, layers: &[Layer]) -> Result<Vec<u8>> {
        for (i, layer) in layers.iter().enumerate() {
            let x = (layer.x * self.scale).round().max(0.0);
            let y = (layer.y * self.scale).round().max(0.0);
            let w = ((layer.scene.width * self.scale).round() as u32).min(self.width - x as u32);
            let h = ((layer.scene.height * self.scale).round() as u32).min(self.height - y as u32);
            if w == 0 || h == 0 || x as u32 >= self.width || y as u32 >= self.height {
                continue;
            }
            let load = if i == 0 { Load::Clear } else { Load::Keep };
            let target = Target {
                view: &self.view,
                physical: (w, h),
                origin: (x, y),
                load,
            };
            self.painter.paint(ctx, layer.scene, target, self.scale)?;
        }
        let pixels = self.read_back(ctx)?;
        self.painter.trim();
        Ok(pixels)
    }

    fn read_back(&self, ctx: &GpuContext) -> Result<Vec<u8>> {
        let device = ctx.device.as_ref().context("no device")?;
        let queue = ctx.queue.as_ref().context("no queue")?;
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("edex offscreen readback"),
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &self.readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.padded_row),
                    rows_per_image: Some(self.height),
                },
            },
            wgpu::Extent3d {
                width: self.width,
                height: self.height,
                depth_or_array_layers: 1,
            },
        );
        queue.submit(std::iter::once(encoder.finish()));
        let slice = self.readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| anyhow!("GPU poll failed: {e}"))?;
        rx.recv()
            .context("readback callback dropped")?
            .map_err(|e| anyhow!("mapping the readback buffer failed: {e}"))?;
        let row = (self.width * 4) as usize;
        let mut out = Vec::with_capacity(row * self.height as usize);
        {
            let data = slice.get_mapped_range();
            for chunk in data.chunks(self.padded_row as usize) {
                out.extend_from_slice(&chunk[..row]);
            }
        }
        self.readback.unmap();
        Ok(out)
    }
}
