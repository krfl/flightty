//! The pad in the menu and what moves on it: the picked drone turning
//! slowly with its props idling, a new one coming down as the old one flies
//! off, and the spin-up and hover while FLY is picked. The models and the
//! drawing are in `drone_model`.

use crate::ui::drone_model::Craft;

/// How fast the pad turns, rad/s.
const TABLE_SPEED: f32 = 0.5;
/// How long a drone takes to fly off, and the next to come down, s.
const LEAVE_TIME: f32 = 0.32;
const LAND_DELAY: f32 = 0.12;
const LAND_TIME: f32 = 0.5;
/// How far up a drone comes in from, pad radii.
const DROP: f32 = 2.6;
/// How high it hovers while FLY is picked, pad radii.
const HOVER: f32 = 0.36;

fn ease_out(t: f32) -> f32 {
    let t = 1.0 - t.clamp(0.0, 1.0);
    1.0 - t * t * t
}

/// What moves on the pad, kept between frames.
pub struct Hangar {
    clock: f32,
    /// Which way the pad is turned, rad.
    table: f32,
    /// Where the props are in their turn, rad, and how fast they go from
    /// idling to flat out.
    prop: f32,
    spin: f32,
    /// How far into its hover the drone is.
    hover: f32,
    shown: Option<usize>,
    /// The drone that was picked before, flying off, and for how long.
    leaving: Option<(usize, f32)>,
    /// Seconds since the drone shown started coming down.
    landing: f32,
    /// The side the last drone change was pushed to.
    swap_dir: f32,
}

impl Hangar {
    pub fn new() -> Self {
        Self {
            clock: 0.0,
            table: 2.5,
            prop: 0.0,
            spin: 0.0,
            hover: 0.0,
            shown: None,
            leaving: None,
            landing: 0.0,
            swap_dir: 1.0,
        }
    }

    /// Play the entrance again: the drone comes down onto an empty pad.
    pub fn arrive(&mut self) {
        self.landing = 0.0;
        // Whatever was on the pad before the flight is forgotten, so a
        // drone changed in the air doesn't fly its old self off first.
        self.shown = None;
        self.leaving = None;
    }

    /// Advance by `dt` seconds with drone `profile` picked. `fly` is
    /// whether the cursor is on FLY and `dir` the side the drone row was
    /// last pushed to.
    pub fn tick(&mut self, dt: f32, profile: usize, fly: bool, dir: i32) {
        use std::f32::consts::TAU;
        self.clock += dt;
        self.table = (self.table + dt * TABLE_SPEED) % TAU;

        if let Some(old) = self.shown.filter(|&old| old != profile) {
            self.leaving = Some((old, 0.0));
            self.landing = 0.0;
            self.swap_dir = if dir < 0 { -1.0 } else { 1.0 };
        }
        self.shown = Some(profile);
        self.landing += dt;
        if let Some((_, age)) = self.leaving.as_mut() {
            *age += dt;
            if *age > LEAVE_TIME {
                self.leaving = None;
            }
        }

        // Props idle on the pad and spin up to fly, whether that is coming
        // in, going out or hovering over FLY.
        let airborne = self.landing < LAND_DELAY + LAND_TIME || self.leaving.is_some();
        let want = if fly || airborne { 1.0 } else { 0.0 };
        let rate = if want > self.spin { 9.0 } else { 2.5 };
        self.spin += (want - self.spin) * (1.0 - (-dt * rate).exp());
        self.prop = (self.prop + dt * (2.2 + 21.0 * self.spin)) % TAU;
        let want = if fly { 1.0 } else { 0.0 };
        self.hover += (want - self.hover) * (1.0 - (-dt * 5.0).exp());
    }

    pub fn table(&self) -> f32 {
        self.table
    }

    /// The drones to draw: the one picked, and for a moment the one it
    /// replaced on its way out.
    pub fn crafts(&self) -> Vec<Craft> {
        let mut crafts = Vec::with_capacity(2);
        let Some(profile) = self.shown else { return crafts };
        let bob = (self.clock * 2.3).sin() * 0.03;
        let sway = [(self.clock * 1.3).sin() * 0.05, (self.clock * 1.7 + 1.0).sin() * 0.06];
        let hover = self.hover * (HOVER + bob);
        if let Some((old, age)) = self.leaving {
            let t = age / LEAVE_TIME;
            crafts.push(Craft {
                profile: old,
                height: 0.1 + DROP * t * t,
                side: -self.swap_dir * 0.5 * t,
                yaw: self.table,
                lean: [0.3 * t, -self.swap_dir * 0.25 * t],
                prop: self.prop,
            });
        }
        if self.landing >= LAND_DELAY {
            let t = (self.landing - LAND_DELAY) / LAND_TIME;
            let left = 1.0 - ease_out(t);
            crafts.push(Craft {
                profile,
                height: DROP * left + hover,
                side: self.swap_dir * 0.5 * left,
                yaw: self.table,
                lean: [sway[0] * self.hover - 0.25 * left, sway[1] * self.hover + self.swap_dir * 0.3 * left],
                prop: self.prop,
            });
        }
        crafts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(hangar: &mut Hangar, seconds: f32, profile: usize) {
        for _ in 0..(seconds * 60.0) as usize {
            hangar.tick(1.0 / 60.0, profile, false, 1);
        }
    }

    #[test]
    fn a_new_drone_comes_down_as_the_old_one_leaves() {
        let mut hangar = Hangar::new();
        run(&mut hangar, 2.0, 0);
        let settled = hangar.crafts();
        assert_eq!(settled.len(), 1);
        assert!(settled[0].height.abs() < 0.01, "sits on the pad");

        run(&mut hangar, 0.2, 2);
        let crafts = hangar.crafts();
        assert_eq!(crafts.iter().map(|c| c.profile).collect::<Vec<_>>(), [0, 2]);
        assert!(crafts.iter().all(|c| c.height > 0.5), "both in the air");

        run(&mut hangar, 2.0, 2);
        let crafts = hangar.crafts();
        assert_eq!(crafts.len(), 1);
        assert_eq!(crafts[0].profile, 2);
        assert!(crafts[0].height.abs() < 0.01);
    }

    #[test]
    fn the_drone_lifts_off_over_fly() {
        let mut hangar = Hangar::new();
        for _ in 0..180 {
            hangar.tick(1.0 / 60.0, 0, true, 1);
        }
        assert!(hangar.crafts()[0].height > HOVER * 0.8);
    }

    #[test]
    fn coming_back_from_a_flight_lands_the_drone_again() {
        let mut hangar = Hangar::new();
        run(&mut hangar, 2.0, 0);
        hangar.arrive();
        // A drone changed in the air doesn't fly its old self off first.
        run(&mut hangar, 0.2, 1);
        let crafts = hangar.crafts();
        assert_eq!(crafts.len(), 1);
        assert_eq!(crafts[0].profile, 1);
        assert!(crafts[0].height > 0.5);
    }
}
