use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Smoothed analog stick state derived from binary keyboard input.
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
}

impl SharedInput {
    fn new() -> Self {
        Self {
            keys_last_press: HashMap::new(),
            has_release_support: false,
            pressed_keys: Vec::new(),
        }
    }

    pub fn handle_key_event(&mut self, event: KeyEvent) {
        match event.kind {
            KeyEventKind::Press => {
                // Without release events a repeat looks like another press.
                // A press that comes while the key still counts as held is
                // taken as a repeat.
                let repeating = self
                    .keys_last_press
                    .get(&event.code)
                    .is_some_and(|&(at, repeating)| at.elapsed() < hold_time(repeating));
                self.keys_last_press.insert(event.code, (Instant::now(), repeating));
                self.pressed_keys.push(event.code);
            }
            KeyEventKind::Repeat => {
                self.keys_last_press.insert(event.code, (Instant::now(), true));
            }
            KeyEventKind::Release => {
                self.has_release_support = true;
                self.keys_last_press.remove(&event.code);
            }
        }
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

fn hold_time(repeating: bool) -> Duration {
    static HOLD: std::sync::OnceLock<HoldTimes> = std::sync::OnceLock::new();
    let hold = HOLD.get_or_init(|| {
        hold_times_from(read_key_repeat("InitialKeyRepeat"), read_key_repeat("KeyRepeat"))
    });
    if repeating { hold.repeat } else { hold.first }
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
        Self {
            shared: Arc::new(Mutex::new(SharedInput::new())),
            sticks: StickState::default(),
            pressed: Vec::new(),
        }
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
        let hold = if repeating { hold_time(true) } else { TAP }.as_secs_f32();
        // Seconds before now that the hold started and ended. A repeating
        // key has been held since before this frame.
        let started = if repeating { frame } else { elapsed.min(frame) };
        let ended = (elapsed - hold).max(0.0);
        let state = if elapsed < hold {
            Key::Held
        } else if !repeating && elapsed < hold_time(false).as_secs_f32() {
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
                    Ok(Event::Key(key)) => shared.lock().unwrap().handle_key_event(key),
                    // Keys let go while the window is in the background never
                    // send their release, so count them all as let go.
                    Ok(Event::FocusLost) => shared.lock().unwrap().keys_last_press.clear(),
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
        use super::{SharedInput, TAP, hold_time};
        use crossterm::event::KeyCode;
        use std::time::{Duration, Instant};
        // Pitch moves 6 per second, so a tap nudges it this far.
        let nudge = 6.0 * TAP.as_secs_f32();
        for dt in [1.0 / 60.0, 0.025, 0.04, 0.07] {
            for phase in [0.0, 0.3, 0.7] {
                let mut input = InputState::new();
                let mut shared = SharedInput::new();
                let start = Instant::now();
                let press = start + Duration::from_secs_f32(dt * phase);
                let waited = start + hold_time(false) - Duration::from_millis(10);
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
