//! Course generator. A course is a closed race line with gates and features
//! set along it, freestyle spots on their own patches of ground around it, a
//! landmark in the middle and a ring of trees at the edge.
//!
//! Everything stands on the ground or rests on something else, and
//! every feature on the line is turned to face along it. Spots keep clear of
//! the line and of each other, so nothing ends up inside anything else.

use nalgebra::{Point3, UnitQuaternion, Vector2, Vector3};
use rand::Rng;

use super::rng::CourseRng;

use crate::render::framebuffer::Color;
use crate::world::primitives;
use crate::world::scene::Scene;
use crate::world::mesh::Mesh;

/// Freestyle spots stay within this distance of the center on both axes, m.
const MAP_HALF: f32 = 180.0;
/// Half the width of the grass, m. The ring of trees stands just inside it.
const GROUND_HALF: f32 = 215.0;
/// Free space kept on each side of the race line, m.
const CORRIDOR: f32 = 7.0;
/// Room left between neighbouring freestyle spots, m.
const SPOT_GAP: f32 = 3.0;
/// Distance along the line from the start to the first gate and from the last
/// gate back to the start, m.
const START_STRAIGHT: f32 = 20.0;
/// Rough distance along the line between gates, m.
const GATE_SPACING: f32 = 34.0;
const GATE_WIDTH: f32 = 3.2;
const GATE_HEIGHT: f32 = 2.4;
/// Thickness of gate posts and beams, as `primitives::gate` builds them.
const GATE_BAR: f32 = 0.15;
/// From the middle gate of a tunnel to the gates at its ends, m.
const TUNNEL_HALF_LENGTH: f32 = 2.5;
/// How far the line may stray sideways inside a tunnel, m. A 1.8 m ball
/// still fits through the gates at this.
const TUNNEL_MAX_BEND: f32 = 0.4;
/// How far the line may stray sideways inside a pipe or a building, m.
const LONG_FEATURE_MAX_BEND: f32 = 1.0;
/// How far the line may stray sideways under an overpass, m.
const OVERPASS_MAX_BEND: f32 = 3.0;
/// Longest pipe on the line, m.
const PIPE_MAX_LENGTH: f32 = 18.0;
/// Half a building on the line, across the line and along it, m.
const BUILDING_HALF_X: f32 = 8.0;
const BUILDING_HALF_Z: f32 = 6.0;
/// Half an overpass, across the line and along it, m.
const OVERPASS_HALF_X: f32 = 14.0;
const OVERPASS_HALF_Z: f32 = 3.5;
/// Room the whoop park needs, m.
const WHOOP_PARK_RADIUS: f32 = 26.0;
/// Half the width of its rubber floor, m.
const WHOOP_PARK_HALF: f32 = 18.0;
/// Opening of a whoop gate and the thickness of its bars, m.
const WHOOP_GATE_W: f32 = 0.8;
const WHOOP_GATE_H: f32 = 0.6;
const WHOOP_BAR: f32 = 0.05;
/// Thickness of a pipe's wall, m.
const PIPE_WALL: f32 = 0.25;
/// Pieces around a pipe.
const PIPE_SIDES: usize = 12;
/// Height the race line runs at on the start pad, m.
const START_HEIGHT: f32 = 1.0;
/// Highest map number. Small enough to read off the menu.
pub const MAX_SEED: u32 = 999_999;

const CONCRETE: Color = Color::new(150, 150, 145);
const DARK_CONCRETE: Color = Color::new(100, 100, 105);
const STEEL: Color = Color::new(120, 125, 135);
const PAD: Color = Color::new(105, 105, 100);
/// How tall the concrete pads are, m.
const PAD_HEIGHT: f32 = 0.05;
const RUBBER: Color = Color::new(140, 70, 55);
const SAND: Color = Color::new(205, 185, 130);
const CRANE: Color = Color::new(235, 185, 30);
const BRICK: Color = Color::new(150, 75, 55);
const REBAR: Color = Color::new(120, 70, 40);
const TIMBER: Color = Color::new(170, 130, 80);
const GLASS: Color = Color::new(60, 80, 110);
const CARS: [Color; 6] = [
    Color::new(180, 40, 40),
    Color::new(40, 70, 150),
    Color::new(200, 200, 205),
    Color::new(35, 35, 40),
    Color::new(120, 125, 130),
    Color::new(60, 110, 80),
];
/// Closest two trees in the ring can stand, m: the width of the widest crown.
const TREE_SPACING: f32 = 3.6;
const BARK: Color = Color::new(90, 60, 35);
const LEAVES: [Color; 3] = [Color::new(40, 110, 50), Color::new(30, 90, 45), Color::new(60, 120, 40)];
const CONTAINERS: [Color; 5] = [
    Color::new(150, 70, 45),
    Color::new(40, 80, 140),
    Color::new(50, 110, 70),
    Color::new(200, 110, 40),
    Color::new(130, 130, 130),
];
const MAST_RED: Color = Color::new(210, 50, 40);
const MAST_WHITE: Color = Color::new(225, 225, 225);

/// Gate colors for a course: the first gate, then the rest in turn.
const PALETTES: [[Color; 3]; 5] = [
    [Color::new(255, 100, 30), Color::new(30, 150, 255), Color::new(255, 220, 30)],
    [Color::new(30, 220, 80), Color::new(180, 50, 220), Color::new(255, 80, 180)],
    [Color::new(30, 220, 220), Color::new(220, 40, 40), Color::new(255, 220, 30)],
    [Color::new(255, 100, 30), Color::new(30, 220, 80), Color::new(30, 150, 255)],
    [Color::new(180, 50, 220), Color::new(30, 220, 220), Color::new(255, 100, 30)],
];

/// A course from a random map number, `scale` times its normal size.
pub fn random_course(scale: f32) -> Scene {
    course_at(rand::rng().random_range(0..=MAX_SEED), scale)
}

/// The course for a map number, `scale` times its normal size: every
/// object, the distances between them and the race line.
pub fn course_at(seed: u32, scale: f32) -> Scene {
    let mut scene = course(seed);
    if scale == 1.0 {
        return scene;
    }
    let mut meshes = std::mem::take(&mut scene.meshes);
    for mesh in &mut meshes {
        mesh.scale(scale);
    }
    let line = scene.race_line.iter().map(|p| Point3::from(p.coords * scale)).collect();
    let spawn = Point3::from(scene.spawn_position.coords * scale);
    Scene::finalize(meshes, spawn, scene.spawn_orientation, line, scene.gates, seed)
}

/// The course for a map number. The same number always gives the same course.
pub fn course(seed: u32) -> Scene {
    build(seed).0
}

/// The course for a map number, with the race line it was laid along, the
/// freestyle spots that found room and whether the whoop park did.
fn build(seed: u32) -> (Scene, RaceLine, Vec<Spot>, bool) {
    let mut rng = CourseRng::new(seed as u64);
    let palette = PALETTES[rng.random_range(0..PALETTES.len())];
    let line = RaceLine::new(&mut rng);
    let mut b = Builder { rng, palette, meshes: Vec::new(), spots: Vec::new() };

    b.meshes.extend(primitives::ground_plane(GROUND_HALF * 2.0, 125, 20));
    let (flight_path, gates) = b.track(&line);
    b.landmark(&line);
    let park = b.whoop_park(&line);
    let spots = b.freestyle_spots(&line);
    b.tree_line();

    // Start on a pad at the beginning of the line, nose along it. The drone
    // looks down its own -z, so turn -z onto the line.
    let start = line.at(0.0);
    let dir = line.direction(0.0);
    let pad = Frame::along(start, dir);
    b.pad(&pad, 1.5, 1.5);
    let facing = UnitQuaternion::from_axis_angle(&Vector3::y_axis(), (-dir.x).atan2(-dir.y));
    // Drop the drone onto the pad from just above it.
    let spawn = Point3::new(start.x, PAD_HEIGHT + 0.05, start.y);
    (Scene::finalize(b.meshes, spawn, facing, flight_path, gates, seed), line, spots, park)
}

/// The race line on the ground: a smooth closed loop, stored as points about
/// a metre apart, so a point's index is roughly its distance along the line.
struct RaceLine {
    points: Vec<Vector2<f32>>,
}

impl RaceLine {
    fn new(rng: &mut CourseRng) -> Self {
        let n = rng.random_range(9..=12);
        let control: Vec<Vector2<f32>> = (0..n)
            .map(|i| {
                let angle = i as f32 / n as f32 * std::f32::consts::TAU + rng.random_range(-0.15..0.15);
                let radius = rng.random_range(85.0..140.0);
                Vector2::new(angle.cos() * radius, angle.sin() * radius)
            })
            .collect();

        let mut dense = Vec::with_capacity(n * 50);
        for i in 0..n {
            let p = |k: usize| control[(i + k + n - 1) % n];
            for step in 0..50 {
                dense.push(catmull_rom(p(0), p(1), p(2), p(3), step as f32 / 50.0));
            }
        }

        // Walk the dense loop and drop a point every metre.
        let mut points = vec![dense[0]];
        let mut carried = 0.0;
        for i in 0..dense.len() {
            let a = dense[i];
            let b = dense[(i + 1) % dense.len()];
            let seg = (b - a).norm();
            let mut t = 1.0 - carried;
            while t <= seg {
                points.push(a + (b - a) * (t / seg));
                t += 1.0;
            }
            carried = seg - (t - 1.0);
        }
        // The last point can land almost on top of the first.
        if (points[points.len() - 1] - points[0]).norm() < 0.5 {
            points.pop();
        }
        Self { points }
    }

    fn length(&self) -> f32 {
        self.points.len() as f32
    }

    fn at(&self, s: f32) -> Vector2<f32> {
        let n = self.points.len();
        let s = s.rem_euclid(n as f32);
        let i = s.floor() as usize;
        let t = s - i as f32;
        self.points[i % n].lerp(&self.points[(i + 1) % n], t)
    }

    /// Unit direction of travel at `s`.
    fn direction(&self, s: f32) -> Vector2<f32> {
        (self.at(s + 1.0) - self.at(s - 1.0)).normalize()
    }

    /// How far the line strays sideways, within `half` either side of `s`,
    /// from the straight line through `s` along its direction there.
    fn bend(&self, s: f32, half: f32) -> f32 {
        let (p, d) = (self.at(s), self.direction(s));
        [-half, -half / 2.0, half / 2.0, half]
            .iter()
            .map(|&ds| {
                let q = self.at(s + ds) - p;
                (d.x * q.y - d.y * q.x).abs()
            })
            .fold(0.0, f32::max)
    }

    /// Distance from `p` to the nearest point of the line, give or take half
    /// a metre.
    fn distance_to(&self, p: Vector2<f32>) -> f32 {
        self.points.iter().map(|q| (q - p).norm()).fold(f32::INFINITY, f32::min)
    }
}

fn catmull_rom(p0: Vector2<f32>, p1: Vector2<f32>, p2: Vector2<f32>, p3: Vector2<f32>, t: f32) -> Vector2<f32> {
    let t2 = t * t;
    let t3 = t2 * t;
    (p1 * 2.0 + (p2 - p0) * t + (p0 * 2.0 - p1 * 5.0 + p2 * 4.0 - p3) * t2 + (p1 * 3.0 - p0 - p2 * 3.0 + p3) * t3) * 0.5
}

/// A place on the ground and a heading. Local +z points along the heading
/// and +y up, so a gate built in the frame is flown through along +z.
#[derive(Clone, Copy)]
struct Frame {
    origin: Point3<f32>,
    yaw_deg: f32,
    rotation: UnitQuaternion<f32>,
}

impl Frame {
    fn new(x: f32, z: f32, yaw_deg: f32) -> Self {
        Self {
            origin: Point3::new(x, 0.0, z),
            yaw_deg,
            rotation: UnitQuaternion::from_axis_angle(&Vector3::y_axis(), yaw_deg.to_radians()),
        }
    }

    /// At `p` on the ground, local +z along `dir`.
    fn along(p: Vector2<f32>, dir: Vector2<f32>) -> Self {
        Self::new(p.x, p.y, dir.x.atan2(dir.y).to_degrees())
    }

    fn point(&self, x: f32, y: f32, z: f32) -> Point3<f32> {
        self.origin + self.rotation * Vector3::new(x, y, z)
    }
}

/// What stands at a gate position on the race line.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Feature {
    Gate,
    Raised,
    Ladder,
    Window,
    Arch,
    Tunnel,
    /// A big pipe to fly through, on the ground or up on saddles.
    Pipe,
    /// A building with a window on each side of the line, to fly in one
    /// and out the other.
    Building,
    /// A road bridge across the line.
    Overpass,
    /// A big frame of a gate.
    Frame,
}

/// A freestyle spot, built around its own center away from the race line.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Spot {
    Bando,
    Containers,
    Towers,
    Arches,
    Poles,
    Scaffold,
    Table,
    Ramps,
    Grove,
    Office,
    Garage,
    PipeYard,
    Site,
    Warehouse,
}

impl Spot {
    /// Radius of the ground the spot needs, m.
    fn radius(self) -> f32 {
        match self {
            Spot::Bando => 9.0,
            Spot::Containers => 11.0,
            Spot::Towers => 7.0,
            Spot::Arches => 10.0,
            Spot::Poles => 9.0,
            Spot::Scaffold => 4.5,
            Spot::Table => 6.0,
            Spot::Ramps => 10.0,
            Spot::Grove => 9.0,
            Spot::Office => 10.5,
            Spot::Garage => 29.5,
            Spot::Site => 28.5,
            Spot::Warehouse => 24.5,
            Spot::PipeYard => 14.0,
        }
    }
}

struct Builder {
    rng: CourseRng,
    palette: [Color; 3],
    meshes: Vec<Mesh>,
    /// Centers and radii of the ground already taken by spots.
    spots: Vec<(Vector2<f32>, f32)>,
}

impl Builder {
    // ─── Building blocks, all in a frame's local coordinates ───

    /// A solid box between two corners.
    fn solid(&mut self, f: &Frame, min: [f32; 3], max: [f32; 3], color: Color) {
        let center = f.point((min[0] + max[0]) / 2.0, (min[1] + max[1]) / 2.0, (min[2] + max[2]) / 2.0);
        let size = Vector3::new(max[0] - min[0], max[1] - min[1], max[2] - min[2]);
        self.meshes.push(primitives::block(center, size, f.yaw_deg, color));
    }

    /// A flat concrete patch on the ground. It is solid, so a drone sits on
    /// top of it rather than sinking in, which would put the camera inside
    /// the pad where it can't be seen.
    fn pad(&mut self, f: &Frame, half_x: f32, half_z: f32) {
        self.floor(f, half_x, half_z, PAD);
    }

    /// A pad in any colour.
    fn floor(&mut self, f: &Frame, half_x: f32, half_z: f32, color: Color) {
        let center = f.point(0.0, PAD_HEIGHT / 2.0, 0.0);
        let size = Vector3::new(half_x * 2.0, PAD_HEIGHT, half_z * 2.0);
        self.meshes.push(primitives::block(center, size, f.yaw_deg, color));
    }

    fn gate(&mut self, f: &Frame, [x, y, z]: [f32; 3], width: f32, height: f32, color: Color) {
        self.meshes.extend(primitives::gate(f.point(x, y, z), f.yaw_deg, width, height, color));
    }

    /// A box turned by `turn` about its own center at (x, y, z).
    fn turned(&mut self, f: &Frame, [x, y, z]: [f32; 3], size: [f32; 3], turn: UnitQuaternion<f32>, color: Color) {
        let size = Vector3::new(size[0], size[1], size[2]);
        self.meshes.push(primitives::oriented_block(f.point(x, y, z), size, f.rotation * turn, color));
    }

    /// A pipe lying along local z with its axis at (x, y, z), built from flat
    /// pieces that meet at their outer edges. The one at the bottom is flat,
    /// so the pipe rests on whatever is under it at `y - radius - wall`. A
    /// short one is a hoop.
    #[allow(clippy::too_many_arguments)]
    fn pipe(&mut self, f: &Frame, [x, y, z]: [f32; 3], radius: f32, wall: f32, length: f32, color: Color) {
        let step = std::f32::consts::TAU / PIPE_SIDES as f32;
        let width = 2.0 * (radius + wall) * (step / 2.0).tan();
        let mid = radius + wall / 2.0;
        for i in 0..PIPE_SIDES {
            let angle = -std::f32::consts::FRAC_PI_2 + i as f32 * step;
            let at = [x + angle.cos() * mid, y + angle.sin() * mid, z];
            let turn = UnitQuaternion::from_axis_angle(&Vector3::z_axis(), angle - std::f32::consts::FRAC_PI_2);
            self.turned(f, at, [width, wall, length], turn, color);
        }
    }

    /// A square bar of thickness `t` from `a` to `b`.
    fn strut(&mut self, f: &Frame, a: [f32; 3], b: [f32; 3], t: f32, color: Color) {
        self.plank(f, a, b, t, t, color);
    }

    /// A board `thick` deep and `width` across whose middle runs from `a`
    /// to `b`, with its width level. If a corner at the bottom end would
    /// dip under the ground, the board is lifted clear.
    #[allow(clippy::too_many_arguments)]
    fn plank(&mut self, f: &Frame, a: [f32; 3], b: [f32; 3], width: f32, thick: f32, color: Color) {
        let (a, b) = (Vector3::from(a), Vector3::from(b));
        let d = b - a;
        let yaw = (-d.z).atan2(d.x);
        let pitch = d.y.atan2(d.x.hypot(d.z));
        let turn = UnitQuaternion::from_axis_angle(&Vector3::y_axis(), yaw)
            * UnitQuaternion::from_axis_angle(&Vector3::z_axis(), pitch);
        let r = turn.to_rotation_matrix();
        let half = [d.norm() / 2.0, thick / 2.0, width / 2.0];
        let reach: f32 = (0..3).map(|i| r[(1, i)].abs() * half[i]).sum();
        let mut mid = (a + b) / 2.0;
        mid.y = mid.y.max(reach + 0.002);
        self.turned(f, [mid.x, mid.y, mid.z], [d.norm(), thick, width], turn, color);
    }

    /// A round hollow chimney standing at (x, z), open at the top. The wall
    /// facing `door` (degrees round from local +x towards +z) starts
    /// `door_h` up, leaving a way out at the bottom.
    #[allow(clippy::too_many_arguments)]
    fn chimney(&mut self, f: &Frame, [x, z]: [f32; 2], radius: f32, wall: f32, height: f32, door: f32, door_h: f32, color: Color) {
        let sides = 16;
        let step = std::f32::consts::TAU / sides as f32;
        let width = 2.0 * (radius + wall) * (step / 2.0).tan();
        let mid = radius + wall / 2.0;
        for i in 0..sides {
            let angle = i as f32 * step;
            let off = (angle - door.to_radians()).rem_euclid(std::f32::consts::TAU);
            let bottom = if off < step * 0.6 || off > std::f32::consts::TAU - step * 0.6 { door_h } else { 0.0 };
            let at = [x + angle.cos() * mid, (bottom + height) / 2.0, z + angle.sin() * mid];
            let turn = UnitQuaternion::from_axis_angle(&Vector3::y_axis(), std::f32::consts::FRAC_PI_2 - angle);
            self.turned(f, at, [width, height - bottom, wall], turn, color);
        }
    }

    /// A round post standing at (x, y, z).
    fn post(&mut self, f: &Frame, [x, y, z]: [f32; 3], radius: f32, height: f32, color: Color) {
        self.meshes.push(primitives::pillar(f.point(x, y, z), radius, height, color));
    }

    /// A wall with rectangular holes in it. It runs along local x when
    /// `along_x`, otherwise along z. `thick` is its extent across, `span` its
    /// extent along and `rise` its bottom and top. Each opening is
    /// `[along_from, along_to, bottom, top]`.
    #[allow(clippy::too_many_arguments)]
    fn wall(
        &mut self,
        f: &Frame,
        along_x: bool,
        thick: (f32, f32),
        span: (f32, f32),
        rise: (f32, f32),
        openings: &[[f32; 4]],
        color: Color,
    ) {
        let piece = |b: &mut Self, u0: f32, u1: f32, v0: f32, v1: f32| {
            if along_x {
                b.solid(f, [u0, v0, thick.0], [u1, v1, thick.1], color);
            } else {
                b.solid(f, [thick.0, v0, u0], [thick.1, v1, u1], color);
            }
        };
        let mut openings = openings.to_vec();
        openings.sort_by(|a, b| a[0].total_cmp(&b[0]));
        let mut cursor = span.0;
        for [u0, u1, v0, v1] in openings {
            if u0 > cursor {
                piece(self, cursor, u0, rise.0, rise.1);
            }
            if v0 > rise.0 {
                piece(self, u0, u1, rise.0, v0);
            }
            if v1 < rise.1 {
                piece(self, u0, u1, v1, rise.1);
            }
            cursor = u1;
        }
        if cursor < span.1 {
            piece(self, cursor, span.1, rise.0, rise.1);
        }
    }

    fn tree(&mut self, x: f32, z: f32) {
        let trunk = self.rng.random_range(1.5..2.5);
        let radius = self.rng.random_range(1.0..1.8);
        let height = self.rng.random_range(3.0..5.0);
        let leaves = LEAVES[self.rng.random_range(0..LEAVES.len())];
        self.meshes.push(primitives::pillar(Point3::new(x, 0.0, z), 0.18, trunk, BARK));
        // The crown starts a little below the top of the trunk so the two
        // meet without a seam.
        self.meshes.push(primitives::cone(Point3::new(x, trunk - 0.3, z), radius, height, leaves));
    }

    // ─── The race line ───

    /// Gates and features along the line. Returns the path a drone takes
    /// through them, one point per line point, at the height of the opening
    /// at each gate and easing between gates. Then where each feature is
    /// along it and what it is.
    fn track(&mut self, line: &RaceLine) -> (Vec<Point3<f32>>, Vec<(f32, Feature)>) {
        let usable = line.length() - 2.0 * START_STRAIGHT;
        let count = (usable / GATE_SPACING).floor() as usize + 1;
        let spacing = usable / (count - 1) as f32;

        let mut bag = Vec::new();
        let mut heights = vec![(0.0, START_HEIGHT)];
        let mut gates = Vec::with_capacity(count);
        for i in 0..count {
            let s = START_STRAIGHT + i as f32 * spacing;
            let f = Frame::along(line.at(s), line.direction(s));
            let color = if i == 0 { self.palette[0] } else { self.palette[1 + i % 2] };
            let feature = if i == 0 {
                Feature::Gate
            } else {
                if bag.is_empty() {
                    bag = vec![
                        Feature::Gate,
                        Feature::Raised,
                        Feature::Ladder,
                        Feature::Window,
                        Feature::Arch,
                        Feature::Tunnel,
                        Feature::Pipe,
                        Feature::Pipe,
                        Feature::Building,
                        Feature::Building,
                        Feature::Overpass,
                        Feature::Frame,
                        Feature::Frame,
                    ];
                    self.rng.shuffle(&mut bag);
                }
                let feature = bag.pop().unwrap();
                // The long ones are straight, so on a bend the line would run
                // into their sides. The wide ones need the rest of the line
                // to keep clear. Put a big frame there instead.
                if self.fits(line, s, &f, feature) { feature } else { Feature::Frame }
            };
            let (height, half_length) = self.feature(&f, feature, color);
            if half_length > 0.0 {
                // Hold the height all the way through, and a little past
                // each end.
                heights.push((s - half_length - 1.0, height));
                heights.push((s + half_length + 1.0, height));
            } else {
                heights.push((s, height));
            }
            gates.push((s, feature));

            // Slalom poles on the way to the next gate now and then.
            if i + 1 < count && self.rng.random_bool(0.35) {
                for k in 1..=3 {
                    let ps = s + spacing * k as f32 / 4.0;
                    let pf = Frame::along(line.at(ps), line.direction(ps));
                    let side = if k % 2 == 0 { 2.4 } else { -2.4 };
                    self.post(&pf, [side, 0.0, 0.0], 0.1, 2.8, self.palette[k % 3]);
                }
            }
        }
        heights.push((line.length(), START_HEIGHT));

        let path = (0..line.points.len())
            .map(|i| {
                let s = i as f32;
                let k = heights.iter().rposition(|&(hs, _)| hs <= s).unwrap();
                let (s0, h0) = heights[k];
                let (s1, h1) = heights[(k + 1).min(heights.len() - 1)];
                let t = if s1 > s0 { (s - s0) / (s1 - s0) } else { 0.0 };
                let ease = t * t * (3.0 - 2.0 * t);
                let p = line.points[i];
                Point3::new(p.x, h0 + (h1 - h0) * ease, p.y)
            })
            .collect();
        (path, gates)
    }

    /// Whether `feature` can stand on the line at `s`: straight enough
    /// there, and for the wide ones, with the rest of the line well clear of
    /// it.
    fn fits(&self, line: &RaceLine, s: f32, f: &Frame, feature: Feature) -> bool {
        let (max_bend, half_x, half_z) = match feature {
            Feature::Tunnel => (TUNNEL_MAX_BEND, 0.0, TUNNEL_HALF_LENGTH),
            Feature::Pipe => (LONG_FEATURE_MAX_BEND, 0.0, PIPE_MAX_LENGTH / 2.0),
            Feature::Building => (LONG_FEATURE_MAX_BEND, BUILDING_HALF_X, BUILDING_HALF_Z),
            Feature::Overpass => (OVERPASS_MAX_BEND, OVERPASS_HALF_X, OVERPASS_HALF_Z),
            _ => return true,
        };
        if line.bend(s, half_z + 0.5) > max_bend {
            return false;
        }
        if half_x == 0.0 {
            return true;
        }
        // Anywhere else on the line, well outside the footprint.
        let n = line.length();
        let back = f.rotation.inverse();
        let margin = CORRIDOR + 1.0;
        line.points.iter().enumerate().all(|(i, p)| {
            let ds = (i as f32 - s).rem_euclid(n);
            if ds.min(n - ds) <= half_z + margin {
                return true;
            }
            let local = back * (Point3::new(p.x, 0.0, p.y) - f.origin);
            local.x.abs() > half_x + margin || local.z.abs() > half_z + margin
        })
    }

    /// Build one feature on the line. Returns the height the line goes
    /// through it at, and how far along the line either side of its middle
    /// that height has to hold.
    fn feature(&mut self, f: &Frame, feature: Feature, color: Color) -> (f32, f32) {
        let (w, h) = (GATE_WIDTH, GATE_HEIGHT);
        let height = match feature {
            Feature::Gate => {
                self.gate(f, [0.0, 0.0, 0.0], w, h, color);
                h / 2.0
            }
            Feature::Raised => {
                // A gate up on legs that carry on down from its posts.
                let y = self.rng.random_range(2.5..5.0);
                self.gate(f, [0.0, y, 0.0], w, h, color);
                for x in [-w / 2.0, w / 2.0] {
                    self.post(f, [x, 0.0, 0.0], 0.1, y, STEEL);
                }
                y + h / 2.0
            }
            Feature::Ladder => {
                // A second gate standing on the beam of the first. The line
                // takes one or the other.
                let upper_y = h + GATE_BAR / 2.0;
                let upper_h = 2.2;
                self.gate(f, [0.0, 0.0, 0.0], w, h, color);
                self.gate(f, [0.0, upper_y, 0.0], w, upper_h, self.palette[0]);
                if self.rng.random_bool(0.5) { h / 2.0 } else { upper_y + upper_h / 2.0 }
            }
            Feature::Window => {
                // A wall across the line with a framed window in it.
                let sill = self.rng.random_range(0.5..2.5);
                let (half_w, open_h, top, t) = (1.7, 2.8, 6.5, 0.2);
                self.wall(f, true, (-t, t), (-5.0, 5.0), (0.0, top), &[[-half_w, half_w, sill, sill + open_h]], CONCRETE);
                self.gate(f, [0.0, sill, 0.0], half_w * 2.0, open_h, color);
                sill + open_h / 2.0
            }
            Feature::Arch => {
                // Two tall pillars and a beam: fly under, or loop over the top.
                let top = self.rng.random_range(8.0..11.0);
                for x in [-2.6, 2.6] {
                    self.post(f, [x, 0.0, 0.0], 0.35, top - 0.3, color);
                }
                self.solid(f, [-3.0, top - 0.8, -0.4], [3.0, top, 0.4], STEEL);
                self.rng.random_range(1.5..4.0)
            }
            Feature::Tunnel => {
                // Three gates in a row under a roof.
                for z in [-TUNNEL_HALF_LENGTH, 0.0, TUNNEL_HALF_LENGTH] {
                    self.gate(f, [0.0, 0.0, z], w, h, color);
                }
                let half = (w + GATE_BAR) / 2.0;
                let roof = TUNNEL_HALF_LENGTH + 0.1;
                self.solid(f, [-half, h + GATE_BAR / 2.0, -roof], [half, h + 0.3, roof], STEEL);
                return (h / 2.0, TUNNEL_HALF_LENGTH);
            }
            Feature::Pipe => {
                let radius = self.rng.random_range(2.4..3.2);
                let length = self.rng.random_range(PIPE_MAX_LENGTH * 0.6..PIPE_MAX_LENGTH);
                // On the ground, or up on two concrete saddles.
                let lift = if self.rng.random_bool(0.4) { self.rng.random_range(1.5..4.0) } else { 0.0 };
                if lift > 0.0 {
                    for z in [-length / 2.0 + 1.5, length / 2.0 - 1.5] {
                        self.solid(f, [-1.4, 0.0, z - 0.5], [1.4, lift, z + 0.5], CONCRETE);
                    }
                }
                let axis = lift + radius + PIPE_WALL;
                self.pipe(f, [0.0, axis, 0.0], radius, PIPE_WALL, length, color);
                return (axis, length / 2.0);
            }
            Feature::Building => {
                let height = self.building(f, color);
                self.spots.push((Vector2::new(f.origin.x, f.origin.z), BUILDING_HALF_X.hypot(BUILDING_HALF_Z) + 1.0));
                return (height, BUILDING_HALF_Z);
            }
            Feature::Overpass => {
                let height = self.overpass(f, color);
                self.spots.push((Vector2::new(f.origin.x, f.origin.z), OVERPASS_HALF_X.hypot(OVERPASS_HALF_Z) + 1.0));
                return (height, OVERPASS_HALF_Z);
            }
            Feature::Frame => {
                // A gate three times the size, with bars to match, standing
                // on the ground or on legs.
                let (fw, fh, bar) = (self.rng.random_range(6.0..8.0), self.rng.random_range(4.0..5.5), 0.4);
                let y = if self.rng.random_bool(0.5) { self.rng.random_range(1.5..4.0) } else { 0.0 };
                let hw = fw / 2.0;
                for x in [-hw, hw] {
                    self.solid(f, [x - bar / 2.0, 0.0, -bar / 2.0], [x + bar / 2.0, y + fh, bar / 2.0], color);
                }
                self.solid(f, [-hw - bar / 2.0, y + fh, -bar / 2.0], [hw + bar / 2.0, y + fh + bar, bar / 2.0], color);
                if y > 0.0 {
                    self.solid(f, [-hw + bar / 2.0, y - bar, -bar / 2.0], [hw - bar / 2.0, y, bar / 2.0], color);
                }
                y + fh / 2.0
            }
        };
        (height, 0.0)
    }

    /// A building standing across the line, which goes in through a window
    /// on one side and out through one on the other. Returns the height the
    /// line goes through at.
    fn building(&mut self, f: &Frame, color: Color) -> f32 {
        let (hx, hz, t, storey) = (BUILDING_HALF_X, BUILDING_HALF_Z, 0.3, 4.0);
        let storeys = self.rng.random_range(2..=4);
        let level = self.rng.random_range(0..storeys.min(3));
        let (half_w, sill, open_h) = (2.4, 0.6, 3.0);
        let top = storeys as f32 * storey;
        for k in 0..storeys {
            let y0 = k as f32 * storey;
            let y1 = y0 + storey;
            let window = |u: f32| [u - 1.0, u + 1.0, y0 + 1.2, y0 + 3.0];
            // The ends face along the line. The line goes through the one at
            // its level.
            let ends = if k == level {
                vec![window(-5.8), [-half_w, half_w, y0 + sill, y0 + sill + open_h], window(5.8)]
            } else {
                vec![window(-5.8), window(-2.5), window(2.5), window(5.8)]
            };
            for z in [hz - t, -hz] {
                self.wall(f, true, (z, z + t), (-hx, hx), (y0, y1), &ends, CONCRETE);
            }
            // The sides run between the ends.
            for x in [-hx, hx - t] {
                self.wall(f, false, (x, x + t), (-hz + t, hz - t), (y0, y1), &[window(-2.5), window(2.5)], CONCRETE);
            }
            // Floors fill the inside of the walls. Reaching into them would
            // put the roof's top in the same plane as the tops of the walls.
            let (sx, sz) = (hx - t, hz - t);
            let slab = if k + 1 == storeys { DARK_CONCRETE } else { CONCRETE };
            self.solid(f, [-sx, y1 - 0.25, -sz], [sx, y1, sz], slab);
        }
        // A band of the course color round the roof to spot it by.
        self.solid(f, [-hx, top, hz - t], [hx, top + 0.6, hz], color);
        self.solid(f, [-hx, top, -hz], [hx, top + 0.6, -hz + t], color);
        level as f32 * storey + sill + open_h / 2.0
    }

    /// A road bridge across the line on two pairs of piers. Returns the
    /// height the line goes under it at.
    fn overpass(&mut self, f: &Frame, color: Color) -> f32 {
        let (hx, hz) = (OVERPASS_HALF_X, OVERPASS_HALF_Z);
        let deck = self.rng.random_range(6.5..9.0);
        let thick = 0.8;
        for x in [-6.5, 6.5, -hx + 1.0, hx - 1.0] {
            self.solid(f, [x - 0.5, 0.0, -hz + 1.0], [x + 0.5, deck, hz - 1.0], CONCRETE);
        }
        self.solid(f, [-hx, deck, -hz], [hx, deck + thick, hz], DARK_CONCRETE);
        // Railings along both edges.
        for z in [-hz, hz - 0.2] {
            self.solid(f, [-hx, deck + thick, z], [hx, deck + thick + 1.0, z + 0.2], color);
        }
        self.rng.random_range(2.0..deck - 2.5)
    }

    // ─── Freestyle spots ───

    /// Find free ground for a spot of `radius` within `range` of (cx, cz).
    fn find_ground(&mut self, line: &RaceLine, radius: f32, cx: f32, cz: f32, range: f32) -> Option<Vector2<f32>> {
        let limit = MAP_HALF - radius;
        for _ in 0..80 {
            let p = Vector2::new(
                (cx + self.rng.random_range(-range..range)).clamp(-limit, limit),
                (cz + self.rng.random_range(-range..range)).clamp(-limit, limit),
            );
            let clear_of_line = line.distance_to(p) >= CORRIDOR + radius;
            let clear_of_spots = self.spots.iter().all(|&(q, r)| (p - q).norm() >= radius + r + SPOT_GAP);
            if clear_of_line && clear_of_spots {
                self.spots.push((p, radius));
                return Some(p);
            }
        }
        None
    }

    /// A small course for the tinywhoop near the start: a loop of little
    /// gates round a concrete pad, with crates to weave through, a table to
    /// fly under and flags round the edge.
    /// Returns whether it found room.
    fn whoop_park(&mut self, line: &RaceLine) -> bool {
        let start = line.at(0.0);
        let Some(p) = self
            .find_ground(line, WHOOP_PARK_RADIUS, start.x, start.y, 60.0)
            .or_else(|| self.find_ground(line, WHOOP_PARK_RADIUS, 0.0, 0.0, MAP_HALF))
        else {
            return false;
        };
        let park = Frame::new(p.x, p.y, self.rng.random_range(0.0..360.0));
        let half = WHOOP_PARK_HALF;
        self.floor(&park, half, half, RUBBER);
        self.fence(&park, half - 0.5, half - 0.5, 0.9);

        // The play things stand in a ring of twelve spots round the middle,
        // every kind once and one of them twice, with a loop of gates
        // through the middle itself.
        let mut things: Vec<usize> = (0..11).collect();
        things.push(self.rng.random_range(0..11));
        self.rng.shuffle(&mut things);
        let (a, b) = (4.5f32, 13.0f32);
        let slots = [(-b, -b), (-a, -b), (a, -b), (b, -b), (b, -a), (b, a), (b, b), (a, b), (-a, b), (-b, b), (-b, a), (-b, -a)];
        for (&thing, (x, z)) in things.iter().zip(slots) {
            // Each faces the middle, give or take.
            let yaw = park.yaw_deg - x.atan2(z).to_degrees() + self.rng.random_range(-15.0..15.0);
            let at = park.point(x, 0.0, z);
            let f = Frame::new(at.x, at.z, yaw);
            match thing {
                0 => self.swings(&f),
                1 => self.slide(&f),
                2 => self.climbing_frame(&f),
                3 => self.playhouse(&f),
                4 => self.crawl_tube(&f),
                5 => self.seesaw(&f),
                6 => self.roundabout(&f),
                7 => self.sandpit(&f),
                8 => self.monkey_bars(&f),
                9 => self.picnic_table(&f),
                _ => self.tyre_tunnel(&f),
            }
        }
        self.gate_loop(&park);

        // Benches along the fence facing in, and trees outside it.
        for (k, (x, z)) in [(0.0f32, -1.0f32), (1.0, 0.0), (0.0, 1.0), (-1.0, 0.0)].into_iter().enumerate() {
            let c = park.point(x * (half - 1.7), 0.0, z * (half - 1.7));
            let yaw = park.yaw_deg - k as f32 * 90.0;
            self.bench(&Frame::new(c.x, c.z, yaw));
            let t = park.point(x * (half + 2.5) + z * 6.0, 0.0, z * (half + 2.5) - x * 6.0);
            self.tree(t.x, t.z);
        }
        true
    }

    /// A fence of posts and two rails round a rectangle of half sizes
    /// `hx` by `hz`.
    fn fence(&mut self, f: &Frame, hx: f32, hz: f32, height: f32) {
        let (post, rail) = (0.08, 0.04);
        let mut posts = Vec::new();
        for (h, along_x) in [(hx, true), (hz, false)] {
            let count = (2.0 * h / 2.5).round() as i32;
            let step = 2.0 * h / count as f32;
            for i in 0..count {
                let u = -h + i as f32 * step;
                if along_x {
                    posts.extend([(u, -hz), (-u, hz)]);
                } else {
                    posts.extend([(hx, u), (-hx, -u)]);
                }
            }
        }
        for (x, z) in posts {
            self.solid(f, [x - post / 2.0, 0.0, z - post / 2.0], [x + post / 2.0, height, z + post / 2.0], STEEL);
        }
        // The rails run through the posts. The ones across stop short of
        // the ones along, so no two meet face to face.
        for y in [height * 0.45, height - 0.1] {
            for z in [-hz, hz] {
                self.solid(f, [-hx, y - rail / 2.0, z - rail / 2.0], [hx, y + rail / 2.0, z + rail / 2.0], STEEL);
            }
            for x in [-hx, hx] {
                let inside = hz - rail / 2.0 - 0.001;
                self.solid(f, [x - rail / 2.0, y - rail / 2.0, -inside], [x + rail / 2.0, y + rail / 2.0, inside], STEEL);
            }
        }
    }

    /// A swing frame: a bar on two A shaped legs with seats on chains.
    fn swings(&mut self, f: &Frame) {
        let (hw, top, spread) = (2.2, 2.3, 0.9);
        let color = self.palette[self.rng.random_range(0..3)];
        let bar = 0.08;
        self.solid(f, [-hw - 0.1, top - bar, -bar / 2.0], [hw + 0.1, top, bar / 2.0], color);
        for x in [-hw, hw] {
            for z in [-spread, spread] {
                self.strut(f, [x, 0.0, z], [x, top - bar / 2.0, 0.0], bar, color);
            }
        }
        // Two or three seats, the gaps between them to fly through.
        let seats: &[f32] = if self.rng.random_bool(0.5) { &[-1.0, 1.0] } else { &[-1.4, 0.0, 1.4] };
        for &x in seats {
            let seat = self.rng.random_range(0.4..0.6);
            for cx in [x - 0.22, x + 0.22] {
                self.solid(f, [cx - 0.015, seat, -0.015], [cx + 0.015, top - bar, 0.015], STEEL);
            }
            self.solid(f, [x - 0.27, seat - 0.05, -0.12], [x + 0.27, seat, 0.12], DARK_CONCRETE);
        }
    }

    /// A deck on four posts with a roof, a ladder up one side and a slide
    /// down the other.
    fn slide(&mut self, f: &Frame) {
        let (h, deck, roof) = (0.6, 1.5, 2.6);
        let color = self.palette[self.rng.random_range(0..3)];
        for (x, z) in [(-h, -h), (h, -h), (-h, h), (h, h)] {
            self.solid(f, [x - 0.05, 0.0, z - 0.05], [x + 0.05, roof, z + 0.05], STEEL);
        }
        self.solid(f, [-h + 0.05, deck - 0.06, -h + 0.05], [h - 0.05, deck, h - 0.05], BARK);
        self.solid(f, [-h - 0.15, roof, -h - 0.15], [h + 0.15, roof + 0.1, h + 0.15], color);
        // The ladder leans on the back.
        let (foot, rail) = (h + 0.9, 0.35);
        for x in [-rail, rail] {
            self.strut(f, [x, 0.0, -foot], [x, deck, -h + 0.03], 0.05, STEEL);
        }
        for k in 1..5 {
            let t = k as f32 / 5.0;
            let (y, z) = (deck * t, -foot + (foot - h + 0.03) * t);
            self.solid(f, [-rail + 0.025, y - 0.02, z - 0.02], [rail - 0.025, y + 0.02, z + 0.02], STEEL);
        }
        // The slide: a chute with low sides from the front of the deck down
        // to the ground.
        let (end, w, th) = (h + 2.8, 0.3, 0.04);
        let (rise, run) = (deck - 0.03, end - h + 0.05);
        let slope = (rise / run).atan();
        let len = rise.hypot(run);
        let turn = UnitQuaternion::from_axis_angle(&Vector3::x_axis(), slope);
        let mid_z = (h - 0.05 + end) / 2.0;
        let lift = th / 2.0 * slope.cos() + 0.002;
        self.turned(f, [0.0, rise / 2.0 + lift, mid_z], [2.0 * w, th, len], turn, color);
        for x in [-w, w] {
            self.turned(f, [x, rise / 2.0 + 0.1 + lift, mid_z], [0.03, 0.2, len], turn, color);
        }
    }

    /// A grid of bars in cubes a metre across, two high.
    fn climbing_frame(&mut self, f: &Frame) {
        let (nx, nz, cell, levels) = (4, 3, 1.0, 2);
        let color = self.palette[self.rng.random_range(0..3)];
        let (x0, z0) = (-(nx as f32) * cell / 2.0, -(nz as f32) * cell / 2.0);
        let top = levels as f32 * cell;
        let (post, bar) = (0.07, 0.045);
        for i in 0..=nx {
            for k in 0..=nz {
                let (x, z) = (x0 + i as f32 * cell, z0 + k as f32 * cell);
                self.solid(f, [x - post / 2.0, 0.0, z - post / 2.0], [x + post / 2.0, top + post / 2.0, z + post / 2.0], STEEL);
            }
        }
        for level in 1..=levels {
            let y = level as f32 * cell;
            for k in 0..=nz {
                let z = z0 + k as f32 * cell;
                self.solid(f, [x0, y - bar / 2.0, z - bar / 2.0], [-x0, y + bar / 2.0, z + bar / 2.0], color);
            }
            // The bars across sit a little lower, so they cross the others
            // inside the posts instead of in the same plane.
            for i in 0..=nx {
                let x = x0 + i as f32 * cell;
                let y = y - 0.005;
                self.solid(f, [x - bar / 2.0, y - bar / 2.0, z0], [x + bar / 2.0, y + bar / 2.0, -z0], color);
            }
        }
    }

    /// A little house with a door, windows and a pitched roof.
    fn playhouse(&mut self, f: &Frame) {
        let (hw, hd, wall_h, t) = (1.3, 1.1, 1.7, 0.08);
        let color = self.palette[self.rng.random_range(0..3)];
        let window = |u: f32| [u - 0.3, u + 0.3, 0.8, 1.3];
        // Front and back run the full width, the sides fit between them.
        self.wall(f, true, (hd - t, hd), (-hw, hw), (0.0, wall_h), &[[-0.35, 0.35, 0.0, 1.35]], MAST_WHITE);
        self.wall(f, true, (-hd, -hd + t), (-hw, hw), (0.0, wall_h), &[window(0.0)], MAST_WHITE);
        for x in [-hw, hw - t] {
            self.wall(f, false, (x, x + t), (-hd + t, hd - t), (0.0, wall_h), &[window(0.0)], MAST_WHITE);
        }
        // Two roof slabs resting on the outer top edges of the side walls,
        // meeting over the middle.
        let pitch: f32 = 35f32.to_radians();
        let (th, over) = (0.06, 0.25);
        let run = hw + over;
        let len = run / pitch.cos();
        for side in [-1.0f32, 1.0] {
            // The underside passes through (side * hw, wall_h) with the slope
            // of the roof; the slab sits on it.
            let under_mid_x = side * (run / 2.0);
            let under_mid_y = wall_h + (hw - run / 2.0) * pitch.tan();
            let normal = Vector3::new(side * pitch.sin(), pitch.cos(), 0.0);
            let mid = Vector3::new(under_mid_x, under_mid_y, 0.0) + normal * (th / 2.0 - 0.003);
            let turn = UnitQuaternion::from_axis_angle(&Vector3::z_axis(), -side * pitch);
            self.turned(f, [mid.x, mid.y, mid.z], [len, th, 2.0 * (hd + over)], turn, color);
        }
    }

    /// A short tube lying on the ground, a squeeze for a whoop.
    fn crawl_tube(&mut self, f: &Frame) {
        let (radius, wall) = (0.42, 0.05);
        let color = self.palette[self.rng.random_range(0..3)];
        let length = self.rng.random_range(2.5..4.0);
        // On top of the rubber, or its floor would be in the same plane.
        self.pipe(f, [0.0, PAD_HEIGHT + radius + wall, 0.0], radius, wall, length, color);
    }

    /// A plank on a pivot, one end down.
    fn seesaw(&mut self, f: &Frame) {
        let (half, pivot, th) = (1.8, 0.45, 0.06);
        let color = self.palette[self.rng.random_range(0..3)];
        self.solid(f, [-0.15, 0.0, -0.2], [0.15, pivot, 0.2], STEEL);
        // Tilted until the low end's bottom edge just clears the ground.
        let mut tilt: f32 = 0.0;
        for _ in 0..4 {
            tilt = ((pivot + th / 2.0 - th / 2.0 * tilt.cos() - 0.003) / half).asin();
        }
        let tilt = if self.rng.random_bool(0.5) { tilt } else { -tilt };
        let center = pivot + th / 2.0 / tilt.cos();
        let turn = UnitQuaternion::from_axis_angle(&Vector3::z_axis(), tilt);
        self.turned(f, [0.0, center, 0.0], [2.0 * half, th, 0.3], turn, color);
        // Handles near each end, standing in the plank.
        for x in [-half + 0.35, half - 0.35] {
            let y = center + x * tilt.tan();
            self.solid(f, [x - 0.02, y, -0.12], [x + 0.02, y + 0.35, -0.08], STEEL);
            self.solid(f, [x - 0.02, y, 0.08], [x + 0.02, y + 0.35, 0.12], STEEL);
        }
    }

    /// A low turning platform with a cross of bars to hold on to.
    fn roundabout(&mut self, f: &Frame) {
        let color = self.palette[self.rng.random_range(0..3)];
        // The bars stand in the platform rather than on its top, and the
        // cross bar sits inside the other, so no two faces meet flat.
        self.post(f, [0.0, 0.0, 0.0], 1.3, 0.18, color);
        self.solid(f, [-0.05, 0.1, -0.05], [0.05, 0.95, 0.05], STEEL);
        self.solid(f, [-1.1, 0.85, -0.03], [1.1, 0.91, 0.03], STEEL);
        self.solid(f, [-0.03, 0.86, -1.1], [0.03, 0.9, 1.1], STEEL);
        for (x, z, top) in [(-1.05, 0.0, 0.85), (1.05, 0.0, 0.85), (0.0, -1.05, 0.86), (0.0, 1.05, 0.86)] {
            self.solid(f, [x - 0.025, 0.1, z - 0.025], [x + 0.025, top, z + 0.025], STEEL);
        }
    }

    /// A box of sand in a wooden frame, with a bucket and a castle in it.
    fn sandpit(&mut self, f: &Frame) {
        let (h, board, rim) = (1.6, 0.12, 0.25);
        self.wall(f, true, (h - board, h), (-h, h), (0.0, rim), &[], BARK);
        self.wall(f, true, (-h, -h + board), (-h, h), (0.0, rim), &[], BARK);
        for x in [-h, h - board] {
            self.wall(f, false, (x, x + board), (-h + board, h - board), (0.0, rim), &[], BARK);
        }
        let inner = h - board;
        self.solid(f, [-inner, 0.0, -inner], [inner, 0.15, inner], SAND);
        self.solid(f, [-0.5, 0.15, -0.3], [0.1, 0.45, 0.3], SAND);
        self.solid(f, [-0.35, 0.45, -0.15], [-0.05, 0.65, 0.15], SAND);
        let color = self.palette[self.rng.random_range(0..3)];
        self.solid(f, [0.6, 0.15, 0.4], [0.8, 0.35, 0.6], color);
    }

    /// A ladder of bars overhead on two frames, to swing along or fly
    /// between the rungs.
    fn monkey_bars(&mut self, f: &Frame) {
        let (half, top, w, spread) = (2.0, 2.0, 0.3, 0.6f32);
        let color = self.palette[self.rng.random_range(0..3)];
        for z in [-half, half] {
            for x in [-w, w] {
                self.strut(f, [x, 0.0, z + spread.copysign(z)], [x, top, z], 0.06, STEEL);
                self.strut(f, [x, 0.0, z - spread.copysign(z)], [x, top, z], 0.06, STEEL);
            }
        }
        for x in [-w, w] {
            self.solid(f, [x - 0.03, top - 0.03, -half - 0.1], [x + 0.03, top + 0.03, half + 0.1], color);
        }
        let rungs = 8;
        for k in 0..=rungs {
            let z = -half + 2.0 * half * k as f32 / rungs as f32;
            self.solid(f, [-w + 0.03, top - 0.02, z - 0.02], [w - 0.03, top + 0.02, z + 0.02], color);
        }
    }

    /// A picnic table with its benches, all in one to fly under.
    fn picnic_table(&mut self, f: &Frame) {
        let (hx, top) = (1.0, 0.75);
        for x in [-hx + 0.15, hx - 0.15] {
            // Two crossed legs at each end, and a bar for the benches.
            self.strut(f, [x, 0.0, -0.55], [x, top - 0.05, 0.0], 0.07, BARK);
            self.strut(f, [x, 0.0, 0.55], [x, top - 0.05, 0.0], 0.07, BARK);
            self.solid(f, [x - 0.035, 0.38, -0.75], [x + 0.035, 0.43, 0.75], BARK);
        }
        self.solid(f, [-hx, top - 0.05, -0.4], [hx, top, 0.4], BARK);
        for z in [-0.6, 0.6] {
            self.solid(f, [-hx, 0.43, z - 0.13], [hx, 0.47, z + 0.13], BARK);
        }
    }

    /// Old tyres standing in a row to fly through one after another.
    fn tyre_tunnel(&mut self, f: &Frame) {
        let count = self.rng.random_range(4..=6);
        let (radius, wall, width, gap) = (0.32, 0.12, 0.25, 0.55);
        let tyre = Color::new(40, 40, 45);
        for k in 0..count {
            let z = (k as f32 - (count - 1) as f32 / 2.0) * gap;
            self.pipe(f, [0.0, PAD_HEIGHT + radius + wall, z], radius, wall, width, tyre);
        }
    }

    /// A bench with a back.
    fn bench(&mut self, f: &Frame) {
        for x in [-0.8, 0.8] {
            self.solid(f, [x - 0.04, 0.0, -0.2], [x + 0.04, 0.42, 0.2], STEEL);
            self.solid(f, [x - 0.04, 0.42, 0.14], [x + 0.04, 0.85, 0.2], STEEL);
        }
        self.solid(f, [-1.0, 0.42, -0.22], [1.0, 0.47, 0.14], BARK);
        self.solid(f, [-1.0, 0.6, 0.2], [1.0, 0.8, 0.25], BARK);
    }

    /// A loop of small gates and hoops round the middle of the park, with
    /// crates in the middle.
    fn gate_loop(&mut self, park: &Frame) {
        let count = 8;
        let ring = 5.5;
        for i in 0..count {
            let angle = i as f32 / count as f32 * std::f32::consts::TAU;
            let at = park.point(angle.cos() * ring, 0.0, angle.sin() * ring);
            let f = Frame::new(at.x, at.z, park.yaw_deg - angle.to_degrees());
            let color = self.palette[i % 3];
            match self.rng.random_range(0..5) {
                0 => self.small_gate(&f, 0.0, 0.0, 1, color),
                1 => {
                    let y = self.rng.random_range(0.4..1.2);
                    self.small_gate(&f, y, 0.0, 1, color);
                }
                2 => self.small_gate(&f, 0.0, 0.0, 2, color),
                3 => {
                    // A short tunnel: three gates under a roof.
                    for z in [-0.5, 0.0, 0.5] {
                        self.small_gate(&f, 0.0, z, 1, color);
                    }
                    let (hw, top) = (WHOOP_GATE_W / 2.0 + WHOOP_BAR / 2.0, WHOOP_GATE_H + WHOOP_BAR);
                    self.solid(&f, [-hw, top, -0.5 - WHOOP_BAR / 2.0], [hw, top + 0.04, 0.5 + WHOOP_BAR / 2.0], STEEL);
                }
                _ => {
                    // A hoop on a stand.
                    let (r, wall) = (0.4, 0.04);
                    let stand = self.rng.random_range(0.2..0.8);
                    self.solid(&f, [-0.025, 0.0, -0.025], [0.025, stand + 0.01, 0.025], STEEL);
                    self.pipe(&f, [0.0, stand + r + wall, 0.0], r, wall, 0.05, color);
                }
            }
        }

        // Crates in the middle, one to three high.
        let mut placed: Vec<(f32, f32)> = Vec::new();
        for _ in 0..20 {
            let (x, z) = (self.rng.random_range(-3.0..3.0), self.rng.random_range(-3.0..3.0));
            if x * x + z * z > 3.0 * 3.0 || placed.iter().any(|&(px, pz)| (px - x).hypot(pz - z) < 1.4) {
                continue;
            }
            placed.push((x, z));
            let color = CONTAINERS[self.rng.random_range(0..CONTAINERS.len())];
            for k in 0..self.rng.random_range(1..=3) {
                let y = k as f32 * 0.5;
                self.solid(park, [x - 0.25, y, z - 0.25], [x + 0.25, y + 0.5, z + 0.25], color);
            }
        }
    }

    /// A whoop sized gate at (0, y, z) in `f`, its posts down to the ground,
    /// with `openings` stacked one on another.
    fn small_gate(&mut self, f: &Frame, y: f32, z: f32, openings: usize, color: Color) {
        let (hw, b) = (WHOOP_GATE_W / 2.0, WHOOP_BAR / 2.0);
        let pitch = WHOOP_GATE_H + WHOOP_BAR;
        let top = y + openings as f32 * pitch - WHOOP_BAR;
        for x in [-hw, hw] {
            self.solid(f, [x - b, 0.0, z - b], [x + b, top + WHOOP_BAR, z + b], color);
        }
        for k in 1..=openings {
            let bar = y + k as f32 * pitch - WHOOP_BAR;
            self.solid(f, [-hw + b, bar, z - b], [hw - b, bar + WHOOP_BAR, z + b], color);
        }
        if y > 0.0 {
            self.solid(f, [-hw + b, y - WHOOP_BAR, z - b], [hw - b, y, z + b], color);
        }
    }

    /// Something tall in the middle to steer by.
    fn landmark(&mut self, line: &RaceLine) {
        let radius = 6.5;
        let Some(p) = self.find_ground(line, radius, 0.0, 0.0, 15.0) else { return };
        let f = Frame::new(p.x, p.y, self.rng.random_range(0.0..90.0));
        if self.rng.random_bool(0.5) {
            // Radio mast in red and white bands with two service platforms.
            self.solid(&f, [-1.5, 0.0, -1.5], [1.5, 1.0, 1.5], DARK_CONCRETE);
            for k in 0..6 {
                let color = if k % 2 == 0 { MAST_RED } else { MAST_WHITE };
                self.post(&f, [0.0, 1.0 + k as f32 * 5.0, 0.0], 0.35, 5.0, color);
            }
            // Halfway up a band, clear of where two bands meet.
            for y in [8.5, 18.5] {
                self.solid(&f, [-1.2, y, -1.2], [1.2, y + 0.25, 1.2], STEEL);
            }
        } else {
            // Water tower: fly between the legs.
            let leg_top = 14.0;
            for (x, z) in [(-3.0, -3.0), (3.0, -3.0), (-3.0, 3.0), (3.0, 3.0)] {
                self.post(&f, [x, 0.0, z], 0.3, leg_top, STEEL);
            }
            for z in [-3.0, 3.0] {
                self.solid(&f, [-3.0, 6.8, z - 0.15], [3.0, 7.1, z + 0.15], STEEL);
            }
            for x in [-3.0, 3.0] {
                self.solid(&f, [x - 0.15, 6.8, -2.85], [x + 0.15, 7.1, 2.85], STEEL);
            }
            self.solid(&f, [-4.2, leg_top - 0.3, -4.2], [4.2, leg_top, 4.2], DARK_CONCRETE);
            self.post(&f, [0.0, leg_top, 0.0], 4.0, 5.0, self.palette[1]);
            self.meshes.push(primitives::cone(f.point(0.0, leg_top + 5.0, 0.0), 4.3, 2.5, STEEL));
        }
    }

    /// Returns the ones that found room.
    fn freestyle_spots(&mut self, line: &RaceLine) -> Vec<Spot> {
        // The big ones first, while there's room for them.
        let mut kinds = vec![Spot::Garage, Spot::Site, Spot::Warehouse];
        self.rng.shuffle(&mut kinds);
        let mut rest = vec![
            Spot::Bando,
            Spot::Containers,
            Spot::Towers,
            Spot::Arches,
            Spot::Poles,
            Spot::Scaffold,
            Spot::Table,
            Spot::Ramps,
            Spot::Grove,
        ];
        rest.extend([Spot::Office, Spot::Office, Spot::PipeYard]);
        self.rng.shuffle(&mut rest);
        kinds.extend(rest);
        let extra = [
            Spot::Bando,
            Spot::Containers,
            Spot::Grove,
            Spot::Grove,
            Spot::Poles,
            Spot::Towers,
            Spot::Office,
            Spot::Office,
            Spot::PipeYard,
            Spot::Scaffold,
            Spot::Table,
            Spot::Ramps,
            Spot::Arches,
        ];
        for _ in 0..30 {
            kinds.push(extra[self.rng.random_range(0..extra.len())]);
        }
        let mut placed = Vec::new();
        for kind in kinds {
            if let Some(p) = self.find_ground(line, kind.radius(), 0.0, 0.0, MAP_HALF) {
                let f = Frame::new(p.x, p.y, self.rng.random_range(0.0..360.0));
                self.spot(&f, kind);
                placed.push(kind);
            }
        }
        placed
    }

    fn spot(&mut self, f: &Frame, kind: Spot) {
        match kind {
            Spot::Bando => self.bando(f),
            Spot::Containers => self.containers(f),
            Spot::Office => self.office(f),
            Spot::Garage => self.garage(f),
            Spot::Site => self.site(f),
            Spot::Warehouse => self.warehouse(f),
            Spot::PipeYard => {
                // A few big pipes side by side on the ground.
                let count = self.rng.random_range(2..=3);
                let radii: Vec<f32> = (0..count).map(|_| self.rng.random_range(1.6..2.4)).collect();
                let gap = 2.5;
                let width: f32 = radii.iter().map(|r| 2.0 * (r + PIPE_WALL)).sum::<f32>() + gap * (count - 1) as f32;
                let mut x = -width / 2.0;
                for r in radii {
                    let outer = r + PIPE_WALL;
                    let length = self.rng.random_range(10.0..16.0);
                    let color = self.palette[self.rng.random_range(0..3)];
                    self.pipe(f, [x + outer, outer, 0.0], r, PIPE_WALL, length, color);
                    x += 2.0 * outer + gap;
                }
            }
            Spot::Towers => {
                // Twin towers with a bridge between them near the top.
                let top = self.rng.random_range(10.0..16.0);
                let gap = self.rng.random_range(4.0..7.0);
                let color = self.palette[self.rng.random_range(0..3)];
                let x = gap / 2.0 + 1.5;
                for side in [-x, x] {
                    self.solid(f, [side - 1.5, 0.0, -1.5], [side + 1.5, top, 1.5], DARK_CONCRETE);
                }
                self.solid(f, [-x, top - 2.2, -1.2], [x, top - 1.2, 1.2], color);
            }
            Spot::Arches => {
                let count = self.rng.random_range(2..=4);
                for k in 0..count {
                    let x = (k as f32 - (count - 1) as f32 / 2.0) * 6.0;
                    let top = self.rng.random_range(6.0..10.0);
                    let color = self.palette[k % 3];
                    for z in [-2.5, 2.5] {
                        self.post(f, [x, 0.0, z], 0.35, top - 0.3, color);
                    }
                    self.solid(f, [x - 0.4, top - 0.8, -2.9], [x + 0.4, top, 2.9], STEEL);
                }
            }
            Spot::Poles => {
                let mut placed: Vec<(f32, f32)> = Vec::new();
                for _ in 0..40 {
                    let (x, z) = (self.rng.random_range(-7.5..7.5), self.rng.random_range(-7.5..7.5));
                    if x * x + z * z > 7.5 * 7.5 || placed.iter().any(|&(px, pz)| (px - x).hypot(pz - z) < 3.2) {
                        continue;
                    }
                    placed.push((x, z));
                    let height = self.rng.random_range(4.0..12.0);
                    let radius = self.rng.random_range(0.25..0.45);
                    let color = self.palette[self.rng.random_range(0..3)];
                    self.post(f, [x, 0.0, z], radius, height, color);
                }
            }
            Spot::Scaffold => {
                // An open frame tower to dive down through.
                let rings = self.rng.random_range(3..=4);
                let top = rings as f32 * 4.0;
                self.pad(f, 3.0, 3.0);
                for (x, z) in [(-2.0, -2.0), (2.0, -2.0), (-2.0, 2.0), (2.0, 2.0)] {
                    self.post(f, [x, 0.0, z], 0.15, top, STEEL);
                }
                for k in 1..=rings {
                    let y = k as f32 * 4.0;
                    let color = if k == rings { self.palette[0] } else { STEEL };
                    for z in [-2.0, 2.0] {
                        self.solid(f, [-2.15, y - 0.3, z - 0.12], [2.15, y, z + 0.12], color);
                    }
                    for x in [-2.0, 2.0] {
                        self.solid(f, [x - 0.12, y - 0.3, -1.88], [x + 0.12, y, 1.88], color);
                    }
                }
            }
            Spot::Table => {
                // A slab on four legs to fly under.
                let half_x = self.rng.random_range(3.0..4.0);
                let half_z = self.rng.random_range(2.0..3.0);
                let top = self.rng.random_range(3.0..5.0);
                for (sx, sz) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                    let (x, z) = (sx * (half_x - 0.3), sz * (half_z - 0.3));
                    self.solid(f, [x - 0.15, 0.0, z - 0.15], [x + 0.15, top - 0.3, z + 0.15], CONCRETE);
                }
                let color = self.palette[self.rng.random_range(0..3)];
                self.solid(f, [-half_x, top - 0.3, -half_z], [half_x, top, half_z], color);
            }
            Spot::Ramps => {
                // Two kickers facing each other across a gap.
                let color = self.palette[self.rng.random_range(0..3)];
                for side in [-1.0f32, 1.0] {
                    let base = f.point(0.0, 0.0, side * 5.5);
                    let yaw = f.yaw_deg + if side < 0.0 { 180.0 } else { 0.0 };
                    self.meshes.push(primitives::ramp(base, yaw, 5.0, 7.0, 3.0, color));
                }
            }
            Spot::Grove => {
                let mut placed: Vec<(f32, f32)> = Vec::new();
                for _ in 0..30 {
                    let (x, z) = (self.rng.random_range(-7.0..7.0), self.rng.random_range(-7.0..7.0));
                    if x * x + z * z > 7.0 * 7.0 || placed.iter().any(|&(px, pz)| (px - x).hypot(pz - z) < 3.5) {
                        continue;
                    }
                    placed.push((x, z));
                    let p = f.point(x, 0.0, z);
                    self.tree(p.x, p.z);
                }
            }
        }
    }

    /// A gutted concrete building: big door, windows on every side, a hole in
    /// the floor between storeys and only half a roof.
    fn bando(&mut self, f: &Frame) {
        let (hx, hz, t, storey) = (6.0, 4.0, 0.3, 3.5);
        let floors = self.rng.random_range(1..=2);
        let top = floors as f32 * storey;
        self.pad(f, hx + 1.0, hz + 1.0);

        for floor in 0..floors {
            let y0 = floor as f32 * storey;
            let y1 = y0 + storey;
            let window = |u: f32, half: f32| [u - half, u + half, y0 + 1.0, y0 + 2.6];
            // The long sides run the full length and the short sides fit
            // between them, so the corners don't overlap.
            let front: Vec<[f32; 4]> = if floor == 0 {
                vec![[-1.7, 1.7, y0, y0 + 2.8], window(-4.2, 1.0), window(4.2, 1.0)]
            } else {
                vec![window(-3.0, 1.2), window(3.0, 1.2)]
            };
            self.wall(f, true, (hz - t, hz), (-hx, hx), (y0, y1), &front, CONCRETE);
            self.wall(f, true, (-hz, -hz + t), (-hx, hx), (y0, y1), &[window(-2.5, 1.2), window(2.5, 1.2)], CONCRETE);
            for x in [-hx, hx - t] {
                self.wall(f, false, (x, x + t), (-hz + t, hz - t), (y0, y1), &[window(0.0, 1.2)], CONCRETE);
            }
            // Slabs fill the inside of the walls, see `building`.
            let (sx, sz) = (hx - t, hz - t);
            if floor + 1 < floors {
                let (y, hole) = (y1, self.rng.random_range(-3.5..1.0));
                let (h0, h1) = (hole, hole + 2.4);
                self.solid(f, [-sx, y - 0.25, -sz], [h0, y, sz], DARK_CONCRETE);
                self.solid(f, [h1, y - 0.25, -sz], [sx, y, sz], DARK_CONCRETE);
                self.solid(f, [h0, y - 0.25, -sz], [h1, y, -1.2], DARK_CONCRETE);
                self.solid(f, [h0, y - 0.25, 1.2], [h1, y, sz], DARK_CONCRETE);
            }
        }
        self.solid(f, [-hx + t, top - 0.25, -hz + t], [0.0, top, hz - t], DARK_CONCRETE);
    }

    /// An office block with windows all round on every floor, a hole in each
    /// floor to drop through and a box of machinery on the roof.
    fn office(&mut self, f: &Frame) {
        let (hx, hz, t, storey) = (7.0, 5.0, 0.3, 3.5);
        let floors = self.rng.random_range(4..=7);
        let top = floors as f32 * storey;
        self.pad(f, hx + 1.0, hz + 1.0);
        for floor in 0..floors {
            let y0 = floor as f32 * storey;
            let y1 = y0 + storey;
            let window = |u: f32| [u - 1.0, u + 1.0, y0 + 0.9, y0 + 2.7];
            let front = if floor == 0 {
                vec![window(-4.5), [-1.5, 1.5, y0, y0 + 2.8], window(4.5)]
            } else {
                vec![window(-4.5), window(-1.5), window(1.5), window(4.5)]
            };
            self.wall(f, true, (hz - t, hz), (-hx, hx), (y0, y1), &front, CONCRETE);
            self.wall(
                f,
                true,
                (-hz, -hz + t),
                (-hx, hx),
                (y0, y1),
                &[window(-4.5), window(-1.5), window(1.5), window(4.5)],
                CONCRETE,
            );
            for x in [-hx, hx - t] {
                self.wall(f, false, (x, x + t), (-hz + t, hz - t), (y0, y1), &[window(-2.2), window(2.2)], CONCRETE);
            }
            let (sx, sz) = (hx - t, hz - t);
            if floor + 1 < floors {
                let (y, hole) = (y1, self.rng.random_range(-5.0..2.5));
                let (h0, h1) = (hole, hole + 2.5);
                self.solid(f, [-sx, y - 0.25, -sz], [h0, y, sz], DARK_CONCRETE);
                self.solid(f, [h1, y - 0.25, -sz], [sx, y, sz], DARK_CONCRETE);
                self.solid(f, [h0, y - 0.25, -sz], [h1, y, -1.25], DARK_CONCRETE);
                self.solid(f, [h0, y - 0.25, 1.25], [h1, y, sz], DARK_CONCRETE);
            } else {
                self.solid(f, [-sx, y1 - 0.25, -sz], [sx, y1, sz], DARK_CONCRETE);
            }
        }
        let color = self.palette[self.rng.random_range(0..3)];
        self.solid(f, [-2.0, top, -1.5], [2.0, top + 1.5, 1.5], color);
    }

    /// A parking garage: open decks on a grid of columns, a ramp up to
    /// each deck through a hole in it, low walls along the long sides, cars
    /// and a stair tower at one corner.
    fn garage(&mut self, f: &Frame) {
        let (hx, hz, slab, pitch) = (22.0, 13.0, 0.3, 3.2);
        let decks = self.rng.random_range(4..=5);
        self.pad(f, hx + 1.0, hz + 1.0);
        let xs = [-21.6, -14.4, -7.2, 0.0, 7.2, 14.4, 21.6];
        let zs = [-12.6, -4.2, 4.2, 12.6];
        // The ramps run along x between the outer two rows of columns, on
        // alternate sides going up.
        let (ramp_x, lane) = (8.0, (7.8, 11.8));
        let lane_of = |k: usize| if k % 2 == 1 { (-lane.1, -lane.0) } else { lane };
        let cars = |b: &mut Self, y: f32, skip: Option<(f32, f32)>| {
            for x in [-18.0, -11.0, 11.0, 18.0] {
                for z in [-9.8, -2.3, 2.3, 9.8] {
                    if !b.rng.random_bool(0.35) {
                        continue;
                    }
                    if skip.is_some_and(|(z0, z1)| z > z0 && z < z1 && x > -ramp_x - 3.0 && x < ramp_x + 3.0) {
                        continue;
                    }
                    let color = CARS[b.rng.random_range(0..CARS.len())];
                    b.solid(f, [x - 0.9, y, z - 2.15], [x + 0.9, y + 0.75, z + 2.15], color);
                    b.solid(f, [x - 0.8, y + 0.75, z - 1.0], [x + 0.8, y + 1.35, z + 1.1], GLASS);
                }
            }
        };
        cars(self, 0.0, None);
        for k in 1..=decks {
            let (below, top) = ((k - 1) as f32 * pitch, k as f32 * pitch);
            for &x in &xs {
                for &z in &zs {
                    self.solid(f, [x - 0.3, below, z - 0.3], [x + 0.3, top - slab, z + 0.3], CONCRETE);
                }
            }
            // The deck, with a hole over the ramp coming up to it.
            let (z0, z1) = lane_of(k);
            self.solid(f, [-hx, top - slab, -hz], [-ramp_x, top, hz], DARK_CONCRETE);
            self.solid(f, [ramp_x, top - slab, -hz], [hx, top, hz], DARK_CONCRETE);
            self.solid(f, [-ramp_x, top - slab, -hz], [ramp_x, top, z0], DARK_CONCRETE);
            self.solid(f, [-ramp_x, top - slab, z1], [ramp_x, top, hz], DARK_CONCRETE);
            let zc = (z0 + z1) / 2.0;
            self.plank(f, [-ramp_x, below - 0.125, zc], [ramp_x, top - 0.125, zc], z1 - z0, 0.25, CONCRETE);
            for z in [-hz, hz - 0.2] {
                self.solid(f, [-hx, top, z], [hx, top + 1.0, z + 0.2], CONCRETE);
            }
            if k < decks {
                cars(self, top, Some(lane_of(k + 1)));
            }
        }
        let roof = decks as f32 * pitch;
        // Lamp posts on the roof.
        for x in [-14.4, 0.0, 14.4] {
            for z in [-4.2, 4.2] {
                self.post(f, [x, roof, z], 0.1, 4.0, STEEL);
                self.solid(f, [x - 0.5, roof + 4.0, z - 0.2], [x + 0.5, roof + 4.2, z + 0.2], STEEL);
            }
        }
        let color = self.palette[self.rng.random_range(0..3)];
        self.solid(f, [hx, 0.0, -hz], [hx + 4.0, roof + 3.0, -hz + 4.0], DARK_CONCRETE);
        self.solid(f, [hx + 0.1, roof + 3.0, -hz + 0.1], [hx + 3.9, roof + 3.6, -hz + 3.9], color);
    }

    /// A building site: a concrete frame going up with an open lift shaft
    /// and scaffolding, a tower crane over it all, site cabins, a digger and
    /// building materials, behind a fence.
    fn site(&mut self, f: &Frame) {
        let (hx, hz) = (22.0, 17.0);
        self.floor(f, hx, hz, Color::new(120, 105, 85));
        self.fence(f, hx - 0.5, hz - 0.5, 2.0);

        // The frame, its top storey only half built.
        let b = Frame::new(f.point(-9.0, 0.0, -3.0).x, f.point(-9.0, 0.0, -3.0).z, f.yaw_deg);
        let (bx, bz, storey, slab) = (10.0, 7.0, 3.2, 0.25);
        let floors = self.rng.random_range(5..=7);
        let (sx0, sx1, sz) = (0.5, 4.5, 2.0);
        for k in 1..=floors + 1 {
            let (below, top) = ((k - 1) as f32 * storey, k as f32 * storey);
            let last = k == floors + 1;
            for x in [-bx, -bx / 2.0, 0.0, bx / 2.0, bx] {
                if last && x > 0.0 {
                    continue;
                }
                for z in [-bz, 0.0, bz] {
                    let height = if last { 1.6 } else { top - slab - below };
                    self.solid(&b, [x - 0.25, below, z - 0.25], [x + 0.25, below + height, z + 0.25], CONCRETE);
                    if last {
                        for (rx, rz) in [(-0.15, -0.15), (0.15, -0.15), (-0.15, 0.15), (0.15, 0.15)] {
                            let (x, z) = (x + rx, z + rz);
                            self.solid(&b, [x - 0.02, below + 1.5, z - 0.02], [x + 0.02, below + 2.6, z + 0.02], REBAR);
                        }
                    }
                }
            }
            if last {
                break;
            }
            // Floors with a hole for the shaft.
            let (ex, ez) = (bx + 0.5, bz + 0.5);
            self.solid(&b, [-ex, top - slab, -ez], [sx0, top, ez], DARK_CONCRETE);
            self.solid(&b, [sx1, top - slab, -ez], [ex, top, ez], DARK_CONCRETE);
            self.solid(&b, [sx0, top - slab, -ez], [sx1, top, -sz], DARK_CONCRETE);
            self.solid(&b, [sx0, top - slab, sz], [sx1, top, ez], DARK_CONCRETE);
        }
        // The lift shaft: open at the top, with a doorway on every floor to
        // dive in from above and out the side.
        let shaft_top = floors as f32 * storey + 1.5;
        let (t, doors) = (0.25, (0..floors).map(|k| [-0.75, 0.75, k as f32 * storey, k as f32 * storey + 2.4]).collect::<Vec<_>>());
        self.wall(&b, true, (-sz, -sz + t), (sx0, sx1), (0.0, shaft_top), &[], CONCRETE);
        self.wall(&b, true, (sz - t, sz), (sx0, sx1), (0.0, shaft_top), &[], CONCRETE);
        self.wall(&b, false, (sx0, sx0 + t), (-sz + t, sz - t), (0.0, shaft_top), &doors, CONCRETE);
        self.wall(&b, false, (sx1 - t, sx1), (-sz + t, sz - t), (0.0, shaft_top), &[], CONCRETE);

        // Scaffolding along the front, boarded on every other lift, so
        // there are long runs to fly between the boards.
        let (z0, z1) = (bz + 1.5, bz + 2.5);
        let lifts = (floors as f32 * storey / 2.0) as usize;
        let scaffold_top = lifts as f32 * 2.0 + 1.0;
        for k in 0..=8 {
            let x = -bx + k as f32 * 2.5;
            for z in [z0, z1] {
                self.solid(&b, [x - 0.03, 0.0, z - 0.03], [x + 0.03, scaffold_top, z + 0.03], STEEL);
            }
        }
        for lift in 1..=lifts {
            let y = lift as f32 * 2.0;
            for z in [z0, z1] {
                self.solid(&b, [-bx - 0.3, y - 0.03, z - 0.025], [bx + 0.3, y + 0.03, z + 0.025], STEEL);
            }
            if lift % 2 == 0 {
                for k in 0..=8 {
                    let x = -bx + k as f32 * 2.5;
                    self.solid(&b, [x + 0.03, y + 0.03, z0 - 0.1], [x + 0.09, y + 0.09, z1 + 0.1], STEEL);
                }
                self.solid(&b, [-bx, y + 0.09, z0 + 0.06], [bx, y + 0.14, z1 - 0.06], TIMBER);
            }
        }

        // The crane, its jib out over the open side of the yard.
        let at = f.point(12.0, 0.0, -12.0);
        let c = Frame::new(at.x, at.z, f.yaw_deg - 90.0);
        let mast = self.rng.random_range(34.0..40.0f32).max(shaft_top + 12.0);
        self.crane(&c, mast);

        // Cabins, two side by side and one on top.
        for (x, y) in [(-17.0, 0.0), (-10.5, 0.0), (-13.75, 2.6)] {
            self.solid(f, [x - 3.05, y, 11.0], [x + 3.05, y + 2.6, 13.45], MAST_WHITE);
            for u in [-1.5, 1.5] {
                self.solid(f, [x + u - 0.6, y + 1.0, 10.97], [x + u + 0.6, y + 1.9, 11.03], GLASS);
            }
        }

        // A digger with its bucket on the ground.
        let d = f.point(1.0, 0.0, 11.0);
        let d = Frame::new(d.x, d.z, f.yaw_deg + self.rng.random_range(-40.0..40.0));
        for z in [-1.1, 1.1] {
            self.solid(&d, [-1.75, 0.0, z - 0.3], [1.75, 0.8, z + 0.3], DARK_CONCRETE);
        }
        self.solid(&d, [-1.4, 0.8, -1.3], [1.4, 2.0, 1.3], CRANE);
        self.solid(&d, [0.2, 2.0, -1.2], [1.2, 3.6, -0.2], GLASS);
        self.plank(&d, [1.0, 1.6, 0.4], [4.0, 4.6, 0.4], 0.5, 0.45, CRANE);
        self.plank(&d, [4.0, 4.6, 0.4], [5.6, 0.9, 0.4], 0.4, 0.35, CRANE);
        self.solid(&d, [5.2, 0.0, -0.2], [6.2, 1.0, 1.0], STEEL);

        // Materials: stacks of pallets, steel beams on bearers, a sand pile.
        for (x, z) in [(17.0, 2.0), (18.5, 5.0), (15.5, 6.5)] {
            let height = self.rng.random_range(1..=6) as f32 * 0.15;
            self.solid(f, [x - 0.6, 0.0, z - 0.5], [x + 0.6, height, z + 0.5], TIMBER);
        }
        for x in [8.0, 12.0] {
            self.solid(f, [x - 0.1, 0.0, 12.0], [x + 0.1, 0.15, 15.0], TIMBER);
        }
        for k in 0..3 {
            let z = 12.4 + k as f32 * 1.0;
            self.solid(f, [6.0, 0.15, z - 0.2], [14.0, 0.55, z + 0.2], REBAR);
        }
        let pile = f.point(4.0, 0.0, 15.0);
        self.meshes.push(primitives::cone(pile, 2.2, 1.6, SAND));
    }

    /// A tower crane on a lattice mast `mast` high, its jib along local +x.
    fn crane(&mut self, c: &Frame, mast: f32) {
        let (m, post, bar) = (1.0, 0.2, 0.1);
        self.solid(c, [-3.0, 0.0, -3.0], [3.0, 1.0, 3.0], DARK_CONCRETE);
        for (x, z) in [(-m, -m), (m, -m), (-m, m), (m, m)] {
            self.solid(c, [x - post / 2.0, 1.0, z - post / 2.0], [x + post / 2.0, mast, z + post / 2.0], CRANE);
        }
        let panels = ((mast - 1.0) / 3.0).floor() as i32;
        let panel = (mast - 1.0) / panels as f32;
        // Braces reach into what they join rather than just touching it,
        // so a long thin joint can't come apart in rounding.
        let inner = m - post / 4.0;
        for k in 1..=panels {
            let (y0, y1) = (1.0 + (k - 1) as f32 * panel, 1.0 + k as f32 * panel);
            let y = y1 - 0.1;
            for s in [-m, m] {
                self.solid(c, [-inner, y - 0.06, s - 0.06], [inner, y + 0.06, s + 0.06], CRANE);
                self.solid(c, [s - 0.06, y - 0.06, -inner], [s + 0.06, y + 0.06, inner], CRANE);
            }
            // One diagonal in each face, turning the other way each panel.
            let flip = if k % 2 == 0 { 1.0 } else { -1.0 };
            for s in [-m, m] {
                self.strut(c, [-m * flip, y0 + 0.1, s], [m * flip, y - 0.06, s], bar, CRANE);
                self.strut(c, [s, y0 + 0.1, -m * flip], [s, y - 0.06, m * flip], bar, CRANE);
            }
        }
        // The turntable, cab and the A frame over them.
        let deck = mast + 0.8;
        self.solid(c, [-1.4, mast, -1.4], [1.4, deck, 1.4], STEEL);
        self.solid(c, [0.3, deck, 1.4], [1.8, deck + 2.0, 2.8], GLASS);
        let apex = [0.0, deck + 6.0, 0.0];
        for (x, z) in [(-1.2, -1.2), (1.2, -1.2), (-1.2, 1.2), (1.2, 1.2)] {
            self.strut(c, [x, deck - 0.05, z], apex, 0.18, CRANE);
        }

        // The jib: two bottom chords and a top one, braced every 2.5 m.
        let jib = self.rng.random_range(24.0..28.0f32);
        let (jy, w, high) = (mast + 0.2, 0.7, 1.6);
        for z in [-w, w] {
            self.solid(c, [0.0, jy, z - 0.1], [jib, jy + 0.2, z + 0.1], CRANE);
        }
        self.solid(c, [0.0, jy + high, -0.1], [jib - 1.0, jy + high + 0.2, 0.1], CRANE);
        let bays = (jib / 2.5) as i32;
        for k in 0..bays {
            let x = 1.5 + k as f32 * 2.5;
            if x + 1.25 > jib - 1.0 {
                break;
            }
            self.solid(c, [x - 0.05, jy + 0.03, -w + 0.05], [x + 0.05, jy + 0.17, w - 0.05], CRANE);
            for z in [-w, w] {
                self.strut(c, [x, jy + 0.1, z], [x + 1.25, jy + high + 0.1, 0.0], 0.08, CRANE);
                self.strut(c, [x + 1.25, jy + high + 0.1, 0.0], [x + 2.5, jy + 0.1, z], 0.08, CRANE);
            }
        }
        // The counter jib with its weights.
        let back = 10.0;
        for z in [-w, w] {
            self.solid(c, [-back, jy, z - 0.1], [0.0, jy + 0.2, z + 0.1], CRANE);
        }
        self.solid(c, [-back + 0.2, jy + 0.2, -1.0], [-back + 2.2, jy + 2.6, 1.0], CONCRETE);
        // Ties from the top of the A frame.
        self.strut(c, apex, [jib * 0.6, jy + high + 0.1, 0.0], 0.08, STEEL);
        self.strut(c, apex, [-back + 1.0, jy + 0.1, 0.0], 0.08, STEEL);

        // The trolley, the hook on its cables and a load of beams.
        let out = self.rng.random_range(10.0..jib - 3.0);
        let hook = self.rng.random_range(4.0..10.0f32);
        self.solid(c, [out - 0.6, jy - 0.4, -0.8], [out + 0.6, jy, 0.8], STEEL);
        for z in [-0.15, 0.15] {
            self.solid(c, [out - 0.02, hook + 0.8, z - 0.02], [out + 0.02, jy - 0.4, z + 0.02], STEEL);
        }
        self.solid(c, [out - 0.25, hook, -0.4], [out + 0.25, hook + 0.8, 0.4], CRANE);
        self.strut(c, [out, hook + 0.05, 0.0], [out - 1.5, hook - 1.5, 0.0], 0.03, STEEL);
        self.strut(c, [out, hook + 0.05, 0.0], [out + 1.5, hook - 1.5, 0.0], 0.03, STEEL);
        self.solid(c, [out - 2.0, hook - 1.9, -0.3], [out + 2.0, hook - 1.5, 0.3], REBAR);
    }

    /// An old warehouse: a tall hall with big doors at the ends, a row of
    /// windows along each side, gaps in the roof, racks of pallets and a
    /// mezzanine inside, and a hollow chimney outside to dive.
    fn warehouse(&mut self, f: &Frame) {
        let (hx, hz, wall_h, t) = (18.0, 10.0, 8.0, 0.3);
        self.pad(f, hx + 1.0, hz + 1.0);
        let windows: Vec<[f32; 4]> = [-15.0, -9.0, -3.0, 3.0, 9.0, 15.0].iter().map(|&u| [u - 1.5, u + 1.5, 5.0, 6.8]).collect();
        let mut side = windows.clone();
        side.push([-6.5, -4.5, 0.0, 2.4]);
        self.wall(f, true, (hz - t, hz), (-hx, hx), (0.0, wall_h), &side, BRICK);
        self.wall(f, true, (-hz, -hz + t), (-hx, hx), (0.0, wall_h), &windows, BRICK);
        let door = [[-3.5, 3.5, 0.0, 5.5]];
        for x in [-hx, hx - t] {
            self.wall(f, false, (x, x + t), (-hz + t, hz - t), (0.0, wall_h), &door, BRICK);
        }

        // Trusses every 6 m, and the roof on them with some panels gone.
        let (ridge, inner) = (wall_h + 3.0, hz - t);
        let rafter = 0.3;
        let truss_x = [-17.4, -12.0, -6.0, 0.0, 6.0, 12.0, 17.4];
        for &x in &truss_x {
            self.solid(f, [x - 0.15, wall_h - 0.3, -inner], [x + 0.15, wall_h, inner], STEEL);
            self.solid(f, [x - 0.1, wall_h, -0.1], [x + 0.1, ridge, 0.1], STEEL);
            for z in [-hz, hz] {
                self.plank(f, [x, wall_h + rafter / 2.0, z * 0.985], [x, ridge + rafter / 2.0, 0.0], 0.3, rafter, STEEL);
            }
        }
        let slope = (ridge - wall_h) / hz;
        let lift = (rafter / 2.0 + 0.05 - 0.004) * (1.0 + slope * slope).sqrt();
        let mut gaps = 0;
        for pair in truss_x.windows(2) {
            let (x0, x1) = (pair[0], pair[1]);
            for z in [-hz, hz] {
                let last = x1 == hx - 0.6 && z > 0.0 && gaps == 0;
                if last || self.rng.random_bool(0.35) {
                    gaps += 1;
                    continue;
                }
                let xc = (x0 + x1) / 2.0;
                self.plank(f, [xc, wall_h + rafter / 2.0 + lift, z * 0.985], [xc, ridge + rafter / 2.0 + lift, 0.0], x1 - x0, 0.1, DARK_CONCRETE);
            }
        }

        // A mezzanine across one end.
        let (mx, my) = (10.0, 3.5);
        for z in [-6.0, 0.0, 6.0] {
            self.solid(f, [mx - 0.15, 0.0, z - 0.15], [mx + 0.15, my - 0.25, z + 0.15], STEEL);
        }
        self.solid(f, [mx - 0.15, my - 0.25, -inner], [hx - t, my, inner], CONCRETE);
        for z in [-inner + 0.5, 3.0] {
            self.solid(f, [mx - 0.1, my, z], [mx, my + 1.0, z + 5.5], STEEL);
        }

        // Two racks of pallets with aisles between, three levels high.
        for zc in [-4.0, 4.0] {
            let (x0, x1) = (-12.0, 6.0);
            let bays = 6;
            for k in 0..=bays {
                let x = x0 + (x1 - x0) * k as f32 / bays as f32;
                for z in [zc - 0.6, zc + 0.6] {
                    self.solid(f, [x - 0.05, 0.0, z - 0.05], [x + 0.05, 6.1, z + 0.05], CRANE);
                }
            }
            for level in [2.0, 4.0, 6.0] {
                for z in [zc - 0.6, zc + 0.6] {
                    // Ending inside the end uprights, not flush with them.
                    self.solid(f, [x0, level - 0.075, z - 0.04], [x1, level + 0.075, z + 0.04], MAST_RED);
                }
                for k in 0..bays {
                    if level < 6.0 && self.rng.random_bool(0.55) {
                        let x = x0 + (x1 - x0) * (k as f32 + 0.5) / bays as f32;
                        let color = CONTAINERS[self.rng.random_range(0..CONTAINERS.len())];
                        self.solid(f, [x - 0.9, level + 0.075, zc - 0.6], [x + 0.9, level + 1.2, zc + 0.6], color);
                    }
                }
            }
        }

        // The chimney, its doorway facing the hall.
        let height = self.rng.random_range(22.0..28.0);
        self.chimney(f, [hx + 4.5, 0.0], 1.6, 0.3, height, 180.0, 3.0, BRICK);
    }

    /// Shipping containers in rows with lanes between them, some stacked two
    /// high.
    fn containers(&mut self, f: &Frame) {
        let (len, high, deep) = (6.1, 2.6, 2.45);
        let rows = self.rng.random_range(2..=3);
        let lane = 3.5;
        self.pad(f, 8.0, 7.5);
        for r in 0..rows {
            let z = (r as f32 - (rows - 1) as f32 / 2.0) * (deep + lane);
            let per_row = self.rng.random_range(1..=2);
            let slot = 2.8;
            for c in 0..per_row {
                let x = (c as f32 - (per_row - 1) as f32 / 2.0) * (len + slot);
                let color = CONTAINERS[self.rng.random_range(0..CONTAINERS.len())];
                self.solid(f, [x - len / 2.0, 0.0, z - deep / 2.0], [x + len / 2.0, high, z + deep / 2.0], color);
                if self.rng.random_bool(0.35) {
                    let color = CONTAINERS[self.rng.random_range(0..CONTAINERS.len())];
                    self.solid(f, [x - len / 2.0, high, z - deep / 2.0], [x + len / 2.0, high * 2.0, z + deep / 2.0], color);
                }
            }
        }
    }

    /// A loose ring of trees around the edge of the map.
    fn tree_line(&mut self) {
        // Two sides meet at each corner, so a tree there can come out on top
        // of one from the other side. Leave out any that would.
        let mut placed: Vec<Vector2<f32>> = Vec::new();
        let mut along = -GROUND_HALF + 6.0;
        while along < GROUND_HALF - 6.0 {
            for side in 0..4 {
                let edge = self.rng.random_range(GROUND_HALF - 10.0..GROUND_HALF - 4.0);
                let jitter = self.rng.random_range(-2.0..2.0);
                let a = along + jitter;
                let p = match side {
                    0 => Vector2::new(a, -edge),
                    1 => Vector2::new(a, edge),
                    2 => Vector2::new(-edge, a),
                    _ => Vector2::new(edge, a),
                };
                if placed.iter().all(|q| (p - q).norm() >= TREE_SPACING) {
                    placed.push(p);
                    self.tree(p.x, p.y);
                }
            }
            along += 9.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::mesh::Collider;
    use rapier3d::parry::query;
    use rapier3d::parry::shape::{Ball, SharedShape};
    use rapier3d::prelude::{Pose, Vector};

    struct Solid {
        shape: SharedShape,
        min: Point3<f32>,
        max: Point3<f32>,
    }

    /// The maps the course tests build. Problems that only turn up on some
    /// courses, like a tunnel on a bend, need a good few to show.
    const TEST_SEEDS: std::ops::Range<u32> = 0..300;

    fn solids(colliders: &[Collider]) -> Vec<Solid> {
        colliders
            .iter()
            .map(|c| {
                let points: Vec<Vector> = c.points.iter().map(|p| Vector::new(p.x, p.y, p.z)).collect();
                let mut min = Point3::new(f32::INFINITY, f32::INFINITY, f32::INFINITY);
                let mut max = Point3::new(f32::NEG_INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
                for p in &c.points {
                    min = min.inf(p);
                    max = max.sup(p);
                }
                Solid { shape: SharedShape::convex_hull(&points).unwrap(), min, max }
            })
            .collect()
    }

    fn near(a: &Solid, p: &Point3<f32>, margin: f32) -> bool {
        (0..3).all(|i| p[i] >= a.min[i] - margin && p[i] <= a.max[i] + margin)
    }

    fn boxes_near(a: &Solid, b: &Solid, margin: f32) -> bool {
        (0..3).all(|i| a.min[i] <= b.max[i] + margin && b.min[i] <= a.max[i] + margin)
    }

    /// What a few map seeds build, so a change that would make a shared
    /// seed give a different course than it used to fails here. If the change
    /// is meant to change courses, update these.
    #[test]
    fn map_seeds_keep_their_courses() {
        let fingerprint = |seed: u32| {
            let s = course(seed);
            let gates: String = s
                .gates
                .iter()
                .map(|(_, f)| match f {
                    Feature::Gate => 'G',
                    Feature::Raised => 'R',
                    Feature::Ladder => 'L',
                    Feature::Window => 'W',
                    Feature::Arch => 'A',
                    Feature::Tunnel => 'T',
                    Feature::Pipe => 'P',
                    Feature::Building => 'B',
                    Feature::Overpass => 'O',
                    Feature::Frame => 'F',
                })
                .collect();
            // Where the line is, to the nearest 10 cm.
            let at = |i: usize| {
                let p = s.race_line[i];
                ((p.x * 10.0).round() as i32, (p.z * 10.0).round() as i32)
            };
            (s.meshes.len(), gates, at(0), at(40))
        };
        assert_eq!(fingerprint(0), (5735, "GAOPFLTFPRGWBBFRBOWAFPT".into(), (1370, -196), (1171, 147)));
        assert_eq!(fingerprint(1), (4805, "GGPPFBAOLTRWFBBFTFPBG".into(), (1083, 154), (1140, 546)));
        assert_eq!(fingerprint(4242), (3946, "GTWGPBABOFPFLROAPRLFFG".into(), (1233, -51), (1274, 347)));
        assert_eq!(fingerprint(999_999), (4075, "GGLATFBPRWOBPFRFWPOLAPF".into(), (1025, 86), (782, 398)));
    }

    #[test]
    fn a_scaled_course_is_the_same_course_bigger() {
        let (normal, big) = (course(77), course_at(77, 1.5));
        assert_eq!(normal.meshes.len(), big.meshes.len());
        assert_eq!(normal.gates, big.gates);
        let close = |a: Point3<f32>, b: Point3<f32>| (a.coords * 1.5 - b.coords).norm() < 1e-3;
        assert!(close(normal.spawn_position, big.spawn_position));
        assert!(normal.race_line.iter().zip(&big.race_line).all(|(&a, &b)| close(a, b)));
        for (a, b) in normal.meshes.iter().zip(&big.meshes) {
            assert!(close(a.world_bounds_center(), b.world_bounds_center()));
            assert!((a.bounds_radius() * 1.5 - b.bounds_radius()).abs() < 1e-3);
        }
        for (a, b) in normal.colliders.iter().zip(&big.colliders) {
            assert!(a.points.iter().zip(&b.points).all(|(&p, &q)| close(p, q)));
        }
    }

    /// Pairs of triangles from different meshes that lie in the same plane,
    /// face the same way and overlap. The renderer can't tell which of two
    /// such surfaces is in front, so they flicker.
    fn overlapping_surfaces(scene: &Scene) -> Vec<(Point3<f32>, Vector3<f32>)> {
        use std::collections::HashMap;
        struct Tri {
            mesh: usize,
            p: [Point3<f32>; 3],
            color: Color,
            n: Vector3<f32>,
            min: Point3<f32>,
            max: Point3<f32>,
        }
        let mut planes: HashMap<(i32, i32, i32, i32), Vec<Tri>> = HashMap::new();
        for (mi, m) in scene.meshes.iter().enumerate() {
            for idx in &m.indices {
                let p = idx.map(|i| m.transform * m.vertices[i as usize].position);
                let n = (p[1] - p[0]).cross(&(p[2] - p[0]));
                if n.norm() < 1e-6 {
                    continue;
                }
                let n = n.normalize();
                // Flat on the ground: the undersides of things standing on
                // it, which nobody sees. And the flat ends of posts and
                // cones, which sit inside what they hold up or stand on.
                let flat = n.y.abs() > 0.99;
                if flat && (!m.cull_backfaces || p.iter().all(|q| q.y.abs() < 1e-3)) {
                    continue;
                }
                // Grouped by plane, roughly: far from the middle of the map
                // the distance is only good to a centimetre or so. Whether
                // two really share a plane is checked below.
                let d = n.dot(&p[0].coords);
                let key = ((n.x * 200.0).round() as i32, (n.y * 200.0).round() as i32, (n.z * 200.0).round() as i32, (d * 20.0).floor() as i32);
                let min = p[0].inf(&p[1]).inf(&p[2]);
                let max = p[0].sup(&p[1]).sup(&p[2]);
                let color = m.vertices[idx[0] as usize].color;
                planes.entry(key).or_default().push(Tri { mesh: mi, p, color, n, min, max });
            }
        }
        // Whether `q` is in the plane of triangle `t` and inside it by more
        // than a whisker.
        let inside = |t: &Tri, q: &Point3<f32>| {
            (q - t.p[0]).dot(&t.n).abs() < 1e-3
                && (0..3).all(|i| {
                let (a, b) = (t.p[i], t.p[(i + 1) % 3]);
                let edge = b - a;
                let out = edge.cross(&t.n).normalize();
                (q - a).dot(&out) < -2e-3
            })
        };
        let mut found = Vec::new();
        let none = Vec::new();
        for (&(nx, ny, nz, d), tris) in &planes {
            // This bin against itself, then against the next one out, for
            // planes that fell either side of a bin edge.
            let next = planes.get(&(nx, ny, nz, d + 1)).unwrap_or(&none);
            let pairs = tris
                .iter()
                .enumerate()
                .flat_map(|(i, a)| tris[i + 1..].iter().chain(next.iter()).map(move |b| (a, b)));
            for (a, b) in pairs {
                {
                    // Two surfaces of one colour look the same whichever wins.
                    let same = (a.color.r, a.color.g, a.color.b) == (b.color.r, b.color.g, b.color.b);
                    if a.mesh == b.mesh || same || (0..3).any(|k| a.max[k] < b.min[k] - 1e-3 || b.max[k] < a.min[k] - 1e-3) {
                        continue;
                    }
                    let c = Point3::from((a.p[0].coords + a.p[1].coords + a.p[2].coords) / 3.0);
                    let samples = [c, a.p[0] + (c - a.p[0]) * 0.8, a.p[1] + (c - a.p[1]) * 0.8, a.p[2] + (c - a.p[2]) * 0.8];
                    let cb = Point3::from((b.p[0].coords + b.p[1].coords + b.p[2].coords) / 3.0);
                    let samples_b = [cb, b.p[0] + (cb - b.p[0]) * 0.8, b.p[1] + (cb - b.p[1]) * 0.8, b.p[2] + (cb - b.p[2]) * 0.8];
                    if samples.iter().any(|q| inside(b, q)) || samples_b.iter().any(|q| inside(a, q)) {
                        found.push((c, a.n));
                    }
                }
            }
        }
        found
    }

    #[test]
    fn no_two_surfaces_in_the_same_place() {
        for seed in 0..30 {
            let found = overlapping_surfaces(&course(seed));
            if let Some((at, facing)) = found.first() {
                panic!("map {seed}: {} overlapping surfaces, one at {at:?} facing {facing:?}", found.len());
            }
        }
    }

    #[test]
    fn same_map_number_same_course() {
        let a = course(1234);
        let b = course(1234);
        assert_eq!(a.meshes.len(), b.meshes.len());
        let centers = |s: &Scene| s.meshes.iter().map(|m| m.world_bounds_center()).collect::<Vec<_>>();
        assert_eq!(centers(&a), centers(&b));
        assert_ne!(centers(&a), centers(&course(1235)));
    }

    #[test]
    fn race_line_is_clear_all_the_way_round() {
        // A ball 1.8 m across, much bigger than a 5 inch, fits along the
        // whole line, through every gate, window and tunnel.
        let ball = Ball::new(0.9);
        for seed in TEST_SEEDS {
            let scene = course(seed);
            let solids = solids(&scene.colliders);
            for p in &scene.race_line {
                assert!(p.y >= 0.9, "map {seed}: line too low at {p:?}");
                for s in solids.iter().filter(|s| near(s, p, 0.9)) {
                    let at = Pose::from_translation(Vector::new(p.x, p.y, p.z));
                    let hit = query::intersection_test(&at, &ball, &Pose::IDENTITY, s.shape.as_ref()).unwrap().intersecting;
                    assert!(!hit, "map {seed}: something on the line at {p:?}");
                }
            }
        }
    }

    /// The tests that go over `TEST_SEEDS` are only as good as the maps in
    /// it. This checks those maps still include the cases that have caused
    /// trouble before, so a change that made one rare can't quietly stop
    /// the other tests from looking at it. When a new kind of trouble turns
    /// up on a course, add its case here along with the fix.
    #[test]
    fn test_maps_include_the_hard_cases() {
        use std::collections::BTreeMap;
        let mut seen: BTreeMap<String, usize> = BTreeMap::new();
        let features = [
            Feature::Gate,
            Feature::Raised,
            Feature::Ladder,
            Feature::Window,
            Feature::Arch,
            Feature::Tunnel,
            Feature::Pipe,
            Feature::Building,
            Feature::Overpass,
            Feature::Frame,
        ];
        let spots = [
            Spot::Bando,
            Spot::Containers,
            Spot::Towers,
            Spot::Arches,
            Spot::Poles,
            Spot::Scaffold,
            Spot::Table,
            Spot::Ramps,
            Spot::Grove,
            Spot::Office,
            Spot::Garage,
            Spot::PipeYard,
            Spot::Site,
            Spot::Warehouse,
        ];
        let cases = [
            "tunnel on a bend",
            "pipe on a bend",
            "building on a bend",
            "whoop park",
            "whoop park far from the start",
        ];
        for name in features.iter().map(|f| format!("{f:?}")).chain(spots.iter().map(|s| format!("{s:?} spot"))) {
            seen.insert(name, 0);
        }
        for name in cases {
            seen.insert(name.to_string(), 0);
        }
        let mut mark = |name: String| *seen.get_mut(&name).unwrap() += 1;

        for seed in TEST_SEEDS {
            let (scene, line, placed, park) = build(seed);
            for &(s, feature) in &scene.gates {
                mark(format!("{feature:?}"));
                // A line straying sideways by more than half what the
                // feature allows counts as on a bend.
                let bent = |half: f32, max: f32| line.bend(s, half + 0.5) > max * 0.5;
                let case = match feature {
                    Feature::Tunnel if bent(TUNNEL_HALF_LENGTH, TUNNEL_MAX_BEND) => Some("tunnel on a bend"),
                    Feature::Pipe if bent(PIPE_MAX_LENGTH / 2.0, LONG_FEATURE_MAX_BEND) => Some("pipe on a bend"),
                    Feature::Building if bent(BUILDING_HALF_Z, LONG_FEATURE_MAX_BEND) => Some("building on a bend"),
                    _ => None,
                };
                if let Some(case) = case {
                    mark(case.to_string());
                }
            }
            for spot in placed {
                mark(format!("{spot:?} spot"));
            }
            if park {
                mark("whoop park".to_string());
            }
            // The park goes near the start when there's room and anywhere
            // when there isn't. Both ways should stay tested.
            let rubber = scene.meshes.iter().find(|m| {
                let c = m.vertices[0].color;
                (c.r, c.g, c.b) == (RUBBER.r, RUBBER.g, RUBBER.b)
            });
            if rubber.is_some_and(|m| (m.world_bounds_center() - scene.spawn_position).xz().norm() > 70.0) {
                mark("whoop park far from the start".to_string());
            }
        }

        let missing: Vec<_> = seen.iter().filter(|&(_, &n)| n == 0).map(|(name, _)| name.as_str()).collect();
        assert!(missing.is_empty(), "no test map has: {}", missing.join(", "));
    }

    #[test]
    fn nothing_floats() {
        // Everything stands on the ground or touches something else.
        for seed in TEST_SEEDS {
            let scene = course(seed);
            let solids = solids(&scene.colliders);
            for (i, a) in solids.iter().enumerate() {
                assert!(a.min.y > -0.01, "map {seed}: below ground at {:?}", a.min);
                if a.min.y < 0.01 {
                    continue;
                }
                let held = solids.iter().enumerate().any(|(j, b)| {
                    j != i
                        && boxes_near(a, b, 0.02)
                        && query::distance(&Pose::IDENTITY, a.shape.as_ref(), &Pose::IDENTITY, b.shape.as_ref())
                            .unwrap()
                            .distance
                            < 0.01
                });
                assert!(held, "map {seed}: floating at {:?}..{:?}", a.min, a.max);
            }
        }
    }

    #[test]
    fn everything_fits_on_the_ground() {
        for seed in TEST_SEEDS {
            let scene = course(seed);
            for c in &scene.colliders {
                for p in &c.points {
                    assert!(
                        p.x.abs() < GROUND_HALF && p.z.abs() < GROUND_HALF,
                        "map {seed}: off the ground at {p:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn spawn_faces_along_the_line() {
        for seed in TEST_SEEDS {
            let scene = course(seed);
            let forward = scene.spawn_orientation * -Vector3::z();
            let ahead = scene.race_line[1] - scene.race_line[scene.race_line.len() - 1];
            let ahead = Vector3::new(ahead.x, 0.0, ahead.z).normalize();
            assert!(forward.dot(&ahead) > 0.99, "map {seed}");
            assert!(forward.y.abs() < 1e-5);
        }
    }
}

