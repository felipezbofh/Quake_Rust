// GPU Compute Stage 2: Alias model (.mdl) morph-frame vertex interpolation.

struct SkinUniform {
    params: vec4<f32>, // x = lerp_t, y = count, _, _
};

@group(0) @binding(0) var<uniform> u: SkinUniform;
@group(0) @binding(1) var<storage, read> frame_a: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> frame_b: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read_write> out_verts: array<vec4<f32>>;

@compute @workgroup_size(64, 1, 1)
fn cs_skin_mdl(@builtin(global_invocation_id) gid: vec3<u32>) {
    let idx = gid.x;
    if (f32(idx) >= u.params.y) {
        return;
    }
    out_verts[idx] = mix(frame_a[idx], frame_b[idx], u.params.x);
}
