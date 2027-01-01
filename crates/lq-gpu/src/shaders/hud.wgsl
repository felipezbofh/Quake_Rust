// 2D GPU compositor for Title Screen, SBAR status bar, CONCHARS text,
// accessibility subtitles, gamepad glyphs, CRT scanlines, and telemetry overlay.

@group(0) @binding(0) var hud_tex: texture_2d<f32>;
@group(0) @binding(1) var hud_samp: sampler;

struct HudIn {
    @location(0) ndc: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
};

struct HudOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
};

@vertex
fn vs_main(in: HudIn) -> HudOut {
    var out: HudOut;
    out.pos = vec4<f32>(in.ndc, 0.0, 1.0);
    out.uv = in.uv;
    out.color = in.color;
    return out;
}

@fragment
fn fs_main(in: HudOut) -> @location(0) vec4<f32> {
    let t = textureSampleLevel(hud_tex, hud_samp, in.uv, 0.0);
    let c = t * in.color;
    if (c.a < 0.02) {
        discard;
    }
    return c;
}
