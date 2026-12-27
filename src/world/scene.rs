use nalgebra::{Point3, UnitQuaternion};

use crate::world::mesh::{Collider, Mesh};
use crate::world::procedural::Feature;

pub struct Scene {
    pub meshes: Vec<Mesh>,
    /// Shapes of the collidable meshes, for the physics world.
    pub colliders: Vec<Collider>,
    pub spawn_position: Point3<f32>,
    pub spawn_orientation: UnitQuaternion<f32>,
    /// The way round the race line through every gate, a point about every
    /// metre, starting at the spawn.
    pub race_line: Vec<Point3<f32>>,
    /// Each gate or feature on the race line, in order: how far along the
    /// line it stands, in line points, and what it is. The line goes through
    /// its opening there.
    pub gates: Vec<(f32, Feature)>,
    /// Map number the course was built from.
    pub seed: u32,
}

impl Scene {
    /// Bake per-triangle render data and collect the colliders, then
    /// assemble the scene.
    pub fn finalize(
        mut meshes: Vec<Mesh>,
        spawn_position: Point3<f32>,
        spawn_orientation: UnitQuaternion<f32>,
        race_line: Vec<Point3<f32>>,
        gates: Vec<(f32, Feature)>,
        seed: u32,
    ) -> Scene {
        for mesh in &mut meshes {
            crate::render::rasterizer::bake_mesh(mesh);
        }
        let colliders: Vec<Collider> = meshes
            .iter()
            .filter(|m| m.collidable)
            .map(|m| m.world_collider())
            .collect();
        Scene {
            meshes,
            colliders,
            spawn_position,
            spawn_orientation,
            race_line,
            gates,
            seed,
        }
    }
}
