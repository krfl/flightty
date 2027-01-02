//! The drone on the pad in the menu. Each class is put together from boxes,
//! cans and cones at its real measurements, then blown up so a whoop still
//! reads next to a 5 inch. It is drawn by the same rasterizer as the course,
//! on top of whatever is already in the framebuffer.

use nalgebra::{Isometry3, Matrix4, Perspective3, Point3, Translation3, UnitQuaternion, Vector3};

use crate::physics::drone::DroneConfig;
use crate::physics::profile::PROFILES;
use crate::render::framebuffer::{Color, Framebuffer};
use crate::render::rasterizer;
use crate::world::mesh::{Mesh, Vertex};
use crate::world::primitives;

const CARBON: Color = Color::new(74, 80, 98);
const CARBON_LIGHT: Color = Color::new(100, 108, 128);
const MOTOR: Color = Color::new(176, 180, 194);
const LIPO: Color = Color::new(44, 46, 58);
const LIPO_LABEL: Color = Color::new(244, 204, 52);
const LENS: Color = Color::new(26, 28, 40);
const GLINT: Color = Color::new(110, 170, 240);
const WHITE: Color = Color::new(232, 234, 242);
const BOARD: Color = Color::new(40, 120, 88);
const TAIL_LIGHT: Color = Color::new(255, 70, 60);
const PAD: Color = Color::new(46, 52, 78);
const PAD_EDGE: Color = Color::new(30, 34, 52);
const PAD_MARK: Color = Color::new(98, 108, 148);
const PAD_SHADOW: Color = Color::new(30, 34, 54);
const RING: Color = Color::new(255, 198, 96);

/// How far the camera stands from the pad and how high it looks from, in
/// pad radii and radians.
const CAMERA_DISTANCE: f32 = 6.0;
const CAMERA_PITCH: f32 = 0.52;
const CAMERA_VFOV: f32 = 0.5;
/// Height above the pad the camera aims at, pad radii.
const AIM_HEIGHT: f32 = 0.3;
/// Width the 5 inch is shown at, prop tip to prop tip, in pad radii. The
/// others are smaller, but by less than they really are.
const SHOWN_SPAN: f32 = 1.72;
const SPAN_POWER: f32 = 0.45;

/// The colour a class wears on its props and trim.
fn livery(config: &DroneConfig) -> Color {
    match class(config) {
        Class::Five => Color::new(255, 140, 40),
        Class::Three => Color::new(40, 214, 200),
        Class::Whoop => Color::new(255, 92, 170),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Class {
    Five,
    Three,
    Whoop,
}

fn class(config: &DroneConfig) -> Class {
    if config.arm_length < 0.045 {
        Class::Whoop
    } else if config.arm_length < 0.09 {
        Class::Three
    } else {
        Class::Five
    }
}

/// Prop radius for a frame, m. A touch under the real prop, so the tips
/// clear the body and each other with a gap that still shows at the size
/// the model is drawn.
fn prop_radius(config: &DroneConfig) -> f32 {
    match class(config) {
        Class::Whoop => config.arm_length * 0.46,
        _ => config.arm_length * 0.53,
    }
}

/// How far out from the middle a motor sits along x and along z, m. The
/// open frames are drawn as a wide X, a little further out than a true one,
/// which is what gives the props their room round the body.
fn motor_offset(config: &DroneConfig) -> f32 {
    match class(config) {
        Class::Whoop => config.arm_length * std::f32::consts::FRAC_1_SQRT_2,
        _ => config.arm_length * 0.76,
    }
}

/// Real width across the prop tips, m.
fn span(config: &DroneConfig) -> f32 {
    2.0 * (motor_offset(config) + prop_radius(config))
}

/// The room a turning prop takes up, in the kit's own frame, m: a disc
/// round `axis` between two heights.
#[cfg(test)]
#[derive(Clone, Copy)]
struct Sweep {
    axis: [f32; 2],
    radius: f32,
    low: f32,
    high: f32,
}

/// Where the pad goes on screen, in framebuffer pixels.
#[derive(Clone, Copy)]
pub struct Shot {
    /// Middle of the pad.
    pub x: f32,
    pub y: f32,
    /// Width of the pad.
    pub width: f32,
}

/// One drone over the pad.
#[derive(Clone, Copy)]
pub struct Craft {
    /// Index into `PROFILES`.
    pub profile: usize,
    /// Height of its feet above the pad, pad radii.
    pub height: f32,
    /// How far it has drifted off the middle, pad radii.
    pub side: f32,
    /// Which way it faces, rad.
    pub yaw: f32,
    /// Nose down and roll right, rad.
    pub lean: [f32; 2],
    /// Where the props are in their turn, rad.
    pub prop: f32,
}

/// Builds meshes from measurements in metres, in a frame of its own.
struct Kit {
    root: Isometry3<f32>,
    /// Pad radii per metre.
    k: f32,
    meshes: Vec<Mesh>,
    /// What each prop sweeps, and which of `meshes` are props.
    #[cfg(test)]
    sweeps: Vec<Sweep>,
    #[cfg(test)]
    prop_meshes: Vec<usize>,
}

impl Kit {
    fn new(root: Isometry3<f32>, k: f32) -> Self {
        Self {
            root,
            k,
            meshes: Vec::new(),
            #[cfg(test)]
            sweeps: Vec::new(),
            #[cfg(test)]
            prop_meshes: Vec::new(),
        }
    }

    fn place(&mut self, mesh: Mesh, at: [f32; 3], turn: UnitQuaternion<f32>) {
        let local = Isometry3::from_parts(Translation3::new(at[0] * self.k, at[1] * self.k, at[2] * self.k), turn);
        let mut mesh = mesh.with_transform(self.root * local);
        rasterizer::bake_mesh(&mut mesh);
        self.meshes.push(mesh);
    }

    /// A box centered on `at`.
    fn slab(&mut self, at: [f32; 3], size: [f32; 3], color: Color) {
        self.turned(at, size, UnitQuaternion::identity(), color);
    }

    fn turned(&mut self, at: [f32; 3], size: [f32; 3], turn: UnitQuaternion<f32>, color: Color) {
        let size = Vector3::new(size[0], size[1], size[2]) * self.k;
        let mesh = primitives::oriented_block(Point3::origin(), size, UnitQuaternion::identity(), color);
        self.place(mesh, at, turn);
    }

    /// An upright can standing on `base`.
    fn can(&mut self, base: [f32; 3], radius: f32, height: f32, color: Color) {
        let mesh = primitives::pillar(Point3::origin(), radius * self.k, height * self.k, color);
        self.place(mesh, base, UnitQuaternion::identity());
    }

    /// A can with enough sides to look round at the pad's size.
    fn disc(&mut self, base: [f32; 3], radius: f32, height: f32, color: Color) {
        const SIDES: u32 = 28;
        let (radius, height) = (radius * self.k, height * self.k);
        let mut vertices = Vec::with_capacity(SIDES as usize * 2 + 1);
        for i in 0..SIDES {
            let a = i as f32 / SIDES as f32 * std::f32::consts::TAU;
            for y in [0.0, height] {
                vertices.push(Vertex { position: Point3::new(a.cos() * radius, y, a.sin() * radius), color });
            }
        }
        vertices.push(Vertex { position: Point3::new(0.0, height, 0.0), color });
        let mut indices = Vec::with_capacity(SIDES as usize * 3);
        for i in 0..SIDES {
            let (a, b) = (i * 2, (i + 1) % SIDES * 2);
            indices.extend([[a, b, b + 1], [a, b + 1, a + 1], [SIDES * 2, a + 1, b + 1]]);
        }
        self.place(Mesh::new(vertices, indices), base, UnitQuaternion::identity());
    }

    fn cone(&mut self, base: [f32; 3], radius: f32, height: f32, color: Color) {
        let mesh = primitives::cone(Point3::origin(), radius * self.k, height * self.k, color);
        self.place(mesh, base, UnitQuaternion::identity());
    }

    /// A prop with its hub standing on `base`, turned to `angle`.
    #[allow(clippy::too_many_arguments)]
    fn prop(&mut self, base: [f32; 3], radius: f32, blades: usize, chord: f32, thick: f32, angle: f32, color: Color) {
        let hub = radius * 0.16;
        #[cfg(test)]
        let first = self.meshes.len();
        self.can(base, hub, thick * 2.0, color.scale(0.6));
        let y = base[1] + thick;
        #[cfg(test)]
        {
            // A blade is a flat box twisted by `BLADE_TWIST`, so its
            // corners reach a little past the radius and above and below
            // the hub.
            let reach = (radius * radius + chord * chord / 4.0).sqrt();
            let rise = ((chord * BLADE_TWIST.sin() + thick * BLADE_TWIST.cos()) / 2.0).max(thick);
            self.sweeps.push(Sweep { axis: [base[0], base[2]], radius: reach, low: y - rise, high: y + rise });
        }
        for b in 0..blades {
            let a = angle + b as f32 / blades as f32 * std::f32::consts::TAU;
            let mid = radius * 0.5 + hub * 0.4;
            let turn = UnitQuaternion::from_axis_angle(&Vector3::y_axis(), -a)
                * UnitQuaternion::from_axis_angle(&Vector3::x_axis(), BLADE_TWIST);
            self.turned([base[0] + a.cos() * mid, y, base[2] + a.sin() * mid], [radius - hub * 0.8, thick, chord], turn, color);
        }
        #[cfg(test)]
        self.prop_meshes.extend(first..self.meshes.len());
    }
}

/// How far a blade is twisted off flat, rad.
const BLADE_TWIST: f32 = 0.3;

fn yaw(angle: f32) -> UnitQuaternion<f32> {
    UnitQuaternion::from_axis_angle(&Vector3::y_axis(), angle)
}

fn pitch(angle: f32) -> UnitQuaternion<f32> {
    UnitQuaternion::from_axis_angle(&Vector3::x_axis(), angle)
}

/// The four motors, front left round to back left, as x and z signs and
/// the way each prop turns. The nose points along -z.
const MOTORS: [(f32, f32, f32); 4] = [(-1.0, -1.0, 1.0), (1.0, -1.0, -1.0), (1.0, 1.0, 1.0), (-1.0, 1.0, -1.0)];

/// An open carbon frame with the battery strapped on top: the 5 inch and,
/// slimmer and under a canopy, the 3 inch. Written at the 5 inch's size and
/// shrunk by `s` for anything smaller.
fn freestyle(kit: &mut Kit, config: &DroneConfig, prop_angle: f32) {
    let five = class(config) == Class::Five;
    let trim = livery(config);
    let s = config.arm_length / 0.1125;
    let m = motor_offset(config);
    let v = |p: [f32; 3]| p.map(|c| c * s);

    // Arms corner to corner, out to just past the motors, and the plate
    // they bolt to.
    let arm = 2.0 * (m * std::f32::consts::SQRT_2 + 0.012 * s);
    for turn in [0.25, -0.25] {
        let turn = yaw(turn * std::f32::consts::PI);
        kit.turned(v([0.0, 0.011, 0.0]), [arm, 0.006 * s, if five { 0.020 } else { 0.016 } * s], turn, CARBON);
    }
    kit.slab(v([0.0, 0.0125, 0.0]), v([0.046, 0.007, 0.16]), CARBON_LIGHT);

    for &(sx, sz, dir) in &MOTORS {
        let (x, z) = (sx * m, sz * m);
        kit.slab([x, 0.004 * s, z], v([0.014, 0.008, 0.014]), LENS);
        kit.can([x, 0.014 * s, z], 0.0145 * s, 0.018 * s, MOTOR);
        kit.can([x, 0.032 * s, z], 0.009 * s, 0.004 * s, trim);
        kit.prop([x, 0.036 * s, z], prop_radius(config), 3, 0.015 * s, 0.0035 * s, prop_angle * dir + sx, trim);
    }

    // The stack and the tail light under the top plate.
    kit.slab(v([0.0, 0.024, 0.012]), v([0.032, 0.014, 0.032]), BOARD);
    kit.slab(v([0.0, 0.030, 0.081]), v([0.032, 0.006, 0.004]), TAIL_LIGHT);
    let tilt = pitch(config.camera_tilt_deg.to_radians());
    let lens_at = |reach: f32, y: f32, z: f32| {
        let p = tilt * Vector3::new(0.0, 0.0, -reach);
        v([p.x, y + p.y, z + p.z])
    };
    if five {
        for x in [-0.017, 0.017] {
            for z in [-0.068, 0.0, 0.068] {
                kit.can(v([x, 0.016, z]), 0.003 * s, 0.026 * s, trim);
            }
        }
        kit.slab(v([0.0, 0.0435, 0.0]), v([0.042, 0.003, 0.155]), CARBON_LIGHT);
        // The camera between its side plates.
        for x in [-0.013, 0.013] {
            kit.turned(v([x, 0.030, -0.076]), v([0.003, 0.030, 0.026]), pitch(0.3), CARBON);
        }
        kit.turned(v([0.0, 0.030, -0.078]), v([0.019, 0.019, 0.016]), tilt, LENS);
        kit.turned(lens_at(0.010, 0.030, -0.078), v([0.010, 0.010, 0.005]), tilt, GLINT);
        // An action camera on the nose.
        kit.slab(v([0.0, 0.057, -0.055]), v([0.034, 0.024, 0.022]), MOTOR);
        kit.slab(v([0.006, 0.058, -0.0665]), v([0.014, 0.014, 0.003]), LENS);
    } else {
        // A canopy over the electronics with the camera poking out.
        kit.slab(v([0.0, 0.029, -0.040]), v([0.044, 0.026, 0.078]), WHITE);
        kit.slab(v([0.0, 0.043, -0.040]), v([0.030, 0.004, 0.060]), trim);
        kit.turned(v([0.0, 0.034, -0.080]), v([0.024, 0.024, 0.016]), tilt, LENS);
        kit.turned(lens_at(0.010, 0.034, -0.080), v([0.012, 0.012, 0.005]), tilt, GLINT);
    }

    // The battery, its label and the strap holding it down.
    let (size, top, z) = if five { ([0.038, 0.032, 0.078], 0.045, 0.016) } else { ([0.040, 0.026, 0.076], 0.016, 0.040) };
    let y = top + size[1] / 2.0;
    kit.slab(v([0.0, y, z]), v(size), LIPO);
    kit.slab(v([0.0, y, z + 0.008]), v([size[0] + 0.002, size[1] * 0.5, size[2] * 0.45]), LIPO_LABEL);
    kit.slab(v([0.0, y + 0.001, z - size[2] * 0.3]), v([size[0] + 0.003, size[1] + 0.002, 0.012]), trim);

    // The antenna, standing on the back of the frame and leaning away
    // from it: off the top plate on the 5 inch, off the bottom plate behind
    // the battery on the 3 inch.
    let (base_y, base_z) = if five { (0.045, 0.072) } else { (0.016, 0.076) };
    let lean = pitch(0.6);
    let up = lean * Vector3::new(0.0, 0.03, 0.0);
    kit.turned(v([0.0, base_y + up.y, base_z + up.z]), v([0.004, 0.06, 0.004]), lean, LENS);
    kit.turned(v([0.0, base_y + up.y * 2.1, base_z + up.z * 2.1]), v([0.008, 0.016, 0.008]), lean, WHITE);
}

/// A whoop: four ducts round the props, a canopy in the middle and the
/// battery slung underneath.
fn whoop(kit: &mut Kit, config: &DroneConfig, prop_angle: f32) {
    let trim = livery(config);
    let s = config.arm_length / 0.0325;
    let m = motor_offset(config);
    let v = |p: [f32; 3]| p.map(|c| c * s);
    let prop_r = prop_radius(config);
    // The middle of the duct wall. The wall is thin, so its inside keeps
    // well off the blade tips.
    let duct_r = prop_r + 0.0032 * s;

    kit.slab(v([0.0, 0.0035, 0.002]), v([0.0125, 0.007, 0.056]), LIPO);
    kit.slab(v([0.0, 0.0035, 0.012]), v([0.0135, 0.004, 0.02]), LIPO_LABEL);
    for turn in [0.25, -0.25] {
        kit.turned(v([0.0, 0.0095, 0.0]), v([0.066, 0.003, 0.006]), yaw(turn * std::f32::consts::PI), WHITE);
    }
    const SIDES: usize = 10;
    let step = std::f32::consts::TAU / SIDES as f32;
    let side = 2.0 * duct_r * (step / 2.0).tan() * 1.04;
    for &(sx, sz, dir) in &MOTORS {
        let (x, z) = (sx * m, sz * m);
        for i in 0..SIDES {
            let a = i as f32 * step;
            let at = [x + a.cos() * duct_r, 0.0135 * s, z + a.sin() * duct_r];
            kit.turned(at, [0.0018 * s, 0.011 * s, side], yaw(-a), WHITE);
        }
        kit.can([x, 0.008 * s, z], 0.0045 * s, 0.007 * s, MOTOR);
        kit.prop([x, 0.015 * s, z], prop_r, 3, 0.0065 * s, 0.0016 * s, prop_angle * dir + sx, trim);
    }

    // The board in the gap between the ducts, then the canopy sitting on
    // their rims with its camera, and a whisker of an antenna. The canopy
    // is narrow enough that no prop passes under it.
    kit.slab(v([0.0, 0.0155, 0.0]), v([0.012, 0.010, 0.012]), BOARD);
    kit.slab(v([0.0, 0.0265, -0.001]), v([0.018, 0.012, 0.026]), trim);
    kit.cone(v([0.0, 0.0325, -0.001]), 0.009 * s, 0.006 * s, trim.lerp(WHITE, 0.35));
    let tilt = pitch(config.camera_tilt_deg.to_radians());
    kit.turned(v([0.0, 0.028, -0.0155]), v([0.011, 0.010, 0.007]), tilt, LENS);
    let p = tilt * Vector3::new(0.0, 0.0, -0.0045);
    kit.turned(v([p.x, 0.028 + p.y, -0.0155 + p.z]), v([0.006, 0.006, 0.002]), tilt, GLINT);
    // The antenna, from the back of the canopy leaning away from it.
    let lean = pitch(0.5);
    let up = lean * Vector3::new(0.0, 0.011, 0.0);
    kit.turned(v([0.0, 0.030 + up.y, 0.010 + up.z]), v([0.002, 0.022, 0.002]), lean, LENS);
}

/// The meshes of one drone, standing where `craft` says.
fn build(craft: &Craft) -> Vec<Mesh> {
    let config = &PROFILES[craft.profile % PROFILES.len()].config;
    let real = span(config);
    let shown = SHOWN_SPAN * (real / span(&PROFILES[0].config)).powf(SPAN_POWER);
    let turn = yaw(craft.yaw) * pitch(-craft.lean[0]) * UnitQuaternion::from_axis_angle(&Vector3::z_axis(), -craft.lean[1]);
    let root = Isometry3::from_parts(Translation3::new(craft.side, craft.height, 0.0), turn);
    let mut kit = Kit::new(root, shown / real);
    assemble(&mut kit, config, craft.prop);
    kit.meshes
}

fn assemble(kit: &mut Kit, config: &DroneConfig, prop_angle: f32) {
    match class(config) {
        Class::Whoop => whoop(kit, config, prop_angle),
        _ => freestyle(kit, config, prop_angle),
    }
}

/// The pad: a turntable with a lit rim, and the shadow of what is over it.
fn pad(table_yaw: f32, crafts: &[Craft]) -> Vec<Mesh> {
    let mut kit = Kit::new(Isometry3::identity(), 1.0);
    kit.disc([0.0, -0.16, 0.0], 1.07, 0.06, RING);
    kit.disc([0.0, -0.22, 0.0], 0.96, 0.06, PAD_EDGE);
    kit.disc([0.0, -0.10, 0.0], 1.0, 0.10, PAD);
    kit.disc([0.0, 0.0, 0.0], 0.80, 0.004, PAD_MARK);
    kit.disc([0.0, 0.0, 0.0], 0.76, 0.008, PAD);
    // Marks that go round with the table, so its turning shows when the
    // drone has lifted off it.
    for i in 0..12 {
        let a = table_yaw + i as f32 / 12.0 * std::f32::consts::TAU;
        let long = if i % 3 == 0 { 0.13 } else { 0.06 };
        let r = 0.96 - long / 2.0;
        kit.turned([a.cos() * r, 0.004, a.sin() * r], [long, 0.008, 0.035], yaw(-a), PAD_MARK);
    }
    for craft in crafts {
        let config = &PROFILES[craft.profile % PROFILES.len()].config;
        let shown = SHOWN_SPAN * (span(config) / span(&PROFILES[0].config)).powf(SPAN_POWER);
        let r = shown * 0.36 / (1.0 + craft.height * 0.8);
        if craft.height < 2.0 && craft.side.abs() + r < 0.76 {
            kit.disc([craft.side, 0.008, 0.0], r, 0.004, PAD_SHADOW);
        }
    }
    kit.meshes
}

/// Draw the pad and the drones over it on top of the framebuffer.
pub fn draw(fb: &mut Framebuffer, shot: Shot, table_yaw: f32, crafts: &[Craft]) {
    let (w, h) = (fb.width as f32, fb.height as f32);
    if w < 1.0 || h < 1.0 || shot.width < 4.0 {
        return;
    }
    let aim = Point3::new(0.0, AIM_HEIGHT, 0.0);
    let eye = aim + Vector3::new(0.0, CAMERA_PITCH.sin(), CAMERA_PITCH.cos()) * CAMERA_DISTANCE;
    let view = Isometry3::look_at_rh(&eye, &aim, &Vector3::y()).to_homogeneous();
    // The rasterizer works out fog from depth with these near and far
    // planes, so they have to match `camera::projection_matrix`.
    let proj = Perspective3::new(w / h, CAMERA_VFOV, 0.05, 200.0).to_homogeneous();
    // Zoom so the pad comes out `shot.width` wide, then slide the picture
    // so the pad's middle lands on the spot asked for.
    let seen = 2.0 * CAMERA_DISTANCE * (CAMERA_VFOV / 2.0).tan();
    let zoom = shot.width * seen / (2.0 * h);
    let mut m = proj * view;
    for col in 0..4 {
        m[(0, col)] *= zoom;
        m[(1, col)] *= zoom;
    }
    let origin = m * nalgebra::Vector4::new(0.0, 0.0, 0.0, 1.0);
    let want = (2.0 * shot.x / w - 1.0, 1.0 - 2.0 * shot.y / h);
    let slide = (want.0 - origin.x / origin.w, want.1 - origin.y / origin.w);
    // Sliding in clip space means adding a share of w to x and y.
    let mut slid: Matrix4<f32> = m;
    for col in 0..4 {
        slid[(0, col)] += slide.0 * m[(3, col)];
        slid[(1, col)] += slide.1 * m[(3, col)];
    }

    // Everything here goes in front of the course behind it.
    fb.depth.fill(f32::INFINITY);
    let planes = rasterizer::frustum_planes(&slid);
    let mut scratch = Vec::new();
    let mut meshes = pad(table_yaw, crafts);
    for craft in crafts {
        meshes.extend(build(craft));
    }
    for mesh in &meshes {
        rasterizer::rasterize_mesh(fb, mesh, &slid, &eye, &planes, &mut scratch);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Points spread over every triangle of a mesh, in the kit's frame.
    fn surface(mesh: &Mesh) -> Vec<Point3<f32>> {
        const STEPS: usize = 12;
        let mut points = Vec::new();
        for tri in &mesh.indices {
            let [a, b, c] = tri.map(|i| mesh.transform * mesh.vertices[i as usize].position);
            for i in 0..=STEPS {
                for j in 0..=(STEPS - i) {
                    let (u, v) = (i as f32 / STEPS as f32, j as f32 / STEPS as f32);
                    points.push(a + (b - a) * u + (c - a) * v);
                }
            }
        }
        points
    }

    /// The smallest gap between what a prop sweeps and anything that isn't
    /// that prop, as a share of the arm length. Negative if they meet.
    /// Nothing may hang over a prop either, so only what is under one, like
    /// its arm, counts as clear by height.
    fn clearance(config: &DroneConfig) -> f32 {
        let mut kit = Kit::new(Isometry3::identity(), 1.0);
        assemble(&mut kit, config, 0.0);
        let mut gap = f32::INFINITY;
        for (i, mesh) in kit.meshes.iter().enumerate() {
            if kit.prop_meshes.contains(&i) {
                continue;
            }
            for p in surface(mesh) {
                for sweep in &kit.sweeps {
                    let from_axis = ((p.x - sweep.axis[0]).powi(2) + (p.z - sweep.axis[1]).powi(2)).sqrt();
                    // The motor the prop sits on is meant to touch it.
                    if from_axis < sweep.radius * 0.35 {
                        continue;
                    }
                    let out = from_axis - sweep.radius;
                    gap = gap.min(out.max(sweep.low - p.y));
                }
            }
        }
        gap / config.arm_length
    }

    #[test]
    fn props_turn_clear_of_everything() {
        for profile in &PROFILES {
            let gap = clearance(&profile.config);
            eprintln!("GAP {} {gap}", profile.name);
            assert!(gap > 0.02, "{}: {gap}", profile.name);
        }
    }

    #[test]
    fn props_clear_each_other() {
        for profile in &PROFILES {
            let mut kit = Kit::new(Isometry3::identity(), 1.0);
            assemble(&mut kit, &profile.config, 0.0);
            assert_eq!(kit.sweeps.len(), 4);
            for (i, a) in kit.sweeps.iter().enumerate() {
                for b in &kit.sweeps[i + 1..] {
                    let apart = ((a.axis[0] - b.axis[0]).powi(2) + (a.axis[1] - b.axis[1]).powi(2)).sqrt();
                    assert!(apart - a.radius - b.radius > 0.05 * profile.config.arm_length, "{}", profile.name);
                }
            }
        }
    }

    #[test]
    fn whoop_props_stay_inside_their_ducts() {
        let config = &PROFILES.iter().find(|p| class(&p.config) == Class::Whoop).unwrap().config;
        let mut kit = Kit::new(Isometry3::identity(), 1.0);
        assemble(&mut kit, config, 0.0);
        // The ducts are the white walls standing round each prop.
        for sweep in &kit.sweeps {
            let ring = kit
                .meshes
                .iter()
                .enumerate()
                .filter(|(i, _)| !kit.prop_meshes.contains(i))
                .flat_map(|(_, mesh)| surface(mesh))
                .filter(|p| p.y > sweep.low && p.y < sweep.high)
                .map(|p| ((p.x - sweep.axis[0]).powi(2) + (p.z - sweep.axis[1]).powi(2)).sqrt())
                .filter(|d| *d > sweep.radius && *d < sweep.radius * 1.5)
                .fold(f32::INFINITY, f32::min);
            eprintln!("RING {ring} {} ", sweep.radius);
            assert!(ring.is_finite(), "a duct goes round the prop");
            assert!(ring - sweep.radius > 0.03 * config.arm_length);
        }
    }
}
