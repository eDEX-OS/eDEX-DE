// Textured quads for images (wallpapers, icons, thumbnails). Coordinates are logical pixels;
// textures hold premultiplied alpha (linear when the target is sRGB, via an sRGB texture format).

struct Screen {
    size: vec2<f32>,     // logical size
    scale: f32,
    srgb: f32,
};

@group(0) @binding(0)
var<uniform> screen: Screen;

@group(1) @binding(0)
var tex: texture_2d<f32>;
@group(1) @binding(1)
var samp: sampler;

struct Instance {
    @location(0) pos: vec2<f32>,
    @location(1) size: vec2<f32>,
    @location(2) uv: vec4<f32>,      // u0, v0, u1, v1
    @location(3) params: vec4<f32>,  // opacity, radius, unused, unused
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) size: vec2<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) params: vec4<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, inst: Instance) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(0.0, 1.0),
        vec2(0.0, 1.0), vec2(1.0, 0.0), vec2(1.0, 1.0),
    );
    let corner = corners[vi];
    let local = corner * inst.size;
    let logical = inst.pos + local;
    let ndc = vec2(logical.x / screen.size.x * 2.0 - 1.0, 1.0 - logical.y / screen.size.y * 2.0);
    var out: VsOut;
    out.clip = vec4(ndc, 0.0, 1.0);
    out.local = local;
    out.size = inst.size;
    out.uv = mix(inst.uv.xy, inst.uv.zw, corner);
    out.params = inst.params;
    return out;
}

fn sd_round_box(p: vec2<f32>, half: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - half + vec2(r, r);
    return length(max(q, vec2(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    // Sample in uniform control flow (required for implicit derivatives).
    let texel = textureSample(tex, samp, in.uv);
    let half = in.size * 0.5;
    let radius = clamp(in.params.y, 0.0, min(half.x, half.y));
    let d = sd_round_box(in.local - half, half, radius);
    let aa = 1.0 / max(screen.scale, 0.5);
    let coverage = clamp(1.0 - d / aa, 0.0, 1.0);
    return texel * (clamp(in.params.x, 0.0, 1.0) * coverage);
}
