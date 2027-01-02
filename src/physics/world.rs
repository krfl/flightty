//! The drone as a rigid body in a rapier world with the ground and the course
//! obstacles. Rapier moves the body and resolves contacts. The drone model in
//! `physics::drone` supplies the forces.

use ::nalgebra::{Point3, Quaternion, UnitQuaternion, Vector3};
use rapier3d::prelude::*;

use super::drone::{DroneConfig, DroneModel, DroneState, G};
use crate::input::controls::StickState;
use crate::world::mesh::Collider;

/// Upside down and touching anything counts as a crash too, since the props
/// hit first and there's no turtle mode to flip it back over.
const TURTLE_UP_Y: f32 = -0.2;
/// Smallest velocity change in one step that counts as part of an impact,
/// m/s. Resting on something or scraping along it stays well below this.
const IMPACT_STEP_MIN: f32 = 0.3;
const FRAME_HALF_HEIGHT: f32 = 0.03;
const FRAME_RESTITUTION: f32 = 0.2;
const FRAME_FRICTION: f32 = 0.5;
const SCENERY_FRICTION: f32 = 0.7;
/// Horizontal half size of the ground slab, m. Its top face is at y = 0.
const GROUND_HALF_EXTENT: f32 = 5000.0;

fn to_vec(v: &Vector3<f32>) -> Vector {
    Vector::new(v.x, v.y, v.z)
}

fn from_vec(v: Vector) -> Vector3<f32> {
    Vector3::new(v.x, v.y, v.z)
}

fn to_rot(q: &UnitQuaternion<f32>) -> Rotation {
    Rotation::from_xyzw(q.i, q.j, q.k, q.w)
}

fn from_rot(q: &Rotation) -> UnitQuaternion<f32> {
    UnitQuaternion::new_normalize(Quaternion::new(q.w, q.x, q.y, q.z))
}

pub struct PhysicsWorld {
    pipeline: PhysicsPipeline,
    params: IntegrationParameters,
    islands: IslandManager,
    broad_phase: DefaultBroadPhase,
    narrow_phase: NarrowPhase,
    bodies: RigidBodySet,
    colliders: ColliderSet,
    impulse_joints: ImpulseJointSet,
    multibody_joints: MultibodyJointSet,
    soft_bodies: SoftBodySet,
    ccd: CCDSolver,
    body: RigidBodyHandle,
    frame: ColliderHandle,
    model: DroneModel,
    state: DroneState,
    /// Velocity change from the impact in progress, m/s.
    impact: f32,
}

impl PhysicsWorld {
    pub fn new(
        obstacles: &[Collider],
        spawn_position: Point3<f32>,
        spawn_orientation: UnitQuaternion<f32>,
        config: &DroneConfig,
    ) -> Self {
        let mut bodies = RigidBodySet::new();
        let mut colliders = ColliderSet::new();

        colliders.insert(
            ColliderBuilder::cuboid(GROUND_HALF_EXTENT, 1.0, GROUND_HALF_EXTENT)
                .translation(Vector::new(0.0, -1.0, 0.0))
                .friction(SCENERY_FRICTION)
                .build(),
        );
        for obstacle in obstacles {
            let points: Vec<Vector> = obstacle.points.iter().map(|p| to_vec(&p.coords)).collect();
            // A flat or degenerate shape has no hull and nothing to hit.
            if let Some(builder) = ColliderBuilder::convex_hull(&points) {
                colliders.insert(builder.friction(SCENERY_FRICTION).build());
            }
        }

        // Never start inside the ground.
        let mut spawn = spawn_position;
        spawn.y = spawn.y.max(FRAME_HALF_HEIGHT + 0.005);
        let [ix, iy, iz] = config.inertia;
        let body = bodies.insert(
            RigidBodyBuilder::dynamic()
                .pose(Pose::from_parts(to_vec(&spawn.coords), to_rot(&spawn_orientation)))
                .additional_mass_properties(MassProperties::new(
                    Vector::ZERO,
                    config.mass,
                    Vector::new(ix, iy, iz),
                ))
                .ccd_enabled(true)
                .can_sleep(false)
                .build(),
        );
        // The frame is a flat disc around the thrust axis. Its own density is
        // zero so the mass and inertia above are the whole story.
        let frame = colliders.insert_with_parent(
            ColliderBuilder::cylinder(FRAME_HALF_HEIGHT, config.collision_radius)
                .density(0.0)
                .restitution(FRAME_RESTITUTION)
                .friction(FRAME_FRICTION)
                .build(),
            body,
            &mut bodies,
        );

        let mut world = Self {
            pipeline: PhysicsPipeline::new(),
            params: IntegrationParameters::default(),
            islands: IslandManager::new(),
            broad_phase: DefaultBroadPhase::new(),
            narrow_phase: NarrowPhase::new(),
            bodies,
            colliders,
            impulse_joints: ImpulseJointSet::new(),
            multibody_joints: MultibodyJointSet::new(),
            soft_bodies: SoftBodySet::new(),
            ccd: CCDSolver::new(),
            body,
            frame,
            model: DroneModel::new(),
            state: DroneState::new(spawn, spawn_orientation),
            impact: 0.0,
        };
        world.refresh_state();
        world
    }

    pub fn state(&self) -> DroneState {
        self.state
    }

    /// Advance the simulation by `dt` seconds.
    pub fn step(&mut self, config: &DroneConfig, sticks: &StickState, dt: f32) {
        if self.state.crashed {
            return;
        }

        let rb = &mut self.bodies[self.body];
        let orientation = from_rot(rb.rotation());
        let velocity = from_vec(rb.linvel());
        let v_body = orientation.inverse_transform_vector(&velocity);
        let gyro = orientation.inverse_transform_vector(&from_vec(rb.angvel()));

        let wrench = self.model.step(config, sticks, &v_body, &gyro, dt);
        let force = orientation * wrench.force;
        let torque = orientation * wrench.torque;
        rb.reset_forces(false);
        rb.reset_torques(false);
        rb.add_force(to_vec(&force), true);
        rb.add_torque(to_vec(&torque), true);

        // What the velocity would be after this step with nothing in the way.
        let free_velocity = velocity + (force / config.mass + Vector3::new(0.0, -G, 0.0)) * dt;

        self.params.dt = dt;
        self.pipeline.step(
            Vector::new(0.0, -G, 0.0),
            &self.params,
            &mut self.islands,
            &mut self.broad_phase,
            &mut self.narrow_phase,
            &mut self.bodies,
            &mut self.colliders,
            &mut self.impulse_joints,
            &mut self.multibody_joints,
            &mut self.soft_bodies,
            &mut self.ccd,
            &(),
            &(),
        );
        self.refresh_state();

        // Whatever the contacts took off the velocity is the size of the hit.
        // Rapier can spread one impact over a few steps, so add up the steps
        // of an impact until the change per step drops back below
        // IMPACT_STEP_MIN.
        let hit = (self.state.velocity - free_velocity).norm();
        self.impact = if hit > IMPACT_STEP_MIN { self.impact + hit } else { 0.0 };
        let up_y = (self.state.orientation * Vector3::y()).y;
        if self.impact > config.crash_delta_v || (up_y < TURTLE_UP_Y && self.touching_anything()) {
            self.state.crashed = true;
            self.state.velocity = Vector3::zeros();
            self.state.angular_velocity = Vector3::zeros();
        }
    }

    fn touching_anything(&self) -> bool {
        self.narrow_phase
            .contact_pairs_with(self.frame)
            .any(|pair| pair.has_any_active_contact())
    }

    fn refresh_state(&mut self) {
        let rb = &self.bodies[self.body];
        let orientation = from_rot(rb.rotation());
        let t = rb.translation();
        self.state.position = Point3::new(t.x, t.y, t.z);
        self.state.velocity = from_vec(rb.linvel());
        self.state.orientation = orientation;
        self.state.angular_velocity = orientation.inverse_transform_vector(&from_vec(rb.angvel()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::rate_curve::apply_rate_curve;
    use crate::physics::profile::PROFILES;

    const DT: f32 = 1.0 / 1000.0;

    fn world_at(config: &DroneConfig, height: f32, obstacles: &[Collider]) -> PhysicsWorld {
        PhysicsWorld::new(obstacles, Point3::new(0.0, height, 0.0), UnitQuaternion::identity(), config)
    }

    fn fly(world: &mut PhysicsWorld, config: &DroneConfig, sticks: &StickState, seconds: f32) {
        for _ in 0..(seconds / DT) as usize {
            world.step(config, sticks, DT);
        }
    }

    /// High in the air, level and still, motors spun up to `throttle` and
    /// airmode on, as if the pilot had already taken off.
    fn airborne(config: &DroneConfig, throttle: f32) -> PhysicsWorld {
        let mut world = world_at(config, 500.0, &[]);
        fly(&mut world, config, &StickState { throttle: 0.3, ..Default::default() }, 0.01);
        fly(&mut world, config, &StickState { throttle, ..Default::default() }, 0.3);
        let rb = &mut world.bodies[world.body];
        rb.set_linvel(Vector::ZERO, true);
        rb.set_angvel(Vector::ZERO, true);
        rb.set_rotation(Rotation::IDENTITY, true);
        world
    }

    /// How long a quick flick of the stick takes, seconds.
    const FLICK: f32 = 0.025;

    /// Flick one axis (0 roll, 1 pitch, 2 yaw) to half stick. Returns
    /// milliseconds from the start of the flick to 90% of the setpoint and the
    /// overshoot in percent.
    fn step_response(config: &DroneConfig, throttle: f32, axis: usize) -> (f32, f32) {
        let mut world = airborne(config, throttle);
        let (rates, index, sign) = match axis {
            0 => (config.roll_rates, 2, -1.0),
            1 => (config.pitch_rates, 0, 1.0),
            _ => (config.yaw_rates, 1, -1.0),
        };
        let target = apply_rate_curve(0.5, &rates).to_radians();
        let mut rise = f32::INFINITY;
        let mut peak = 0.0f32;
        for n in 1..=300 {
            let stick = 0.5 * (n as f32 * DT / FLICK).min(1.0);
            let mut sticks = StickState { throttle, ..Default::default() };
            match axis {
                0 => sticks.roll = stick,
                1 => sticks.pitch = stick,
                _ => sticks.yaw = stick,
            }
            world.step(config, &sticks, DT);
            let rate = sign * world.state().angular_velocity[index];
            peak = peak.max(rate);
            if rise.is_infinite() && rate >= 0.9 * target {
                rise = n as f32;
            }
        }
        (rise, (peak / target - 1.0) * 100.0)
    }

    /// Full throttle with the attitude held at `pitch_deg` nose down, until
    /// the speed settles.
    fn terminal_velocity(config: &DroneConfig, pitch_deg: f32) -> Vector3<f32> {
        let mut world = airborne(config, config.hover_throttle());
        let attitude = to_rot(&UnitQuaternion::from_axis_angle(&Vector3::x_axis(), -pitch_deg.to_radians()));
        let sticks = StickState { throttle: 1.0, ..Default::default() };
        for _ in 0..(12.0 / DT) as usize {
            world.bodies[world.body].set_rotation(attitude, true);
            world.bodies[world.body].set_angvel(Vector::ZERO, true);
            world.step(config, &sticks, DT);
        }
        world.state().velocity
    }

    #[test]
    fn sits_still_on_the_ground_at_zero_throttle() {
        for p in PROFILES.iter() {
            let config = p.config;
            let mut world = world_at(&config, 0.05, &[]);
            fly(&mut world, &config, &StickState::default(), 2.0);
            let s = world.state();
            assert!(!s.crashed, "{} crashed", p.name);
            assert!(s.velocity.norm() < 0.05, "{} moving at {}", p.name, s.velocity.norm());
        }
    }

    #[test]
    fn hover_throttle_holds_altitude() {
        for p in PROFILES.iter() {
            let config = p.config;
            let mut world = airborne(&config, config.hover_throttle());
            let sticks = StickState { throttle: config.hover_throttle(), ..Default::default() };
            fly(&mut world, &config, &sticks, 3.0);
            let s = world.state();
            assert!((s.position.y - 500.0).abs() < 0.5, "{} at {}", p.name, s.position.y);
            assert!(s.velocity.norm() < 0.2, "{} drifting at {}", p.name, s.velocity.norm());
        }
    }

    #[test]
    fn full_stick_roll_reaches_rate_setpoint() {
        for p in PROFILES.iter() {
            let config = p.config;
            let mut world = airborne(&config, config.hover_throttle());
            let sticks = StickState { throttle: config.hover_throttle(), roll: 1.0, ..Default::default() };
            fly(&mut world, &config, &sticks, 0.5);
            let rate = world.state().angular_velocity.z.abs().to_degrees();
            let expected = config.roll_rates.max_deg_s();
            assert!((rate - expected).abs() < expected * 0.03, "{} rolling at {} not {}", p.name, rate, expected);
        }
    }

    #[test]
    fn rate_loop_is_quick_and_well_damped_at_any_throttle() {
        // Judged the way PIDtoolbox judges a blackbox log: P, I and D alone,
        // without feedforward. The real Betaflight tunes should settle the
        // modelled airframes quickly and without much bounce.
        for p in PROFILES.iter() {
            let mut config = p.config;
            config.roll_pid.ff = 0.0;
            config.pitch_pid.ff = 0.0;
            config.yaw_pid.ff = 0.0;
            for throttle in [0.0, 0.15, config.hover_throttle(), 0.6, 0.9] {
                for (axis, name, max_rise, max_overshoot) in
                    [(0, "roll", 65.0, 15.0), (1, "pitch", 65.0, 15.0), (2, "yaw", 90.0, 10.0)]
                {
                    let (rise, overshoot) = step_response(&config, throttle, axis);
                    assert!(
                        rise <= max_rise && overshoot <= max_overshoot,
                        "{} {name} at throttle {throttle:.2}: {rise} ms, {overshoot:.1}% overshoot",
                        p.name
                    );
                }
            }
        }
    }

    #[test]
    fn top_speeds_match_the_drone_class() {
        // Roughly what pilots report flat out: a 6S 5 inch around 155 km/h, a
        // 4S 3 inch around 110 km/h and a 1S whoop around 50 km/h.
        let cases = [(0, 36.0..44.0, 40.0..47.0), (1, 25.0..33.0, 27.0..35.0), (2, 9.0..14.0, 11.0..17.0)];
        for (index, climb_range, forward_range) in cases {
            let p = &PROFILES[index];
            let climb = terminal_velocity(&p.config, 0.0).y;
            assert!(climb_range.contains(&climb), "{} climbs at {climb:.1} m/s", p.name);
            let forward = -terminal_velocity(&p.config, 75.0).z;
            assert!(forward_range.contains(&forward), "{} flies at {forward:.1} m/s", p.name);
        }
    }

    #[test]
    fn hard_landing_crashes_and_soft_landing_does_not() {
        let config = PROFILES[0].config;
        let mut soft = world_at(&config, 0.5, &[]);
        soft.bodies[soft.body].set_linvel(Vector::new(0.0, -2.0, 0.0), true);
        fly(&mut soft, &config, &StickState::default(), 1.0);
        assert!(!soft.state().crashed);

        let mut hard = world_at(&config, 0.5, &[]);
        hard.bodies[hard.body].set_linvel(Vector::new(0.0, -10.0, 0.0), true);
        fly(&mut hard, &config, &StickState::default(), 1.0);
        assert!(hard.state().crashed);
    }

    #[test]
    fn soft_wall_contact_bounces_and_fast_contact_crashes() {
        let config = PROFILES[0].config;
        let wall = Collider::upright_box(Point3::new(1.0, -1.0, -5.0), Point3::new(2.0, 10.0, 5.0));

        let mut slow = world_at(&config, 5.0, std::slice::from_ref(&wall));
        slow.bodies[slow.body].set_gravity_scale(0.0, true);
        slow.bodies[slow.body].set_linvel(Vector::new(2.0, 0.0, 0.0), true);
        fly(&mut slow, &config, &StickState::default(), 1.0);
        assert!(!slow.state().crashed);
        assert!(slow.state().position.x < 1.0 - config.collision_radius + 0.01);

        let mut fast = world_at(&config, 5.0, std::slice::from_ref(&wall));
        fast.bodies[fast.body].set_gravity_scale(0.0, true);
        fast.bodies[fast.body].set_linvel(Vector::new(15.0, 0.0, 0.0), true);
        fly(&mut fast, &config, &StickState::default(), 1.0);
        assert!(fast.state().crashed);
    }

    #[test]
    fn whoop_survives_a_hit_that_breaks_a_five_inch() {
        let wall = Collider::upright_box(Point3::new(1.0, -1.0, -5.0), Point3::new(2.0, 10.0, 5.0));
        for (index, survives) in [(0, false), (2, true)] {
            let config = PROFILES[index].config;
            let mut world = world_at(&config, 5.0, std::slice::from_ref(&wall));
            world.bodies[world.body].set_gravity_scale(0.0, true);
            world.bodies[world.body].set_linvel(Vector::new(8.0, 0.0, 0.0), true);
            fly(&mut world, &config, &StickState::default(), 1.0);
            assert_eq!(!world.state().crashed, survives, "{}", PROFILES[index].name);
        }
    }

    #[test]
    fn upside_down_on_the_ground_or_a_box_is_a_crash() {
        let config = PROFILES[1].config;
        let flipped = UnitQuaternion::from_axis_angle(&Vector3::z_axis(), std::f32::consts::PI);
        let mut on_ground = PhysicsWorld::new(&[], Point3::new(0.0, 0.2, 0.0), flipped, &config);
        fly(&mut on_ground, &config, &StickState::default(), 1.0);
        assert!(on_ground.state().crashed);

        let block = Collider::upright_box(Point3::new(-1.0, 0.0, -1.0), Point3::new(1.0, 2.0, 1.0));
        let mut on_box = PhysicsWorld::new(&[block], Point3::new(0.0, 2.2, 0.0), flipped, &config);
        fly(&mut on_box, &config, &StickState::default(), 1.0);
        assert!(on_box.state().crashed);
        assert!(on_box.state().position.y > 1.9);
    }

    #[test]
    fn punching_out_from_hover_builds_thrust_quickly() {
        // Milliseconds from full throttle to 90% of the climbing push.
        for (index, max_ms) in [(0, 40), (1, 30), (2, 25)] {
            let config = PROFILES[index].config;
            let hover = config.hover_throttle();
            let mut world = airborne(&config, hover);
            world.step(&config, &StickState { throttle: hover, ..Default::default() }, DT);
            let mut prev = world.state().velocity.y;
            let mut accel = Vec::new();
            for _ in 0..150 {
                world.step(&config, &StickState { throttle: 1.0, ..Default::default() }, DT);
                let v = world.state().velocity.y;
                accel.push((v - prev) / DT);
                prev = v;
            }
            let peak = accel.iter().cloned().fold(0.0f32, f32::max);
            let ms = accel.iter().position(|&a| a > 0.9 * peak).unwrap() + 1;
            assert!(ms <= max_ms, "{}: {ms} ms", PROFILES[index].name);
        }
    }

    /// Stick positions drawn from `rng`, each held for 50 to 300 ms, for
    /// `seconds` of flight at one millisecond a step.
    fn random_sticks(rng: &mut crate::world::rng::CourseRng, seconds: f32) -> Vec<StickState> {
        let steps = (seconds / DT) as usize;
        let mut out = Vec::with_capacity(steps);
        while out.len() < steps {
            let sticks = StickState {
                throttle: rng.random_range(0.0..1.0),
                yaw: rng.random_range(-1.0..1.0),
                pitch: rng.random_range(-1.0..1.0),
                roll: rng.random_range(-1.0..1.0),
            };
            let hold = rng.random_range(50..300);
            out.extend(std::iter::repeat_n(sticks, hold));
        }
        out.truncate(steps);
        out
    }

    /// What has to hold after every step, whatever the sticks did. `solids`
    /// are the obstacles with their bounds, to look for the drone inside one.
    fn check_step(
        name: &str,
        seed: u64,
        step: usize,
        state: &DroneState,
        crashed_at: &mut Option<DroneState>,
        solids: &[(Point3<f32>, Point3<f32>, SharedShape)],
    ) {
        let at = format!("{name}, seed {seed}, step {step}");
        let finite = state.position.coords.iter().all(|v| v.is_finite())
            && state.velocity.iter().all(|v| v.is_finite())
            && state.angular_velocity.iter().all(|v| v.is_finite())
            && state.orientation.coords.iter().all(|v| v.is_finite());
        assert!(finite, "{at}: not finite: {state:?}");
        assert!(state.position.y > -0.01, "{at}: under the ground at {:?}", state.position);
        // Twice the fastest drone's top speed, and more than any dive.
        assert!(state.velocity.norm() < 90.0, "{at}: {:.0} m/s", state.velocity.norm());
        let p = state.position;
        for (min, max, shape) in solids {
            if (0..3).all(|i| p[i] > min[i] && p[i] < max[i]) {
                let inside = shape.contains_point(&Pose::IDENTITY, Vector::new(p.x, p.y, p.z));
                assert!(!inside, "{at}: inside an obstacle at {p:?}");
            }
        }
        match crashed_at {
            Some(then) => {
                assert!(state.crashed, "{at}: came back from a crash");
                assert_eq!(state.position, then.position, "{at}: moved after crashing");
            }
            None if state.crashed => *crashed_at = Some(*state),
            None => {}
        }
    }

    /// Each drone flown on random sticks, over an open field and from the
    /// start of a few courses, with no sign of the physics going wrong.
    /// A failure names the seed, which flies the same way again.
    #[test]
    fn random_sticks_never_break_the_physics() {
        for (index, p) in PROFILES.iter().enumerate() {
            for seed in 0..16u64 {
                let mut rng = crate::world::rng::CourseRng::new(seed * 31 + index as u64);
                let sticks = random_sticks(&mut rng, 4.0);
                let (mut world, solids) = if seed % 2 == 0 {
                    (world_at(&p.config, 0.1, &[]), Vec::new())
                } else {
                    let scene = crate::world::procedural::course(seed as u32);
                    let solids = scene
                        .colliders
                        .iter()
                        .filter_map(|c| {
                            let points: Vec<Vector> = c.points.iter().map(|q| Vector::new(q.x, q.y, q.z)).collect();
                            let shape = SharedShape::convex_hull(&points)?;
                            let min = c.points.iter().fold(Point3::from([f32::INFINITY; 3]), |m, q| m.inf(q));
                            let max = c.points.iter().fold(Point3::from([f32::NEG_INFINITY; 3]), |m, q| m.sup(q));
                            Some((min, max, shape))
                        })
                        .collect();
                    let world =
                        PhysicsWorld::new(&scene.colliders, scene.spawn_position, scene.spawn_orientation, &p.config);
                    (world, solids)
                };
                let mut crashed_at = None;
                for (step, s) in sticks.iter().enumerate() {
                    world.step(&p.config, s, DT);
                    check_step(p.name, seed, step, &world.state(), &mut crashed_at, &solids);
                }
            }
        }
    }

    /// Flying the same sticks with roll and yaw turned the other way gives
    /// the mirror image of the flight. The props are laid out and spun so
    /// the quad is its own mirror image left to right, so a flight that
    /// drifts off the mirror has something lopsided in it: a wrong sign in
    /// the mixer or the rate loop, or props turning the wrong way.
    #[test]
    fn mirrored_sticks_fly_a_mirrored_path() {
        for p in &PROFILES {
            let mut rng = crate::world::rng::CourseRng::new(7);
            let sticks = random_sticks(&mut rng, 1.5);
            let hover = p.config.hover_throttle();
            let mut plain = airborne(&p.config, hover);
            let mut mirrored = airborne(&p.config, hover);
            for s in &sticks {
                // Keep near a hover so the flight stays short and tame.
                let s = StickState { throttle: hover + (s.throttle - 0.5) * 0.3, ..*s };
                plain.step(&p.config, &s, DT);
                mirrored.step(&p.config, &StickState { roll: -s.roll, yaw: -s.yaw, ..s }, DT);
            }
            let (a, b) = (plain.state(), mirrored.state());
            let flip = Vector3::new(-1.0, 1.0, 1.0);
            let gap = (a.position.coords.component_mul(&flip) - b.position.coords).norm();
            let travel = (a.position.coords - Vector3::new(0.0, 500.0, 0.0)).norm();
            assert!(travel > 1.0, "{} hardly moved", p.name);
            assert!(gap < 0.01 * travel.max(1.0), "{}: {gap:.3} m off the mirror after {travel:.1} m", p.name);
            // Angular velocity turns the other way about the axes the mirror
            // crosses.
            let spin = Vector3::new(1.0, -1.0, -1.0);
            let spin_gap = (a.angular_velocity.component_mul(&spin) - b.angular_velocity).norm();
            assert!(spin_gap < 0.05 * a.angular_velocity.norm().max(1.0), "{}: spin off by {spin_gap:.3}", p.name);
        }
    }

    /// The drone settles on top of the start pad, not inside it, so the
    /// camera is above the pad and can see it.
    #[test]
    fn drone_rests_on_top_of_the_start_pad() {
        for seed in [0, 1, 42] {
            let scene = crate::world::procedural::course(seed);
            let config = PROFILES[0].config;
            let mut world =
                PhysicsWorld::new(&scene.colliders, scene.spawn_position, scene.spawn_orientation, &config);
            fly(&mut world, &config, &StickState::default(), 2.0);
            let y = world.state().position.y;
            assert!((y - (0.05 + FRAME_HALF_HEIGHT)).abs() < 0.01, "map {seed}: resting at {y}");
        }
    }
}
