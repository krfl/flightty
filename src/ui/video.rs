//! Analog or digital video. Analog puts static on the picture, the way an
//! analog FPV feed has a little snow all the time and breaks up as the drone
//! gets far from the pilot. Digital is a clean picture.

use super::kit::{hash, static_noise};
use crate::render::framebuffer::Framebuffer;

const VIDEO_FILE: &str = "video.conf";

/// The snow an analog picture always has, 0 to 1.
pub const ANALOG_SNOW: f32 = 0.03;
/// Range from the start pad, m, where the picture starts to break up and
/// where it's as bad as it gets. A bigger world for a smaller drone
/// stretches both.
const CLEAN_RANGE: f32 = 100.0;
const WORST_RANGE: f32 = 320.0;
/// The most static range adds, 0 to 1. Enough to notice, not enough to lose
/// the gates.
const WORST_NOISE: f32 = 0.3;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Video {
    Analog,
    Digital,
}

impl Video {
    pub fn toggle(self) -> Self {
        match self {
            Video::Analog => Video::Digital,
            Video::Digital => Video::Analog,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Video::Analog => "ANALOG",
            Video::Digital => "DIGITAL",
        }
    }

    pub fn is_analog(self) -> bool {
        self == Video::Analog
    }

    /// The saved choice, digital if there is none.
    pub fn load() -> Self {
        let Some(dir) = crate::input::gamepad::config_path() else { return Video::Digital };
        match std::fs::read_to_string(dir.join(VIDEO_FILE)) {
            Ok(s) if s.trim() == "analog" => Video::Analog,
            _ => Video::Digital,
        }
    }

    pub fn save(self) {
        let Some(dir) = crate::input::gamepad::config_path() else { return };
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join(VIDEO_FILE), if self.is_analog() { "analog" } else { "digital" });
    }
}

/// How much static an analog picture has at `range` metres from the start
/// pad, in a world scaled by `scale`. `clock` is seconds of flight, which
/// makes it come and go a little from moment to moment.
pub fn flight_noise(range: f32, scale: f32, clock: f32) -> f32 {
    let t = ((range / scale - CLEAN_RANGE) / (WORST_RANGE - CLEAN_RANGE)).clamp(0.0, 1.0);
    let far = WORST_NOISE * t * t * (3.0 - 2.0 * t);
    // A new level about eight times a second, between 60% and 100%.
    let flicker = 0.6 + 0.4 * (hash((clock * 8.0) as u32) & 0xff) as f32 / 255.0;
    ANALOG_SNOW + far * flicker
}

/// Put the analog picture's static on a flight frame.
pub fn analog_flight(fb: &mut Framebuffer, u: i32, range: f32, scale: f32, clock: f32) {
    // The snow moves thirty times a second whatever the frame rate.
    static_noise(fb, u, flight_noise(range, scale, clock), (clock * 30.0) as u32);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn static_grows_with_range_and_with_the_world() {
        let near = flight_noise(50.0, 1.0, 0.0);
        assert_eq!(near, ANALOG_SNOW);
        let mid = flight_noise(300.0, 1.0, 0.0);
        let far = flight_noise(600.0, 1.0, 0.0);
        assert!(near < mid && mid < far);
        assert!(far <= ANALOG_SNOW + WORST_NOISE);
        // The whoop's bigger world keeps the picture clean further out.
        assert!(flight_noise(300.0, 1.5, 0.0) < mid);
    }

    #[test]
    fn toggling_goes_back_and_forth() {
        assert_eq!(Video::Analog.toggle(), Video::Digital);
        assert_eq!(Video::Analog.toggle().toggle(), Video::Analog);
    }
}
