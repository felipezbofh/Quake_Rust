//! `librequake-rs` — cross-platform GPU-offloaded LibreQuake Rust port for `mc_q30th_jam`.

mod agent;
mod attract;
mod downloader;
mod icon;
mod packs;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use clap::Parser;
use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, Window, WindowId};

use lq_audio::AudioEngine;
use lq_bsp::{BspMap, LitData, NavData};
use lq_core::QualityPreset;
use lq_gpu::{GpuRenderer, OverlayState, SplashRenderer, TitleScreenState};
use lq_input::{InputConfig, InputSystem, UiAction};
use lq_pak::{verify_jam_pack, verify_mirrored_pack, Vfs};
use lq_qc::{ProgsDat, QcVm, DEFAULT_INSN_BUDGET};
use lq_sim::{MoveCmd, QuakeSim, TIC_DT};

#[derive(Parser, Debug)]
#[command(name = "librequake-rs", about = "GPU-offloaded LibreQuake Rust port for Quake Mirrored v1.1")]
struct Cli {
    /// Override the LibreQuake base asset directory (defaults to ./assets/librequake if present, else per-user data dir).
    #[arg(long)]
    base_dir: Option<PathBuf>,
    /// Override the default mod ZIP overlay.
    #[arg(long)]
    mod_zip: Option<PathBuf>,
    /// Force checking/downloading missing or unverified open asset packs before starting.
    #[arg(long)]
    fetch_assets: bool,
    /// Disable automatic first-run asset download.
    #[arg(long)]
    no_download: bool,
    #[arg(long)]
    map: Option<String>,
    #[arg(long)]
    skill: Option<u8>,
    #[arg(long)]
    preset: Option<String>,
    #[arg(long, default_value_t = 1280)]
    width: u32,
    #[arg(long, default_value_t = 720)]
    height: u32,
    #[arg(long)]
    fov: Option<f32>,
    #[arg(long)]
    crt: bool,
    #[arg(long)]
    no_audio: bool,
    #[arg(long)]
    telemetry: bool,
    #[arg(long)]
    subtitles: bool,
    #[arg(long)]
    verify_pack: bool,
    #[arg(long)]
    benchmark: Option<u32>,
    #[arg(long)]
    screenshot: Option<PathBuf>,
    #[arg(long)]
    title_screen: bool,
    #[arg(long)]
    map_select: bool,
    #[arg(long)]
    attract: bool,
    #[arg(long)]
    agent_play: Option<PathBuf>,
    #[arg(long, default_value = "e1m2")]
    agent_map: String,
}

fn build_map_list(vfs: &Vfs) -> Vec<String> {
    let all: Vec<String> = vfs
        .list_with_prefix_and_ext("maps/", ".bsp")
        .into_iter()
        .map(|s| s.trim_start_matches("maps/").trim_end_matches(".bsp").to_string())
        .filter(|m| !m.starts_with("b_"))
        .collect();

    // Quake Mirrored v1.1 (classic episode order: start, e1m1..e4m8, end, dm1..dm6).
    if all.iter().any(|m| m == "e1m1") {
        let mut out: Vec<String> = all
            .into_iter()
            .filter(|m| {
                m == "start"
                    || m == "end"
                    || (m.len() == 4
                        && m.starts_with('e')
                        && m.as_bytes()[2] == b'm'
                        && m.as_bytes()[1].is_ascii_digit()
                        && m.as_bytes()[3].is_ascii_digit())
                    || (m.len() == 3 && m.starts_with("dm") && m.as_bytes()[2].is_ascii_digit())
            })
            .collect();
        out.sort_by_key(|m| {
            if m == "start" {
                (0u8, m.clone())
            } else if m.starts_with('e') && m != "end" {
                (1u8, m.clone())
            } else if m == "end" {
                (2u8, m.clone())
            } else {
                (3u8, m.clone())
            }
        });
        return out;
    }

    // Map-Center Quake 30th Anniversary Jam.
    if all.iter().any(|m| m.starts_with("mc_q30th_")) {
        return all
            .into_iter()
            .filter(|m| m == "start" || m == "end" || m.starts_with("mc_q30th_"))
            .collect();
    }

    // LibreQuake fallback (exclude b_* item submodels).
    all
}

fn load_bsp(vfs: &Vfs, name: &str) -> Result<BspMap> {
    let clean = name.trim_end_matches(".bsp");
    let path = format!("maps/{clean}.bsp");
    let lit_path = format!("maps/{clean}.lit");
    let (raw, lit_raw) = vfs
        .read_pair(&path, &lit_path)
        .with_context(|| format!("read {path}"))?;
    let lit = lit_raw.and_then(|b| LitData::parse(&b));
    Ok(BspMap::parse(clean, &raw, lit.as_ref())?)
}

fn save_path(map_name: &str) -> PathBuf {
    InputConfig::path()
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!("save_{map_name}.sav"))
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let cli = Cli::parse();
    let mut cfg = InputConfig::load_or_default();
    if let Some(f) = cli.fov { cfg.fov = f; }
    if cli.crt { cfg.crt = true; }
    if cli.subtitles { cfg.subtitles = true; }
    let active_skill = cli.skill.unwrap_or(cfg.skill).min(3);
    cfg.skill = active_skill;
    let preset = cli.preset.as_deref().and_then(QualityPreset::parse);

    let paths = downloader::resolve_asset_paths(cli.base_dir.as_deref(), cli.mod_zip.as_deref());
    let is_headless_cli = cli.verify_pack
        || cli.agent_play.is_some()
        || cli.screenshot.is_some()
        || cli.benchmark.is_some();
    let need_download = !cli.no_download && downloader::needs_first_run_download(&paths, cli.fetch_assets);

    if need_download && !is_headless_cli {
        let launch_cfg = LaunchConfig {
            paths: paths.clone(),
            map: cli.map.clone(),
            skill: active_skill,
            cfg,
            preset,
            no_audio: cli.no_audio,
            telemetry: cli.telemetry,
            title_screen: cli.title_screen,
            map_select: cli.map_select,
        };
        let progress = Arc::new(Mutex::new(downloader::DownloadProgress::new(&paths.packs_root)));
        let cancel = Arc::new(AtomicBool::new(false));
        let el = EventLoop::new()?;
        let mut app = ShellApp {
            window: None,
            init_w: cli.width,
            init_h: cli.height,
            mode: AppMode::Downloading(Box::new(DownloadState {
                launch_cfg,
                splash: None,
                progress,
                cancel,
                worker: None,
            })),
        };
        el.run_app(&mut app)?;
        return Ok(());
    }

    if need_download && is_headless_cli {
        downloader::run_downloads_blocking(&paths)?;
    }

    let mod_opt = if paths.mod_zip.exists() { Some(paths.mod_zip.as_path()) } else { None };
    let discovered_packs = packs::discover_packs(&paths.base_dir, &paths.packs_root, mod_opt);
    let active_pack_idx = packs::initial_pack_index(&discovered_packs, &paths.mod_zip);
    let active_pack = discovered_packs.get(active_pack_idx).cloned();
    if let Some(p) = &active_pack {
        tracing::info!("Selected pack: {} [{}] ({} maps)", p.name, p.id, p.maps.len());
    }
    let vfs = Vfs::open_standard(&paths.base_dir, active_pack.as_ref().and_then(|p| p.path.as_deref()).or(mod_opt))?;

    if cli.verify_pack {
        let zip_name = paths
            .mod_zip
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if zip_name.contains("mirrored") {
            println!("=== Quake Mirrored v1.1 Pack Integrity Verification ===");
            let zsha = verify_mirrored_pack(&paths.mod_zip)?;
            println!("ZIP SHA-256:       {zsha}  [OK]");
            let progs_raw = vfs.read("progs.dat").context("read progs.dat")?;
            let progs = ProgsDat::parse(&progs_raw)?;
            let mut vm = QcVm::new(progs);
            let ops = vm.call_by_name("worldspawn", DEFAULT_INSN_BUDGET)?;
            println!("QuakeC VM:         {} functions, worldspawn ran {ops} ops  [OK]", vm.progs.functions.len());

            let maps = build_map_list(&vfs);
            let mut ok_maps = 0usize;
            for clean in &maps {
                let _ = load_bsp(&vfs, clean)?;
                ok_maps += 1;
            }
            println!("BSP29 Maps:        {ok_maps} parsed  [OK]");
            return Ok(());
        }

        println!("=== mc_q30th_jam Pack Integrity Verification ===");
        let (zsha, psha) = verify_jam_pack(&paths.mod_zip)?;
        println!("ZIP SHA-256:       {zsha}  [OK]");
        println!("progs.dat SHA-256: {psha}  [OK]");
        let progs_raw = vfs.read("progs.dat").context("read progs.dat")?;
        let progs = ProgsDat::parse(&progs_raw)?;
        let mut vm = QcVm::new(progs);
        let ops = vm.call_by_name("worldspawn", DEFAULT_INSN_BUDGET)?;
        println!("QuakeC VM:         {} functions, worldspawn ran {ops} ops  [OK]", vm.progs.functions.len());

        let maps = vfs.list_with_prefix_and_ext("maps/", ".bsp");
        let mut ok_maps = 0usize;
        let mut lit_maps = 0usize;
        for mp in &maps {
            let clean = mp.trim_start_matches("maps/").trim_end_matches(".bsp");
            if !clean.starts_with("mc_q30th_") && clean != "start" && clean != "end" {
                continue;
            }
            let b = load_bsp(&vfs, clean)?;
            if b.lit_rgb.is_some() { lit_maps += 1; }
            ok_maps += 1;
        }
        println!("BSP2 + .lit Maps:  {ok_maps} parsed ({lit_maps} with colored .lit)  [OK]");
        if let Some(nav_b) = vfs.read("bots/navigation/mc_q30th_thundergoose.nav") {
            let nav = NavData::parse(&nav_b);
            println!("Bot Nav File:      {} bytes  [OK]", nav.raw_size);
        }
        return Ok(());
    }

    let initial_name = cli.map.clone().unwrap_or_else(|| "start".into());
    let initial_bsp = load_bsp(&vfs, &initial_name)?;

    if let Some(out_dir) = cli.agent_play {
        let rep = agent::run(&out_dir, &vfs, initial_bsp, &cli.agent_map, cli.width, cli.height)?;
        println!("=== librequake-rs Agent Verification Report ===");
        println!("Attract Mode OK:   {} (dist={:.1} units, kills={})", rep.attract_ok, rep.attract_distance, rep.attract_kills);
        println!("Title Screen OK:   {}", rep.title_ok);
        println!("Ghost Spawns:      {}", rep.ghost_spawns);
        println!("Hub Distance:      {:.1} units", rep.hub_distance);
        println!("Jam Map Tested:    {}", rep.jam_map);
        println!("Jam Distance:      {:.1} units", rep.jam_distance);
        println!(
            "Difficulty Mobs:   E={} / N={} / H={} / NM={}",
            rep.difficulty_monsters[0],
            rep.difficulty_monsters[1],
            rep.difficulty_monsters[2],
            rep.difficulty_monsters[3]
        );
        println!("Shots Fired:       {} (ammo used: {})", rep.shots_fired, rep.ammo_used);
        println!("Kills:             {}", rep.kills);
        println!("Avg Render Time:   {:.2} ms ({:.1} FPS)", rep.avg_frame_ms, 1000.0 / rep.avg_frame_ms.max(0.01));
        println!("Final State Hash:  {:016X}", rep.final_hash);
        anyhow::ensure!(rep.attract_ok && rep.attract_distance > 20.0, "Attract mode check failed");
        anyhow::ensure!(rep.attract_kills >= 2, "Attract AI failed to kill at least 2 monsters (kills={})", rep.attract_kills);
        anyhow::ensure!(rep.title_ok, "Title screen check failed");
        anyhow::ensure!(rep.ghost_spawns == 0, "Ghost player spawns detected!");
        anyhow::ensure!(
            rep.difficulty_monsters[0] <= rep.difficulty_monsters[1]
                && rep.difficulty_monsters[1] <= rep.difficulty_monsters[2],
            "Difficulty monster scaling check failed"
        );
        return Ok(());
    }

    let map_list = active_pack
        .as_ref()
        .map(|p| p.maps.clone())
        .unwrap_or_else(|| build_map_list(&vfs));
    let map_has_lit = active_pack
        .as_ref()
        .map(|p| p.map_has_lit.clone())
        .unwrap_or_else(|| vec![false; map_list.len()]);
    let pack_tabs: Vec<String> = discovered_packs.iter().map(|p| p.short_tab.clone()).collect();
    let pack_name = active_pack
        .as_ref()
        .map(|p| p.name.clone())
        .unwrap_or_else(|| "QUAKE MIRRORED V1.1".into());

    if let Some(out_png) = cli.screenshot {
        let playlist = attract::build_playlist(&map_list);
        let (shot_name, shot_bsp, mut sim, shot_rgba_opt) = if cli.attract {
            let dname = cli.map.clone().unwrap_or_else(|| {
                playlist.first().cloned().unwrap_or_else(|| initial_name.clone())
            });
            let dbsp = load_bsp(&vfs, &dname)?;
            let mut s = QuakeSim::new(dbsp.clone(), active_skill);
            let mut pilot = attract::AttractAgent::new();
            let s0 = s.player.origin;
            let mut r_tmp = GpuRenderer::new_headless(cli.width, cli.height, &dbsp, &vfs, preset)?;
            let attract_ov = OverlayState {
                show_telemetry: cli.telemetry,
                show_subtitles: cli.subtitles,
                crt_enabled: cfg.crt,
                overbright: cfg.overbright,
                fov_deg: cfg.fov,
                fps: 120.0,
                frame_ms: 8.33,
                sim_tps: 72.0,
                title: Some(TitleScreenState {
                    active: true,
                    attract_mode: true,
                    attract_map: dname.clone(),
                    in_map_select: false,
                    selected_index: 0,
                    selected_map_index: 0,
                    skill: active_skill,
                    anim_tic: 6,
                    pack_name: pack_name.clone(),
                    pack_tabs: pack_tabs.clone(),
                    selected_pack_index: active_pack_idx,
                    map_list: map_list.clone(),
                    map_has_lit: map_has_lit.clone(),
                    preset_label: r_tmp.info.preset.label().into(),
                }),
                ..Default::default()
            };
            let mut captured: Option<Vec<u8>> = None;
            let mut cap_tic = 0u64;
            for t in 0..540u64 {
                let cmd = pilot.next_cmd(&s, t);
                s.tick(cmd);
                let _ = s.drain_audio();
                if captured.is_none()
                    && pilot.engaging_monster
                    && (s.player.muzzle_flash > 0.4 || s.kills > 0)
                {
                    captured = Some(r_tmp.render_to_rgba(&vfs, &s.snapshot(), 1.0, &attract_ov)?);
                    cap_tic = t;
                }
                if s.player.dead {
                    break;
                }
                if captured.is_some() && s.kills >= 1 {
                    break;
                }
            }
            let dist = ((s.player.origin[0] - s0[0]).powi(2) + (s.player.origin[1] - s0[1]).powi(2)).sqrt();
            println!(
                "Attract AI stats:  map={} skill={} tics={} cap_tic={} dist={:.1} kills={}/{} hp={} ammo={}",
                dname,
                lq_core::skill_name(active_skill),
                s.tic,
                cap_tic,
                dist,
                s.kills,
                s.total_monsters,
                s.player.health,
                s.player.ammo[0]
            );
            let final_rgba = match captured {
                Some(buf) => buf,
                None => r_tmp.render_to_rgba(&vfs, &s.snapshot(), 1.0, &attract_ov)?,
            };
            (dname, dbsp, s, Some(final_rgba))
        } else {
            (initial_name.clone(), initial_bsp.clone(), QuakeSim::new(initial_bsp.clone(), active_skill), None)
        };
        let rgba = if let Some(buf) = shot_rgba_opt {
            buf
        } else {
            let mut r = GpuRenderer::new_headless(cli.width, cli.height, &shot_bsp, &vfs, preset)?;
            let overlay = OverlayState {
                show_telemetry: cli.telemetry,
                show_subtitles: cli.subtitles,
                crt_enabled: cfg.crt,
                overbright: cfg.overbright,
                fov_deg: cfg.fov,
                fps: 120.0,
                frame_ms: 8.33,
                sim_tps: 72.0,
                title: if cli.title_screen || cli.map_select {
                    Some(TitleScreenState {
                        active: true,
                        attract_mode: false,
                        attract_map: shot_name.clone(),
                        in_map_select: cli.map_select,
                        selected_index: 0,
                        selected_map_index: 0,
                        skill: active_skill,
                        anim_tic: 6,
                        pack_name: pack_name.clone(),
                        pack_tabs: pack_tabs.clone(),
                        selected_pack_index: active_pack_idx,
                        map_list,
                        map_has_lit,
                        preset_label: r.info.preset.label().into(),
                    })
                } else {
                    None
                },
                ..Default::default()
            };
            r.render_to_rgba(&vfs, &sim.snapshot(), 1.0, &overlay)?
        };
        if let Some(p) = out_png.parent() { fs::create_dir_all(p)?; }
        image::save_buffer(&out_png, &rgba, cli.width, cli.height, image::ColorType::Rgba8)?;
        println!(
            "Saved {} ({}x{}, lit={}, skill={}, attract={})",
            out_png.display(),
            cli.width,
            cli.height,
            shot_bsp.lit_rgb.is_some(),
            lq_core::skill_name(active_skill),
            cli.attract
        );
        let _ = sim.drain_audio();
        return Ok(());
    }

    if let Some(tics) = cli.benchmark {
        let mut sim = QuakeSim::new(initial_bsp.clone(), active_skill);
        let mut r = GpuRenderer::new_headless(cli.width, cli.height, &initial_bsp, &vfs, preset)?;
        let mut times = Vec::with_capacity(tics as usize);
        let t0 = Instant::now();
        for t in 0..tics {
            sim.tick(MoveCmd { forward: 0.6, yaw_delta: ((t as f32 * 0.05).sin()) * 0.8, ..Default::default() });
            let ft = Instant::now();
            let _ = r.render_to_rgba(&vfs, &sim.snapshot(), 1.0, &OverlayState { fov_deg: cfg.fov, overbright: cfg.overbright, ..Default::default() })?;
            times.push(ft.elapsed().as_secs_f64() * 1000.0);
        }
        let elapsed = t0.elapsed().as_secs_f64();
        times.sort_by(|a, b| a.total_cmp(b));
        let avg = times.iter().sum::<f64>() / times.len().max(1) as f64;
        let p99 = times.get((times.len() * 99) / 100).copied().unwrap_or(avg);
        println!("=== librequake-rs Benchmark Report ===");
        println!("Map:          {} (faces={}, lit={})", initial_bsp.name, initial_bsp.faces.len(), initial_bsp.lit_rgb.is_some());
        println!("GPU:          {} ({}, preset={})", r.info.name, r.info.backend, r.info.preset.label());
        println!("Resolution:   {}x{}", cli.width, cli.height);
        println!("Tics Run:     {tics} in {elapsed:.3}s ({:.1} TPS)", tics as f64 / elapsed.max(0.001));
        println!("Render Speed: {:.1} FPS (avg {avg:.2} ms, p99 {p99:.2} ms, readback incl.)", 1000.0 / avg.max(0.001));
        println!("State Hash:   {:016X}", sim.state_hash());
        return Ok(());
    }

    // Interactive windowed mode (assets already present).
    let launch_cfg = LaunchConfig {
        paths,
        map: cli.map.clone(),
        skill: active_skill,
        cfg,
        preset,
        no_audio: cli.no_audio,
        telemetry: cli.telemetry,
        title_screen: cli.title_screen,
        map_select: cli.map_select,
    };
    let game = GameApp::prepare(&launch_cfg)?;
    let el = EventLoop::new()?;
    let mut app = ShellApp {
        window: None,
        init_w: cli.width,
        init_h: cli.height,
        mode: AppMode::Running(Box::new(game)),
    };
    el.run_app(&mut app)?;
    Ok(())
}

#[derive(Clone)]
struct LaunchConfig {
    paths: downloader::AssetPaths,
    map: Option<String>,
    skill: u8,
    cfg: InputConfig,
    preset: Option<QualityPreset>,
    no_audio: bool,
    telemetry: bool,
    title_screen: bool,
    map_select: bool,
}

struct DownloadState {
    launch_cfg: LaunchConfig,
    splash: Option<SplashRenderer>,
    progress: downloader::SharedProgress,
    cancel: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

enum AppMode {
    Downloading(Box<DownloadState>),
    Running(Box<GameApp>),
}

struct ShellApp {
    window: Option<Arc<Window>>,
    init_w: u32,
    init_h: u32,
    mode: AppMode,
}

struct GameApp {
    base_dir: PathBuf,
    packs_root: PathBuf,
    mod_zip: PathBuf,
    no_audio: bool,
    request_download: bool,
    packs: Vec<packs::MapPack>,
    active_pack_idx: usize,
    vfs: Vfs,
    sim: QuakeSim,
    initial_bsp: BspMap,
    skill: u8,
    cfg: InputConfig,
    preset: Option<QualityPreset>,
    audio: AudioEngine,
    input: InputSystem,
    window: Option<Arc<Window>>,
    renderer: Option<GpuRenderer>,
    show_telemetry: bool,
    paused: bool,
    grabbed: bool,
    attract_playlist: Vec<String>,
    attract_idx: usize,
    attract_demo_tics: u64,
    attract_dead_tics: u64,
    attract_agent: attract::AttractAgent,
    menu_idle_tics: u64,
    title: TitleScreenState,
    last_frame: Instant,
    acc: f64,
    fps: f32,
    frame_ms: f32,
    tics_sec: u32,
    tps_timer: Instant,
    tps: f32,
}

impl GameApp {
    fn prepare(lc: &LaunchConfig) -> Result<Self> {
        let mod_opt = if lc.paths.mod_zip.exists() {
            Some(lc.paths.mod_zip.as_path())
        } else {
            None
        };
        let discovered_packs = packs::discover_packs(&lc.paths.base_dir, &lc.paths.packs_root, mod_opt);
        let active_pack_idx = packs::initial_pack_index(&discovered_packs, &lc.paths.mod_zip);
        let active_pack = discovered_packs.get(active_pack_idx).cloned();
        if let Some(p) = &active_pack {
            tracing::info!("Selected pack: {} [{}] ({} maps)", p.name, p.id, p.maps.len());
        }
        let vfs = Vfs::open_standard(
            &lc.paths.base_dir,
            active_pack.as_ref().and_then(|p| p.path.as_deref()).or(mod_opt),
        )?;
        let map_list = active_pack
            .as_ref()
            .map(|p| p.maps.clone())
            .unwrap_or_else(|| build_map_list(&vfs));
        let map_has_lit = active_pack
            .as_ref()
            .map(|p| p.map_has_lit.clone())
            .unwrap_or_else(|| vec![false; map_list.len()]);
        let pack_tabs: Vec<String> = discovered_packs.iter().map(|p| p.short_tab.clone()).collect();
        let pack_name = active_pack
            .as_ref()
            .map(|p| p.name.clone())
            .unwrap_or_else(|| "LIBREQUAKE BASE".into());

        let initial_name = lc.map.clone().unwrap_or_else(|| {
            if map_list.iter().any(|m| m == "start") {
                "start".into()
            } else {
                map_list.first().cloned().unwrap_or_else(|| "start".into())
            }
        });
        let initial_bsp = load_bsp(&vfs, &initial_name)?;

        let mut audio = AudioEngine::start(!lc.no_audio);
        audio.set_volume(lc.cfg.volume);
        audio.set_music_volume(lc.cfg.music_volume);
        let attract_playlist = attract::build_playlist(&map_list);
        let start_on_title = lc.map.is_none() || lc.map_select || lc.title_screen;
        let start_in_attract = start_on_title && !lc.title_screen && !lc.map_select;
        let start_map_bsp = if start_in_attract {
            let first = attract_playlist
                .first()
                .cloned()
                .unwrap_or_else(|| initial_name.clone());
            load_bsp(&vfs, &first).unwrap_or_else(|_| initial_bsp.clone())
        } else {
            initial_bsp.clone()
        };
        audio.play_music_track(&vfs, start_map_bsp.music_track());
        let init_sim = QuakeSim::new(start_map_bsp.clone(), lc.skill);
        let start_map_name = start_map_bsp.name.clone();

        Ok(Self {
            base_dir: lc.paths.base_dir.clone(),
            packs_root: lc.paths.packs_root.clone(),
            mod_zip: lc.paths.mod_zip.clone(),
            no_audio: lc.no_audio,
            request_download: false,
            packs: discovered_packs,
            active_pack_idx,
            vfs,
            sim: init_sim,
            initial_bsp: start_map_bsp,
            skill: lc.skill,
            cfg: lc.cfg.clone(),
            preset: lc.preset,
            audio,
            input: InputSystem::new(),
            window: None,
            renderer: None,
            show_telemetry: lc.telemetry,
            paused: false,
            grabbed: false,
            attract_playlist,
            attract_idx: 0,
            attract_demo_tics: 0,
            attract_dead_tics: 0,
            attract_agent: attract::AttractAgent::new(),
            menu_idle_tics: 0,
            title: TitleScreenState {
                active: start_on_title,
                attract_mode: start_in_attract,
                attract_map: start_map_name,
                in_map_select: lc.map_select,
                selected_index: 0,
                selected_map_index: 0,
                skill: lc.skill,
                anim_tic: 0,
                pack_name,
                pack_tabs,
                selected_pack_index: active_pack_idx,
                map_list,
                map_has_lit,
                preset_label: "classic-plus".into(),
            },
            last_frame: Instant::now(),
            acc: 0.0,
            fps: 60.0,
            frame_ms: 16.6,
            tics_sec: 0,
            tps_timer: Instant::now(),
            tps: 72.0,
        })
    }

    fn attach_window(&mut self, w: Arc<Window>) -> Result<()> {
        w.set_title(&format!("librequake-rs — {}", self.title.pack_name));
        let r = GpuRenderer::new_windowed(
            w.clone(),
            &self.initial_bsp,
            &self.vfs,
            self.preset,
            true,
        )?;
        self.title.preset_label = r.info.preset.label().into();
        self.window = Some(w);
        self.renderer = Some(r);
        self.last_frame = Instant::now();
        Ok(())
    }
    fn set_grab(&mut self, grab: bool) {
        self.grabbed = grab;
        if let Some(w) = &self.window {
            if grab {
                let _ = w.set_cursor_grab(CursorGrabMode::Locked).or_else(|_| w.set_cursor_grab(CursorGrabMode::Confined));
                w.set_cursor_visible(false);
            } else {
                let _ = w.set_cursor_grab(CursorGrabMode::None);
                w.set_cursor_visible(true);
            }
        }
    }

    fn load_map(&mut self, name: &str) {
        if let Ok(b) = load_bsp(&self.vfs, name) {
            self.audio.play_music_track(&self.vfs, b.music_track());
            self.sim = QuakeSim::new(b.clone(), self.skill);
            self.sim.bob_scale = self.cfg.bob_scale;
            if let Some(r) = self.renderer.as_mut() {
                r.reload_map(&b);
            }
        }
    }

    fn set_skill(&mut self, sk: u8) {
        self.skill = sk.min(3);
        self.title.skill = self.skill;
        self.cfg.skill = self.skill;
        self.cfg.save();
    }

    fn enter_attract_mode(&mut self) {
        if self.attract_playlist.is_empty() {
            self.attract_playlist.push("start".into());
        }
        let map_name = self.attract_playlist[self.attract_idx % self.attract_playlist.len()].clone();
        self.load_map(&map_name);
        self.attract_agent.reset();
        self.attract_dead_tics = 0;
        self.title.active = true;
        self.title.attract_mode = true;
        self.title.attract_map = map_name;
        self.title.in_map_select = false;
        self.title.skill = self.skill;
        self.attract_demo_tics = 0;
        self.menu_idle_tics = 0;
        self.paused = false;
        self.set_grab(false);
    }

    fn next_attract_demo(&mut self) {
        if !self.attract_playlist.is_empty() {
            self.attract_idx = (self.attract_idx + 1) % self.attract_playlist.len();
        }
        self.enter_attract_mode();
    }

    fn select_pack(&mut self, idx: usize, reload_hub: bool) {
        if self.packs.is_empty() {
            return;
        }
        let n = self.packs.len();
        self.active_pack_idx = idx % n;
        let pack = self.packs[self.active_pack_idx].clone();
        tracing::info!("Selected pack: {} [{}] ({} maps)", pack.name, pack.id, pack.maps.len());
        if let Ok(new_vfs) = Vfs::open_standard(&self.base_dir, pack.path.as_deref()) {
            self.vfs = new_vfs;
        }
        self.title.pack_name = pack.name.clone();
        self.title.selected_pack_index = self.active_pack_idx;
        self.title.map_list = pack.maps.clone();
        self.title.map_has_lit = pack.map_has_lit.clone();
        self.title.selected_map_index = 0;
        self.attract_playlist = attract::build_playlist(&pack.maps);
        self.attract_idx = 0;
        if let Some(w) = &self.window {
            w.set_title(&format!("librequake-rs — {}", pack.name));
        }
        if reload_hub {
            let hub = if pack.maps.iter().any(|m| m == "start") {
                "start".to_string()
            } else {
                pack.maps.first().cloned().unwrap_or_else(|| "start".into())
            };
            self.load_map(&hub);
        }
    }

    fn enter_map_select(&mut self) {
        self.title.active = true;
        self.title.attract_mode = false;
        self.title.in_map_select = true;
        self.title.skill = self.skill;
        self.menu_idle_tics = 0;
        self.paused = false;
        self.set_grab(false);
    }

    fn enter_title_menu(&mut self) {
        let hub = if self.title.map_list.iter().any(|m| m == "start") {
            "start".to_string()
        } else {
            self.title.map_list.first().cloned().unwrap_or_else(|| "start".into())
        };
        if self.sim.map.name != hub {
            self.load_map(&hub);
        } else {
            self.audio.play_music_track(&self.vfs, 2);
        }
        self.title.active = true;
        self.title.attract_mode = false;
        self.title.in_map_select = false;
        self.title.skill = self.skill;
        self.menu_idle_tics = 0;
        self.paused = false;
        self.set_grab(false);
    }

    fn start_game(&mut self, map_name: &str) {
        self.cfg.skill = self.skill;
        self.cfg.save();
        self.load_map(map_name);
        self.sim.player.god_mode = false;
        self.title.active = false;
        self.title.attract_mode = false;
        self.title.in_map_select = false;
        self.paused = false;
        self.menu_idle_tics = 0;
        self.set_grab(true);
    }

    fn handle_actions(&mut self, el: &ActiveEventLoop) {
        for act in self.input.drain_actions() {
            if self.title.active && self.title.attract_mode {
                match act {
                    UiAction::MenuLeft => self.set_skill((self.skill + 3) % 4),
                    UiAction::MenuRight => self.set_skill((self.skill + 1) % 4),
                    UiAction::ToggleMusic => {
                        let on = self.audio.toggle_music();
                        self.sim.set_message(if on { "Music ON" } else { "Music OFF" });
                    }
                    UiAction::SelectSkill(sk) => self.set_skill(sk),
                    UiAction::MenuConfirm => {
                        let hub = if self.title.map_list.iter().any(|m| m == "start") {
                            "start".to_string()
                        } else {
                            self.title.map_list.first().cloned().unwrap_or_else(|| "start".into())
                        };
                        self.start_game(&hub);
                    }
                    UiAction::NextDemo => self.next_attract_demo(),
                    UiAction::ToggleAttract => self.enter_map_select(),
                    UiAction::Pause
                    | UiAction::MenuBack
                    | UiAction::MenuUp
                    | UiAction::MenuDown => self.enter_title_menu(),
                    _ => {}
                }
                continue;
            }
            if self.title.active {
                self.menu_idle_tics = 0;
                match act {
                    UiAction::MenuUp => {
                        if self.title.in_map_select {
                            let n = self.title.map_list.len().max(1);
                            self.title.selected_map_index = (self.title.selected_map_index + n - 1) % n;
                        } else {
                            self.title.selected_index = (self.title.selected_index + 7) % 8;
                        }
                    }
                    UiAction::MenuDown => {
                        if self.title.in_map_select {
                            let n = self.title.map_list.len().max(1);
                            self.title.selected_map_index = (self.title.selected_map_index + 1) % n;
                        } else {
                            self.title.selected_index = (self.title.selected_index + 1) % 8;
                        }
                    }
                    UiAction::MenuLeft => {
                        if self.title.in_map_select {
                            let n = self.packs.len().max(1);
                            self.select_pack((self.active_pack_idx + n - 1) % n, true);
                        } else if self.title.selected_index == 2 {
                            let n = self.packs.len().max(1);
                            self.select_pack((self.active_pack_idx + n - 1) % n, true);
                        } else if self.title.selected_index == 3 {
                            self.set_skill((self.skill + 3) % 4);
                        } else if self.title.selected_index == 5 {
                            if let Some(r) = self.renderer.as_mut() {
                                r.info.preset = r.info.preset.next();
                                self.title.preset_label = r.info.preset.label().into();
                                self.cfg.preset = r.info.preset.label().into();
                                self.cfg.save();
                            }
                        }
                    }
                    UiAction::MenuRight => {
                        if self.title.in_map_select {
                            let n = self.packs.len().max(1);
                            self.select_pack((self.active_pack_idx + 1) % n, true);
                        } else if self.title.selected_index == 2 {
                            let n = self.packs.len().max(1);
                            self.select_pack((self.active_pack_idx + 1) % n, true);
                        } else if self.title.selected_index == 3 {
                            self.set_skill((self.skill + 1) % 4);
                        } else if self.title.selected_index == 5 {
                            if let Some(r) = self.renderer.as_mut() {
                                r.info.preset = r.info.preset.next();
                                self.title.preset_label = r.info.preset.label().into();
                                self.cfg.preset = r.info.preset.label().into();
                                self.cfg.save();
                            }
                        }
                    }
                    UiAction::SelectSkill(sk) => self.set_skill(sk),
                    UiAction::ToggleMusic => {
                        let on = self.audio.toggle_music();
                        self.sim.set_message(if on { "Music ON" } else { "Music OFF" });
                    }
                    UiAction::ToggleAttract => {
                        if self.title.in_map_select {
                            self.title.in_map_select = false;
                        } else {
                            self.title.in_map_select = true;
                        }
                    }
                    UiAction::MenuBack | UiAction::Pause => {
                        if self.title.in_map_select {
                            self.title.in_map_select = false;
                        } else {
                            self.enter_attract_mode();
                        }
                    }
                    UiAction::MenuConfirm => {
                        if self.title.in_map_select {
                            if let Some(m) = self.title.map_list.get(self.title.selected_map_index).cloned() {
                                self.start_game(&m);
                            }
                        } else {
                            match self.title.selected_index {
                                0 => {
                                    let hub = if self.title.map_list.iter().any(|m| m == "start") {
                                        "start".to_string()
                                    } else {
                                        self.title.map_list.first().cloned().unwrap_or_else(|| "start".into())
                                    };
                                    self.start_game(&hub);
                                }
                                1 => self.title.in_map_select = true,
                                2 => {
                                    let n = self.packs.len().max(1);
                                    self.select_pack((self.active_pack_idx + 1) % n, true);
                                }
                                3 => self.set_skill((self.skill + 1) % 4),
                                4 => self.enter_attract_mode(),
                                5 => {
                                    if let Some(r) = self.renderer.as_mut() {
                                        r.info.preset = r.info.preset.next();
                                        self.title.preset_label = r.info.preset.label().into();
                                        self.cfg.preset = r.info.preset.label().into();
                                        self.cfg.save();
                                    }
                                }
                                6 => { self.request_download = true; }
                                7 => { self.cfg.save(); el.exit(); }
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
                continue;
            }
            match act {
                UiAction::ToggleAttract => self.enter_map_select(),
                UiAction::ToggleTelemetry => self.show_telemetry = !self.show_telemetry,
                UiAction::ToggleSubtitles => { self.cfg.subtitles = !self.cfg.subtitles; self.cfg.save(); }
                UiAction::ToggleCrt => { self.cfg.crt = !self.cfg.crt; self.cfg.save(); }
                UiAction::ToggleMusic => {
                    let on = self.audio.toggle_music();
                    self.sim.set_message(if on { "Music ON" } else { "Music OFF" });
                }
                UiAction::CyclePreset => {
                    if let Some(r) = self.renderer.as_mut() {
                        r.info.preset = r.info.preset.next();
                        self.cfg.preset = r.info.preset.label().into();
                        self.sim.set_message(format!("Preset: {}", r.info.preset.label()));
                        self.cfg.save();
                    }
                }
                UiAction::QuickSave => {
                    let p = save_path(&self.sim.map.name);
                    if let Ok(j) = self.sim.save_json() {
                        let _ = fs::write(p, j);
                        self.sim.set_message("Quick saved.");
                    }
                }
                UiAction::QuickLoad => {
                    let p = save_path(&self.sim.map.name);
                    if let Ok(j) = fs::read_to_string(p) {
                        if self.sim.load_json(&j).is_ok() {
                            self.sim.set_message("Quick loaded.");
                        }
                    }
                }
                UiAction::Pause => {
                    if self.sim.player.dead {
                        self.enter_title_menu();
                    } else {
                        self.paused = !self.paused;
                        self.set_grab(!self.paused);
                    }
                }
                UiAction::PadDisconnected => {
                    if !self.sim.player.dead {
                        self.paused = !self.paused;
                        self.set_grab(!self.paused);
                    }
                }
                UiAction::MenuConfirm => {
                    if self.sim.player.dead && self.sim.player.death_tics >= 36 {
                        let n = self.sim.map.name.clone();
                        self.load_map(&n);
                        self.set_grab(true);
                    }
                }
                UiAction::Restart => {
                    if self.sim.player.dead {
                        let n = self.sim.map.name.clone();
                        self.load_map(&n);
                        self.set_grab(true);
                    }
                }
                _ => {}
            }
        }
    }
}

impl ApplicationHandler for ShellApp {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        icon::apply_platform_app_icon();
        let title = match &self.mode {
            AppMode::Downloading(_) => "librequake-rs — First-Run Asset Setup".to_string(),
            AppMode::Running(g) => format!("librequake-rs — {}", g.title.pack_name),
        };
        let attrs = Window::default_attributes()
            .with_title(title)
            .with_window_icon(icon::load_window_icon())
            .with_inner_size(winit::dpi::LogicalSize::new(self.init_w, self.init_h));
        let w = Arc::new(el.create_window(attrs).expect("create window"));
        self.window = Some(w.clone());

        match &mut self.mode {
            AppMode::Downloading(dl) => {
                let splash = SplashRenderer::new_windowed(w, true).expect("init splash renderer");
                dl.splash = Some(splash);
                dl.worker = Some(downloader::spawn_download_thread(
                    dl.launch_cfg.paths.clone(),
                    dl.progress.clone(),
                    dl.cancel.clone(),
                ));
            }
            AppMode::Running(game) => {
                game.attach_window(w).expect("init wgpu");
            }
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, ev: WindowEvent) {
        let mut ready_to_launch = false;

        match &mut self.mode {
            AppMode::Downloading(dl) => match ev {
                WindowEvent::CloseRequested => {
                    dl.cancel.store(true, Ordering::Relaxed);
                    el.exit();
                }
                WindowEvent::Resized(sz) => {
                    if let Some(s) = dl.splash.as_mut() {
                        s.resize(sz.width, sz.height);
                    }
                }
                WindowEvent::KeyboardInput { event, .. } => {
                    if event.state == ElementState::Pressed {
                        if let PhysicalKey::Code(code) = event.physical_key {
                            if code == KeyCode::Escape {
                                dl.cancel.store(true, Ordering::Relaxed);
                                el.exit();
                            } else if code == KeyCode::KeyR {
                                let should_retry = dl
                                    .progress
                                    .lock()
                                    .map(|g| g.done && g.error.is_some())
                                    .unwrap_or(false);
                                if should_retry {
                                    if let Some(h) = dl.worker.take() {
                                        let _ = h.join();
                                    }
                                    dl.cancel.store(false, Ordering::Relaxed);
                                    if let Ok(mut g) = dl.progress.lock() {
                                        *g = downloader::DownloadProgress::new(
                                            &dl.launch_cfg.paths.packs_root,
                                        );
                                    }
                                    dl.worker = Some(downloader::spawn_download_thread(
                                        dl.launch_cfg.paths.clone(),
                                        dl.progress.clone(),
                                        dl.cancel.clone(),
                                    ));
                                }
                            }
                        }
                    }
                }
                WindowEvent::RedrawRequested => {
                    let (screen, done, err) = if let Ok(g) = dl.progress.lock() {
                        (g.screen.clone(), g.done, g.error.clone())
                    } else {
                        return;
                    };
                    if let Some(s) = dl.splash.as_mut() {
                        let _ = s.render(&screen);
                    }
                    if done && err.is_none() {
                        ready_to_launch = true;
                    }
                }
                _ => {}
            },
            AppMode::Running(game) => match ev {
                WindowEvent::CloseRequested => {
                    game.cfg.save();
                    el.exit();
                }
                WindowEvent::Resized(sz) => {
                    if let Some(r) = game.renderer.as_mut() {
                        r.resize(sz.width, sz.height);
                    }
                }
                WindowEvent::KeyboardInput { event, .. } => {
                    if let PhysicalKey::Code(c) = event.physical_key {
                        game.input.on_key(c, event.state == ElementState::Pressed);
                    }
                }
                WindowEvent::MouseInput { state, button, .. } => {
                    if button == MouseButton::Left {
                        let p = state == ElementState::Pressed;
                        if p && !game.grabbed && !game.paused && !game.title.active {
                            game.set_grab(true);
                        }
                        game.input.on_mouse_button(true, p);
                    }
                }
                WindowEvent::MouseWheel { delta, .. } => {
                    let y = match delta {
                        MouseScrollDelta::LineDelta(_, y) => y,
                        MouseScrollDelta::PixelDelta(p) => p.y as f32 / 24.0,
                    };
                    game.input.on_mouse_wheel(y);
                }
                WindowEvent::RedrawRequested => {
                    let now = Instant::now();
                    let dt = now.duration_since(game.last_frame).as_secs_f64().min(0.1);
                    game.last_frame = now;
                    let fms = (dt * 1000.0) as f32;
                    if fms > 0.01 {
                        game.frame_ms = game.frame_ms * 0.9 + fms * 0.1;
                        game.fps = 1000.0 / game.frame_ms.max(0.1);
                    }

                    game.input.poll_gamepad_events();
                    game.handle_actions(el);
                    game.acc += dt;
                    while game.acc >= TIC_DT {
                        game.acc -= TIC_DT;
                        if game.title.active && game.title.attract_mode {
                            game.title.anim_tic += 1;
                            game.attract_demo_tics += 1;
                            let cmd = game.attract_agent.next_cmd(&game.sim, game.attract_demo_tics);
                            game.sim.tick(cmd);
                            let lp = game.sim.player.origin;
                            let lyaw = game.sim.player.yaw_deg;
                            for c in game.sim.drain_audio() {
                                game.audio.play_spatial(
                                    &game.vfs,
                                    &c.wav_path,
                                    c.pos,
                                    lp,
                                    lyaw,
                                    c.volume * 0.55,
                                );
                            }
                            if game.sim.player.dead {
                                game.attract_dead_tics += 1;
                            }
                            if game.attract_dead_tics >= 90
                                || game.attract_demo_tics >= attract::ATTRACT_MAP_DURATION_TICS
                            {
                                game.next_attract_demo();
                            }
                        } else if game.title.active {
                            game.title.anim_tic += 1;
                            game.menu_idle_tics += 1;
                            if game.menu_idle_tics >= 864 {
                                game.enter_attract_mode();
                            }
                        } else if !game.paused {
                            let cmd = game.input.build_move_cmd(&game.cfg);
                            game.sim.tick(cmd);
                            game.tics_sec += 1;
                            let lp = game.sim.player.origin;
                            let lyaw = game.sim.player.yaw_deg;
                            for c in game.sim.drain_audio() {
                                game.audio.play_spatial(&game.vfs, &c.wav_path, c.pos, lp, lyaw, c.volume);
                            }
                            if let Some(next_map) = game.sim.changelevel_req.take() {
                                game.skill = game.sim.skill;
                                game.cfg.skill = game.skill;
                                game.cfg.save();
                                game.load_map(&next_map);
                            }
                        }
                    }
                    if game.tps_timer.elapsed() >= Duration::from_secs(1) {
                        game.tps = game.tics_sec as f32 / game.tps_timer.elapsed().as_secs_f32();
                        game.tics_sec = 0;
                        game.tps_timer = Instant::now();
                    }

                    let alpha = (game.acc / TIC_DT) as f32;
                    let snap = game.sim.snapshot();
                    let overlay = OverlayState {
                        show_telemetry: game.show_telemetry,
                        show_subtitles: game.cfg.subtitles,
                        show_pause: game.paused && !game.title.active,
                        crt_enabled: game.cfg.crt,
                        overbright: game.cfg.overbright,
                        fov_deg: game.cfg.fov,
                        fps: game.fps,
                        frame_ms: game.frame_ms,
                        sim_tps: game.tps,
                        controller_prompt: game.input.prompt_summary(),
                        title: if game.title.active { Some(game.title.clone()) } else { None },
                    };
                    if let Some(r) = game.renderer.as_mut() {
                        let _ = r.render_window(&game.vfs, &snap, alpha, &overlay);
                    }
                }
                _ => {}
            },
        }

        if let AppMode::Running(game) = &mut self.mode {
            if game.request_download {
                if let Some(w) = self.window.clone() {
                    let paths = downloader::AssetPaths {
                        base_dir: game.base_dir.clone(),
                        packs_root: game.packs_root.clone(),
                        mod_zip: game.mod_zip.clone(),
                    };
                    let launch_cfg = LaunchConfig {
                        paths: paths.clone(),
                        map: None,
                        skill: game.skill,
                        cfg: game.cfg.clone(),
                        preset: game.renderer.as_ref().map(|r| r.info.preset).or(game.preset),
                        no_audio: game.no_audio,
                        telemetry: game.show_telemetry,
                        title_screen: false,
                        map_select: true,
                    };
                    // Release the existing wgpu::Surface before creating SplashRenderer.
                    game.renderer = None;
                    let progress = Arc::new(Mutex::new(downloader::DownloadProgress::new(&paths.packs_root)));
                    let cancel = Arc::new(AtomicBool::new(false));
                    w.set_title("librequake-rs — Download Map Packs");
                    let splash = SplashRenderer::new_windowed(w, true).ok();
                    let worker = downloader::spawn_download_thread(
                        paths,
                        progress.clone(),
                        cancel.clone(),
                    );
                    self.mode = AppMode::Downloading(Box::new(DownloadState {
                        launch_cfg,
                        splash,
                        progress,
                        cancel,
                        worker: Some(worker),
                    }));
                }
            }
        }

        if ready_to_launch {
            if let (Some(w), AppMode::Downloading(dl)) = (self.window.clone(), &mut self.mode) {
                if let Some(h) = dl.worker.take() {
                    let _ = h.join();
                }
                // Drop SplashRenderer first so its wgpu::Surface is released before GpuRenderer attaches.
                dl.splash = None;
                let lc = dl.launch_cfg.clone();
                match GameApp::prepare(&lc).and_then(|mut g| {
                    g.attach_window(w.clone())?;
                    Ok(g)
                }) {
                    Ok(game) => {
                        self.mode = AppMode::Running(Box::new(game));
                    }
                    Err(e) => {
                        let msg = format!("Startup failed: {e}");
                        tracing::error!("{msg}");
                        if let Ok(mut g) = dl.progress.lock() {
                            g.screen.error = Some(msg.clone());
                            g.error = Some(msg);
                        }
                        dl.splash = SplashRenderer::new_windowed(w, true).ok();
                    }
                }
            }
        }
    }

    fn device_event(&mut self, _el: &ActiveEventLoop, _id: DeviceId, ev: DeviceEvent) {
        if let AppMode::Running(game) = &mut self.mode {
            if let DeviceEvent::MouseMotion { delta: (dx, dy) } = ev {
                if game.grabbed && !game.paused && !game.title.active {
                    game.input.on_mouse_motion(dx, dy);
                }
            }
        }
    }

    fn about_to_wait(&mut self, _el: &ActiveEventLoop) {
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }
}
