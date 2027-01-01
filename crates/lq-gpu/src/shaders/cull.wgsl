// GPU Compute Stage 1: Frustum & PVS leaf-cluster culling.
// Writes visibility flags (1 = visible, 0 = culled) to storage buffer.

struct CullUniform {
    planes: array<vec4<f32>, 6>,
    counts: vec4<u32>, // x = num_clusters, _, _, _
};

struct Aabb {
    mins: vec4<f32>,
    maxs: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: CullUniform;
@group(0) @binding(1) var<storage, read> boxes: array<Aabb>;
@group(0) @binding(2) var<storage, read> pvs_bits: array<u32>;
@group(0) @binding(3) var<storage, read_write> vis_out: array<u32>;

@compute @workgroup_size(64, 1, 1)
fn cs_cull_clusters(@builtin(global_invocation_id) gid: vec3<u32>) {
    let idx = gid.x;
    if (idx >= u.counts.x) {
        return;
    }
    let word = pvs_bits[idx >> 5u];
    let in_pvs = (word & (1u << (idx & 31u))) != 0u;
    if (!in_pvs) {
        vis_out[idx] = 0u;
        return;
    }
    let bmin = boxes[idx].mins.xyz;
    let bmax = boxes[idx].maxs.xyz;
    var visible = 1u;
    for (var i = 0u; i < 6u; i = i + 1u) {
        let p = u.planes[i];
        let px = select(bmin.x, bmax.x, p.x >= 0.0);
        let py = select(bmin.y, bmax.y, p.y >= 0.0);
        let pz = select(bmin.z, bmax.z, p.z >= 0.0);
        if (dot(p.xyz, vec3<f32>(px, py, pz)) + p.w < 0.0) {
            visible = 0u;
            break;
        }
    }
    vis_out[idx] = visible;
}
