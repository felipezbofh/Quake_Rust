//! `lq-core` — shared Quake math, coordinate conversion, CVars, console buffer,
//! quality presets, deterministic FNV-1a hashing, and versioned save envelopes.

use std::collections::{BTreeMap, VecDeque};

use glam::Vec3;
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const SAVE_MAGIC: &str = "LQRS_SAVE";
pub const SAVE_VERSION: u32 = 1;

/// Map Quake difficulty level (`0..=3`) to its uppercase arcade/HUD name.
#[inline]
pub fn skill_name(skill: u8) -> &'static str {
    match skill {
        0 => "EASY",
        1 => "NORMAL",
        2 => "HARD",
        _ => "NIGHTMARE",
    }
}

/// Convert Quake Z-up coordinates `(x, y, z)` to right-handed GPU Y-up `(x, z, -y)`.
#[inline]
pub fn quake_to_gpu(v: [f32; 3]) -> [f32; 3] {
    [v[0], v[2], -v[1]]
}

/// Convert Quake Z-up `Vec3` to GPU Y-up `Vec3`.
#[inline]
pub fn q2g(v: Vec3) -> Vec3 {
    Vec3::new(v.x, v.z, -v.y)
}

/// Compute Quake `(forward, right, up)` unit basis vectors from `(pitch_deg, yaw_deg, roll_deg)`.
pub fn angle_vectors(pitch_deg: f32, yaw_deg: f32, roll_deg: f32) -> (Vec3, Vec3, Vec3) {
    let (sp, cp) = pitch_deg.to_radians().sin_cos();
    let (sy, cy) = yaw_deg.to_radians().sin_cos();
    let (sr, cr) = roll_deg.to_radians().sin_cos();

    let forward = Vec3::new(cp * cy, cp * sy, -sp);
    let right = Vec3::new(
        -1.0 * sr * sp * cy + -1.0 * cr * -sy,
        -1.0 * sr * sp * sy + -1.0 * cr * cy,
        -1.0 * sr * cp,
    );
    let up = Vec3::new(cr * sp * cy + -sr * -sy, cr * sp * sy + -sr * cy, cr * cp);
    (forward, right, up)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum QualityPreset {
    PiLow,
    ClassicPlus,
    Ultra,
}

impl QualityPreset {
    pub fn label(self) -> &'static str {
        match self {
            Self::PiLow => "pi-low",
            Self::ClassicPlus => "classic-plus",
            Self::Ultra => "ultra",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::PiLow => Self::ClassicPlus,
            Self::ClassicPlus => Self::Ultra,
            Self::Ultra => Self::PiLow,
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "pi-low" | "pi" | "low" => Some(Self::PiLow),
            "classic-plus" | "classic" | "medium" => Some(Self::ClassicPlus),
            "ultra" | "high" => Some(Self::Ultra),
            _ => None,
        }
    }
}

/// Runtime console variable store.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CvarStore {
    values: BTreeMap<String, String>,
}

impl Default for CvarStore {
    fn default() -> Self {
        let mut s = Self {
            values: BTreeMap::new(),
        };
        s.set("fov", "90");
        s.set("cl_bob", "0.02");
        s.set("cl_rollangle", "1.5");
        s.set("sv_gravity", "800");
        s.set("r_overbright", "1");
        s.set("r_crt", "0");
        s.set("r_preset", "classic-plus");
        s.set("cl_subtitles", "0");
        s.set("volume", "0.8");
        s.set("bgmvolume", "0.4");
        s
    }
}

impl CvarStore {
    pub fn set(&mut self, name: &str, val: &str) {
        self.values.insert(name.to_ascii_lowercase(), val.to_string());
    }

    pub fn get_str(&self, name: &str) -> Option<&str> {
        self.values.get(&name.to_ascii_lowercase()).map(String::as_str)
    }

    pub fn get_f32(&self, name: &str, default: f32) -> f32 {
        self.get_str(name)
            .and_then(|s| s.parse::<f32>().ok())
            .unwrap_or(default)
    }

    pub fn get_bool(&self, name: &str) -> bool {
        self.get_f32(name, 0.0) != 0.0
    }
}

/// Bounded ring-buffer console log.
#[derive(Clone, Debug)]
pub struct ConsoleLog {
    lines: VecDeque<String>,
    cap: usize,
}

impl Default for ConsoleLog {
    fn default() -> Self {
        Self {
            lines: VecDeque::with_capacity(128),
            cap: 128,
        }
    }
}

impl ConsoleLog {
    pub fn push(&mut self, line: impl Into<String>) {
        if self.lines.len() >= self.cap {
            self.lines.pop_front();
        }
        self.lines.push_back(line.into());
    }

    pub fn tail(&self, n: usize) -> impl Iterator<Item = &str> {
        let skip = self.lines.len().saturating_sub(n);
        self.lines.iter().skip(skip).map(String::as_str)
    }
}

/// Deterministic FNV-1a 64-bit state hasher.
pub struct StateHasher(u64);

impl Default for StateHasher {
    fn default() -> Self {
        Self(0xcbf29ce484222325)
    }
}

impl StateHasher {
    pub fn new() -> Self {
        Self::default()
    }
    #[inline]
    pub fn bytes(&mut self, data: &[u8]) {
        for &b in data {
            self.0 ^= b as u64;
            self.0 = self.0.wrapping_mul(0x100000001b3);
        }
    }
    #[inline]
    pub fn u32(&mut self, v: u32) {
        self.bytes(&v.to_le_bytes());
    }
    #[inline]
    pub fn u64(&mut self, v: u64) {
        self.bytes(&v.to_le_bytes());
    }
    #[inline]
    pub fn i32(&mut self, v: i32) {
        self.bytes(&v.to_le_bytes());
    }
    #[inline]
    pub fn f32(&mut self, v: f32) {
        self.bytes(&v.to_bits().to_le_bytes());
    }
    #[inline]
    pub fn finish(self) -> u64 {
        self.0
    }
}

#[derive(Error, Debug)]
pub enum SaveError {
    #[error("Serialization error: {0}")]
    Serde(#[from] serde_json::Error),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Invalid save header (expected '{SAVE_MAGIC}')")]
    BadMagic,
    #[error("Incompatible save version {found} (expected {SAVE_VERSION})")]
    VersionMismatch { found: u32 },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SaveEnvelope<T> {
    pub magic: String,
    pub version: u32,
    pub map_name: String,
    pub state_hash: u64,
    pub payload: T,
}

impl<T: Serialize + for<'de> Deserialize<'de>> SaveEnvelope<T> {
    pub fn new(map_name: String, state_hash: u64, payload: T) -> Self {
        Self {
            magic: SAVE_MAGIC.into(),
            version: SAVE_VERSION,
            map_name,
            state_hash,
            payload,
        }
    }

    pub fn to_json(&self) -> Result<String, SaveError> {
        Ok(serde_json::to_string_pretty(self)?)
    }

    pub fn from_json(json: &str) -> Result<Self, SaveError> {
        let env: Self = serde_json::from_str(json)?;
        if env.magic != SAVE_MAGIC {
            return Err(SaveError::BadMagic);
        }
        if env.version != SAVE_VERSION {
            return Err(SaveError::VersionMismatch { found: env.version });
        }
        Ok(env)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coord_conversion_and_angle_vectors() {
        let g = quake_to_gpu([10.0, 20.0, 30.0]);
        assert_eq!(g, [10.0, 30.0, -20.0]);
        let (fwd, right, up) = angle_vectors(0.0, 0.0, 0.0);
        assert!((fwd.x - 1.0).abs() < 1e-5);
        assert!((right.y + 1.0).abs() < 1e-5);
        assert!((up.z - 1.0).abs() < 1e-5);
    }

    #[test]
    fn cvar_and_hasher() {
        let mut c = CvarStore::default();
        assert_eq!(c.get_f32("fov", 0.0), 90.0);
        c.set("fov", "110");
        assert_eq!(c.get_f32("FOV", 0.0), 110.0);
        let mut h = StateHasher::new();
        h.u32(42);
        let v1 = h.finish();
        let mut h2 = StateHasher::new();
        h2.u32(42);
        assert_eq!(v1, h2.finish());
    }
}
