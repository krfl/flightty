use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Smoothed analog stick state derived from binary keyboard input.
#[derive(Clone, Copy)]
pub struct StickState {
    pub throttle: f32,
    pub yaw: f32,
    pub pitch: f32,
    pub roll: f32,
}

impl Default for StickState {
    fn default() -> Self {
        Self {
            throttle: 0.0,
            yaw: 0.0,
            pitch: 0.0,
            roll: 0.0,
        }
    }
}

/// Shared state between the input thread and main thread.
pub struct SharedInput {
    /// When each key was last pressed or repeated, and whether it has
    /// started repeating.
    pub keys_last_press: HashMap<KeyCode, (Instant, bool)>,
    pub has_release_support: bool,
    /// One-shot key presses consumed by the game loop each frame.
    pub pressed_keys: Vec<KeyCode>,
    /// How long a key counts as held without release events.
    hold: HoldTimes,
}

impl SharedInput {
    fn new() -> Self {
        Self::with_hold_times(system_hold_times())
    }

    fn with_hold_times(hold: HoldTimes) -> Self {
        Self {
            keys_last_press: HashMap::new(),
            has_release_support: false,
            pressed_keys: Vec::new(),
            hold,
        }
    }

    /// Take in a key event that arrived at `now`.
    pub fn handle_key_event(&mut self, event: KeyEvent, now: Instant) {
        match event.kind {
            KeyEventKind::Press => {
                // Without release events a repeat looks like another press.
                // A press that comes while the key still counts as held is
                // taken as a repeat.
                let repeating = self.keys_last_press.get(&event.code).is_some_and(|&(at, repeating)| {
                    now.saturating_duration_since(at) < self.hold.time(repeating)
                });
                self.keys_last_press.insert(event.code, (now, repeating));
                self.pressed_keys.push(event.code);
            }
            KeyEventKind::Repeat => {
                self.keys_last_press.insert(event.code, (now, true));
            }
            KeyEventKind::Release => {
                self.has_release_support = true;
                self.keys_last_press.remove(&event.code);
            }
        }
    }

    /// Keys let go while the window is in the background never send their
    /// release, so count them all as let go.
    pub fn focus_lost(&mut self) {
        self.keys_last_press.clear();
    }
}

/// In terminals that don't report key releases, a key counts as held for a
/// while after each press. The first press has to last until key repeat
/// starts, or a held key would let go before its repeats begin, and each
/// repeat has to last until the next one comes. Any longer and the key keeps
/// acting after it's let go.
#[derive(Clone, Copy, Debug, PartialEq)]
struct HoldTimes {
    first: Duration,
    repeat: Duration,
}

/// Used where the key repeat settings can't be read. X11 waits 660 ms before
/// repeating by default, and repeats usually come every 30 to 50 ms.
const DEFAULT_HOLD: HoldTimes = HoldTimes {
    first: Duration::from_millis(700),
    repeat: Duration::from_millis(120),
};

/// Extra time on a first press, for key events that arrive a little late.
const FIRST_HOLD_MARGIN: Duration = Duration::from_millis(60);

/// The longest a first press counts as held, for when key repeat is off,
/// which sets the delay very long.
const LONGEST_FIRST_HOLD: Duration = Duration::from_secs(2);

/// How long a lone press moves the stick, in terminals that don't report
/// key releases. After that the stick stays where it is until key repeat
/// would have started, and goes back if no repeats came. So a tap nudges the
/// stick, and a held key pushes it all the way once its repeats start.
const TAP: Duration = Duration::from_millis(60);

/// How a key reads this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Up,
    /// Pressed once, and too soon to tell a tap from a hold.
    Waiting,
    Held,
}

/// How a key read over the frame that just ended.
#[derive(Clone, Copy, Debug, PartialEq)]
struct KeyFrame {
    /// How it reads now.
    state: Key,
    /// Seconds of the frame it was held for.
    held: f32,
}

impl KeyFrame {
    /// Two keys that do the same thing, taken together.
    fn or(self, other: Self) -> Self {
        Self { state: self.state.max(other.state), held: self.held.max(other.held) }
    }
}

impl HoldTimes {
    fn time(&self, repeating: bool) -> Duration {
        if repeating { self.repeat } else { self.first }
    }
}

/// Hold times from this machine's key repeat settings, read once.
fn system_hold_times() -> HoldTimes {
    static HOLD: std::sync::OnceLock<HoldTimes> = std::sync::OnceLock::new();
    *HOLD.get_or_init(|| hold_times_from(read_key_repeat("InitialKeyRepeat"), read_key_repeat("KeyRepeat")))
}

/// Hold times from the macOS key repeat settings, the delay before repeating
/// and the time between repeats, both counted in steps of 15 ms.
fn hold_times_from(initial: Option<f64>, repeat: Option<f64>) -> HoldTimes {
    let steps = |n: f64| Duration::from_secs_f64(n * 0.015);
    HoldTimes {
        first: initial.map_or(DEFAULT_HOLD.first, |n| {
            (steps(n) + FIRST_HOLD_MARGIN).min(LONGEST_FIRST_HOLD)
        }),
        repeat: repeat.map_or(DEFAULT_HOLD.repeat, |n| {
            (steps(n) * 3).max(Duration::from_millis(60))
        }),
    }
}

/// One of the macOS key repeat settings, if it's set.
#[cfg(target_os = "macos")]
fn read_key_repeat(key: &str) -> Option<f64> {
    let out = std::process::Command::new("defaults")
        .args(["read", "-g", key])
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let n: f64 = String::from_utf8(out.stdout).ok()?.trim().parse().ok()?;
    (n.is_finite() && n >= 0.0).then_some(n)
}

#[cfg(not(target_os = "macos"))]
fn read_key_repeat(_: &str) -> Option<f64> {
    None
}

/// Main-thread input state.
pub struct InputState {
    pub shared: Arc<Mutex<SharedInput>>,
    pub sticks: StickState,
    /// One-shot key presses from this frame (consumed each frame).
    pub pressed: Vec<KeyCode>,
}

impl InputState {
    pub fn new() -> Self {
        Self::with_shared(SharedInput::new())
    }

    fn with_shared(shared: SharedInput) -> Self {
        Self { shared: Arc::new(Mutex::new(shared)), sticks: StickState::default(), pressed: Vec::new() }
    }

    /// Drain one-shot key presses from the input thread.
    pub fn sync_from_shared(&mut self) {
        let mut shared = self.shared.lock().unwrap();
        self.pressed.clear();
        self.pressed.append(&mut shared.pressed_keys);
    }

    /// Forget every key counted as held. Without release events a key
    /// pressed in the menu still counts as held for a moment, and the menu
    /// shares keys with flying, so a flight starts from here.
    pub fn release_keys(&self) {
        self.shared.lock().unwrap().keys_last_press.clear();
    }

    /// Check if a key was pressed this frame (one-shot).
    pub fn was_pressed(&self, key: KeyCode) -> bool {
        self.pressed.contains(&key)
    }

    /// How `code` reads at `now`, and how much of the frame before `now` it
    /// was held for. A lone press only counts the part of its tap that falls
    /// in the frame, so a tap nudges the stick the same amount however long
    /// frames take.
    fn key(code: KeyCode, shared: &SharedInput, now: Instant, frame: f32) -> KeyFrame {
        let Some(&(last_press, repeating)) = shared.keys_last_press.get(&code) else {
            return KeyFrame { state: Key::Up, held: 0.0 };
        };
        if shared.has_release_support {
            return KeyFrame { state: Key::Held, held: frame };
        }
        let elapsed = now.saturating_duration_since(last_press).as_secs_f32();
        let hold = if repeating { shared.hold.repeat } else { TAP }.as_secs_f32();
        // Seconds before now that the hold started and ended. A repeating
        // key has been held since before this frame.
        let started = if repeating { frame } else { elapsed.min(frame) };
        let ended = (elapsed - hold).max(0.0);
        let state = if elapsed < hold {
            Key::Held
        } else if !repeating && elapsed < shared.hold.first.as_secs_f32() {
            Key::Waiting
        } else {
            Key::Up
        };
        KeyFrame { state, held: (started - ended).max(0.0) }
    }

    /// Update stick positions based on held keys.
    pub fn update_sticks(&mut self, dt: f32) {
        let shared = Arc::clone(&self.shared);
        let shared = shared.lock().unwrap();
        self.step_sticks(&shared, Instant::now(), dt);
    }

    fn step_sticks(&mut self, shared: &SharedInput, now: Instant, dt: f32) {
        let ramp_up = 3.0;
        let ramp_down = 4.0;
        // Throttle per second while W or S is held. Hover is a fifth of a
        // second away from zero and a punch to full takes under a second.
        let throttle_rate = 1.2;

        let key = |code| Self::key(code, shared, now, dt);
        let w = key(KeyCode::Char('w')).or(key(KeyCode::Up));
        let s = key(KeyCode::Char('s')).or(key(KeyCode::Down));

        self.sticks.throttle =
            (self.sticks.throttle + throttle_rate * (w.held - s.held)).clamp(0.0, 1.0);

        let (a, d) = (key(KeyCode::Char('a')), key(KeyCode::Char('d')));
        let (i, k) = (key(KeyCode::Char('i')), key(KeyCode::Char('k')));
        let (j, l) = (key(KeyCode::Char('j')), key(KeyCode::Char('l')));
        self.sticks.yaw = Self::key_axis(self.sticks.yaw, a, d, ramp_up, ramp_down, dt);
        self.sticks.pitch =
            Self::key_axis(self.sticks.pitch, i, k, ramp_up * 2.0, ramp_down * 2.0, dt);
        self.sticks.roll = Self::key_axis(self.sticks.roll, j, l, ramp_up, ramp_down, dt);
    }

    /// Move a stick for its two keys: out for as long as a key was held in
    /// the frame, then back for the rest of it if both are up. A key that
    /// might be a tap or a hold leaves the stick where it is.
    fn key_axis(
        current: f32,
        negative: KeyFrame,
        positive: KeyFrame,
        up: f32,
        down: f32,
        dt: f32,
    ) -> f32 {
        let held = negative.held.max(positive.held);
        let mut value = current;
        if held > 0.0 {
            value =
                Self::update_axis(value, negative.held > 0.0, positive.held > 0.0, up, down, held);
        }
        if dt > held && negative.state == Key::Up && positive.state == Key::Up {
            value = Self::update_axis(value, false, false, up, down, dt - held);
        }
        value
    }

    fn update_axis(
        current: f32,
        negative: bool,
        positive: bool,
        ramp_up: f32,
        ramp_down: f32,
        dt: f32,
    ) -> f32 {
        let target = match (negative, positive) {
            (true, false) => -1.0,
            (false, true) => 1.0,
            _ => 0.0,
        };

        if (target - current).abs() < 0.001 {
            return target;
        }

        // Back toward the middle at the return rate, from either side. Out
        // or across the middle at the push rate.
        let rate = if target == 0.0 { ramp_down } else { ramp_up };

        let delta = (target - current).signum() * rate * dt;
        let new_val = current + delta;

        if (current < target && new_val > target) || (current > target && new_val < target) {
            target
        } else {
            new_val.clamp(-1.0, 1.0)
        }
    }
}

/// Set when the player asks to quit from outside the menu: Ctrl-C, or a
/// signal like the terminal window closing.
static QUIT: AtomicBool = AtomicBool::new(false);

pub fn quit_requested() -> bool {
    QUIT.load(Ordering::Relaxed)
}

/// Turn SIGINT, SIGTERM and SIGHUP into a quit request, so the game loop
/// ends normally and the terminal gets put back.
pub fn catch_quit_signals() {
    #[cfg(unix)]
    {
        extern "C" fn on_signal(_: libc::c_int) {
            QUIT.store(true, Ordering::Relaxed);
        }
        let handler = on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
        for sig in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
            // SAFETY: the handler only stores to an atomic, which is
            // async-signal-safe.
            unsafe {
                libc::signal(sig, handler);
            }
        }
    }
}

/// Spawn the input polling thread.
pub fn spawn_input_thread(shared: Arc<Mutex<SharedInput>>) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        use crossterm::event::{self, Event};

        loop {
            if event::poll(Duration::from_millis(5)).unwrap_or(false) {
                match event::read() {
                    // Raw mode turns Ctrl-C into an ordinary key.
                    Ok(Event::Key(key))
                        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) =>
                    {
                        QUIT.store(true, Ordering::Relaxed);
                    }
                    Ok(Event::Key(key)) => shared.lock().unwrap().handle_key_event(key, Instant::now()),
                    Ok(Event::FocusLost) => shared.lock().unwrap().focus_lost(),
                    _ => {}
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::InputState;

    #[test]
    fn a_tap_nudges_the_stick_the_same_at_any_frame_rate() {
        use super::{DEFAULT_HOLD, SharedInput, TAP};
        use crossterm::event::KeyCode;
        use std::time::{Duration, Instant};
        // Pitch moves 6 per second, so a tap nudges it this far.
        let nudge = 6.0 * TAP.as_secs_f32();
        for dt in [1.0 / 60.0, 0.025, 0.04, 0.07] {
            for phase in [0.0, 0.3, 0.7] {
                let mut input = InputState::with_shared(SharedInput::with_hold_times(DEFAULT_HOLD));
                let mut shared = SharedInput::with_hold_times(DEFAULT_HOLD);
                let start = Instant::now();
                let press = start + Duration::from_secs_f32(dt * phase);
                let waited = start + DEFAULT_HOLD.first - Duration::from_millis(10);
                let mut n = 1;
                loop {
                    let now = start + Duration::from_secs_f32(dt * n as f32);
                    if now > waited {
                        break;
                    }
                    if now >= press {
                        shared.keys_last_press.entry(KeyCode::Char('k')).or_insert((press, false));
                    }
                    input.step_sticks(&shared, now, dt);
                    n += 1;
                }
                let pitch = input.sticks.pitch;
                assert!((pitch - nudge).abs() < 1e-3, "{dt} {phase}: {pitch} not {nudge}");

                // With no repeats the stick goes back.
                for _ in 0..30 {
                    n += 1;
                    let now = start + Duration::from_secs_f32(dt * n as f32);
                    input.step_sticks(&shared, now, dt);
                }
                assert_eq!(input.sticks.pitch, 0.0);
            }
        }
    }

    #[test]
    fn hold_times_follow_the_key_repeat_settings() {
        use super::{DEFAULT_HOLD, HoldTimes, hold_times_from};
        use std::time::Duration;
        let ms = Duration::from_millis;
        // The fastest settings in System Settings: 225 ms, then every 30 ms.
        assert_eq!(
            hold_times_from(Some(15.0), Some(2.0)),
            HoldTimes { first: ms(285), repeat: ms(90) }
        );
        // Repeats closer than 20 ms still last 60 ms.
        assert_eq!(hold_times_from(Some(15.0), Some(1.0)).repeat, ms(60));
        // Key repeat turned off.
        assert_eq!(hold_times_from(Some(300000.0), None).first, ms(2000));
        assert_eq!(hold_times_from(None, None), DEFAULT_HOLD);
    }

    use super::{DEFAULT_HOLD, HoldTimes, Key, SharedInput};
    use crate::world::rng::CourseRng;
    use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
    use std::time::{Duration, Instant};

    const L: KeyCode = KeyCode::Char('l');
    const J: KeyCode = KeyCode::Char('j');

    fn event(code: KeyCode, kind: KeyEventKind) -> KeyEvent {
        KeyEvent::new_with_kind(code, KeyModifiers::NONE, kind)
    }

    /// What happens at a moment in a timeline test.
    #[derive(Clone, Copy, Debug)]
    enum Do {
        Press,
        Repeat,
        Release,
        FocusLost,
        Nothing,
    }

    /// Plays `steps` of (milliseconds, what happens to L, how L should read
    /// after it) and checks each reading.
    fn play(hold: HoldTimes, steps: &[(u64, Do, Key)]) {
        let mut shared = SharedInput::with_hold_times(hold);
        let start = Instant::now();
        for &(ms, what, want) in steps {
            let now = start + Duration::from_millis(ms);
            match what {
                Do::Press => shared.handle_key_event(event(L, KeyEventKind::Press), now),
                Do::Repeat => shared.handle_key_event(event(L, KeyEventKind::Repeat), now),
                Do::Release => shared.handle_key_event(event(L, KeyEventKind::Release), now),
                Do::FocusLost => shared.focus_lost(),
                Do::Nothing => {}
            }
            let got = InputState::key(L, &shared, now, 0.016).state;
            assert_eq!(got, want, "{hold:?}, {ms} ms after {what:?}");
        }
    }

    /// The fastest key repeat in System Settings, the default and the
    /// slowest.
    const FAST: HoldTimes = HoldTimes { first: Duration::from_millis(285), repeat: Duration::from_millis(90) };
    const SLOW: HoldTimes = HoldTimes { first: Duration::from_millis(2000), repeat: Duration::from_millis(360) };

    #[test]
    fn a_tap_reads_held_then_waiting_then_up() {
        for hold in [FAST, DEFAULT_HOLD, SLOW] {
            let first = hold.first.as_millis() as u64;
            play(
                hold,
                &[
                    (0, Do::Press, Key::Held),
                    (50, Do::Nothing, Key::Held),
                    (70, Do::Nothing, Key::Waiting),
                    (first - 10, Do::Nothing, Key::Waiting),
                    (first + 10, Do::Nothing, Key::Up),
                ],
            );
        }
    }

    #[test]
    fn a_held_key_reads_held_through_its_repeats() {
        for hold in [FAST, DEFAULT_HOLD, SLOW] {
            let first = hold.first.as_millis() as u64 - 60;
            let gap = hold.repeat.as_millis() as u64 / 3;
            play(
                hold,
                &[
                    (0, Do::Press, Key::Held),
                    (70, Do::Nothing, Key::Waiting),
                    (first, Do::Repeat, Key::Held),
                    (first + gap, Do::Repeat, Key::Held),
                    (first + 2 * gap, Do::Repeat, Key::Held),
                    (first + 2 * gap + hold.repeat.as_millis() as u64 - 5, Do::Nothing, Key::Held),
                    (first + 2 * gap + hold.repeat.as_millis() as u64 + 5, Do::Nothing, Key::Up),
                ],
            );
        }
    }

    /// Terminals without release events send repeats as more presses. One
    /// that comes while the key still counts as held is a repeat.
    #[test]
    fn presses_close_together_count_as_repeats() {
        let first = DEFAULT_HOLD.first.as_millis() as u64 - 60;
        play(
            DEFAULT_HOLD,
            &[
                (0, Do::Press, Key::Held),
                (first, Do::Press, Key::Held),
                (first + 40, Do::Press, Key::Held),
                // A lone press would have let go after a tap by now.
                (first + 140, Do::Nothing, Key::Held),
            ],
        );
    }

    #[test]
    fn with_release_events_a_key_is_held_until_let_go() {
        play(
            FAST,
            &[
                (0, Do::Release, Key::Up),
                (10, Do::Press, Key::Held),
                (5000, Do::Nothing, Key::Held),
                (5010, Do::Release, Key::Up),
                (5020, Do::Press, Key::Held),
                (5030, Do::FocusLost, Key::Up),
            ],
        );
    }

    /// A key pressed in the menu doesn't carry over into the flight.
    #[test]
    fn nothing_is_held_when_a_flight_starts() {
        let mut input = InputState::with_shared(SharedInput::with_hold_times(SLOW));
        let now = Instant::now();
        input.shared.lock().unwrap().handle_key_event(event(KeyCode::Char('w'), KeyEventKind::Press), now);
        input.release_keys();
        let shared = std::sync::Arc::clone(&input.shared);
        for n in 1..=60 {
            input.step_sticks(&shared.lock().unwrap(), now + Duration::from_millis(16 * n), 0.016);
        }
        assert_eq!(input.sticks.throttle, 0.0);
    }

    /// A few hundred random key events, with rules that hold whatever order
    /// they came in. A failure names the seed, which plays the same again.
    #[test]
    fn random_key_sequences_follow_the_rules() {
        let codes = [L, J, KeyCode::Char('w'), KeyCode::Char('s'), KeyCode::Char('i'), KeyCode::Char('a')];
        for seed in 0..200u64 {
            let mut rng = CourseRng::new(seed);
            let hold = [FAST, DEFAULT_HOLD, SLOW][seed as usize % 3];
            let releases = seed % 4 == 0;
            let mut input = InputState::with_shared(SharedInput::with_hold_times(hold));
            let shared = std::sync::Arc::clone(&input.shared);
            let start = Instant::now();
            let mut now = start;
            // When each key last had an event, and whether it's down as far
            // as release events go.
            let mut last: std::collections::HashMap<KeyCode, Instant> = Default::default();
            let mut down: std::collections::HashSet<KeyCode> = Default::default();
            let mut focus_lost = false;

            for step in 0..400 {
                let at = format!("seed {seed}, step {step}");
                let frame = [0.008, 0.016, 0.033, 0.05][rng.random_range(0..4)];
                now += Duration::from_secs_f32(frame);
                let code = codes[rng.random_range(0..codes.len())];
                let roll = rng.random_range(0..100);
                {
                    let mut sh = shared.lock().unwrap();
                    if roll < 15 {
                        sh.handle_key_event(event(code, KeyEventKind::Press), now);
                        last.insert(code, now);
                        down.insert(code);
                    } else if roll < 25 && (!releases || down.contains(&code)) {
                        sh.handle_key_event(event(code, KeyEventKind::Repeat), now);
                        last.insert(code, now);
                    } else if roll < 35 && releases {
                        sh.handle_key_event(event(code, KeyEventKind::Release), now);
                        down.remove(&code);
                    } else if roll < 37 {
                        sh.focus_lost();
                        down.clear();
                        focus_lost = true;
                    } else if roll < 40 {
                        // A quiet stretch.
                        now += Duration::from_millis(rng.random_range(100..2500usize) as u64);
                    }
                }

                let before = input.sticks;
                let sh = shared.lock().unwrap();
                input.step_sticks(&sh, now, frame);
                let after = input.sticks;
                for v in [after.throttle, after.yaw, after.pitch, after.roll] {
                    assert!(v.is_finite() && (-1.0..=1.0).contains(&v), "{at}: stick at {v}");
                }
                assert!((0.0..=1.0).contains(&after.throttle), "{at}: throttle at {}", after.throttle);

                for &c in &codes {
                    let state = InputState::key(c, &sh, now, frame).state;
                    let quiet = last.get(&c).is_none_or(|&t| now.duration_since(t) > hold.first);
                    if focus_lost && !sh.keys_last_press.contains_key(&c) {
                        assert_eq!(state, Key::Up, "{at}: {c:?} held after focus was lost");
                    }
                    if sh.has_release_support {
                        let want = if down.contains(&c) { Key::Held } else { Key::Up };
                        assert_eq!(state, want, "{at}: {c:?} with release events");
                    } else if quiet {
                        assert_eq!(state, Key::Up, "{at}: {c:?} held with no event for a while");
                    }
                }
                focus_lost = false;

                // A stick moves out only while a key on its axis is held, and
                // otherwise heads back to the middle or stays put.
                let held = |c| InputState::key(c, &sh, now, frame).held > 0.0;
                let axes = [
                    (before.roll, after.roll, held(J) || held(L)),
                    (before.pitch, after.pitch, held(KeyCode::Char('i'))),
                    (before.yaw, after.yaw, held(KeyCode::Char('a'))),
                ];
                for (i, (b, a, held)) in axes.into_iter().enumerate() {
                    if !held {
                        assert!(a.abs() <= b.abs() + 1e-6, "{at}: axis {i} went out from {b} to {a}");
                        assert!(a == 0.0 || a.signum() == b.signum(), "{at}: axis {i} crossed the middle");
                    }
                }
                let throttle_held = held(KeyCode::Char('w')) || held(KeyCode::Char('s'));
                if !throttle_held {
                    assert_eq!(after.throttle, before.throttle, "{at}: throttle moved on its own");
                }
            }
        }
    }

    /// Seconds a stick takes to come back to the middle from `start`.
    fn time_to_center(start: f32) -> f32 {
        let (mut value, mut t) = (start, 0.0);
        while value != 0.0 {
            value = InputState::update_axis(value, false, false, 4.0, 3.0, 0.001);
            t += 0.001;
        }
        t
    }

    #[test]
    fn sticks_center_as_fast_from_either_side() {
        assert!((time_to_center(1.0) - time_to_center(-1.0)).abs() < 0.002);
    }
}
