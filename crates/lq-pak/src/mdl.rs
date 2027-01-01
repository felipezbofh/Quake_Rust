//! Quake Alias Model (`.mdl`, magic `IDPO`, version 6) decoder.

use crate::palette::QuakePalette;

#[derive(Clone, Debug)]
pub struct MdlFrameVert {
    pub pos: [f32; 3],
    pub normal_idx: u8,
}

#[derive(Clone, Debug)]
pub struct MdlFrame {
    pub name: String,
    pub verts: Vec<MdlFrameVert>,
}

#[derive(Clone, Debug)]
pub struct MdlTriangle {
    pub faces_front: bool,
    pub indices: [usize; 3],
}

#[derive(Clone, Debug)]
pub struct MdlModel {
    pub skin_width: u32,
    pub skin_height: u32,
    pub skin_rgba: Vec<u8>,
    /// Pre-expanded `(u, v)` texture coordinates per triangle corner (handles `onseam`!).
    pub tri_uvs: Vec<[[f32; 2]; 3]>,
    pub triangles: Vec<MdlTriangle>,
    pub frames: Vec<MdlFrame>,
    pub num_verts: usize,
}

impl MdlModel {
    pub fn parse(data: &[u8], pal: &QuakePalette) -> Option<Self> {
        if data.len() < 84 || &data[0..4] != b"IDPO" {
            return None;
        }
        let version = i32::from_le_bytes(data[4..8].try_into().ok()?);
        if version != 6 {
            return None;
        }

        let f = |off: usize| f32::from_le_bytes(data[off..off + 4].try_into().unwrap());
        let i = |off: usize| i32::from_le_bytes(data[off..off + 4].try_into().unwrap());

        let scale = [f(8), f(12), f(16)];
        let translate = [f(20), f(24), f(28)];
        let num_skins = i(48).max(0) as usize;
        let skin_w = i(52).max(0) as usize;
        let skin_h = i(56).max(0) as usize;
        let num_verts = i(60).max(0) as usize;
        let num_tris = i(64).max(0) as usize;
        let num_frames = i(68).max(0) as usize;

        if skin_w == 0 || skin_h == 0 || num_verts == 0 || num_tris == 0 || num_frames == 0 {
            return None;
        }

        let mut cursor = 84usize;
        let mut first_skin = Vec::new();
        for s in 0..num_skins {
            if cursor + 4 > data.len() { return None; }
            let group = i32::from_le_bytes(data[cursor..cursor + 4].try_into().ok()?);
            cursor += 4;
            if group == 0 {
                let sz = skin_w.checked_mul(skin_h)?;
                if cursor + sz > data.len() { return None; }
                if s == 0 {
                    first_skin = data[cursor..cursor + sz].to_vec();
                }
                cursor += sz;
            } else {
                if cursor + 4 > data.len() { return None; }
                let nb = i32::from_le_bytes(data[cursor..cursor + 4].try_into().ok()?).max(0) as usize;
                cursor += 4 + nb * 4;
                let sz = skin_w.checked_mul(skin_h)?;
                for g in 0..nb {
                    if cursor + sz > data.len() { return None; }
                    if s == 0 && g == 0 {
                        first_skin = data[cursor..cursor + sz].to_vec();
                    }
                    cursor += sz;
                }
            }
        }
        let skin_rgba = if first_skin.is_empty() {
            vec![180; skin_w * skin_h * 4]
        } else {
            pal.expand_rgba(&first_skin, false)
        };

        // stverts
        if cursor + num_verts * 12 > data.len() {
            return None;
        }
        let mut stverts = Vec::with_capacity(num_verts);
        for _ in 0..num_verts {
            let onseam = i32::from_le_bytes(data[cursor..cursor + 4].try_into().ok()?) != 0;
            let s = i32::from_le_bytes(data[cursor + 4..cursor + 8].try_into().ok()?);
            let t = i32::from_le_bytes(data[cursor + 8..cursor + 12].try_into().ok()?);
            stverts.push((onseam, s as f32, t as f32));
            cursor += 12;
        }

        // triangles
        if cursor + num_tris * 16 > data.len() {
            return None;
        }
        let mut triangles = Vec::with_capacity(num_tris);
        let mut tri_uvs = Vec::with_capacity(num_tris);
        let sw = skin_w as f32;
        let sh = skin_h as f32;
        for _ in 0..num_tris {
            let faces_front = i32::from_le_bytes(data[cursor..cursor + 4].try_into().ok()?) != 0;
            let v0 = i32::from_le_bytes(data[cursor + 4..cursor + 8].try_into().ok()?) as usize;
            let v1 = i32::from_le_bytes(data[cursor + 8..cursor + 12].try_into().ok()?) as usize;
            let v2 = i32::from_le_bytes(data[cursor + 12..cursor + 16].try_into().ok()?) as usize;
            cursor += 16;
            if v0 >= num_verts || v1 >= num_verts || v2 >= num_verts {
                return None;
            }
            let uvs = [v0, v1, v2].map(|vi| {
                let (onseam, mut s, t) = stverts[vi];
                if !faces_front && onseam {
                    s += sw * 0.5;
                }
                [(s + 0.5) / sw, (t + 0.5) / sh]
            });
            triangles.push(MdlTriangle {
                faces_front,
                indices: [v0, v1, v2],
            });
            tri_uvs.push(uvs);
        }

        // frames
        let mut frames = Vec::with_capacity(num_frames);
        let read_simple_frame = |cur: &mut usize| -> Option<MdlFrame> {
            // bboxmin (4) + bboxmax (4) + name (16) = 24 bytes
            if *cur + 24 > data.len() {
                return None;
            }
            let nb = &data[*cur + 8..*cur + 24];
            let end = nb.iter().position(|&b| b == 0).unwrap_or(16);
            let name = String::from_utf8_lossy(&nb[..end]).into_owned();
            *cur += 24;
            if *cur + num_verts * 4 > data.len() {
                return None;
            }
            let mut verts = Vec::with_capacity(num_verts);
            for _ in 0..num_verts {
                let vx = data[*cur] as f32 * scale[0] + translate[0];
                let vy = data[*cur + 1] as f32 * scale[1] + translate[1];
                let vz = data[*cur + 2] as f32 * scale[2] + translate[2];
                let ni = data[*cur + 3];
                verts.push(MdlFrameVert {
                    pos: [vx, vy, vz],
                    normal_idx: ni,
                });
                *cur += 4;
            }
            Some(MdlFrame { name, verts })
        };

        for _ in 0..num_frames {
            if cursor + 4 > data.len() {
                break;
            }
            let ftype = i32::from_le_bytes(data[cursor..cursor + 4].try_into().ok()?);
            cursor += 4;
            if ftype == 0 {
                if let Some(fr) = read_simple_frame(&mut cursor) {
                    frames.push(fr);
                }
            } else {
                if cursor + 12 > data.len() {
                    break;
                }
                let nb = i32::from_le_bytes(data[cursor..cursor + 4].try_into().ok()?).max(0) as usize;
                cursor += 12 + nb * 4;
                for _ in 0..nb {
                    if let Some(fr) = read_simple_frame(&mut cursor) {
                        frames.push(fr);
                    }
                }
            }
        }

        if frames.is_empty() {
            return None;
        }
        Some(Self {
            skin_width: skin_w as u32,
            skin_height: skin_h as u32,
            skin_rgba,
            tri_uvs,
            triangles,
            frames,
            num_verts,
        })
    }
}
