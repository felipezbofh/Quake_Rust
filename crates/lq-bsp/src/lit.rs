//! Colored RGB lightmap (`.lit`, magic `QLIT`, version `1`) loader.

#[derive(Clone, Debug)]
pub struct LitData {
    /// Raw RGB triples (`len == lightmap_bytes.len() * 3`).
    pub rgb: Vec<u8>,
}

impl LitData {
    pub fn parse(data: &[u8]) -> Option<Self> {
        if data.len() < 8 || &data[0..4] != b"QLIT" {
            return None;
        }
        let ver = u32::from_le_bytes(data[4..8].try_into().ok()?);
        if ver != 1 {
            return None;
        }
        Some(Self {
            rgb: data[8..].to_vec(),
        })
    }
}
