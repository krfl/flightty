use nalgebra::{Isometry3, Point3, Vector3};

use crate::render::framebuffer::Color;

#[derive(Clone)]
pub struct Vertex {
    pub position: Point3<f32>,
    pub color: Color,
}

/// Per-triangle render data precomputed once at scene-load time.
///
/// The scene is fully static (mesh transforms and the light direction never
/// change), so the flat-shaded color, world-space face normal, and world-space
/// centroid are frame-invariant. Baking them once removes the transforms,
/// cross product, normalize, and dot product from the per-frame rasterizer
/// hot loop.
#[derive(Clone, Copy)]
pub struct TriRender {
    /// Flat-shaded color (base color already multiplied by the light term).
    pub color: Color,
    /// World-space face normal (outward for closed meshes), for backface culling.
    pub normal: Vector3<f32>,
    /// World-space centroid, for the backface view-direction test.
    pub centroid: Point3<f32>,
}

/// Something solid the drone can hit, given as the corners of a convex shape
/// in world space. Every collidable mesh is convex (boxes, pillars, cones and
/// ramps), so the hull of its vertices is its exact shape, turned the same way
/// as what is drawn.
#[derive(Clone)]
pub struct Collider {
    pub points: Vec<Point3<f32>>,
}

impl Collider {
    /// An upright box between two corners.
    #[cfg(test)]
    pub fn upright_box(min: Point3<f32>, max: Point3<f32>) -> Self {
        let mut points = Vec::with_capacity(8);
        for &x in &[min.x, max.x] {
            for &y in &[min.y, max.y] {
                for &z in &[min.z, max.z] {
                    points.push(Point3::new(x, y, z));
                }
            }
        }
        Self { points }
    }
}

pub struct Mesh {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<[u32; 3]>,
    pub transform: Isometry3<f32>,
    /// Bounding sphere in local space: (center, radius)
    pub bounds: (Point3<f32>, f32),
    /// Whether the drone can hit this mesh. A collidable mesh must be convex,
    /// see `Collider`.
    pub collidable: bool,
    /// Whether back-facing triangles can be culled. Safe only for closed meshes
    /// with every triangle wound to face outward, like the boxes gates and
    /// blocks are built from. Left off for the ground, which is open, and for
    /// ramps, which are closed but wound both ways.
    pub cull_backfaces: bool,
    /// Per-triangle render data, baked once (see `rasterizer::bake_mesh`).
    /// Parallel to `indices`; empty until baked.
    pub tris: Vec<TriRender>,
}

impl Mesh {
    pub fn new(vertices: Vec<Vertex>, indices: Vec<[u32; 3]>) -> Self {
        let bounds = compute_bounding_sphere(&vertices);
        Self {
            vertices,
            indices,
            transform: Isometry3::identity(),
            bounds,
            collidable: true,
            cull_backfaces: false,
            tris: Vec::new(),
        }
    }

    pub fn with_transform(mut self, transform: Isometry3<f32>) -> Self {
        self.transform = transform;
        self
    }

    pub fn no_collision(mut self) -> Self {
        self.collidable = false;
        self
    }

    /// Mark this mesh as a closed solid whose back faces may be culled.
    pub fn with_backface_culling(mut self) -> Self {
        self.cull_backfaces = true;
        self
    }

    /// Make the mesh `k` times bigger about the world origin, where it is as
    /// well as in size.
    pub fn scale(&mut self, k: f32) {
        for v in &mut self.vertices {
            v.position.coords *= k;
        }
        self.transform.translation.vector *= k;
        self.bounds = (Point3::from(self.bounds.0.coords * k), self.bounds.1 * k);
    }

    /// Get bounding sphere center in world space.
    pub fn world_bounds_center(&self) -> Point3<f32> {
        self.transform * self.bounds.0
    }

    pub fn bounds_radius(&self) -> f32 {
        self.bounds.1
    }

    /// The mesh's vertices in world space, as a collider.
    pub fn world_collider(&self) -> Collider {
        Collider {
            points: self.vertices.iter().map(|v| self.transform * v.position).collect(),
        }
    }
}

fn compute_bounding_sphere(vertices: &[Vertex]) -> (Point3<f32>, f32) {
    if vertices.is_empty() {
        return (Point3::origin(), 0.0);
    }

    // Compute centroid
    let mut cx = 0.0f32;
    let mut cy = 0.0f32;
    let mut cz = 0.0f32;
    for v in vertices {
        cx += v.position.x;
        cy += v.position.y;
        cz += v.position.z;
    }
    let n = vertices.len() as f32;
    let center = Point3::new(cx / n, cy / n, cz / n);

    // Compute max distance from centroid
    let mut max_r2 = 0.0f32;
    for v in vertices {
        let d = (v.position - center).norm_squared();
        if d > max_r2 {
            max_r2 = d;
        }
    }

    (center, max_r2.sqrt())
}
