use gilrs::{Axis, EventType, GamepadId, Gilrs};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::controls::StickState;

/// Where a control reads from.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum AxisSource {
    /// A channel by its raw event code. Radios report channels gilrs has no
    /// name for, so this is the only way to tell them apart.
    Channel(u32),
    /// Whichever channel gilrs reports under this name. Older mapping files
    /// and the defaults use these.
    Named(Axis),
}

/// Assignment of a radio channel to a drone control.
#[derive(Clone)]
pub struct AxisAssignment {
    pub axis: AxisSource,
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
            throttle: AxisAssignment { axis: AxisSource::Named(Axis::LeftStickY), inverted: false },
            yaw: AxisAssignment { axis: AxisSource::Named(Axis::LeftStickX), inverted: false },
            pitch: AxisAssignment { axis: AxisSource::Named(Axis::RightStickY), inverted: true },
            roll: AxisAssignment { axis: AxisSource::Named(Axis::RightStickX), inverted: false },
        }
    }
}

/// The folder settings are kept in: `$XDG_CONFIG_HOME/flightty` if that is
/// set, otherwise `~/.config/flightty`. None if there is no home folder to
/// find, in which case nothing gets saved rather than ending up wherever the
/// game was started from.
pub fn config_path() -> Option<PathBuf> {
    let absolute = |var: &str| std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute());
    let base = absolute("XDG_CONFIG_HOME")
        .or_else(|| absolute("HOME").map(|home| home.join(".config")))
        .or_else(|| absolute("USERPROFILE").map(|home| home.join(".config")))?;
    Some(base.join("flightty"))
}

fn source_to_str(source: &AxisSource) -> String {
    match source {
        AxisSource::Channel(code) => format!("ch:{code}"),
        AxisSource::Named(axis) => axis_to_str(axis),
    }
}

fn str_to_source(s: &str) -> Option<AxisSource> {
    match s.trim().strip_prefix("ch:") {
        Some(code) => code.parse().ok().map(AxisSource::Channel),
        None => str_to_axis(s).map(AxisSource::Named),
    }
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
    /// Save axis mapping for a specific controller.
    pub fn save(&self, controller_name: &str) {
        let Some(dir) = config_path() else { return };
        let _ = fs::create_dir_all(&dir);

        let content = format!(
            "throttle={},{}\nyaw={},{}\npitch={},{}\nroll={},{}\n",
            source_to_str(&self.throttle.axis), self.throttle.inverted,
            source_to_str(&self.yaw.axis), self.yaw.inverted,
            source_to_str(&self.pitch.axis), self.pitch.inverted,
            source_to_str(&self.roll.axis), self.roll.inverted,
        );

        let safe_name = sanitize_filename(controller_name);
        let _ = fs::write(dir.join(format!("{}.conf", safe_name)), content);
    }

    /// Load axis mapping for a specific controller. Returns default if not found.
    pub fn load(controller_name: &str) -> Self {
        let safe_name = sanitize_filename(controller_name);
        let Some(dir) = config_path() else { return Self::default() };
        let content = match fs::read_to_string(dir.join(format!("{}.conf", safe_name))) {
            Ok(c) => c,
            Err(_) => return Self::default(),
        };

        let mut mapping = Self::default();

        for line in content.lines() {
            let Some((key, rest)) = line.split_once('=') else { continue };
            let Some((axis_str, inv_str)) = rest.rsplit_once(',') else { continue };
            let Some(axis) = str_to_source(axis_str) else { continue };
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
    /// Last value of every channel that has reported, by raw event code.
    /// Sorted by code, which on radios follows the channel order.
    pub channels: BTreeMap<u32, f32>,
    /// Last value reported under each gilrs axis name, for named sources.
    named: HashMap<Axis, f32>,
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
            channels: BTreeMap::new(),
            named: HashMap::new(),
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
        self.channels.clear();
        self.named.clear();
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
        self.channels.clear();
        self.named.clear();
        self.sticks = StickState::default();
    }

    fn value(&self, source: AxisSource) -> Option<f32> {
        match source {
            AxisSource::Channel(code) => self.channels.get(&code).copied(),
            AxisSource::Named(axis) => self.named.get(&axis).copied(),
        }
    }

    /// A control's value through `assignment`, -1 to 1.
    pub fn read(&self, assignment: &AxisAssignment) -> f32 {
        let val = self.value(assignment.axis).unwrap_or(0.0);
        if assignment.inverted { -val } else { val }
    }

    /// Sticks as `mapping` would read them right now.
    pub fn sticks_through(&self, mapping: &AxisMapping) -> StickState {
        let throttle = if self.value(mapping.throttle.axis).is_some() {
            (self.read(&mapping.throttle) * 0.5 + 0.5).clamp(0.0, 1.0)
        } else {
            0.0
        };
        StickState {
            throttle,
            yaw: self.read(&mapping.yaw),
            pitch: self.read(&mapping.pitch),
            roll: self.read(&mapping.roll),
        }
    }

    /// True once the throttle axis has reported a value since the controller
    /// was adopted. Before that the throttle reads as zero, but it must not
    /// count as "stick low" for arming.
    pub fn throttle_live(&self) -> bool {
        self.connected && self.value(self.mapping.throttle.axis).is_some()
    }

    /// Poll gamepad events and update stick state. Returns true when the
    /// controller being followed changed this call: one was picked up, lost
    /// or swapped for another. The caller should disarm and let go of the
    /// sticks then.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        self.button_pressed = false;

        while let Some(event) = self.gilrs.next_event() {
            match event.event {
                EventType::Connected => {
                    if self.id.is_none() {
                        self.adopt(event.id);
                        changed = true;
                    }
                }
                EventType::Disconnected => {
                    if self.id == Some(event.id) {
                        self.forget();
                        self.adopt_any();
                        changed = true;
                    }
                }
                EventType::ButtonPressed(..) => {
                    if self.id == Some(event.id) && self.adopted_at.elapsed() > BUTTON_SETTLE {
                        self.button_pressed = true;
                    }
                }
                EventType::AxisChanged(axis, value, code) if self.id == Some(event.id) => {
                    self.channels.insert(code.into_u32(), value);
                    self.named.insert(axis, value);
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
                    self.adopt_any();
                    changed = true;
                }
                None => changed |= self.adopt_any(),
                _ => {}
            }
        }

        if !self.connected {
            return changed;
        }

        self.sticks = self.sticks_through(&self.mapping);
        changed
    }
}
