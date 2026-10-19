use std::fs;

use crate::input::rate_curve::Rates;
use crate::physics::drone::DroneConfig;

/// A flyable drone: a name for the menu and HUD plus the physics and camera
/// numbers that go with it.
pub struct DroneProfile {
    pub name: &'static str,
    /// Short upper-case label for the bitmap font.
    pub label: &'static str,
    pub config: DroneConfig,
}

// Rates are Betaflight values. Replace these with your own from the
// configurator and the sim will turn the same stick deflection into the
// same deg/s as your real quad.
const ROLL_RATES: Rates = Rates::new(1.30, 0.70, 0.40);
const PITCH_RATES: Rates = Rates::new(1.30, 0.70, 0.40);
const YAW_RATES: Rates = Rates::new(1.30, 0.70, 0.40);

// Drag numbers come from picking a full-throttle dive speed: the plane
// coefficient is (max_thrust + mass * g) / v_dive^2. The disc coefficient is
// one and a half times that, which puts a flat, throttle-off fall at about a
// quarter of the dive speed.
pub static PROFILES: [DroneProfile; 2] = [
    // RATE S30 Pro with a DJI O4 Wide. RT1505 4300KV on 4S, 3x3x3 props,
    // about 250 g with a 4S 750 mAh pack. Light and quick to spin up, bleeds
    // speed fast. Dive speed around 32 m/s.
    DroneProfile {
        name: "S30 Pro 3in",
        label: "S30 PRO 3IN",
        config: DroneConfig {
            mass: 0.25,
            max_thrust: 18.0,
            thrust_expo: 2.0,
            motor_tau: 0.020,
            drag_plane: 0.020,
            drag_disc: 0.030,
            roll_tau: 0.025,
            pitch_tau: 0.030,
            yaw_tau: 0.050,
            roll_rates: ROLL_RATES,
            pitch_rates: PITCH_RATES,
            yaw_rates: YAW_RATES,
            camera_tilt_deg: 25.0,
            camera_hfov_deg: 115.0,
            collision_radius: 0.09,
        },
    },
    // ItsFPV ERA 5 with a DJI O4 Pro. Assumes 2306 class motors on 6S and
    // about 630 g with a 1480 mAh pack. More momentum and a higher top end,
    // but slower to change direction. Dive speed around 45 m/s.
    DroneProfile {
        name: "ERA 5 5in",
        label: "ERA 5 5IN",
        config: DroneConfig {
            mass: 0.63,
            max_thrust: 60.0,
            thrust_expo: 2.0,
            motor_tau: 0.035,
            drag_plane: 0.033,
            drag_disc: 0.050,
            roll_tau: 0.035,
            pitch_tau: 0.040,
            yaw_tau: 0.070,
            roll_rates: ROLL_RATES,
            pitch_rates: PITCH_RATES,
            yaw_rates: YAW_RATES,
            camera_tilt_deg: 32.0,
            camera_hfov_deg: 110.0,
            collision_radius: 0.13,
        },
    },
];

const CHOICE_FILE: &str = "drone.conf";

/// Remember the selected drone next to the controller mappings.
pub fn save_choice(index: usize) {
    let dir = crate::input::gamepad::config_path();
    let _ = fs::create_dir_all(&dir);
    let _ = fs::write(dir.join(CHOICE_FILE), PROFILES[index % PROFILES.len()].name);
}

/// Index of the drone saved by `save_choice`, or the first profile.
pub fn load_choice() -> usize {
    let path = crate::input::gamepad::config_path().join(CHOICE_FILE);
    let Ok(name) = fs::read_to_string(path) else { return 0 };
    let name = name.trim();
    PROFILES.iter().position(|p| p.name == name).unwrap_or(0)
}
