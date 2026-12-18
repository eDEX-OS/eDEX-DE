//! Textured-quad pipeline for scene images and the GPU texture cache behind it.

use std::collections::HashMap;
use std::hash::Hash;

use bytemuck::{Pod, Zeroable};
use tracing::warn;
use ui::scene::{ImageData, ImageLayer, Scene};
use wgpu::util::DeviceExt;

use crate::rects::Screen;

/// Textures not drawn for this many frames are dropped.
pub const IMAGE_EVICT_FRAMES: u64 = 300;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug, PartialEq)]
pub struct GpuImage {
    pos: [f32; 2],
    size: [f32; 2],
    uv: [f32; 4],
    params: [f32; 4],
}

/// Consecutive instances sharing one texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Batch {
    pub image: u64,
    pub start: u32,
    pub end: u32,
}

/// CPU side of one frame's image draws: instances (all `Below` first, then `Above`) and the
/// texture batches for each layer.
#[derive(Default, Debug)]
pub struct ImageFrame {
    pub instances: Vec<GpuImage>,
    pub below: Vec<Batch>,
    pub above: Vec<Batch>,
}

impl ImageFrame {
    /// Build instances and batches for `scene`. `usable` filters images that have no texture
    /// (for example too large for the device); they are skipped.
    pub fn build(&mut self, scene: &Scene, mut usable: impl FnMut(&ImageData) -> bool) {
        self.instances.clear();
        self.below.clear();
        self.above.clear();
        for layer in [ImageLayer::Below, ImageLayer::Above] {
            for img in scene.images.iter().filter(|i| i.layer == layer) {
                if img.opacity <= 0.0 {
                    continue;
                }
                let Some((dest, uv)) =
                    img.fit
                        .resolve(img.rect, img.image.width(), img.image.height())
                else {
                    continue;
                };
                if !usable(&img.image) {
                    continue;
                }
                let index = self.instances.len() as u32;
                self.instances.push(GpuImage {
                    pos: [dest.x, dest.y],
                    size: [dest.w, dest.h],
                    uv,
                    params: [img.opacity.min(1.0), img.radius.max(0.0), 0.0, 0.0],
                });
                let batches = match layer {
                    ImageLayer::Below => &mut self.below,
                    ImageLayer::Above => &mut self.above,
                };
                match batches.last_mut() {
                    Some(b) if b.image == img.image.id() && b.end == index => b.end += 1,
                    _ => batches.push(Batch {
                        image: img.image.id(),
                        start: index,
                        end: index + 1,
                    }),
                }
            }
        }
    }
}

/// Map keyed by id remembering the frame each entry was last used in.
pub struct FrameCache<K, V> {
    entries: HashMap<K, (V, u64)>,
}

impl<K: Eq + Hash + Copy, V> Default for FrameCache<K, V> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }
}

impl<K: Eq + Hash + Copy, V> FrameCache<K, V> {
    /// Mark `key` used in `frame`; returns false when it is not cached.
    pub fn touch(&mut self, key: K, frame: u64) -> bool {
        match self.entries.get_mut(&key) {
            Some(e) => {
                e.1 = frame;
                true
            }
            None => false,
        }
    }

    pub fn insert(&mut self, key: K, value: V, frame: u64) {
        self.entries.insert(key, (value, frame));
    }

    pub fn get(&self, key: K) -> Option<&V> {
        self.entries.get(&key).map(|e| &e.0)
    }

    /// Drop entries whose last use is more than `max_age` frames before `frame`.
    /// Returns the evicted keys.
    pub fn evict(&mut self, frame: u64, max_age: u64) -> Vec<K> {
        let mut gone = Vec::new();
        self.entries.retain(|k, (_, last)| {
            let keep = frame.saturating_sub(*last) <= max_age;
            if !keep {
                gone.push(*k);
            }
            keep
        });
        gone
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(c: f32) -> f32 {
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// Convert straight-alpha sRGB RGBA8 into premultiplied texels. With `srgb_texture` the
/// premultiplication happens in linear light and the result is re-encoded, so sampling an
/// `Rgba8UnormSrgb` texture yields exact linear premultiplied colour. Returns `None` when the
/// input is fully opaque (nothing to do).
pub fn premultiply(pixels: &[u8], srgb_texture: bool) -> Option<Vec<u8>> {
    if pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 255) {
        return None;
    }
    let mut out = pixels.to_vec();
    for p in out.as_chunks_mut::<4>().0 {
        let a = p[3];
        if a == 255 {
            continue;
        }
        if a == 0 {
            p[..3].fill(0);
            continue;
        }
        let af = a as f32 / 255.0;
        for c in &mut p[..3] {
            let v = *c as f32 / 255.0;
            let pm = if srgb_texture {
                linear_to_srgb(srgb_to_linear(v) * af)
            } else {
                v * af
            };
            *c = (pm * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    Some(out)
}

struct GpuTexture {
    _texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
}

pub struct ImagePipeline {
    pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    screen_bg: wgpu::BindGroup,
    texture_bgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    texture_format: wgpu::TextureFormat,
    instances: wgpu::Buffer,
    capacity: usize,
    frame: ImageFrame,
    cache: FrameCache<u64, GpuTexture>,
    frame_no: u64,
}

impl ImagePipeline {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("shaders/image.wgsl"));
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("edex image screen uniform"),
            contents: bytemuck::bytes_of(&Screen {
                size: [1.0, 1.0],
                scale: 1.0,
                srgb: 0.0,
            }),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let screen_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("edex image screen bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let screen_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("edex image screen bg"),
            layout: &screen_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        let texture_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("edex image texture bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("edex image sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("edex image pl"),
            bind_group_layouts: &[Some(&screen_bgl), Some(&texture_bgl)],
            immediate_size: 0,
        });
        let instance_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<GpuImage>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4, 3 => Float32x4],
        };
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("edex image pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[instance_layout],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let texture_format = if format.is_srgb() {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        };
        let capacity = 16;
        Self {
            pipeline,
            uniform,
            screen_bg,
            texture_bgl,
            sampler,
            texture_format,
            instances: Self::make_buffer(device, capacity),
            capacity,
            frame: ImageFrame::default(),
            cache: FrameCache::default(),
            frame_no: 0,
        }
    }

    fn make_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("edex image instances"),
            size: (capacity * std::mem::size_of::<GpuImage>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    fn upload_texture(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target: (&wgpu::BindGroupLayout, &wgpu::Sampler, wgpu::TextureFormat),
        img: &ImageData,
    ) -> GpuTexture {
        let (layout, sampler, format) = target;
        let size = wgpu::Extent3d {
            width: img.width(),
            height: img.height(),
            depth_or_array_layers: 1,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("edex image"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let premultiplied = premultiply(img.pixels(), format.is_srgb());
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            premultiplied.as_deref().unwrap_or(img.pixels()),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * img.width()),
                rows_per_image: Some(img.height()),
            },
            size,
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("edex image bg"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        });
        GpuTexture {
            _texture: texture,
            bind_group,
        }
    }

    /// Upload missing textures and this frame's instances, then evict stale textures.
    pub fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &Scene,
        scale: f32,
        srgb: bool,
    ) {
        self.frame_no += 1;
        let frame_no = self.frame_no;
        if scene.images.is_empty() {
            self.frame.build(scene, |_| false);
        } else {
            queue.write_buffer(
                &self.uniform,
                0,
                bytemuck::bytes_of(&Screen {
                    size: [scene.width, scene.height],
                    scale,
                    srgb: if srgb { 1.0 } else { 0.0 },
                }),
            );
            let max_dim = device.limits().max_texture_dimension_2d;
            let target = (&self.texture_bgl, &self.sampler, self.texture_format);
            let cache = &mut self.cache;
            self.frame.build(scene, |img| {
                if cache.touch(img.id(), frame_no) {
                    return true;
                }
                if img.width() > max_dim || img.height() > max_dim {
                    warn!(
                        id = img.id(),
                        width = img.width(),
                        height = img.height(),
                        max_dim,
                        "image larger than the GPU texture limit; not drawn"
                    );
                    return false;
                }
                let tex = Self::upload_texture(device, queue, target, img);
                cache.insert(img.id(), tex, frame_no);
                true
            });
            if self.frame.instances.len() > self.capacity {
                self.capacity = self.frame.instances.len().next_power_of_two();
                self.instances = Self::make_buffer(device, self.capacity);
            }
            if !self.frame.instances.is_empty() {
                queue.write_buffer(
                    &self.instances,
                    0,
                    bytemuck::cast_slice(&self.frame.instances),
                );
            }
        }
        self.cache.evict(frame_no, IMAGE_EVICT_FRAMES);
    }

    /// Draw the images of `layer` uploaded by the last [`ImagePipeline::upload`].
    pub fn draw<'p>(&'p self, pass: &mut wgpu::RenderPass<'p>, layer: ImageLayer) {
        let batches = match layer {
            ImageLayer::Below => &self.frame.below,
            ImageLayer::Above => &self.frame.above,
        };
        if batches.is_empty() {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.screen_bg, &[]);
        pass.set_vertex_buffer(0, self.instances.slice(..));
        for b in batches {
            if let Some(tex) = self.cache.get(b.image) {
                pass.set_bind_group(1, &tex.bind_group, &[]);
                pass.draw(0..6, b.start..b.end);
            }
        }
    }

    pub fn cached_textures(&self) -> usize {
        self.cache.len()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use ui::scene::{ImageFit, ImageOptions};
    use ui::Rect;

    fn img(seed: u8) -> Arc<ImageData> {
        Arc::new(ImageData::new(2, 1, vec![seed, 0, 0, 255, 0, seed, 0, 255]))
    }

    #[test]
    fn cache_evicts_after_max_age() {
        let mut c: FrameCache<u64, &str> = FrameCache::default();
        c.insert(1, "a", 1);
        c.insert(2, "b", 1);
        assert!(c.touch(1, 5));
        assert!(!c.touch(3, 5));
        // Age of 2 is 9 at frame 10, of 1 is 5.
        assert_eq!(c.evict(10, 8), vec![2]);
        assert_eq!(c.len(), 1);
        assert_eq!(c.get(1), Some(&"a"));
        assert!(c.evict(13, 8).is_empty());
        assert_eq!(c.evict(14, 8), vec![1]);
        assert_eq!(c.len(), 0);
    }

    #[test]
    fn frame_orders_below_first_and_batches_by_texture() {
        let (a, b) = (img(1), img(2));
        let mut s = Scene::new(100.0, 100.0, [0.0; 4]);
        let r = Rect::new(0.0, 0.0, 10.0, 10.0);
        s.image(r, &a, ImageOptions::icon());
        s.image(r, &a, ImageOptions::icon());
        s.image(r, &b, ImageOptions::icon());
        s.image(r, &b, ImageOptions::wallpaper());
        s.image(r, &a, ImageOptions::icon().opacity(0.0)); // invisible: skipped
        s.image(Rect::new(0.0, 0.0, 0.0, 5.0), &a, ImageOptions::icon()); // empty: skipped
        let mut f = ImageFrame::default();
        f.build(&s, |_| true);
        assert_eq!(f.instances.len(), 4);
        assert_eq!(
            f.below,
            vec![Batch {
                image: b.id(),
                start: 0,
                end: 1
            }]
        );
        assert_eq!(
            f.above,
            vec![
                Batch {
                    image: a.id(),
                    start: 1,
                    end: 3
                },
                Batch {
                    image: b.id(),
                    start: 3,
                    end: 4
                }
            ]
        );
        // Wallpaper (Cover) of a 2:1 image into a square crops horizontally.
        assert_eq!(f.instances[0].uv, [0.25, 0.0, 0.75, 1.0]);
        // Icons (Contain) letterbox the 2:1 image vertically.
        assert_eq!(f.instances[1].pos, [0.0, 2.5]);
        assert_eq!(f.instances[1].size, [10.0, 5.0]);

        // Unusable images are skipped entirely.
        f.build(&s, |i| i.id() != a.id());
        assert_eq!(f.instances.len(), 2);
        assert!(f.above.iter().all(|b2| b2.image == b.id()));

        let mut s2 = Scene::new(100.0, 100.0, [0.0; 4]);
        s2.image(
            r,
            &a,
            ImageOptions::icon().fit(ImageFit::Stretch).radius(3.0),
        );
        f.build(&s2, |_| true);
        assert_eq!(f.instances[0].params, [1.0, 3.0, 0.0, 0.0]);
        assert!(f.below.is_empty());
    }

    #[test]
    fn premultiply_straight_alpha() {
        assert!(premultiply(&[10, 20, 30, 255], true).is_none());
        let px = [255, 128, 0, 0, 200, 100, 50, 128];
        let lin = premultiply(&px, false).unwrap();
        assert_eq!(&lin[..4], &[0, 0, 0, 0]);
        assert_eq!(&lin[4..], &[100, 50, 25, 128]);
        // In linear light half-alpha white becomes ~0.5 linear, i.e. ~188 in sRGB.
        let srgb = premultiply(&[255, 255, 255, 128], true).unwrap();
        assert!((186..=190).contains(&srgb[0]), "{srgb:?}");
        assert_eq!(srgb[3], 128);
    }
}
