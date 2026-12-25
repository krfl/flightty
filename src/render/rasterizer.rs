use nalgebra::{Matrix4, Point3, Vector3, Vector4};

use crate::render::framebuffer::{Color, Framebuffer};
use crate::world::mesh::{Mesh, TriRender};

/// Sun direction for flat shading (normalized, pointing toward light).
const SUN_DIR: Vector3<f32> = Vector3::new(0.3, 0.8, 0.5);
const NEAR_W: f32 = 0.01;

/// Fog parameters. Blends to horizon color based on linear eye-space distance.
pub const FOG_COLOR: Color = Color::new(80, 100, 140);
const FOG_START_DIST: f32 = 60.0;  // meters; no fog closer than this
const FOG_END_DIST: f32 = 150.0;   // meters; fully fogged beyond this

/// Convert NDC z to linear eye-space distance (inverse of perspective projection).
/// near=0.05, far=200.0 from camera.rs
#[inline(always)]
fn ndc_to_linear_depth(ndc_z: f32) -> f32 {
    let near = 0.05f32;
    let far = 200.0f32;
    (2.0 * near * far) / (far + near - ndc_z * (far - near))
}

/// Fog blend factor in `[0, 1]` for a given NDC depth. Computed at triangle
/// vertices and interpolated across the face, so the per-pixel loop only does a
/// cheap lerp instead of the distance conversion (a divide) for every pixel.
#[inline(always)]
fn fog_factor(ndc_z: f32) -> f32 {
    let dist = ndc_to_linear_depth(ndc_z);
    ((dist - FOG_START_DIST) / (FOG_END_DIST - FOG_START_DIST)).clamp(0.0, 1.0)
}

/// Precompute per-triangle render data (flat-shaded color, world-space normal
/// and centroid). Call once per mesh after its transform is final; the scene is
/// static so this never needs recomputing per frame.
pub fn bake_mesh(mesh: &mut Mesh) {
    let sun = SUN_DIR.normalize();
    mesh.tris.clear();
    mesh.tris.reserve(mesh.indices.len());

    for tri in &mesh.indices {
        let v0 = &mesh.vertices[tri[0] as usize];
        let v1 = &mesh.vertices[tri[1] as usize];
        let v2 = &mesh.vertices[tri[2] as usize];

        // World-space face normal for shading and backface culling.
        let wp0 = mesh.transform * v0.position;
        let wp1 = mesh.transform * v1.position;
        let wp2 = mesh.transform * v2.position;
        let world_normal = (wp1 - wp0).cross(&(wp2 - wp0));
        let normal = if world_normal.norm() > 1e-8 {
            world_normal.normalize()
        } else {
            Vector3::new(0.0, 1.0, 0.0)
        };

        // Flat shading: ambient + diffuse (double-sided lighting).
        let diffuse = normal.dot(&sun).abs();
        let shade = 0.25 + 0.75 * diffuse;
        let color = v0.color.scale(shade);

        let centroid = Point3::from((wp0.coords + wp1.coords + wp2.coords) / 3.0);
        mesh.tris.push(TriRender { color, normal, centroid });
    }
}

/// Extract the six frustum planes from a view-projection matrix, normalized so
/// each plane's signed distance is a true distance. Computed once per frame and
/// reused for every mesh's visibility test.
pub fn frustum_planes(view_proj: &Matrix4<f32>) -> [Vector4<f32>; 6] {
    let row0 = view_proj.row(0).transpose();
    let row1 = view_proj.row(1).transpose();
    let row2 = view_proj.row(2).transpose();
    let row3 = view_proj.row(3).transpose();

    [
        normalize_plane(row3 + row0),
        normalize_plane(row3 - row0),
        normalize_plane(row3 + row1),
        normalize_plane(row3 - row1),
        normalize_plane(row3 + row2),
        normalize_plane(row3 - row2),
    ]
}

#[inline]
fn normalize_plane(p: Vector4<f32>) -> Vector4<f32> {
    let len = (p.x * p.x + p.y * p.y + p.z * p.z).sqrt();
    if len > 1e-8 { p / len } else { p }
}

/// Test if a mesh's bounding sphere is visible against precomputed frustum planes.
pub fn is_mesh_visible(mesh: &Mesh, planes: &[Vector4<f32>; 6]) -> bool {
    let center = mesh.world_bounds_center();
    let radius = mesh.bounds_radius();

    for p in planes {
        let dist = p.x * center.x + p.y * center.y + p.z * center.z + p.w;
        if dist < -radius {
            return false;
        }
    }
    true
}

/// A clip-space vertex (before perspective divide).
#[derive(Clone, Copy)]
struct ClipVertex {
    clip: Vector4<f32>,
}

impl ClipVertex {
    /// Linearly interpolate between two clip vertices at the near plane.
    fn lerp(a: &ClipVertex, b: &ClipVertex, t: f32) -> ClipVertex {
        ClipVertex {
            clip: a.clip * (1.0 - t) + b.clip * t,
        }
    }
}

/// Clip a triangle against the near plane (w = NEAR_W).
/// Returns 0, 1, or 2 triangles via the callback.
fn clip_near_plane(
    verts: [ClipVertex; 3],
    mut emit: impl FnMut([ClipVertex; 3]),
) {
    // Classify vertices: inside (w >= NEAR_W) or outside
    let inside = [
        verts[0].clip.w >= NEAR_W,
        verts[1].clip.w >= NEAR_W,
        verts[2].clip.w >= NEAR_W,
    ];
    let num_inside = inside.iter().filter(|&&b| b).count();

    match num_inside {
        3 => emit(verts), // all inside
        0 => {}           // all outside
        _ => {
            // Sutherland-Hodgman against one plane turns a triangle into at
            // most a quad, so a fixed array avoids a heap allocation per
            // clipped triangle.
            let mut out = [verts[0]; 4];
            let mut n = 0;
            for i in 0..3 {
                let j = (i + 1) % 3;
                let vi = &verts[i];
                let vj = &verts[j];

                if inside[i] {
                    out[n] = *vi;
                    n += 1;
                }

                // Edge crosses near plane?
                if inside[i] != inside[j] {
                    let t = (NEAR_W - vi.clip.w) / (vj.clip.w - vi.clip.w);
                    out[n] = ClipVertex::lerp(vi, vj, t);
                    n += 1;
                }
            }

            // Triangulate the clipped polygon (fan from first vertex)
            for k in 1..n - 1 {
                emit([out[0], out[k], out[k + 1]]);
            }
        }
    }
}

/// Project a clip-space vertex to screen space.
#[inline(always)]
fn to_screen(v: &ClipVertex, sw: f32, sh: f32) -> (f32, f32, f32) {
    let inv_w = 1.0 / v.clip.w;
    let sx = (v.clip.x * inv_w * 0.5 + 0.5) * sw;
    let sy = (1.0 - (v.clip.y * inv_w * 0.5 + 0.5)) * sh;
    let sz = v.clip.z * inv_w;
    (sx, sy, sz)
}

/// Sky color at the top of the screen. It fades to `FOG_COLOR` at the bottom.
const ZENITH_COLOR: Color = Color::new(15, 20, 60);

/// Draw the sky and every visible mesh as seen through `view_proj` from
/// `camera_pos`. `scratch` and `order` are reusable buffers.
pub fn render_scene(
    fb: &mut Framebuffer,
    meshes: &[Mesh],
    view_proj: &Matrix4<f32>,
    camera_pos: &Point3<f32>,
    scratch: &mut Vec<Vector4<f32>>,
    order: &mut Vec<(f32, usize)>,
) {
    // The frustum planes are the same for every mesh, so work them out once
    // here.
    let planes = frustum_planes(view_proj);
    fb.clear_gradient(ZENITH_COLOR, FOG_COLOR);
    // Near meshes first so the ground and far objects behind them mostly fail
    // the depth test instead of being shaded and then overwritten.
    visible_meshes_front_to_back(meshes, camera_pos, &planes, order);
    for &(_, i) in order.iter() {
        rasterize_mesh(fb, &meshes[i], view_proj, camera_pos, &planes, scratch);
    }
}

/// Sort visible meshes front to back so near geometry lands first and most of
/// the pixels behind it fail the depth test instead of being shaded twice.
/// `order` is a reusable buffer of (distance squared, mesh index).
pub fn visible_meshes_front_to_back(
    meshes: &[Mesh],
    camera_pos: &Point3<f32>,
    planes: &[Vector4<f32>; 6],
    order: &mut Vec<(f32, usize)>,
) {
    order.clear();
    for (i, mesh) in meshes.iter().enumerate() {
        if !is_mesh_visible(mesh, planes) {
            continue;
        }
        let d = (mesh.world_bounds_center() - camera_pos).norm_squared();
        order.push((d, i));
    }
    order.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
}

/// Rasterize all triangles of a mesh into the framebuffer.
///
/// `scratch` is a reusable buffer for this mesh's clip-space vertices; each
/// vertex is transformed once here rather than once per triangle that uses it.
pub fn rasterize_mesh(
    fb: &mut Framebuffer,
    mesh: &Mesh,
    view_proj: &Matrix4<f32>,
    camera_pos: &Point3<f32>,
    planes: &[Vector4<f32>; 6],
    scratch: &mut Vec<Vector4<f32>>,
) {
    // Baked triangle data is required and must line up with the index list.
    if mesh.tris.len() != mesh.indices.len() {
        return;
    }
    if !is_mesh_visible(mesh, planes) {
        return;
    }

    let mvp = view_proj * mesh.transform.to_homogeneous();

    // Transform each vertex to clip space exactly once, shared across the
    // triangles that reference it.
    scratch.clear();
    scratch.reserve(mesh.vertices.len());
    for v in &mesh.vertices {
        scratch.push(mvp * v.position.to_homogeneous());
    }

    let sw = fb.width as f32;
    let sh = fb.height as f32;

    for (i, tri) in mesh.indices.iter().enumerate() {
        let td = &mesh.tris[i];

        // Backface cull: if the outward face normal points away from the
        // camera, the triangle is not visible. Only for meshes flagged as
        // closed solids with consistent winding.
        if mesh.cull_backfaces {
            let view_dir = td.centroid - camera_pos;
            if td.normal.dot(&view_dir) > 0.0 {
                continue;
            }
        }

        let clip_verts = [
            ClipVertex { clip: scratch[tri[0] as usize] },
            ClipVertex { clip: scratch[tri[1] as usize] },
            ClipVertex { clip: scratch[tri[2] as usize] },
        ];

        // Clip against near plane and rasterize resulting triangles
        clip_near_plane(clip_verts, |clipped| {
            let s0 = to_screen(&clipped[0], sw, sh);
            let s1 = to_screen(&clipped[1], sw, sh);
            let s2 = to_screen(&clipped[2], sw, sh);
            let fog = [fog_factor(s0.2), fog_factor(s1.2), fog_factor(s2.2)];
            rasterize_triangle(fb, s0, s1, s2, td.color, fog);
        });
    }
}

/// Rasterize a single triangle using incremental edge functions.
#[inline(always)]
fn rasterize_triangle(
    fb: &mut Framebuffer,
    v0: (f32, f32, f32),
    v1: (f32, f32, f32),
    v2: (f32, f32, f32),
    color: Color,
    fog: [f32; 3],
) {
    let min_x = v0.0.min(v1.0).min(v2.0).max(0.0) as u32;
    let max_x = v0.0.max(v1.0).max(v2.0).min(fb.width as f32 - 1.0) as u32;
    let min_y = v0.1.min(v1.1).min(v2.1).max(0.0) as u32;
    let max_y = v0.1.max(v1.1).max(v2.1).min(fb.height as f32 - 1.0) as u32;

    if min_x > max_x || min_y > max_y {
        return;
    }

    let denom = (v1.1 - v2.1) * (v0.0 - v2.0) + (v2.0 - v1.0) * (v0.1 - v2.1);
    if denom.abs() < 1e-8 {
        return;
    }
    let inv_denom = 1.0 / denom;

    let a01 = v1.1 - v2.1;
    let b01 = v2.0 - v1.0;
    let a12 = v2.1 - v0.1;
    let b12 = v0.0 - v2.0;

    let start_px = min_x as f32 + 0.5;
    let start_py = min_y as f32 + 0.5;

    let mut w0_row = (a01 * (start_px - v2.0) + b01 * (start_py - v2.1)) * inv_denom;
    let mut w1_row = (a12 * (start_px - v2.0) + b12 * (start_py - v2.1)) * inv_denom;

    let w0_dx = a01 * inv_denom;
    let w1_dx = a12 * inv_denom;
    let w0_dy = b01 * inv_denom;
    let w1_dy = b12 * inv_denom;

    let width = fb.width;

    for y in min_y..=max_y {
        let mut w0 = w0_row;
        let mut w1 = w1_row;
        let row_offset = y * width;

        // A scanline's coverage of a convex triangle is a single contiguous
        // span, so once we have entered and then left it we can stop.
        let mut was_inside = false;

        for x in min_x..=max_x {
            let w2 = 1.0 - w0 - w1;

            if w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0 {
                was_inside = true;
                let z = w0 * v0.2 + w1 * v1.2 + w2 * v2.2;
                let idx = (row_offset + x) as usize;
                if z < fb.depth[idx] {
                    fb.depth[idx] = z;
                    let t = w0 * fog[0] + w1 * fog[1] + w2 * fog[2];
                    fb.color[idx] = color.lerp(FOG_COLOR, t);
                }
            } else if was_inside {
                break;
            }

            w0 += w0_dx;
            w1 += w1_dx;
        }

        w0_row += w0_dy;
        w1_row += w1_dy;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::camera;
    use crate::world::primitives;
    use nalgebra::Point3;

    fn nonblack(fb: &Framebuffer) -> usize {
        fb.color
            .iter()
            .filter(|c| c.r != 0 || c.g != 0 || c.b != 0)
            .count()
    }

    /// A closed convex mesh looks identical whether or not back faces are
    /// culled, because back faces are always occluded by front faces via the
    /// depth test. This pins the backface-cull sign: a flipped test would drop
    /// the front faces and change (or blank) the image.
    #[test]
    fn backface_culling_preserves_closed_mesh_image() {
        let make = || primitives::block(Point3::new(0.0, 0.0, -5.0), Vector3::new(2.0, 2.0, 2.0), 0.0, Color::new(200, 80, 40));

        let mut culled = make();
        assert!(culled.cull_backfaces, "cube primitive should opt into culling");
        bake_mesh(&mut culled);

        let mut unculled = make();
        unculled.cull_backfaces = false;
        bake_mesh(&mut unculled);

        // Camera at the origin looking down -Z, so the view matrix is identity.
        let view_proj = camera::projection_matrix(90.0, 1.0);
        let planes = frustum_planes(&view_proj);
        let cam = Point3::new(0.0, 0.0, 0.0);

        let mut fb_a = Framebuffer::new(64, 64);
        let mut fb_b = Framebuffer::new(64, 64);
        let mut scratch = Vec::new();
        rasterize_mesh(&mut fb_a, &culled, &view_proj, &cam, &planes, &mut scratch);
        rasterize_mesh(&mut fb_b, &unculled, &view_proj, &cam, &planes, &mut scratch);

        assert!(nonblack(&fb_a) > 100, "cube should cover many pixels");
        for (a, b) in fb_a.color.iter().zip(fb_b.color.iter()) {
            assert_eq!((a.r, a.g, a.b), (b.r, b.g, b.b), "culling changed the image");
        }
    }

    /// The tiled ground covers the same footprint as a single-tile ground and
    /// draws the same pixels from above (culling stays off for the ground).
    #[test]
    fn tiled_ground_matches_single_tile() {
        // Look straight down at the ground from above.
        let mut one = primitives::ground_plane(40.0, 8, 1);
        let mut many = primitives::ground_plane(40.0, 8, 4);
        assert_eq!(one.len(), 1);
        assert_eq!(many.len(), 16);
        for m in one.iter_mut().chain(many.iter_mut()) {
            bake_mesh(m);
        }

        // Camera high up, pitched down: build a view looking at -Y.
        use nalgebra::{Isometry3, Translation3, UnitQuaternion, Vector3};
        let eye = Point3::new(0.0, 30.0, 0.0);
        let rot = UnitQuaternion::from_axis_angle(&Vector3::x_axis(), -std::f32::consts::FRAC_PI_2);
        let view = Isometry3::from_parts(Translation3::from(eye.coords), rot)
            .inverse()
            .to_homogeneous();
        let view_proj = camera::projection_matrix(90.0, 1.0) * view;
        let planes = frustum_planes(&view_proj);

        let mut fb_one = Framebuffer::new(64, 64);
        let mut fb_many = Framebuffer::new(64, 64);
        let mut scratch = Vec::new();
        for m in &one {
            rasterize_mesh(&mut fb_one, m, &view_proj, &eye, &planes, &mut scratch);
        }
        for m in &many {
            rasterize_mesh(&mut fb_many, m, &view_proj, &eye, &planes, &mut scratch);
        }

        assert!(nonblack(&fb_one) > 100, "ground should cover many pixels");
        for (a, b) in fb_one.color.iter().zip(fb_many.color.iter()) {
            assert_eq!((a.r, a.g, a.b), (b.r, b.g, b.b), "tiling changed the image");
        }
    }
}
