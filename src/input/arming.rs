//! When a radio may fly the drone. These are safety rules, so they live
//! here where a test can reach them, not in the game loop.
//!
//! A radio that is plugged in, pulled out or swapped drops to zero throttle
//! and centered sticks, like a failsafe, so neither the radio's last
//! throttle nor keys held before it came keep flying the drone. After that,
//! and at the start of every flight, a radio only flies once it has
//! reported a real throttle near zero. Until a radio reports, its throttle
//! reads zero, and that must not count.

use super::controls::StickState;

/// Throttle below this counts as low enough to arm.
const ARM_THROTTLE: f32 = 0.05;

/// What the rules need from a connected radio this frame.
#[derive(Clone, Copy)]
pub struct RadioSticks {
    pub sticks: StickState,
    /// Whether the throttle has reported a value since the radio was picked
    /// up.
    pub throttle_live: bool,
}

/// Whether the radio is allowed to fly the drone.
#[derive(Default)]
pub struct Arming {
    armed: bool,
}

impl Arming {
    pub fn armed(&self) -> bool {
        self.armed
    }

    /// A flight starts, so the radio has to see low throttle again.
    pub fn flight_starts(&mut self) {
        self.armed = false;
    }

    /// A radio was plugged in, pulled out or swapped for another.
    pub fn radio_changed(&mut self, sticks: &mut StickState) {
        self.armed = false;
        *sticks = StickState::default();
    }

    /// One flying frame. With a radio connected, arms it once the throttle
    /// reports low and then copies its sticks into `sticks`. Returns whether
    /// the radio has the sticks this frame. When it doesn't, the keyboard
    /// does.
    pub fn fly(&mut self, radio: Option<RadioSticks>, sticks: &mut StickState) -> bool {
        let Some(radio) = radio else {
            return false;
        };
        if !self.armed && radio.throttle_live && radio.sticks.throttle < ARM_THROTTLE {
            self.armed = true;
        }
        if self.armed {
            *sticks = radio.sticks;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn radio(throttle: f32, throttle_live: bool) -> Option<RadioSticks> {
        Some(RadioSticks { sticks: StickState { throttle, yaw: 0.3, pitch: -0.2, roll: 0.1 }, throttle_live })
    }

    /// Ten flying frames with the radio reading `radio_now`. Returns
    /// whether the radio had the sticks in all of them.
    fn frames(arming: &mut Arming, sticks: &mut StickState, radio_now: Option<RadioSticks>) -> bool {
        let mut has = true;
        for _ in 0..10 {
            has &= arming.fly(radio_now, sticks);
        }
        has
    }

    #[test]
    fn throttle_held_up_in_the_menu_does_not_launch() {
        let mut arming = Arming::default();
        let mut sticks = StickState::default();
        arming.flight_starts();
        frames(&mut arming, &mut sticks, radio(0.8, true));
        assert!(!arming.armed());
        assert_eq!(sticks.throttle, 0.0);

        frames(&mut arming, &mut sticks, radio(0.02, true));
        assert!(arming.armed());
        frames(&mut arming, &mut sticks, radio(0.8, true));
        assert_eq!(sticks.throttle, 0.8);
        assert_eq!(sticks.yaw, 0.3);
    }

    #[test]
    fn a_radio_that_has_not_reported_does_not_arm() {
        let mut arming = Arming::default();
        let mut sticks = StickState::default();
        // Before it reports, the throttle reads zero.
        frames(&mut arming, &mut sticks, radio(0.0, false));
        assert!(!arming.armed());
        frames(&mut arming, &mut sticks, radio(0.0, true));
        assert!(arming.armed());
    }

    #[test]
    fn every_flight_needs_low_throttle_again() {
        let mut arming = Arming::default();
        let mut sticks = StickState::default();
        frames(&mut arming, &mut sticks, radio(0.0, true));
        assert!(arming.armed());
        arming.flight_starts();
        sticks = StickState::default();
        frames(&mut arming, &mut sticks, radio(0.6, true));
        assert!(!arming.armed());
        assert_eq!(sticks.throttle, 0.0);
    }

    #[test]
    fn a_radio_plugged_in_mid_flight_starts_from_nothing() {
        let mut arming = Arming::default();
        // Flying on the keyboard.
        let mut sticks = StickState { throttle: 0.5, yaw: 0.0, pitch: 1.0, roll: 0.0 };
        assert!(!arming.fly(None, &mut sticks));
        assert_eq!(sticks.throttle, 0.5);

        arming.radio_changed(&mut sticks);
        assert_eq!(sticks.throttle, 0.0);
        assert_eq!(sticks.pitch, 0.0);
        // The radio has the sticks now, even before it arms, so the keys
        // don't keep flying.
        assert!(frames(&mut arming, &mut sticks, radio(0.6, true)));
        assert!(!arming.armed());
        assert_eq!(sticks.throttle, 0.0);
        frames(&mut arming, &mut sticks, radio(0.0, true));
        assert!(arming.armed());
    }

    #[test]
    fn a_swapped_radio_arms_on_its_own_low_throttle() {
        let mut arming = Arming::default();
        let mut sticks = StickState::default();
        frames(&mut arming, &mut sticks, radio(0.0, true));
        frames(&mut arming, &mut sticks, radio(0.7, true));
        assert_eq!(sticks.throttle, 0.7);

        arming.radio_changed(&mut sticks);
        assert!(!arming.armed());
        assert_eq!(sticks.throttle, 0.0);
        // The new radio hasn't reported yet, then reports its throttle up.
        frames(&mut arming, &mut sticks, radio(0.0, false));
        frames(&mut arming, &mut sticks, radio(0.7, true));
        assert!(!arming.armed());
        assert_eq!(sticks.throttle, 0.0);
        frames(&mut arming, &mut sticks, radio(0.01, true));
        assert!(arming.armed());
    }

    #[test]
    fn a_radio_pulled_out_hands_the_sticks_back_centered() {
        let mut arming = Arming::default();
        let mut sticks = StickState::default();
        frames(&mut arming, &mut sticks, radio(0.0, true));
        frames(&mut arming, &mut sticks, radio(0.7, true));
        arming.radio_changed(&mut sticks);
        assert!(!arming.fly(None, &mut sticks));
        assert_eq!(sticks.throttle, 0.0);
        assert_eq!(sticks.roll, 0.0);
    }
}
