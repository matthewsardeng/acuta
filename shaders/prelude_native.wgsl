@group(0) @binding(0) var y_plane: texture_2d<f32>;
@group(0) @binding(1) var uv_plane: texture_2d<f32>;
@group(0) @binding(2) var plane_sampler: sampler;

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

fn bt709_limited_to_srgb(y_raw: f32, cb_raw: f32, cr_raw: f32) -> vec3<f32> {
    let y = (y_raw - 16.0 / 255.0) * (255.0 / 219.0);
    let cb = (cb_raw - 128.0 / 255.0) * (255.0 / 224.0);
    let cr = (cr_raw - 128.0 / 255.0) * (255.0 / 224.0);
    let r = y + 1.5748 * cr;
    let g = y - 0.187324 * cb - 0.468124 * cr;
    let b = y + 1.8556 * cb;
    return clamp(vec3<f32>(r, g, b), vec3<f32>(0.0), vec3<f32>(1.0));
}

@fragment
fn fs_pass0_native(in: VsOut) -> @location(0) vec4<f32> {
    let y = textureSampleLevel(y_plane, plane_sampler, in.uv, 0.0).r;
    let uv = textureSampleLevel(uv_plane, plane_sampler, in.uv, 0.0).rg;
    let srgb = bt709_limited_to_srgb(y, uv.x, uv.y);
    return vec4<f32>(
        srgb_to_linear_channel(srgb.r),
        srgb_to_linear_channel(srgb.g),
        srgb_to_linear_channel(srgb.b),
        1.0,
    );
}
