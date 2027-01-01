//! Multi-pack map discovery for the in-game Choose Map browser.

use std::path::{Path, PathBuf};

use lq_pak::Vfs;

#[derive(Clone, Debug)]
pub struct MapPack {
    pub id: String,
    pub name: String,
    pub short_tab: String,
    /// `None` represents the built-in LibreQuake base campaign.
    pub path: Option<PathBuf>,
    pub maps: Vec<String>,
    /// Parallel to `maps`: `true` if this pack ships a colored `.lit` companion for that map.
    pub map_has_lit: Vec<bool>,
}

fn is_episode_map(m: &str) -> bool {
    m.len() == 4
        && m.starts_with('e')
        && m.as_bytes()[2] == b'm'
        && m.as_bytes()[1].is_ascii_digit()
        && m.as_bytes()[3].is_ascii_digit()
}

fn sort_key(m: &str) -> (u8, String) {
    if m == "start" {
        (0, m.to_string())
    } else if is_episode_map(m) {
        (1, m.to_string())
    } else if m == "end" {
        (5, m.to_string())
    } else if m.starts_with("dm") {
        (6, m.to_string())
    } else if m.starts_with("ctf") {
        (7, m.to_string())
    } else {
        (2, m.to_string())
    }
}

fn scan_pack_maps(base_dir: &Path, pack_path: Option<&Path>) -> (Vec<String>, Vec<bool>) {
    let vfs = match pack_path {
        Some(p) => {
            let mut v = Vfs::new();
            if p.is_file() {
                if v.mount_zip(p, None).is_err() {
                    return (Vec::new(), Vec::new());
                }
            } else if p.is_dir() {
                v.mount_dir(p);
            } else {
                return (Vec::new(), Vec::new());
            }
            v
        }
        None => match Vfs::open_standard(base_dir, None) {
            Ok(v) => v,
            Err(_) => return (Vec::new(), Vec::new()),
        },
    };

    let all_bsps = vfs.list_with_prefix_and_ext("maps/", ".bsp");
    let all_lits = vfs.list_with_prefix_and_ext("maps/", ".lit");
    let lit_set: std::collections::HashSet<String> = all_lits
        .into_iter()
        .map(|s| s.trim_start_matches("maps/").trim_end_matches(".lit").to_string())
        .collect();

    let mut maps: Vec<String> = all_bsps
        .into_iter()
        .map(|s| s.trim_start_matches("maps/").trim_end_matches(".bsp").to_string())
        .filter(|m| !m.starts_with("b_") && m != "dev" && !m.contains('/'))
        .collect();
    maps.sort_by_key(|m| sort_key(m));
    let has_lit = maps.iter().map(|m| lit_set.contains(m)).collect();
    (maps, has_lit)
}

fn make_pack(
    id: &str,
    name: &str,
    short_tab: &str,
    base_dir: &Path,
    path: Option<PathBuf>,
) -> Option<MapPack> {
    let (maps, map_has_lit) = scan_pack_maps(base_dir, path.as_deref());
    if maps.is_empty() {
        return None;
    }
    Some(MapPack {
        id: id.to_string(),
        name: name.to_string(),
        short_tab: short_tab.to_string(),
        path,
        maps,
        map_has_lit,
    })
}

/// Discover all installed map packs in `packs_root` (and alongside `base_dir`) plus LibreQuake base.
pub fn discover_packs(base_dir: &Path, packs_root: &Path, explicit_mod: Option<&Path>) -> Vec<MapPack> {
    let candidates = [
        (
            "quake_mirrored",
            "QUAKE MIRRORED V1.1",
            "MIRRORED",
            "quake_mirrored/quake_mirrored_v1.1.zip",
        ),
        (
            "mc_retrojam3",
            "MC RETROJAM 3",
            "RETROJAM 3",
            "mc_retrojam3/mc_retrojam3.zip",
        ),
        (
            "mc_q30th_jam",
            "MC QUAKE 30TH JAM",
            "30TH JAM",
            "mc_q30th_jam/mc_q30th_jam.zip",
        ),
    ];

    let mut search_roots = vec![packs_root.to_path_buf()];
    if let Some(parent) = base_dir.parent().filter(|p| !p.as_os_str().is_empty()) {
        if parent != packs_root {
            search_roots.push(parent.to_path_buf());
        }
    }

    let mut packs = Vec::new();
    let mut seen_ids = std::collections::HashSet::new();

    if let Some(em) = explicit_mod {
        if em.exists() {
            let em_canon = std::fs::canonicalize(em).ok();
            let is_known = search_roots.iter().any(|root| {
                candidates.iter().any(|(_, _, _, rel)| {
                    let cp = root.join(rel);
                    cp.exists() && std::fs::canonicalize(cp).ok() == em_canon
                })
            });
            if !is_known {
                let stem = em
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("CUSTOM MOD")
                    .to_ascii_uppercase();
                let short: String = stem.chars().take(12).collect();
                if let Some(p) = make_pack("custom", &stem, &short, base_dir, Some(em.to_path_buf())) {
                    seen_ids.insert(p.id.clone());
                    packs.push(p);
                }
            }
        }
    }

    for (id, name, short_tab, rel) in candidates {
        if seen_ids.contains(id) {
            continue;
        }
        for root in &search_roots {
            let path = root.join(rel);
            if path.exists() {
                if let Some(p) = make_pack(id, name, short_tab, base_dir, Some(path)) {
                    seen_ids.insert(p.id.clone());
                    packs.push(p);
                    break;
                }
            }
        }
    }

    if let Some(lq) = make_pack("librequake", "LIBREQUAKE BASE", "LIBREQUAKE", base_dir, None) {
        packs.push(lq);
    }

    packs
}

/// Find the pack index corresponding to `mod_zip`, defaulting to `0`.
pub fn initial_pack_index(packs: &[MapPack], mod_zip: &Path) -> usize {
    let target = std::fs::canonicalize(mod_zip).ok();
    for (i, p) in packs.iter().enumerate() {
        if let Some(pp) = &p.path {
            if target.is_some() && std::fs::canonicalize(pp).ok() == target {
                return i;
            }
            if pp == mod_zip {
                return i;
            }
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_installed_map_packs() {
        let assets_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        let base = assets_root.join("librequake");
        if !base.is_dir() {
            return;
        }
        let packs = discover_packs(&base, &assets_root, None);
        let by_id = |id: &str| packs.iter().find(|p| p.id == id);

        if let Some(p) = by_id("quake_mirrored") {
            assert_eq!(p.maps.len(), 38, "quake_mirrored expected 38 maps");
        }
        if let Some(p) = by_id("mc_retrojam3") {
            assert_eq!(p.maps.len(), 16, "mc_retrojam3 expected 16 maps");
            assert!(p.map_has_lit.iter().any(|&v| v), "mc_retrojam3 should expose .lit flags");
        }
        if let Some(p) = by_id("mc_q30th_jam") {
            assert!(p.maps.len() >= 30, "mc_q30th_jam expected >= 30 maps");
        }
        let lq = by_id("librequake").expect("librequake base pack");
        assert!(lq.maps.len() >= 8, "librequake expected >= 8 maps, got {}", lq.maps.len());
    }
}
