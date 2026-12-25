//! The controller setup screen: instructions for the current step, the two
//! sticks drawn live and every channel the radio reports.

use std::collections::BTreeMap;

use crate::input::controls::StickState;
use crate::input::setup::{Control, Step, Wizard};
use crate::render::font;
use crate::render::framebuffer::{Color, Framebuffer};

const BACKGROUND: Color = Color::new(10, 10, 25);
const TITLE: Color = Color::new(255, 200, 50);
const ASK: Color = Color::new(255, 255, 120);
const TEXT: Color = Color::new(200, 200, 220);
const HINT: Color = Color::new(110, 110, 140);
const FRAME: Color = Color::new(90, 90, 120);
const CROSS: Color = Color::new(40, 40, 60);
const DOT: Color = Color::new(80, 220, 255);
const DOT_IDLE: Color = Color::new(70, 70, 95);
const BAR: Color = Color::new(110, 110, 140);
const BAR_MOVING: Color = Color::new(255, 220, 60);
const BAR_FOUND: Color = Color::new(80, 230, 120);

/// What the connected radio reports.
pub struct Radio<'a> {
    /// Every channel's value by event code.
    pub channels: &'a BTreeMap<u32, f32>,
    /// The sticks through the saved mapping.
    pub saved: StickState,
    /// The sticks through what the wizard has found so far.
    pub found: StickState,
}

pub fn render(fb: &mut Framebuffer, wizard: &Wizard, radio: Option<&Radio>) {
    fb.color.fill(BACKGROUND);
    let w = fb.width as i32;
    let h = fb.height as i32;
    if w < 32 || h < 32 {
        return;
    }
    let scale = (w as u32 / 400).clamp(1, 3);
    let ch = 8 * scale as i32;
    let line_h = ch + (ch / 4).max(2);
    let centered = |text: &str| (w - text.len() as i32 * ch) / 2;

    let (heading, ask) = match wizard.step {
        Step::Connect => ("CONNECT YOUR RADIO", "USB JOYSTICK MODE"),
        Step::Ready => ("THROTTLE DOWN", "STICKS CENTERED"),
        Step::Find(Control::Throttle) => ("1/4 THROTTLE", "FULL UP THEN BACK DOWN"),
        Step::Find(Control::Yaw) => ("2/4 YAW", "FULL RIGHT THEN LET GO"),
        Step::Find(Control::Pitch) => ("3/4 PITCH", "FULL FORWARD THEN LET GO"),
        Step::Find(Control::Roll) => ("4/4 ROLL", "FULL RIGHT THEN LET GO"),
        Step::Review => ("ALL FOUND", "CHECK THE STICKS"),
    };
    let hint = match wizard.step {
        Step::Connect => "ESC BACK",
        Step::Ready => "ENTER START  ESC BACK",
        Step::Find(_) => "ESC CANCEL",
        Step::Review => "ENTER SAVE  R REDO",
    };

    let mut y = ch / 2;
    font::draw_string(fb, "CONTROLLER SETUP", centered("CONTROLLER SETUP"), y, TITLE, None, scale);
    y += line_h + ch / 2;
    font::draw_string(fb, heading, centered(heading), y, TEXT, None, scale);
    y += line_h;
    font::draw_string(fb, ask, centered(ask), y, ASK, None, scale);
    y += line_h + ch / 2;
    let hint_y = h - ch - ch / 2;
    font::draw_string(fb, hint, centered(hint), hint_y, HINT, None, scale);

    let Some(radio) = radio else { return };

    // The sticks as they read now. While looking, only what is found so far
    // moves. Before starting, the saved mapping shows, so a pilot can see
    // whether it needs redoing at all.
    let (sticks, live) = match wizard.step {
        Step::Ready | Step::Connect => (&radio.saved, [true; 4]),
        _ => (&radio.found, wizard.found.map(|f| f.is_some())),
    };

    // Two gimbals side by side on the left, channel bars on the right.
    let area_h = hint_y - ch / 2 - y;
    let list_chars = 12;
    let list_w = list_chars * ch;
    let gap = ch;
    let g = ((w - list_w - gap * 4) / 2).min(area_h).min(h / 2);
    if g < 12 {
        return;
    }
    let total_w = g * 2 + gap * 3 + list_w;
    let x0 = (w - total_w) / 2;
    let gy = y + (area_h - g) / 2;
    // Mode 2: throttle and yaw on the left, pitch and roll on the right.
    // Pitch forward reads negative and should draw up.
    gimbal(fb, x0, gy, g, sticks.yaw, sticks.throttle * 2.0 - 1.0, live[1] || live[0]);
    gimbal(fb, x0 + g + gap, gy, g, sticks.roll, -sticks.pitch, live[2] || live[3]);
    channel_list(fb, wizard, radio.channels, x0 + g * 2 + gap * 3, y, area_h, scale);
}

/// A stick drawn as a square with a dot. `x` and `y` run -1 to 1, y up.
fn gimbal(fb: &mut Framebuffer, left: i32, top: i32, size: i32, x: f32, y: f32, live: bool) {
    let mid = size / 2;
    font::fill_rect(fb, left + mid, top, 1, size, CROSS);
    font::fill_rect(fb, left, top + mid, size, 1, CROSS);
    outline(fb, left, top, size, size, FRAME);
    let dot = (size / 10).max(2);
    let reach = (mid - dot) as f32;
    let px = left + mid + (x.clamp(-1.0, 1.0) * reach) as i32;
    let py = top + mid - (y.clamp(-1.0, 1.0) * reach) as i32;
    font::fill_rect(fb, px - dot / 2, py - dot / 2, dot, dot, if live { DOT } else { DOT_IDLE });
}

fn outline(fb: &mut Framebuffer, x: i32, y: i32, w: i32, h: i32, color: Color) {
    font::fill_rect(fb, x, y, w, 1, color);
    font::fill_rect(fb, x, y + h - 1, w, 1, color);
    font::fill_rect(fb, x, y, 1, h, color);
    font::fill_rect(fb, x + w - 1, y, 1, h, color);
}

/// Each channel the radio has reported, as many as fit, numbered in code
/// order, with a bar
/// for its value and the control it was found for.
fn channel_list(
    fb: &mut Framebuffer,
    wizard: &Wizard,
    channels: &BTreeMap<u32, f32>,
    x: i32,
    top: i32,
    height: i32,
    scale: u32,
) {
    let ch = 8 * scale as i32;
    let line_h = ch + (ch / 4).max(2);
    let rows = ((height / line_h).max(1) as usize).min(channels.len());
    let top = top + (height - rows as i32 * line_h) / 2;
    let bar_x = x + 4 * ch;
    let bar_w = 4 * ch;
    for (i, (&code, &value)) in channels.iter().take(rows).enumerate() {
        let y = top + i as i32 * line_h;
        let found = wizard.control_of(code);
        let color = if wizard.candidate == Some(code) {
            BAR_MOVING
        } else if found.is_some() {
            BAR_FOUND
        } else {
            BAR
        };
        font::draw_string(fb, &format!("CH{}", i + 1), x, y, TEXT, None, scale);
        outline(fb, bar_x, y, bar_w, ch, FRAME);
        let mid = bar_x + bar_w / 2;
        let reach = (value.clamp(-1.0, 1.0) * (bar_w / 2 - 1) as f32) as i32;
        let (from, len) = if reach < 0 { (mid + reach, -reach) } else { (mid, reach) };
        font::fill_rect(fb, from, y + 1, len.max(1), ch - 2, color);
        if let Some(control) = found {
            font::draw_string(fb, control.short(), bar_x + bar_w + ch / 2, y, BAR_FOUND, None, scale);
        }
    }
}
