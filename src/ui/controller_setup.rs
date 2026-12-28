//! The radio setup screen, in the same look as the menu: the step and what
//! to do on the left, the two sticks drawn live under it and the channels
//! the radio reports on the right. On a small terminal the channels become
//! a row of thin upright bars beside the sticks.

use std::collections::BTreeMap;

use crate::input::controls::StickState;
use crate::input::setup::{Control, Step, Wizard};
use crate::render::font::SMALL_ADVANCE;
use crate::render::framebuffer::{Color, Framebuffer};
use crate::render::terminal::RenderMode;
use crate::ui::kit::*;

/// A channel nobody has claimed yet.
const BAR: Color = Color::new(96, 124, 168);

/// How long a stick stays lit after it is found, s.
const FOUND_FLASH: f32 = 0.8;

/// What the connected radio reports.
pub struct Radio<'a> {
    /// Every channel's value by event code.
    pub channels: &'a BTreeMap<u32, f32>,
    /// The sticks through the saved mapping.
    pub saved: StickState,
    /// The sticks through what the wizard has found so far.
    pub found: StickState,
}

/// When each stick was found, so it can light up for a moment.
pub struct SetupFlash {
    had: [bool; 4],
    age: [f32; 4],
}

impl SetupFlash {
    pub fn new() -> Self {
        Self { had: [false; 4], age: [FOUND_FLASH; 4] }
    }

    pub fn tick(&mut self, dt: f32, wizard: &Wizard) {
        for i in 0..4 {
            let has = wizard.found[i].is_some();
            if has && !self.had[i] {
                self.age[i] = 0.0;
            }
            self.had[i] = has;
            self.age[i] = (self.age[i] + dt).min(FOUND_FLASH);
        }
    }

    /// How lit the stick is, 1 just found down to 0.
    fn glow(&self, control: Control) -> f32 {
        1.0 - self.age[control as usize] / FOUND_FLASH
    }
}

/// Everything the setup screen shows.
pub struct SetupView<'a> {
    pub wizard: &'a Wizard,
    pub radio: Option<Radio<'a>>,
    /// Name of the connected radio, if any.
    pub controller: Option<&'a str>,
    /// Seconds since the radio came or went.
    pub radio_changed: f32,
    /// Whether the hints should name radio controls rather than keys.
    pub radio_hints: bool,
    pub flash: &'a SetupFlash,
    pub render_mode: RenderMode,
}

/// Which way the asked stick has to go, drawn as an arrow in its box.
#[derive(Clone, Copy, PartialEq)]
enum Push {
    Up,
    Right,
}

/// Every step, for measuring the prompts.
const ALL_STEPS: [Step; 7] = [
    Step::Connect,
    Step::Ready,
    Step::Find(Control::Throttle),
    Step::Find(Control::Yaw),
    Step::Find(Control::Pitch),
    Step::Find(Control::Roll),
    Step::Review,
];

/// Where things go down the screen, units.
#[derive(Clone, Copy)]
struct Rows {
    strip_y: i32,
    bottom: i32,
    title_y: i32,
    steps_y: i32,
    prompt_y: i32,
    content_y: i32,
}

/// Smallest stick box worth drawing, units.
const MIN_STICK: i32 = 10;
/// Largest stick box over text in `font`, units. Past this the boxes
/// outgrow the text around them on a big screen.
fn max_stick(font: Size) -> i32 {
    match font {
        Size::Small => 40,
        Size::Tiny => 24,
    }
}

/// The two lines that say what to do now. Each fits in 15 characters so it
/// sits beside the channel list.
fn prompt(step: Step) -> [&'static str; 2] {
    match step {
        Step::Connect => ["PLUG IN A RADIO", "SET TO JOYSTICK"],
        Step::Ready => ["THROTTLE DOWN", "STICKS CENTERED"],
        Step::Find(Control::Throttle) => ["THROTTLE TO TOP", "THEN BACK DOWN"],
        Step::Find(Control::Yaw) => ["YAW FULL RIGHT", "THEN LET GO"],
        Step::Find(Control::Pitch) => ["PITCH FORWARD", "THEN LET GO"],
        Step::Find(Control::Roll) => ["ROLL FULL RIGHT", "THEN LET GO"],
        Step::Review => ["ALL FOUND", "CHECK STICKS"],
    }
}

pub fn render(fb: &mut Framebuffer, view: &SetupView) {
    let (u, w, h, font) = menu_units(fb, view.render_mode);
    if w < 48 || h < 40 {
        shade(fb, u, |_, _| SHADE_TEXT);
        return;
    }
    let wizard = view.wizard;
    let sp = Space::new(font);
    let x0k = (sp.kitty(w) / 12).clamp(8, 24);
    let x0 = sp.of(x0k);
    let right = w - sp.of(x0k.min(16));

    // Down the left: title, the four sticks as steps, then what to do. The
    // roomy layout gives the title its own line and more air round it all,
    // as long as the sticks still fit under it.
    let title = "RADIO";
    let layout = |roomy: bool, size: Size| {
        let pick = |a: i32, b: i32| sp.of(if roomy { a } else { b });
        let strip_y = h - font.height() - pick(4, 2);
        let bottom = strip_y - pick(5, 3);
        let title_y = pick(7, 1);
        let steps_y = if roomy { title_y + font.title_height() + sp.of(10) } else { title_y };
        let prompt_y = steps_y + size.height() + pick(6, 2);
        let content_y = prompt_y + 2 * (size.height() + 2) + pick(7, 2);
        Rows { strip_y, bottom, title_y, steps_y, prompt_y, content_y }
    };
    let sticks_fit = |rows: Rows| rows.bottom - rows.content_y >= MIN_STICK;
    let roomy = sp.kitty(h) >= 80 && sticks_fit(layout(true, Size::Tiny));
    // The steps, the prompt and the channels in the screen's font if they
    // fit with room for the sticks under them, otherwise in the tiny one.
    let widest_prompt = ALL_STEPS.iter().flat_map(|&s| prompt(s)).map(|t| Size::Small.width(t)).max().unwrap_or(0);
    let small_fits = x0 + widest_prompt <= right && sticks_fit(layout(roomy, Size::Small));
    let size = if font == Size::Small && small_fits { Size::Small } else { Size::Tiny };
    let Rows { strip_y, bottom, title_y, steps_y, prompt_y, content_y } = layout(roomy, size);
    let max_stick = max_stick(font);
    // The channel list goes down the right when there is room for it beside
    // the steps and the prompt.
    let text_w = ALL_STEPS.iter().flat_map(|&s| prompt(s)).map(|t| size.width(t)).max().unwrap_or(0).max(steps_width(size));
    let list_x = right - list_w(size);
    let wide = w >= 170 && roomy && x0 + text_w + sp.of(8) <= list_x;

    // The flyby stays, dimmed all over since the channels reach across,
    // and darker at the top and bottom edges like the menu.
    let fade_top = strip_y - sp.of(14);
    let band_bottom = steps_y + size.height() + sp.of(4);
    let fade = sp.of(12) as f32;

    // With the title on its own line and room to spare under the biggest
    // sticks, the steps, the prompt and the sticks move down to the middle
    // of that room, like the menu's rows.
    let shift = if roomy { (bottom - content_y - max_stick).max(0) / 2 } else { 0 };
    let (steps_y, prompt_y, content_y) = (steps_y + shift, prompt_y + shift, content_y + shift);
    shade(fb, u, |_, y| {
        let mut f = SHADE_TEXT;
        if y > fade_top {
            f *= 1.0 - SHADE_STRIP * ((y - fade_top) as f32 / fade).min(1.0);
        }
        if y < band_bottom {
            f *= 1.0 - SHADE_BAND * ((band_bottom - y) as f32 / fade).min(1.0);
        }
        f
    });

    let mut c = Canvas { fb, u };
    let mut status_left = x0;
    if roomy {
        c.heading(font, title, x0, title_y, ACCENT);
        status_left = x0 + font.title_width(title) + sp.of(10);
    }
    let steps_right = draw_steps(&mut c, view, x0, steps_y, size);
    if !roomy {
        status_left = steps_right + sp.of(10);
    }
    radio_status(&mut c, font, view.controller, view.radio_changed, right, title_y + 1, status_left);

    let [ask, then] = prompt(wizard.step);
    let ask_color = if wizard.step == Step::Review { RADIO_ON } else { SELECTED };
    c.write(size, ask, x0, prompt_y, ask_color);
    c.write(size, then, x0, prompt_y + size.height() + 2, DETAIL);

    // The sticks as they read now. While looking, only what is found so far
    // moves. Before starting, the saved mapping shows, so a pilot can see
    // whether it needs redoing at all.
    let empty = BTreeMap::new();
    let resting = StickState::default();
    let (sticks, live, channels) = match &view.radio {
        Some(r) => match wizard.step {
            Step::Ready | Step::Connect => (&r.saved, [true; 4], r.channels),
            _ => (&r.found, wizard.found.map(|f| f.is_some()), r.channels),
        },
        None => (&resting, [false; 4], &empty),
    };
    let asked = match wizard.step {
        Step::Find(control) => Some(control),
        _ => None,
    };
    let push = |side: [Control; 2]| match asked {
        Some(c) if c == side[0] => Some(Push::Up),
        Some(c) if c == side[1] => Some(Push::Right),
        _ => None,
    };
    let glow = |side: [Control; 2]| view.flash.glow(side[0]).max(view.flash.glow(side[1]));
    // Mode 2: throttle and yaw on the left, pitch and roll on the right.
    // Throttle reads 0 to 1 and pitch forward reads negative, both drawn up.
    let left_stick = [Control::Throttle, Control::Yaw];
    let right_stick = [Control::Pitch, Control::Roll];
    let left_xy = (sticks.yaw, sticks.throttle * 2.0 - 1.0);
    let right_xy = (sticks.roll, -sticks.pitch);
    let left_live = live[0] || live[1];
    let right_live = live[2] || live[3];
    let gap = sp.of(if roomy { 8 } else { 5 });

    if wide {
        // Channels in a list down the right, from the steps line to the
        // bottom. Sticks under the prompt on the left.
        let g = (bottom - content_y).min((list_x - sp.of(8) - x0 - gap) / 2).clamp(0, max_stick);
        if g >= 12 {
            gimbal(&mut c, x0, content_y, g, left_xy, left_live, push(left_stick), glow(left_stick));
            gimbal(&mut c, x0 + g + gap, content_y, g, right_xy, right_live, push(right_stick), glow(right_stick));
        }
        channel_list(&mut c, view, channels, list_x, steps_y, bottom, size);
    } else {
        // Sticks and a row of upright channel bars side by side.
        // Bars six units apart leave room for a letter under each. If that
        // squeezes the sticks too small, the bars close up instead.
        let g_max = bottom - content_y;
        let n = (channels.len() as i32).max(1);
        let room = right - x0 - 2 * gap;
        let mut col = 6;
        if (room - n * col) / 2 < 16.min(g_max) {
            col = ((room - 2 * 16.min(g_max)) / n).clamp(3, 6);
        }
        let g = g_max.min((room - n * col) / 2).clamp(0, max_stick);
        if g >= MIN_STICK {
            gimbal(&mut c, x0, content_y, g, left_xy, left_live, push(left_stick), glow(left_stick));
            gimbal(&mut c, x0 + g + gap, content_y, g, right_xy, right_live, push(right_stick), glow(right_stick));
        }
        let mixer_x = x0 + 2 * g + 2 * gap;
        channel_bars(&mut c, view, channels, mixer_x, content_y, right, bottom, size);
    }

    // Keys along the bottom: what this step wants on the left, the way out
    // on the right.
    let pick = if view.radio_hints { "SWITCH" } else { "ENTER" };
    let (actions, back) = match wizard.step {
        Step::Connect => (vec![], hint("ESC", "BACK")),
        Step::Ready => (vec![hint(pick, "START")], hint("ESC", "BACK")),
        Step::Find(_) => (vec![], hint("ESC", "CANCEL")),
        Step::Review => (vec![hint(pick, "SAVE"), hint("R", "REDO")], hint("ESC", "BACK")),
    };
    let back = vec![back];
    let back_w = hints_width_in(font, &back);
    if actions.is_empty() {
        draw_hints_in(&mut c, font, &back, x0, strip_y);
    } else {
        let mut x = x0;
        for h in &actions {
            if x + hint_width_in(font, h) > right {
                break;
            }
            draw_hint_in(&mut c, font, h, x, strip_y);
            x += hint_width_in(font, h) + hint_gap(font);
        }
        if x + 3 + back_w <= right {
            draw_hints_in(&mut c, font, &back, right - back_w, strip_y);
        }
    }
}

/// How wide `draw_steps` draws in `size`.
fn steps_width(size: Size) -> i32 {
    Control::ALL.into_iter().map(|c| size.width(c.short())).sum::<i32>() + 3 * (size.advance() + 1)
}

/// THR YAW PIT ROL across, found ones green, the one being looked for in
/// the accent and the rest dim. Returns where the last one ends.
fn draw_steps(c: &mut Canvas, view: &SetupView, x: i32, y: i32, size: Size) -> i32 {
    let wizard = view.wizard;
    let mut x = x;
    for (i, control) in Control::ALL.into_iter().enumerate() {
        let found = wizard.found[i].is_some();
        let color = if wizard.step == Step::Find(control) {
            ACCENT
        } else if found {
            RADIO_ON.lerp(ACCENT, view.flash.glow(control))
        } else {
            DIM
        };
        // A short bar under the step being looked for.
        if wizard.step == Step::Find(control) {
            c.fill(x, y + size.height() + 1, size.width(control.short()), 1, ACCENT);
        }
        c.write(size, control.short(), x, y, color);
        x += size.width(control.short()) + if i < 3 { size.advance() + 1 } else { 0 };
    }
    x
}

/// One stick in a square box `g` units across, its dot at `xy` with both
/// running -1 to 1 and y up. `push` puts an arrow on the side the stick
/// should go and `glow` lights the dot after the stick is found.
#[allow(clippy::too_many_arguments)]
fn gimbal(c: &mut Canvas, x: i32, y: i32, g: i32, xy: (f32, f32), live: bool, push: Option<Push>, glow: f32) {
    c.shade(x, y, g, g, 0.45);
    let mid = g / 2;
    c.fill(x + mid, y + 1, 1, g - 2, CROSS);
    c.fill(x + 1, y + mid, g - 2, 1, CROSS);
    c.outline(x, y, g, g, if push.is_some() { ARROW } else { FRAME });
    match push {
        Some(Push::Up) => c.arrow_up(x + mid - 2, y + 2, ACCENT),
        Some(Push::Right) => c.arrow(x + g - 5, y + mid - 2, true, ACCENT),
        None => {}
    }
    let dot = if g >= 24 { 3 } else { 2 };
    let reach = (mid - dot) as f32;
    let px = x + mid + (xy.0.clamp(-1.0, 1.0) * reach).round() as i32;
    let py = y + mid - (xy.1.clamp(-1.0, 1.0) * reach).round() as i32;
    let color = if live { VALUE.lerp(ACCENT, glow) } else { DIM };
    c.fill(px - dot / 2, py - dot / 2, dot, dot, color);
}

/// Width of the channel list in `size`: "CH16", a bar and a stick name.
fn list_w(size: Size) -> i32 {
    let a = size.advance();
    4 * a - 1 + 3 + BAR_W + 4 + 3 * a - 1
}
const BAR_W: i32 = 22;

/// The color of a channel's bar and the stick it was found for.
fn channel_color(view: &SetupView, code: u32) -> (Color, Option<Control>) {
    let found = view.wizard.control_of(code);
    let color = if view.wizard.candidate == Some(code) {
        ACCENT
    } else if let Some(control) = found {
        RADIO_ON.lerp(ACCENT, view.flash.glow(control))
    } else {
        BAR
    };
    (color, found)
}

/// Which channels to show when they don't all fit: the ones found and the
/// one moving first, then the rest in order. Comes back in channel order
/// with each one's number.
fn visible(view: &SetupView, channels: &BTreeMap<u32, f32>, room: usize) -> Vec<(usize, u32, f32)> {
    let all: Vec<(usize, u32, f32)> = channels.iter().enumerate().map(|(i, (&c, &v))| (i + 1, c, v)).collect();
    if all.len() <= room {
        return all;
    }
    let wizard = view.wizard;
    let key = |&(_, code, _): &(usize, u32, f32)| wizard.candidate != Some(code) && wizard.control_of(code).is_none();
    let mut picked = all.clone();
    picked.sort_by_key(key);
    picked.truncate(room);
    picked.sort_by_key(|&(n, ..)| n);
    picked
}

/// Each channel the radio has reported, as many as fit between `top` and
/// `bottom`, with a bar for its value and the stick it was found for.
fn channel_list(c: &mut Canvas, view: &SetupView, channels: &BTreeMap<u32, f32>, x: i32, top: i32, bottom: i32, size: Size) {
    if channels.is_empty() {
        return;
    }
    let line = size.height() + 2;
    let room = ((bottom - top + 2) / line).max(1) as usize;
    let bar_x = x + 4 * size.advance() + 2;
    for (i, (n, code, value)) in visible(view, channels, room).into_iter().enumerate() {
        let y = top + i as i32 * line;
        // The bar is five units tall, centered on the text.
        let bar_y = y + (size.height() - 5) / 2;
        let (color, found) = channel_color(view, code);
        let moving = view.wizard.candidate == Some(code);
        c.write(size, &format!("CH{n}"), x, y, if moving { SELECTED } else { LABEL });
        c.shade(bar_x, bar_y, BAR_W, 5, 0.45);
        c.outline(bar_x, bar_y, BAR_W, 5, FRAME);
        let mid = bar_x + BAR_W / 2;
        let reach = (value.clamp(-1.0, 1.0) * (BAR_W / 2 - 1) as f32).round() as i32;
        let (from, len) = if reach < 0 { (mid + reach, -reach) } else { (mid, reach) };
        c.fill(from, bar_y + 1, len.max(1), 3, color);
        if let Some(control) = found {
            c.write(size, control.short(), bar_x + BAR_W + 4, y, color);
        }
    }
}

/// The channels as a row of thin upright bars, for when there is no room
/// for the list. Found ones get their stick's first letter underneath.
#[allow(clippy::too_many_arguments)]
fn channel_bars(
    c: &mut Canvas,
    view: &SetupView,
    channels: &BTreeMap<u32, f32>,
    x: i32,
    top: i32,
    right: i32,
    bottom: i32,
    size: Size,
) {
    if channels.is_empty() {
        return;
    }
    let n = channels.len() as i32;
    let col = ((right - x) / n).clamp(3, 6);
    let room = ((right - x) / col).max(1) as usize;
    let bar_w = (col - 1).min(SMALL_ADVANCE - 1);
    let h = bottom - top - size.height() - 2;
    if h < 6 {
        return;
    }
    for (i, (_, code, value)) in visible(view, channels, room).into_iter().enumerate() {
        let bx = x + i as i32 * col;
        let (color, found) = channel_color(view, code);
        c.shade(bx, top, bar_w, h, 0.45);
        c.outline(bx, top, bar_w, h, FRAME);
        let mid = top + h / 2;
        let reach = (value.clamp(-1.0, 1.0) * (h / 2 - 1) as f32).round() as i32;
        let (from, len) = if reach > 0 { (mid - reach, reach) } else { (mid, -reach) };
        let inner = if bar_w > 2 { 1 } else { 0 };
        c.fill(bx + inner, from, bar_w - 2 * inner, len.max(1), color);
        if let Some(control) = found {
            let letter = &control.short()[..1];
            // The tiny font under bars too thin for this one.
            let size = if bar_w >= size.advance() - 1 { size } else { Size::Tiny };
            let glyph_w = size.advance() - 1;
            c.write(size, letter, bx + (bar_w - glyph_w) / 2, bottom - size.height(), color);
        }
    }
}
