//! The drone model: four motors, a Betaflight style rate controller and the
//! aerodynamic forces on the props and frame. It only computes forces and
//! torques. Moving the body and handling contacts is up to `physics::world`.
//!
//! Body frame: x right, y up along the thrust axis, z back. The nose points
//! at -z, so pitch is about x, yaw about -y and roll about -z.

use nalgebra::{Point3, UnitQuaternion, Vector3};

use crate::input::controls::StickState;
use crate::input::rate_curve::{apply_rate_curve, Rates};

pub const G: f32 = 9.81;
const AIR_DENSITY: f32 = 1.225;

/// A prop stops making thrust when the air comes through it at about this
/// multiple of its pitch speed (pitch times revolutions per second).
const ZERO_THRUST_PITCH_RATIO: f32 = 1.0;

/// Throttle the pilot has to pass once before airmode and the I term switch
/// on, like Betaflight's `airmode_start_throttle_percent`. Keeps the drone from
/// winding up while it sits on the ground.
const AIRMODE_START_THROTTLE: f32 = 0.25;

/// Smoothing on the feedforward term, seconds. Stick moves arrive in steps,
/// and feeding their raw rate of change to the motors would kick them for a
/// single loop. Betaflight smooths it too.
const FF_SMOOTHING: f32 = 0.01;

/// I term relax, as in Betaflight. While the stick is moving the I term
/// collects less error, since the error then comes from the drone lagging
/// the stick rather than from a lasting push like wind or an off-center
/// battery. It stops collecting at this rate of setpoint change, rad/s^2.
const ITERM_RELAX_SETPOINT_RATE: f32 = 70.0;

/// The largest share of the motor range one axis may use, for body x
/// (pitch), y (yaw) and z (roll), like Betaflight's `pidsum_limit` and
/// `pidsum_limit_yaw`. Keeps a big yaw correction from taking all the
/// authority roll and pitch need.
const PIDSUM_LIMIT: [f32; 3] = [0.5, 0.4, 0.5];

/// Rate controller gains for one axis. Outputs are in motor command units,
/// where 1.0 is the full range of one motor.
#[derive(Clone, Copy, Debug)]
pub struct PidGains {
    /// Command per rad/s of rate error.
    pub p: f32,
    /// Command per rad of accumulated error.
    pub i: f32,
    /// Command per rad/s^2 of gyro change, applied against the change.
    pub d: f32,
    /// Command per rad/s^2 of setpoint change.
    pub ff: f32,
}

impl PidGains {
    /// Gains from the P, I, D and F numbers in a Betaflight tune. Betaflight
    /// scales each term by a fixed factor (`PTERM_SCALE`, `ITERM_SCALE`,
    /// `DTERM_SCALE` and `FEEDFORWARD_SCALE` in its pid.c), works in deg/s and
    /// maps a PID sum of 1000 to the full motor range.
    pub const fn betaflight(p: f32, i: f32, d: f32, f: f32) -> Self {
        const DEG_PER_RAD: f32 = 57.29578;
        const MIXER_SCALE: f32 = 1.0 / 1000.0;
        Self {
            p: p * 0.032029 * DEG_PER_RAD * MIXER_SCALE,
            i: i * 0.244381 * DEG_PER_RAD * MIXER_SCALE,
            d: d * 0.000529 * DEG_PER_RAD * MIXER_SCALE,
            ff: f / 100.0 * 0.013754 * DEG_PER_RAD * MIXER_SCALE,
        }
    }
}

/// Throttle PID attenuation, as in Betaflight. Thrust goes with prop speed
/// squared, so the same command change moves the drone harder the faster the
/// props spin. Above the breakpoint D, and P too if `include_p` is set, fade
/// linearly down to `1 - rate` of their value at full throttle.
#[derive(Clone, Copy, Debug)]
pub struct Tpa {
    /// `tpa_rate / 100`.
    pub rate: f32,
    /// Throttle where attenuation starts, `(tpa_breakpoint - 1000) / 1000`.
    pub breakpoint: f32,
    /// `tpa_mode = PD` rather than the default `D`.
    pub include_p: bool,
}

impl Tpa {
    fn factor(&self, throttle: f32) -> f32 {
        1.0 - self.rate * ((throttle - self.breakpoint) / (1.0 - self.breakpoint)).max(0.0)
    }
}

/// Everything that makes one drone fly differently from another. Each
/// `DroneProfile` holds one, see `physics::profile`.
#[derive(Clone, Copy, Debug)]
pub struct DroneConfig {
    /// All-up weight with battery, kg.
    pub mass: f32,
    /// Principal moments of inertia about body x (pitch), y (yaw) and
    /// z (roll), kg m^2.
    pub inertia: [f32; 3],
    /// Distance from the center to each motor, m.
    pub arm_length: f32,
    /// Static thrust of all four motors together at full throttle, N.
    pub max_thrust: f32,
    /// Motor speed at full throttle under load, rpm.
    pub max_rpm: f32,
    /// Prop pitch, m. Sets how fast thrust falls off with airspeed.
    pub prop_pitch: f32,
    /// How much faster the props spin at full throttle in fast flight than
    /// on the bench. Air coming through the disc unloads a prop and the
    /// motor speeds up toward its no-load speed, so thrust runs out at a
    /// higher airspeed than the bench rpm and the pitch suggest.
    pub flight_rpm_gain: f32,
    /// Prop torque divided by prop thrust, m. Sets yaw authority.
    pub torque_ratio: f32,
    /// Rotating inertia of one prop and motor bell, kg m^2. Speeding a motor
    /// up kicks the frame the other way around the yaw axis.
    pub rotor_inertia: f32,
    /// Motor spool time constant, seconds.
    pub motor_tau: f32,
    /// Fastest a motor can speed its prop up or slow it down, rad/s^2. Set by
    /// the most torque the motor makes at its current limit.
    pub motor_max_accel: f32,
    /// Motor speed at zero throttle, as a fraction of full speed, from
    /// Betaflight's `dyn_idle_min_rpm`.
    pub motor_idle: f32,
    /// Motor speed follows the motor output to this power. Under load a motor
    /// falls further short of its no-load speed the harder it is driven, so
    /// half throttle gives well over half of full speed.
    pub motor_curve: f32,
    /// Betaflight's `thrust_linear / 100`. Boosts low motor outputs so thrust
    /// rises more evenly with the stick.
    pub thrust_linear: f32,
    /// Sideways drag of one spinning prop moving edge-on through the air,
    /// N per (rad/s of prop speed) per (m/s of airspeed).
    pub rotor_drag: f32,
    /// Drag area (drag coefficient times area) of the frame along body x, y
    /// and z, m^2.
    pub drag_area: [f32; 3],
    pub tpa: Tpa,
    /// Rate controller gains for roll, pitch and yaw.
    pub roll_pid: PidGains,
    pub pitch_pid: PidGains,
    pub yaw_pid: PidGains,
    pub roll_rates: Rates,
    pub pitch_rates: Rates,
    pub yaw_rates: Rates,
    /// Camera uptilt, degrees.
    pub camera_tilt_deg: f32,
    /// Camera horizontal field of view, degrees.
    pub camera_hfov_deg: f32,
    /// Radius of the frame for contacts, m.
    pub collision_radius: f32,
    /// A contact that changes the drone's velocity by more than this over one
    /// impact is a crash, m/s. With the frame's restitution a 7 works out to
    /// hitting something head-on at about 6 m/s. Slower bumps bounce, scrape
    /// and tumble.
    pub crash_delta_v: f32,
}

impl DroneConfig {
    pub fn max_omega(&self) -> f32 {
        self.max_rpm * std::f32::consts::TAU / 60.0
    }

    /// Thrust of one prop is `thrust_coeff * omega^2` with no air moving
    /// through it.
    pub fn thrust_coeff(&self) -> f32 {
        self.max_thrust / 4.0 / (self.max_omega() * self.max_omega())
    }

    /// Throttle that holds a steady hover in still air.
    #[cfg(test)]
    pub fn hover_throttle(&self) -> f32 {
        let omega = (self.mass * G / 4.0 / self.thrust_coeff()).sqrt();
        let (mut lo, mut hi) = (0.0f32, 1.0f32);
        for _ in 0..40 {
            let mid = 0.5 * (lo + hi);
            let output = linearize_output(self, compensate_throttle(self, mid));
            if motor_speed(self, output) < omega {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        0.5 * (lo + hi)
    }
}

/// Motor positions in the body frame, as multiples of `arm_length / sqrt(2)`:
/// front right, front left, rear right, rear left.
const MOTOR_DIRS: [(f32, f32); 4] = [(1.0, -1.0), (-1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];

/// Prop spin direction seen from above, +1 counter-clockwise. Diagonal motors
/// spin the same way, so the two pairs' torques cancel in a hover. This is
/// props out (Betaflight's `yaw_motors_reversed`): the front props turn
/// outward, away from the camera.
const SPIN: [f32; 4] = [-1.0, 1.0, 1.0, -1.0];

/// Betaflight's throttle compensation for `thrust_linear`: takes back some of
/// the boost at the throttle so hover throttle doesn't drop.
fn compensate_throttle(config: &DroneConfig, throttle: f32) -> f32 {
    let tl = config.thrust_linear;
    if tl == 0.0 {
        return throttle;
    }
    let amount = tl - 0.5 * tl * tl;
    throttle / (1.0 + amount * (1.0 - throttle) * (1.0 - throttle))
}

/// Betaflight's thrust linearization on one motor output.
fn linearize_output(config: &DroneConfig, output: f32) -> f32 {
    if output <= 0.0 {
        return output;
    }
    output * (1.0 + (1.0 - output) * (1.0 - output) * config.thrust_linear)
}

/// Prop speed a motor settles at for a motor output in [0, 1], rad/s.
fn motor_speed(config: &DroneConfig, output: f32) -> f32 {
    let output = output.clamp(0.0, 1.0);
    config.max_omega() * output.powf(config.motor_curve).max(config.motor_idle)
}

/// How much each motor adds to a positive torque about body x, y and z when
/// it speeds up. x and z come from where the motor sits, y from the way its
/// prop turns.
fn mixer_row(i: usize) -> [f32; 3] {
    let (x, z) = MOTOR_DIRS[i];
    [-z, -SPIN[i], x]
}

/// What the rest of the game sees of the drone.
#[derive(Clone, Copy, Debug)]
pub struct DroneState {
    pub position: Point3<f32>,
    pub velocity: Vector3<f32>,
    pub orientation: UnitQuaternion<f32>,
    /// Body-frame angular velocity, rad/s.
    pub angular_velocity: Vector3<f32>,
    pub crashed: bool,
}

impl DroneState {
    pub fn new(position: Point3<f32>, orientation: UnitQuaternion<f32>) -> Self {
        Self {
            position,
            velocity: Vector3::zeros(),
            orientation,
            angular_velocity: Vector3::zeros(),
            crashed: false,
        }
    }
}

/// Body-frame force through the center of mass and torque about it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Wrench {
    pub force: Vector3<f32>,
    pub torque: Vector3<f32>,
}

/// The parts of the drone that change from step to step apart from the body
/// itself: motor speeds and flight controller memory.
#[derive(Clone, Debug, Default)]
pub struct DroneModel {
    /// Prop speeds, rad/s.
    omega: [f32; 4],
    integral: Vector3<f32>,
    prev_gyro: Vector3<f32>,
    prev_setpoint: Vector3<f32>,
    setpoint_rate: Vector3<f32>,
    airmode: bool,
}

impl DroneModel {
    pub fn new() -> Self {
        Self::default()
    }

    /// Run the flight controller and motors for one step and return the force
    /// and torque on the frame. `velocity` and `gyro` are the body-frame
    /// linear and angular velocity.
    pub fn step(
        &mut self,
        config: &DroneConfig,
        sticks: &StickState,
        velocity: &Vector3<f32>,
        gyro: &Vector3<f32>,
        dt: f32,
    ) -> Wrench {
        let commands = self.flight_controller(config, sticks, gyro, dt);
        let omega_dot = self.spool_motors(config, &commands, dt);
        self.forces(config, velocity, gyro, &omega_dot)
    }

    /// Rate PID and mixer. Returns a command in [0, 1] for each motor.
    fn flight_controller(
        &mut self,
        config: &DroneConfig,
        sticks: &StickState,
        gyro: &Vector3<f32>,
        dt: f32,
    ) -> [f32; 4] {
        let throttle = sticks.throttle.clamp(0.0, 1.0);
        if throttle > AIRMODE_START_THROTTLE {
            self.airmode = true;
        }

        let roll = apply_rate_curve(sticks.roll, &config.roll_rates).to_radians();
        let pitch = apply_rate_curve(sticks.pitch, &config.pitch_rates).to_radians();
        let yaw = apply_rate_curve(sticks.yaw, &config.yaw_rates).to_radians();
        let setpoint = Vector3::new(pitch, -yaw, -roll);
        let gains = [config.pitch_pid, config.yaw_pid, config.roll_pid];

        let error = setpoint - gyro;
        let gyro_rate = (gyro - self.prev_gyro) / dt;
        let raw_setpoint_rate = (setpoint - self.prev_setpoint) / dt;
        self.setpoint_rate += (raw_setpoint_rate - self.setpoint_rate) * (1.0 - (-dt / FF_SMOOTHING).exp());
        let setpoint_rate = self.setpoint_rate;
        self.prev_gyro = *gyro;
        self.prev_setpoint = setpoint;

        let tpa = config.tpa.factor(throttle);
        let tpa_p = if config.tpa.include_p { tpa } else { 1.0 };
        let mut out = [0.0f32; 3];
        for axis in 0..3 {
            let g = gains[axis];
            if self.airmode {
                let relax = (1.0 - setpoint_rate[axis].abs() / ITERM_RELAX_SETPOINT_RATE).max(0.0);
                // Clamp the I term so a long saturated stretch can't wind it up.
                let limit = 0.3 / g.i.max(1e-6);
                self.integral[axis] =
                    (self.integral[axis] + error[axis] * relax * dt).clamp(-limit, limit);
            } else {
                self.integral[axis] = 0.0;
            }
            out[axis] = (tpa_p * g.p * error[axis] - tpa * g.d * gyro_rate[axis]
                + g.i * self.integral[axis]
                + g.ff * setpoint_rate[axis])
                .clamp(-PIDSUM_LIMIT[axis], PIDSUM_LIMIT[axis]);
        }

        let mut mix = [0.0f32; 4];
        for (i, m) in mix.iter_mut().enumerate() {
            let row = mixer_row(i);
            *m = row[0] * out[0] + row[1] * out[1] + row[2] * out[2];
        }

        let lo = mix.iter().cloned().fold(f32::INFINITY, f32::min);
        let hi = mix.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
        let mut base = compensate_throttle(config, throttle);
        if self.airmode {
            // Airmode: keep the full PID correction even at zero or full
            // throttle by moving the throttle out of its way, and shrink the
            // correction only if it alone spans more than the motor range.
            let range = hi - lo;
            let scale = if range > 1.0 { 1.0 / range } else { 1.0 };
            for m in mix.iter_mut() {
                *m *= scale;
            }
            let (lo, hi) = (lo * scale, hi * scale);
            if base + hi > 1.0 {
                base = 1.0 - hi;
            }
            if base + lo < 0.0 {
                base = -lo;
            }
        }
        let mut commands = [0.0f32; 4];
        for i in 0..4 {
            commands[i] = linearize_output(config, (base + mix[i]).clamp(0.0, 1.0));
        }
        commands
    }

    /// Move each motor toward its commanded speed. Returns the change in prop
    /// speed per second, which the frame feels as a yaw kick.
    fn spool_motors(&mut self, config: &DroneConfig, commands: &[f32; 4], dt: f32) -> [f32; 4] {
        let gain = if config.motor_tau <= 0.0 { 1.0 } else { 1.0 - (-dt / config.motor_tau).exp() };
        let mut omega_dot = [0.0f32; 4];
        for i in 0..4 {
            let target = motor_speed(config, commands[i]);
            let limit = config.motor_max_accel * dt;
            let change = ((target - self.omega[i]) * gain).clamp(-limit, limit);
            self.omega[i] += change;
            omega_dot[i] = change / dt;
        }
        omega_dot
    }

    /// Prop thrust and drag, motor torques and frame drag for the current
    /// motor speeds.
    fn forces(
        &self,
        config: &DroneConfig,
        velocity: &Vector3<f32>,
        gyro: &Vector3<f32>,
        omega_dot: &[f32; 4],
    ) -> Wrench {
        let k_t = config.thrust_coeff();
        // Thrust falls off linearly with the air coming through the disc and
        // reaches zero at the prop's effective pitch speed.
        let k_inflow = k_t * std::f32::consts::TAU
            / (ZERO_THRUST_PITCH_RATIO * config.prop_pitch * config.flight_rpm_gain);
        let offset = config.arm_length / std::f32::consts::SQRT_2;

        let mut force = Vector3::zeros();
        let mut torque = Vector3::zeros();
        for i in 0..4 {
            let (x, z) = MOTOR_DIRS[i];
            let r = Vector3::new(x * offset, 0.0, z * offset);
            let w = self.omega[i];
            // The hub's velocity through the air includes the frame's rotation.
            let v = velocity + gyro.cross(&r);

            // Moving along the thrust axis cuts thrust. Descending is capped at the
            // static value: the extra lift there is real but small, and the
            // vortex ring that follows isn't modelled.
            let static_thrust = k_t * w * w;
            let thrust = (static_thrust - k_inflow * w * v.y).clamp(0.0, static_thrust);
            // Rotor drag: a spinning prop pushes back against air crossing
            // its disc sideways, more so the faster it spins.
            let drag = -config.rotor_drag * w * Vector3::new(v.x, 0.0, v.z);

            let f = Vector3::new(0.0, thrust, 0.0) + drag;
            force += f;
            torque += r.cross(&f);
            // The prop's air drag and its spin-up both push back on the frame.
            let prop_torque = config.torque_ratio * static_thrust + config.rotor_inertia * omega_dot[i];
            torque.y -= SPIN[i] * prop_torque;
        }

        let speed = velocity.norm();
        let q = 0.5 * AIR_DENSITY * speed;
        force -= Vector3::new(
            config.drag_area[0] * q * velocity.x,
            config.drag_area[1] * q * velocity.y,
            config.drag_area[2] * q * velocity.z,
        );

        Wrench { force, torque }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::physics::profile::PROFILES;

    #[test]
    fn mixer_rows_produce_the_torques_they_claim() {
        // Speed one motor up and check the sign of the torque about each axis.
        let config = PROFILES[0].config;
        for i in 0..4 {
            let mut model = DroneModel::new();
            model.omega = [1000.0; 4];
            model.omega[i] = 1100.0;
            let w = model.forces(&config, &Vector3::zeros(), &Vector3::zeros(), &[0.0; 4]);
            let row = mixer_row(i);
            for (axis, &sign) in row.iter().enumerate() {
                assert_eq!(w.torque[axis].signum(), sign, "motor {i} axis {axis}: {:?}", w.torque);
            }
        }
    }

    #[test]
    fn airmode_keeps_authority_at_zero_throttle() {
        let config = PROFILES[0].config;
        let mut model = DroneModel::new();
        model.airmode = true;
        let sticks = StickState { throttle: 0.0, roll: 1.0, ..Default::default() };
        let commands = model.flight_controller(&config, &sticks, &Vector3::zeros(), 0.001);
        let lo = commands.iter().cloned().fold(f32::INFINITY, f32::min);
        let hi = commands.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
        assert!(lo >= 0.0 && hi > 0.2, "{commands:?}");
    }

    #[test]
    fn no_i_term_before_first_throttle_up() {
        let config = PROFILES[0].config;
        let mut model = DroneModel::new();
        let sticks = StickState { throttle: 0.1, roll: 0.5, ..Default::default() };
        for _ in 0..1000 {
            model.flight_controller(&config, &sticks, &Vector3::zeros(), 0.001);
        }
        assert_eq!(model.integral, Vector3::zeros());
    }

    #[test]
    fn thrust_falls_off_with_climb_speed() {
        let config = PROFILES[0].config;
        let mut model = DroneModel::new();
        model.omega = [config.max_omega(); 4];
        let still = model.forces(&config, &Vector3::zeros(), &Vector3::zeros(), &[0.0; 4]);
        let climbing = model.forces(&config, &Vector3::new(0.0, 20.0, 0.0), &Vector3::zeros(), &[0.0; 4]);
        assert!((still.force.y - config.max_thrust).abs() < 0.01);
        assert!(climbing.force.y < still.force.y * 0.8, "{} vs {}", climbing.force.y, still.force.y);
    }
}
