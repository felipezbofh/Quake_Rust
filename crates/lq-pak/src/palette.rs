//! Quake palette (`gfx/palette.lmp`, 256 RGB colors). Palette indices `224..=255` are fullbright.

#[derive(Clone, Debug)]
pub struct QuakePalette {
    pub rgb: [[u8; 3]; 256],
}

impl Default for QuakePalette {
    fn default() -> Self {
        let mut rgb = [[0u8; 3]; 256];
        for i in 0..256 {
            let v = i as u8;
            rgb[i] = [v, v, v];
        }
        Self { rgb }
    }
}

impl QuakePalette {
    pub fn parse(data: &[u8]) -> Option<Self> {
        if data.len() < 768 {
            return None;
        }
        let mut rgb = [[0u8; 3]; 256];
        for i in 0..256 {
            rgb[i] = [data[i * 3], data[i * 3 + 1], data[i * 3 + 2]];
        }
        Some(Self { rgb })
    }

    /// Decode an indexed pixel into RGBA (`255` = transparent when `transparent_255` is true).
    #[inline]
    pub fn rgba(&self, idx: u8, transparent_255: bool) -> [u8; 4] {
        if transparent_255 && idx == 255 {
            [0, 0, 0, 0]
        } else {
            let c = self.rgb[idx as usize];
            [c[0], c[1], c[2], 255]
        }
    }

    /// Whether a palette index is a Quake fullbright (self-lit) color.
    #[inline]
    pub fn is_fullbright(idx: u8) -> bool {
        idx >= 224 && idx < 255
    }

    /// Expand an indexed image into RGBA8 bytes plus optional fullbright alpha mask (`255` = glow).
    pub fn expand_rgba(&self, indices: &[u8], transparent_255: bool) -> Vec<u8> {
        let mut out = Vec::with_capacity(indices.len() * 4);
        for &idx in indices {
            out.extend_from_slice(&self.rgba(idx, transparent_255));
        }
        out
    }

    /// Expand indexed world texture to RGBA where RGB = color and A = `255` (opaque) or `0` (cutout)
    /// plus a separate fullbright mask (`255` if index in `224..=254`, else `0`).
    pub fn expand_world_tex(&self, indices: &[u8], is_fence: bool) -> (Vec<u8>, Vec<u8>) {
        let mut rgba = Vec::with_capacity(indices.len() * 4);
        let mut glow = Vec::with_capacity(indices.len() * 4);
        for &idx in indices {
            let is_trans = is_fence && idx == 255;
            if is_trans {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
                glow.extend_from_slice(&[0, 0, 0, 0]);
            } else {
                let c = self.rgb[idx as usize];
                rgba.extend_from_slice(&[c[0], c[1], c[2], 255]);
                if Self::is_fullbright(idx) {
                    glow.extend_from_slice(&[c[0], c[1], c[2], 255]);
                } else {
                    glow.extend_from_slice(&[0, 0, 0, 255]);
                }
            }
        }
        (rgba, glow)
    }
}
