@group(0) @binding(0) var ext_tex: texture_external;
@group(0) @binding(1) var ext_sampler: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_fullscreen(@builtin(vertex_index) idx: u32) -> VsOut {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    let p = positions[idx];
    var out: VsOut;
    out.pos = vec4<f32>(p, 0.0, 1.0);
    out.uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    return out;
}

fn srgb_to_linear_channel(c: f32) -> f32 {
    if (c <= 0.04045) {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}

fn srgb_to_linear(rgb: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        srgb_to_linear_channel(clamp(rgb.r, 0.0, 1.0)),
        srgb_to_linear_channel(clamp(rgb.g, 0.0, 1.0)),
        srgb_to_linear_channel(clamp(rgb.b, 0.0, 1.0)),
    );
}

@fragment
fn fs_pass0_web(in: VsOut) -> @location(0) vec4<f32> {
    let sampled = textureSampleBaseClampToEdge(ext_tex, ext_sampler, in.uv);
    return vec4<f32>(srgb_to_linear(sampled.rgb), 1.0);
}

@fragment
fn fs_pass0_web_bt709(in: VsOut) -> @location(0) vec4<f32> {
    let sampled = textureSampleBaseClampToEdge(ext_tex, ext_sampler, in.uv);
    let lin_bt709 = srgb_to_linear(sampled.rgb);
    let electrical_rgb = pow(max(lin_bt709, vec3<f32>(0.0)), vec3<f32>(0.45));
    return vec4<f32>(srgb_to_linear(electrical_rgb), 1.0);
}
