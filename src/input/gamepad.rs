use gilrs::{Axis, EventType, GamepadId, Gilrs};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::controls::StickState;

/// Assignment of a gilrs axis to a drone control.
#[derive(Clone)]
pub struct AxisAssignment {
    pub axis: Axis,
    pub inverted: bool,
}

/// Configurable mapping from gamepad axes to drone controls.
pub struct AxisMapping {
    pub throttle: AxisAssignment,
    pub yaw: AxisAssignment,
    pub pitch: AxisAssignment,
    pub roll: AxisAssignment,
}

impl Default for AxisMapping {
    /// Mode 2 defaults (most common RC layout).
    fn default() -> Self {
        Self {
            throttle: AxisAssignment { axis: Axis::LeftStickY, inverted: false },
            yaw: AxisAssignment { axis: Axis::LeftStickX, inverted: false },
            pitch: AxisAssignment { axis: Axis::RightStickY, inverted: true },
            roll: AxisAssignment { axis: Axis::RightStickX, inverted: false },
        }
    }
}

pub fn config_path() -> PathBuf {
    let mut path = dirs_home().unwrap_or_else(|| PathBuf::from("."));
    path.push(".config");
    path.push("flightty");
    path
}


fn dirs_home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

fn axis_to_str(axis: &Axis) -> String {
    match axis {
        Axis::LeftStickX => "LeftStickX".into(),
        Axis::LeftStickY => "LeftStickY".into(),
        Axis::RightStickX => "RightStickX".into(),
        Axis::RightStickY => "RightStickY".into(),
        Axis::LeftZ => "LeftZ".into(),
        Axis::RightZ => "RightZ".into(),
        Axis::DPadX => "DPadX".into(),
        Axis::DPadY => "DPadY".into(),
        Axis::Unknown => "Unknown".into(),
    }
}

fn str_to_axis(s: &str) -> Option<Axis> {
    match s.trim() {
        "LeftStickX" => Some(Axis::LeftStickX),
        "LeftStickY" => Some(Axis::LeftStickY),
        "RightStickX" => Some(Axis::RightStickX),
        "RightStickY" => Some(Axis::RightStickY),
        "LeftZ" => Some(Axis::LeftZ),
        "RightZ" => Some(Axis::RightZ),
        "DPadX" => Some(Axis::DPadX),
        "DPadY" => Some(Axis::DPadY),
        "Unknown" => Some(Axis::Unknown),
        _ => None,
    }
}

impl AxisMapping {
    /// Get assignment by index (0=throttle, 1=yaw, 2=pitch, 3=roll).
    pub fn get_mut(&mut self, index: usize) -> &mut AxisAssignment {
        match index {
            0 => &mut self.throttle,
            1 => &mut self.yaw,
            2 => &mut self.pitch,
            3 => &mut self.roll,
            _ => panic!("invalid axis index"),
        }
    }

    /// Save axis mapping for a specific controller.
    pub fn save(&self, controller_name: &str) {
        let dir = config_path();
        let _ = fs::create_dir_all(&dir);

        let content = format!(
            "throttle={},{}\nyaw={},{}\npitch={},{}\nroll={},{}\n",
            axis_to_str(&self.throttle.axis), self.throttle.inverted,
            axis_to_str(&self.yaw.axis), self.yaw.inverted,
            axis_to_str(&self.pitch.axis), self.pitch.inverted,
            axis_to_str(&self.roll.axis), self.roll.inverted,
        );

        let safe_name = sanitize_filename(controller_name);
        let _ = fs::write(config_path().join(format!("{}.conf", safe_name)), content);
    }

    /// Load axis mapping for a specific controller. Returns default if not found.
    pub fn load(controller_name: &str) -> Self {
        let safe_name = sanitize_filename(controller_name);
        let path = config_path().join(format!("{}.conf", safe_name));
        let content = match fs::read_to_string(path) {
            Ok(c) => c,
            Err(_) => return Self::default(),
        };

        let mut mapping = Self::default();

        for line in content.lines() {
            let Some((key, rest)) = line.split_once('=') else { continue };
            let Some((axis_str, inv_str)) = rest.rsplit_once(',') else { continue };
            let Some(axis) = str_to_axis(axis_str) else { continue };
            let inverted = inv_str.trim() == "true";
            let assignment = AxisAssignment { axis, inverted };

            match key.trim() {
                "throttle" => mapping.throttle = assignment,
                "yaw" => mapping.yaw = assignment,
                "pitch" => mapping.pitch = assignment,
                "roll" => mapping.roll = assignment,
                _ => {}
            }
        }

        mapping
    }
}

/// Sanitize controller name for use as a filename.
fn sanitize_filename(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' || c == ' ' { c } else { '_' })
        .collect()
}

/// All axes we check when listening for stick input.
#[allow(dead_code)]
pub const ALL_AXES: [Axis; 8] = [
    Axis::LeftStickX,
    Axis::LeftStickY,
    Axis::RightStickX,
    Axis::RightStickY,
    Axis::LeftZ,
    Axis::RightZ,
    Axis::DPadX,
    Axis::DPadY,
];

/// Buttons are ignored this long after a controller is picked up. Radios
/// can report switches that are already on as presses when they connect.
const BUTTON_SETTLE: Duration = Duration::from_secs(1);

/// How often to check the connected gamepad list by hand. Connect and
/// disconnect normally arrive as events, this catches the ones that get lost.
const SCAN_INTERVAL: Duration = Duration::from_secs(1);

/// Manages gamepad/radio controller input via gilrs.
///
/// One controller is followed at a time. If it goes away the next connected
/// one is adopted, and a periodic scan picks up controllers whose connect
/// event never arrived.
pub struct GamepadInput {
    gilrs: Gilrs,
    /// The controller being followed, if any.
    id: Option<GamepadId>,
    pub connected: bool,
    pub name: String,
    pub sticks: StickState,
    pub mapping: AxisMapping,
    /// Whether any button or switch was pressed during the last poll.
    pub button_pressed: bool,
    /// Last known values for ALL axes seen via events (including unmapped ones).
    pub live_axes: HashMap<Axis, f32>,
    last_scan: Instant,
    adopted_at: Instant,
}

impl GamepadInput {
    pub fn new() -> Option<Self> {
        let gilrs = Gilrs::new().ok()?;
        let mut gp = Self {
            gilrs,
            id: None,
            connected: false,
            name: String::new(),
            sticks: StickState::default(),
            mapping: AxisMapping::default(),
            button_pressed: false,
            live_axes: HashMap::new(),
            last_scan: Instant::now(),
            adopted_at: Instant::now(),
        };
        gp.adopt_any();
        Some(gp)
    }

    /// Start following a controller. Stale axis values from a previous one
    /// are dropped so nothing moves until the new sticks report in.
    fn adopt(&mut self, id: GamepadId) {
        let name = self.gilrs.gamepad(id).name().to_string();
        self.mapping = AxisMapping::load(&name);
        self.id = Some(id);
        self.connected = true;
        self.adopted_at = Instant::now();
        self.name = name;
        self.live_axes.clear();
        self.sticks = StickState::default();
    }

    /// Follow the first connected controller gilrs knows about.
    fn adopt_any(&mut self) -> bool {
        match self.gilrs.gamepads().next() {
            Some((id, _)) => {
                self.adopt(id);
                true
            }
            None => false,
        }
    }

    fn forget(&mut self) {
        self.id = None;
        self.connected = false;
        self.name.clear();
        self.live_axes.clear();
        self.sticks = StickState::default();
    }

    fn read_axis(&self, assignment: &AxisAssignment) -> f32 {
        // Read from live_axes (populated by events). Works for all axes including Unknown.
        let val = self.live_axes.get(&assignment.axis).copied().unwrap_or(0.0);
        if assignment.inverted { -val } else { val }
    }

    /// True once the throttle axis has reported a value since the controller
    /// was adopted. Before that the throttle reads as zero, but it must not
    /// count as "stick low" for arming.
    pub fn throttle_live(&self) -> bool {
        self.connected && self.live_axes.contains_key(&self.mapping.throttle.axis)
    }

    /// Poll gamepad events and update stick state. Returns true when a
    /// controller was adopted this call, so the caller can disarm.
    pub fn poll(&mut self) -> bool {
        let mut adopted = false;
        self.button_pressed = false;

        while let Some(event) = self.gilrs.next_event() {
            match event.event {
                EventType::Connected => {
                    if self.id.is_none() {
                        self.adopt(event.id);
                        adopted = true;
                    }
                }
                EventType::Disconnected => {
                    if self.id == Some(event.id) {
                        self.forget();
                        adopted |= self.adopt_any();
                    }
                }
                EventType::ButtonPressed(..) => {
                    if self.id == Some(event.id) && self.adopted_at.elapsed() > BUTTON_SETTLE {
                        self.button_pressed = true;
                    }
                }
                EventType::AxisChanged(axis, value, _) => {
                    if self.id == Some(event.id) {
                        self.live_axes.insert(axis, value);
                    }
                }
                _ => {}
            }
        }

        // Fallback for missed events: confirm the current controller is still
        // there, or look for one if we have none.
        if self.last_scan.elapsed() >= SCAN_INTERVAL {
            self.last_scan = Instant::now();
            match self.id {
                Some(id) if self.gilrs.connected_gamepad(id).is_none() => {
                    self.forget();
                    adopted |= self.adopt_any();
                }
                None => adopted |= self.adopt_any(),
                _ => {}
            }
        }

        if !self.connected {
            return adopted;
        }

        // Read all axes from event-based live values (works for Unknown axes too)
        self.sticks.throttle = if self.throttle_live() {
            let raw = self.read_axis(&self.mapping.throttle.clone());
            (raw * 0.5 + 0.5).clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.sticks.yaw = self.read_axis(&self.mapping.yaw.clone());
        self.sticks.pitch = self.read_axis(&self.mapping.pitch.clone());
        self.sticks.roll = self.read_axis(&self.mapping.roll.clone());

        adopted
    }

    /// Get all axis values for the debug display (from events, catches everything).
    pub fn all_axis_values(&self) -> Vec<(Axis, f32)> {
        let mut result: Vec<(Axis, f32)> = self
            .live_axes
            .iter()
            .filter(|(_, v)| v.abs() > 0.01)
            .map(|(&a, &v)| (a, v))
            .collect();
        result.sort_by(|a, b| format!("{:?}", a.0).cmp(&format!("{:?}", b.0)));
        result
    }

    /// Find the axis with the largest deflection (from events, catches everything).
    pub fn detect_axis(&self) -> Option<Axis> {
        let mut best_axis = None;
        let mut best_val = 0.5f32;

        for (&axis, &value) in &self.live_axes {
            if value.abs() > best_val {
                best_val = value.abs();
                best_axis = Some(axis);
            }
        }

        best_axis
    }
}
