//! Bounds-checked Quake BSP parser supporting **BSP29**, **2PSB**, and **BSP2** (32-bit limits),
//! plus RLE PVS decompression and face lightmap extents.

use thiserror::Error;

use crate::entities::{parse_entities, EntityDict};
use crate::lit::LitData;

#[derive(Error, Debug)]
pub enum BspError {
    #[error("BSP file too small")]
    TooSmall,
    #[error("Unsupported BSP version/magic: {0:?}")]
    UnsupportedVersion([u8; 4]),
    #[error("BSP lump {0} out of bounds")]
    LumpOutOfBounds(usize),
}

/// Return `true` for solid BSP leaf/clipnode contents (`CONTENTS_SOLID` `-2` or `CONTENTS_SKY` `-6`).
#[inline]
pub fn is_solid_contents(c: i32) -> bool {
    c == -2 || c == -6
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BspFormat {
    Bsp29,
    Bsp2Psb,
    Bsp2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceKind {
    Normal,
    Sky,
    Liquid,
    FenceAlpha,
}

#[derive(Clone, Copy, Debug)]
pub struct BspPlane {
    pub normal: [f32; 3],
    pub dist: f32,
    pub plane_type: i32,
}

#[derive(Clone, Debug)]
pub struct BspTexture {
    pub name: String,
    pub width: u32,
    pub height: u32,
    /// Mip level 0 indexed pixels (empty for missing/external textures).
    pub pixels: Vec<u8>,
    pub kind: SurfaceKind,
}

#[derive(Clone, Copy, Debug)]
pub struct BspTexInfo {
    pub s_vec: [f32; 4],
    pub t_vec: [f32; 4],
    pub miptex: i32,
    pub flags: i32,
}

#[derive(Clone, Debug)]
pub struct BspFace {
    pub plane_num: u32,
    pub side: u32,
    pub first_edge: u32,
    pub num_edges: u32,
    pub texinfo: u32,
    pub styles: [u8; 4],
    pub light_ofs: i32,
    pub min_s: f32,
    pub min_t: f32,
    pub lm_w: u32,
    pub lm_h: u32,
}

#[derive(Clone, Debug)]
pub struct BspNode {
    pub plane_num: u32,
    /// Positive = node index, negative = `-(leaf_index + 1)`.
    pub children: [i32; 2],
    pub mins: [f32; 3],
    pub maxs: [f32; 3],
    pub first_face: u32,
    pub num_faces: u32,
}

#[derive(Clone, Debug)]
pub struct BspLeaf {
    pub contents: i32,
    pub vis_ofs: i32,
    pub mins: [f32; 3],
    pub maxs: [f32; 3],
    pub first_mark_surface: u32,
    pub num_mark_surfaces: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct BspModel {
    pub mins: [f32; 3],
    pub maxs: [f32; 3],
    pub origin: [f32; 3],
    pub headnode: [i32; 4],
    pub vis_leafs: i32,
    pub first_face: u32,
    pub num_faces: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct BspClipNode {
    pub plane_num: u32,
    pub children: [i32; 2],
}

#[derive(Clone, Debug)]
pub struct BspMap {
    pub name: String,
    pub format: BspFormat,
    pub entities: Vec<EntityDict>,
    pub planes: Vec<BspPlane>,
    pub textures: Vec<BspTexture>,
    pub vertices: Vec<[f32; 3]>,
    pub visibility: Vec<u8>,
    pub nodes: Vec<BspNode>,
    pub texinfos: Vec<BspTexInfo>,
    pub faces: Vec<BspFace>,
    pub lighting: Vec<u8>,
    pub lit_rgb: Option<Vec<u8>>,
    pub clipnodes: Vec<BspClipNode>,
    pub leafs: Vec<BspLeaf>,
    pub mark_surfaces: Vec<u32>,
    pub edges: Vec<[u32; 2]>,
    pub surfedges: Vec<i32>,
    pub models: Vec<BspModel>,
}

const LUMP_ENTITIES: usize = 0;
const LUMP_PLANES: usize = 1;
const LUMP_TEXTURES: usize = 2;
const LUMP_VERTEXES: usize = 3;
const LUMP_VISIBILITY: usize = 4;
const LUMP_NODES: usize = 5;
const LUMP_TEXINFO: usize = 6;
const LUMP_FACES: usize = 7;
const LUMP_LIGHTING: usize = 8;
const LUMP_CLIPNODES: usize = 9;
const LUMP_LEAFS: usize = 10;
const LUMP_MARKSURFACES: usize = 11;
const LUMP_EDGES: usize = 12;
const LUMP_SURFEDGES: usize = 13;
const LUMP_MODELS: usize = 14;

#[inline]
fn ri16(b: &[u8], o: usize) -> i16 {
    i16::from_le_bytes(b[o..o + 2].try_into().unwrap())
}
#[inline]
fn ru16(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes(b[o..o + 2].try_into().unwrap())
}
#[inline]
fn ri32(b: &[u8], o: usize) -> i32 {
    i32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
#[inline]
fn ru32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
#[inline]
fn rf32(b: &[u8], o: usize) -> f32 {
    f32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}

impl BspMap {
    pub fn parse(name: &str, data: &[u8], lit: Option<&LitData>) -> Result<Self, BspError> {
        if data.len() < 4 + 15 * 8 {
            return Err(BspError::TooSmall);
        }
        let magic: [u8; 4] = data[0..4].try_into().unwrap();
        let format = match &magic {
            b"\x1d\x00\x00\x00" => BspFormat::Bsp29,
            b"2PSB" => BspFormat::Bsp2Psb,
            b"BSP2" => BspFormat::Bsp2,
            _ => return Err(BspError::UnsupportedVersion(magic)),
        };

        let lump = |idx: usize| -> Result<&[u8], BspError> {
            let base = 4 + idx * 8;
            let off = ru32(data, base) as usize;
            let len = ru32(data, base + 4) as usize;
            let end = off.checked_add(len).ok_or(BspError::LumpOutOfBounds(idx))?;
            if end > data.len() {
                return Err(BspError::LumpOutOfBounds(idx));
            }
            Ok(&data[off..end])
        };

        let ent_str = String::from_utf8_lossy(lump(LUMP_ENTITIES)?);
        let entities = parse_entities(&ent_str);

        let planes: Vec<BspPlane> = lump(LUMP_PLANES)?
            .chunks_exact(20)
            .map(|c| BspPlane {
                normal: [rf32(c, 0), rf32(c, 4), rf32(c, 8)],
                dist: rf32(c, 12),
                plane_type: ri32(c, 16),
            })
            .collect();

        let textures = parse_textures(lump(LUMP_TEXTURES)?);

        let vertices: Vec<[f32; 3]> = lump(LUMP_VERTEXES)?
            .chunks_exact(12)
            .map(|c| [rf32(c, 0), rf32(c, 4), rf32(c, 8)])
            .collect();

        let visibility = lump(LUMP_VISIBILITY)?.to_vec();

        let nodes_raw = lump(LUMP_NODES)?;
        let nodes = match format {
            BspFormat::Bsp29 => nodes_raw
                .chunks_exact(24)
                .map(|c| BspNode {
                    plane_num: ru32(c, 0),
                    children: [ri16(c, 4) as i32, ri16(c, 6) as i32],
                    mins: [ri16(c, 8) as f32, ri16(c, 10) as f32, ri16(c, 12) as f32],
                    maxs: [ri16(c, 14) as f32, ri16(c, 16) as f32, ri16(c, 18) as f32],
                    first_face: ru16(c, 20) as u32,
                    num_faces: ru16(c, 22) as u32,
                })
                .collect(),
            BspFormat::Bsp2Psb => nodes_raw
                .chunks_exact(32)
                .map(|c| BspNode {
                    plane_num: ru32(c, 0),
                    children: [ri32(c, 4), ri32(c, 8)],
                    mins: [ri16(c, 12) as f32, ri16(c, 14) as f32, ri16(c, 16) as f32],
                    maxs: [ri16(c, 18) as f32, ri16(c, 20) as f32, ri16(c, 22) as f32],
                    first_face: ru32(c, 24),
                    num_faces: ru32(c, 28),
                })
                .collect(),
            BspFormat::Bsp2 => nodes_raw
                .chunks_exact(44)
                .map(|c| BspNode {
                    plane_num: ru32(c, 0),
                    children: [ri32(c, 4), ri32(c, 8)],
                    mins: [rf32(c, 12), rf32(c, 16), rf32(c, 20)],
                    maxs: [rf32(c, 24), rf32(c, 28), rf32(c, 32)],
                    first_face: ru32(c, 36),
                    num_faces: ru32(c, 40),
                })
                .collect(),
        };

        let texinfos: Vec<BspTexInfo> = lump(LUMP_TEXINFO)?
            .chunks_exact(40)
            .map(|c| BspTexInfo {
                s_vec: [rf32(c, 0), rf32(c, 4), rf32(c, 8), rf32(c, 12)],
                t_vec: [rf32(c, 16), rf32(c, 20), rf32(c, 24), rf32(c, 28)],
                miptex: ri32(c, 32),
                flags: ri32(c, 36),
            })
            .collect();

        let edges_raw = lump(LUMP_EDGES)?;
        let edges: Vec<[u32; 2]> = match format {
            BspFormat::Bsp29 => edges_raw
                .chunks_exact(4)
                .map(|c| [ru16(c, 0) as u32, ru16(c, 2) as u32])
                .collect(),
            BspFormat::Bsp2Psb | BspFormat::Bsp2 => edges_raw
                .chunks_exact(8)
                .map(|c| [ru32(c, 0), ru32(c, 4)])
                .collect(),
        };

        let surfedges: Vec<i32> = lump(LUMP_SURFEDGES)?
            .chunks_exact(4)
            .map(|c| ri32(c, 0))
            .collect();

        let faces_raw = lump(LUMP_FACES)?;
        let mut faces: Vec<BspFace> = match format {
            BspFormat::Bsp29 => faces_raw
                .chunks_exact(20)
                .map(|c| BspFace {
                    plane_num: ru16(c, 0) as u32,
                    side: ru16(c, 2) as u32,
                    first_edge: ru32(c, 4),
                    num_edges: ru16(c, 8) as u32,
                    texinfo: ru16(c, 10) as u32,
                    styles: [c[12], c[13], c[14], c[15]],
                    light_ofs: ri32(c, 16),
                    min_s: 0.0,
                    min_t: 0.0,
                    lm_w: 1,
                    lm_h: 1,
                })
                .collect(),
            BspFormat::Bsp2Psb | BspFormat::Bsp2 => faces_raw
                .chunks_exact(28)
                .map(|c| BspFace {
                    plane_num: ru32(c, 0),
                    side: ru32(c, 4),
                    first_edge: ru32(c, 8),
                    num_edges: ru32(c, 12),
                    texinfo: ru32(c, 16),
                    styles: [c[20], c[21], c[22], c[23]],
                    light_ofs: ri32(c, 24),
                    min_s: 0.0,
                    min_t: 0.0,
                    lm_w: 1,
                    lm_h: 1,
                })
                .collect(),
        };

        let lighting = lump(LUMP_LIGHTING)?.to_vec();
        let lit_rgb = lit.map(|l| l.rgb.clone());

        let clip_raw = lump(LUMP_CLIPNODES)?;
        let decode_cn = |raw: u16| -> i32 {
            if raw >= 0xFFF0 {
                raw as i16 as i32
            } else {
                raw as i32
            }
        };
        let clipnodes: Vec<BspClipNode> = match format {
            BspFormat::Bsp29 => clip_raw
                .chunks_exact(8)
                .map(|c| BspClipNode {
                    plane_num: ru32(c, 0),
                    children: [decode_cn(ru16(c, 4)), decode_cn(ru16(c, 6))],
                })
                .collect(),
            BspFormat::Bsp2Psb | BspFormat::Bsp2 => clip_raw
                .chunks_exact(12)
                .map(|c| BspClipNode {
                    plane_num: ru32(c, 0),
                    children: [ri32(c, 4), ri32(c, 8)],
                })
                .collect(),
        };

        let leafs_raw = lump(LUMP_LEAFS)?;
        let leafs: Vec<BspLeaf> = match format {
            BspFormat::Bsp29 => leafs_raw
                .chunks_exact(28)
                .map(|c| BspLeaf {
                    contents: ri32(c, 0),
                    vis_ofs: ri32(c, 4),
                    mins: [ri16(c, 8) as f32, ri16(c, 10) as f32, ri16(c, 12) as f32],
                    maxs: [ri16(c, 14) as f32, ri16(c, 16) as f32, ri16(c, 18) as f32],
                    first_mark_surface: ru16(c, 20) as u32,
                    num_mark_surfaces: ru16(c, 22) as u32,
                })
                .collect(),
            BspFormat::Bsp2Psb => leafs_raw
                .chunks_exact(32)
                .map(|c| BspLeaf {
                    contents: ri32(c, 0),
                    vis_ofs: ri32(c, 4),
                    mins: [ri16(c, 8) as f32, ri16(c, 10) as f32, ri16(c, 12) as f32],
                    maxs: [ri16(c, 14) as f32, ri16(c, 16) as f32, ri16(c, 18) as f32],
                    first_mark_surface: ru32(c, 20),
                    num_mark_surfaces: ru32(c, 24),
                })
                .collect(),
            BspFormat::Bsp2 => leafs_raw
                .chunks_exact(44)
                .map(|c| BspLeaf {
                    contents: ri32(c, 0),
                    vis_ofs: ri32(c, 4),
                    mins: [rf32(c, 8), rf32(c, 12), rf32(c, 16)],
                    maxs: [rf32(c, 20), rf32(c, 24), rf32(c, 28)],
                    first_mark_surface: ru32(c, 32),
                    num_mark_surfaces: ru32(c, 36),
                })
                .collect(),
        };

        let mark_raw = lump(LUMP_MARKSURFACES)?;
        let mark_surfaces: Vec<u32> = match format {
            BspFormat::Bsp29 => mark_raw.chunks_exact(2).map(|c| ru16(c, 0) as u32).collect(),
            BspFormat::Bsp2Psb | BspFormat::Bsp2 => mark_raw.chunks_exact(4).map(|c| ru32(c, 0)).collect(),
        };

        let models: Vec<BspModel> = lump(LUMP_MODELS)?
            .chunks_exact(64)
            .map(|c| BspModel {
                mins: [rf32(c, 0), rf32(c, 4), rf32(c, 8)],
                maxs: [rf32(c, 12), rf32(c, 16), rf32(c, 20)],
                origin: [rf32(c, 24), rf32(c, 28), rf32(c, 32)],
                headnode: [ri32(c, 36), ri32(c, 40), ri32(c, 44), ri32(c, 48)],
                vis_leafs: ri32(c, 52),
                first_face: ru32(c, 56),
                num_faces: ru32(c, 60),
            })
            .collect();

        // Compute face lightmap extents.
        for face in &mut faces {
            let Some(ti) = texinfos.get(face.texinfo as usize) else {
                continue;
            };
            let mut min_s = f32::MAX;
            let mut min_t = f32::MAX;
            let mut max_s = f32::MIN;
            let mut max_t = f32::MIN;
            for ei in 0..face.num_edges {
                let se_idx = face.first_edge as usize + ei as usize;
                let Some(&se) = surfedges.get(se_idx) else {
                    continue;
                };
                let edge_idx = se.unsigned_abs() as usize;
                let Some(&edge) = edges.get(edge_idx) else {
                    continue;
                };
                let vi = if se >= 0 { edge[0] } else { edge[1] } as usize;
                let Some(&v) = vertices.get(vi) else {
                    continue;
                };
                let s = v[0] * ti.s_vec[0] + v[1] * ti.s_vec[1] + v[2] * ti.s_vec[2] + ti.s_vec[3];
                let t = v[0] * ti.t_vec[0] + v[1] * ti.t_vec[1] + v[2] * ti.t_vec[2] + ti.t_vec[3];
                min_s = min_s.min(s);
                max_s = max_s.max(s);
                min_t = min_t.min(t);
                max_t = max_t.max(t);
            }
            if min_s <= max_s && min_t <= max_t {
                let bmin_s = (min_s / 16.0).floor();
                let bmax_s = (max_s / 16.0).ceil();
                let bmin_t = (min_t / 16.0).floor();
                let bmax_t = (max_t / 16.0).ceil();
                face.min_s = bmin_s * 16.0;
                face.min_t = bmin_t * 16.0;
                face.lm_w = ((bmax_s - bmin_s) as i32 + 1).clamp(1, 256) as u32;
                face.lm_h = ((bmax_t - bmin_t) as i32 + 1).clamp(1, 256) as u32;
            }
        }

        Ok(Self {
            name: name.to_string(),
            format,
            entities,
            planes,
            textures,
            vertices,
            visibility,
            nodes,
            texinfos,
            faces,
            lighting,
            lit_rgb,
            clipnodes,
            leafs,
            mark_surfaces,
            edges,
            surfedges,
            models,
        })
    }

    pub fn face_vertices(&self, face: &BspFace) -> Vec<[f32; 3]> {
        let mut pts = Vec::with_capacity(face.num_edges as usize);
        for ei in 0..face.num_edges {
            let se_idx = face.first_edge as usize + ei as usize;
            let Some(&se) = self.surfedges.get(se_idx) else {
                continue;
            };
            let Some(&edge) = self.edges.get(se.unsigned_abs() as usize) else {
                continue;
            };
            let vi = if se >= 0 { edge[0] } else { edge[1] } as usize;
            if let Some(&v) = self.vertices.get(vi) {
                pts.push(v);
            }
        }
        pts
    }

    /// Find the BSP leaf index containing `pos` in hull 0.
    pub fn point_in_leaf(&self, pos: [f32; 3]) -> usize {
        if self.nodes.is_empty() || self.leafs.is_empty() {
            return 0;
        }
        let mut num: i32 = 0;
        let mut guard = 0usize;
        while num >= 0 && guard < self.nodes.len() + 8 {
            guard += 1;
            let Some(node) = self.nodes.get(num as usize) else {
                return 0;
            };
            let Some(plane) = self.planes.get(node.plane_num as usize) else {
                return 0;
            };
            let d = pos[0] * plane.normal[0] + pos[1] * plane.normal[1] + pos[2] * plane.normal[2] - plane.dist;
            num = if d >= 0.0 { node.children[0] } else { node.children[1] };
        }
        let leaf = (-(num + 1)).max(0) as usize;
        leaf.min(self.leafs.len() - 1)
    }

    /// Decompress RLE PVS bitset for a given leaf index (returns `Vec<bool>` of length `leafs.len()`).
    pub fn decompress_pvs(&self, leaf_idx: usize) -> Vec<bool> {
        let num_leafs = self.leafs.len();
        let Some(leaf) = self.leafs.get(leaf_idx) else {
            return vec![true; num_leafs];
        };
        if leaf.vis_ofs < 0 || self.visibility.is_empty() {
            return vec![true; num_leafs];
        }
        let mut vis = vec![false; num_leafs];
        vis[0] = true;
        let mut in_pos = leaf.vis_ofs as usize;
        let mut out_leaf = 1usize;
        while out_leaf < num_leafs && in_pos < self.visibility.len() {
            let b = self.visibility[in_pos];
            in_pos += 1;
            if b == 0 {
                if in_pos >= self.visibility.len() {
                    break;
                }
                let count = self.visibility[in_pos] as usize;
                in_pos += 1;
                out_leaf += count * 8;
            } else {
                for bit in 0..8 {
                    if (b & (1 << bit)) != 0 && out_leaf + bit < num_leafs {
                        vis[out_leaf + bit] = true;
                    }
                }
                out_leaf += 8;
            }
        }
        vis
    }

    /// Hull contents test (`-1` = empty, `-2` = solid, `-3` = water, `-4` = slime, `-5` = lava).
    ///
    /// Note: Hull 0 uses `self.nodes` + `self.leafs`, whereas hulls 1..=3 use `self.clipnodes`.
    /// Fails closed (`-2` solid) on out-of-bounds indices or overflowed traversal guards.
    pub fn hull_point_contents(&self, hull_idx: usize, model_idx: usize, pos: [f32; 3]) -> i32 {
        let Some(model) = self.models.get(model_idx) else {
            return -1;
        };
        if hull_idx == 0 {
            let mut num = model.headnode[0];
            let mut guard = 0usize;
            while num >= 0 && guard < 4096 {
                guard += 1;
                let Some(node) = self.nodes.get(num as usize) else {
                    return -2;
                };
                let Some(plane) = self.planes.get(node.plane_num as usize) else {
                    return -2;
                };
                let d = pos[0] * plane.normal[0] + pos[1] * plane.normal[1] + pos[2] * plane.normal[2] - plane.dist;
                num = if d >= 0.0 { node.children[0] } else { node.children[1] };
            }
            if num >= 0 {
                return -2;
            }
            let leaf_idx = (-(num + 1)).max(0) as usize;
            return self.leafs.get(leaf_idx).map_or(-2, |l| l.contents);
        }

        let mut num = model.headnode[hull_idx.min(3)];
        let mut guard = 0usize;
        while num >= 0 && guard < 4096 {
            guard += 1;
            let Some(cn) = self.clipnodes.get(num as usize) else {
                return -2;
            };
            let Some(plane) = self.planes.get(cn.plane_num as usize) else {
                return -2;
            };
            let d = pos[0] * plane.normal[0] + pos[1] * plane.normal[1] + pos[2] * plane.normal[2] - plane.dist;
            num = if d >= 0.0 { cn.children[0] } else { cn.children[1] };
        }
        if num >= 0 {
            -2
        } else {
            num
        }
    }

    /// Music track number from `worldspawn` `"sounds"` (`2..=11`, defaulting to `2`).
    pub fn music_track(&self) -> u8 {
        self.entities
            .first()
            .and_then(|e| e.get("sounds"))
            .and_then(|s| s.trim().parse::<u8>().ok())
            .filter(|&n| (2..=11).contains(&n))
            .unwrap_or(2)
    }

    /// Sample approximate RGB light intensity at a world point (used for `.mdl` entity lighting).
    pub fn sample_light_at(&self, pos: [f32; 3]) -> [f32; 3] {
        let leaf_idx = self.point_in_leaf(pos);
        let Some(leaf) = self.leafs.get(leaf_idx) else {
            return [0.6, 0.6, 0.6];
        };
        let mut best = [0.45f32, 0.45, 0.45];
        for i in 0..leaf.num_mark_surfaces.min(16) {
            let ms_i = leaf.first_mark_surface as usize + i as usize;
            let Some(&fi) = self.mark_surfaces.get(ms_i) else {
                continue;
            };
            let Some(face) = self.faces.get(fi as usize) else {
                continue;
            };
            if face.light_ofs < 0 {
                continue;
            }
            if let Some(lit) = &self.lit_rgb {
                let off = (face.light_ofs as usize).saturating_mul(3);
                if off + 3 <= lit.len() {
                    best = [
                        (lit[off] as f32 / 180.0).clamp(0.22, 1.35),
                        (lit[off + 1] as f32 / 180.0).clamp(0.22, 1.35),
                        (lit[off + 2] as f32 / 180.0).clamp(0.22, 1.35),
                    ];
                    break;
                }
            } else if (face.light_ofs as usize) < self.lighting.len() {
                let l = (self.lighting[face.light_ofs as usize] as f32 / 180.0).clamp(0.25, 1.25);
                best = [l, l, l];
                break;
            }
        }
        best
    }
}

fn parse_textures(raw: &[u8]) -> Vec<BspTexture> {
    if raw.len() < 4 {
        return Vec::new();
    }
    let num = ru32(raw, 0) as usize;
    let mut out = Vec::with_capacity(num.min(4096));
    for i in 0..num {
        let off_pos = 4 + i * 4;
        if off_pos + 4 > raw.len() {
            break;
        }
        let off_i = ri32(raw, off_pos);
        if off_i < 0 {
            out.push(BspTexture {
                name: format!("missing_{i}"),
                width: 0,
                height: 0,
                pixels: Vec::new(),
                kind: SurfaceKind::Normal,
            });
            continue;
        }
        let off = off_i as usize;
        if off + 40 > raw.len() {
            out.push(BspTexture {
                name: format!("trunc_{i}"),
                width: 0,
                height: 0,
                pixels: Vec::new(),
                kind: SurfaceKind::Normal,
            });
            continue;
        }
        let nb = &raw[off..off + 16];
        let end = nb.iter().position(|&b| b == 0).unwrap_or(16);
        let name = String::from_utf8_lossy(&nb[..end]).to_ascii_lowercase();
        let width = ru32(raw, off + 16);
        let height = ru32(raw, off + 20);
        let mip0_off = ru32(raw, off + 24) as usize;
        let kind = if name.starts_with("sky") {
            SurfaceKind::Sky
        } else if name.starts_with('*') {
            SurfaceKind::Liquid
        } else if name.starts_with('{') {
            SurfaceKind::FenceAlpha
        } else {
            SurfaceKind::Normal
        };
        let mut pixels = Vec::new();
        if width > 0 && height > 0 && width <= 2048 && height <= 2048 && mip0_off > 0 {
            if let Some(sz) = (width as usize).checked_mul(height as usize) {
                if let Some(start) = off.checked_add(mip0_off) {
                    if let Some(p_end) = start.checked_add(sz) {
                        if p_end <= raw.len() {
                            pixels = raw[start..p_end].to_vec();
                        }
                    }
                }
            }
        }
        out.push(BspTexture {
            name,
            width,
            height,
            pixels,
            kind,
        });
    }
    out
}
