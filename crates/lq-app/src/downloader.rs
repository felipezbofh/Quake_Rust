//! Automatic first-run asset downloading, SHA-256 verification, and safe ZIP extraction.
//!
//! When running from an installed release package (where `./assets/librequake` is absent),
//! `librequake-rs` resolves a writable per-user data directory and downloads:
//! 1. LibreQuake v0.10-beta open base assets (required)
//! 2. Quake Mirrored v1.1 (38 maps, optional)
//! 3. MC Quake Retrojam 3 (16 maps, optional)
//! 4. MC Quake 30th Jam (30 maps, optional)
//!
//! Downloads use pure-Rust `ureq` (`rustls` + `ring` + `webpki-roots`), stream to `.part`
//! temp files with on-the-fly SHA-256 verification, and atomically rename into place.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use lq_gpu::{DownloadItemStatus, DownloadScreenState};
use sha2::{Digest, Sha256};
use zip::ZipArchive;

const USER_AGENT: &str = concat!("librequake-rs/", env!("CARGO_PKG_VERSION"));
const MARKER_FILE: &str = ".downloading";

const LQ_URL: &str =
    "https://github.com/lavenderdotpet/LibreQuake/releases/download/v0.10-beta/lite.zip";

const MIRRORED_URL: &str = "https://www.quaddicted.com/files/by-sha256/c2/c2656c5409f799dc9185272e43224a9571d0c0048b2c8962f5391aa05c0dc8d5/quake_mirrored_v1.1.zip";
const MIRRORED_MIRROR: &str = "https://x901.net/quaddictedfiles/quake_mirrored_v1.1.zip";
const MIRRORED_SHA256: &str = "c2656c5409f799dc9185272e43224a9571d0c0048b2c8962f5391aa05c0dc8d5";

const RJ3_URL: &str = "https://www.quaddicted.com/files/by-sha256/28/28efa4c614cce3a4a470433b56cb3f3972474caa26b2cf12e82dcc9c698416fe/mc_retrojam3.zip";
const RJ3_MIRROR: &str = "https://x901.net/quaddictedfiles/mc_retrojam3.zip";
const RJ3_SHA256: &str = "28efa4c614cce3a4a470433b56cb3f3972474caa26b2cf12e82dcc9c698416fe";

const JAM_URL: &str = "https://www.quaddicted.com/files/by-sha256/19/195a2fe426b99d6642866d4e6fbca06c0e0ad9175e9d7eb936eff2a62bc4e5b6/mc_q30th_jam.zip";
const JAM_MIRROR: &str = "https://x901.net/quaddictedfiles/mc_q30th_jam.zip";
const JAM_SHA256: &str = "195a2fe426b99d6642866d4e6fbca06c0e0ad9175e9d7eb936eff2a62bc4e5b6";

#[derive(Clone, Debug)]
pub struct AssetPaths {
    /// Base LibreQuake directory (bundled read-only install path, local `./assets/librequake`, or user data dir).
    pub base_dir: PathBuf,
    /// Writable root directory for downloaded community map packs.
    pub packs_root: PathBuf,
    /// Default mod ZIP path to prefer if present.
    pub mod_zip: PathBuf,
}

#[derive(Clone, Debug)]
enum TargetKind {
    LibreQuakeZip,
    VerifiedZip { rel_path: &'static str, sha256: &'static str },
}

#[derive(Clone, Debug)]
struct DownloadTarget {
    label: &'static str,
    primary_url: &'static str,
    mirror_url: Option<&'static str>,
    required: bool,
    kind: TargetKind,
}

const TARGETS: &[DownloadTarget] = &[
    DownloadTarget {
        label: "LibreQuake v0.10-beta (Base Assets)",
        primary_url: LQ_URL,
        mirror_url: None,
        required: true,
        kind: TargetKind::LibreQuakeZip,
    },
    DownloadTarget {
        label: "Quake Mirrored v1.1 (38 Maps)",
        primary_url: MIRRORED_URL,
        mirror_url: Some(MIRRORED_MIRROR),
        required: false,
        kind: TargetKind::VerifiedZip {
            rel_path: "quake_mirrored/quake_mirrored_v1.1.zip",
            sha256: MIRRORED_SHA256,
        },
    },
    DownloadTarget {
        label: "MC Quake Retrojam 3 (16 Maps)",
        primary_url: RJ3_URL,
        mirror_url: Some(RJ3_MIRROR),
        required: false,
        kind: TargetKind::VerifiedZip {
            rel_path: "mc_retrojam3/mc_retrojam3.zip",
            sha256: RJ3_SHA256,
        },
    },
    DownloadTarget {
        label: "MC Quake 30th Jam (30 Maps)",
        primary_url: JAM_URL,
        mirror_url: Some(JAM_MIRROR),
        required: false,
        kind: TargetKind::VerifiedZip {
            rel_path: "mc_q30th_jam/mc_q30th_jam.zip",
            sha256: JAM_SHA256,
        },
    },
];

pub type SharedProgress = Arc<Mutex<DownloadProgress>>;

#[derive(Clone, Debug)]
pub struct DownloadProgress {
    pub screen: DownloadScreenState,
    pub done: bool,
    pub error: Option<String>,
}

impl DownloadProgress {
    pub fn new(assets_root: &Path) -> Self {
        let items = TARGETS
            .iter()
            .map(|t| (t.label.to_string(), DownloadItemStatus::Pending))
            .collect();
        Self {
            screen: DownloadScreenState {
                assets_dir: assets_root.display().to_string(),
                items,
                active_index: 0,
                active_label: "Preparing asset download...".into(),
                active_bytes: 0,
                active_total: None,
                completed_count: 0,
                total_count: TARGETS.len(),
                status_note: None,
                error: None,
            },
            done: false,
            error: None,
        }
    }
}

/// Returns `true` if `base_dir` contains a usable LibreQuake/Quake `pak0.pak`.
pub fn has_librequake_assets(base_dir: &Path) -> bool {
    if !base_dir.is_dir() {
        return false;
    }
    let direct = [
        base_dir.join("id1/pak0.pak"),
        base_dir.join("lite/id1/pak0.pak"),
        base_dir.join("lq1/pak0.pak"),
        base_dir.join("pak0.pak"),
    ];
    if direct.iter().any(|p| p.is_file()) {
        return true;
    }
    if let Ok(rd) = fs::read_dir(base_dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() && (p.join("id1/pak0.pak").is_file() || p.join("lq1/pak0.pak").is_file()) {
                return true;
            }
        }
    }
    false
}

/// Default writable per-user data directory for downloaded game assets.
pub fn default_user_assets_dir() -> PathBuf {
    dirs::data_local_dir()
        .or_else(dirs::data_dir)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("librequake-rs")
        .join("assets")
}

/// Ordered candidate paths where release installers bundle LibreQuake assets.
pub fn bundled_librequake_candidates(exe_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut cands = Vec::new();
    if let Some(dir) = exe_dir {
        // Windows Inno/WiX installer or portable .tar.gz
        cands.push(dir.join("assets/librequake"));
        // macOS .app bundle (Contents/MacOS/../Resources/assets/librequake)
        cands.push(dir.join("../Resources/assets/librequake"));
        // Linux .deb / .rpm / Flatpak (/usr/bin/../share/librequake-rs/assets/librequake)
        cands.push(dir.join("../share/librequake-rs/assets/librequake"));
    }
    cands.push(PathBuf::from("/usr/share/librequake-rs/assets/librequake"));
    cands.push(PathBuf::from("/app/share/librequake-rs/assets/librequake"));
    cands
}

/// Resolve `base_dir`, writable `packs_root`, and default `mod_zip` across dev, bundled, and bare runs.
pub fn resolve_asset_paths(cli_base_dir: Option<&Path>, cli_mod_zip: Option<&Path>) -> AssetPaths {
    let (base_dir, packs_root) = if let Some(b) = cli_base_dir {
        let root = b
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(b)
            .to_path_buf();
        (b.to_path_buf(), root)
    } else {
        let cwd_base = PathBuf::from("assets/librequake");
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()));

        if has_librequake_assets(&cwd_base) {
            (cwd_base, PathBuf::from("assets"))
        } else if let Some(bundled) = bundled_librequake_candidates(exe_dir.as_deref())
            .into_iter()
            .find(|c| has_librequake_assets(c))
        {
            (bundled, default_user_assets_dir())
        } else {
            let root = default_user_assets_dir();
            let base = root.join("librequake");
            (base, root)
        }
    };

    let mod_zip = if let Some(mz) = cli_mod_zip {
        mz.to_path_buf()
    } else {
        let user_cand = packs_root.join("quake_mirrored/quake_mirrored_v1.1.zip");
        if user_cand.exists() {
            user_cand
        } else if let Some(base_parent) = base_dir.parent().filter(|p| *p != packs_root.as_path()) {
            let alt = base_parent.join("quake_mirrored/quake_mirrored_v1.1.zip");
            if alt.exists() {
                alt
            } else {
                user_cand
            }
        } else {
            user_cand
        }
    };

    AssetPaths {
        base_dir,
        packs_root,
        mod_zip,
    }
}

/// Returns `true` when automatic asset download should run before opening the VFS.
/// When LibreQuake is already present (bundled in release packages or already extracted),
/// the game launches immediately offline even if an optional community pack download was
/// previously interrupted.
pub fn needs_first_run_download(paths: &AssetPaths, force: bool) -> bool {
    force || !has_librequake_assets(&paths.base_dir)
}

pub fn spawn_download_thread(
    paths: AssetPaths,
    progress: SharedProgress,
    cancel: Arc<AtomicBool>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let res = run_downloads_inner(&paths, Some(&progress), &cancel, false);
        if let Ok(mut guard) = progress.lock() {
            match res {
                Ok(()) => {
                    guard.screen.active_label = "Assets ready! Launching game...".into();
                    guard.screen.completed_count = TARGETS.len();
                    guard.screen.error = None;
                    guard.error = None;
                }
                Err(e) => {
                    let msg = e.to_string();
                    guard.screen.error = Some(msg.clone());
                    guard.error = Some(msg);
                }
            }
            guard.done = true;
        }
    })
}

pub fn run_downloads_blocking(paths: &AssetPaths) -> Result<()> {
    let cancel = Arc::new(AtomicBool::new(false));
    println!("Asset setup -> {}", paths.packs_root.display());
    run_downloads_inner(paths, None, &cancel, true)
}

fn sha256_file(path: &Path) -> Result<String> {
    let mut f = File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}

fn extract_zip_safely(zip_path: &Path, dest_dir: &Path) -> Result<usize> {
    fs::create_dir_all(dest_dir)
        .with_context(|| format!("create dir {}", dest_dir.display()))?;
    let f = File::open(zip_path).with_context(|| format!("open zip {}", zip_path.display()))?;
    let mut archive = ZipArchive::new(f).context("parse ZIP archive")?;
    let mut extracted = 0usize;

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).context("read ZIP entry")?;
        let Some(rel) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
            tracing::warn!("Skipping unsafe ZIP entry path: {}", entry.name());
            continue;
        };
        let out_path = dest_dir.join(rel);
        if entry.is_dir() {
            fs::create_dir_all(&out_path)?;
        } else {
            if let Some(par) = out_path.parent() {
                fs::create_dir_all(par)?;
            }
            let mut out = File::create(&out_path)
                .with_context(|| format!("create {}", out_path.display()))?;
            io::copy(&mut entry, &mut out)?;
            extracted += 1;
        }
    }
    Ok(extracted)
}

fn make_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(Duration::from_secs(60))
        .user_agent(USER_AGENT)
        .build()
}

fn stream_download(
    agent: &ureq::Agent,
    url: &str,
    part_path: &Path,
    expected_sha256: Option<&str>,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(u64, Option<u64>),
) -> Result<String> {
    if let Some(par) = part_path.parent() {
        fs::create_dir_all(par)?;
    }
    let resp = agent
        .get(url)
        .call()
        .with_context(|| format!("HTTP GET failed for {url}"))?;
    let total = resp
        .header("content-length")
        .and_then(|s| s.parse::<u64>().ok());
    let mut reader = resp.into_reader();
    let mut out = File::create(part_path)
        .with_context(|| format!("create temp file {}", part_path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    let mut downloaded = 0u64;

    loop {
        if cancel.load(Ordering::Relaxed) {
            drop(out);
            let _ = fs::remove_file(part_path);
            bail!("Download cancelled by user");
        }
        let n = reader.read(&mut buf).context("read response stream")?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n]).context("write temp file")?;
        hasher.update(&buf[..n]);
        downloaded += n as u64;
        on_progress(downloaded, total);
    }
    out.flush()?;
    drop(out);

    let actual = hex::encode(hasher.finalize());
    if let Some(exp) = expected_sha256 {
        if actual != exp {
            let _ = fs::remove_file(part_path);
            bail!("SHA-256 mismatch: expected {exp}, got {actual}");
        }
    }
    Ok(actual)
}

fn download_with_mirror(
    agent: &ureq::Agent,
    target: &DownloadTarget,
    dest_path: &Path,
    expected_sha256: Option<&str>,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(u64, Option<u64>, Option<&str>),
) -> Result<String> {
    let part_path = dest_path.with_extension("zip.part");
    let primary_res = stream_download(
        agent,
        target.primary_url,
        &part_path,
        expected_sha256,
        cancel,
        |b, t| on_progress(b, t, None),
    );
    let actual_sha = match primary_res {
        Ok(sha) => sha,
        Err(first_err) => {
            if cancel.load(Ordering::Relaxed) {
                return Err(first_err);
            }
            if let Some(mirror) = target.mirror_url {
                tracing::warn!(
                    "Primary URL failed for {}: {}; trying mirror...",
                    target.label,
                    first_err
                );
                on_progress(0, None, Some("Primary failed, trying mirror..."));
                stream_download(
                    agent,
                    mirror,
                    &part_path,
                    expected_sha256,
                    cancel,
                    |b, t| on_progress(b, t, Some("Downloading from mirror...")),
                )?
            } else {
                return Err(first_err);
            }
        }
    };
    if dest_path.exists() {
        let _ = fs::remove_file(dest_path);
    }
    fs::rename(&part_path, dest_path)
        .with_context(|| format!("move {} -> {}", part_path.display(), dest_path.display()))?;
    Ok(actual_sha)
}

fn set_item_status(progress: Option<&SharedProgress>, idx: usize, status: DownloadItemStatus) {
    if let Some(p) = progress {
        if let Ok(mut g) = p.lock() {
            if let Some(slot) = g.screen.items.get_mut(idx) {
                slot.1 = status;
            }
            g.screen.completed_count = g
                .screen
                .items
                .iter()
                .filter(|(_, s)| matches!(s, DownloadItemStatus::Done | DownloadItemStatus::Warning))
                .count();
        }
    }
}

fn set_active(
    progress: Option<&SharedProgress>,
    idx: usize,
    label: impl Into<String>,
    bytes: u64,
    total: Option<u64>,
    note: Option<String>,
) {
    if let Some(p) = progress {
        if let Ok(mut g) = p.lock() {
            g.screen.active_index = idx;
            g.screen.active_label = label.into();
            g.screen.active_bytes = bytes;
            g.screen.active_total = total;
            g.screen.status_note = note;
        }
    }
}

fn run_downloads_inner(
    paths: &AssetPaths,
    progress: Option<&SharedProgress>,
    cancel: &AtomicBool,
    print_stdout: bool,
) -> Result<()> {
    fs::create_dir_all(&paths.packs_root)
        .with_context(|| format!("create packs dir {}", paths.packs_root.display()))?;
    if !has_librequake_assets(&paths.base_dir) {
        fs::create_dir_all(&paths.base_dir)
            .with_context(|| format!("create base dir {}", paths.base_dir.display()))?;
    }

    let marker = paths.packs_root.join(MARKER_FILE);
    fs::write(&marker, b"in-progress\n")
        .with_context(|| format!("write marker {}", marker.display()))?;

    let agent = make_agent();
    let mut all_ok = true;

    for (idx, target) in TARGETS.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            bail!("Download cancelled by user");
        }

        set_item_status(progress, idx, DownloadItemStatus::Active);
        set_active(progress, idx, target.label, 0, None, None);

        let result: Result<()> = match target.kind {
            TargetKind::LibreQuakeZip => {
                if has_librequake_assets(&paths.base_dir) {
                    if print_stdout {
                        println!("[{}/{}] {} — already present.", idx + 1, TARGETS.len(), target.label);
                    }
                    Ok(())
                } else {
                    if print_stdout {
                        println!("[{}/{}] Downloading {}...", idx + 1, TARGETS.len(), target.label);
                    }
                    let tmp_zip = paths.packs_root.join("librequake_lite.zip");
                    let mut last_pct = 200u64;
                    download_with_mirror(&agent, target, &tmp_zip, None, cancel, |b, t, note| {
                        set_active(progress, idx, target.label, b, t, note.map(str::to_string));
                        if print_stdout {
                            if let Some(tot) = t {
                                let pct = (b.saturating_mul(100)) / tot.max(1);
                                if pct >= last_pct.wrapping_add(10) || last_pct == 200 || pct == 100 {
                                    println!(
                                        "  {:.1} / {:.1} MB ({pct}%)",
                                        b as f64 / 1_048_576.0,
                                        tot as f64 / 1_048_576.0
                                    );
                                    last_pct = pct;
                                }
                            }
                        }
                    })?;
                    set_active(
                        progress,
                        idx,
                        format!("Extracting {}...", target.label),
                        0,
                        None,
                        Some("Unpacking PAK archives...".into()),
                    );
                    if print_stdout {
                        println!("  Extracting LibreQuake into {}...", paths.base_dir.display());
                    }
                    let count = extract_zip_safely(&tmp_zip, &paths.base_dir)?;
                    let _ = fs::remove_file(&tmp_zip);
                    if !has_librequake_assets(&paths.base_dir) {
                        bail!("Extracted {count} files, but pak0.pak was not found");
                    }
                    if print_stdout {
                        println!("  Extracted {count} files.");
                    }
                    Ok(())
                }
            }
            TargetKind::VerifiedZip { rel_path, sha256 } => {
                let dest = paths.packs_root.join(rel_path);
                let already_valid = dest.is_file()
                    && sha256_file(&dest).map(|s| s == sha256).unwrap_or(false);
                if already_valid {
                    if print_stdout {
                        println!("[{}/{}] {} — verified.", idx + 1, TARGETS.len(), target.label);
                    }
                    Ok(())
                } else {
                    if print_stdout {
                        println!("[{}/{}] Downloading {}...", idx + 1, TARGETS.len(), target.label);
                    }
                    let mut last_pct = 200u64;
                    let actual = download_with_mirror(
                        &agent,
                        target,
                        &dest,
                        Some(sha256),
                        cancel,
                        |b, t, note| {
                            set_active(progress, idx, target.label, b, t, note.map(str::to_string));
                            if print_stdout {
                                if let Some(tot) = t {
                                    let pct = (b.saturating_mul(100)) / tot.max(1);
                                    if pct >= last_pct.wrapping_add(10) || last_pct == 200 || pct == 100 {
                                        println!(
                                            "  {:.1} / {:.1} MB ({pct}%)",
                                            b as f64 / 1_048_576.0,
                                            tot as f64 / 1_048_576.0
                                        );
                                        last_pct = pct;
                                    }
                                }
                            }
                        },
                    )?;
                    if print_stdout {
                        println!("  Verified SHA-256: {actual}");
                    }
                    Ok(())
                }
            }
        };

        match result {
            Ok(()) => {
                set_item_status(progress, idx, DownloadItemStatus::Done);
            }
            Err(e) => {
                if cancel.load(Ordering::Relaxed) {
                    set_item_status(progress, idx, DownloadItemStatus::Failed);
                    return Err(e);
                }
                if target.required {
                    set_item_status(progress, idx, DownloadItemStatus::Failed);
                    return Err(e).with_context(|| format!("Failed to download {}", target.label));
                }
                all_ok = false;
                tracing::warn!("Optional pack failed ({}): {}", target.label, e);
                if print_stdout {
                    eprintln!("WARNING: {} failed ({e}); continuing.", target.label);
                }
                set_item_status(progress, idx, DownloadItemStatus::Warning);
            }
        }
    }

    if all_ok || has_librequake_assets(&paths.base_dir) {
        let _ = fs::remove_file(&marker);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_tmp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let d = std::env::temp_dir().join(format!("lq_dl_test_{tag}_{nanos}"));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn has_librequake_assets_detects_standard_layouts() {
        let tmp = unique_tmp_dir("layouts");
        assert!(!has_librequake_assets(&tmp));

        let nested = tmp.join("lite/id1");
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("pak0.pak"), b"PACK").unwrap();
        assert!(has_librequake_assets(&tmp));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn resolve_asset_paths_handles_explicit_and_default() {
        let explicit_base = PathBuf::from("/tmp/custom_assets/librequake");
        let p = resolve_asset_paths(Some(&explicit_base), None);
        assert_eq!(p.base_dir, explicit_base);
        assert_eq!(p.packs_root, PathBuf::from("/tmp/custom_assets"));
        assert_eq!(
            p.mod_zip,
            PathBuf::from("/tmp/custom_assets/quake_mirrored/quake_mirrored_v1.1.zip")
        );

        let user_dir = default_user_assets_dir();
        assert!(user_dir.ends_with("librequake-rs/assets"));

        let cands = bundled_librequake_candidates(Some(Path::new("/opt/app/bin")));
        assert!(cands.iter().any(|c| c.ends_with("Resources/assets/librequake")));
        assert!(cands.iter().any(|c| c.ends_with("share/librequake-rs/assets/librequake")));
    }

    #[test]
    fn needs_download_is_false_when_bundled_librequake_present() {
        let tmp = unique_tmp_dir("bundled_offline");
        let ro_base = tmp.join("bundled/librequake");
        let id1 = ro_base.join("id1");
        fs::create_dir_all(&id1).unwrap();
        fs::write(id1.join("pak0.pak"), b"PACK").unwrap();

        let user_packs = tmp.join("user_packs");
        fs::create_dir_all(&user_packs).unwrap();
        fs::write(user_packs.join(MARKER_FILE), b"in-progress\n").unwrap();

        let paths = AssetPaths {
            base_dir: ro_base,
            packs_root: user_packs.clone(),
            mod_zip: user_packs.join("quake_mirrored/quake_mirrored_v1.1.zip"),
        };
        assert!(!needs_first_run_download(&paths, false));
        assert!(needs_first_run_download(&paths, true));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn extract_zip_safely_skips_traversal_and_extracts_files() {
        let tmp = unique_tmp_dir("zip");
        let zip_path = tmp.join("sample.zip");
        let dest = tmp.join("out");
        {
            let f = File::create(&zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("id1/pak0.pak", opts).unwrap();
            zw.write_all(b"PACKTEST").unwrap();
            zw.start_file("../evil.txt", opts).unwrap();
            zw.write_all(b"NOPE").unwrap();
            zw.finish().unwrap();
        }
        let extracted = extract_zip_safely(&zip_path, &dest).unwrap();
        assert_eq!(extracted, 1);
        assert_eq!(fs::read(dest.join("id1/pak0.pak")).unwrap(), b"PACKTEST");
        assert!(!tmp.join("evil.txt").exists());
        let _ = fs::remove_dir_all(&tmp);
    }
}
