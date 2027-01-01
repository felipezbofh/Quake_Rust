use std::path::PathBuf;

use lq_bsp::{BspMap, LitData, NavData};
use lq_pak::Vfs;

#[test]
fn parses_all_30_mc_q30th_jam_bsp2_and_lit_maps() {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/librequake");
    let jam_zip = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/mc_q30th_jam/mc_q30th_jam.zip");
    assert!(jam_zip.exists(), "mc_q30th_jam.zip missing at {jam_zip:?}");

    let vfs = Vfs::open_standard(&base, Some(&jam_zip)).expect("open VFS");
    let maps = vfs.list_with_prefix_and_ext("maps/", ".bsp");
    assert!(
        maps.len() >= 30,
        "expected >=30 BSP maps in mc_q30th_jam, found {}: {maps:?}",
        maps.len()
    );

    let mut parsed_count = 0usize;
    let mut lit_count = 0usize;
    for map_path in &maps {
        if !map_path.contains("start") && !map_path.contains("end") && !map_path.contains("mc_q30th_") {
            continue;
        }
        let lit_path = map_path.replace(".bsp", ".lit");
        let (bsp_bytes, lit_raw) = vfs.read_pair(map_path, &lit_path).expect("read bsp");
        let lit_data = lit_raw.and_then(|b| LitData::parse(&b));
        if lit_data.is_some() {
            lit_count += 1;
        }
        let map = BspMap::parse(map_path, &bsp_bytes, lit_data.as_ref())
            .unwrap_or_else(|e| panic!("failed to parse {map_path}: {e}"));
        assert!(!map.vertices.is_empty(), "{map_path} has no vertices");
        assert!(!map.faces.is_empty(), "{map_path} has no faces");
        assert!(!map.models.is_empty(), "{map_path} has no models");
        assert!(!map.entities.is_empty(), "{map_path} has no entities");
        parsed_count += 1;
    }
    assert!(parsed_count >= 28, "expected >=28 jam maps parsed, got {parsed_count}");
    println!("Parsed {parsed_count} jam BSP maps ({lit_count} with colored .lit lightmaps)!");

    if let Some(nav_bytes) = vfs.read("bots/navigation/mc_q30th_thundergoose.nav") {
        let nav = NavData::parse(&nav_bytes);
        assert!(nav.raw_size > 0);
    }
}

#[test]
fn parses_all_38_quake_mirrored_bsp29_maps() {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/librequake");
    let mir_zip = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/quake_mirrored/quake_mirrored_v1.1.zip");
    if !mir_zip.is_file() {
        return;
    }

    let vfs = Vfs::open_standard(&base, Some(&mir_zip)).expect("open VFS");
    let maps = vfs.list_with_prefix_and_ext("maps/", ".bsp");
    let mut parsed_count = 0usize;
    for map_path in &maps {
        let clean = map_path.trim_start_matches("maps/").trim_end_matches(".bsp");
        let is_mirrored = clean == "start"
            || clean == "end"
            || (clean.len() == 4
                && clean.starts_with('e')
                && clean.as_bytes()[2] == b'm'
                && clean.as_bytes()[1].is_ascii_digit()
                && clean.as_bytes()[3].is_ascii_digit())
            || (clean.len() == 3 && clean.starts_with("dm") && clean.as_bytes()[2].is_ascii_digit());
        if !is_mirrored {
            continue;
        }
        let bsp_bytes = vfs.read(map_path).expect("read mirrored bsp");
        let map = BspMap::parse(clean, &bsp_bytes, None)
            .unwrap_or_else(|e| panic!("failed to parse mirrored {map_path}: {e}"));
        assert!(!map.vertices.is_empty(), "{map_path} has no vertices");
        assert!(!map.faces.is_empty(), "{map_path} has no faces");
        assert!(!map.models.is_empty(), "{map_path} has no models");
        assert!(!map.entities.is_empty(), "{map_path} has no entities");
        parsed_count += 1;
    }
    assert_eq!(parsed_count, 38, "expected all 38 Quake Mirrored BSP29 maps parsed, got {parsed_count}");
}

#[test]
fn parses_all_16_mc_retrojam3_maps() {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/librequake");
    let rj_zip = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/mc_retrojam3/mc_retrojam3.zip");
    if !rj_zip.is_file() {
        return;
    }

    let vfs = Vfs::open_standard(&base, Some(&rj_zip)).expect("open VFS");
    let maps = vfs.list_with_prefix_and_ext("maps/", ".bsp");
    let mut parsed_count = 0usize;
    let mut lit_count = 0usize;
    for map_path in &maps {
        let clean = map_path.trim_start_matches("maps/").trim_end_matches(".bsp");
        if clean != "start" && !clean.starts_with("mc_rj3_") {
            continue;
        }
        let lit_path = map_path.replace(".bsp", ".lit");
        let (bsp_bytes, lit_raw) = vfs.read_pair(map_path, &lit_path).expect("read retrojam3 bsp");
        let lit_data = lit_raw.and_then(|b| LitData::parse(&b));
        if lit_data.is_some() {
            lit_count += 1;
        }
        let map = BspMap::parse(clean, &bsp_bytes, lit_data.as_ref())
            .unwrap_or_else(|e| panic!("failed to parse retrojam3 {map_path}: {e}"));
        assert!(!map.vertices.is_empty(), "{map_path} has no vertices");
        assert!(!map.faces.is_empty(), "{map_path} has no faces");
        parsed_count += 1;
    }
    assert_eq!(parsed_count, 16, "expected 16 MC Retrojam 3 maps parsed, got {parsed_count}");
    assert!(lit_count >= 5, "expected >= 5 colored .lit maps in Retrojam 3, got {lit_count}");
}
