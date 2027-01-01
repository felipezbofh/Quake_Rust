//! Tactical real-gameplay AI agent for Attract Mode.
//!
//! Runs through actual levels using real Quake physics, line-of-sight checks,
//! 7-ray obstacle/ledge steering, visited-cell exploration, auto-weapon selection,
//! circle-strafing, aiming (yaw + pitch), and real combat against monsters.

use std::collections::HashSet;

use lq_core::angle_vectors;
use lq_sim::{buttons, EntityKind, MoveCmd, QuakeSim, QuakeWeapon};

/// Duration per demo map in Attract Mode (~30 seconds at 72 Hz).
pub const ATTRACT_MAP_DURATION_TICS: u64 = 2160;

/// Build a curated playlist starting with the first playable level present in the VFS.
pub fn build_playlist(map_list: &[String]) -> Vec<String> {
    let pick = |prefs: &[&str]| -> Vec<String> {
        prefs
            .iter()
            .filter(|m| map_list.iter().any(|x| x == *m))
            .map(|s| (*s).to_string())
            .collect()
    };

    let mut playlist = if map_list.iter().any(|m| m == "e1m1") {
        pick(&["e1m2", "e2m1", "e1m1", "e4m1"])
    } else if map_list.iter().any(|m| m.starts_with("mc_rj3_")) {
        pick(&["mc_rj3_caffeinefreak", "mc_rj3_alexunder", "mc_rj3_grue", "mc_rj3_pulsar"])
    } else if map_list.iter().any(|m| m.starts_with("mc_q30th_")) {
        pick(&["mc_q30th_atom1k", "mc_q30th_thundergoose", "mc_q30th_jcr", "start"])
    } else {
        pick(&["lq_e0m1", "lq_e0m2", "lq_e0m3", "start"])
    };

    if playlist.is_empty() {
        playlist = map_list.to_vec();
    }
    if playlist.is_empty() {
        playlist.push("start".to_string());
    }
    playlist
}

fn wrap_deg(mut d: f32) -> f32 {
    while d > 180.0 { d -= 360.0; }
    while d < -180.0 { d += 360.0; }
    d
}

fn cell_of(p: [f32; 3]) -> (i32, i32) {
    ((p[0] / 96.0).floor() as i32, (p[1] / 96.0).floor() as i32)
}

fn ray_clearance(sim: &QuakeSim, origin: [f32; 3], yaw_deg: f32) -> f32 {
    let (fwd, right, _) = angle_vectors(0.0, yaw_deg, 0.0);
    let mut dist = 16.0;
    let mut z = origin[2];
    while dist <= 220.0 {
        let pt = [origin[0] + fwd.x * dist, origin[1] + fwd.y * dist, z];
        if sim.is_solid(pt) {
            // Allow climbing stairs up to 18 units.
            let step = [pt[0], pt[1], z + 18.0];
            if !sim.is_solid(step) {
                z += 18.0;
            } else {
                return (dist - 16.0).max(0.0);
            }
        } else {
            // Strict cliff guard using true floor probe at centerline and +/-8u shoulders.
            let has_floor = [
                (0.0f32, 0.0f32),
                (right.x * 8.0, right.y * 8.0),
                (-right.x * 8.0, -right.y * 8.0),
            ]
            .iter()
            .all(|&(ox, oy)| sim.floor_z_below(pt[0] + ox, pt[1] + oy, z, 44.0).is_some());
            if !has_floor {
                return (dist - 16.0).max(0.0);
            }
        }
        dist += 16.0;
    }
    220.0
}

fn best_weapon_impulse(sim: &QuakeSim) -> u8 {
    let w = sim.player.weapon;
    let has_ammo = w.ammo_slot().map_or(false, |s| sim.player.ammo[s] >= w.ammo_cost());
    if w != QuakeWeapon::Axe && has_ammo {
        return 0;
    }
    // Prefer strongest owned ranged weapon with ammo: SSG -> SNG -> RL -> NG -> SG.
    let prefs = [
        (3u8, 0usize, 2i32), // Super Shotgun
        (5u8, 1usize, 2i32), // Super Nailgun
        (7u8, 2usize, 1i32), // Rocket Launcher
        (4u8, 1usize, 1i32), // Nailgun
        (2u8, 0usize, 1i32), // Shotgun
    ];
    for (imp, slot, need) in prefs {
        if (sim.player.owned_weapons & (1u16 << imp)) != 0 && sim.player.ammo[slot] >= need {
            return imp;
        }
    }
    0
}

pub struct AttractAgent {
    visited: HashSet<(i32, i32)>,
    last_check_pos: [f32; 3],
    escape_tics: u32,
    escape_dir: f32,
    strafe_dir: f32,
    strafe_timer: u32,
    /// True during the current tic if the agent has clear LOS to an enemy.
    pub engaging_monster: bool,
}

impl Default for AttractAgent {
    fn default() -> Self {
        Self::new()
    }
}

impl AttractAgent {
    pub fn new() -> Self {
        Self {
            visited: HashSet::new(),
            last_check_pos: [0.0; 3],
            escape_tics: 0,
            escape_dir: 1.0,
            strafe_dir: 1.0,
            strafe_timer: 0,
            engaging_monster: false,
        }
    }

    pub fn reset(&mut self) {
        self.visited.clear();
        self.last_check_pos = [0.0; 3];
        self.escape_tics = 0;
        self.escape_dir = 1.0;
        self.strafe_dir = 1.0;
        self.strafe_timer = 0;
        self.engaging_monster = false;
    }

    /// Produce the next real-gameplay AI command for Attract Mode.
    pub fn next_cmd(&mut self, sim: &QuakeSim, demo_tic: u64) -> MoveCmd {
        self.engaging_monster = false;
        let po = sim.player.origin;
        let eye = [po[0], po[1], po[2] + 22.0];
        let yaw = sim.player.yaw_deg;
        let pitch = sim.player.pitch_deg;

        self.visited.insert(cell_of(po));
        let impulse = best_weapon_impulse(sim);

        // Stuck detection every 20 tics.
        if demo_tic == 1 {
            self.last_check_pos = po;
        } else if demo_tic % 20 == 0 {
            let dx = po[0] - self.last_check_pos[0];
            let dy = po[1] - self.last_check_pos[1];
            if (dx * dx + dy * dy).sqrt() < 14.0 {
                self.escape_tics = 24;
                self.escape_dir = -self.escape_dir;
            }
            self.last_check_pos = po;
        }

        // Priority 1: Visible monster in clear line-of-sight within 950 units -> FIGHT!
        // Strongly prefer monsters on a reachable floor over distant balcony enemies.
        let mut best_vis: Option<(f32, f32, [f32; 3])> = None;
        for e in &sim.entities {
            if !e.active || !e.alive || e.kind != EntityKind::Monster {
                continue;
            }
            let mc = [e.origin[0], e.origin[1], e.origin[2] + 4.0];
            let dx = mc[0] - eye[0];
            let dy = mc[1] - eye[1];
            let dz = mc[2] - eye[2];
            let dist = (dx * dx + dy * dy + dz * dz).sqrt();
            if dist <= 950.0 && sim.has_line_of_sight(eye, mc) {
                let floor_bonus = if dz.abs() < 120.0 { -250.0 } else { 0.0 };
                let score = dist + floor_bonus;
                if best_vis.map_or(true, |(bs, _, _)| score < bs) {
                    best_vis = Some((score, dist, mc));
                }
            }
        }

        let swim_btn = if sim.player.in_water { buttons::BT_JUMP } else { 0 };

        if let Some((_, dist, mc)) = best_vis {
            self.engaging_monster = true;
            let dx = mc[0] - eye[0];
            let dy = mc[1] - eye[1];
            let dz = mc[2] - eye[2];
            let hdist = (dx * dx + dy * dy).sqrt().max(1.0);
            let target_yaw = dy.atan2(dx).to_degrees();
            // In Quake angle_vectors, positive pitch looks DOWN (-sp).
            let target_pitch = (-dz).atan2(hdist).to_degrees().clamp(-60.0, 60.0);
            let yaw_err = wrap_deg(target_yaw - yaw);
            let pitch_err = target_pitch - pitch;

            let yaw_delta = yaw_err.clamp(-6.5, 6.5);
            let pitch_delta = pitch_err.clamp(-4.0, 4.0);

            self.strafe_timer += 1;
            let side_yaw = yaw - self.strafe_dir * 90.0;
            let opp_yaw = yaw + self.strafe_dir * 90.0;
            let side_clr = ray_clearance(sim, po, side_yaw);
            let opp_clr = ray_clearance(sim, po, opp_yaw);
            if self.strafe_timer >= 48 || side_clr < 64.0 {
                self.strafe_dir = -self.strafe_dir;
                self.strafe_timer = 0;
            }
            let right = if side_clr < 64.0 && opp_clr < 64.0 {
                0.0
            } else if side_clr < 64.0 {
                -self.strafe_dir * 0.65
            } else {
                self.strafe_dir * 0.65
            };
            let is_axe = sim.player.weapon == QuakeWeapon::Axe;
            let fwd_clr = ray_clearance(sim, po, yaw);
            let back_clr = ray_clearance(sim, po, yaw + 180.0);
            let forward = if is_axe {
                if dist > 56.0 && fwd_clr >= 40.0 { 1.0 } else { 0.0 }
            } else if dist > 260.0 && fwd_clr >= 48.0 {
                0.75
            } else if dist < 130.0 && back_clr >= 48.0 {
                -0.35
            } else if fwd_clr >= 48.0 {
                0.15
            } else {
                0.0
            };
            let fire = if is_axe {
                dist <= 68.0 && yaw_err.abs() < 16.0
            } else {
                yaw_err.abs() < 5.5 && pitch_err.abs() < 8.0
            };

            return MoveCmd {
                forward,
                right,
                yaw_delta,
                pitch_delta,
                buttons: (if fire { buttons::BT_ATTACK } else { 0 }) | swim_btn,
                impulse,
            };
        }

        // Escape maneuver if stuck against geometry.
        if self.escape_tics > 0 {
            self.escape_tics -= 1;
            let fwd_clr = ray_clearance(sim, po, yaw);
            let side_clr = ray_clearance(sim, po, yaw - self.escape_dir * 90.0);
            let forward = if fwd_clr >= 64.0 { 0.55 } else { -0.35 };
            let right = if side_clr >= 64.0 { self.escape_dir * 0.6 } else { 0.0 };
            let jump = if fwd_clr >= 64.0 && self.escape_tics == 20 { buttons::BT_JUMP } else { 0 };
            return MoveCmd {
                forward,
                right,
                yaw_delta: self.escape_dir * 4.5,
                pitch_delta: (-pitch * 0.15).clamp(-2.0, 2.0),
                buttons: jump | swim_btn,
                impulse,
            };
        }

        // Priority 2: Hunt nearest alive monster (same floor strongly preferred) or needed pickup.
        let need_pickup = sim.player.health < 65 || sim.player.ammo[0] < 6;
        let mut goal: Option<[f32; 3]> = None;
        let mut best_score = f32::INFINITY;
        for e in &sim.entities {
            if !e.active || !e.alive {
                continue;
            }
            let want = match e.kind {
                EntityKind::Monster => true,
                EntityKind::Pickup if need_pickup => {
                    e.classname == "item_health" || e.classname == "item_shells"
                }
                _ => false,
            };
            if !want {
                continue;
            }
            let dx = e.origin[0] - po[0];
            let dy = e.origin[1] - po[1];
            let dz = (e.origin[2] - po[2]).abs();
            let dist = (dx * dx + dy * dy + dz * dz).sqrt();
            // Strongly prefer monsters on the same floor so agent pushes down the bridge/level.
            let floor_penalty = if dz < 64.0 {
                0.0
            } else if dz < 160.0 {
                900.0
            } else {
                4000.0
            };
            let pickup_bonus = if e.kind == EntityKind::Pickup { -300.0 } else { 0.0 };
            let score = dist + floor_penalty + pickup_bonus;
            if score < best_score {
                best_score = score;
                goal = Some(e.origin);
            }
        }

        let target_yaw = goal.map(|g| (g[1] - po[1]).atan2(g[0] - po[0]).to_degrees()).unwrap_or(yaw);

        // 7-ray obstacle + cliff + target + exploration steering fan.
        let offsets = [0.0f32, 20.0, -20.0, 45.0, -45.0, 75.0, -75.0];
        let mut best_ray_yaw = yaw;
        let mut best_ray_score = f32::NEG_INFINITY;
        for off in offsets {
            let cyaw = yaw + off;
            let clr = ray_clearance(sim, po, cyaw);
            let align = wrap_deg(target_yaw - cyaw).abs();
            let target_align = 1.0 - (align / 180.0);
            let (rf, _, _) = angle_vectors(0.0, cyaw, 0.0);
            let probe_cell = cell_of([po[0] + rf.x * 110.0, po[1] + rf.y * 110.0, po[2]]);
            let novelty = if self.visited.contains(&probe_cell) { -0.35 } else { 0.35 };
            let ray_score = (clr / 220.0) * 1.4 + target_align * 1.1 + novelty;
            if ray_score > best_ray_score {
                best_ray_score = ray_score;
                best_ray_yaw = cyaw;
            }
        }

        let fwd_clr = ray_clearance(sim, po, yaw);
        let turn_err = wrap_deg(best_ray_yaw - yaw);
        let (forward, yaw_delta) = if fwd_clr < 48.0 {
            (-0.35, turn_err.clamp(-8.0, 8.0))
        } else if fwd_clr < 96.0 || turn_err.abs() > 35.0 {
            (0.35, turn_err.clamp(-6.0, 6.0))
        } else {
            (0.95, turn_err.clamp(-4.5, 4.5))
        };
        let pitch_delta = (-pitch * 0.12).clamp(-2.5, 2.5);
        MoveCmd {
            forward,
            right: 0.0,
            yaw_delta,
            pitch_delta,
            buttons: swim_btn,
            impulse,
        }
    }
}
