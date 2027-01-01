// 3D Alias Model (.mdl) shader for monsters, pickups, props, and first-person weapon viewmodel.

struct MdlUniform {
    mvp: mat4x4<f32>,
    light_rgb: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: MdlUniform;
@group(0) @binding(1) var skin_tex: texture_2d<f32>;
@group(0) @binding(2) var skin_samp: sampler;

struct VsIn {
    @location(0) pos: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) shade: f32,
};

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) shade: f32,
};

@vertex
fn vs_main(in: VsIn) -> VsOut {
    var out: VsOut;
    out.clip_pos = u.mvp * vec4<f32>(in.pos, 1.0);
    out.uv = in.uv;
    out.shade = in.shade;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let texel = textureSampleLevel(skin_tex, skin_samp, in.uv, 0.0);
    let rgb = texel.rgb * u.light_rgb.rgb * in.shade;
    return vec4<f32>(rgb, 1.0);
}
