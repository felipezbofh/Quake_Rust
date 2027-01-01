//! Autonomous gameplay & graphics verification agent (`--agent-play <OUT_DIR>`).

use std::fs;
use std::path::Path;
use std::time::Instant;

use anyhow::Result;
use crate::attract;
use lq_bsp::{BspMap, LitData};
use lq_core::QualityPreset;
use lq_gpu::{GpuRenderer, OverlayState, TitleScreenState};
use lq_pak::Vfs;
use lq_sim::{buttons, MoveCmd, QuakeSim};

pub struct AgentReport {
    pub attract_ok: bool,
    pub attract_distance: f32,
    pub attract_kills: u32,
    pub title_ok: bool,
    pub ghost_spawns: usize,
    pub hub_distance: f32,
    pub jam_map: String,
    pub jam_distance: f32,
    pub difficulty_monsters: [u32; 4],
    pub shots_fired: u32,
    pub ammo_used: i32,
    pub kills: u32,
    pub avg_frame_ms: f64,
    pub final_hash: u64,
}

fn save_png(path: &Path, w: u32, h: u32, rgba: &[u8]) -> Result<()> {
    if let Some(p) = path.parent() {
        fs::create_dir_all(p)?;
    }
    image::save_buffer(path, rgba, w, h, image::ColorType::Rgba8)?;
    Ok(())
}

fn varied(rgba: &[u8]) -> bool {
    let Some(first) = rgba.get(0..4) else { return false; };
    rgba.chunks_exact(4).any(|p| p != first)
}

pub fn run(out_dir: &Path, vfs: &Vfs, start_map: BspMap, jam_map_name: &str, width: u32, height: u32) -> Result<AgentReport> {
    fs::create_dir_all(out_dir)?;
    let map_list = crate::build_map_list(vfs);

    let mut sim = QuakeSim::new(start_map.clone(), 1);
    let mut renderer = GpuRenderer::new_headless(width, height, &start_map, vfs, Some(QualityPreset::ClassicPlus))?;

    // 1) Title screen over live panning start.bsp
    let title_overlay = OverlayState {
        show_telemetry: false,
        fov_deg: 90.0,
        overbright: true,
        controller_prompt: Some("PS5: [LS] MOVE  [RS] AIM  [R2] FIRE  [X] JUMP  [L1/R1] WEAPON  [OPTIONS] MENU".into()),
        title: Some(TitleScreenState {
            active: true,
            attract_mode: false,
            attract_map: "start".into(),
            in_map_select: false,
            selected_index: 0,
            selected_map_index: 0,
            skill: 1,
            anim_tic: 6,
            pack_name: "QUAKE MIRRORED V1.1".into(),
            pack_tabs: vec!["MIRRORED".into(), "RETROJAM 3".into(), "30TH JAM".into(), "LIBREQUAKE".into()],
            selected_pack_index: 0,
            map_list: map_list.clone(),
            map_has_lit: vec![false; map_list.len()],
            preset_label: "classic-plus".into(),
        }),
        ..Default::default()
    };
    let title_rgba = renderer.render_to_rgba(vfs, &sim.snapshot(), 1.0, &title_overlay)?;
    let title_ok = varied(&title_rgba);
    save_png(&out_dir.join("01_title_screen.png"), width, height, &title_rgba)?;

    // 2) Hub start.bsp check — walk forward, fire, verify ZERO player ghost spawns
    let ghost_spawns = sim
        .entities
        .iter()
        .filter(|e| e.classname.starts_with("info_player"))
        .count();
    let s0 = sim.player.origin;
    let mut frame_ms = Vec::new();
    for t in 0..90u32 {
        sim.tick(MoveCmd {
            forward: 0.85,
            right: if t < 45 { 0.65 } else { 0.0 },
            yaw_delta: if t < 45 { -0.65 } else { 0.25 },
            ..Default::default()
        });
    }
    let hub_dx = sim.player.origin[0] - s0[0];
    let hub_dy = sim.player.origin[1] - s0[1];
    let hub_distance = (hub_dx * hub_dx + hub_dy * hub_dy).sqrt();
    let hud_overlay = OverlayState {
        show_telemetry: true,
        show_subtitles: true,
        fov_deg: 90.0,
        overbright: true,
        fps: 120.0,
        frame_ms: 8.33,
        sim_tps: 72.0,
        ..Default::default()
    };
    let t0 = Instant::now();
    let hub_rgba = renderer.render_to_rgba(vfs, &sim.snapshot(), 1.0, &hud_overlay)?;
    frame_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
    save_png(&out_dir.join("02_hub_start_bsp.png"), width, height, &hub_rgba)?;

    // 3) Warp into mc_q30th_jam regular BSP2 + .lit map & play!
    let bsp_path = format!("maps/{jam_map_name}.bsp");
    let lit_path = format!("maps/{jam_map_name}.lit");
    let (bsp_bytes, lit_raw) = vfs.read_pair(&bsp_path, &lit_path).expect("read jam map");
    let lit = lit_raw.and_then(|b| LitData::parse(&b));
    let jam_bsp = BspMap::parse(jam_map_name, &bsp_bytes, lit.as_ref())?;
    let difficulty_monsters = [
        QuakeSim::new(jam_bsp.clone(), 0).total_monsters,
        QuakeSim::new(jam_bsp.clone(), 1).total_monsters,
        QuakeSim::new(jam_bsp.clone(), 2).total_monsters,
        QuakeSim::new(jam_bsp.clone(), 3).total_monsters,
    ];
    renderer.reload_map(&jam_bsp);

    // 0) Verify real-gameplay Attract Mode AI pilot & combat on the first jam map!
    let mut asim = QuakeSim::new(jam_bsp.clone(), 1);
    let mut pilot = attract::AttractAgent::new();
    let a0 = asim.player.origin;
    let mut combat_rgba: Option<Vec<u8>> = None;
    let attract_overlay = OverlayState {
        show_telemetry: false,
        fov_deg: 90.0,
        overbright: true,
        title: Some(TitleScreenState {
            active: true,
            attract_mode: true,
            attract_map: jam_map_name.into(),
            in_map_select: false,
            selected_index: 0,
            selected_map_index: 0,
            skill: 1,
            anim_tic: 6,
            pack_name: "QUAKE MIRRORED V1.1".into(),
            pack_tabs: vec!["MIRRORED".into(), "RETROJAM 3".into(), "30TH JAM".into(), "LIBREQUAKE".into()],
            selected_pack_index: 0,
            map_has_lit: vec![false; map_list.len()],
            map_list,
            preset_label: "classic-plus".into(),
        }),
        ..Default::default()
    };
    for t in 0..650u64 {
        let cmd = pilot.next_cmd(&asim, t);
        asim.tick(cmd);
        let _ = asim.drain_audio();
        anyhow::ensure!(
            !asim.is_solid(asim.player.origin),
            "Attract player entered solid at tic {t}: {:?}",
            asim.player.origin
        );
        let eye = [asim.player.origin[0], asim.player.origin[1], asim.player.origin[2] + 22.0];
        anyhow::ensure!(
            !lq_bsp::is_solid_contents(asim.map.hull_point_contents(0, 0, eye)),
            "Attract camera eye entered solid at tic {t}: {eye:?}"
        );
        if combat_rgba.is_none()
            && pilot.engaging_monster
            && asim.player.muzzle_flash > 0.35
        {
            combat_rgba = Some(renderer.render_to_rgba(vfs, &asim.snapshot(), 1.0, &attract_overlay)?);
        }
        if t == 220 {
            let mid = renderer.render_to_rgba(vfs, &asim.snapshot(), 1.0, &attract_overlay)?;
            save_png(&out_dir.join("00b_attract_mid.png"), width, height, &mid)?;
        }
        if t == 450 {
            let late = renderer.render_to_rgba(vfs, &asim.snapshot(), 1.0, &attract_overlay)?;
            save_png(&out_dir.join("00c_attract_late.png"), width, height, &late)?;
        }
        if t == 620 {
            let deep = renderer.render_to_rgba(vfs, &asim.snapshot(), 1.0, &attract_overlay)?;
            save_png(&out_dir.join("00d_attract_deep.png"), width, height, &deep)?;
        }
        if asim.player.dead {
            break;
        }
    }
    let adx = asim.player.origin[0] - a0[0];
    let ady = asim.player.origin[1] - a0[1];
    let attract_distance = (adx * adx + ady * ady).sqrt();
    let attract_kills = asim.kills;
    // Verify dead monsters persist as rendered corpses with death frames!
    let dead_count = asim.entities.iter().filter(|e| e.kind == lq_sim::EntityKind::Monster && !e.alive).count();
    let snap_corpses = asim.snapshot().entities.iter().filter(|e| asim.entities.iter().any(|m| m.id == e.id && !m.alive && m.frame > 0)).count();
    anyhow::ensure!(dead_count >= 1 && snap_corpses >= 1, "Dead monsters missing from snapshot corpses (dead={dead_count}, snap_corpses={snap_corpses})");
    let attract_rgba = match combat_rgba {
        Some(buf) => buf,
        None => renderer.render_to_rgba(vfs, &asim.snapshot(), 1.0, &attract_overlay)?,
    };
    let attract_ok = varied(&attract_rgba);
    save_png(&out_dir.join("00_attract_mode.png"), width, height, &attract_rgba)?;

    let mut jsim = QuakeSim::new(jam_bsp.clone(), 1);

    let j0 = jsim.player.origin;
    let ammo0 = jsim.player.ammo[0];
    let mut shots = 0u32;
    for t in 0..180u32 {
        let fire = t == 45 || t == 95 || t == 145;
        if fire { shots += 1; }
        let jump = t == 60 || t == 125;
        jsim.tick(MoveCmd {
            forward: 0.75,
            yaw_delta: if t < 50 { 0.4 } else { -0.25 },
            buttons: (if fire { buttons::BT_ATTACK } else { 0 }) | (if jump { buttons::BT_JUMP } else { 0 }),
            ..Default::default()
        });
        if t == 46 {
            let t1 = Instant::now();
            let combat_rgba = renderer.render_to_rgba(vfs, &jsim.snapshot(), 1.0, &OverlayState {
                controller_prompt: Some("XBOX: [LS] MOVE  [RS] AIM  [RT] FIRE  [A] JUMP  [LB/RB] WEAPON  [MENU] PAUSE".into()),
                ..hud_overlay.clone()
            })?;
            frame_ms.push(t1.elapsed().as_secs_f64() * 1000.0);
            save_png(&out_dir.join("04_jam_combat_gamepad.png"), width, height, &combat_rgba)?;
        }
    }
    let jdx = jsim.player.origin[0] - j0[0];
    let jdy = jsim.player.origin[1] - j0[1];
    let jam_distance = (jdx * jdx + jdy * jdy).sqrt();
    let t2 = Instant::now();
    let jam_rgba = renderer.render_to_rgba(vfs, &jsim.snapshot(), 1.0, &hud_overlay)?;
    frame_ms.push(t2.elapsed().as_secs_f64() * 1000.0);
    save_png(&out_dir.join("03_jam_map_lit_gpu.png"), width, height, &jam_rgba)?;

    // 4) Player death animation & "YOU DIED" overlay verification!
    jsim.player.health = 0;
    jsim.player.dead = true;
    jsim.player.death_tics = 0;
    jsim.player.damage_flash = 1.0;
    jsim.set_message("YOU DIED");
    for _ in 0..45u32 {
        jsim.tick(MoveCmd::default());
    }
    anyhow::ensure!(
        jsim.player.dead && jsim.player.roll_deg > 70.0 && jsim.player.view_height < -5.0,
        "Player death camera did not drop & roll properly (roll={}, vh={})",
        jsim.player.roll_deg,
        jsim.player.view_height
    );
    let death_rgba = renderer.render_to_rgba(vfs, &jsim.snapshot(), 1.0, &OverlayState {
        show_telemetry: false,
        show_subtitles: true,
        fov_deg: 90.0,
        overbright: true,
        ..Default::default()
    })?;
    save_png(&out_dir.join("05_player_death.png"), width, height, &death_rgba)?;

    let avg_frame_ms = frame_ms.iter().sum::<f64>() / frame_ms.len().max(1) as f64;
    Ok(AgentReport {
        attract_ok,
        attract_distance,
        attract_kills,
        title_ok,
        ghost_spawns,
        hub_distance,
        jam_map: jam_map_name.into(),
        jam_distance,
        difficulty_monsters,
        shots_fired: shots,
        ammo_used: ammo0 - jsim.player.ammo[0],
        kills: jsim.kills,
        avg_frame_ms,
        final_hash: jsim.state_hash(),
    })
}
