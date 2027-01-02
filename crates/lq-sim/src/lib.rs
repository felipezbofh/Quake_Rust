//! `lq-sim` — headless deterministic 72 Hz Quake simulation engine.
//!
//! Zero GPU, windowing, audio, or gamepad dependencies.

use std::collections::HashMap;

use glam::Vec3;
use lq_bsp::{is_solid_contents, BspMap};
use lq_core::{angle_vectors, SaveEnvelope, SaveError, StateHasher};
use serde::{Deserialize, Serialize};

pub const TIC_RATE: f64 = 72.0;
pub const TIC_DT: f64 = 1.0 / TIC_RATE;
pub const GRAVITY: f32 = 800.0;
pub const JUMP_VELOCITY: f32 = 270.0;
pub const MAX_SPEED: f32 = 320.0;
pub const EYE_HEIGHT: f32 = 22.0;
pub const STEP_HEIGHT: f32 = 18.0;

pub mod buttons {
    pub const BT_ATTACK: u16 = 1 << 0;
    pub const BT_JUMP: u16 = 1 << 1;
    pub const BT_USE: u16 = 1 << 2;
    pub const BT_NEXT_WEAPON: u16 = 1 << 3;
    pub const BT_PREV_WEAPON: u16 = 1 << 4;
    pub const BT_NOCLIP: u16 = 1 << 5;
    pub const BT_GODMODE: u16 = 1 << 6;
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct MoveCmd {
    /// -1.0..=1.0 forward/back.
    pub forward: f32,
    /// -1.0..=1.0 right/left.
    pub right: f32,
    /// Yaw delta in degrees (positive = left/CCW).
    pub yaw_delta: f32,
    /// Pitch delta in degrees (positive = look down in Quake coords, clamped `-80..=80`).
    pub pitch_delta: f32,
    pub buttons: u16,
    /// `1..=8` to switch weapon directly, `0` for none.
    pub impulse: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum QuakeWeapon {
    Axe = 1,
    Shotgun = 2,
    SuperShotgun = 3,
    Nailgun = 4,
    SuperNailgun = 5,
    GrenadeLauncher = 6,
    RocketLauncher = 7,
    Thunderbolt = 8,
}

impl QuakeWeapon {
    pub const ALL: [Self; 8] = [
        Self::Axe, Self::Shotgun, Self::SuperShotgun, Self::Nailgun,
        Self::SuperNailgun, Self::GrenadeLauncher, Self::RocketLauncher, Self::Thunderbolt,
    ];

    pub fn view_model(self) -> &'static str {
        match self {
            Self::Axe => "progs/v_axe.mdl",
            Self::Shotgun => "progs/v_shot.mdl",
            Self::SuperShotgun => "progs/v_shot2.mdl",
            Self::Nailgun => "progs/v_nail.mdl",
            Self::SuperNailgun => "progs/v_nail2.mdl",
            Self::GrenadeLauncher => "progs/v_rock.mdl",
            Self::RocketLauncher => "progs/v_rock2.mdl",
            Self::Thunderbolt => "progs/v_light.mdl",
        }
    }

    pub fn fire_sfx(self) -> &'static str {
        match self {
            Self::Axe => "sound/weapons/ax1.wav",
            Self::Shotgun => "sound/weapons/guncock.wav",
            Self::SuperShotgun => "sound/weapons/shotgn2.wav",
            Self::Nailgun | Self::SuperNailgun => "sound/weapons/rocket1i.wav",
            Self::GrenadeLauncher => "sound/weapons/grenade.wav",
            Self::RocketLauncher => "sound/weapons/sgun1.wav",
            Self::Thunderbolt => "sound/weapons/lstart.wav",
        }
    }

    pub fn cooldown_tics(self) -> i32 {
        match self {
            Self::Axe => 34,
            Self::Shotgun => 36,
            Self::SuperShotgun => 50,
            Self::Nailgun => 8,
            Self::SuperNailgun => 7,
            Self::GrenadeLauncher => 44,
            Self::RocketLauncher => 56,
            Self::Thunderbolt => 6,
        }
    }

    pub fn ammo_slot(self) -> Option<usize> {
        match self {
            Self::Axe => None,
            Self::Shotgun | Self::SuperShotgun => Some(0), // shells
            Self::Nailgun | Self::SuperNailgun => Some(1), // nails
            Self::GrenadeLauncher | Self::RocketLauncher => Some(2), // rockets
            Self::Thunderbolt => Some(3), // cells
        }
    }

    pub fn ammo_cost(self) -> i32 {
        match self {
            Self::SuperShotgun | Self::SuperNailgun => 2,
            Self::Axe => 0,
            _ => 1,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Axe => "Axe",
            Self::Shotgun => "Shotgun",
            Self::SuperShotgun => "Super Shotgun",
            Self::Nailgun => "Nailgun",
            Self::SuperNailgun => "Super Nailgun",
            Self::GrenadeLauncher => "Grenade Launcher",
            Self::RocketLauncher => "Rocket Launcher",
            Self::Thunderbolt => "Thunderbolt",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EntityKind {
    Monster,
    Pickup,
    Prop,
    Projectile,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SimEntity {
    pub id: u32,
    pub classname: String,
    pub kind: EntityKind,
    pub model_path: String,
    pub origin: [f32; 3],
    pub prev_origin: [f32; 3],
    pub velocity: [f32; 3],
    pub yaw_deg: f32,
    pub radius: f32,
    pub height: f32,
    pub hp: i32,
    pub alive: bool,
    pub active: bool,
    pub alert: bool,
    pub frame: u32,
    pub anim_tic: f32,
    #[serde(default)]
    pub death_tic: f32,
    pub attack_cd: i32,
    pub is_player_proj: bool,
    pub damage: i32,
    pub splash: bool,
    pub ttl: i32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BrushEntityState {
    pub model_index: usize,
    pub classname: String,
    pub offset: [f32; 3],
    pub target_offset: [f32; 3],
    pub open: bool,
    pub wait_tics: i32,
    pub speed: f32,
    pub target: String,
    pub targetname: String,
    pub map_target: String,
    #[serde(default)]
    pub skill_target: Option<u8>,
    #[serde(default)]
    pub lock_message: String,
    pub mins: [f32; 3],
    pub maxs: [f32; 3],
}

#[derive(Clone, Debug)]
pub struct DynamicLight {
    pub pos: [f32; 3],
    pub color: [f32; 3],
    pub radius: f32,
}

#[derive(Clone, Debug)]
pub struct AudioCue {
    pub wav_path: String,
    pub pos: [f32; 3],
    pub volume: f32,
    pub subtitle: Option<String>,
}

fn default_eye_height() -> f32 {
    EYE_HEIGHT
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlayerState {
    pub origin: [f32; 3],
    pub prev_origin: [f32; 3],
    pub velocity: [f32; 3],
    pub yaw_deg: f32,
    pub prev_yaw_deg: f32,
    pub pitch_deg: f32,
    pub prev_pitch_deg: f32,
    pub on_ground: bool,
    pub in_water: bool,
    #[serde(default)]
    pub eye_in_water: bool,
    pub health: i32,
    pub armor: i32,
    pub weapon: QuakeWeapon,
    pub owned_weapons: u16,
    /// `[shells, nails, rockets, cells]`
    pub ammo: [i32; 4],
    pub keys: u8, // bit 0 = silver, bit 1 = gold
    pub weapon_cd: i32,
    pub weapon_frame: u32,
    pub muzzle_flash: f32,
    pub damage_flash: f32,
    pub bonus_flash: f32,
    pub bob_phase: f32,
    pub noclip: bool,
    pub god_mode: bool,
    pub dead: bool,
    #[serde(default)]
    pub death_tics: u32,
    #[serde(default)]
    pub roll_deg: f32,
    #[serde(default)]
    pub prev_roll_deg: f32,
    #[serde(default = "default_eye_height")]
    pub view_height: f32,
    #[serde(default = "default_eye_height")]
    pub prev_view_height: f32,
}

impl Default for PlayerState {
    fn default() -> Self {
        Self {
            origin: [0.0, 0.0, 0.0],
            prev_origin: [0.0, 0.0, 0.0],
            velocity: [0.0, 0.0, 0.0],
            yaw_deg: 0.0,
            prev_yaw_deg: 0.0,
            pitch_deg: 0.0,
            prev_pitch_deg: 0.0,
            on_ground: true,
            in_water: false,
            eye_in_water: false,
            health: 100,
            armor: 0,
            weapon: QuakeWeapon::Shotgun,
            owned_weapons: (1 << 1) | (1 << 2),
            ammo: [25, 0, 0, 0],
            keys: 0,
            weapon_cd: 0,
            weapon_frame: 0,
            muzzle_flash: 0.0,
            damage_flash: 0.0,
            bonus_flash: 0.0,
            bob_phase: 0.0,
            noclip: false,
            god_mode: false,
            dead: false,
            death_tics: 0,
            roll_deg: 0.0,
            prev_roll_deg: 0.0,
            view_height: EYE_HEIGHT,
            prev_view_height: EYE_HEIGHT,
        }
    }
}

#[derive(Clone, Debug)]
pub struct EntitySnapshot {
    pub id: u32,
    pub model_path: String,
    pub origin: [f32; 3],
    pub yaw_deg: f32,
    pub frame: u32,
    pub light: [f32; 3],
    pub is_pickup: bool,
}

#[derive(Clone, Debug)]
pub struct SimSnapshot {
    pub map_name: String,
    pub skill: u8,
    pub tic: u64,
    pub time_sec: f32,
    pub origin: [f32; 3],
    pub prev_origin: [f32; 3],
    pub yaw_deg: f32,
    pub prev_yaw_deg: f32,
    pub pitch_deg: f32,
    pub prev_pitch_deg: f32,
    pub bob_offset: f32,
    pub in_water: bool,
    pub health: i32,
    pub armor: i32,
    pub ammo: [i32; 4],
    pub active_ammo: i32,
    pub weapon: QuakeWeapon,
    pub weapon_model: String,
    pub weapon_frame: u32,
    pub owned_weapons: u16,
    pub keys: u8,
    pub muzzle_flash: f32,
    pub damage_flash: f32,
    pub bonus_flash: f32,
    pub dead: bool,
    pub death_tics: u32,
    pub roll_deg: f32,
    pub prev_roll_deg: f32,
    pub view_height: f32,
    pub prev_view_height: f32,
    pub kills: u32,
    pub total_monsters: u32,
    pub secrets: u32,
    pub total_secrets: u32,
    pub message: Option<String>,
    pub subtitles: Vec<String>,
    pub entities: Vec<EntitySnapshot>,
    pub brush_offsets: Vec<(usize, [f32; 3])>,
    pub dlights: Vec<DynamicLight>,
    pub changelevel: Option<String>,
    pub state_hash: u64,
}

impl SimSnapshot {
    pub fn interpolated_camera(&self, alpha: f32) -> ([f32; 3], f32, f32, f32) {
        let a = alpha.clamp(0.0, 1.0);
        let x = self.prev_origin[0] + (self.origin[0] - self.prev_origin[0]) * a;
        let y = self.prev_origin[1] + (self.origin[1] - self.prev_origin[1]) * a;
        let vh = self.prev_view_height + (self.view_height - self.prev_view_height) * a;
        let bob = if self.dead { 0.0 } else { self.bob_offset };
        let z = self.prev_origin[2] + (self.origin[2] - self.prev_origin[2]) * a + vh + bob;
        let mut dyaw = self.yaw_deg - self.prev_yaw_deg;
        if dyaw > 180.0 { dyaw -= 360.0; }
        if dyaw < -180.0 { dyaw += 360.0; }
        let yaw = self.prev_yaw_deg + dyaw * a;
        let pitch = self.prev_pitch_deg + (self.pitch_deg - self.prev_pitch_deg) * a;
        let roll = self.prev_roll_deg + (self.roll_deg - self.prev_roll_deg) * a;
        ([x, y, z], yaw, pitch, roll)
    }

    pub fn interpolated_eye(&self, alpha: f32) -> ([f32; 3], f32, f32) {
        let (pos, yaw, pitch, _) = self.interpolated_camera(alpha);
        (pos, yaw, pitch)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SavePayload {
    pub tic: u64,
    pub skill: u8,
    pub rng: u32,
    pub player: PlayerState,
    pub entities: Vec<SimEntity>,
    pub brushes: Vec<BrushEntityState>,
    pub kills: u32,
    pub secrets: u32,
}

pub struct QuakeSim {
    pub map: BspMap,
    pub skill: u8,
    pub tic: u64,
    pub rng: u32,
    pub player: PlayerState,
    pub entities: Vec<SimEntity>,
    pub brushes: Vec<BrushEntityState>,
    pub teleport_dests: HashMap<String, ([f32; 3], f32)>,
    pub next_id: u32,
    pub kills: u32,
    pub total_monsters: u32,
    pub secrets: u32,
    pub total_secrets: u32,
    pub message: Option<String>,
    pub message_tics: i32,
    pub subtitles: Vec<(String, i32)>,
    pub audio_cues: Vec<AudioCue>,
    pub changelevel_req: Option<String>,
    pub prev_noclip: bool,
    pub prev_god: bool,
    pub bob_scale: f32,
}

impl QuakeSim {
    pub fn new(map: BspMap, skill: u8) -> Self {
        let mut sim = Self {
            map,
            skill: skill.min(3),
            tic: 0,
            rng: 0x51A7_E030,
            player: PlayerState::default(),
            entities: Vec::new(),
            brushes: Vec::new(),
            teleport_dests: HashMap::new(),
            next_id: 1,
            kills: 0,
            total_monsters: 0,
            secrets: 0,
            total_secrets: 0,
            message: None,
            message_tics: 0,
            subtitles: Vec::new(),
            audio_cues: Vec::new(),
            changelevel_req: None,
            prev_noclip: false,
            prev_god: false,
            bob_scale: 1.0,
        };
        sim.populate_entities();
        sim
    }

    fn rand_f32(&mut self) -> f32 {
        self.rng = self.rng.wrapping_mul(1664525).wrapping_add(1013904223);
        (self.rng >> 8) as f32 / 16777216.0
    }

    fn populate_entities(&mut self) {
        let mut spawn_set = false;
        let ents = self.map.entities.clone();
        for e in &ents {
            let cn = e.classname();
            let origin = e.origin();
            let angle = e.angle();

            // IMPORTANT: NEVER spawn a visible player ghost at start/coop/deathmatch markers!
            if matches!(cn, "info_player_start" | "info_player_start2") {
                if !spawn_set || cn == "info_player_start" {
                    self.player.origin = [origin[0], origin[1], origin[2] + 4.0];
                    // Nudge upward if spawn origin clips slightly into floor.
                    for _ in 0..6 {
                        if !self.is_solid(self.player.origin) {
                            break;
                        }
                        self.player.origin[2] += 4.0;
                    }
                    self.player.prev_origin = self.player.origin;
                    self.player.yaw_deg = angle;
                    self.player.prev_yaw_deg = angle;
                    spawn_set = true;
                }
                continue;
            }
            if matches!(cn, "info_player_coop" | "info_player_deathmatch" | "info_intermission") {
                continue;
            }
            if cn == "info_teleport_destination" {
                if let Some(tn) = e.get("targetname") {
                    self.teleport_dests.insert(tn.to_string(), (origin, angle));
                }
                continue;
            }

            if let Some(mi) = e.model_index() {
                if let Some(bm) = self.map.models.get(mi) {
                    if cn == "trigger_secret" {
                        self.total_secrets += 1;
                    }
                    let target_offset = if cn == "func_door" {
                        let movedir = e.angle().to_radians();
                        let size_z = bm.maxs[2] - bm.mins[2];
                        let lip = e.f32_field("lip", 8.0);
                        let dist = (size_z - lip).max(32.0);
                        if e.angle() == -1.0 {
                            [0.0, 0.0, dist]
                        } else if e.angle() == -2.0 {
                            [0.0, 0.0, -dist]
                        } else {
                            let span = (bm.maxs[0] - bm.mins[0]) * movedir.cos().abs()
                                + (bm.maxs[1] - bm.mins[1]) * movedir.sin().abs();
                            let hdist = (span - lip).clamp(32.0, 192.0);
                            [movedir.cos() * hdist, movedir.sin() * hdist, 0.0]
                        }
                    } else if cn == "func_plat" {
                        [0.0, 0.0, -((bm.maxs[2] - bm.mins[2]).max(48.0) - 8.0)]
                    } else {
                        [0.0, 0.0, 0.0]
                    };
                    self.brushes.push(BrushEntityState {
                        model_index: mi,
                        classname: cn.to_string(),
                        offset: [0.0, 0.0, 0.0],
                        target_offset,
                        open: false,
                        wait_tics: (e.f32_field("wait", 3.0) * TIC_RATE as f32) as i32,
                        speed: e.f32_field("speed", 100.0).max(20.0),
                        target: e.get("target").unwrap_or("").to_string(),
                        targetname: e.get("targetname").unwrap_or("").to_string(),
                        map_target: e.get("map").unwrap_or("").to_string(),
                        skill_target: if cn == "trigger_setskill" {
                            e.get("message")
                                .and_then(|s| s.trim().parse::<u8>().ok())
                                .map(|v| v.min(3))
                        } else {
                            None
                        },
                        lock_message: if cn == "func_door" {
                            e.get("message").unwrap_or("").to_string()
                        } else {
                            String::new()
                        },
                        mins: bm.mins,
                        maxs: bm.maxs,
                    });
                }
                continue;
            }

            if let Some((mut kind, model_path, hp, radius, height)) = classify_entity(cn) {
                let sf = e.i32_field("spawnflags", 0);
                // Crucified zombies (`spawnflags & 1`) are wall-pinned ambient props, not active monsters.
                let is_crucified_zombie = cn == "monster_zombie" && (sf & 1) != 0;
                if is_crucified_zombie {
                    kind = EntityKind::Prop;
                } else {
                    if (self.skill == 0 && (sf & 256) != 0)
                        || (self.skill == 1 && (sf & 512) != 0)
                        || (self.skill >= 2 && (sf & 1024) != 0)
                    {
                        continue;
                    }
                    if kind == EntityKind::Monster {
                        self.total_monsters += 1;
                    }
                }
                let id = self.next_id;
                self.next_id += 1;
                self.entities.push(SimEntity {
                    id,
                    classname: cn.to_string(),
                    kind,
                    model_path: model_path.into(),
                    origin,
                    prev_origin: origin,
                    velocity: [0.0; 3],
                    yaw_deg: angle,
                    radius,
                    height,
                    hp,
                    alive: true,
                    active: true,
                    alert: false,
                    frame: if is_crucified_zombie { 192 } else { 0 },
                    anim_tic: (id % 10) as f32,
                    death_tic: 0.0,
                    attack_cd: 0,
                    is_player_proj: false,
                    damage: 0,
                    splash: false,
                    ttl: -1,
                });
            }
        }

        // Ground all non-flying monsters and pickups onto real floor surfaces (`droptofloor()`).
        for idx in 0..self.entities.len() {
            let kind = self.entities[idx].kind;
            let is_ground_monster =
                kind == EntityKind::Monster && !is_flying_monster(&self.entities[idx].classname);
            if !is_ground_monster && kind != EntityKind::Pickup {
                continue;
            }
            let mut o = self.entities[idx].origin;
            if is_ground_monster {
                if let Some(fz) = self.floor_z_below(o[0], o[1], o[2] + 8.0, 512.0) {
                    o[2] = fz + 24.0;
                }
            } else if let Some(fz) = self.floor_z_below(o[0], o[1], o[2] + 12.0, 512.0) {
                o[2] = fz;
            }
            self.entities[idx].origin = o;
            self.entities[idx].prev_origin = o;
        }
    }

    pub fn set_message(&mut self, msg: impl Into<String>) {
        self.message = Some(msg.into());
        self.message_tics = 180;
    }

    pub fn emit_audio(&mut self, wav_path: &str, pos: [f32; 3], volume: f32, subtitle: Option<&str>) {
        self.audio_cues.push(AudioCue {
            wav_path: wav_path.to_string(),
            pos,
            volume,
            subtitle: subtitle.map(str::to_string),
        });
        if let Some(sub) = subtitle {
            self.subtitles.push((sub.to_string(), 110));
            if self.subtitles.len() > 4 {
                self.subtitles.remove(0);
            }
        }
    }

    pub fn drain_audio(&mut self) -> Vec<AudioCue> {
        std::mem::take(&mut self.audio_cues)
    }

    pub fn tick(&mut self, cmd: MoveCmd) {
        self.tic += 1;
        self.player.prev_origin = self.player.origin;
        self.player.prev_yaw_deg = self.player.yaw_deg;
        self.player.prev_pitch_deg = self.player.pitch_deg;
        self.player.prev_roll_deg = self.player.roll_deg;
        self.player.prev_view_height = self.player.view_height;

        for e in &mut self.entities {
            e.prev_origin = e.origin;
        }

        let nc = (cmd.buttons & buttons::BT_NOCLIP) != 0;
        if nc && !self.prev_noclip {
            self.player.noclip = !self.player.noclip;
            self.set_message(if self.player.noclip { "noclip ON" } else { "noclip OFF" });
        }
        self.prev_noclip = nc;

        let gd = (cmd.buttons & buttons::BT_GODMODE) != 0;
        if gd && !self.prev_god {
            self.player.god_mode = !self.player.god_mode;
            self.set_message(if self.player.god_mode { "godmode ON" } else { "godmode OFF" });
        }
        self.prev_god = gd;

        if self.message_tics > 0 {
            self.message_tics -= 1;
            if self.message_tics == 0 {
                self.message = None;
            }
        }
        for s in &mut self.subtitles {
            s.1 -= 1;
        }
        self.subtitles.retain(|s| s.1 > 0);

        self.player.muzzle_flash = (self.player.muzzle_flash - 0.14).max(0.0);
        self.player.damage_flash = (self.player.damage_flash - 0.04).max(0.0);
        self.player.bonus_flash = (self.player.bonus_flash - 0.05).max(0.0);

        if !self.player.dead {
            self.move_player(&cmd);
            self.update_weapons(&cmd);
            self.check_pickups();
            self.check_triggers();
        } else {
            self.player.death_tics = self.player.death_tics.saturating_add(1);
            let t = (self.player.death_tics as f32 / 36.0).min(1.0);
            let ease = 1.0 - (1.0 - t).powi(3);
            self.player.view_height = EYE_HEIGHT + (-10.0 - EYE_HEIGHT) * ease;
            self.player.roll_deg = 76.0 * ease;
            self.player.pitch_deg = self.player.pitch_deg * 0.92 + (-12.0) * 0.08;
            self.player.damage_flash = self.player.damage_flash.max(0.55);

            // Settle dead player cleanly onto the floor if dying midair.
            let dt = TIC_DT as f32;
            let mut vel = Vec3::from(self.player.velocity);
            vel.x *= 0.85;
            vel.y *= 0.85;
            vel.z = (vel.z - GRAVITY * dt).max(-600.0);
            let dz = vel.z * dt;
            let steps = (dz.abs() / 2.0).ceil().clamp(1.0, 32.0) as usize;
            let sz = dz / steps as f32;
            let mut pos = self.player.origin;
            for _ in 0..steps {
                let cand = [pos[0], pos[1], pos[2] + sz];
                if !self.is_solid(cand) {
                    pos[2] = cand[2];
                } else {
                    vel.z = 0.0;
                    break;
                }
            }
            self.player.origin = pos;
            self.player.velocity = vel.to_array();
        }
        self.update_brushes();
        self.update_entities();
    }

    /// Single-point hull-0 solidity test against world geometry and solid brush entities.
    pub fn is_world_or_brush_solid_point(&self, p: [f32; 3]) -> bool {
        if self.map.nodes.is_empty() || self.map.leafs.is_empty() {
            return false;
        }
        if is_solid_contents(self.map.hull_point_contents(0, 0, p)) {
            return true;
        }
        for b in &self.brushes {
            if !matches!(
                b.classname.as_str(),
                "func_wall" | "func_door" | "func_door_secret" | "func_plat" | "func_button" | "func_train"
            ) {
                continue;
            }
            let lp = [p[0] - b.offset[0], p[1] - b.offset[1], p[2] - b.offset[2]];
            if lp[0] >= b.mins[0] - 1.0
                && lp[0] <= b.maxs[0] + 1.0
                && lp[1] >= b.mins[1] - 1.0
                && lp[1] <= b.maxs[1] + 1.0
                && lp[2] >= b.mins[2] - 1.0
                && lp[2] <= b.maxs[2] + 1.0
                && is_solid_contents(self.map.hull_point_contents(0, b.model_index, lp))
            {
                return true;
            }
        }
        false
    }

    /// Trace downward in 1-unit steps from `start_z` to locate the real floor surface Z.
    pub fn floor_z_below(&self, x: f32, y: f32, start_z: f32, max_drop: f32) -> Option<f32> {
        if self.map.nodes.is_empty() || self.map.leafs.is_empty() {
            return None;
        }
        let mut z = start_z;
        if self.is_world_or_brush_solid_point([x, y, z]) {
            let mut cleared = false;
            for _ in 0..16 {
                z += 2.0;
                if !self.is_world_or_brush_solid_point([x, y, z]) {
                    cleared = true;
                    break;
                }
            }
            if !cleared {
                return None;
            }
        }
        let steps = max_drop.ceil().max(1.0) as i32;
        for d in 1..=steps {
            let tz = z - d as f32;
            if self.is_world_or_brush_solid_point([x, y, tz]) {
                return Some(tz + 1.0);
            }
        }
        None
    }

    /// True 4-corner foot support check (`SV_CheckBottom`) so ground monsters never step off ledges.
    fn has_supported_footing(&self, x: f32, y: f32, floor_z: f32) -> bool {
        for &(dx, dy) in &[(-8.0f32, -8.0f32), (8.0, -8.0), (-8.0, 8.0), (8.0, 8.0)] {
            match self.floor_z_below(x + dx, y + dy, floor_z + 16.0, 40.0) {
                Some(cz) if (cz - floor_z).abs() <= 20.0 => {}
                _ => return false,
            }
        }
        true
    }

    /// Read-only hull-0 point contents (`-1`=empty, `-2`=solid, `-3`=water, `-4`=slime, `-5`=lava).
    pub fn point_contents(&self, p: [f32; 3]) -> i32 {
        self.map.hull_point_contents(0, 0, p)
    }

    /// True if `p` (or the player's feet just below `p`) sits in slime or lava.
    pub fn is_hazardous(&self, p: [f32; 3]) -> bool {
        matches!(self.point_contents(p), -4 | -5)
            || matches!(self.point_contents([p[0], p[1], p[2] - 20.0]), -4 | -5)
    }

    /// Airtight 3-layer player solidity test:
    /// 1) World hull 1 clipnodes (standard pre-expanded player hull)
    /// 2) Solid brush entities (`func_wall`, `func_door`, `func_plat`, `func_button`, `func_train`)
    /// 3) Inset hull 0 safety envelope (catches degenerate/missing clipnode seams without false positives)
    pub fn is_solid(&self, p: [f32; 3]) -> bool {
        self.is_solid_with_mode(p, false)
    }

    /// Passability test for navigation graphs: identical to `!self.is_solid(p)` except
    /// unlocked doors/plats (auto-open or triggered by a button/trigger) are treated as passable.
    pub fn is_passable_for_nav(&self, p: [f32; 3]) -> bool {
        !self.is_solid_with_mode(p, true)
    }

    fn is_brush_openable_for_nav(&self, b: &BrushEntityState) -> bool {
        if !matches!(b.classname.as_str(), "func_door" | "func_plat") {
            return false;
        }
        if !b.lock_message.is_empty() {
            return false;
        }
        if b.targetname.is_empty() {
            return true;
        }
        self.brushes.iter().any(|other| {
            matches!(other.classname.as_str(), "func_button" | "trigger_once" | "trigger_multiple")
                && other.target == b.targetname
        })
    }

    fn is_solid_with_mode(&self, p: [f32; 3], ignore_openable_doors: bool) -> bool {
        // Layer 1: world hull 1.
        if is_solid_contents(self.map.hull_point_contents(1, 0, p)) {
            return true;
        }
        // Layer 2: solid brush entities (doors, plats, walls, buttons, trains).
        for b in &self.brushes {
            if !matches!(
                b.classname.as_str(),
                "func_wall" | "func_door" | "func_door_secret" | "func_plat" | "func_button" | "func_train"
            ) {
                continue;
            }
            if ignore_openable_doors && self.is_brush_openable_for_nav(b) {
                continue;
            }
            let lp = [p[0] - b.offset[0], p[1] - b.offset[1], p[2] - b.offset[2]];
            if lp[0] >= b.mins[0] - 20.0
                && lp[0] <= b.maxs[0] + 20.0
                && lp[1] >= b.mins[1] - 20.0
                && lp[1] <= b.maxs[1] + 20.0
                && lp[2] >= b.mins[2] - 28.0
                && lp[2] <= b.maxs[2] + 36.0
            {
                if is_solid_contents(self.map.hull_point_contents(1, b.model_index, lp)) {
                    return true;
                }
                if !self.map.nodes.is_empty()
                    && !self.map.leafs.is_empty()
                    && is_solid_contents(self.map.hull_point_contents(0, b.model_index, lp))
                {
                    return true;
                }
            }
        }
        // Layer 3: inset world hull 0 safety envelope (`±14` XY, `-20 / +4 / +26` Z).
        if !self.map.nodes.is_empty() && !self.map.leafs.is_empty() {
            if is_solid_contents(self.map.hull_point_contents(0, 0, p)) {
                return true;
            }
            for &dx in &[-14.0f32, 14.0] {
                for &dy in &[-14.0f32, 14.0] {
                    for &dz in &[-20.0f32, 4.0, 26.0] {
                        if is_solid_contents(self.map.hull_point_contents(0, 0, [p[0] + dx, p[1] + dy, p[2] + dz])) {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    /// Find the player-origin standing Z (or swimmable water Z) near `(x, y)` below `start_z + 24.0`.
    pub fn nav_floor_z(&self, x: f32, y: f32, start_z: f32, max_drop: f32) -> Option<f32> {
        let top = start_z + 24.0;
        let bottom = start_z - max_drop;
        let mut z = top;
        let mut last_passable: Option<f32> = None;

        while z >= bottom {
            let step = if start_z - z > 128.0 { 8.0 } else { 4.0 };
            let pt = [x, y, z];
            if self.is_passable_for_nav(pt) {
                last_passable = Some(z);
                z -= step;
            } else {
                if let Some(lz) = last_passable {
                    return if self.is_hazardous([x, y, lz]) { None } else { Some(lz) };
                }
                z -= step;
            }
        }

        // Deep swimmable water: keep player near the starting Z so they can swim across/out.
        if let Some(lz) = last_passable {
            let water_z = start_z.clamp(bottom, top);
            if self.point_contents([x, y, water_z]) == -3 && !self.is_hazardous([x, y, water_z]) && self.is_passable_for_nav([x, y, water_z]) {
                return Some(water_z);
            }
            if self.point_contents([x, y, lz]) == -3 && !self.is_hazardous([x, y, lz]) {
                return Some(lz);
            }
        }
        None
    }

    /// True if `p` is within `44.0` units of an unlocked door/plat that is actively sliding open.
    pub fn door_opening_near(&self, p: [f32; 3]) -> bool {
        for b in &self.brushes {
            if !matches!(b.classname.as_str(), "func_door" | "func_plat") || !b.open || !b.lock_message.is_empty() {
                continue;
            }
            let diff = [
                b.target_offset[0] - b.offset[0],
                b.target_offset[1] - b.offset[1],
                b.target_offset[2] - b.offset[2],
            ];
            let rem = (diff[0] * diff[0] + diff[1] * diff[1] + diff[2] * diff[2]).sqrt();
            if rem <= 2.0 {
                continue;
            }
            let bx0 = b.mins[0] + b.offset[0] - 44.0;
            let bx1 = b.maxs[0] + b.offset[0] + 44.0;
            let by0 = b.mins[1] + b.offset[1] - 44.0;
            let by1 = b.maxs[1] + b.offset[1] + 44.0;
            let bz0 = b.mins[2] + b.offset[2] - 44.0;
            let bz1 = b.maxs[2] + b.offset[2] + 44.0;
            if p[0] >= bx0 && p[0] <= bx1 && p[1] >= by0 && p[1] <= by1 && p[2] >= bz0 && p[2] <= bz1 {
                return true;
            }
        }
        false
    }

    /// Return `(trigger_center, dest_origin)` pairs for all active `trigger_teleport` brushes.
    pub fn teleport_links(&self) -> Vec<([f32; 3], [f32; 3])> {
        let mut out = Vec::new();
        for b in &self.brushes {
            if b.classname == "trigger_teleport" && !b.target.is_empty() {
                if let Some(&(dest, _)) = self.teleport_dests.get(&b.target) {
                    let center = [
                        (b.mins[0] + b.maxs[0]) * 0.5,
                        (b.mins[1] + b.maxs[1]) * 0.5,
                        (b.mins[2] + b.maxs[2]) * 0.5,
                    ];
                    out.push((center, dest));
                }
            }
        }
        out
    }

    /// Return `(brush_center, target)` pairs for unpressed `func_button` and `trigger_once` brushes.
    pub fn button_targets(&self) -> Vec<([f32; 3], String)> {
        let mut out = Vec::new();
        for b in &self.brushes {
            if matches!(b.classname.as_str(), "func_button" | "trigger_once") && !b.open && !b.target.is_empty() {
                let center = [
                    (b.mins[0] + b.maxs[0]) * 0.5,
                    (b.mins[1] + b.maxs[1]) * 0.5,
                    (b.mins[2] + b.maxs[2]) * 0.5,
                ];
                out.push((center, b.target.clone()));
            }
        }
        out
    }

    fn hits_monster(&self, p: [f32; 3], cur: [f32; 3]) -> bool {
        for e in &self.entities {
            if !e.active || !e.alive || e.kind != EntityKind::Monster {
                continue;
            }
            if (p[2] - e.origin[2]).abs() >= 48.0 {
                continue;
            }
            let min_d = e.radius + 14.0;
            let pd = ((p[0] - e.origin[0]).powi(2) + (p[1] - e.origin[1]).powi(2)).sqrt();
            if pd < min_d {
                let cd = ((cur[0] - e.origin[0]).powi(2) + (cur[1] - e.origin[1]).powi(2)).sqrt();
                // Allow backing out if already overlapping at `cur`.
                if pd < cd {
                    return true;
                }
            }
        }
        false
    }

    /// March along `from -> to` in 24-unit steps testing world hull 0 and closed solid brush entities.
    pub fn has_line_of_sight(&self, from: [f32; 3], to: [f32; 3]) -> bool {
        let a = Vec3::from(from);
        let b = Vec3::from(to);
        let diff = b - a;
        let dist = diff.length();
        if dist <= 40.0 {
            return true;
        }
        let dir = diff / dist;
        let mut t = 20.0;
        let max_t = dist - 20.0;
        while t < max_t {
            let pt = (a + dir * t).to_array();
            if is_solid_contents(self.map.hull_point_contents(0, 0, pt)) {
                return false;
            }
            for br in &self.brushes {
                if !matches!(
                    br.classname.as_str(),
                    "func_wall" | "func_door" | "func_door_secret" | "func_plat"
                ) {
                    continue;
                }
                let lp = [pt[0] - br.offset[0], pt[1] - br.offset[1], pt[2] - br.offset[2]];
                if lp[0] >= br.mins[0]
                    && lp[0] <= br.maxs[0]
                    && lp[1] >= br.mins[1]
                    && lp[1] <= br.maxs[1]
                    && lp[2] >= br.mins[2]
                    && lp[2] <= br.maxs[2]
                    && is_solid_contents(self.map.hull_point_contents(0, br.model_index, lp))
                {
                    return false;
                }
            }
            t += 24.0;
        }
        true
    }

    fn move_player(&mut self, cmd: &MoveCmd) {
        let dt = TIC_DT as f32;
        self.player.yaw_deg = (self.player.yaw_deg + cmd.yaw_delta).rem_euclid(360.0);
        self.player.pitch_deg = (self.player.pitch_deg + cmd.pitch_delta).clamp(-80.0, 80.0);

        let (fwd, right, _) = angle_vectors(0.0, self.player.yaw_deg, 0.0);
        let wish_vec = fwd * cmd.forward.clamp(-1.0, 1.0) + right * cmd.right.clamp(-1.0, 1.0);
        let wish_len = wish_vec.length().min(1.0);
        let wish_dir = if wish_len > 0.001 { wish_vec.normalize() } else { Vec3::ZERO };

        if self.player.noclip {
            let (fwd3, _, _) = angle_vectors(self.player.pitch_deg, self.player.yaw_deg, 0.0);
            let mv = (fwd3 * cmd.forward + right * cmd.right) * 480.0 * dt;
            self.player.origin[0] += mv.x;
            self.player.origin[1] += mv.y;
            self.player.origin[2] += mv.z;
            return;
        }

        let mut vel = Vec3::from(self.player.velocity);
        let waist_c = self.map.hull_point_contents(0, 0, self.player.origin);
        let eye_c = self.map.hull_point_contents(
            0,
            0,
            [
                self.player.origin[0],
                self.player.origin[1],
                self.player.origin[2] + EYE_HEIGHT,
            ],
        );
        self.player.in_water = matches!(waist_c, -3 | -4 | -5);
        self.player.eye_in_water = matches!(eye_c, -3 | -4 | -5);

        if self.player.in_water {
            // Classic Quake water acceleration (`SV_WaterMove`) so players can wade/swim out smoothly.
            let spd = vel.length();
            if spd > 1.0 {
                let drop = spd * 4.0 * dt;
                let new_spd = (spd - drop).max(0.0) / spd;
                vel *= new_spd;
            } else {
                vel = Vec3::ZERO;
            }
            let wish_speed = wish_len * MAX_SPEED * 0.78;
            let add_speed = wish_speed - vel.dot(wish_dir);
            if add_speed > 0.0 {
                let accel = (4.0 * wish_speed * dt).min(add_speed);
                vel += wish_dir * accel;
            }
        } else if self.player.on_ground {
            // Quake friction.
            let spd = vel.length();
            if spd > 1.0 {
                let drop = spd.max(100.0) * 4.0 * dt;
                let new_spd = (spd - drop).max(0.0) / spd;
                vel *= new_spd;
            } else {
                vel = Vec3::ZERO;
            }
            // Ground acceleration.
            let wish_speed = wish_len * MAX_SPEED;
            let add_speed = wish_speed - vel.dot(wish_dir);
            if add_speed > 0.0 {
                let accel = (10.0 * wish_speed * dt).min(add_speed);
                vel += wish_dir * accel;
            }
        } else {
            // Air acceleration (classic Quake strafe-jumping!).
            let wish_speed = (wish_len * MAX_SPEED).min(30.0);
            let add_speed = wish_speed - vel.dot(wish_dir);
            if add_speed > 0.0 {
                let accel = (10.0 * MAX_SPEED * dt).min(add_speed);
                vel += wish_dir * accel;
            }
        }

        if self.player.in_water {
            if (cmd.buttons & buttons::BT_JUMP) != 0 {
                vel.z = 180.0;
            } else {
                vel.z = (vel.z - GRAVITY * 0.12 * dt).max(-120.0);
            }
        } else {
            if (cmd.buttons & buttons::BT_JUMP) != 0 && self.player.on_ground {
                vel.z = JUMP_VELOCITY;
                self.player.on_ground = false;
                self.emit_audio("sound/player/plyrjmp8.wav", self.player.origin, 0.7, Some("[Jump]"));
            }
            vel.z -= GRAVITY * dt;
        }

        // Swept horizontal sub-stepping (<= 2.0 units per substep) with strictly guarded step-up.
        let mut pos = self.player.origin;
        let dx = vel.x * dt;
        let dy = vel.y * dt;
        let h_steps = (dx.abs().max(dy.abs()) / 2.0).ceil().clamp(1.0, 32.0) as usize;
        let sx = dx / h_steps as f32;
        let sy = dy / h_steps as f32;
        let mut x_blocked = false;
        let mut y_blocked = false;

        for _ in 0..h_steps {
            if !x_blocked && sx.abs() > 0.0001 {
                let cand = [pos[0] + sx, pos[1], pos[2]];
                if !self.is_solid(cand) && !self.hits_monster(cand, pos) {
                    pos = cand;
                } else if (self.player.on_ground || self.player.in_water)
                    && !self.is_solid([pos[0], pos[1], pos[2] + STEP_HEIGHT])
                    && !self.is_solid([cand[0], cand[1], pos[2] + STEP_HEIGHT])
                    && self.is_solid([cand[0], cand[1], pos[2] + STEP_HEIGHT - 22.0])
                {
                    let mut stepped = false;
                    let mut h = 2.0f32;
                    while h <= STEP_HEIGHT {
                        if !self.is_solid([cand[0], cand[1], pos[2] + h]) {
                            pos = [cand[0], cand[1], pos[2] + h];
                            stepped = true;
                            break;
                        }
                        h += 2.0;
                    }
                    if !stepped {
                        vel.x = 0.0;
                        x_blocked = true;
                    }
                } else {
                    vel.x = 0.0;
                    x_blocked = true;
                }
            }
            if !y_blocked && sy.abs() > 0.0001 {
                let cand = [pos[0], pos[1] + sy, pos[2]];
                if !self.is_solid(cand) && !self.hits_monster(cand, pos) {
                    pos = cand;
                } else if (self.player.on_ground || self.player.in_water)
                    && !self.is_solid([pos[0], pos[1], pos[2] + STEP_HEIGHT])
                    && !self.is_solid([cand[0], cand[1], pos[2] + STEP_HEIGHT])
                    && self.is_solid([cand[0], cand[1], pos[2] + STEP_HEIGHT - 22.0])
                {
                    let mut stepped = false;
                    let mut h = 2.0f32;
                    while h <= STEP_HEIGHT {
                        if !self.is_solid([cand[0], cand[1], pos[2] + h]) {
                            pos = [cand[0], cand[1], pos[2] + h];
                            stepped = true;
                            break;
                        }
                        h += 2.0;
                    }
                    if !stepped {
                        vel.y = 0.0;
                        y_blocked = true;
                    }
                } else {
                    vel.y = 0.0;
                    y_blocked = true;
                }
            }
        }

        // Swept vertical sub-stepping (<= 2.0 units per substep).
        let dz = vel.z * dt;
        let z_steps = (dz.abs() / 2.0).ceil().clamp(1.0, 64.0) as usize;
        let sz = dz / z_steps as f32;
        self.player.on_ground = false;
        for _ in 0..z_steps {
            let cand = [pos[0], pos[1], pos[2] + sz];
            if !self.is_solid(cand) {
                pos[2] = cand[2];
                self.player.on_ground = false;
            } else {
                if vel.z <= 0.0 {
                    self.player.on_ground = true;
                }
                vel.z = 0.0;
                break;
            }
        }

        self.player.origin = pos;
        self.player.velocity = vel.to_array();

        let hspd = (vel.x * vel.x + vel.y * vel.y).sqrt();
        if self.player.on_ground && hspd > 20.0 {
            self.player.bob_phase += dt * 10.0;
        }
    }

    fn update_weapons(&mut self, cmd: &MoveCmd) {
        if cmd.impulse >= 1 && cmd.impulse <= 8 {
            let bit = 1u16 << cmd.impulse;
            if (self.player.owned_weapons & bit) != 0 {
                self.player.weapon = QuakeWeapon::ALL[(cmd.impulse - 1) as usize];
            }
        }
        if (cmd.buttons & buttons::BT_NEXT_WEAPON) != 0 {
            self.cycle_weapon(1);
        } else if (cmd.buttons & buttons::BT_PREV_WEAPON) != 0 {
            self.cycle_weapon(-1);
        }

        if self.player.weapon_cd > 0 {
            self.player.weapon_cd -= 1;
            let total = self.player.weapon.cooldown_tics().max(1);
            let elapsed = total - self.player.weapon_cd;
            self.player.weapon_frame = if elapsed < 6 {
                1
            } else if elapsed < 14 {
                2
            } else {
                0
            };
        } else {
            self.player.weapon_frame = 0;
        }

        if (cmd.buttons & buttons::BT_ATTACK) != 0 && self.player.weapon_cd == 0 {
            self.fire_weapon();
        }
    }

    fn cycle_weapon(&mut self, dir: i32) {
        let cur = QuakeWeapon::ALL
            .iter()
            .position(|&w| w == self.player.weapon)
            .unwrap_or(0) as i32;
        for step in 1..=8 {
            let idx = (cur + dir * step).rem_euclid(8) as usize;
            let cand = QuakeWeapon::ALL[idx];
            if (self.player.owned_weapons & (1u16 << (idx + 1))) != 0 {
                self.player.weapon = cand;
                return;
            }
        }
    }

    fn fire_weapon(&mut self) {
        let w = self.player.weapon;
        if let Some(slot) = w.ammo_slot() {
            let cost = w.ammo_cost();
            if self.player.ammo[slot] < cost {
                self.player.weapon = QuakeWeapon::Axe;
                self.set_message("Not enough ammo!");
                return;
            }
            self.player.ammo[slot] -= cost;
        }
        self.player.weapon_cd = w.cooldown_tics();
        self.player.muzzle_flash = 1.0;
        self.emit_audio(
            w.fire_sfx(),
            self.player.origin,
            0.85,
            Some(&format!("[{} fire]", w.name())),
        );

        let (fwd, _, _) = angle_vectors(self.player.pitch_deg, self.player.yaw_deg, 0.0);
        let eye = Vec3::from(self.player.origin) + Vec3::new(0.0, 0.0, EYE_HEIGHT);

        match w {
            QuakeWeapon::RocketLauncher | QuakeWeapon::GrenadeLauncher | QuakeWeapon::Nailgun | QuakeWeapon::SuperNailgun => {
                let speed = if matches!(w, QuakeWeapon::GrenadeLauncher) { 600.0 } else { 1000.0 };
                let model = match w {
                    QuakeWeapon::RocketLauncher => "progs/missile.mdl",
                    QuakeWeapon::GrenadeLauncher => "progs/grenade.mdl",
                    _ => "progs/spike.mdl",
                };
                let dmg = match w {
                    QuakeWeapon::RocketLauncher | QuakeWeapon::GrenadeLauncher => 100,
                    QuakeWeapon::SuperNailgun => 18,
                    _ => 9,
                };
                let id = self.next_id;
                self.next_id += 1;
                self.entities.push(SimEntity {
                    id,
                    classname: "projectile".into(),
                    kind: EntityKind::Projectile,
                    model_path: model.into(),
                    origin: (eye + fwd * 20.0).to_array(),
                    prev_origin: eye.to_array(),
                    velocity: (fwd * speed).to_array(),
                    yaw_deg: self.player.yaw_deg,
                    radius: 8.0,
                    height: 8.0,
                    hp: 1,
                    alive: true,
                    active: true,
                    alert: false,
                    frame: 0,
                    anim_tic: 0.0,
                    death_tic: 0.0,
                    attack_cd: 0,
                    is_player_proj: true,
                    damage: dmg,
                    splash: matches!(w, QuakeWeapon::RocketLauncher | QuakeWeapon::GrenadeLauncher),
                    ttl: 240,
                });
            }
            _ => {
                // Hitscan trace against alive monster vertical capsules (`origin.z - 24 .. +32`).
                let range = if w == QuakeWeapon::Axe { 72.0 } else { 2048.0 };
                let dmg = match w {
                    QuakeWeapon::Axe => 20,
                    QuakeWeapon::SuperShotgun => 56,
                    QuakeWeapon::Thunderbolt => 30,
                    _ => 28,
                };
                let mut best: Option<(f32, usize)> = None;
                for (i, e) in self.entities.iter().enumerate() {
                    if !e.active || !e.alive || e.kind != EntityKind::Monster {
                        continue;
                    }
                    let m_torso = Vec3::new(e.origin[0], e.origin[1], e.origin[2] + 4.0);
                    let proj = (m_torso - eye).dot(fwd);
                    if proj < 0.0 || proj > range {
                        continue;
                    }
                    let ray_pt = eye + fwd * proj;
                    let clamped_z = ray_pt.z.clamp(e.origin[2] - 24.0, e.origin[2] + 32.0);
                    let h_err = ((ray_pt.x - e.origin[0]).powi(2) + (ray_pt.y - e.origin[1]).powi(2)).sqrt();
                    let v_err = (ray_pt.z - clamped_z).abs();
                    if h_err <= e.radius + 10.0
                        && v_err <= 8.0
                        && best.map_or(true, |(bd, _)| proj < bd)
                        && self.has_line_of_sight(eye.to_array(), [e.origin[0], e.origin[1], clamped_z])
                    {
                        best = Some((proj, i));
                    }
                }
                if let Some((_, idx)) = best {
                    self.damage_entity(idx, dmg);
                }
            }
        }
    }

    fn damage_entity(&mut self, idx: usize, dmg: i32) {
        if !self.entities[idx].alive {
            return;
        }
        self.entities[idx].hp -= dmg;
        self.entities[idx].alert = true;
        let anim = monster_anim_frames(&self.entities[idx].classname);
        let p = self.entities[idx].origin;
        if self.entities[idx].hp <= 0 {
            self.entities[idx].alive = false;
            self.entities[idx].death_tic = 0.0;
            self.entities[idx].frame = anim.death.0;
            self.kills += 1;
            self.emit_audio(anim.death_sfx, p, 0.85, Some("[Enemy down]"));
        } else {
            self.emit_audio(anim.pain_sfx, p, 0.80, None);
        }
    }

    fn check_pickups(&mut self) {
        let p = Vec3::from(self.player.origin);
        let mut msgs = Vec::new();
        for e in &mut self.entities {
            if !e.active || e.kind != EntityKind::Pickup {
                continue;
            }
            if Vec3::from(e.origin).distance(p) > 42.0 {
                continue;
            }
            let cn = e.classname.as_str();
            let mut got = false;
            match cn {
                "item_health" if self.player.health < 100 => {
                    self.player.health = (self.player.health + 25).min(100);
                    msgs.push("You receive 25 health".to_string());
                    got = true;
                }
                "item_armor1" if self.player.armor < 100 => {
                    self.player.armor = 100;
                    msgs.push("You got armor".to_string());
                    got = true;
                }
                "item_armor2" if self.player.armor < 150 => {
                    self.player.armor = 150;
                    msgs.push("You got armor".to_string());
                    got = true;
                }
                "item_armorInv" if self.player.armor < 200 => {
                    self.player.armor = 200;
                    msgs.push("You got armor".to_string());
                    got = true;
                }
                "item_shells" => {
                    self.player.ammo[0] = (self.player.ammo[0] + 20).min(100);
                    msgs.push("You get 20 shells".to_string());
                    got = true;
                }
                "item_spikes" => {
                    self.player.ammo[1] = (self.player.ammo[1] + 25).min(200);
                    msgs.push("You get 25 nails".to_string());
                    got = true;
                }
                "item_rockets" => {
                    self.player.ammo[2] = (self.player.ammo[2] + 5).min(100);
                    msgs.push("You get 5 rockets".to_string());
                    got = true;
                }
                "item_cells" => {
                    self.player.ammo[3] = (self.player.ammo[3] + 12).min(100);
                    msgs.push("You get 12 cells".to_string());
                    got = true;
                }
                "weapon_supershotgun" => {
                    self.player.owned_weapons |= 1 << 3;
                    self.player.ammo[0] = (self.player.ammo[0] + 5).min(100);
                    self.player.weapon = QuakeWeapon::SuperShotgun;
                    msgs.push("You got the Double-barrelled Shotgun".to_string());
                    got = true;
                }
                "weapon_nailgun" => {
                    self.player.owned_weapons |= 1 << 4;
                    self.player.ammo[1] = (self.player.ammo[1] + 30).min(200);
                    self.player.weapon = QuakeWeapon::Nailgun;
                    msgs.push("You got the Nailgun".to_string());
                    got = true;
                }
                "weapon_supernailgun" => {
                    self.player.owned_weapons |= 1 << 5;
                    self.player.ammo[1] = (self.player.ammo[1] + 30).min(200);
                    self.player.weapon = QuakeWeapon::SuperNailgun;
                    msgs.push("You got the Super Nailgun".to_string());
                    got = true;
                }
                "weapon_grenadelauncher" => {
                    self.player.owned_weapons |= 1 << 6;
                    self.player.ammo[2] = (self.player.ammo[2] + 5).min(100);
                    self.player.weapon = QuakeWeapon::GrenadeLauncher;
                    msgs.push("You got the Grenade Launcher".to_string());
                    got = true;
                }
                "weapon_rocketlauncher" => {
                    self.player.owned_weapons |= 1 << 7;
                    self.player.ammo[2] = (self.player.ammo[2] + 5).min(100);
                    self.player.weapon = QuakeWeapon::RocketLauncher;
                    msgs.push("You got the Rocket Launcher".to_string());
                    got = true;
                }
                "weapon_lightning" => {
                    self.player.owned_weapons |= 1 << 8;
                    self.player.ammo[3] = (self.player.ammo[3] + 15).min(100);
                    self.player.weapon = QuakeWeapon::Thunderbolt;
                    msgs.push("You got the Thunderbolt".to_string());
                    got = true;
                }
                "item_key1" => { self.player.keys |= 1; msgs.push("You got the silver key".into()); got = true; }
                "item_key2" => { self.player.keys |= 2; msgs.push("You got the gold key".into()); got = true; }
                _ => {}
            }
            if got {
                e.active = false;
                self.player.bonus_flash = 0.7;
            }
        }
        if let Some(m) = msgs.pop() {
            self.set_message(m);
            self.emit_audio("sound/items/itembk2.wav", self.player.origin, 0.75, None);
        }
    }

    fn check_triggers(&mut self) {
        let p = self.player.origin;
        let mut found_secret = false;
        let mut new_skill: Option<u8> = None;
        let mut lock_msg: Option<String> = None;
        let mut teleport_to: Option<([f32; 3], f32)> = None;
        let mut trigger_targets: Vec<String> = Vec::new();
        for b in &mut self.brushes {
            let inside = p[0] >= b.mins[0] - 24.0 && p[0] <= b.maxs[0] + 24.0
                && p[1] >= b.mins[1] - 24.0 && p[1] <= b.maxs[1] + 24.0
                && p[2] >= b.mins[2] - 24.0 && p[2] <= b.maxs[2] + 24.0;
            if !inside {
                continue;
            }
            match b.classname.as_str() {
                "func_door" | "func_plat" => {
                    if !b.lock_message.is_empty() {
                        lock_msg = Some(b.lock_message.clone());
                    } else if b.targetname.is_empty() {
                        // Only auto-open doors/plats without a targetname (locked ones wait for triggers/buttons).
                        b.open = true;
                    }
                }
                "func_button" => {
                    if !b.target.is_empty() && !b.open {
                        b.open = true;
                        trigger_targets.push(b.target.clone());
                    }
                }
                "trigger_once" => {
                    if !b.target.is_empty() && !b.open {
                        b.open = true;
                        trigger_targets.push(b.target.clone());
                    }
                }
                "trigger_multiple" => {
                    if !b.target.is_empty() {
                        trigger_targets.push(b.target.clone());
                    }
                }
                "trigger_teleport" if !b.target.is_empty() => {
                    if let Some(&(dest, dyaw)) = self.teleport_dests.get(&b.target) {
                        teleport_to = Some((dest, dyaw));
                    }
                }
                "trigger_changelevel" if !b.map_target.is_empty() => {
                    self.changelevel_req = Some(b.map_target.clone());
                }
                "trigger_setskill" => {
                    if let Some(sk) = b.skill_target {
                        if self.skill != sk {
                            self.skill = sk;
                            new_skill = Some(sk);
                        }
                    }
                }
                "trigger_secret" => {
                    if !b.open {
                        b.open = true;
                        self.secrets += 1;
                        found_secret = true;
                    }
                }
                _ => {}
            }
        }
        if !trigger_targets.is_empty() {
            for b in &mut self.brushes {
                if matches!(b.classname.as_str(), "func_door" | "func_plat" | "func_door_secret")
                    && !b.targetname.is_empty()
                    && trigger_targets.iter().any(|t| t == &b.targetname)
                {
                    b.open = true;
                }
            }
        }
        if let Some((dest, dyaw)) = teleport_to {
            let mut np = [dest[0], dest[1], dest[2] + 4.0];
            for _ in 0..6 {
                if !self.is_solid(np) {
                    break;
                }
                np[2] += 4.0;
            }
            self.player.origin = np;
            self.player.prev_origin = np;
            self.player.yaw_deg = dyaw;
            self.player.prev_yaw_deg = dyaw;
            self.player.velocity = [0.0; 3];
            self.emit_audio("sound/misc/r_tele1.wav", np, 0.85, Some("[Teleport]"));
            self.set_message("Teleported!");
        }
        if let Some(msg) = lock_msg {
            self.set_message(msg);
        }
        if let Some(sk) = new_skill {
            self.set_message(format!("Difficulty set to {}", lq_core::skill_name(sk)));
        }
        if found_secret {
            self.set_message("You found a secret area!");
        }
    }

    fn update_brushes(&mut self) {
        let dt = TIC_DT as f32;
        for b in &mut self.brushes {
            if !matches!(b.classname.as_str(), "func_door" | "func_plat") {
                continue;
            }
            let goal = if b.open { Vec3::from(b.target_offset) } else { Vec3::ZERO };
            let cur = Vec3::from(b.offset);
            let delta = goal - cur;
            let dist = delta.length();
            if dist > 0.5 {
                let step = (b.speed * dt).min(dist);
                b.offset = (cur + delta.normalize() * step).to_array();
            }
        }
    }

    fn update_entities(&mut self) {
        let dt = TIC_DT as f32;
        let p = Vec3::from(self.player.origin);
        let p_eye = p + Vec3::new(0.0, 0.0, EYE_HEIGHT);
        let mut hits: Vec<(usize, i32)> = Vec::new();
        let mut enemy_shots: Vec<(Vec3, Vec3, i32)> = Vec::new();
        let mut pending_sfx: Vec<(&'static str, [f32; 3], f32, Option<&'static str>)> = Vec::new();
        let mut dmg_player = 0i32;

        let (alert_radius, atk_cd, move_speed, dmg_scale) = match self.skill {
            0 => (480.0f32, 78i32, 62.0f32, 0.75f32),
            1 => (560.0f32, 60i32, 75.0f32, 1.0f32),
            2 => (660.0f32, 45i32, 92.0f32, 1.3f32),
            _ => (780.0f32, 28i32, 112.0f32, 1.6f32),
        };

        for i in 0..self.entities.len() {
            if !self.entities[i].active {
                continue;
            }
            match self.entities[i].kind {
                EntityKind::Projectile => {
                    let v = Vec3::from(self.entities[i].velocity);
                    let np = Vec3::from(self.entities[i].origin) + v * dt;
                    self.entities[i].ttl -= 1;
                    let mut hit = self.entities[i].ttl <= 0
                        || is_solid_contents(self.map.hull_point_contents(0, 0, np.to_array()));
                    if !hit && self.entities[i].is_player_proj {
                        for (j, m) in self.entities.iter().enumerate() {
                            if !m.active || !m.alive || m.kind != EntityKind::Monster {
                                continue;
                            }
                            let hdist = ((m.origin[0] - np.x).powi(2) + (m.origin[1] - np.y).powi(2)).sqrt();
                            if hdist <= m.radius + 12.0 && (np.z - m.origin[2]).abs() <= 32.0 {
                                hits.push((j, self.entities[i].damage));
                                hit = true;
                                break;
                            }
                        }
                    } else if !hit && !self.entities[i].is_player_proj {
                        let p_center = p + Vec3::new(0.0, 0.0, 10.0);
                        if p_center.distance(np) <= 28.0 {
                            dmg_player += self.entities[i].damage;
                            hit = true;
                        }
                    }
                    if hit {
                        self.entities[i].active = false;
                    } else {
                        self.entities[i].origin = np.to_array();
                    }
                }
                EntityKind::Monster => {
                    let flying = is_flying_monster(&self.entities[i].classname);
                    let anim = monster_anim_frames(&self.entities[i].classname);

                    // Real floor-surface gravity for all ground monsters and all dead corpses (including killed flyers).
                    if !flying || !self.entities[i].alive {
                        let mut mo = self.entities[i].origin;
                        let mut vz = self.entities[i].velocity[2];
                        if let Some(fz) = self.floor_z_below(mo[0], mo[1], mo[2], 512.0) {
                            let tz = fz + 24.0;
                            if mo[2] > tz + 0.5 {
                                vz = (vz - GRAVITY * dt).max(-600.0);
                                mo[2] = (mo[2] + vz * dt).max(tz);
                                if mo[2] <= tz + 0.01 {
                                    mo[2] = tz;
                                    vz = 0.0;
                                }
                            } else {
                                mo[2] = tz;
                                vz = 0.0;
                            }
                        }
                        self.entities[i].origin = mo;
                        self.entities[i].velocity[2] = vz;
                    }

                    if !self.entities[i].alive {
                        self.entities[i].death_tic += dt * 12.0;
                        let step = self.entities[i].death_tic as u32;
                        self.entities[i].frame = (anim.death.0 + step).min(anim.death.1);
                        continue;
                    }

                    self.entities[i].anim_tic += dt * 8.0;
                    let (f0, f1) = if self.entities[i].alert { anim.run } else { anim.stand };
                    let count = (f1.saturating_sub(f0) + 1).max(1);
                    self.entities[i].frame = f0 + (self.entities[i].anim_tic as u32 % count);

                    let ep = Vec3::from(self.entities[i].origin);
                    let m_eye = ep + Vec3::new(0.0, 0.0, 8.0);
                    let dist = ep.distance(p);
                    if !self.entities[i].alert
                        && dist < alert_radius
                        && self.has_line_of_sight(m_eye.to_array(), p_eye.to_array())
                    {
                        self.entities[i].alert = true;
                        pending_sfx.push((anim.sight_sfx, ep.to_array(), 0.75, None));
                    }
                    if self.entities[i].alert {
                        let to = p - ep;
                        self.entities[i].yaw_deg = to.y.atan2(to.x).to_degrees();
                        if self.entities[i].attack_cd > 0 {
                            self.entities[i].attack_cd -= 1;
                        }
                        let is_ranged = matches!(
                            self.entities[i].classname.as_str(),
                            "monster_army"
                                | "monster_enforcer"
                                | "monster_wizard"
                                | "monster_ogre"
                                | "monster_hell_knight"
                                | "monster_shambler"
                                | "monster_shalrath"
                                | "monster_zombie"
                        );
                        if dist < 96.0 && self.entities[i].attack_cd == 0 {
                            self.entities[i].attack_cd = atk_cd;
                            let base_dmg = 6.0 + self.rand_f32() * 6.0;
                            dmg_player += (base_dmg * dmg_scale).round().max(1.0) as i32;
                            pending_sfx.push((anim.melee_sfx, ep.to_array(), 0.90, Some("[Monster attack]")));
                        } else if is_ranged
                            && dist >= 96.0
                            && dist < 640.0
                            && self.entities[i].attack_cd == 0
                            && self.has_line_of_sight(m_eye.to_array(), p_eye.to_array())
                        {
                            self.entities[i].attack_cd = atk_cd;
                            let shot_dir = (p_eye - m_eye).normalize_or_zero();
                            let proj_dmg = (6.0 * dmg_scale).round().max(1.0) as i32;
                            enemy_shots.push((m_eye + shot_dir * 18.0, shot_dir * 420.0, proj_dmg));
                            pending_sfx.push((anim.ranged_sfx, ep.to_array(), 0.90, Some("[Monster fire]")));
                        } else if dist > 58.0 && dist < 720.0 {
                            let hto = Vec3::new(to.x, to.y, 0.0).normalize_or_zero();
                            let step = hto * move_speed * dt;
                            let mut cand = [ep.x + step.x, ep.y + step.y, ep.z];
                            if flying {
                                let dz_step = to.z.clamp(-1.0, 1.0) * move_speed * 0.5 * dt;
                                cand[2] = ep.z + dz_step;
                                if !self.is_solid(cand) {
                                    self.entities[i].origin = cand;
                                }
                            } else if let Some(cand_fz) = self.floor_z_below(cand[0], cand[1], ep.z + 18.0, 54.0) {
                                let new_z = cand_fz + 24.0;
                                if new_z - ep.z <= 18.0
                                    && ep.z - new_z <= 24.0
                                    && self.has_supported_footing(cand[0], cand[1], cand_fz)
                                    && !self.is_solid([cand[0], cand[1], new_z])
                                {
                                    self.entities[i].origin = [cand[0], cand[1], new_z];
                                }
                            }
                        }
                    }
                }
                EntityKind::Pickup => {
                    self.entities[i].yaw_deg = (self.entities[i].yaw_deg + dt * 45.0).rem_euclid(360.0);
                }
                EntityKind::Prop => {
                    if self.entities[i].classname == "monster_zombie" {
                        self.entities[i].anim_tic += dt * 6.0;
                        self.entities[i].frame = 192 + (self.entities[i].anim_tic as u32 % 6);
                    } else {
                        self.entities[i].yaw_deg = (self.entities[i].yaw_deg + dt * 45.0).rem_euclid(360.0);
                    }
                }
            }
        }
        for (origin, vel, dmg) in enemy_shots {
            let id = self.next_id;
            self.next_id += 1;
            self.entities.push(SimEntity {
                id,
                classname: "enemy_proj".into(),
                kind: EntityKind::Projectile,
                model_path: "progs/spike.mdl".into(),
                origin: origin.to_array(),
                prev_origin: origin.to_array(),
                velocity: vel.to_array(),
                yaw_deg: vel.y.atan2(vel.x).to_degrees(),
                radius: 6.0,
                height: 6.0,
                hp: 1,
                alive: true,
                active: true,
                alert: false,
                frame: 0,
                anim_tic: 0.0,
                death_tic: 0.0,
                attack_cd: 0,
                is_player_proj: false,
                damage: dmg,
                splash: false,
                ttl: 120,
            });
        }
        for (sfx, pos, vol, sub) in pending_sfx {
            self.emit_audio(sfx, pos, vol, sub);
        }
        for (idx, d) in hits {
            self.damage_entity(idx, d);
        }
        if dmg_player > 0 && !self.player.god_mode {
            self.player.health = (self.player.health - dmg_player).max(0);
            self.player.damage_flash = 0.65;
            if self.player.health == 0 && !self.player.dead {
                self.player.dead = true;
                self.player.death_tics = 0;
                self.player.damage_flash = 1.0;
                let sfx = if self.player.eye_in_water {
                    "sound/player/h2odeath.wav"
                } else {
                    "sound/player/death1.wav"
                };
                self.emit_audio(sfx, self.player.origin, 1.0, Some("[You died]"));
                self.set_message("YOU DIED");
            } else if self.player.health > 0 {
                const PAIN_WAVS: [&str; 6] = [
                    "sound/player/pain1.wav",
                    "sound/player/pain2.wav",
                    "sound/player/pain3.wav",
                    "sound/player/pain4.wav",
                    "sound/player/pain5.wav",
                    "sound/player/pain6.wav",
                ];
                let pw = PAIN_WAVS[(self.tic as usize) % PAIN_WAVS.len()];
                self.emit_audio(pw, self.player.origin, 0.85, Some("[Pain]"));
            }
        }
        self.entities.retain(|e| e.active || e.kind == EntityKind::Monster);
    }

    pub fn state_hash(&self) -> u64 {
        let mut h = StateHasher::new();
        h.u32(self.skill as u32);
        h.u64(self.tic);
        h.u32(self.rng);
        for v in self.player.origin { h.f32(v); }
        h.f32(self.player.yaw_deg);
        h.f32(self.player.pitch_deg);
        h.i32(self.player.health);
        h.i32(self.player.armor);
        for a in self.player.ammo { h.i32(a); }
        h.u32(self.kills);
        h.u32(self.secrets);
        h.finish()
    }

    pub fn snapshot(&self) -> SimSnapshot {
        let active_ammo = self
            .player
            .weapon
            .ammo_slot()
            .map_or(-1, |s| self.player.ammo[s]);
        let mut dlights = Vec::new();
        if self.player.muzzle_flash > 0.1 {
            dlights.push(DynamicLight {
                pos: self.player.origin,
                color: [1.0, 0.85, 0.45],
                radius: 260.0 * self.player.muzzle_flash,
            });
        }
        for e in &self.entities {
            if e.active && e.kind == EntityKind::Projectile {
                dlights.push(DynamicLight {
                    pos: e.origin,
                    color: [1.0, 0.55, 0.18],
                    radius: 180.0,
                });
            }
        }
        let entities = self
            .entities
            .iter()
            .filter(|e| e.active && (e.alive || e.kind == EntityKind::Monster))
            .map(|e| EntitySnapshot {
                id: e.id,
                model_path: e.model_path.clone(),
                origin: e.origin,
                yaw_deg: e.yaw_deg,
                frame: e.frame,
                light: self.map.sample_light_at(e.origin),
                is_pickup: e.kind == EntityKind::Pickup,
            })
            .collect();
        let brush_offsets = self
            .brushes
            .iter()
            .filter(|b| b.offset[0].abs() > 0.01 || b.offset[1].abs() > 0.01 || b.offset[2].abs() > 0.01)
            .map(|b| (b.model_index, b.offset))
            .collect();

        SimSnapshot {
            map_name: self.map.name.clone(),
            skill: self.skill,
            tic: self.tic,
            time_sec: self.tic as f32 / TIC_RATE as f32,
            origin: self.player.origin,
            prev_origin: self.player.prev_origin,
            yaw_deg: self.player.yaw_deg,
            prev_yaw_deg: self.player.prev_yaw_deg,
            pitch_deg: self.player.pitch_deg,
            prev_pitch_deg: self.player.prev_pitch_deg,
            bob_offset: (self.player.bob_phase.sin()) * 2.2 * self.bob_scale,
            in_water: self.player.eye_in_water,
            health: self.player.health,
            armor: self.player.armor,
            ammo: self.player.ammo,
            active_ammo,
            weapon: self.player.weapon,
            weapon_model: self.player.weapon.view_model().into(),
            weapon_frame: self.player.weapon_frame,
            owned_weapons: self.player.owned_weapons,
            keys: self.player.keys,
            muzzle_flash: self.player.muzzle_flash,
            damage_flash: self.player.damage_flash,
            bonus_flash: self.player.bonus_flash,
            dead: self.player.dead,
            death_tics: self.player.death_tics,
            roll_deg: self.player.roll_deg,
            prev_roll_deg: self.player.prev_roll_deg,
            view_height: self.player.view_height,
            prev_view_height: self.player.prev_view_height,
            kills: self.kills,
            total_monsters: self.total_monsters,
            secrets: self.secrets,
            total_secrets: self.total_secrets,
            message: self.message.clone(),
            subtitles: self.subtitles.iter().map(|s| s.0.clone()).collect(),
            entities,
            brush_offsets,
            dlights,
            changelevel: self.changelevel_req.clone(),
            state_hash: self.state_hash(),
        }
    }

    pub fn save_json(&self) -> Result<String, SaveError> {
        let env = SaveEnvelope::new(
            self.map.name.clone(),
            self.state_hash(),
            SavePayload {
                tic: self.tic,
                skill: self.skill,
                rng: self.rng,
                player: self.player.clone(),
                entities: self.entities.clone(),
                brushes: self.brushes.clone(),
                kills: self.kills,
                secrets: self.secrets,
            },
        );
        env.to_json()
    }

    pub fn load_json(&mut self, json: &str) -> Result<(), SaveError> {
        let env: SaveEnvelope<SavePayload> = SaveEnvelope::from_json(json)?;
        let p = env.payload;
        self.tic = p.tic;
        self.skill = p.skill;
        self.rng = p.rng;
        self.player = p.player;
        self.entities = p.entities;
        self.brushes = p.brushes;
        self.kills = p.kills;
        self.secrets = p.secrets;
        Ok(())
    }
}

struct MonsterAnim {
    stand: (u32, u32),
    run: (u32, u32),
    death: (u32, u32),
    sight_sfx: &'static str,
    melee_sfx: &'static str,
    ranged_sfx: &'static str,
    pain_sfx: &'static str,
    death_sfx: &'static str,
}

fn monster_anim_frames(cn: &str) -> MonsterAnim {
    match cn {
        "monster_army" => MonsterAnim {
            stand: (0, 7), run: (73, 80), death: (8, 17),
            sight_sfx: "sound/soldier/sight1.wav",
            melee_sfx: "sound/soldier/sattck1.wav",
            ranged_sfx: "sound/soldier/sattck1.wav",
            pain_sfx: "sound/soldier/pain1.wav",
            death_sfx: "sound/soldier/death1.wav",
        },
        "monster_enforcer" => MonsterAnim {
            stand: (0, 6), run: (23, 30), death: (41, 54),
            sight_sfx: "sound/enforcer/sight1.wav",
            melee_sfx: "sound/enforcer/enfire.wav",
            ranged_sfx: "sound/enforcer/enfire.wav",
            pain_sfx: "sound/enforcer/pain1.wav",
            death_sfx: "sound/enforcer/death1.wav",
        },
        "monster_dog" => MonsterAnim {
            stand: (69, 77), run: (48, 59), death: (8, 16),
            sight_sfx: "sound/dog/dsight.wav",
            melee_sfx: "sound/dog/dattack1.wav",
            ranged_sfx: "sound/dog/dattack1.wav",
            pain_sfx: "sound/dog/dpain1.wav",
            death_sfx: "sound/dog/ddeath.wav",
        },
        "monster_ogre" => MonsterAnim {
            stand: (0, 8), run: (25, 32), death: (112, 125),
            sight_sfx: "sound/ogre/ogwake.wav",
            melee_sfx: "sound/ogre/ogsawatk.wav",
            ranged_sfx: "sound/weapons/grenade.wav",
            pain_sfx: "sound/ogre/ogpain1.wav",
            death_sfx: "sound/ogre/ogdth.wav",
        },
        "monster_knight" => MonsterAnim {
            stand: (0, 8), run: (9, 16), death: (76, 85),
            sight_sfx: "sound/knight/ksight.wav",
            melee_sfx: "sound/knight/sword1.wav",
            ranged_sfx: "sound/knight/sword1.wav",
            pain_sfx: "sound/knight/khurt.wav",
            death_sfx: "sound/knight/kdeath.wav",
        },
        "monster_hell_knight" => MonsterAnim {
            stand: (0, 8), run: (29, 36), death: (42, 53),
            sight_sfx: "sound/hknight/sight1.wav",
            melee_sfx: "sound/hknight/slash1.wav",
            ranged_sfx: "sound/hknight/attack1.wav",
            pain_sfx: "sound/hknight/pain1.wav",
            death_sfx: "sound/hknight/death1.wav",
        },
        "monster_demon1" => MonsterAnim {
            stand: (0, 12), run: (21, 26), death: (45, 53),
            sight_sfx: "sound/demon/sight2.wav",
            melee_sfx: "sound/demon/dhit2.wav",
            ranged_sfx: "sound/demon/djump.wav",
            pain_sfx: "sound/demon/dpain1.wav",
            death_sfx: "sound/demon/ddeath.wav",
        },
        "monster_wizard" => MonsterAnim {
            stand: (0, 14), run: (15, 28), death: (46, 53),
            sight_sfx: "sound/wizard/wsight.wav",
            melee_sfx: "sound/wizard/wattack.wav",
            ranged_sfx: "sound/wizard/wattack.wav",
            pain_sfx: "sound/wizard/wpain.wav",
            death_sfx: "sound/wizard/wdeath.wav",
        },
        "monster_zombie" => MonsterAnim {
            stand: (0, 14), run: (34, 51), death: (162, 173),
            sight_sfx: "sound/zombie/z_idle.wav",
            melee_sfx: "sound/zombie/z_shot1.wav",
            ranged_sfx: "sound/zombie/z_shot1.wav",
            pain_sfx: "sound/zombie/z_pain.wav",
            death_sfx: "sound/zombie/z_gib.wav",
        },
        "monster_shambler" => MonsterAnim {
            stand: (0, 16), run: (29, 34), death: (83, 93),
            sight_sfx: "sound/shambler/ssight.wav",
            melee_sfx: "sound/shambler/melee1.wav",
            ranged_sfx: "sound/shambler/sattck1.wav",
            pain_sfx: "sound/shambler/shurt2.wav",
            death_sfx: "sound/shambler/sdeath.wav",
        },
        "monster_shalrath" => MonsterAnim {
            stand: (0, 11), run: (0, 11), death: (16, 22),
            sight_sfx: "sound/shalrath/sight.wav",
            melee_sfx: "sound/shalrath/attack2.wav",
            ranged_sfx: "sound/shalrath/attack.wav",
            pain_sfx: "sound/shalrath/pain.wav",
            death_sfx: "sound/shalrath/death.wav",
        },
        "monster_tarbaby" => MonsterAnim {
            stand: (0, 0), run: (3, 18), death: (2, 2),
            sight_sfx: "sound/blob/sight1.wav",
            melee_sfx: "sound/blob/hit1.wav",
            ranged_sfx: "sound/blob/hit1.wav",
            pain_sfx: "sound/blob/land1.wav",
            death_sfx: "sound/blob/death1.wav",
        },
        "monster_fish" => MonsterAnim {
            stand: (39, 56), run: (39, 56), death: (18, 38),
            sight_sfx: "sound/fish/idle.wav",
            melee_sfx: "sound/fish/bite.wav",
            ranged_sfx: "sound/fish/bite.wav",
            pain_sfx: "sound/fish/bite.wav",
            death_sfx: "sound/fish/death.wav",
        },
        _ => MonsterAnim {
            stand: (0, 0), run: (0, 7), death: (0, 0),
            sight_sfx: "sound/soldier/sight1.wav",
            melee_sfx: "sound/soldier/sattck1.wav",
            ranged_sfx: "sound/soldier/sattck1.wav",
            pain_sfx: "sound/soldier/pain1.wav",
            death_sfx: "sound/player/udeath.wav",
        },
    }
}

fn is_flying_monster(cn: &str) -> bool {
    matches!(cn, "monster_wizard" | "monster_fish")
}

fn classify_entity(cn: &str) -> Option<(EntityKind, &'static str, i32, f32, f32)> {
    Some(match cn {
        "monster_army" => (EntityKind::Monster, "progs/soldier.mdl", 30, 16.0, 56.0),
        "monster_dog" => (EntityKind::Monster, "progs/dog.mdl", 25, 24.0, 40.0),
        "monster_ogre" => (EntityKind::Monster, "progs/ogre.mdl", 200, 28.0, 64.0),
        "monster_knight" => (EntityKind::Monster, "progs/knight.mdl", 75, 16.0, 56.0),
        "monster_hell_knight" => (EntityKind::Monster, "progs/hknight.mdl", 250, 20.0, 64.0),
        "monster_demon1" => (EntityKind::Monster, "progs/demon.mdl", 300, 32.0, 56.0),
        "monster_wizard" => (EntityKind::Monster, "progs/wizard.mdl", 80, 16.0, 48.0),
        "monster_zombie" => (EntityKind::Monster, "progs/zombie.mdl", 60, 16.0, 56.0),
        "monster_shambler" => (EntityKind::Monster, "progs/shambler.mdl", 600, 32.0, 88.0),
        "monster_shalrath" => (EntityKind::Monster, "progs/shalrath.mdl", 400, 32.0, 64.0),
        "monster_enforcer" => (EntityKind::Monster, "progs/enforcer.mdl", 80, 16.0, 56.0),
        "monster_tarbaby" => (EntityKind::Monster, "progs/tarbaby.mdl", 80, 16.0, 40.0),
        "monster_fish" => (EntityKind::Monster, "progs/fish.mdl", 25, 16.0, 28.0),
        "monster_oldone" => (EntityKind::Monster, "progs/oldone.mdl", 10000, 64.0, 192.0),

        "item_armor1" | "item_armor2" | "item_armorInv" => (EntityKind::Pickup, "progs/armor.mdl", 0, 18.0, 32.0),
        "item_health" => (EntityKind::Pickup, "progs/backpack.mdl", 0, 18.0, 24.0),
        "weapon_supershotgun" => (EntityKind::Pickup, "progs/g_shot.mdl", 0, 18.0, 28.0),
        "weapon_nailgun" => (EntityKind::Pickup, "progs/g_nail.mdl", 0, 18.0, 28.0),
        "weapon_supernailgun" => (EntityKind::Pickup, "progs/g_nail2.mdl", 0, 18.0, 28.0),
        "weapon_grenadelauncher" => (EntityKind::Pickup, "progs/g_rock.mdl", 0, 18.0, 28.0),
        "weapon_rocketlauncher" => (EntityKind::Pickup, "progs/g_rock2.mdl", 0, 18.0, 28.0),
        "weapon_lightning" => (EntityKind::Pickup, "progs/g_light.mdl", 0, 18.0, 28.0),
        "item_key1" => (EntityKind::Pickup, "progs/w_s_key.mdl", 0, 14.0, 24.0),
        "item_key2" => (EntityKind::Pickup, "progs/w_g_key.mdl", 0, 14.0, 24.0),
        "item_sigil" => (EntityKind::Pickup, "progs/end1.mdl", 0, 18.0, 32.0),
        "item_artifact_invulnerability" => (EntityKind::Pickup, "progs/invulner.mdl", 0, 16.0, 28.0),
        "item_artifact_super_damage" => (EntityKind::Pickup, "progs/quaddama.mdl", 0, 16.0, 28.0),
        "light_torch_small_walltorch" => (EntityKind::Prop, "progs/flame.mdl", 0, 8.0, 24.0),
        "light_flame_large_yellow" | "light_flame_small_yellow" => (EntityKind::Prop, "progs/flame2.mdl", 0, 8.0, 24.0),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use lq_bsp::{BspFormat, EntityDict};

    fn make_test_map(ents: Vec<EntityDict>) -> BspMap {
        BspMap {
            name: "test".into(),
            format: BspFormat::Bsp2,
            entities: ents,
            planes: vec![],
            textures: vec![],
            vertices: vec![],
            visibility: vec![],
            nodes: vec![],
            texinfos: vec![],
            faces: vec![],
            lighting: vec![],
            lit_rgb: None,
            clipnodes: vec![],
            leafs: vec![],
            mark_surfaces: vec![],
            edges: vec![],
            surfedges: vec![],
            models: vec![],
        }
    }

    fn ent(pairs: &[(&str, &str)]) -> EntityDict {
        let mut e = EntityDict::default();
        for (k, v) in pairs {
            e.fields.insert((*k).to_string(), (*v).to_string());
        }
        e
    }

    #[test]
    fn difficulty_spawnflags_and_scaling() {
        let ents = vec![
            ent(&[("classname", "info_player_start"), ("origin", "0 0 0")]),
            ent(&[("classname", "monster_army"), ("origin", "32 0 0")]), // all skills
            ent(&[("classname", "monster_ogre"), ("origin", "40 0 0"), ("spawnflags", "256")]), // not easy
            ent(&[("classname", "monster_demon1"), ("origin", "48 0 0"), ("spawnflags", "768")]), // hard/nm only
        ];
        let map = make_test_map(ents);
        let mut easy = QuakeSim::new(map.clone(), 0);
        let normal = QuakeSim::new(map.clone(), 1);
        let hard = QuakeSim::new(map.clone(), 2);
        let mut nm = QuakeSim::new(map, 3);

        assert_eq!(easy.total_monsters, 1);
        assert_eq!(normal.total_monsters, 2);
        assert_eq!(hard.total_monsters, 3);
        assert_eq!(nm.total_monsters, 3);

        // Verify Nightmare attacks faster and hits harder than Easy.
        easy.entities[0].alert = true;
        nm.entities[0].alert = true;
        easy.update_entities();
        nm.update_entities();
        assert!(nm.entities[0].attack_cd < easy.entities[0].attack_cd);
        assert!(100 - nm.player.health >= 100 - easy.player.health);
        assert_eq!(easy.state_hash() != nm.state_hash(), true);
    }

    #[test]
    fn real_maps_block_walking_through_walls() {
        let zip_path = std::path::Path::new("../../assets/mc_q30th_jam/mc_q30th_jam.zip");
        if !zip_path.is_file() {
            return;
        }
        let mut vfs = lq_pak::Vfs::new();
        vfs.mount_zip(zip_path, Some("mc_q30th_jam")).expect("mount zip");

        for map_name in ["start", "mc_q30th_atom1k"] {
            let raw = vfs.read(&format!("maps/{map_name}.bsp")).expect("read bsp");
            let bsp = BspMap::parse(map_name, &raw, None).expect("parse bsp");
            for dir_idx in 0..8 {
                let yaw = dir_idx as f32 * 45.0;
                let mut sim = QuakeSim::new(bsp.clone(), 1);
                sim.player.yaw_deg = yaw;
                let spawn_z = sim.player.origin[2];
                for t in 0..120 {
                    sim.tick(MoveCmd { forward: 1.0, ..Default::default() });
                    assert!(
                        !sim.is_solid(sim.player.origin),
                        "player entered solid on {map_name} yaw={yaw} tic={t} pos={:?}",
                        sim.player.origin
                    );
                }
                if map_name == "start" && (dir_idx == 0 || dir_idx == 4) {
                    // Pushing straight East/West in start.bsp must stop at the courtyard walls.
                    let x = sim.player.origin[0];
                    assert!(
                        (-120.0..=240.0).contains(&x),
                        "player tunneled through start.bsp wall! yaw={yaw} x={x}"
                    );
                    assert!(
                        sim.player.origin[2] < spawn_z + 32.0,
                        "player climbed over wall on start.bsp! yaw={yaw} z={}",
                        sim.player.origin[2]
                    );
                }
            }
        }
    }

    #[test]
    fn brush_wall_blocks_player() {
        use lq_bsp::{BspClipNode, BspModel, BspPlane};
        // Simple box brush at X in [40, 80], Y in [-40, 40], Z in [-24, 64].
        let planes = vec![
            BspPlane { normal: [1.0, 0.0, 0.0], dist: 80.0, plane_type: 0 },
            BspPlane { normal: [1.0, 0.0, 0.0], dist: 40.0, plane_type: 0 },
        ];
        // Clipnode 0: x >= 80 -> empty (-1), else clipnode 1
        // Clipnode 1: x >= 40 -> solid (-2), else empty (-1)
        let clipnodes = vec![
            BspClipNode { plane_num: 0, children: [-1, 1] },
            BspClipNode { plane_num: 1, children: [-2, -1] },
        ];
        let models = vec![
            BspModel { mins: [-500.0; 3], maxs: [500.0; 3], origin: [0.0; 3], headnode: [0, -1, -1, -1], vis_leafs: 0, first_face: 0, num_faces: 0 },
            BspModel { mins: [40.0, -40.0, -1000.0], maxs: [80.0, 40.0, 1000.0], origin: [0.0; 3], headnode: [0, 0, 0, 0], vis_leafs: 0, first_face: 0, num_faces: 0 },
        ];
        let ents = vec![
            ent(&[("classname", "info_player_start"), ("origin", "0 0 0")]),
            ent(&[("classname", "func_wall"), ("model", "*1")]),
        ];
        let mut map = make_test_map(ents);
        map.planes = planes;
        map.clipnodes = clipnodes;
        map.models = models;
        let mut sim = QuakeSim::new(map, 1);
        sim.player.yaw_deg = 0.0;
        for _ in 0..80 {
            sim.tick(MoveCmd { forward: 1.0, ..Default::default() });
        }
        assert!(sim.player.origin[0] < 40.0, "player walked through func_wall: x={}", sim.player.origin[0]);
    }

    #[test]
    fn shotgun_kills_monster_at_torso_aim() {
        let ents = vec![
            ent(&[("classname", "info_player_start"), ("origin", "0 0 0"), ("angle", "0")]),
            ent(&[("classname", "monster_army"), ("origin", "200 0 0")]),
        ];
        let mut sim = QuakeSim::new(make_test_map(ents), 1);
        sim.player.on_ground = true;
        // Empty test map has no floor, so pin monster back at z=0 after droptofloor().
        sim.entities[0].origin = [200.0, 0.0, 0.0];
        // Aim directly at monster torso (origin.z + 4.0) from eye (origin.z + 22.0).
        let dz = 4.0 - EYE_HEIGHT;
        sim.player.pitch_deg = (-dz).atan2(200.0).to_degrees();
        sim.fire_weapon();
        assert_eq!(sim.kills, 0, "first blast (28 dmg) should injure 30 HP grunt");
        sim.fire_weapon();
        assert_eq!(sim.kills, 1, "second blast should kill 30 HP grunt");
    }

    #[test]
    fn monsters_drop_to_floor_and_never_float() {
        let zip_path = std::path::Path::new("../../assets/mc_q30th_jam/mc_q30th_jam.zip");
        if !zip_path.is_file() {
            return;
        }
        let mut vfs = lq_pak::Vfs::new();
        vfs.mount_zip(zip_path, Some("mc_q30th_jam")).expect("mount zip");
        let raw = vfs.read("maps/mc_q30th_atom1k.bsp").expect("read atom1k");
        let bsp = BspMap::parse("mc_q30th_atom1k", &raw, None).expect("parse atom1k");
        let mut sim = QuakeSim::new(bsp, 1);

        let grunt = sim
            .entities
            .iter()
            .find(|e| e.classname == "monster_army" && (e.origin[0] + 48.0).abs() < 4.0 && (e.origin[1] + 1408.0).abs() < 4.0)
            .expect("bridge grunt");
        assert!(grunt.origin[2] <= 26.0, "grunt floated above bridge floor: z={}", grunt.origin[2]);

        for e in &mut sim.entities {
            if e.kind == EntityKind::Monster {
                e.alert = true;
            }
        }
        sim.player.god_mode = true;
        for _ in 0..180 {
            sim.tick(MoveCmd::default());
        }
        for e in &sim.entities {
            if !e.active {
                continue;
            }
            let d = ((e.origin[0] - sim.player.origin[0]).powi(2) + (e.origin[1] - sim.player.origin[1]).powi(2)).sqrt();
            if d >= 1200.0 {
                continue;
            }
            if e.alive && e.kind == EntityKind::Monster && !is_flying_monster(&e.classname) && e.velocity[2].abs() < 1.0 {
                if let Some(fz) = sim.floor_z_below(e.origin[0], e.origin[1], e.origin[2], 512.0) {
                    assert!(
                        (e.origin[2] - (fz + 24.0)).abs() <= 2.5,
                        "ground monster {} hovering/sunk at {:?} (floor_z={fz})!",
                        e.classname, e.origin
                    );
                }
            } else if e.kind == EntityKind::Pickup {
                if let Some(fz) = sim.floor_z_below(e.origin[0], e.origin[1], e.origin[2] + 12.0, 512.0) {
                    assert!(
                        (e.origin[2] - fz).abs() <= 2.5,
                        "pickup {} hovering/sunk at {:?} (floor_z={fz})!",
                        e.classname, e.origin
                    );
                }
            }
        }
    }

    #[test]
    fn monster_death_animates_and_leaves_corpse() {
        let ents = vec![
            ent(&[("classname", "info_player_start"), ("origin", "0 0 0"), ("angle", "0")]),
            ent(&[("classname", "monster_army"), ("origin", "120 0 0")]),
        ];
        let mut sim = QuakeSim::new(make_test_map(ents), 1);
        sim.entities[0].origin = [120.0, 0.0, 0.0];
        let anim = monster_anim_frames("monster_army");

        // Deal lethal damage to the grunt.
        sim.damage_entity(0, 100);
        assert!(!sim.entities[0].alive);
        assert_eq!(sim.kills, 1);
        assert_eq!(sim.entities[0].frame, anim.death.0);

        // Advance simulation and verify death animation plays to final corpse frame and stays rendered.
        for _ in 0..90 {
            sim.tick(MoveCmd::default());
        }
        assert_eq!(sim.entities[0].frame, anim.death.1);
        let snap = sim.snapshot();
        let corpse = snap
            .entities
            .iter()
            .find(|e| e.id == sim.entities[0].id)
            .expect("dead monster corpse must remain in snapshot");
        assert_eq!(corpse.frame, anim.death.1);
    }

    #[test]
    fn player_death_drops_and_rolls_camera() {
        let ents = vec![
            ent(&[("classname", "info_player_start"), ("origin", "0 0 0")]),
            ent(&[("classname", "monster_army"), ("origin", "32 0 0")]),
        ];
        let mut sim = QuakeSim::new(make_test_map(ents), 3);
        sim.player.health = 1;
        sim.entities[0].alert = true;
        sim.update_entities();
        assert!(sim.player.dead);
        assert_eq!(sim.player.health, 0);
        assert_eq!(sim.message.as_deref(), Some("YOU DIED"));

        for _ in 0..45 {
            sim.tick(MoveCmd::default());
        }
        assert!(sim.player.death_tics >= 36);
        assert!((sim.player.roll_deg - 76.0).abs() < 0.5, "roll_deg={}", sim.player.roll_deg);
        assert!((sim.player.view_height - (-10.0)).abs() < 0.5, "view_height={}", sim.player.view_height);

        let snap = sim.snapshot();
        assert!(snap.dead);
        let (eye, _, _, roll) = snap.interpolated_camera(1.0);
        assert!((roll - 76.0).abs() < 0.5);
        assert!(eye[2] < sim.player.origin[2], "death camera eye should drop below origin.z");
    }

    #[test]
    fn trigger_teleport_moves_player_to_destination() {
        use lq_bsp::BspModel;
        let ents = vec![
            ent(&[("classname", "info_player_start"), ("origin", "0 0 0")]),
            ent(&[("classname", "trigger_teleport"), ("model", "*1"), ("target", "dest1")]),
            ent(&[("classname", "info_teleport_destination"), ("targetname", "dest1"), ("origin", "500 200 100"), ("angle", "90")]),
        ];
        let mut map = make_test_map(ents);
        map.models = vec![
            BspModel { mins: [-1000.0; 3], maxs: [1000.0; 3], origin: [0.0; 3], headnode: [0, -1, -1, -1], vis_leafs: 0, first_face: 0, num_faces: 0 },
            BspModel { mins: [-32.0, -32.0, -32.0], maxs: [32.0, 32.0, 32.0], origin: [0.0; 3], headnode: [0, -1, -1, -1], vis_leafs: 0, first_face: 0, num_faces: 0 },
        ];
        let mut sim = QuakeSim::new(map, 1);
        sim.check_triggers();
        assert!((sim.player.origin[0] - 500.0).abs() < 1.0);
        assert!((sim.player.origin[1] - 200.0).abs() < 1.0);
        assert!((sim.player.origin[2] - 104.0).abs() < 1.0);
        assert!((sim.player.yaw_deg - 90.0).abs() < 0.1);
    }

    #[test]
    fn quake_mirrored_maps_collision_and_grounding() {
        let zip_path = std::path::Path::new("../../assets/quake_mirrored/quake_mirrored_v1.1.zip");
        if !zip_path.is_file() {
            return;
        }
        let mut vfs = lq_pak::Vfs::new();
        vfs.mount_zip(zip_path, None).expect("mount quake_mirrored zip");

        for map_name in ["start", "e1m1", "e3m1"] {
            let raw = vfs.read(&format!("maps/{map_name}.bsp")).expect("read mirrored bsp");
            let bsp = BspMap::parse(map_name, &raw, None).expect("parse mirrored bsp");
            for dir_idx in 0..8 {
                let yaw = dir_idx as f32 * 45.0;
                let mut sim = QuakeSim::new(bsp.clone(), 1);
                sim.player.yaw_deg = yaw;
                for t in 0..100 {
                    sim.tick(MoveCmd { forward: 1.0, ..Default::default() });
                    assert!(
                        !sim.is_solid(sim.player.origin),
                        "player entered solid on mirrored {map_name} yaw={yaw} tic={t} pos={:?}",
                        sim.player.origin
                    );
                }
            }

            let sim = QuakeSim::new(bsp, 1);
            if map_name == "start" {
                assert_eq!(sim.total_monsters, 0, "crucified zombies on start.bsp must not count as active monsters");
                let cruc = sim
                    .entities
                    .iter()
                    .filter(|e| e.classname == "monster_zombie" && e.kind == EntityKind::Prop)
                    .count();
                assert!(cruc > 0, "expected crucified zombies as props on mirrored start.bsp");
            }
            for e in &sim.entities {
                if !e.active {
                    continue;
                }
                let d = ((e.origin[0] - sim.player.origin[0]).powi(2) + (e.origin[1] - sim.player.origin[1]).powi(2)).sqrt();
                if d >= 1400.0 {
                    continue;
                }
                if e.kind == EntityKind::Monster && !is_flying_monster(&e.classname) {
                    if let Some(fz) = sim.floor_z_below(e.origin[0], e.origin[1], e.origin[2], 512.0) {
                        assert!(
                            (e.origin[2] - (fz + 24.0)).abs() <= 2.5,
                            "mirrored {map_name} ground monster {} hovering at {:?} (floor_z={fz})",
                            e.classname, e.origin
                        );
                    }
                } else if e.kind == EntityKind::Pickup {
                    if let Some(fz) = sim.floor_z_below(e.origin[0], e.origin[1], e.origin[2] + 12.0, 512.0) {
                        assert!(
                            (e.origin[2] - fz).abs() <= 2.5,
                            "mirrored {map_name} pickup {} hovering at {:?} (floor_z={fz})",
                            e.classname, e.origin
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn monster_attacks_shots_sight_and_pain_emit_valid_wavs() {
        // 1) Verify melee attack, ranged shot, sight, monster pain & player pain emit expected WAV cues.
        let ents = vec![
            ent(&[("classname", "info_player_start"), ("origin", "0 0 0")]),
            ent(&[("classname", "monster_dog"), ("origin", "48 0 0")]),
            ent(&[("classname", "monster_army"), ("origin", "200 0 0")]),
        ];
        let mut sim = QuakeSim::new(make_test_map(ents), 1);
        sim.update_entities();
        let cues: Vec<String> = sim.drain_audio().into_iter().map(|c| c.wav_path).collect();
        assert!(cues.iter().any(|p| p == "sound/dog/dsight.wav"), "missing dog sight: {cues:?}");
        assert!(cues.iter().any(|p| p == "sound/dog/dattack1.wav"), "missing dog melee: {cues:?}");
        assert!(cues.iter().any(|p| p == "sound/soldier/sight1.wav"), "missing soldier sight: {cues:?}");
        assert!(cues.iter().any(|p| p == "sound/soldier/sattck1.wav"), "missing soldier shot: {cues:?}");
        assert!(cues.iter().any(|p| p.starts_with("sound/player/pain")), "missing player pain: {cues:?}");

        sim.damage_entity(1, 5);
        let pain_cues: Vec<String> = sim.drain_audio().into_iter().map(|c| c.wav_path).collect();
        assert!(pain_cues.iter().any(|p| p == "sound/soldier/pain1.wav"), "missing soldier pain: {pain_cues:?}");

        // 2) When LibreQuake PAKs exist, confirm every single referenced WAV exists & parses cleanly!
        let base = std::path::Path::new("../../assets/librequake");
        if base.is_dir() {
            let vfs = lq_pak::Vfs::open_standard(base, None).expect("open librequake");
            for cn in [
                "monster_army", "monster_enforcer", "monster_dog", "monster_ogre",
                "monster_knight", "monster_hell_knight", "monster_demon1", "monster_wizard",
                "monster_zombie", "monster_shambler", "monster_shalrath", "monster_tarbaby",
                "monster_fish",
            ] {
                let a = monster_anim_frames(cn);
                for wav_path in [a.sight_sfx, a.melee_sfx, a.ranged_sfx, a.pain_sfx, a.death_sfx] {
                    let bytes = vfs.read(wav_path)
                        .unwrap_or_else(|| panic!("missing WAV for {cn}: {wav_path}"));
                    assert!(
                        lq_pak::WavSound::parse(&bytes).is_some(),
                        "failed to parse WAV for {cn}: {wav_path}"
                    );
                }
            }
            for pwav in [
                "sound/player/pain1.wav", "sound/player/pain2.wav", "sound/player/pain3.wav",
                "sound/player/pain4.wav", "sound/player/pain5.wav", "sound/player/pain6.wav",
                "sound/player/death1.wav", "sound/player/h2odeath.wav",
            ] {
                let bytes = vfs.read(pwav).unwrap_or_else(|| panic!("missing player WAV: {pwav}"));
                assert!(lq_pak::WavSound::parse(&bytes).is_some(), "failed to parse {pwav}");
            }
        }
    }

    #[test]
    fn water_move_accelerates_and_steps_out_of_shallow_water() {
        let base = std::path::Path::new("../../assets/librequake");
        if !base.is_dir() {
            return;
        }
        let vfs = lq_pak::Vfs::open_standard(base, None).expect("open librequake");
        let Some(raw) = vfs.read("maps/lq_e0m1.bsp") else {
            return;
        };
        let bsp = lq_bsp::BspMap::parse("lq_e0m1", &raw, None).expect("parse lq_e0m1");
        let mut sim = QuakeSim::new(bsp, 1);
        // `lq_e0m1` drops from its elevated spawn shaft into the starting water pool.
        let mut saw_water = false;
        for _ in 0..90 {
            sim.tick(MoveCmd::default());
            if sim.player.in_water || sim.point_contents(sim.player.origin) == -3 {
                saw_water = true;
                break;
            }
        }
        assert!(saw_water, "expected player to drop into water in lq_e0m1 (origin={:?}, contents={})", sim.player.origin, sim.point_contents(sim.player.origin));
        let p0 = sim.player.origin;
        // Move forward smoothly for 2 seconds and confirm real water movement achieves substantial distance.
        for _ in 0..144 {
            sim.tick(MoveCmd { forward: 1.0, ..Default::default() });
        }
        let p1 = sim.player.origin;
        let dist = ((p1[0] - p0[0]).powi(2) + (p1[1] - p0[1]).powi(2)).sqrt();
        assert!(dist > 100.0, "expected water movement in lq_e0m1 to exceed 100u, got {dist:.1}");
    }
}
