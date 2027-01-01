//! `lq-input` — unified keyboard, raw mouse, and USB/Bluetooth gamepad support
//! (Xbox Series/One, PS5 DualSense, PS4 DualShock 4, Switch Pro, Generic HID) + TOML config.

use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;

use gilrs::{Axis, Button, Event, EventType, GamepadId, Gilrs};
use lq_sim::{buttons, MoveCmd};
use serde::{Deserialize, Serialize};
use winit::keyboard::KeyCode;

fn default_skill() -> u8 {
    1
}

fn default_music_volume() -> f32 {
    0.38
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InputConfig {
    pub fov: f32,
    #[serde(default = "default_skill")]
    pub skill: u8,
    pub preset: String,
    pub crt: bool,
    pub overbright: bool,
    pub subtitles: bool,
    pub bob_scale: f32,
    pub volume: f32,
    #[serde(default = "default_music_volume")]
    pub music_volume: f32,
    pub mouse_sens: f32,
    pub invert_y: bool,
    pub left_deadzone: f32,
    pub right_deadzone: f32,
    pub look_sens: f32,
    pub look_curve: f32,
    pub trigger_threshold: f32,
}

impl Default for InputConfig {
    fn default() -> Self {
        Self {
            fov: 90.0,
            skill: 1,
            preset: "classic-plus".into(),
            crt: false,
            overbright: true,
            subtitles: false,
            bob_scale: 1.0,
            volume: 0.8,
            music_volume: 0.38,
            mouse_sens: 1.0,
            invert_y: false,
            left_deadzone: 0.16,
            right_deadzone: 0.14,
            look_sens: 1.0,
            look_curve: 1.65,
            trigger_threshold: 0.25,
        }
    }
}

impl InputConfig {
    pub fn path() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("librequake-rs")
            .join("config.toml")
    }

    pub fn load_or_default() -> Self {
        fs::read_to_string(Self::path())
            .ok()
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let p = Self::path();
        if let Some(par) = p.parent() {
            let _ = fs::create_dir_all(par);
        }
        if let Ok(t) = toml::to_string_pretty(self) {
            let _ = fs::write(p, t);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PadKind {
    Ps5DualSense,
    Ps4DualShock,
    Xbox,
    SwitchPro,
    Generic,
}

impl PadKind {
    pub fn detect(name: &str, vid: Option<u16>, pid: Option<u16>) -> Self {
        let l = name.to_ascii_lowercase();
        if vid == Some(0x054C) {
            if pid == Some(0x0CE6) || pid == Some(0x0DF2) || l.contains("dualsense") || l.contains("ps5") {
                Self::Ps5DualSense
            } else {
                Self::Ps4DualShock
            }
        } else if l.contains("dualsense") || l.contains("ps5") {
            Self::Ps5DualSense
        } else if l.contains("dualshock") || l.contains("ps4") {
            Self::Ps4DualShock
        } else if vid == Some(0x045E) || l.contains("xbox") || l.contains("xinput") {
            Self::Xbox
        } else if vid == Some(0x057E) || l.contains("switch") || l.contains("pro controller") {
            Self::SwitchPro
        } else {
            Self::Generic
        }
    }

    pub fn prompt(self) -> &'static str {
        match self {
            Self::Ps5DualSense => "PS5: [LS] MOVE  [RS] AIM  [R2] FIRE  [X] JUMP  [L1/R1] WEAPON  [OPTIONS] MENU",
            Self::Ps4DualShock => "PS4: [LS] MOVE  [RS] AIM  [R2] FIRE  [X] JUMP  [L1/R1] WEAPON  [OPTIONS] MENU",
            Self::Xbox => "XBOX: [LS] MOVE  [RS] AIM  [RT] FIRE  [A] JUMP  [LB/RB] WEAPON  [MENU] PAUSE",
            Self::SwitchPro => "SWITCH: [LS] MOVE  [RS] AIM  [ZR] FIRE  [B] JUMP  [L/R] WEAPON  [+] PAUSE",
            Self::Generic => "PAD: [LS] MOVE  [RS] AIM  [R2] FIRE  [SOUTH] JUMP  [L1/R1] WEAPON  [START] PAUSE",
        }
    }
}

pub fn filter_stick(x: f32, y: f32, dz: f32, curve: f32) -> (f32, f32) {
    let m = (x * x + y * y).sqrt();
    if m <= dz { return (0.0, 0.0); }
    let norm = ((m - dz) / (1.0 - dz).max(0.01)).clamp(0.0, 1.0);
    let s = norm.powf(curve.max(0.5)) / m;
    (x * s, y * s)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiAction {
    MenuUp,
    MenuDown,
    MenuLeft,
    MenuRight,
    MenuConfirm,
    MenuBack,
    SelectSkill(u8),
    ToggleAttract,
    NextDemo,
    ToggleTelemetry,
    ToggleSubtitles,
    ToggleCrt,
    ToggleMusic,
    CyclePreset,
    QuickSave,
    QuickLoad,
    Pause,
    Restart,
    PadDisconnected,
}

pub struct InputSystem {
    keys: HashSet<KeyCode>,
    mdx: f32,
    mdy: f32,
    mfire: bool,
    pending_impulse: u8,
    wheel_next: bool,
    wheel_prev: bool,
    actions: Vec<UiAction>,
    gilrs: Option<Gilrs>,
    active_pad: Option<GamepadId>,
    prev_r1: bool,
    prev_l1: bool,
    prev_up: bool,
    prev_down: bool,
    prev_left: bool,
    prev_right: bool,
    prev_south: bool,
    prev_east: bool,
    prev_start: bool,
}

impl InputSystem {
    pub fn new() -> Self {
        let gilrs = Gilrs::new().ok();
        let active_pad = gilrs.as_ref().and_then(|g| g.gamepads().next().map(|(id, _)| id));
        Self {
            keys: HashSet::new(),
            mdx: 0.0,
            mdy: 0.0,
            mfire: false,
            pending_impulse: 0,
            wheel_next: false,
            wheel_prev: false,
            actions: Vec::new(),
            gilrs,
            active_pad,
            prev_r1: false,
            prev_l1: false,
            prev_up: false,
            prev_down: false,
            prev_left: false,
            prev_right: false,
            prev_south: false,
            prev_east: false,
            prev_start: false,
        }
    }

    pub fn on_key(&mut self, code: KeyCode, pressed: bool) {
        if pressed {
            if self.keys.insert(code) {
                match code {
                    KeyCode::ArrowUp | KeyCode::KeyW => self.actions.push(UiAction::MenuUp),
                    KeyCode::ArrowDown | KeyCode::KeyS => self.actions.push(UiAction::MenuDown),
                    KeyCode::ArrowLeft | KeyCode::KeyA => self.actions.push(UiAction::MenuLeft),
                    KeyCode::ArrowRight | KeyCode::KeyD => self.actions.push(UiAction::MenuRight),
                    KeyCode::Enter => self.actions.push(UiAction::MenuConfirm),
                    KeyCode::Space => self.actions.push(UiAction::MenuConfirm),
                    KeyCode::Escape => self.actions.push(UiAction::Pause),
                    KeyCode::Backspace => self.actions.push(UiAction::MenuBack),
                    KeyCode::KeyM => self.actions.push(UiAction::ToggleAttract),
                    KeyCode::KeyN => self.actions.push(UiAction::NextDemo),
                    KeyCode::F3 => self.actions.push(UiAction::ToggleCrt),
                    KeyCode::F4 => self.actions.push(UiAction::ToggleTelemetry),
                    KeyCode::F5 => self.actions.push(UiAction::QuickSave),
                    KeyCode::F6 => self.actions.push(UiAction::ToggleSubtitles),
                    KeyCode::F7 => self.actions.push(UiAction::CyclePreset),
                    KeyCode::F8 => self.actions.push(UiAction::ToggleMusic),
                    KeyCode::F9 => self.actions.push(UiAction::QuickLoad),
                    KeyCode::KeyR => self.actions.push(UiAction::Restart),
                    KeyCode::Digit1 => { self.pending_impulse = 1; self.actions.push(UiAction::SelectSkill(0)); }
                    KeyCode::Digit2 => { self.pending_impulse = 2; self.actions.push(UiAction::SelectSkill(1)); }
                    KeyCode::Digit3 => { self.pending_impulse = 3; self.actions.push(UiAction::SelectSkill(2)); }
                    KeyCode::Digit4 => { self.pending_impulse = 4; self.actions.push(UiAction::SelectSkill(3)); }
                    KeyCode::Digit5 => self.pending_impulse = 5,
                    KeyCode::Digit6 => self.pending_impulse = 6,
                    KeyCode::Digit7 => self.pending_impulse = 7,
                    KeyCode::Digit8 => self.pending_impulse = 8,
                    _ => {}
                }
            }
        } else {
            self.keys.remove(&code);
        }
    }

    pub fn on_mouse_motion(&mut self, dx: f64, dy: f64) {
        self.mdx += dx as f32;
        self.mdy += dy as f32;
    }

    pub fn on_mouse_button(&mut self, left: bool, pressed: bool) {
        if left {
            self.mfire = pressed;
        }
    }

    pub fn on_mouse_wheel(&mut self, y: f32) {
        if y > 0.1 { self.wheel_prev = true; }
        else if y < -0.1 { self.wheel_next = true; }
    }

    pub fn drain_actions(&mut self) -> Vec<UiAction> {
        std::mem::take(&mut self.actions)
    }

    pub fn prompt_summary(&self) -> Option<String> {
        let g = self.gilrs.as_ref()?;
        let id = self.active_pad?;
        let gp = g.gamepad(id);
        if !gp.is_connected() { return None; }
        Some(PadKind::detect(gp.name(), gp.vendor_id(), gp.product_id()).prompt().to_string())
    }

    pub fn poll_gamepad_events(&mut self) {
        let Some(g) = self.gilrs.as_mut() else { return; };
        while let Some(Event { id, event, .. }) = g.next_event() {
            match event {
                EventType::Connected => {
                    let gp = g.gamepad(id);
                    tracing::info!("Gamepad connected: {}", gp.name());
                    self.active_pad = Some(id);
                }
                EventType::Disconnected => {
                    tracing::info!("Gamepad disconnected: {id}");
                    if self.active_pad == Some(id) {
                        self.active_pad = g.gamepads().next().map(|(gid, _)| gid);
                        self.actions.push(UiAction::PadDisconnected);
                    }
                }
                _ => {
                    if self.active_pad.is_none() {
                        self.active_pad = Some(id);
                    }
                }
            }
        }
        if let Some(id) = self.active_pad {
            let gp = g.gamepad(id);
            if gp.is_connected() {
                let up = gp.is_pressed(Button::DPadUp);
                let down = gp.is_pressed(Button::DPadDown);
                let left = gp.is_pressed(Button::DPadLeft);
                let right = gp.is_pressed(Button::DPadRight);
                let south = gp.is_pressed(Button::South);
                let east = gp.is_pressed(Button::East);
                let start = gp.is_pressed(Button::Start);
                if up && !self.prev_up { self.actions.push(UiAction::MenuUp); }
                if down && !self.prev_down { self.actions.push(UiAction::MenuDown); }
                if left && !self.prev_left { self.actions.push(UiAction::MenuLeft); }
                if right && !self.prev_right { self.actions.push(UiAction::MenuRight); }
                if south && !self.prev_south { self.actions.push(UiAction::MenuConfirm); }
                if east && !self.prev_east { self.actions.push(UiAction::MenuBack); }
                if start && !self.prev_start { self.actions.push(UiAction::Pause); }
                self.prev_up = up;
                self.prev_down = down;
                self.prev_left = left;
                self.prev_right = right;
                self.prev_south = south;
                self.prev_east = east;
                self.prev_start = start;
            }
        }
    }

    pub fn build_move_cmd(&mut self, cfg: &InputConfig) -> MoveCmd {
        self.poll_gamepad_events();
        let (mut mx, mut my, mut lx, mut ly) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        let (mut pad_fire, mut pad_jump) = (false, false);
        let (mut pad_next, mut pad_prev) = (false, false);

        if let (Some(g), Some(id)) = (self.gilrs.as_ref(), self.active_pad) {
            let gp = g.gamepad(id);
            if gp.is_connected() {
                (mx, my) = filter_stick(gp.value(Axis::LeftStickX), gp.value(Axis::LeftStickY), cfg.left_deadzone, 1.15);
                (lx, ly) = filter_stick(gp.value(Axis::RightStickX), gp.value(Axis::RightStickY), cfg.right_deadzone, cfg.look_curve);
                let rt = gp.button_data(Button::RightTrigger2).map(|d| d.value()).unwrap_or(0.0);
                pad_fire = rt >= cfg.trigger_threshold || gp.is_pressed(Button::RightTrigger2);
                pad_jump = gp.is_pressed(Button::South);

                let r1 = gp.is_pressed(Button::RightTrigger);
                let l1 = gp.is_pressed(Button::LeftTrigger);
                pad_next = r1 && !self.prev_r1;
                pad_prev = l1 && !self.prev_l1;
                self.prev_r1 = r1;
                self.prev_l1 = l1;
            }
        }

        let mut fwd = my;
        let mut right = mx;
        if self.keys.contains(&KeyCode::KeyW) || self.keys.contains(&KeyCode::ArrowUp) { fwd += 1.0; }
        if self.keys.contains(&KeyCode::KeyS) || self.keys.contains(&KeyCode::ArrowDown) { fwd -= 1.0; }
        if self.keys.contains(&KeyCode::KeyD) { right += 1.0; }
        if self.keys.contains(&KeyCode::KeyA) { right -= 1.0; }

        let mut yaw_delta = -lx * 2.4 * cfg.look_sens - self.mdx * 0.14 * cfg.mouse_sens;
        if self.keys.contains(&KeyCode::ArrowLeft) { yaw_delta += 2.2; }
        if self.keys.contains(&KeyCode::ArrowRight) { yaw_delta -= 2.2; }
        let inv = if cfg.invert_y { -1.0 } else { 1.0 };
        let pitch_delta = (-ly * 1.8 * cfg.look_sens + self.mdy * 0.12 * cfg.mouse_sens) * inv;
        self.mdx = 0.0;
        self.mdy = 0.0;

        let mut btn = 0u16;
        if self.mfire || self.keys.contains(&KeyCode::ControlLeft) || pad_fire { btn |= buttons::BT_ATTACK; }
        if self.keys.contains(&KeyCode::Space) || pad_jump { btn |= buttons::BT_JUMP; }
        if self.keys.contains(&KeyCode::KeyE) { btn |= buttons::BT_USE; }
        if self.wheel_next || pad_next { btn |= buttons::BT_NEXT_WEAPON; }
        if self.wheel_prev || pad_prev { btn |= buttons::BT_PREV_WEAPON; }
        if self.keys.contains(&KeyCode::F10) { btn |= buttons::BT_NOCLIP; }
        if self.keys.contains(&KeyCode::F11) { btn |= buttons::BT_GODMODE; }
        self.wheel_next = false;
        self.wheel_prev = false;

        let impulse = self.pending_impulse;
        self.pending_impulse = 0;

        MoveCmd {
            forward: fwd.clamp(-1.0, 1.0),
            right: right.clamp(-1.0, 1.0),
            yaw_delta,
            pitch_delta,
            buttons: btn,
            impulse,
        }
    }
}

impl Default for InputSystem {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pad_detection_and_curve() {
        assert_eq!(PadKind::detect("DualSense Wireless Controller", Some(0x054C), Some(0x0CE6)), PadKind::Ps5DualSense);
        assert_eq!(PadKind::detect("DUALSHOCK 4", Some(0x054C), Some(0x09CC)), PadKind::Ps4DualShock);
        assert_eq!(PadKind::detect("Xbox Wireless Controller", Some(0x045E), None), PadKind::Xbox);
        assert_eq!(PadKind::detect("8BitDo Ultimate", Some(0x2DC8), None), PadKind::Generic);
        assert_eq!(filter_stick(0.05, 0.05, 0.16, 1.6), (0.0, 0.0));
    }

    #[test]
    fn config_roundtrip() {
        let mut c = InputConfig::default();
        assert_eq!(c.skill, 1);
        c.skill = 3;
        let s = toml::to_string(&c).unwrap();
        let p: InputConfig = toml::from_str(&s).unwrap();
        assert_eq!(p.fov, 90.0);
        assert_eq!(p.skill, 3);

        // Missing skill field defaults to Normal (1).
        let legacy = s.lines().filter(|l| !l.starts_with("skill")).collect::<Vec<_>>().join("\n");
        let parsed_legacy: InputConfig = toml::from_str(&legacy).unwrap();
        assert_eq!(parsed_legacy.skill, 1);
    }
}
