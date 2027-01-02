//! Level-optimal, minimum-move tactical AI agent for Attract Mode.
//!
//! Builds a medial-axis weighted 3D navigation graph per level (`LevelNav`) using real
//! `QuakeSim` hull collision, water-to-shoreline climbs, vertical drop chutes, hazard
//! avoidance, doors, buttons, and teleporters. Routes are planned via multi-target
//! Dijkstra with 2-step flow-continuation scoring and collapsed via Theta*-style greedy
//! visibility pruning (`simplify_path`) into the fewest possible corner-to-corner
//! waypoints. Local navigation uses world-to-local strafe-steering (`forward`/`right`
//! projection) with instant 6-tic micro-stall corner sliding and 18-tic instant replan.

use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, HashSet, VecDeque};

use lq_core::angle_vectors;
use lq_sim::{buttons, EntityKind, MoveCmd, QuakeSim, QuakeWeapon};

/// Duration per demo map in Attract Mode (~30 seconds at 72 Hz).
pub const ATTRACT_MAP_DURATION_TICS: u64 = 2160;

const NAV_GRID: f32 = 48.0;
const NAV_Z_STEP: f32 = 48.0;
const NAV_MAX_NODES: usize = 3200;
const NAV_MAX_DROP: f32 = 128.0;
const NAV_SHAFT_DROP: f32 = 768.0;
const REPLAN_REFRESH_TICS: u64 = 72;
const MICRO_SLIDE_TICS: u32 = 5;
const INSTANT_REPLAN_TICS: u32 = 12;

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
    while d > 180.0 {
        d -= 360.0;
    }
    while d < -180.0 {
        d += 360.0;
    }
    d
}

fn dist2d(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

fn dist3d(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

fn nav_key(x: i32, y: i32, z: f32) -> (i32, i32, i32) {
    (x, y, (z / NAV_Z_STEP).round() as i32)
}

fn cell_world(ix: i32, iy: i32) -> (f32, f32) {
    (ix as f32 * NAV_GRID, iy as f32 * NAV_GRID)
}

fn snap_idx(v: f32) -> i32 {
    (v / NAV_GRID).round() as i32
}

/// Confirm an entire vertical column is open air/water before allowing a shaft-drop edge.
fn column_clear(sim: &QuakeSim, x: f32, y: f32, top_z: f32, bot_z: f32) -> bool {
    let mut z = top_z;
    while z > bot_z + 12.0 {
        if !sim.is_passable_for_nav([x, y, z]) {
            return false;
        }
        z -= 20.0;
    }
    true
}

/// Medial-axis wall-clearance penalty so Dijkstra hugs the center of corridors & doorways.
fn clearance_penalty(sim: &QuakeSim, p: [f32; 3]) -> f32 {
    let card = [(1.0f32, 0.0f32), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)];
    let open_24 = card
        .iter()
        .all(|&(dx, dy)| sim.is_passable_for_nav([p[0] + dx * 24.0, p[1] + dy * 24.0, p[2]]));
    if !open_24 {
        return 48.0;
    }
    let open_40 = card
        .iter()
        .all(|&(dx, dy)| sim.is_passable_for_nav([p[0] + dx * 40.0, p[1] + dy * 40.0, p[2]]));
    if open_40 {
        0.0
    } else {
        16.0
    }
}

#[derive(Clone, Debug)]
struct NavNode {
    pos: [f32; 3],
    penalty: f32,
    edges: Vec<(usize, f32)>,
}

struct LevelNav {
    map_name: String,
    nodes: Vec<NavNode>,
    grid_map: HashMap<(i32, i32, i32), usize>,
}

#[derive(Clone, Copy)]
struct HeapItem {
    cost: f32,
    node: usize,
}

impl PartialEq for HeapItem {
    fn eq(&self, other: &Self) -> bool {
        self.cost.to_bits() == other.cost.to_bits() && self.node == other.node
    }
}

impl Eq for HeapItem {}

impl Ord for HeapItem {
    fn cmp(&self, other: &Self) -> Ordering {
        other.cost.total_cmp(&self.cost)
    }
}

impl PartialOrd for HeapItem {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl LevelNav {
    fn build(sim: &QuakeSim) -> Self {
        let mut nodes: Vec<NavNode> = Vec::with_capacity(512);
        let mut grid_map: HashMap<(i32, i32, i32), usize> = HashMap::with_capacity(512);
        let mut queue: VecDeque<(usize, i32, i32)> = VecDeque::new();

        let p0 = sim.player.origin;
        let sx = snap_idx(p0[0]);
        let sy = snap_idx(p0[1]);
        let start_pos = [
            p0[0],
            p0[1],
            sim.nav_floor_z(p0[0], p0[1], p0[2], 640.0).unwrap_or(p0[2]),
        ];
        let sk = nav_key(sx, sy, start_pos[2]);
        grid_map.insert(sk, 0);
        nodes.push(NavNode {
            pos: start_pos,
            penalty: clearance_penalty(sim, start_pos),
            edges: Vec::new(),
        });
        queue.push_back((0, sx, sy));

        let tele_links = sim.teleport_links();
        let dirs: [(i32, i32); 8] = [
            (1, 0),
            (-1, 0),
            (0, 1),
            (0, -1),
            (1, 1),
            (1, -1),
            (-1, 1),
            (-1, -1),
        ];

        while let Some((cur_idx, ix, iy)) = queue.pop_front() {
            let cur_pos = nodes[cur_idx].pos;
            let cur_in_water = sim.point_contents(cur_pos) == -3;

            for (dx, dy) in dirs {
                let nx = ix + dx;
                let ny = iy + dy;
                let (wx, wy) = cell_world(nx, ny);
                let mut is_shaft_drop = false;
                let max_climb = if cur_in_water { 56.0 } else { 28.0 };

                let nz = if cur_in_water {
                    if let Some(z) = sim.nav_floor_z(wx, wy, cur_pos[2] + 36.0, NAV_MAX_DROP + 36.0) {
                        if z < cur_pos[2] - 24.0 && !column_clear(sim, wx, wy, cur_pos[2], z) {
                            continue;
                        }
                        z
                    } else if let Some(z) = sim.nav_floor_z(wx, wy, cur_pos[2], NAV_MAX_DROP) {
                        if z < cur_pos[2] - 24.0 && !column_clear(sim, wx, wy, cur_pos[2], z) {
                            continue;
                        }
                        z
                    } else {
                        continue;
                    }
                } else if let Some(z) = sim.nav_floor_z(wx, wy, cur_pos[2], NAV_MAX_DROP) {
                    if z < cur_pos[2] - 24.0 && !column_clear(sim, wx, wy, cur_pos[2], z) {
                        continue;
                    }
                    z
                } else if sim.is_passable_for_nav([wx, wy, cur_pos[2]]) {
                    // Support vertical drop chutes (e.g. e4m1, lq_e0m1) landing safely below.
                    let Some(sz) = sim.nav_floor_z(wx, wy, cur_pos[2], NAV_SHAFT_DROP) else {
                        continue;
                    };
                    if !column_clear(sim, wx, wy, cur_pos[2], sz) {
                        continue;
                    }
                    let lands_in_water = sim.point_contents([wx, wy, sz]) == -3;
                    if !lands_in_water && cur_pos[2] - sz > 280.0 {
                        continue;
                    }
                    is_shaft_drop = true;
                    sz
                } else {
                    continue;
                };
                if nz - cur_pos[2] > max_climb {
                    continue;
                }
                let npos = [wx, wy, nz];
                if sim.is_hazardous(npos) {
                    continue;
                }
                let mid = [
                    (cur_pos[0] + npos[0]) * 0.5,
                    (cur_pos[1] + npos[1]) * 0.5,
                    cur_pos[2].max(npos[2]) + 4.0,
                ];
                let mid_ok = sim.is_passable_for_nav(mid)
                    || (is_shaft_drop && sim.is_passable_for_nav([mid[0], mid[1], cur_pos[2]]));
                if !mid_ok {
                    continue;
                }
                // Guard diagonal edges against corner clipping.
                if dx != 0 && dy != 0 {
                    let (c1x, c1y) = cell_world(ix + dx, iy);
                    let (c2x, c2y) = cell_world(ix, iy + dy);
                    let cz = cur_pos[2].max(nz) + 4.0;
                    if !sim.is_passable_for_nav([c1x, c1y, cz])
                        || !sim.is_passable_for_nav([c2x, c2y, cz])
                    {
                        continue;
                    }
                }

                let nk = nav_key(nx, ny, nz);
                let nb_idx = if let Some(&existing) = grid_map.get(&nk) {
                    existing
                } else {
                    if nodes.len() >= NAV_MAX_NODES {
                        continue;
                    }
                    let id = nodes.len();
                    grid_map.insert(nk, id);
                    nodes.push(NavNode {
                        pos: npos,
                        penalty: clearance_penalty(sim, npos),
                        edges: Vec::new(),
                    });
                    queue.push_back((id, nx, ny));
                    id
                };

                let base_d = dist3d(cur_pos, nodes[nb_idx].pos);
                let in_water = sim.point_contents(npos) == -3;
                let mut w = if in_water { base_d * 1.45 } else { base_d };
                w += nodes[nb_idx].penalty;
                let drop = cur_pos[2] - npos[2];
                if is_shaft_drop {
                    w += 60.0;
                } else if drop > 24.0 {
                    w += 25.0;
                }
                if !nodes[cur_idx].edges.iter().any(|&(e, _)| e == nb_idx) {
                    nodes[cur_idx].edges.push((nb_idx, w));
                }
            }

            // Connect teleporters whose trigger volume is near `cur_pos` and flood-fill destination.
            for (trig_center, dest) in &tele_links {
                if dist2d(cur_pos, *trig_center) <= 72.0 && (cur_pos[2] - trig_center[2]).abs() <= 72.0 {
                    let tx = snap_idx(dest[0]);
                    let ty = snap_idx(dest[1]);
                    let tz = sim.nav_floor_z(dest[0], dest[1], dest[2], 64.0).unwrap_or(dest[2]);
                    let tk = nav_key(tx, ty, tz);
                    let d_idx = if let Some(&existing) = grid_map.get(&tk) {
                        existing
                    } else {
                        if nodes.len() >= NAV_MAX_NODES {
                            continue;
                        }
                        let id = nodes.len();
                        let dpos = [dest[0], dest[1], tz];
                        grid_map.insert(tk, id);
                        nodes.push(NavNode {
                            pos: dpos,
                            penalty: clearance_penalty(sim, dpos),
                            edges: Vec::new(),
                        });
                        queue.push_back((id, tx, ty));
                        id
                    };
                    if !nodes[cur_idx].edges.iter().any(|&(e, _)| e == d_idx) {
                        nodes[cur_idx].edges.push((d_idx, 12.0));
                    }
                }
            }
        }

        Self {
            map_name: sim.map.name.clone(),
            nodes,
            grid_map,
        }
    }

    fn nearest_node(&self, p: [f32; 3], max_xy: f32, max_z: f32) -> Option<usize> {
        let ix0 = snap_idx(p[0]);
        let iy0 = snap_idx(p[1]);
        let iz0 = (p[2] / NAV_Z_STEP).round() as i32;
        let mut best: Option<(f32, usize)> = None;
        for dx in -2..=2 {
            for dy in -2..=2 {
                for dz in -1..=1 {
                    if let Some(&idx) = self.grid_map.get(&(ix0 + dx, iy0 + dy, iz0 + dz)) {
                        let np = self.nodes[idx].pos;
                        let h = dist2d(p, np);
                        let v = (p[2] - np[2]).abs();
                        if h <= max_xy && v <= max_z {
                            let s = h + v * 1.4;
                            if best.map_or(true, |(bs, _)| s < bs) {
                                best = Some((s, idx));
                            }
                        }
                    }
                }
            }
        }
        if best.is_some() {
            return best.map(|(_, i)| i);
        }
        for (i, n) in self.nodes.iter().enumerate() {
            let h = dist2d(p, n.pos);
            let v = (p[2] - n.pos[2]).abs();
            if h <= max_xy && v <= max_z {
                let s = h + v * 1.4;
                if best.map_or(true, |(bs, _)| s < bs) {
                    best = Some((s, i));
                }
            }
        }
        best.map(|(_, i)| i)
    }

    fn dijkstra(&self, start: usize, penalties: &HashMap<usize, f32>) -> (Vec<f32>, Vec<Option<usize>>) {
        let n = self.nodes.len();
        let mut dist = vec![f32::INFINITY; n];
        let mut prev = vec![None; n];
        let mut heap = BinaryHeap::new();
        dist[start] = 0.0;
        heap.push(HeapItem {
            cost: 0.0,
            node: start,
        });
        while let Some(HeapItem { cost, node }) = heap.pop() {
            if cost > dist[node] {
                continue;
            }
            for &(nb, w) in &self.nodes[node].edges {
                let pen = penalties.get(&nb).copied().unwrap_or(0.0);
                let nc = cost + w + pen;
                if nc < dist[nb] {
                    dist[nb] = nc;
                    prev[nb] = Some(node);
                    heap.push(HeapItem { cost: nc, node: nb });
                }
            }
        }
        (dist, prev)
    }

    fn reconstruct_path(&self, prev: &[Option<usize>], start: usize, goal: usize) -> Vec<usize> {
        let mut path = Vec::new();
        let mut cur = Some(goal);
        let mut guard = 0usize;
        while let Some(u) = cur {
            path.push(u);
            if u == start || guard > self.nodes.len() {
                break;
            }
            cur = prev[u];
            guard += 1;
        }
        path.reverse();
        if path.len() > 1 && path[0] == start {
            path.remove(0);
        }
        path
    }
}

/// Wide-clearance straight-line shortcut check used by Theta*-style `simplify_path`.
fn line_clear_for_shortcut(sim: &QuakeSim, a: [f32; 3], b: [f32; 3]) -> bool {
    // Never shortcut across an intentional vertical shaft drop or steep climb.
    if (b[2] - a[2]) < -48.0 || (b[2] - a[2]) > 64.0 {
        return false;
    }
    let d = dist2d(a, b);
    if d < 1.0 {
        return true;
    }
    if d > 720.0 {
        return false;
    }
    let steps = (d / 12.0).ceil().max(1.0) as usize;
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    // `is_solid` already includes a ±14u hull envelope, so ±10u shoulders give ~48u total width.
    let (rx, ry) = (-dy / d * 10.0, dx / d * 10.0);
    let mut prev_z = a[2];
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        let x = a[0] + dx * t;
        let y = a[1] + dy * t;
        let z = a[2] + (b[2] - a[2]) * t;
        let p = [x, y, z];
        if sim.is_solid(p)
            || sim.is_hazardous(p)
            || !sim.is_passable_for_nav([x + rx, y + ry, z])
            || !sim.is_passable_for_nav([x - rx, y - ry, z])
        {
            return false;
        }
        // Floor continuity check (reject gaps/chasms unless inside swimmable water).
        let in_water = sim.point_contents([x, y, z]) == -3
            || sim.point_contents([x, y, z - 24.0]) == -3;
        if !in_water {
            let Some(fz) = sim.floor_z_below(x, y, z + 20.0, 56.0) else {
                return false;
            };
            if (fz - prev_z).abs() > 24.0 && i > 1 {
                return false;
            }
            prev_z = fz;
        } else {
            prev_z = z;
        }
    }
    true
}

/// Collapse a raw Dijkstra node list into the fewest possible straight-line corner-to-corner
/// waypoints (Theta*-style greedy backward visibility pruning), while preserving intentional
/// shaft drops and teleporter jumps.
fn simplify_path(sim: &QuakeSim, nav: &LevelNav, start_pos: [f32; 3], raw_path: &[usize]) -> Vec<[f32; 3]> {
    if raw_path.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(raw_path.len().min(12));
    let mut anchor_pos = start_pos;
    let mut cursor = 0usize;

    while cursor < raw_path.len() {
        let cur_wp = nav.nodes[raw_path[cursor]].pos;
        // Preserve teleporter jumps and intentional shaft drops explicitly.
        if cur_wp[2] - anchor_pos[2] < -48.0 || dist2d(anchor_pos, cur_wp) > 96.0 {
            out.push(cur_wp);
            anchor_pos = cur_wp;
            cursor += 1;
            continue;
        }
        let mut furthest = cursor;
        for j in (cursor + 1..raw_path.len()).rev() {
            let cand = nav.nodes[raw_path[j]].pos;
            // Don't skip over an intermediate teleporter or shaft drop.
            let has_jump = (cursor..=j).any(|k| {
                let kp = nav.nodes[raw_path[k]].pos;
                let prev_p = if k == cursor { anchor_pos } else { nav.nodes[raw_path[k - 1]].pos };
                kp[2] - prev_p[2] < -48.0 || dist2d(prev_p, kp) > 96.0
            });
            if has_jump {
                continue;
            }
            if line_clear_for_shortcut(sim, anchor_pos, cand) {
                furthest = j;
                break;
            }
        }
        let chosen = nav.nodes[raw_path[furthest]].pos;
        out.push(chosen);
        anchor_pos = chosen;
        cursor = furthest + 1;
    }
    out
}

fn weapon_bit(imp: u8) -> u16 {
    1u16 << imp
}

fn weapon_has_ammo(sim: &QuakeSim, imp: u8) -> bool {
    let w = QuakeWeapon::ALL[(imp - 1) as usize];
    if w == QuakeWeapon::Axe {
        return true;
    }
    w.ammo_slot()
        .map_or(false, |s| sim.player.ammo[s] >= w.ammo_cost())
}

/// Range-optimal weapon selector that avoids self-damage at close quarters.
fn optimal_weapon_impulse(sim: &QuakeSim, dist: f32) -> u8 {
    let prefs: &[u8] = if dist < 240.0 {
        &[3, 5, 8, 4, 2, 1]
    } else if dist < 520.0 {
        &[7, 5, 3, 8, 4, 2, 1]
    } else {
        &[7, 5, 4, 8, 2, 3, 1]
    };

    for &imp in prefs {
        if (sim.player.owned_weapons & weapon_bit(imp)) != 0 && weapon_has_ammo(sim, imp) {
            let current = sim.player.weapon as u8;
            return if imp == current { 0 } else { imp };
        }
    }
    0
}

fn fallback_weapon_impulse(sim: &QuakeSim) -> u8 {
    optimal_weapon_impulse(sim, 300.0)
}

fn ray_clearance(sim: &QuakeSim, origin: [f32; 3], yaw_deg: f32) -> f32 {
    let (fwd, right, _) = angle_vectors(0.0, yaw_deg, 0.0);
    let mut dist = 16.0;
    let mut z = origin[2];
    let in_water = sim.point_contents(origin) == -3;
    while dist <= 200.0 {
        let pt = [origin[0] + fwd.x * dist, origin[1] + fwd.y * dist, z];
        if sim.is_hazardous(pt) {
            return (dist - 16.0).max(0.0);
        }
        if sim.is_solid(pt) {
            let step = [pt[0], pt[1], z + 18.0];
            if !sim.is_solid(step) {
                z += 18.0;
            } else {
                return (dist - 16.0).max(0.0);
            }
        } else if !in_water {
            let has_floor = [
                (0.0f32, 0.0f32),
                (right.x * 8.0, right.y * 8.0),
                (-right.x * 8.0, -right.y * 8.0),
            ]
            .iter()
            .all(|&(ox, oy)| {
                let p = [pt[0] + ox, pt[1] + oy, z];
                sim.floor_z_below(p[0], p[1], z, 52.0).is_some()
                    || sim.point_contents([p[0], p[1], z - 24.0]) == -3
            });
            if !has_floor {
                return (dist - 16.0).max(0.0);
            }
        }
        dist += 16.0;
    }
    200.0
}

fn unowned_weapon_impulse(classname: &str) -> Option<u8> {
    match classname {
        "weapon_supershotgun" => Some(3),
        "weapon_nailgun" => Some(4),
        "weapon_supernailgun" => Some(5),
        "weapon_grenadelauncher" => Some(6),
        "weapon_rocketlauncher" => Some(7),
        "weapon_lightning" => Some(8),
        _ => None,
    }
}

pub struct AttractAgent {
    nav: Option<LevelNav>,
    waypoints: Vec<[f32; 3]>,
    waypoint_nodes: Vec<usize>,
    current_goal: Option<usize>,
    visited_nodes: HashSet<usize>,
    node_penalties: HashMap<usize, f32>,
    goal_blacklist: HashMap<usize, u64>,
    mob_blacklist: HashMap<u32, u64>,
    last_kills: u32,
    stuck_engage_tics: u32,
    stall_tics: u32,
    consecutive_stalls: u32,
    empty_plan_cooldown: u64,
    slide_dir: f32,
    last_plan_tic: u64,
    last_nav_build_tic: u64,
    last_check_pos: [f32; 3],
    strafe_dir: f32,
    strafe_timer: u32,
    /// True during the current tic if the agent has clear LOS to an enemy.
    pub engaging_monster: bool,
    /// Diagnostic metrics for route efficiency tests.
    pub nav_tics: u32,
    pub stall_tics_total: u32,
    pub replans: u32,
    pub total_waypoints: usize,
}

impl Default for AttractAgent {
    fn default() -> Self {
        Self::new()
    }
}

impl AttractAgent {
    pub fn new() -> Self {
        Self {
            nav: None,
            waypoints: Vec::new(),
            waypoint_nodes: Vec::new(),
            current_goal: None,
            visited_nodes: HashSet::new(),
            node_penalties: HashMap::new(),
            goal_blacklist: HashMap::new(),
            mob_blacklist: HashMap::new(),
            last_kills: 0,
            stuck_engage_tics: 0,
            stall_tics: 0,
            consecutive_stalls: 0,
            empty_plan_cooldown: 0,
            slide_dir: 1.0,
            last_plan_tic: 0,
            last_nav_build_tic: 0,
            last_check_pos: [0.0; 3],
            strafe_dir: 1.0,
            strafe_timer: 0,
            engaging_monster: false,
            nav_tics: 0,
            stall_tics_total: 0,
            replans: 0,
            total_waypoints: 0,
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    fn ensure_nav(&mut self, sim: &QuakeSim, demo_tic: u64) {
        let map_changed = self
            .nav
            .as_ref()
            .map_or(true, |n| n.map_name != sim.map.name);
        let lost_from_nav = !map_changed
            && demo_tic.saturating_sub(self.last_nav_build_tic) >= 90
            && self
                .nav
                .as_ref()
                .map_or(true, |n| n.nearest_node(sim.player.origin, 180.0, 96.0).is_none());
        if map_changed || lost_from_nav {
            self.waypoints.clear();
            self.waypoint_nodes.clear();
            self.current_goal = None;
            self.visited_nodes.clear();
            self.node_penalties.clear();
            self.goal_blacklist.clear();
            self.last_plan_tic = 0;
            self.last_nav_build_tic = demo_tic;
            self.stall_tics = 0;
            self.nav = Some(LevelNav::build(sim));
        }
    }

    fn plan_route(&mut self, sim: &QuakeSim, demo_tic: u64) {
        self.last_plan_tic = demo_tic;
        self.replans += 1;
        let Some(nav) = self.nav.as_ref() else {
            return;
        };
        let po = sim.player.origin;
        let Some(start) = nav.nearest_node(po, 180.0, 96.0) else {
            self.waypoints.clear();
            self.waypoint_nodes.clear();
            self.current_goal = None;
            return;
        };
        self.goal_blacklist.retain(|_, &mut until| until > demo_tic);
        self.mob_blacklist.retain(|_, &mut until| until > demo_tic);
        let (dists, prev) = nav.dijkstra(start, &self.node_penalties);

        let monsters: Vec<(u32, [f32; 3])> = sim
            .entities
            .iter()
            .filter(|e| {
                e.active
                    && e.alive
                    && e.kind == EntityKind::Monster
                    && !self.mob_blacklist.contains_key(&e.id)
            })
            .map(|e| (e.id, e.origin))
            .collect();

        let mut best_goal: Option<(f32, usize)> = None;
        let mut found_monster = false;
        let update_goal = |best: &mut Option<(f32, usize)>, bl: &HashMap<usize, u64>, score: f32, node: usize| {
            if dists[node].is_finite()
                && !bl.contains_key(&node)
                && node != start
                && best.map_or(true, |(bs, _)| score < bs)
            {
                *best = Some((score, node));
            }
        };

        // 1) Reachable alive monsters with 2-step flow-continuation bonus (zero-backtrack chaining).
        for (mi, &(_, mpos)) in monsters.iter().enumerate() {
            let mut mnode = nav.nearest_node(mpos, 180.0, 96.0);
            if let Some(mn) = mnode {
                let np = nav.nodes[mn].pos;
                let eye = [np[0], np[1], np[2] + 22.0];
                let mtgt = [mpos[0], mpos[1], mpos[2] + 4.0];
                if !sim.has_line_of_sight(eye, mtgt) {
                    if let Some(&(alt, _)) = nav.nodes[mn].edges.iter().find(|&&(e, _)| {
                        let ae = [nav.nodes[e].pos[0], nav.nodes[e].pos[1], nav.nodes[e].pos[2] + 22.0];
                        sim.has_line_of_sight(ae, mtgt)
                    }) {
                        mnode = Some(alt);
                    } else if dist2d(np, mpos) > 120.0 {
                        mnode = None;
                    }
                }
            }
            if let Some(node) = mnode {
                let d = dists[node];
                if d.is_finite() && !self.goal_blacklist.contains_key(&node) {
                    found_monster = true;
                    let mut nearby = 0i32;
                    let mut downstream = 0i32;
                    for (mj, &(_, other)) in monsters.iter().enumerate() {
                        if mi == mj {
                            continue;
                        }
                        let dm = dist3d(mpos, other);
                        if dm <= 280.0 {
                            nearby += 1;
                        } else if dm <= 620.0 {
                            downstream += 1;
                        }
                    }
                    let cluster_bonus = (nearby.min(5) as f32) * 95.0;
                    // 2-step lookahead: favor encounters that lead straight into the next fight.
                    let flow_bonus = (downstream.min(4) as f32) * 45.0;
                    update_goal(
                        &mut best_goal,
                        &self.goal_blacklist,
                        d - cluster_bonus - flow_bonus,
                        node,
                    );
                }
            }
        }

        // 2) High-value weapon upgrades and tactical survival pickups (strictly LOS-verified).
        let need_hp = sim.player.health < 75;
        let urgent_hp = sim.player.health < 45;
        let need_armor = sim.player.armor < 25;
        let need_shells = sim.player.ammo[0] < 10;
        let need_nails = sim.player.ammo[1] < 16;

        for e in &sim.entities {
            if !e.active || !e.alive || e.kind != EntityKind::Pickup {
                continue;
            }
            let Some(node) = nav.nearest_node(e.origin, 64.0, 48.0) else {
                continue;
            };
            let np = nav.nodes[node].pos;
            if dist2d(np, e.origin) > 64.0 || (np[2] - e.origin[2]).abs() > 48.0 {
                continue;
            }
            if !sim.has_line_of_sight(
                [np[0], np[1], np[2] + 16.0],
                [e.origin[0], e.origin[1], e.origin[2] + 12.0],
            ) {
                continue;
            }
            let d = dists[node];
            if !d.is_finite() {
                continue;
            }
            if let Some(imp) = unowned_weapon_impulse(&e.classname) {
                if (sim.player.owned_weapons & weapon_bit(imp)) == 0 && d <= 1000.0 {
                    update_goal(&mut best_goal, &self.goal_blacklist, d * 0.45 - 240.0, node);
                }
            } else if e.classname == "item_health" && need_hp {
                let bonus = if urgent_hp { 480.0 } else { 280.0 };
                update_goal(&mut best_goal, &self.goal_blacklist, d * 0.5 - bonus, node);
            } else if e.classname.starts_with("item_armor") && need_armor && d <= 600.0 {
                update_goal(&mut best_goal, &self.goal_blacklist, d * 0.65 - 150.0, node);
            } else if (e.classname == "item_shells" && need_shells)
                || (e.classname == "item_spikes" && need_nails)
            {
                if d <= 650.0 {
                    update_goal(&mut best_goal, &self.goal_blacklist, d * 0.55 - 200.0, node);
                }
            }
        }

        // 3) Unpressed buttons / triggers when no monster is currently reachable.
        if !found_monster {
            for (bpos, _) in sim.button_targets() {
                if let Some(node) = nav.nearest_node(bpos, 96.0, 64.0) {
                    let np = nav.nodes[node].pos;
                    if dist2d(np, bpos) <= 96.0 {
                        let d = dists[node];
                        if d.is_finite() {
                            update_goal(&mut best_goal, &self.goal_blacklist, d * 0.7 - 120.0, node);
                        }
                    }
                }
            }
        }

        // 4) Unvisited frontier fallback when the current region has no reachable target.
        if best_goal.is_none() {
            for (idx, &d) in dists.iter().enumerate() {
                if d.is_finite() && idx != start && !self.visited_nodes.contains(&idx) {
                    update_goal(&mut best_goal, &self.goal_blacklist, d, idx);
                }
            }
        }
        // 5) If blacklist temporarily hid every reachable option, clear it and pick nearest unvisited/far node.
        if best_goal.is_none() && !self.goal_blacklist.is_empty() {
            self.goal_blacklist.clear();
            for (idx, &d) in dists.iter().enumerate() {
                if d.is_finite() && idx != start && !self.visited_nodes.contains(&idx) {
                    update_goal(&mut best_goal, &self.goal_blacklist, d, idx);
                }
            }
        }

        if let Some((_, goal_node)) = best_goal {
            let raw_path = nav.reconstruct_path(&prev, start, goal_node);
            let simplified = simplify_path(sim, nav, po, &raw_path);
            let wp_nodes: Vec<usize> = simplified
                .iter()
                .filter_map(|&p| nav.nearest_node(p, 64.0, 64.0))
                .collect();
            self.total_waypoints += simplified.len();
            self.waypoints = simplified;
            self.waypoint_nodes = wp_nodes;
            self.current_goal = Some(goal_node);
            self.empty_plan_cooldown = 0;
        } else {
            self.waypoints.clear();
            self.waypoint_nodes.clear();
            self.current_goal = None;
            self.empty_plan_cooldown = demo_tic + 24;
        }
    }

    fn incoming_projectile_dodge(&self, sim: &QuakeSim, po: [f32; 3], yaw: f32) -> Option<f32> {
        let (_, right, _) = angle_vectors(0.0, yaw, 0.0);
        for e in &sim.entities {
            if !e.active || !e.alive || e.kind != EntityKind::Projectile || e.is_player_proj {
                continue;
            }
            let to_p = [po[0] - e.origin[0], po[1] - e.origin[1]];
            let dist = (to_p[0] * to_p[0] + to_p[1] * to_p[1]).sqrt();
            if dist > 320.0 || dist < 1.0 {
                continue;
            }
            let vlen = (e.velocity[0] * e.velocity[0] + e.velocity[1] * e.velocity[1]).sqrt();
            if vlen < 10.0 {
                continue;
            }
            let approach = (e.velocity[0] * to_p[0] + e.velocity[1] * to_p[1]) / (vlen * dist);
            if approach < 0.72 {
                continue;
            }
            let proj_side = (e.origin[0] - po[0]) * right.x + (e.origin[1] - po[1]) * right.y;
            let dodge_dir = if proj_side >= 0.0 { -1.0 } else { 1.0 };
            let dodge_yaw = yaw - dodge_dir * 90.0;
            if ray_clearance(sim, po, dodge_yaw) >= 56.0 {
                return Some(dodge_dir);
            }
            let alt_yaw = yaw + dodge_dir * 90.0;
            if ray_clearance(sim, po, alt_yaw) >= 56.0 {
                return Some(-dodge_dir);
            }
        }
        None
    }

    /// Produce the next real-gameplay AI command for Attract Mode.
    pub fn next_cmd(&mut self, sim: &QuakeSim, demo_tic: u64) -> MoveCmd {
        self.engaging_monster = false;
        self.ensure_nav(sim, demo_tic);

        let po = sim.player.origin;
        let eye = [po[0], po[1], po[2] + 22.0];
        let yaw = sim.player.yaw_deg;
        let pitch = sim.player.pitch_deg;

        if let Some(nav) = self.nav.as_ref() {
            if let Some(cur_node) = nav.nearest_node(po, 64.0, 64.0) {
                self.visited_nodes.insert(cur_node);
            }
        }

        // Replan immediately if a kill just completed so we chain seamlessly to the next fight.
        let got_kill = sim.kills > self.last_kills;
        if got_kill {
            self.last_kills = sim.kills;
            self.stuck_engage_tics = 0;
            self.waypoints.clear();
            self.waypoint_nodes.clear();
        }

        self.mob_blacklist.retain(|_, &mut until| until > demo_tic);

        // Priority 1: Visible alive monster within 950 units & reachable pitch -> COMBAT MICRO-AI!
        let mut best_vis: Option<(f32, u32, f32, [f32; 3], [f32; 3])> = None;
        for e in &sim.entities {
            if !e.active || !e.alive || e.kind != EntityKind::Monster {
                continue;
            }
            if self.mob_blacklist.contains_key(&e.id) {
                continue;
            }
            let mc = [e.origin[0], e.origin[1], e.origin[2] + 4.0];
            let dx = mc[0] - eye[0];
            let dy = mc[1] - eye[1];
            let dz = mc[2] - eye[2];
            let hdist = (dx * dx + dy * dy).sqrt().max(1.0);
            let raw_pitch = (-dz).atan2(hdist).to_degrees().abs();
            if raw_pitch > 45.0 {
                continue;
            }
            let dist = dist3d(eye, mc);
            if dist <= 950.0 && sim.has_line_of_sight(eye, mc) {
                let floor_bonus = if dz.abs() < 120.0 { -220.0 } else { 0.0 };
                let alert_bonus = if e.alert { -80.0 } else { 0.0 };
                let finish_bonus = if e.hp <= 40 { -120.0 } else { 0.0 };
                let score = dist + floor_bonus + alert_bonus + finish_bonus;
                if best_vis.map_or(true, |(bs, _, _, _, _)| score < bs) {
                    best_vis = Some((score, e.id, dist, mc, e.velocity));
                }
            }
        }

        if let Some((_, mob_id, dist, mc, mvel)) = best_vis {
            self.stall_tics = 0;
            if dist2d(po, self.last_check_pos) < 12.0 {
                self.stuck_engage_tics += 1;
                if self.stuck_engage_tics >= 108 {
                    self.mob_blacklist.insert(mob_id, demo_tic + 288);
                    self.stuck_engage_tics = 0;
                }
            } else {
                self.stuck_engage_tics = 0;
                self.last_check_pos = po;
            }
            self.engaging_monster = true;
            let impulse = optimal_weapon_impulse(sim, dist);

            // 1st-order lead prediction for projectile weapons (NG, SNG, RL).
            let mut aim_pt = mc;
            if matches!(
                sim.player.weapon,
                QuakeWeapon::Nailgun | QuakeWeapon::SuperNailgun | QuakeWeapon::RocketLauncher
            ) {
                let t = (dist / 1000.0).min(0.6);
                aim_pt[0] += mvel[0] * t * 0.75;
                aim_pt[1] += mvel[1] * t * 0.75;
            }

            let dx = aim_pt[0] - eye[0];
            let dy = aim_pt[1] - eye[1];
            let dz = aim_pt[2] - eye[2];
            let hdist = (dx * dx + dy * dy).sqrt().max(1.0);
            let target_yaw = dy.atan2(dx).to_degrees();
            let target_pitch = (-dz).atan2(hdist).to_degrees().clamp(-60.0, 60.0);
            let yaw_err = wrap_deg(target_yaw - yaw);
            let pitch_err = target_pitch - pitch;

            let yaw_delta = yaw_err.clamp(-10.0, 10.0);
            let pitch_delta = pitch_err.clamp(-6.0, 6.0);

            let right = if let Some(ddir) = self.incoming_projectile_dodge(sim, po, yaw) {
                self.strafe_dir = ddir;
                self.strafe_timer = 0;
                ddir * 0.95
            } else {
                self.strafe_timer += 1;
                let side_yaw = yaw - self.strafe_dir * 90.0;
                let opp_yaw = yaw + self.strafe_dir * 90.0;
                let side_clr = ray_clearance(sim, po, side_yaw);
                let opp_clr = ray_clearance(sim, po, opp_yaw);
                if self.strafe_timer >= 42 || side_clr < 58.0 {
                    self.strafe_dir = -self.strafe_dir;
                    self.strafe_timer = 0;
                }
                if side_clr < 58.0 && opp_clr < 58.0 {
                    0.0
                } else if side_clr < 58.0 {
                    -self.strafe_dir * 0.72
                } else {
                    self.strafe_dir * 0.72
                }
            };

            let w = sim.player.weapon;
            let fwd_clr = ray_clearance(sim, po, yaw);
            let back_clr = ray_clearance(sim, po, yaw + 180.0);
            let forward = match w {
                QuakeWeapon::Axe => {
                    if dist > 56.0 && fwd_clr >= 36.0 { 1.0 } else { 0.0 }
                }
                QuakeWeapon::RocketLauncher | QuakeWeapon::GrenadeLauncher => {
                    if dist > 460.0 && fwd_clr >= 56.0 {
                        0.7
                    } else if dist < 210.0 && back_clr >= 48.0 {
                        -0.6
                    } else {
                        0.0
                    }
                }
                _ => {
                    if dist > 260.0 && fwd_clr >= 48.0 {
                        0.85
                    } else if dist < 120.0 && back_clr >= 48.0 {
                        -0.4
                    } else if fwd_clr >= 48.0 {
                        0.2
                    } else {
                        0.0
                    }
                }
            };

            let explosive_close = matches!(w, QuakeWeapon::RocketLauncher | QuakeWeapon::GrenadeLauncher)
                && dist < 150.0;
            let fire = if explosive_close {
                false
            } else if w == QuakeWeapon::Axe {
                dist <= 68.0 && yaw_err.abs() < 16.0
            } else {
                yaw_err.abs() < 7.5 && pitch_err.abs() < 9.5
            };

            let swim_btn = if sim.player.in_water && (sim.player.eye_in_water || mc[2] > po[2] + 8.0) {
                buttons::BT_JUMP
            } else {
                0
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

        let impulse = fallback_weapon_impulse(sim);
        let door_wait = sim.door_opening_near(po);

        // Door patience: hold facing the doorway while it finishes sliding open.
        if door_wait {
            self.stall_tics = 0;
            let look_yaw = self
                .waypoints
                .first()
                .map(|wp| (wp[1] - po[1]).atan2(wp[0] - po[0]).to_degrees())
                .unwrap_or(yaw);
            return MoveCmd {
                forward: 0.0,
                right: 0.0,
                yaw_delta: wrap_deg(look_yaw - yaw).clamp(-10.0, 10.0),
                pitch_delta: (-pitch * 0.15).clamp(-2.0, 2.0),
                buttons: 0,
                impulse,
            };
        }

        self.nav_tics += 1;

        // Pop reached simplified waypoints smoothly (also skip impossible floor-through-slab drops).
        while let Some(&wp) = self.waypoints.first() {
            let h = dist2d(po, wp);
            let dz = wp[2] - po[2];
            let reached = h < 42.0 && dz.abs() < 56.0;
            let blocked_drop_below = h < 28.0 && dz < -48.0 && sim.player.on_ground && !sim.door_opening_near(po);
            if reached || blocked_drop_below {
                if let Some(n_idx) = self.waypoint_nodes.first().copied() {
                    if blocked_drop_below {
                        self.goal_blacklist.insert(n_idx, demo_tic + 360);
                        *self.node_penalties.entry(n_idx).or_insert(0.0) += 240.0;
                    } else {
                        self.visited_nodes.insert(n_idx);
                    }
                    self.waypoint_nodes.remove(0);
                }
                self.waypoints.remove(0);
                if self.waypoints.is_empty() {
                    if let Some(g) = self.current_goal.take() {
                        self.goal_blacklist.insert(g, demo_tic + 240);
                    }
                }
            } else {
                break;
            }
        }

        // Route commitment: only replan when empty (and not in cooldown), killed a mob, stuck, or 72-tic refresh.
        if (self.waypoints.is_empty() && demo_tic >= self.empty_plan_cooldown)
            || (!self.waypoints.is_empty() && demo_tic.saturating_sub(self.last_plan_tic) >= REPLAN_REFRESH_TICS)
        {
            self.plan_route(sim, demo_tic);
        }

        // Determine desired horizontal world direction from active simplified waypoint.
        let target_wp = self.waypoints.first().copied();
        if let Some(wp) = target_wp {
            let dx = wp[0] - po[0];
            let dy = wp[1] - po[1];
            let dxy = (dx * dx + dy * dy).sqrt().max(0.001);
            let mut wx = dx / dxy;
            let mut wy = dy / dxy;
            let dz = wp[2] - po[2];
            let intentional_drop = dz < -48.0;
            let airborne_fall = !sim.player.on_ground && !sim.player.in_water && sim.player.velocity[2].abs() > 40.0;
            let active_vertical_swim =
                sim.player.in_water && dz.abs() > 24.0 && sim.player.velocity[2].abs() > 40.0;

            // Instant micro-stall detector (skip while actively falling down a shaft or swimming vertically).
            let vel = sim.player.velocity;
            let vel_along_wish = vel[0] * wx + vel[1] * wy;
            let stall_vel_thresh = if sim.player.in_water { 28.0 } else { 45.0 };
            if !airborne_fall && !active_vertical_swim && vel_along_wish < stall_vel_thresh {
                self.stall_tics += 1;
                if self.stall_tics >= MICRO_SLIDE_TICS {
                    self.stall_tics_total += 1;
                }
            } else if vel_along_wish >= stall_vel_thresh + 20.0 {
                self.stall_tics = 0;
                self.consecutive_stalls = 0;
            }

            if self.stall_tics >= INSTANT_REPLAN_TICS {
                self.consecutive_stalls += 1;
                // Blacklist the blocked waypoint AND adjacent nodes along the same wall/door segment.
                if let Some(nav) = self.nav.as_ref() {
                    for (idx, n) in nav.nodes.iter().enumerate() {
                        if dist2d(n.pos, wp) <= 84.0 && (n.pos[2] - wp[2]).abs() <= 56.0 {
                            *self.node_penalties.entry(idx).or_insert(0.0) += 160.0;
                            self.goal_blacklist.insert(idx, demo_tic + 300);
                        }
                    }
                }
                if self.consecutive_stalls >= 2 {
                    if let Some(g) = self.current_goal.take() {
                        self.goal_blacklist.insert(g, demo_tic + 360);
                        *self.node_penalties.entry(g).or_insert(0.0) += 180.0;
                    }
                    self.consecutive_stalls = 0;
                }
                self.slide_dir = -self.slide_dir;
                self.stall_tics = 0;
                self.waypoints.clear();
                self.waypoint_nodes.clear();
                self.plan_route(sim, demo_tic);
            }

            let mut extra_btns = 0u16;
            if self.stall_tics >= MICRO_SLIDE_TICS && !intentional_drop {
                // Choose side-slide direction via direct hull passability check (works underwater too).
                let left_open = sim.is_passable_for_nav([po[0] - wy * 32.0, po[1] + wx * 32.0, po[2]]);
                let right_open = sim.is_passable_for_nav([po[0] + wy * 32.0, po[1] - wx * 32.0, po[2]]);
                let chosen_sign = match (left_open, right_open) {
                    (true, false) => 1.0,
                    (false, true) => -1.0,
                    _ => self.slide_dir,
                };
                // Blend crisp perpendicular corner-slide while preserving forward momentum.
                let px = -wy * chosen_sign;
                let py = wx * chosen_sign;
                let bx = wx * 0.50 + px * 0.90;
                let by = wy * 0.50 + py * 0.90;
                let bl = (bx * bx + by * by).sqrt().max(0.001);
                wx = bx / bl;
                wy = by / bl;
                if self.stall_tics == 8 && (sim.player.on_ground || sim.player.in_water) {
                    extra_btns |= buttons::BT_JUMP;
                }
            }

            // World-to-local strafe-steering: crisp zero-overshoot cornering!
            let target_yaw = dy.atan2(dx).to_degrees();
            let turn_err = wrap_deg(target_yaw - yaw);
            let yaw_delta = turn_err.clamp(-12.0, 12.0);
            let (fwd, right_vec, _) = angle_vectors(0.0, yaw + yaw_delta, 0.0);
            let forward = (wx * fwd.x + wy * fwd.y).clamp(-1.0, 1.0);
            let right = (wx * right_vec.x + wy * right_vec.y).clamp(-1.0, 1.0);

            let target_pitch = (-dz).atan2(dxy.max(64.0)).to_degrees().clamp(-22.0, 22.0);
            let pitch_delta = (target_pitch - pitch).clamp(-3.5, 3.5);
            // Allow diving down toward submerged waypoints instead of pinning head to ceiling.
            let swim_btn = if sim.player.in_water && (dz > 4.0 || (sim.player.eye_in_water && dz >= -16.0)) {
                buttons::BT_JUMP
            } else {
                0
            };

            return MoveCmd {
                forward,
                right,
                yaw_delta,
                pitch_delta,
                buttons: swim_btn | extra_btns,
                impulse,
            };
        }

        // Fallback fan when disconnected from nav graph.
        let offsets = [0.0f32, 30.0, -30.0, 60.0, -60.0, 90.0, -90.0];
        let mut best_ray_yaw = yaw;
        let mut best_ray_clr = -1.0f32;
        for off in offsets {
            let cyaw = yaw + off;
            let clr = ray_clearance(sim, po, cyaw);
            if clr > best_ray_clr {
                best_ray_clr = clr;
                best_ray_yaw = cyaw;
            }
        }
        let turn_err = wrap_deg(best_ray_yaw - yaw);
        let yaw_delta = turn_err.clamp(-12.0, 12.0);
        let (fwd, right_vec, _) = angle_vectors(0.0, yaw + yaw_delta, 0.0);
        let (wy, wx) = best_ray_yaw.to_radians().sin_cos();
        let swim_btn = if sim.player.in_water && sim.player.eye_in_water {
            buttons::BT_JUMP
        } else {
            0
        };
        MoveCmd {
            forward: (wx * fwd.x + wy * fwd.y).clamp(-1.0, 1.0),
            right: (wx * right_vec.x + wy * right_vec.y).clamp(-1.0, 1.0),
            yaw_delta,
            pitch_delta: (-pitch * 0.12).clamp(-2.5, 2.5),
            buttons: swim_btn,
            impulse,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lq_bsp::{BspMap, LitData};
    use lq_pak::Vfs;
    use std::path::PathBuf;

    struct TrialStats {
        dist: f32,
        kills: u32,
        nodes: usize,
        stall_pct: f32,
        avg_wp_per_plan: f32,
        replans: u32,
    }

    fn run_map_trial(
        base_dir: &PathBuf,
        mod_zip: Option<&std::path::Path>,
        map_name: &str,
        max_tics: u64,
    ) -> Option<TrialStats> {
        let vfs = Vfs::open_standard(base_dir, mod_zip).ok()?;
        let (raw, lit_raw) = vfs.read_pair(&format!("maps/{map_name}.bsp"), &format!("maps/{map_name}.lit"))?;
        let lit = lit_raw.and_then(|b| LitData::parse(&b));
        let bsp = BspMap::parse(map_name, &raw, lit.as_ref()).ok()?;
        let mut sim = QuakeSim::new(bsp, 1);
        let mut agent = AttractAgent::new();
        let p0 = sim.player.origin;
        let mut max_dist = 0.0f32;
        for t in 0..max_tics {
            let cmd = agent.next_cmd(&sim, t);
            sim.tick(cmd);
            let _ = sim.drain_audio();
            let d = dist2d(sim.player.origin, p0);
            if d > max_dist {
                max_dist = d;
            }
            if sim.player.dead {
                break;
            }
        }
        let nodes = agent.nav.as_ref().map_or(0, |n| n.nodes.len());
        let stall_pct = if agent.nav_tics > 0 {
            (agent.stall_tics_total as f32 / agent.nav_tics as f32) * 100.0
        } else {
            0.0
        };
        let avg_wp_per_plan = if agent.replans > 0 {
            agent.total_waypoints as f32 / agent.replans as f32
        } else {
            0.0
        };
        Some(TrialStats {
            dist: max_dist,
            kills: sim.kills,
            nodes,
            stall_pct,
            avg_wp_per_plan,
            replans: agent.replans,
        })
    }

    #[test]
    fn optimal_attract_ai_navigates_and_fights_across_featured_maps() {
        let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        let base = assets.join("librequake");
        if !base.is_dir() {
            return;
        }
        let mut results = Vec::new();
        for map in ["lq_e0m1", "lq_e0m2"] {
            if let Some(st) = run_map_trial(&base, None, map, 1440) {
                results.push((map, st));
            }
        }
        let mirrored = assets.join("quake_mirrored/quake_mirrored_v1.1.zip");
        if mirrored.is_file() {
            for map in ["e1m1", "e1m2", "e2m1", "e4m1"] {
                if let Some(st) = run_map_trial(&base, Some(&mirrored), map, 1440) {
                    results.push((map, st));
                }
            }
        }
        for (map, st) in &results {
            println!(
                "TRIAL {map}: nodes={} dist={:.1} kills={} stall={:.1}% avg_wp={:.1} replans={}",
                st.nodes, st.dist, st.kills, st.stall_pct, st.avg_wp_per_plan, st.replans
            );
        }
        for (map, st) in results {
            assert!(st.nodes > 20, "{map}: expected nav graph > 20 nodes, got {}", st.nodes);
            assert!(
                st.dist > 200.0,
                "{map}: expected traversal > 200u, got {:.1} (kills={}, stall={:.1}%)",
                st.dist, st.kills, st.stall_pct
            );
            assert!(
                st.kills >= 1,
                "{map}: expected >= 1 kill in 20s, got {} (dist={:.1}, stall={:.1}%)",
                st.kills, st.dist, st.stall_pct
            );
            let max_stall = if map == "e4m1" { 16.0 } else { 12.0 };
            assert!(
                st.stall_pct < max_stall,
                "{map}: expected stall ratio < {max_stall:.0}%, got {:.1}% (dist={:.1}, kills={})",
                st.stall_pct, st.dist, st.kills
            );
        }
    }
}
