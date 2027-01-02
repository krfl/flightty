//! The flight HUD, drawn over the FPV view in the menu's look: the same
//! colors, soft shading behind the text, radio chip and key strip, one size
//! smaller so the course keeps the screen.
//!
//! In the air the flight data sits bottom left, the sticks bottom middle
//! like a radio's gimbals and the time and drone top left. The middle has a
//! small crosshair and a diamond on the race line ahead to follow the
//! track. On the pad, before arming and after a crash the view doesn't
//! matter, so a card in the middle says what is going on and the strip says
//! which keys get you going again.
//!
//! `V` turns the HUD off and on. Off leaves only what you have to act on.

use nalgebra::{Matrix4, Point3, Vector3, Vector4};

use crate::input::controls::StickState;
use crate::physics::drone::{DroneState, G};
use crate::render::font::{SMALL_HEIGHT, TINY_ADVANCE, TINY_HEIGHT};
use crate::render::framebuffer::{Color, Framebuffer};
use crate::render::terminal::RenderMode;
use crate::ui::kit::*;
use crate::world::procedural::Feature;

/// How long a notice such as "HUD OFF" or "TRACK 3" shows, s.
const NOTICE_TIME: f32 = 1.8;
/// How long ARMED stays up after the radio arms, s.
const ARMED_TIME: f32 = 1.2;
/// How long the drone's name stays lit after it changes, s.
const DRONE_FLASH: f32 = 1.5;
/// How quickly the g reading follows, s. Short enough to see a flip, long
/// enough that one physics step doesn't make it jump.
const G_SMOOTHING: f32 = 0.08;
/// Throttle that counts as leaving the pad.
const LAUNCH_THROTTLE: f32 = 0.02;
/// How far ahead along the race line the path marker sits, m. A gate
/// nearer than this takes it instead.
const LOOK_AHEAD: f32 = 14.0;
/// Further than this from the race line and the drone is off doing its own
/// thing, so the path marker goes away, m.
const LINE_RANGE: f32 = 20.0;
/// Rows of tiny text, top to top.
const LINE: i32 = TINY_HEIGHT + 2;

/// What the HUD keeps between frames: whether it shows, and telemetry the
/// physics doesn't hand out ready made.
pub struct HudState {
    pub visible: bool,
    /// A short message top middle, such as "HUD OFF" or "TRACK 3", and how
    /// long it has been up, s.
    notice: String,
    since_notice: f32,
    since_drone: f32,
    /// Velocity at the start of the frame and the physics time run since,
    /// for the acceleration.
    frame_velocity: Vector3<f32>,
    frame_time: f32,
    /// Speed going into the step that crashed, m/s.
    speed_before: f32,
    /// Smoothed load factor and the most since reset, g.
    g: f32,
    g_peak: f32,
    top_speed: f32,
    crash_speed: Option<f32>,
    /// Off the pad since the last reset, and for how long, s. The clock
    /// starts on takeoff, not at the reset.
    launched: bool,
    air_time: f32,
    was_armed: bool,
    since_armed: f32,
    /// Where the drone is along the race line, in line points about a
    /// metre apart, and how far from it, m.
    line_s: f32,
    line_off: f32,
}

impl HudState {
    pub fn new() -> Self {
        Self {
            visible: true,
            notice: String::new(),
            since_notice: NOTICE_TIME,
            since_drone: DRONE_FLASH,
            frame_velocity: Vector3::zeros(),
            frame_time: 0.0,
            speed_before: 0.0,
            g: 1.0,
            g_peak: 1.0,
            top_speed: 0.0,
            crash_speed: None,
            launched: false,
            air_time: 0.0,
            was_armed: true,
            since_armed: ARMED_TIME,
            line_s: 0.0,
            line_off: 0.0,
        }
    }

    /// Start over for a new flight. Whether it shows stays, and so do the
    /// flashes in progress.
    pub fn reset(&mut self) {
        *self = Self {
            visible: self.visible,
            notice: std::mem::take(&mut self.notice),
            since_notice: self.since_notice,
            since_drone: self.since_drone,
            ..Self::new()
        };
    }

    /// Drop any notice or drone highlight still showing. Their timers only
    /// run in flight, so without this one left up when leaving would come
    /// back at the start of the next flight.
    pub fn clear_notices(&mut self) {
        self.since_notice = NOTICE_TIME;
        self.since_drone = DRONE_FLASH;
    }

    pub fn toggle(&mut self) {
        self.visible = !self.visible;
        self.notify(if self.visible { "HUD ON" } else { "HUD OFF" });
    }

    /// Put up a short notice top middle. A new one replaces the last.
    pub fn notify(&mut self, text: impl Into<String>) {
        self.notice = text.into();
        self.since_notice = 0.0;
    }

    /// Light up the drone's name.
    pub fn drone_changed(&mut self) {
        self.since_drone = 0.0;
    }

    pub fn begin_frame(&mut self, drone: &DroneState) {
        self.frame_velocity = drone.velocity;
        self.frame_time = 0.0;
    }

    /// Call just before each physics step with the state that step starts
    /// from.
    pub fn physics_step(&mut self, drone: &DroneState, dt: f32) {
        if drone.crashed {
            return;
        }
        self.speed_before = drone.velocity.norm();
        self.frame_time += dt;
    }

    /// `armed` is whether the sticks fly the drone: always with the
    /// keyboard, after throttle down with a radio.
    pub fn end_frame(&mut self, drone: &DroneState, sticks: &StickState, armed: bool, line: &[Point3<f32>], frame_time: f32) {
        self.since_notice += frame_time;
        self.since_drone += frame_time;
        self.since_armed += frame_time;
        if armed && !self.was_armed {
            self.since_armed = 0.0;
        }
        self.was_armed = armed;
        if drone.crashed {
            if self.crash_speed.is_none() {
                self.crash_speed = Some(self.speed_before);
            }
            return;
        }
        self.follow_line(&drone.position, line);
        let speed = drone.velocity.norm();
        if armed && (sticks.throttle > LAUNCH_THROTTLE || speed > 0.5) {
            self.launched = true;
        }
        if self.launched {
            self.air_time += self.frame_time;
        }
        if self.frame_time > 0.0 {
            // What an accelerometer on the frame would feel: the change in
            // velocity plus the gravity it is holding off.
            let accel = (drone.velocity - self.frame_velocity) / self.frame_time;
            let load = (accel + Vector3::new(0.0, G, 0.0)).norm() / G;
            let k = 1.0 - (-self.frame_time / G_SMOOTHING).exp();
            self.g += (load - self.g) * k;
            if self.launched {
                self.g_peak = self.g_peak.max(self.g);
                self.top_speed = self.top_speed.max(speed);
            }
        }
    }

    /// Find the drone on the race line, looking near where it was last so a
    /// part of the loop that passes close by doesn't steal it.
    fn follow_line(&mut self, p: &Point3<f32>, line: &[Point3<f32>]) {
        let n = line.len() as i32;
        if n < 2 {
            return;
        }
        let here = self.line_s.floor() as i32;
        let near = closest(p, line, (here - 5)..(here + 40));
        let (s, d) = if near.1 < 12.0 { near } else { closest(p, line, 0..n) };
        self.line_s = s;
        self.line_off = d;
    }
}

/// The closest point to `p` on the line segments starting in `range`,
/// wrapping round, as a position along the line and a distance.
fn closest(p: &Point3<f32>, line: &[Point3<f32>], range: std::ops::Range<i32>) -> (f32, f32) {
    let n = line.len() as i32;
    let mut best = (0.0, f32::INFINITY);
    for i in range {
        let i = i.rem_euclid(n);
        let a = line[i as usize];
        let b = line[((i + 1) % n) as usize];
        let ab = b - a;
        let t = ((p - a).dot(&ab) / ab.norm_squared().max(1e-6)).clamp(0.0, 1.0);
        let d = (p - (a + ab * t)).norm();
        if d < best.1 {
            best = (i as f32 + t, d);
        }
    }
    best
}

fn sample(line: &[Point3<f32>], s: f32) -> Point3<f32> {
    let n = line.len() as f32;
    let s = s.rem_euclid(n);
    let i = s.floor() as usize;
    let a = line[i % line.len()];
    let b = line[(i + 1) % line.len()];
    a + (b - a) * (s - i as f32)
}

/// Where along the line the path marker goes for a drone at `s`: a fixed
/// way ahead, or the next gate if that is nearer. Between gates the line
/// climbs or drops to the next opening, so a point short of a gate is
/// rarely in line with it. The gate itself always is.
fn marker_s(s: f32, gates: &[(f32, Feature)], len: f32) -> f32 {
    let next = gates
        .iter()
        .map(|&(g, _)| (g - s).rem_euclid(len))
        // One just flown through counts as behind.
        .filter(|&d| d > 0.5)
        .fold(f32::INFINITY, f32::min);
    s + next.min(LOOK_AHEAD)
}

/// A radio's part in the flight.
#[derive(Clone, Copy)]
pub struct RadioArm {
    pub armed: bool,
    /// Throttle as the radio reads it now, 0 to 1, armed or not.
    pub throttle: f32,
    /// Whether the throttle has reported at all. Until it moves it reads
    /// zero without that counting as down.
    pub live: bool,
}

/// Everything the HUD shows.
pub struct HudView<'a> {
    pub hud: &'a HudState,
    pub drone: &'a DroneState,
    pub sticks: &'a StickState,
    /// The camera's projection times view, for the path marker.
    pub view_proj: &'a Matrix4<f32>,
    pub race_line: &'a [Point3<f32>],
    pub gates: &'a [(f32, Feature)],
    pub drone_label: &'a str,
    pub drone_summary: &'a str,
    /// Name of the connected radio, if any.
    pub controller: Option<&'a str>,
    /// Seconds since the radio came or went.
    pub radio_changed: f32,
    pub radio: Option<RadioArm>,
    pub render_mode: RenderMode,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Phase {
    Crashed,
    /// A radio is connected but the throttle hasn't been down yet.
    Disarmed,
    /// Reset and not off the ground yet.
    Pad,
    Flying,
}

impl HudView<'_> {
    fn phase(&self) -> Phase {
        if self.drone.crashed {
            Phase::Crashed
        } else if self.radio.is_some_and(|r| !r.armed) {
            Phase::Disarmed
        } else if !self.hud.launched {
            Phase::Pad
        } else {
            Phase::Flying
        }
    }

    /// The drone's name color: `lit` just after it changes, fading to
    /// `rest`.
    fn drone_color(&self, rest: Color, lit: Color) -> Color {
        let k = 1.0 - self.hud.since_drone / DRONE_FLASH;
        if k > 0.0 { rest.lerp(lit, k) } else { rest }
    }
}

/// Room round the edges, in units.
struct Frame {
    w: i32,
    h: i32,
    mx: i32,
    top: i32,
    bottom: i32,
    strip_y: i32,
}

pub fn render(fb: &mut Framebuffer, v: &HudView) {
    let (u, w, h) = units(fb, v.render_mode);
    let phase = v.phase();
    if phase == Phase::Crashed {
        // The view stops with the drone, so it steps back like the menu's.
        shade(fb, u, |_, _| 0.55);
    }
    let roomy = h >= 80;
    let edge = if roomy { 3 } else { 2 };
    let f = Frame {
        w,
        h,
        mx: if w >= 150 { 4 } else { 3 },
        top: edge,
        bottom: h - edge,
        strip_y: h - edge - TINY_HEIGHT,
    };
    let mut c = Canvas { fb, u };

    let instruments = phase == Phase::Flying && v.hud.visible;
    let mut chip_left = w / 3;
    let mut timer_end = 0;
    if instruments {
        // The marker goes over the crosshair, since flying the line puts
        // them in the same place.
        crosshair(&mut c, w / 2, h / 2);
        path_marker(&mut c, v, &f);
        flight_data(&mut c, v, &f);
        sticks(&mut c, v, &f);
        timer_end = timer(&mut c, v, &f);
        chip_left = timer_end + 6;
    }

    // The radio chip shows whenever anything else does, and always for a
    // moment after the radio comes or goes. Flying on the keyboard it says
    // nothing new, so it only shows on the cards.
    let cards = match phase {
        Phase::Flying => false,
        Phase::Pad => v.hud.visible,
        Phase::Disarmed | Phase::Crashed => true,
    };
    // The notice, top middle, fading out. On a narrow screen it starts after
    // the timer instead of running into it, and the radio chip keeps clear
    // of it.
    let notice = (v.hud.since_notice < NOTICE_TIME && !v.hud.notice.is_empty()).then(|| {
        let text = v.hud.notice.as_str();
        let tw = Size::Tiny.width(text);
        (text, ((w - tw) / 2).max(timer_end + 4), tw)
    });
    if let Some((_, x, tw)) = notice {
        chip_left = chip_left.max(x + tw + 6);
    }

    let fresh = v.radio_changed < RADIO_FLASH_TIME;
    let right = w - f.mx;
    if v.controller.is_some() && (instruments || cards) || fresh {
        radio_status(&mut c, Size::Tiny, v.controller, v.radio_changed, right, f.top, chip_left);
    } else if cards {
        let text = "○ KEYBOARD";
        chip(&mut c, Size::Tiny, text, DIM, DIM, right - Size::Tiny.width(text), f.top);
    }

    if cards {
        card(&mut c, v, &f, phase);
    }

    if let Some((text, x, tw)) = notice {
        let k = v.hud.since_notice / NOTICE_TIME;
        soften(&mut c, x, f.top, tw, TINY_HEIGHT, 0.5);
        c.tiny(text, x, f.top, ACCENT.lerp(LABEL, k * k));
    }
}

/// The time in the air, top left, minutes and seconds then dim tenths, and
/// the drone under it. Returns where the time ends.
fn timer(c: &mut Canvas, v: &HudView, f: &Frame) -> i32 {
    let t = v.hud.air_time;
    let whole = t as u32;
    let big = format!("{}:{:02}", whole / 60, whole % 60);
    let tenths = format!(".{}", (t.fract() * 10.0) as u32);
    let x = f.mx;
    let bw = text_width(&big);
    let line_w = bw + 1 + Size::Tiny.width(&tenths);
    let label_y = f.top + SMALL_HEIGHT + 3;
    let label_w = Size::Tiny.width(v.drone_label);
    soften(c, x, f.top, line_w.max(label_w), label_y + TINY_HEIGHT - f.top, 0.45);
    c.text(&big, x, f.top, ACCENT);
    c.tiny(&tenths, x + bw + 1, f.top + SMALL_HEIGHT - TINY_HEIGHT, ARROW);
    c.tiny(v.drone_label, x, label_y, v.drone_color(DETAIL, ACCENT));
    x + line_w
}

/// A small plus with an open middle, with a dark edge so it shows on sky.
/// It's drawn in half units, in pixels, so it stays small. Where a unit is
/// a single pixel it can't be halved, so it gets shorter arms instead.
fn crosshair(c: &mut Canvas, cx: i32, cy: i32) {
    let (p, arm, gap) = if c.u >= 2 { (c.u / 2, 3, 2) } else { (1, 2, 1) };
    // The middle of the unit at (cx, cy), in pixels.
    let (x0, y0) = (cx * c.u + (c.u - p) / 2, cy * c.u + (c.u - p) / 2);
    let bars = [
        (x0 - (gap + arm) * p, y0, arm * p, p),
        (x0 + (gap + 1) * p, y0, arm * p, p),
        (x0, y0 - (gap + arm) * p, p, arm * p),
        (x0, y0 + (gap + 1) * p, p, arm * p),
    ];
    let (fw, fh) = (c.fb.width as i32, c.fb.height as i32);
    for (x, y, w, h) in bars {
        for py in (y - p).max(0)..(y + h + p).min(fh) {
            for px in (x - p).max(0)..(x + w + p).min(fw) {
                let color = &mut c.fb.color[(py * fw + px) as usize];
                *color = color.scale(0.55);
            }
        }
    }
    for (x, y, w, h) in bars {
        crate::render::font::fill_rect(c.fb, x, y, w, h, SELECTED);
    }
}

/// A small diamond on the race line ahead, sitting in the next gate's
/// opening once that is close, or an arrow at the side of the screen when
/// the point is out of view.
fn path_marker(c: &mut Canvas, v: &HudView, f: &Frame) {
    let hud = v.hud;
    let line = v.race_line;
    if line.len() < 2 || hud.line_off > LINE_RANGE {
        return;
    }
    let p = sample(line, marker_s(hud.line_s, v.gates, line.len() as f32));
    let clip = v.view_proj * Vector4::new(p.x, p.y, p.z, 1.0);
    let in_front = clip.w > 0.1;
    let (w, h) = (f.w, f.h);
    let (x, y) = if in_front {
        let (nx, ny) = (clip.x / clip.w, clip.y / clip.w);
        (((nx * 0.5 + 0.5) * w as f32).round() as i32, ((0.5 - ny * 0.5) * h as f32).round() as i32)
    } else {
        (if clip.x < 0.0 { -1 } else { w }, h / 2)
    };
    let (top, bottom) = (f.top + SMALL_HEIGHT + 2, f.bottom - 6);
    if in_front && x >= f.mx + 3 && x <= w - f.mx - 3 {
        // Above or below the view the drone only has to pitch to see it, so
        // no arrow for that.
        if y >= top && y <= bottom {
            soften(c, x - 2, y - 2, 5, 5, 0.35);
            for (dy, dx) in [(-2, 0), (-1, -1), (-1, 1), (0, -2), (0, 2), (1, -1), (1, 1), (2, 0)] {
                c.fill(x + dx, y + dy, 1, 1, ACCENT);
            }
        }
        return;
    }
    // Off to a side or behind: an arrow on the side to turn toward, at its
    // height but kept near the middle band so it doesn't hide in a corner.
    let ay = y.clamp(h * 3 / 10, h * 7 / 10) - 2;
    let toward_right = x >= w / 2;
    let ax = if toward_right { w - f.mx - ARROW_W } else { f.mx };
    soften(c, ax, ay, ARROW_W, 5, 0.4);
    c.arrow(ax, ay, toward_right, ACCENT);
}

/// One number line: a label, the value right aligned and its unit.
struct Reading {
    label: &'static str,
    value: String,
    unit: &'static str,
    color: Color,
}

fn reading(label: &'static str, value: String, unit: &'static str) -> Reading {
    Reading { label, value, unit, color: VALUE }
}

/// Characters kept for a value, so digits stay put as they change.
const VALUE_CHARS: i32 = 4;
const LABEL_GAP: i32 = 3;
const UNIT_GAP: i32 = 3;

/// One decimal, or none from 100 up so it keeps its width.
fn one(x: f32) -> String {
    if x.abs() < 99.95 { format!("{x:.1}") } else { format!("{x:.0}") }
}

fn readings_width() -> i32 {
    let a = TINY_ADVANCE;
    (3 * a - 1) + LABEL_GAP + (VALUE_CHARS * a - 1) + UNIT_GAP + (3 * a - 1)
}

fn draw_readings(c: &mut Canvas, rows: &[Reading], x: i32, y: i32) {
    let a = TINY_ADVANCE;
    let value_x = x + 3 * a - 1 + LABEL_GAP;
    let unit_x = value_x + VALUE_CHARS * a - 1 + UNIT_GAP;
    for (i, r) in rows.iter().enumerate() {
        let y = y + i as i32 * LINE;
        c.tiny(r.label, x, y, LABEL);
        let pad = (VALUE_CHARS - r.value.chars().count() as i32).max(0);
        c.tiny(&r.value, value_x + pad * a, y, r.color);
        c.tiny(r.unit, unit_x, y, DIM);
    }
}

/// Throttle, speed, altitude and g, bottom left.
fn flight_data(c: &mut Canvas, v: &HudView, f: &Frame) {
    let d = v.drone;
    let mut thr = reading("THR", format!("{:.0}", v.sticks.throttle * 100.0), "%");
    if v.sticks.throttle >= 0.995 {
        thr.color = ACCENT;
    }
    let mut g = reading("ACC", format!("{:.1}", v.hud.g), "G");
    if v.hud.g >= 4.0 {
        g.color = ACCENT;
    }
    let rows = [thr, reading("SPD", one(d.velocity.norm()), "M/S"), reading("ALT", one(d.position.y), "M"), g];
    let height = rows.len() as i32 * LINE - 2;
    let y = f.bottom - height;
    soften(c, f.mx, y, readings_width(), height, 0.45);
    draw_readings(c, &rows, f.mx, y);
}

/// The two sticks side by side in the bottom middle, mode 2 as on the setup
/// screen.
fn sticks(c: &mut Canvas, v: &HudView, f: &Frame) {
    let g = if f.h >= 100 { 13 } else if f.h >= 70 { 11 } else { 9 };
    let gap = 3;
    let width = 2 * g + gap;
    // Moved over to clear the flight data on a narrow screen.
    let x = ((f.w - width) / 2).max(f.mx + readings_width() + 5);
    if x + width > f.w - f.mx {
        return;
    }
    let y = f.bottom - g;
    soften(c, x, y, width, g, 0.4);
    let s = v.sticks;
    let live = v.radio.is_none_or(|r| r.armed);
    // Pitch forward reads negative.
    stick_box(c, x, y, g, (s.yaw, s.throttle * 2.0 - 1.0), live);
    stick_box(c, x + g + gap, y, g, (s.roll, -s.pitch), live);
}

/// One stick in a square box `g` units across.
fn stick_box(c: &mut Canvas, x: i32, y: i32, g: i32, xy: (f32, f32), live: bool) {
    c.shade(x, y, g, g, 0.6);
    let mid = g / 2;
    c.fill(x + mid, y + 1, 1, g - 2, CROSS);
    c.fill(x + 1, y + mid, g - 2, 1, CROSS);
    c.outline(x, y, g, g, FRAME);
    let dot = 2;
    let reach = (mid - dot) as f32;
    let px = x + mid + (xy.0.clamp(-1.0, 1.0) * reach).round() as i32;
    let py = y + mid - (xy.1.clamp(-1.0, 1.0) * reach).round() as i32;
    c.fill(px - dot / 2, py - dot / 2, dot, dot, if live { VALUE } else { DIM });
}

/// Parts of the card that can be left out when it doesn't fit.
#[derive(Clone, Copy)]
enum Part {
    Stats,
    Lines,
    Keys,
}

/// A hint in the strip: which side and how much it matters, lower first.
struct StripKey {
    hint: Hint,
    right: bool,
    rank: u8,
}

fn key(cap: &str, label: &str, right: bool, rank: u8) -> StripKey {
    StripKey { hint: hint(cap, label), right, rank }
}

/// The card in the middle for when the drone isn't flying, and the key
/// strip along the bottom.
fn card(c: &mut Canvas, v: &HudView, f: &Frame, phase: Phase) {
    let radio = v.radio.is_some();
    // Each line comes in a few lengths, longest first.
    let mut lines: Vec<(Vec<String>, Color)> = Vec::new();
    let mut meter = None;
    let mut stats: Vec<Reading> = Vec::new();
    let mut drop_order = [Part::Stats, Part::Lines, Part::Keys];
    let (title, title_color, keys) = match phase {
        Phase::Crashed => {
            let hit = v.hud.crash_speed.unwrap_or(0.0);
            lines.push((vec![format!("HIT AT {hit:.1} M/S"), format!("{hit:.1} M/S")], SELECTED));
            stats = vec![
                Reading { color: DETAIL, ..air_time(v.hud.air_time) },
                Reading { color: DETAIL, ..reading("TOP", one(v.hud.top_speed), "M/S") },
                Reading { color: DETAIL, ..reading("MAX", format!("{:.1}", v.hud.g_peak), "G") },
            ];
            let keys = vec![key("R", "RESET", false, 0), key("N", "NEXT DRONE", false, 2), key("ESC", "MENU", true, 1)];
            ("CRASHED".to_string(), ALERT, keys)
        }
        Phase::Disarmed => {
            let ask = match v.radio {
                Some(r) if !r.live => vec!["MOVE THE THROTTLE, THEN DOWN".into(), "THROTTLE UP AND DOWN".into()],
                _ => vec!["THROTTLE DOWN TO ARM".into(), "THROTTLE DOWN".into()],
            };
            lines.push((ask, SELECTED));
            meter = v.radio.map(|r| r.throttle);
            drop_order = [Part::Lines, Part::Keys, Part::Stats];
            // The card already says what arms it, so the way out stays.
            let keys = vec![key("THR ↓", "ARM", false, 1), key("N", "DRONE", false, 2), key("ESC", "MENU", true, 0)];
            ("DISARMED".to_string(), ACCENT, keys)
        }
        Phase::Pad | Phase::Flying => {
            let summary = v.drone_summary;
            let first = summary.split("  ").next().unwrap_or(summary);
            lines.push((vec![summary.into(), first.into()], DETAIL));
            let k = 1.0 - v.hud.since_armed / ARMED_TIME;
            let (title, color) = if radio && k > 0.0 {
                ("ARMED".to_string(), ACCENT.lerp(RADIO_ON, k))
            } else {
                (v.drone_label.to_string(), v.drone_color(ACCENT, SELECTED))
            };
            let mut keys = if radio {
                vec![key("THR ↑", "TAKE OFF", false, 1)]
            } else {
                vec![key("WASD", "THR YAW", false, 1), key("IJKL", "PIT ROL", false, 1)]
            };
            keys.extend([key("N", "DRONE", false, 2), key("V", "HUD", true, 3), key("ESC", "MENU", true, 0)]);
            (title, color, keys)
        }
    };

    // The strip: what gets you going on the left, the way out on the right.
    let room = f.w - 2 * f.mx;
    let size = Size::Tiny;
    let mut keys = keys;
    let side = |keys: &[StripKey], right: bool| -> Vec<Hint> {
        keys.iter().filter(|k| k.right == right).map(|k| k.hint.clone()).collect()
    };
    let strip_width = |keys: &[StripKey]| {
        let (l, r) = (side(keys, false), side(keys, true));
        let gap = if l.is_empty() || r.is_empty() { 0 } else { 12 };
        hints_width_in(size, &l) + gap + hints_width_in(size, &r)
    };
    // Keys that don't fit the strip move up into the card, most important
    // first, as many as fit across.
    let mut spill: Vec<StripKey> = Vec::new();
    while strip_width(&keys) > room && !keys.is_empty() {
        let worst = keys.iter().map(|k| k.rank).max().unwrap_or(0);
        let i = keys.iter().rposition(|k| k.rank == worst).unwrap_or(0);
        spill.push(keys.remove(i));
    }
    spill.sort_by_key(|k| k.rank);
    let mut card_keys: Vec<Hint> = Vec::new();
    for k in spill {
        card_keys.push(k.hint);
        if hints_width_in(size, &card_keys) > room {
            card_keys.pop();
        }
    }
    let (left, right) = (side(&keys, false), side(&keys, true));
    let y = f.strip_y;
    let left_w = hints_width_in(size, &left);
    let right_w = hints_width_in(size, &right);
    if !left.is_empty() {
        soften(c, f.mx, y, left_w, TINY_HEIGHT, 0.4);
        draw_hints_in(c, size, &left, f.mx, y);
    }
    if !right.is_empty() {
        soften(c, f.w - f.mx - right_w, y, right_w, TINY_HEIGHT, 0.4);
        draw_hints_in(c, size, &right, f.w - f.mx - right_w, y);
    }

    // The card goes between the chip and the strip, a little above the
    // middle of that. When it is too tall, parts go in `drop_order`.
    let mut lines: Vec<(String, Color)> = lines
        .into_iter()
        .filter_map(|(variants, color)| variants.into_iter().find(|t| size.width(t) <= room).map(|t| (t, color)))
        .collect();
    let top = f.top + TINY_HEIGHT + 3;
    let space = y - 4 - top;
    let height = |lines: usize, stats: usize, keys: bool| {
        let mut h = SMALL_HEIGHT;
        if lines > 0 {
            h += 5 + lines as i32 * LINE - 2;
        }
        if meter.is_some() {
            h += 5 + 5;
        }
        if stats > 0 {
            h += 5 + stats as i32 * LINE - 2;
        }
        if keys {
            h += 7 + TINY_HEIGHT;
        }
        h
    };
    let mut show_keys = !card_keys.is_empty();
    for part in drop_order {
        while height(lines.len(), stats.len(), show_keys) > space {
            match part {
                Part::Stats if !stats.is_empty() => stats.truncate(stats.len() - 1),
                Part::Lines if !lines.is_empty() => lines.truncate(lines.len() - 1),
                Part::Keys if show_keys => show_keys = false,
                _ => break,
            }
        }
    }
    let body_h = height(lines.len(), stats.len(), show_keys);
    let y0 = top + (space - body_h).max(0) * 2 / 5;
    let title_w = spaced_width(&title);
    let stats_w = if stats.is_empty() { 0 } else { readings_width() };
    let meter_w = if meter.is_some() { METER_W } else { 0 };
    let keys_w = if show_keys { hints_width_in(size, &card_keys) } else { 0 };
    let card_w = lines.iter().map(|(t, _)| size.width(t)).chain([title_w, stats_w, meter_w, keys_w]).max().unwrap_or(0);
    soften(c, (f.w - card_w) / 2, y0, card_w, body_h, 0.5);

    c.spaced(&title, (f.w - title_w) / 2, y0, title_color);
    let mut y = y0 + SMALL_HEIGHT;
    if !lines.is_empty() {
        y += 5;
        for (text, color) in &lines {
            c.tiny(text, (f.w - size.width(text)) / 2, y, *color);
            y += LINE;
        }
        y -= 2;
    }
    if let Some(t) = meter {
        throttle_meter(c, t, (f.w - METER_W) / 2, y + 5);
        y += 5 + 5;
    }
    if !stats.is_empty() {
        draw_readings(c, &stats, (f.w - stats_w) / 2, y + 5);
        y += 5 + stats.len() as i32 * LINE - 2;
    }
    if show_keys {
        draw_hints_in(c, size, &card_keys, (f.w - keys_w) / 2, y + 7);
    }
}

/// Time in the air as seconds, or minutes and seconds past a minute, so it
/// fits the value column.
fn air_time(t: f32) -> Reading {
    if t < 59.95 {
        reading("AIR", format!("{t:.1}"), "S")
    } else {
        let s = t as u32;
        reading("AIR", format!("{}:{:02}", s / 60, s % 60), "MIN")
    }
}

const METER_BAR: i32 = 36;
const METER_W: i32 = METER_BAR + 3 + 4 * TINY_ADVANCE - 1;

/// The radio's throttle as a bar with a notch where it arms, from `x`.
fn throttle_meter(c: &mut Canvas, throttle: f32, x: i32, y: i32) {
    let bar = METER_BAR;
    let low = throttle < 0.05;
    c.shade(x, y, bar, 5, 0.6);
    c.outline(x, y, bar, 5, FRAME);
    let fill = (throttle.clamp(0.0, 1.0) * (bar - 2) as f32).round() as i32;
    let color = if low { RADIO_ON } else { ACCENT };
    if fill > 0 {
        c.fill(x + 1, y + 1, fill, 3, color);
    }
    // The arming line at 5%.
    let notch = x + 1 + ((bar - 2) as f32 * 0.05).round() as i32;
    c.fill(notch, y - 1, 1, 7, SELECTED);
    let pct = format!("{:>3.0}%", throttle * 100.0);
    c.tiny(&pct, x + bar + 3, y, if low { RADIO_ON } else { SELECTED });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v_turns_it_off_and_on_and_reset_keeps_that() {
        let mut hud = HudState::new();
        assert!(hud.visible);
        hud.toggle();
        assert!(!hud.visible);
        hud.reset();
        assert!(!hud.visible);
        hud.toggle();
        assert!(hud.visible);
    }

    #[test]
    fn path_marker_stops_at_the_next_gate() {
        let gates = [(30.0, Feature::Gate), (60.0, Feature::Raised)];
        // Far from a gate it runs a fixed way ahead.
        assert_eq!(marker_s(0.0, &gates, 100.0), LOOK_AHEAD);
        // Closer than that it sits on the gate, until the drone is through.
        assert_eq!(marker_s(20.0, &gates, 100.0), 30.0);
        assert_eq!(marker_s(29.8, &gates, 100.0), 29.8 + LOOK_AHEAD);
        // Round the end of the loop to the first gate.
        let gates = [(5.0, Feature::Gate), (60.0, Feature::Raised)];
        assert_eq!(marker_s(95.0, &gates, 100.0), 105.0);
    }

    #[test]
    fn closest_finds_the_drone_along_the_line() {
        let line: Vec<Point3<f32>> = (0..10).map(|i| Point3::new(i as f32, 1.0, 0.0)).collect();
        let (s, d) = closest(&Point3::new(4.5, 1.0, 2.0), &line, 0..10);
        assert!((s - 4.5).abs() < 1e-4 && (d - 2.0).abs() < 1e-4);
    }
}
