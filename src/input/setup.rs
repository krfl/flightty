//! The controller setup wizard. It finds which radio channel is which stick
//! by asking for one stick at a time, and works out from the way the stick
//! was pushed whether the channel reads backwards.

use std::collections::BTreeMap;

use super::gamepad::{AxisAssignment, AxisMapping, AxisSource};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Control {
    Throttle,
    Yaw,
    Pitch,
    Roll,
}

impl Control {
    pub const ALL: [Control; 4] = [Control::Throttle, Control::Yaw, Control::Pitch, Control::Roll];

    /// Three letter name for tight spaces.
    pub fn short(self) -> &'static str {
        match self {
            Control::Throttle => "THR",
            Control::Yaw => "YAW",
            Control::Pitch => "PIT",
            Control::Roll => "ROL",
        }
    }

    fn index(self) -> usize {
        self as usize
    }

    /// Sign the sim wants when the stick goes the way the wizard asks:
    /// throttle up, yaw right, pitch forward and roll right. Pitch forward
    /// tips the nose down, which is negative pitch.
    fn wanted_sign(self) -> f32 {
        if self == Control::Pitch { -1.0 } else { 1.0 }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Step {
    /// No radio yet.
    Connect,
    /// Waiting for the pilot to center the sticks and start.
    Ready,
    /// Watching for this stick to move and come back.
    Find(Control),
    /// Everything found, showing the sticks through the new mapping.
    Review,
}

/// A channel the wizard settled on for a control.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Found {
    pub code: u32,
    pub inverted: bool,
}

/// Movement a channel needs before it counts as the stick being asked for.
/// Pushing a centered stick to one end moves it 1.0, so this is most of a
/// push.
const TRAVEL: f32 = 0.8;
/// The throttle has no center to come back to, so it has to cover more than
/// half its travel.
const THROTTLE_TRAVEL: f32 = 1.2;
/// A centering stick counts as let go inside this.
const CENTERED: f32 = 0.25;
/// Change per update that still counts as holding still.
const STILL: f32 = 0.02;
/// How long the throttle has to rest at the bottom, seconds.
const REST: f32 = 0.3;
/// A throttle reading past this either way is at that end of its travel.
const END: f32 = 0.6;
/// How long a stick step waits on a channel that sits still away from the
/// middle before letting it go, s. A switch flipped on the way does that
/// and never comes back.
const PARKED: f32 = 1.0;

pub struct Wizard {
    pub step: Step,
    pub found: [Option<Found>; 4],
    /// Channel being moved for the current step, once it has moved enough.
    pub candidate: Option<u32>,
    /// Lowest and highest value of each channel during the current step.
    seen: BTreeMap<u32, (f32, f32)>,
    /// Each channel's first value seen during the step.
    origin: BTreeMap<u32, f32>,
    /// The ends of its travel each channel has been to during the step, in
    /// order, as -1 or 1, a repeat only after the other end.
    ends: BTreeMap<u32, Vec<i8>>,
    /// Seconds the candidate has held still, and its last value.
    still_for: f32,
    last: f32,
}

impl Wizard {
    pub fn new(connected: bool) -> Self {
        Self {
            step: if connected { Step::Ready } else { Step::Connect },
            found: [None; 4],
            candidate: None,
            seen: BTreeMap::new(),
            origin: BTreeMap::new(),
            ends: BTreeMap::new(),
            still_for: 0.0,
            last: 0.0,
        }
    }

    /// Start looking for the sticks, forgetting anything found so far.
    pub fn start(&mut self) {
        *self = Self::new(true);
        self.step = Step::Find(Control::Throttle);
    }

    /// The control a channel was assigned to, if any.
    pub fn control_of(&self, code: u32) -> Option<Control> {
        Control::ALL.into_iter().find(|c| self.found[c.index()].is_some_and(|f| f.code == code))
    }

    /// The mapping found so far. Controls not found yet read nothing.
    pub fn mapping(&self) -> AxisMapping {
        let source = |c: Control| match self.found[c.index()] {
            Some(f) => AxisAssignment { axis: AxisSource::Channel(f.code), inverted: f.inverted },
            None => AxisAssignment { axis: AxisSource::Channel(u32::MAX), inverted: false },
        };
        AxisMapping {
            throttle: source(Control::Throttle),
            yaw: source(Control::Yaw),
            pitch: source(Control::Pitch),
            roll: source(Control::Roll),
        }
    }

    /// Feed the latest channel values, `dt` seconds after the last ones.
    pub fn update(&mut self, channels: &BTreeMap<u32, f32>, connected: bool, dt: f32) {
        if !connected {
            if self.step != Step::Connect {
                *self = Self::new(false);
            }
            return;
        }
        let Step::Find(control) = self.step else {
            if self.step == Step::Connect {
                self.step = Step::Ready;
            }
            return;
        };

        for (&code, &value) in channels {
            if self.control_of(code).is_some() {
                continue;
            }
            let range = self.seen.entry(code).or_insert((value, value));
            range.0 = range.0.min(value);
            range.1 = range.1.max(value);
            self.origin.entry(code).or_insert(value);
            if let Some(end) = end_of(value) {
                let ends = self.ends.entry(code).or_default();
                if ends.last() != Some(&end) {
                    ends.push(end);
                }
            }
        }

        let travel = if control == Control::Throttle { THROTTLE_TRAVEL } else { TRAVEL };
        if self.candidate.is_none() {
            self.candidate = self
                .seen
                .iter()
                .filter(|(_, (lo, hi))| hi - lo >= travel)
                .max_by(|a, b| (a.1 .1 - a.1 .0).total_cmp(&(b.1 .1 - b.1 .0)))
                .map(|(&code, _)| code);
            self.still_for = 0.0;
            self.last = self.candidate.and_then(|c| channels.get(&c)).copied().unwrap_or(0.0);
        }
        let Some(code) = self.candidate else { return };
        let Some(&value) = channels.get(&code) else { return };
        let (lo, hi) = self.seen[&code];
        let origin = self.origin[&code];
        let ends = self.ends.get(&code).map(Vec::as_slice).unwrap_or(&[]);

        self.still_for = if (value - self.last).abs() < STILL { self.still_for + dt } else { 0.0 };
        self.last = value;

        // Let a parked channel go and forget how far it moved, so only moving
        // it again counts. A stick held at full and then let go is found
        // all the same, from the end back to the middle.
        if control != Control::Throttle && value.abs() > CENTERED && self.still_for > PARKED {
            self.candidate = None;
            self.seen.insert(code, (value, value));
            return;
        }

        // Which way the stick went from where it rests.
        let pushed = if control == Control::Throttle {
            // The pilot was asked for the top and then back down. If the
            // stick started at an end that end is the bottom, otherwise the
            // bottom is the second end it goes to. Done once it rests there
            // after being at the top, so a pause at the top doesn't count.
            let bottom = match end_of(origin) {
                Some(end) => Some(end),
                None => ends.get(1).copied(),
            };
            let resting_at = end_of(value);
            if self.still_for < REST || resting_at.is_none() || resting_at != bottom || !ends.contains(&-resting_at.unwrap()) {
                return;
            }
            // Up is away from the bottom.
            -resting_at.unwrap() as f32
        } else {
            // Done once it is back in the middle. The far end is the push.
            if value.abs() > CENTERED {
                return;
            }
            if hi.abs() > lo.abs() { 1.0 } else { -1.0 }
        };

        self.found[control.index()] = Some(Found { code, inverted: pushed != control.wanted_sign() });
        self.candidate = None;
        self.seen.clear();
        self.origin.clear();
        self.ends.clear();
        self.step = match control {
            Control::Throttle => Step::Find(Control::Yaw),
            Control::Yaw => Step::Find(Control::Pitch),
            Control::Pitch => Step::Find(Control::Roll),
            Control::Roll => Step::Review,
        };
    }
}

/// Which end of its travel a throttle reading is at, if either.
fn end_of(value: f32) -> Option<i8> {
    if value > END {
        Some(1)
    } else if value < -END {
        Some(-1)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run `values` through the wizard as one channel moving, the others
    /// still, a tenth of a second each and half a second on the last.
    fn feed(w: &mut Wizard, channels: &mut BTreeMap<u32, f32>, code: u32, values: &[f32]) {
        for (i, &v) in values.iter().enumerate() {
            channels.insert(code, v);
            let updates = if i + 1 == values.len() { 50 } else { 10 };
            for _ in 0..updates {
                w.update(channels, true, 0.01);
            }
        }
    }

    #[test]
    fn finds_each_stick_and_its_direction() {
        // A radio where throttle is channel 3 and reads +1 at the bottom, and
        // pitch reads +1 when pushed forward.
        let mut channels: BTreeMap<u32, f32> = [(1, 0.0), (2, 0.0), (3, 1.0), (4, 0.0), (5, -1.0)].into();
        let mut w = Wizard::new(true);
        assert_eq!(w.step, Step::Ready);
        w.start();

        feed(&mut w, &mut channels, 3, &[1.0, 0.2, -0.6, -1.0, -0.4, 0.5, 1.0]);
        assert_eq!(w.step, Step::Find(Control::Yaw));
        feed(&mut w, &mut channels, 4, &[0.3, 0.9, 1.0, 0.4, 0.0]);
        assert_eq!(w.step, Step::Find(Control::Pitch));
        feed(&mut w, &mut channels, 2, &[0.5, 1.0, 0.2, 0.0]);
        assert_eq!(w.step, Step::Find(Control::Roll));
        feed(&mut w, &mut channels, 1, &[-0.5, -1.0, -0.3, 0.0]);
        assert_eq!(w.step, Step::Review);

        assert_eq!(w.found[0], Some(Found { code: 3, inverted: true }));
        assert_eq!(w.found[1], Some(Found { code: 4, inverted: false }));
        assert_eq!(w.found[2], Some(Found { code: 2, inverted: true }));
        assert_eq!(w.found[3], Some(Found { code: 1, inverted: true }));
    }

    #[test]
    fn a_stick_already_taken_is_not_found_twice() {
        let mut channels: BTreeMap<u32, f32> = [(1, -1.0), (2, 0.0)].into();
        let mut w = Wizard::new(true);
        w.start();
        feed(&mut w, &mut channels, 1, &[-1.0, 1.0, -1.0]);
        assert_eq!(w.step, Step::Find(Control::Yaw));
        // Throttle moving again while yaw is wanted changes nothing.
        feed(&mut w, &mut channels, 1, &[1.0, -1.0]);
        assert_eq!(w.step, Step::Find(Control::Yaw));
        feed(&mut w, &mut channels, 2, &[1.0, 0.0]);
        assert_eq!(w.step, Step::Find(Control::Pitch));
    }

    #[test]
    fn a_held_stick_is_not_taken_until_let_go() {
        let mut channels: BTreeMap<u32, f32> = [(1, -1.0), (2, 0.0)].into();
        let mut w = Wizard::new(true);
        w.start();
        feed(&mut w, &mut channels, 1, &[-1.0, 1.0, -1.0]);
        feed(&mut w, &mut channels, 2, &[1.0]);
        assert_eq!(w.step, Step::Find(Control::Yaw));
        assert_eq!(w.candidate, Some(2));
    }

    #[test]
    fn a_switch_flipped_first_does_not_hold_up_a_stick() {
        let mut channels: BTreeMap<u32, f32> = [(1, -1.0), (2, 0.0), (6, -1.0)].into();
        let mut w = Wizard::new(true);
        w.start();
        feed(&mut w, &mut channels, 1, &[-1.0, 1.0, -1.0]);
        // A switch goes from one end to the other and stays there, then yaw
        // is pushed left and let go.
        feed(&mut w, &mut channels, 6, &[1.0, 1.0, 1.0]);
        feed(&mut w, &mut channels, 2, &[-0.5, -1.0, -0.2, 0.0]);
        assert_eq!(w.step, Step::Find(Control::Pitch));
        assert_eq!(w.found[1], Some(Found { code: 2, inverted: true }));
    }

    #[test]
    fn a_stick_held_at_full_is_still_found() {
        let mut channels: BTreeMap<u32, f32> = [(1, -1.0), (2, 0.0)].into();
        let mut w = Wizard::new(true);
        w.start();
        feed(&mut w, &mut channels, 1, &[-1.0, 1.0, -1.0]);
        feed(&mut w, &mut channels, 2, &[0.5, 1.0, 1.0, 1.0, 1.0]);
        feed(&mut w, &mut channels, 2, &[0.5, 0.0]);
        assert_eq!(w.step, Step::Find(Control::Pitch));
        assert_eq!(w.found[1], Some(Found { code: 2, inverted: false }));
    }

    #[test]
    fn a_pause_at_the_top_is_not_the_bottom() {
        // Throttle starts at the bottom, reading -1, and waits at the top for
        // half a second before coming back down.
        let mut channels: BTreeMap<u32, f32> = [(1, -1.0), (2, 0.0)].into();
        let mut w = Wizard::new(true);
        w.start();
        feed(&mut w, &mut channels, 1, &[-1.0, 0.0, 1.0]);
        assert_eq!(w.step, Step::Find(Control::Throttle));
        feed(&mut w, &mut channels, 1, &[0.0, -1.0]);
        assert_eq!(w.step, Step::Find(Control::Yaw));
        assert_eq!(w.found[0], Some(Found { code: 1, inverted: false }));
    }

    #[test]
    fn throttle_starting_in_the_middle_goes_up_first() {
        let mut channels: BTreeMap<u32, f32> = [(1, 0.0)].into();
        let mut w = Wizard::new(true);
        w.start();
        feed(&mut w, &mut channels, 1, &[0.0, 1.0, 0.0, -1.0]);
        assert_eq!(w.found[0], Some(Found { code: 1, inverted: false }));
    }

    #[test]
    fn unplugging_starts_over() {
        let mut channels: BTreeMap<u32, f32> = [(1, -1.0)].into();
        let mut w = Wizard::new(true);
        w.start();
        feed(&mut w, &mut channels, 1, &[-1.0, 1.0, -1.0]);
        w.update(&channels, false, 0.01);
        assert_eq!(w.step, Step::Connect);
        assert_eq!(w.found, [None; 4]);
        w.update(&channels, true, 0.01);
        assert_eq!(w.step, Step::Ready);
    }
}
