//! `lq-pak` — multi-layer PAK/ZIP/directory virtual filesystem with strict path-traversal
//! protection, SHA-256 verification, and decoders for `palette.lmp`, `WAD2`, `.mdl`, and `.wav`.

pub mod mdl;
pub mod palette;
pub mod wad2;
pub mod wav;

use std::collections::{BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use thiserror::Error;
use zip::ZipArchive;

pub use mdl::{MdlFrame, MdlFrameVert, MdlModel, MdlTriangle};
pub use palette::QuakePalette;
pub use wad2::{PicLump, Wad2Archive};
pub use wav::WavSound;

pub const MC_Q30TH_JAM_SHA256: &str =
    "195a2fe426b99d6642866d4e6fbca06c0e0ad9175e9d7eb936eff2a62bc4e5b6";
pub const MC_Q30TH_PROGS_PREFIX: &str = "c50db4a";
pub const QUAKE_MIRRORED_SHA256: &str =
    "c2656c5409f799dc9185272e43224a9571d0c0048b2c8962f5391aa05c0dc8d5";

#[derive(Error, Debug)]
pub enum PakError {
    #[error("I/O error on {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("Invalid PAK archive: {0}")]
    InvalidPak(&'static str),
    #[error("ZIP error: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("Unsafe path rejected (traversal / absolute / NUL): {0}")]
    UnsafePath(String),
    #[error("SHA-256 mismatch for {name}: expected {expected}, got {actual}")]
    ChecksumMismatch {
        name: String,
        expected: String,
        actual: String,
    },
}

pub type PakResult<T> = Result<T, PakError>;

/// Normalize a virtual Quake path and reject any traversal/absolute/NUL tricks.
pub fn sanitize_vfs_path(raw: &str) -> PakResult<String> {
    if raw.contains('\0') {
        return Err(PakError::UnsafePath(raw.into()));
    }
    let normalized = raw.replace('\\', "/");
    if normalized.starts_with('/') || normalized.contains(':') {
        return Err(PakError::UnsafePath(raw.into()));
    }
    let mut parts = Vec::new();
    for seg in normalized.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(PakError::UnsafePath(raw.into()));
        }
        parts.push(seg.to_ascii_lowercase());
    }
    Ok(parts.join("/"))
}

pub fn sha256_bytes(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    hex::encode(h.finalize())
}

pub fn sha256_file(path: &Path) -> PakResult<String> {
    let mut f = File::open(path).map_err(|source| PakError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = f.read(&mut buf).map_err(|source| PakError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}

#[derive(Debug)]
struct PakFile {
    path: PathBuf,
    entries: HashMap<String, (u64, u64)>,
}

impl PakFile {
    fn open(path: &Path) -> PakResult<Self> {
        let mut f = File::open(path).map_err(|source| PakError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        let mut hdr = [0u8; 12];
        f.read_exact(&mut hdr).map_err(|source| PakError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        if &hdr[0..4] != b"PACK" {
            return Err(PakError::InvalidPak("magic must be PACK"));
        }
        let dir_off = u32::from_le_bytes(hdr[4..8].try_into().unwrap()) as u64;
        let dir_len = u32::from_le_bytes(hdr[8..12].try_into().unwrap()) as usize;
        if dir_len % 64 != 0 {
            return Err(PakError::InvalidPak("directory size not multiple of 64"));
        }
        let mut dir_buf = vec![0u8; dir_len];
        use std::io::{Seek, SeekFrom};
        f.seek(SeekFrom::Start(dir_off)).map_err(|source| PakError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        f.read_exact(&mut dir_buf).map_err(|source| PakError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        let mut entries = HashMap::new();
        for chunk in dir_buf.chunks_exact(64) {
            let end = chunk[..56].iter().position(|&b| b == 0).unwrap_or(56);
            let raw_name = String::from_utf8_lossy(&chunk[..end]);
            let Ok(name) = sanitize_vfs_path(&raw_name) else {
                continue;
            };
            let pos = u32::from_le_bytes(chunk[56..60].try_into().unwrap()) as u64;
            let sz = u32::from_le_bytes(chunk[60..64].try_into().unwrap()) as u64;
            entries.insert(name, (pos, sz));
        }
        Ok(Self {
            path: path.to_path_buf(),
            entries,
        })
    }

    fn read(&self, key: &str) -> Option<Vec<u8>> {
        let &(pos, sz) = self.entries.get(key)?;
        use std::io::{Seek, SeekFrom};
        let mut f = File::open(&self.path).ok()?;
        f.seek(SeekFrom::Start(pos)).ok()?;
        let mut out = vec![0u8; sz as usize];
        f.read_exact(&mut out).ok()?;
        Some(out)
    }
}

#[derive(Debug)]
struct ZipLayer {
    path: PathBuf,
    /// Maps normalized virtual path (with optional `mc_q30th_jam/` prefix stripped) -> zip entry name.
    entries: HashMap<String, String>,
}

impl ZipLayer {
    fn open(path: &Path, strip_prefix: Option<&str>) -> PakResult<Self> {
        let f = File::open(path).map_err(|source| PakError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        let mut z = ZipArchive::new(f)?;
        let mut raw_entries = Vec::new();
        for i in 0..z.len() {
            let Ok(entry) = z.by_index(i) else {
                continue;
            };
            if entry.is_dir() {
                continue;
            }
            let Ok(san) = sanitize_vfs_path(entry.name()) else {
                continue;
            };
            raw_entries.push((san, entry.name().to_string()));
        }

        let auto_pref = if strip_prefix.is_none() && !raw_entries.is_empty() {
            let first_seg = raw_entries[0]
                .0
                .split_once('/')
                .map(|(head, _)| head.to_string());
            match first_seg {
                Some(seg)
                    if !matches!(
                        seg.as_str(),
                        "maps" | "progs" | "sound" | "gfx" | "music" | "bots"
                    ) && raw_entries.iter().all(|(san, _)| {
                        san.starts_with(&format!("{seg}/"))
                    }) =>
                {
                    Some(format!("{seg}/"))
                }
                _ => None,
            }
        } else {
            None
        };

        let pref = strip_prefix
            .map(|s| format!("{}/", s.trim_end_matches('/').to_ascii_lowercase()))
            .or(auto_pref);
        let mut entries = HashMap::with_capacity(raw_entries.len());
        for (san, orig) in raw_entries {
            let mapped = if let Some(p) = &pref {
                san.strip_prefix(p).unwrap_or(&san).to_string()
            } else {
                san
            };
            entries.insert(mapped, orig);
        }
        Ok(Self {
            path: path.to_path_buf(),
            entries,
        })
    }

    fn read(&self, key: &str) -> Option<Vec<u8>> {
        let real = self.entries.get(key)?;
        let f = File::open(&self.path).ok()?;
        let mut z = ZipArchive::new(f).ok()?;
        let mut entry = z.by_name(real).ok()?;
        let mut out = Vec::with_capacity(entry.size() as usize);
        entry.read_to_end(&mut out).ok()?;
        Some(out)
    }
}

#[derive(Debug)]
enum Layer {
    Dir(PathBuf),
    Pak(PakFile),
    Zip(ZipLayer),
}

/// Multi-layer Quake virtual filesystem (later layers override earlier layers).
#[derive(Debug, Default)]
pub struct Vfs {
    layers: Vec<Layer>,
}

impl Vfs {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn mount_dir(&mut self, dir: impl AsRef<Path>) {
        let p = dir.as_ref().to_path_buf();
        if p.is_dir() {
            // Auto-mount any pak*.pak inside in sorted order, then loose dir on top.
            if let Ok(rd) = fs::read_dir(&p) {
                let mut paks: Vec<PathBuf> = rd
                    .filter_map(|e| e.ok().map(|e| e.path()))
                    .filter(|pp| {
                        pp.extension()
                            .map_or(false, |e| e.eq_ignore_ascii_case("pak"))
                    })
                    .collect();
                paks.sort();
                for pak_path in paks {
                    if let Ok(pf) = PakFile::open(&pak_path) {
                        tracing::info!("Mounted PAK: {}", pak_path.display());
                        self.layers.push(Layer::Pak(pf));
                    }
                }
            }
            self.layers.push(Layer::Dir(p));
        }
    }

    pub fn mount_zip(&mut self, zip_path: impl AsRef<Path>, strip_prefix: Option<&str>) -> PakResult<()> {
        let zl = ZipLayer::open(zip_path.as_ref(), strip_prefix)?;
        tracing::info!("Mounted ZIP: {} ({} files)", zip_path.as_ref().display(), zl.entries.len());
        self.layers.push(Layer::Zip(zl));
        Ok(())
    }

    /// Mount standard LibreQuake base dir + optional `mc_q30th_jam.zip` overlay.
    pub fn open_standard(base_dir: &Path, mod_zip: Option<&Path>) -> PakResult<Self> {
        let mut vfs = Self::new();
        let id1 = base_dir.join("id1");
        if id1.is_dir() {
            vfs.mount_dir(&id1);
        }
        // LibreQuake lite.zip may extract under `lq1/` or nested subdir.
        let lq1 = base_dir.join("lq1");
        if lq1.is_dir() {
            vfs.mount_dir(&lq1);
        }
        if let Ok(rd) = fs::read_dir(base_dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    let sub_id1 = p.join("id1");
                    if sub_id1.is_dir() {
                        vfs.mount_dir(sub_id1);
                    }
                    let sub_lq1 = p.join("lq1");
                    if sub_lq1.is_dir() {
                        vfs.mount_dir(sub_lq1);
                    }
                }
            }
        }
        vfs.mount_dir(base_dir);
        if let Some(mz) = mod_zip {
            if mz.is_file() {
                vfs.mount_zip(mz, None)?;
            } else if mz.is_dir() {
                vfs.mount_dir(mz);
            }
        }
        Ok(vfs)
    }

    pub fn read(&self, virtual_path: &str) -> Option<Vec<u8>> {
        let key = sanitize_vfs_path(virtual_path).ok()?;
        for layer in self.layers.iter().rev() {
            if let Some(b) = Self::read_from_layer(layer, &key) {
                return Some(b);
            }
        }
        None
    }

    /// Read a primary asset (e.g. `maps/start.bsp`) and an optional companion asset (e.g.
    /// `maps/start.lit`) strictly from the SAME highest VFS layer that owns `primary`,
    /// preventing mismatched `.lit` lightmaps from lower layers bleeding onto override BSPs.
    pub fn read_pair(&self, primary_path: &str, companion_path: &str) -> Option<(Vec<u8>, Option<Vec<u8>>)> {
        let pk = sanitize_vfs_path(primary_path).ok()?;
        let ck = sanitize_vfs_path(companion_path).ok()?;
        for layer in self.layers.iter().rev() {
            if let Some(primary) = Self::read_from_layer(layer, &pk) {
                let companion = Self::read_from_layer(layer, &ck);
                return Some((primary, companion));
            }
        }
        None
    }

    fn read_from_layer(layer: &Layer, key: &str) -> Option<Vec<u8>> {
        match layer {
            Layer::Dir(root) => {
                let p = root.join(key);
                if p.is_file() {
                    return fs::read(p).ok();
                }
                if let Some(found) = find_case_insensitive(root, key) {
                    return fs::read(found).ok();
                }
                None
            }
            Layer::Pak(pak) => pak.read(key),
            Layer::Zip(z) => z.read(key),
        }
    }

    pub fn list_with_prefix_and_ext(&self, prefix: &str, ext: &str) -> Vec<String> {
        let p = prefix.to_ascii_lowercase();
        let e = ext.to_ascii_lowercase();
        let mut set = BTreeSet::new();
        for layer in &self.layers {
            match layer {
                Layer::Zip(z) => {
                    for k in z.entries.keys() {
                        if k.starts_with(&p) && k.ends_with(&e) {
                            set.insert(k.clone());
                        }
                    }
                }
                Layer::Pak(pak) => {
                    for k in pak.entries.keys() {
                        if k.starts_with(&p) && k.ends_with(&e) {
                            set.insert(k.clone());
                        }
                    }
                }
                Layer::Dir(root) => {
                    let dir = root.join(&p);
                    if let Ok(rd) = fs::read_dir(dir) {
                        for entry in rd.flatten() {
                            if let Some(name) = entry.file_name().to_str() {
                                let full = format!("{p}{}", name.to_ascii_lowercase());
                                if full.ends_with(&e) {
                                    set.insert(full);
                                }
                            }
                        }
                    }
                }
            }
        }
        set.into_iter().collect()
    }
}

fn find_case_insensitive(root: &Path, key: &str) -> Option<PathBuf> {
    let mut cur = root.to_path_buf();
    for seg in key.split('/') {
        let target = seg.to_ascii_lowercase();
        let mut matched = None;
        if let Ok(rd) = fs::read_dir(&cur) {
            for e in rd.flatten() {
                if let Some(name) = e.file_name().to_str() {
                    if name.to_ascii_lowercase() == target {
                        matched = Some(e.path());
                        break;
                    }
                }
            }
        }
        cur = matched?;
    }
    if cur.is_file() { Some(cur) } else { None }
}

/// Verify `quake_mirrored_v1.1.zip` SHA-256 and presence of `maps/start.bsp` + `maps/e1m1.bsp`.
pub fn verify_mirrored_pack(zip_path: &Path) -> PakResult<String> {
    let zip_sha = sha256_file(zip_path)?;
    if zip_sha != QUAKE_MIRRORED_SHA256 {
        return Err(PakError::ChecksumMismatch {
            name: zip_path.display().to_string(),
            expected: QUAKE_MIRRORED_SHA256.into(),
            actual: zip_sha,
        });
    }
    let zl = ZipLayer::open(zip_path, None)?;
    for req in ["maps/start.bsp", "maps/e1m1.bsp"] {
        if !zl.entries.contains_key(req) {
            return Err(PakError::InvalidPak("quake_mirrored map missing"));
        }
    }
    Ok(zip_sha)
}

/// Verify `mc_q30th_jam.zip` SHA-256 and `progs.dat` prefix `c50db4a`.
pub fn verify_jam_pack(zip_path: &Path) -> PakResult<(String, String)> {
    let zip_sha = sha256_file(zip_path)?;
    if zip_sha != MC_Q30TH_JAM_SHA256 {
        return Err(PakError::ChecksumMismatch {
            name: zip_path.display().to_string(),
            expected: MC_Q30TH_JAM_SHA256.into(),
            actual: zip_sha,
        });
    }
    let zl = ZipLayer::open(zip_path, Some("mc_q30th_jam"))?;
    let progs_bytes = zl
        .read("progs.dat")
        .ok_or_else(|| PakError::InvalidPak("mc_q30th_jam/progs.dat missing"))?;
    let progs_sha = sha256_bytes(&progs_bytes);
    if !progs_sha.starts_with(MC_Q30TH_PROGS_PREFIX) {
        return Err(PakError::ChecksumMismatch {
            name: "mc_q30th_jam/progs.dat".into(),
            expected: format!("{MC_Q30TH_PROGS_PREFIX}..."),
            actual: progs_sha,
        });
    }
    Ok((zip_sha, progs_sha))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_path_traversal() {
        assert!(sanitize_vfs_path("../etc/passwd").is_err());
        assert!(sanitize_vfs_path("/abs/path").is_err());
        assert!(sanitize_vfs_path("maps/../../secret").is_err());
        assert!(sanitize_vfs_path("foo\0bar").is_err());
        assert_eq!(sanitize_vfs_path("MAPS\\START.BSP").unwrap(), "maps/start.bsp");
    }
}
