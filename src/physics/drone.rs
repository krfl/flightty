use nalgebra::{Point3, UnitQuaternion, Vector3};

use super::integrator;
use crate::input::controls::StickState;
use crate::input::rate_curve::{apply_rate_curve, Rates};
use crate::world::mesh::Aabb;

/// Everything that makes one drone fly differently from another. Built from a
/// `DroneProfile`, see `physics::profile`.
#[derive(Clone, Copy, Debug)]
pub struct DroneConfig {
    /// All-up weight with battery, kg.
    pub mass: f32,
    /// Combined thrust of all four motors at full throttle, newtons.
    pub max_thrust: f32,
    /// Throttle to thrust exponent. Prop thrust goes roughly with rpm squared
    /// and Betaflight maps throttle to rpm about linearly, so 2.0 is close to
    /// real. Lower values make the bottom of the throttle feel stronger.
    pub thrust_expo: f32,
    /// Motor spool time constant, seconds. Thrust lags the throttle by this.
    pub motor_tau: f32,
    /// Quadratic drag across the frame plane (body X and Z), N per (m/s)^2.
    /// This sets the top speed when pitched forward.
    pub drag_plane: f32,
    /// Quadratic drag through the prop disc (body Y). Higher than the plane
    /// value, so flying flat bleeds speed and flaring brakes hard.
    pub drag_disc: f32,
    /// Rate controller time constants, seconds. Yaw is slower on a real quad.
    pub roll_tau: f32,
    pub pitch_tau: f32,
    pub yaw_tau: f32,
    pub roll_rates: Rates,
    pub pitch_rates: Rates,
    pub yaw_rates: Rates,
    /// Camera uptilt, degrees.
    pub camera_tilt_deg: f32,
    /// Camera horizontal field of view, degrees.
    pub camera_hfov_deg: f32,
    /// Radius used for ground and obstacle contact, meters.
    pub collision_radius: f32,
}

impl DroneConfig {
    /// Throttle fraction that holds a steady hover.
    #[allow(dead_code)]
    pub fn hover_throttle(&self) -> f32 {
        (self.mass * G / self.max_thrust).powf(1.0 / self.thrust_expo)
    }
}

pub struct DroneState {
    pub position: Point3<f32>,
    pub velocity: Vector3<f32>,
    pub orientation: UnitQuaternion<f32>,
    /// Body-frame angular velocity, rad/s.
    pub angular_velocity: Vector3<f32>,
    /// Current motor thrust, newtons. Lags the throttle.
    pub thrust: f32,
    pub crashed: bool,
}

impl DroneState {
    pub fn new(position: Point3<f32>, orientation: UnitQuaternion<f32>) -> Self {
        Self {
            position,
            velocity: Vector3::zeros(),
            orientation,
            angular_velocity: Vector3::zeros(),
            thrust: 0.0,
            crashed: false,
        }
    }

    fn crash(&mut self) {
        self.crashed = true;
        self.velocity = Vector3::zeros();
        self.angular_velocity = Vector3::zeros();
        self.thrust = 0.0;
    }
}

const G: f32 = 9.81;
const GRAVITY: Vector3<f32> = Vector3::new(0.0, -G, 0.0);

/// Hitting an obstacle faster than this is a crash, slower is a bounce.
const OBSTACLE_CRASH_SPEED: f32 = 8.0;
/// Hitting the ground faster than this is a crash.
const GROUND_CRASH_SPEED: f32 = 6.0;
/// How much of the normal velocity comes back on an obstacle bounce.
const BOUNCE_RESTITUTION: f32 = 0.3;
/// Speed kept along the surface after a bounce.
const BOUNCE_FRICTION: f32 = 0.85;
/// Tumble added on a bounce, rad/s per m/s of impact.
const BOUNCE_KICK: f32 = 1.0;

/// First-order lag gain for one step. The result is the fraction of the gap
/// to the target closed in `dt` when the time constant is `tau`.
#[inline]
fn lag_gain(tau: f32, dt: f32) -> f32 {
    if tau <= 0.0 { 1.0 } else { 1.0 - (-dt / tau).exp() }
}

pub fn physics_step(
    state: &mut DroneState,
    config: &DroneConfig,
    sticks: &StickState,
    colliders: &[Aabb],
    dt: f32,
) {
    if state.crashed {
        return;
    }

    // Rate controller. The flight controller is modelled as a first-order
    // lag toward the Betaflight setpoint, with a separate time constant per
    // axis. Drone faces -Z, so pitch is body X, yaw is -Y and roll is -Z.
    let roll = apply_rate_curve(sticks.roll, &config.roll_rates).to_radians();
    let pitch = apply_rate_curve(sticks.pitch, &config.pitch_rates).to_radians();
    let yaw = apply_rate_curve(sticks.yaw, &config.yaw_rates).to_radians();
    let desired = Vector3::new(pitch, -yaw, -roll);
    let gains = [
        lag_gain(config.pitch_tau, dt),
        lag_gain(config.yaw_tau, dt),
        lag_gain(config.roll_tau, dt),
    ];
    for i in 0..3 {
        state.angular_velocity[i] += (desired[i] - state.angular_velocity[i]) * gains[i];
    }

    state.orientation =
        integrator::integrate_quaternion(&state.orientation, &state.angular_velocity, dt);

    // Motors. Thrust follows throttle through a spool-up lag.
    let throttle = sticks.throttle.clamp(0.0, 1.0);
    let target_thrust = config.max_thrust * throttle.powf(config.thrust_expo);
    state.thrust += (target_thrust - state.thrust) * lag_gain(config.motor_tau, dt);
    let thrust_world = state.orientation * Vector3::new(0.0, state.thrust, 0.0);

    // Drag in the body frame: F = -k_axis * v_axis * |v|.
    let v_body = state.orientation.inverse_transform_vector(&state.velocity);
    let speed = v_body.norm();
    let drag_body = -Vector3::new(
        v_body.x * config.drag_plane,
        v_body.y * config.drag_disc,
        v_body.z * config.drag_plane,
    ) * speed;
    let drag_world = state.orientation * drag_body;

    let acceleration = (thrust_world + drag_world) / config.mass + GRAVITY;

    // Semi-implicit Euler
    state.velocity += acceleration * dt;
    state.position += state.velocity * dt;

    // Ground contact. Landing hard or upside down is a crash.
    let radius = config.collision_radius;
    if state.position.y < radius {
        state.position.y = radius;
        let up = state.orientation * Vector3::y();
        if state.velocity.y < -GROUND_CRASH_SPEED || up.y < 0.0 {
            state.crash();
            return;
        }
        state.velocity.y = state.velocity.y.abs() * 0.2;
        state.velocity.x *= 0.9;
        state.velocity.z *= 0.9;
    }

    // Obstacles. Slow contact bounces and tumbles, fast contact crashes.
    for aabb in colliders {
        let Some(push) = aabb.push_out(&state.position, radius) else { continue };
        state.position += push;

        if state.velocity.norm() > OBSTACLE_CRASH_SPEED {
            state.crash();
            return;
        }

        let normal = push.normalize();
        let into = state.velocity.dot(&normal);
        if into < 0.0 {
            let v_body = state.orientation.inverse_transform_vector(&state.velocity);
            let n_body = state.orientation.inverse_transform_vector(&normal);
            state.angular_velocity += n_body.cross(&v_body) * BOUNCE_KICK;
            state.velocity -= normal * into * (1.0 + BOUNCE_RESTITUTION);
        }
        state.velocity *= BOUNCE_FRICTION;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::physics::profile::PROFILES;

    const DT: f32 = 1.0 / 240.0;

    fn fly(config: &DroneConfig, state: &mut DroneState, sticks: &StickState, seconds: f32) {
        let steps = (seconds / DT) as usize;
        for _ in 0..steps {
            physics_step(state, config, sticks, &[], DT);
        }
    }

    #[test]
    fn hover_throttle_holds_altitude() {
        for p in PROFILES.iter() {
            let config = p.config;
            let mut state = DroneState::new(Point3::new(0.0, 10.0, 0.0), UnitQuaternion::identity());
            // Motors already spooled up, otherwise the drone drops a little
            // while they spin up and nothing at exact hover thrust pulls it back.
            state.thrust = config.mass * G;
            let sticks = StickState { throttle: config.hover_throttle(), ..Default::default() };
            fly(&config, &mut state, &sticks, 5.0);
            assert!(!state.crashed, "{} crashed", p.name);
            assert!(state.velocity.norm() < 0.01, "{} drifting at {}", p.name, state.velocity.norm());
            assert!((state.position.y - 10.0).abs() < 0.5, "{} at {}", p.name, state.position.y);
        }
    }

    #[test]
    fn full_throttle_climb_reaches_terminal_speed() {
        for p in PROFILES.iter() {
            let config = p.config;
            let mut state = DroneState::new(Point3::new(0.0, 1.0, 0.0), UnitQuaternion::identity());
            let sticks = StickState { throttle: 1.0, ..Default::default() };
            fly(&config, &mut state, &sticks, 8.0);
            let expected = ((config.max_thrust - config.mass * G) / config.drag_disc).sqrt();
            assert!((state.velocity.y - expected).abs() < 0.1, "{} climbed at {} not {}", p.name, state.velocity.y, expected);
        }
    }

    #[test]
    fn full_stick_roll_reaches_rate_setpoint() {
        for p in PROFILES.iter() {
            let config = p.config;
            let mut state = DroneState::new(Point3::new(0.0, 10.0, 0.0), UnitQuaternion::identity());
            let sticks = StickState { throttle: config.hover_throttle(), roll: 1.0, ..Default::default() };
            fly(&config, &mut state, &sticks, 0.5);
            let rate = state.angular_velocity.z.abs().to_degrees();
            let expected = config.roll_rates.max_deg_s();
            assert!((rate - expected).abs() < 1.0, "{} rolling at {} not {}", p.name, rate, expected);
        }
    }

    #[test]
    fn soft_wall_contact_bounces_and_fast_contact_crashes() {
        let config = PROFILES[1].config;
        let wall = Aabb { min: Point3::new(1.0, -1.0, -5.0), max: Point3::new(2.0, 10.0, 5.0) };
        let sticks = StickState { throttle: config.hover_throttle(), ..Default::default() };

        let mut slow = DroneState::new(Point3::new(0.5, 5.0, 0.0), UnitQuaternion::identity());
        slow.velocity = Vector3::new(2.0, 0.0, 0.0);
        for _ in 0..240 {
            physics_step(&mut slow, &config, &sticks, &[wall], DT);
        }
        assert!(!slow.crashed);
        assert!(slow.position.x < 1.0 - config.collision_radius + 1e-3);

        let mut fast = DroneState::new(Point3::new(0.5, 5.0, 0.0), UnitQuaternion::identity());
        fast.velocity = Vector3::new(15.0, 0.0, 0.0);
        for _ in 0..240 {
            physics_step(&mut fast, &config, &sticks, &[wall], DT);
        }
        assert!(fast.crashed);
    }
}
