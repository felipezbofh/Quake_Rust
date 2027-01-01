// BSP2/BSP29 World shader:
// - Diffuse texture atlas + Quake fullbright glow mask (palette 224..=254)
// - Colored `.lit` lightmap atlas with 2.0x overbright modulation
// - Dynamic point lights (muzzle flash, projectiles)
// - Dual-layer scrolling Quake sky & turbulent liquids (*lava, *slime, *water)
// - Alpha-tested '{' fence/grate textures

struct DLight {
    pos_radius: vec4<f32>,
    color: vec4<f32>,
};

struct WorldUniform {
    view_proj: mat4x4<f32>,
    cam_pos: vec4<f32>,     // x, y, z, time_sec
    params: vec4<f32>,      // x = overbright, y = dlight_count, z = in_water, w = crt_strength
    brush_offset: vec4<f32>,// x, y, z dynamic bmodel offset in GPU space
    dlights: array<DLight, 8>,
};

@group(0) @binding(0) var<uniform> u: WorldUniform;
@group(0) @binding(1) var tex_atlas: texture_2d<f32>;
@group(0) @binding(2) var glow_atlas: texture_2d<f32>;
@group(0) @binding(3) var lm_atlas: texture_2d<f32>;
@group(0) @binding(4) var nearest_samp: sampler;
@group(0) @binding(5) var linear_samp: sampler;

struct VsIn {
    @location(0) pos: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) atlas_rect: vec4<f32>,
    @location(3) lm_uv: vec2<f32>,
    @location(4) kind: f32, // 0=normal, 1=sky, 2=liquid, 3=fence
};

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) atlas_rect: vec4<f32>,
    @location(2) lm_uv: vec2<f32>,
    @location(3) world_pos: vec3<f32>,
    @location(4) kind: f32,
};

@vertex
fn vs_main(in: VsIn) -> VsOut {
    var out: VsOut;
    let wp = in.pos + u.brush_offset.xyz;
    out.clip_pos = u.view_proj * vec4<f32>(wp, 1.0);
    out.uv = in.uv;
    out.atlas_rect = in.atlas_rect;
    out.lm_uv = in.lm_uv;
    out.world_pos = wp;
    out.kind = in.kind;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let t = u.cam_pos.w;

    // Sky: dual-layer parallax scroll using the sky's packed atlas region.
    if (in.kind > 0.5 && in.kind < 1.5) {
        let dir = normalize(in.world_pos - u.cam_pos.xyz);
        let base_uv = dir.xz / (abs(dir.y) + 0.35);
        let uv_back = fract(base_uv * 0.45 + vec2<f32>(t * 0.04, t * 0.02));
        let uv_fore = fract(base_uv * 0.65 + vec2<f32>(t * 0.09, t * 0.05));
        let a_back = mix(in.atlas_rect.xy, in.atlas_rect.zw, uv_back);
        let a_fore = mix(in.atlas_rect.xy, in.atlas_rect.zw, uv_fore);
        let c1 = textureSampleLevel(tex_atlas, nearest_samp, a_back, 0.0).rgb;
        let c2 = textureSampleLevel(tex_atlas, nearest_samp, a_fore, 0.0).rgb;
        let sky = mix(c1, c2, 0.45) * 1.15;
        return vec4<f32>(sky, 1.0);
    }

    var local_uv = in.uv;
    // Turbulent liquid sine warp.
    if (in.kind > 1.5 && in.kind < 2.5) {
        let s = sin(local_uv.y * 6.283185 + t * 2.2) * 0.08;
        let c = cos(local_uv.x * 6.283185 + t * 2.0) * 0.08;
        local_uv = local_uv + vec2<f32>(s, c);
    }
    let wrapped = fract(local_uv);
    let atlas_uv = mix(in.atlas_rect.xy, in.atlas_rect.zw, wrapped);
    let diffuse = textureSampleLevel(tex_atlas, nearest_samp, atlas_uv, 0.0);

    // Alpha-tested '{' fence textures.
    if (in.kind > 2.5 && diffuse.a < 0.45) {
        discard;
    }

    if (in.kind > 1.5 && in.kind < 2.5) {
        // Liquids are self-lit slightly warm/bright.
        return vec4<f32>(diffuse.rgb * 1.05, 1.0);
    }

    // Sample colored `.lit` lightmap + overbright multiplier.
    let lm_sample = textureSampleLevel(lm_atlas, linear_samp, in.lm_uv, 0.0).rgb;
    var light = lm_sample * mix(1.05, 1.85, u.params.x);

    // Add dynamic point lights (muzzle flash, rockets).
    let dl_count = i32(round(u.params.y));
    for (var i = 0; i < 8; i = i + 1) {
        if (i >= dl_count) {
            break;
        }
        let dl = u.dlights[i];
        let d = length(in.world_pos - dl.pos_radius.xyz);
        let r = dl.pos_radius.w;
        if (d < r) {
            let atten = (1.0 - d / r);
            light = light + dl.color.rgb * (atten * atten * 1.4);
        }
    }

    let glow = textureSampleLevel(glow_atlas, nearest_samp, atlas_uv, 0.0).rgb;
    var rgb = diffuse.rgb * max(light, vec3<f32>(0.08)) + glow * 1.1;

    if (u.params.z > 0.5) {
        rgb = mix(rgb, vec3<f32>(0.06, 0.22, 0.30), 0.32);
    }
    return vec4<f32>(rgb, 1.0);
}
