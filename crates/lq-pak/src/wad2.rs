//! Quake `WAD2` (`gfx.wad`) and standalone `.lmp` picture decoders.

use std::collections::HashMap;

use crate::palette::QuakePalette;

#[derive(Clone, Debug)]
pub struct PicLump {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl PicLump {
    pub fn parse_qpic(data: &[u8]) -> Option<Self> {
        if data.len() < 8 {
            return None;
        }
        let width = u32::from_le_bytes(data[0..4].try_into().ok()?);
        let height = u32::from_le_bytes(data[4..8].try_into().ok()?);
        let count = width.checked_mul(height)? as usize;
        if count == 0 || 8 + count > data.len() || width > 4096 || height > 4096 {
            return None;
        }
        Some(Self {
            width,
            height,
            pixels: data[8..8 + count].to_vec(),
        })
    }

    pub fn parse_conchars(data: &[u8]) -> Option<Self> {
        if data.len() < 128 * 128 {
            return None;
        }
        Some(Self {
            width: 128,
            height: 128,
            pixels: data[..128 * 128].to_vec(),
        })
    }

    pub fn to_rgba(&self, pal: &QuakePalette) -> Vec<u8> {
        pal.expand_rgba(&self.pixels, true)
    }

    /// Convert `CONCHARS` (index 0 = transparent) into bright grayscale RGBA for crisp color tinting.
    pub fn conchars_to_rgba_white(&self, pal: &QuakePalette) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.pixels.len() * 4);
        for &idx in &self.pixels {
            if idx == 0 {
                out.extend_from_slice(&[0, 0, 0, 0]);
            } else {
                let c = pal.rgb[idx as usize];
                let peak = c[0].max(c[1]).max(c[2]);
                let lum = ((peak as f32 * 1.25).min(255.0)) as u8;
                out.extend_from_slice(&[lum, lum, lum, 255]);
            }
        }
        out
    }
}

#[derive(Clone, Debug, Default)]
pub struct Wad2Archive {
    entries: HashMap<String, (u8, Vec<u8>)>,
}

impl Wad2Archive {
    pub fn parse(data: &[u8]) -> Option<Self> {
        if data.len() < 12 || &data[0..4] != b"WAD2" {
            return None;
        }
        let num = u32::from_le_bytes(data[4..8].try_into().ok()?) as usize;
        let off = u32::from_le_bytes(data[8..12].try_into().ok()?) as usize;
        if off.checked_add(num.checked_mul(32)?)? > data.len() {
            return None;
        }
        let mut entries = HashMap::new();
        for i in 0..num {
            let base = off + i * 32;
            let filepos = u32::from_le_bytes(data[base..base + 4].try_into().ok()?) as usize;
            let size = u32::from_le_bytes(data[base + 8..base + 12].try_into().ok()?) as usize;
            let kind = data[base + 12];
            let name_bytes = &data[base + 16..base + 32];
            let end = name_bytes.iter().position(|&b| b == 0).unwrap_or(16);
            let name = String::from_utf8_lossy(&name_bytes[..end]).to_ascii_lowercase();
            if filepos.checked_add(size).map_or(false, |e| e <= data.len()) {
                entries.insert(name, (kind, data[filepos..filepos + size].to_vec()));
            }
        }
        Some(Self { entries })
    }

    pub fn get_pic(&self, name: &str) -> Option<PicLump> {
        let key = name.to_ascii_lowercase();
        let (kind, bytes) = self.entries.get(&key)?;
        if key == "conchars" || *kind == 0x40 {
            PicLump::parse_conchars(bytes)
        } else {
            PicLump::parse_qpic(bytes)
        }
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(String::as_str)
    }
}
