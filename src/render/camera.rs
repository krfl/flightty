use nalgebra::{Isometry3, Matrix4, Perspective3, UnitQuaternion, Vector3};

use crate::physics::drone::{DroneConfig, DroneState};

/// Compute the FPV camera view matrix from drone state.
/// Camera is at drone position, oriented by drone quaternion,
/// then tilted upward by camera_tilt_deg around the body X axis.
pub fn fpv_view_matrix(drone: &DroneState, config: &DroneConfig) -> Matrix4<f32> {
    let camera_tilt = UnitQuaternion::from_axis_angle(
        &Vector3::x_axis(),
        config.camera_tilt_deg.to_radians(),
    );

    let camera_orientation = drone.orientation * camera_tilt;

    let isometry = Isometry3::from_parts(
        nalgebra::Translation3::from(drone.position.coords),
        camera_orientation,
    );

    isometry.inverse().to_homogeneous()
}

/// Upper bound on the derived vertical FOV, for terminals that are taller than
/// they are wide.
const MAX_VERTICAL_FOV_DEG: f32 = 100.0;

/// Build a perspective projection matrix from a horizontal field of view.
///
/// The horizontal FOV comes from the drone profile, since the O4 Wide and O4
/// Pro lenses differ. FPV cameras are wide, but a rectilinear projection much
/// past 120 degrees stretches the edges enough to read as a fisheye.
///
/// `Perspective3` takes a *vertical* FOV, which means a fixed value there gets
/// multiplied out by the aspect ratio and produces a far wider image on a short,
/// wide terminal than on a tall one. Fixing the horizontal FOV instead and
/// solving for the vertical keeps the view consistent across window shapes.
pub fn projection_matrix(hfov_deg: f32, aspect: f32) -> Matrix4<f32> {
    // A terminal with no columns or rows gives an aspect of 0, infinity or
    // NaN, and Perspective3 panics on 0.
    let aspect = if aspect.is_finite() { aspect.max(1e-3) } else { 1.0 };
    let half_h = (hfov_deg.to_radians() * 0.5).tan();
    let vfov = 2.0 * (half_h / aspect).atan();
    let vfov = vfov.min(MAX_VERTICAL_FOV_DEG.to_radians());
    Perspective3::new(aspect, vfov, 0.05, 200.0).to_homogeneous()
}


#[cfg(test)]
mod tests {
    use super::projection_matrix;

    #[test]
    fn empty_terminal_gives_a_usable_projection() {
        for aspect in [0.0, f32::INFINITY, f32::NAN, 2.0] {
            let m = projection_matrix(110.0, aspect);
            assert!(m.iter().all(|v| v.is_finite()), "aspect {aspect}");
        }
    }
}
