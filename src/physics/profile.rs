use std::fs;

use crate::input::rate_curve::Rates;
use crate::physics::drone::{DroneConfig, PidGains, Tpa};

/// A flyable drone: a name for the menu and HUD plus the physics and camera
/// numbers that go with it.
pub struct DroneProfile {
    pub name: &'static str,
    /// Short upper-case label for the bitmap font.
    pub label: &'static str,
    /// One line about the build for the menu, upper case.
    pub summary: &'static str,
    /// How many times its normal size the world is built around this
    /// drone. A whoop is a fraction of a 5 inch's size, but on a screen
    /// that only shows up against things around it, so the world grows
    /// instead to make it feel as small as it is.
    pub world_scale: f32,
    pub config: DroneConfig,
}

// The 5 and 3 inch fly Betaflight type rates with RC rate 1.30, super rate
// 0.70 and expo 0.40, 867 deg/s at full stick. The whoop keeps its factory
// rates. Replace any of these with your own from the configurator and the sim
// turns the same stick deflection into the same deg/s as the real quad.
const RATES_867: Rates = Rates::new(1.30, 0.70, 0.40);

// Each drone is modelled on a real build. Rates, PIDs, TPA, dynamic idle and
// thrust linearization are copied from its Betaflight config. Motor speed and
// thrust come from bench data where there is some. Inertia comes from adding
// up motors, battery and frame as point masses, and drag is set so top speeds
// land where pilots report them for each class. Motor spool-up is set so a
// punch from hover reaches full thrust in about 35 ms on the 5 inch, 25 ms on
// the 3 inch and 20 ms on the whoop. How motor speed follows the motor output
// (`motor_curve`) is fitted to the 2208 bench data and used for all three,
// since the other motors have none published. The 5 inch's 1750KV motors on
// 6S have about half again their bench rpm to spare with no load, and in
// fast flight the props unload toward it, so its props keep pulling to a
// higher airspeed (`flight_rpm_gain`).
pub static PROFILES: [DroneProfile; 3] = [
    // ItsFPV ERA 5 on 6S with DJI O4 Pro. ItsFPV 2208 1750KV motors, about
    // 720 g with a 6S 1700 mAh pack (8 to 9.5:1 thrust to weight). Motor
    // figures are T-Motor's bench run of the V2208 V2 1750KV on a T5146 prop:
    // 1628 g at 29591 rpm per motor. Tune is the SupaflyFPV freestyle preset.
    DroneProfile {
        name: "5 inch",
        label: "5 INCH",
        summary: "ERA 5  6S  720 G",
        world_scale: 1.0,
        config: DroneConfig {
            mass: 0.72,
            inertia: [0.0020, 0.0032, 0.0018],
            arm_length: 0.1125,
            max_thrust: 63.9,
            max_rpm: 29_591.0,
            prop_pitch: 0.1168,
            flight_rpm_gain: 1.35,
            torque_ratio: 0.013,
            rotor_inertia: 9.0e-6,
            motor_tau: 0.012,
            motor_max_accel: 60_000.0,
            motor_idle: 0.10,
            motor_curve: 0.65,
            thrust_linear: 0.30,
            rotor_drag: 3.0e-5,
            drag_area: [0.016, 0.024, 0.0128],
            tpa: Tpa { rate: 0.50, breakpoint: 0.25, include_p: true },
            roll_pid: PidGains::betaflight(51.0, 78.0, 33.0, 112.0),
            pitch_pid: PidGains::betaflight(59.0, 90.0, 41.0, 128.0),
            yaw_pid: PidGains::betaflight(51.0, 78.0, 0.0, 112.0),
            roll_rates: RATES_867,
            pitch_rates: RATES_867,
            yaw_rates: RATES_867,
            camera_tilt_deg: 32.0,
            camera_hfov_deg: 110.0,
            collision_radius: 0.16,
            crash_delta_v: 7.0,
        },
    },
    // RATE S30 Pro on 4S with DJI O4 Wide. RATE 1505 4300KV motors on HQ
    // T3x3x3, about 244 g with a 4S 850 mAh pack. RATE publish no thrust
    // curve. The motor's 362 W rating, set against test data for 1404 motors
    // on the same prop, puts it near 520 g per motor.
    DroneProfile {
        name: "3 inch",
        label: "3 INCH",
        summary: "S30 PRO  4S  244 G",
        world_scale: 1.15,
        config: DroneConfig {
            mass: 0.244,
            inertia: [0.00028, 0.00048, 0.00026],
            arm_length: 0.067,
            max_thrust: 20.4,
            max_rpm: 49_000.0,
            prop_pitch: 0.0762,
            flight_rpm_gain: 1.0,
            torque_ratio: 0.012,
            rotor_inertia: 1.3e-6,
            motor_tau: 0.008,
            motor_max_accel: 120_000.0,
            motor_idle: 0.12,
            motor_curve: 0.65,
            thrust_linear: 0.0,
            rotor_drag: 1.5e-5,
            drag_area: [0.010, 0.016, 0.008],
            tpa: Tpa { rate: 0.65, breakpoint: 0.35, include_p: false },
            roll_pid: PidGains::betaflight(49.0, 119.0, 46.0, 119.0),
            pitch_pid: PidGains::betaflight(62.0, 150.0, 67.0, 149.0),
            yaw_pid: PidGains::betaflight(49.0, 119.0, 0.0, 119.0),
            roll_rates: RATES_867,
            pitch_rates: RATES_867,
            yaw_rates: RATES_867,
            camera_tilt_deg: 25.0,
            camera_hfov_deg: 115.0,
            collision_radius: 0.10,
            crash_delta_v: 7.0,
        },
    },
    // BetaFPV Air65 II Freestyle on 1S. 0702 25000KV motors on Gemfan 1219S
    // tri-blades in ducts, 17.8 g dry and about 26 g with a LAVA II pack.
    // BetaFPV publish only power (15 W per motor), so thrust is scaled from
    // the Champion version's 6.3:1 by power. Light and ducted, it shrugs off
    // hits that would break a bigger quad.
    DroneProfile {
        name: "Tinywhoop",
        label: "TINYWHOOP",
        summary: "AIR65  1S  26 G",
        world_scale: 1.5,
        config: DroneConfig {
            mass: 0.026,
            inertia: [9.0e-6, 1.4e-5, 8.0e-6],
            arm_length: 0.0325,
            max_thrust: 1.02,
            max_rpm: 65_000.0,
            prop_pitch: 0.025,
            flight_rpm_gain: 1.0,
            torque_ratio: 0.0065,
            rotor_inertia: 2.5e-8,
            motor_tau: 0.008,
            motor_max_accel: 150_000.0,
            motor_idle: 0.046,
            motor_curve: 0.65,
            thrust_linear: 0.0,
            rotor_drag: 1.5e-6,
            drag_area: [0.0025, 0.004, 0.0022],
            tpa: Tpa { rate: 0.60, breakpoint: 0.24, include_p: false },
            roll_pid: PidGains::betaflight(49.0, 79.0, 35.0, 35.0),
            pitch_pid: PidGains::betaflight(56.0, 91.0, 44.0, 41.0),
            yaw_pid: PidGains::betaflight(49.0, 79.0, 0.0, 35.0),
            roll_rates: Rates::new(1.10, 0.74, 0.30),
            pitch_rates: Rates::new(1.10, 0.74, 0.30),
            yaw_rates: Rates::new(1.20, 0.64, 0.30),
            camera_tilt_deg: 30.0,
            camera_hfov_deg: 115.0,
            collision_radius: 0.05,
            crash_delta_v: 12.0,
        },
    },
];

const CHOICE_FILE: &str = "drone.conf";

/// Remember the selected drone next to the controller mappings.
pub fn save_choice(index: usize) {
    let Some(dir) = crate::input::gamepad::config_path() else { return };
    let _ = fs::create_dir_all(&dir);
    let _ = fs::write(dir.join(CHOICE_FILE), PROFILES[index % PROFILES.len()].name);
}

/// Index of the drone saved by `save_choice`, or the first profile.
pub fn load_choice() -> usize {
    let Some(dir) = crate::input::gamepad::config_path() else { return 0 };
    let Ok(name) = fs::read_to_string(dir.join(CHOICE_FILE)) else { return 0 };
    // Names the drones had before they were renamed after their class.
    let name = match name.trim() {
        "ERA 5 5in" => "5 inch",
        "S30 Pro 3in" => "3 inch",
        other => other,
    };
    PROFILES.iter().position(|p| p.name == name).unwrap_or(0)
}
