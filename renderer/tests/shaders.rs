//! Validate every WGSL shader with naga and translate it to GLSL ES 3.00 (the GLES fallback
//! backend) without needing a GPU.

use naga::back::glsl;
use naga::valid::{Capabilities, ValidationFlags, Validator};

const SHADERS: &[(&str, &str)] = &[
    ("rect.wgsl", include_str!("../src/shaders/rect.wgsl")),
    (
        "scanline.wgsl",
        include_str!("../src/shaders/scanline.wgsl"),
    ),
    ("image.wgsl", include_str!("../src/shaders/image.wgsl")),
];

#[test]
fn shaders_validate_and_translate_to_gles() {
    for (name, src) in SHADERS {
        let module = naga::front::wgsl::parse_str(src)
            .unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(src)));
        let info = Validator::new(ValidationFlags::all(), Capabilities::empty())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        for (stage, entry) in [
            (naga::ShaderStage::Vertex, "vs_main"),
            (naga::ShaderStage::Fragment, "fs_main"),
        ] {
            let options = glsl::Options {
                version: glsl::Version::new_gles(300),
                ..Default::default()
            };
            let pipeline = glsl::PipelineOptions {
                shader_stage: stage,
                entry_point: entry.to_string(),
                multiview: None,
            };
            let mut out = String::new();
            glsl::Writer::new(
                &mut out,
                &module,
                &info,
                &options,
                &pipeline,
                naga::proc::BoundsCheckPolicies::default(),
            )
            .and_then(|mut w| w.write())
            .unwrap_or_else(|e| panic!("{name} {entry}: {e:?}"));
            assert!(out.contains("void main()"), "{name} {entry}");
        }
    }
}
