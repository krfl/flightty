//! Pieces the menu, the flight HUD and the radio setup screen share, so they
//! look like one thing: colors, the fonts drawn in units, the shading behind
//! text, the radio status and the key strip.

use crate::render::font::{self, SMALL_ADVANCE, SMALL_HEIGHT, TINY_ADVANCE, TINY_HEIGHT};
use crate::render::framebuffer::{Color, Framebuffer};
use crate::render::terminal::RenderMode;

pub const ACCENT: Color = Color::new(255, 198, 96);
pub const ARROW: Color = Color::new(196, 160, 96);
pub const SELECTED: Color = Color::new(250, 250, 255);
pub const LABEL: Color = Color::new(160, 166, 194);
pub const VALUE: Color = Color::new(132, 178, 226);
pub const DETAIL: Color = Color::new(128, 136, 166);
pub const DIM: Color = Color::new(104, 110, 140);
pub const CAP: Color = Color::new(54, 58, 84);
pub const CAP_TEXT: Color = Color::new(214, 218, 236);
pub const RADIO_ON: Color = Color::new(110, 226, 150);
pub const ALERT: Color = Color::new(255, 120, 100);
/// Lines round stick boxes and bar tracks, and the cross inside them.
pub const FRAME: Color = Color::new(78, 84, 116);
pub const CROSS: Color = Color::new(46, 50, 74);
/// A screen with no picture on it.
pub const INK: Color = Color::new(6, 7, 12);

/// How much of the flyby's brightness is kept behind the text.
pub const SHADE_TEXT: f32 = 0.34;
/// How much darker the bottom strip and the title line get on top of that.
pub const SHADE_STRIP: f32 = 0.5;
pub const SHADE_BAND: f32 = 0.35;

/// How long the radio status stands out after the radio comes or goes, s.
pub const RADIO_FLASH_TIME: f32 = 2.5;

/// A radio name cut down to `max` characters. Radios tend to put the brand
/// first and the model last, so whole words go from the front first.
pub fn short_name(name: &str, max: usize) -> String {
    let upper = name.to_uppercase();
    let mut words: Vec<&str> = upper.split_whitespace().filter(|w| *w != "JOYSTICK").collect();
    if words.is_empty() {
        return "RADIO".into();
    }
    while words.len() > 1 && words.join(" ").chars().count() > max {
        words.remove(0);
    }
    words.join(" ").chars().take(max).collect()
}

pub fn text_width(text: &str) -> i32 {
    font::small_width(text, 1)
}

/// Which font a piece is drawn in: the menu's 5x7 or the HUD's 3x5.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Size {
    Small,
    Tiny,
}

impl Size {
    pub fn advance(self) -> i32 {
        match self {
            Size::Small => SMALL_ADVANCE,
            Size::Tiny => TINY_ADVANCE,
        }
    }

    pub fn height(self) -> i32 {
        match self {
            Size::Small => SMALL_HEIGHT,
            Size::Tiny => TINY_HEIGHT,
        }
    }

    pub fn width(self, text: &str) -> i32 {
        match self {
            Size::Small => font::small_width(text, 1),
            Size::Tiny => font::tiny_width(text, 1),
        }
    }

    /// Height of the title over text in this font: the bold 8x8 font over
    /// the menu font, the menu font spaced out over the tiny one.
    pub fn title_height(self) -> i32 {
        match self {
            Size::Small => TITLE_HEIGHT,
            Size::Tiny => SMALL_HEIGHT,
        }
    }

    pub fn title_width(self, text: &str) -> i32 {
        match self {
            Size::Small => title_width(text),
            Size::Tiny => spaced_width(text),
        }
    }
}

/// Draws in units of `u` framebuffer pixels: see `units` and `menu_units`.
pub struct Canvas<'a> {
    pub fb: &'a mut Framebuffer,
    pub u: i32,
}

impl Canvas<'_> {
    pub fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, color: Color) {
        let u = self.u;
        font::fill_rect(self.fb, x * u, y * u, w * u, h * u, color);
    }

    pub fn text(&mut self, text: &str, x: i32, y: i32, color: Color) {
        font::draw_small(self.fb, text, x * self.u, y * self.u, color, self.u as u32);
    }

    pub fn tiny(&mut self, text: &str, x: i32, y: i32, color: Color) {
        font::draw_tiny(self.fb, text, x * self.u, y * self.u, color, self.u as u32);
    }

    pub fn write(&mut self, size: Size, text: &str, x: i32, y: i32, color: Color) {
        match size {
            Size::Small => self.text(text, x, y, color),
            Size::Tiny => self.tiny(text, x, y, color),
        }
    }

    /// A heading in the small font with a little extra air between letters, the
    /// title's look at a smaller size.
    pub fn spaced(&mut self, text: &str, x: i32, y: i32, color: Color) {
        let mut buf = [0u8; 4];
        for (i, ch) in text.chars().enumerate() {
            self.text(ch.encode_utf8(&mut buf), x + i as i32 * SPACED_ADVANCE, y, color);
        }
    }

    /// The title in the bold 8x8 font, with a little air between letters.
    pub fn title(&mut self, text: &str, x: i32, y: i32, color: Color) {
        let u = self.u;
        let mut buf = [0u8; 4];
        for (i, ch) in text.chars().enumerate() {
            let cx = (x + i as i32 * TITLE_ADVANCE) * u;
            font::draw_string(self.fb, ch.encode_utf8(&mut buf), cx, y * u, color, u as u32);
        }
    }

    /// A title to go over text in `size`: see `Size::title_height`.
    pub fn heading(&mut self, size: Size, text: &str, x: i32, y: i32, color: Color) {
        match size {
            Size::Small => self.title(text, x, y, color),
            Size::Tiny => self.spaced(text, x, y, color),
        }
    }

    /// Darken a rectangle by `factor`.
    pub fn shade(&mut self, x: i32, y: i32, w: i32, h: i32, factor: f32) {
        let u = self.u;
        let (fw, fh) = (self.fb.width as i32, self.fb.height as i32);
        for py in (y * u).max(0)..((y + h) * u).min(fh) {
            for px in (x * u).max(0)..((x + w) * u).min(fw) {
                let c = &mut self.fb.color[(py * fw + px) as usize];
                *c = c.scale(factor);
            }
        }
    }

    /// A one unit outline round a rectangle.
    pub fn outline(&mut self, x: i32, y: i32, w: i32, h: i32, color: Color) {
        self.fill(x, y, w, 1, color);
        self.fill(x, y + h - 1, w, 1, color);
        self.fill(x, y, 1, h, color);
        self.fill(x + w - 1, y, 1, h, color);
    }

    /// A small solid triangle five units wide pointing up, top left at
    /// (x, y).
    pub fn arrow_up(&mut self, x: i32, y: i32, color: Color) {
        for (i, len) in [1, 3, 5].into_iter().enumerate() {
            self.fill(x + (5 - len) / 2, y + i as i32, len, 1, color);
        }
    }

    /// A small solid triangle five units tall pointing left or right, top
    /// left at (x, y).
    pub fn arrow(&mut self, x: i32, y: i32, right: bool, color: Color) {
        for (i, len) in [1, 2, 3, 2, 1].into_iter().enumerate() {
            let from = if right { x } else { x + 3 - len };
            self.fill(from, y + i as i32, len, 1, color);
        }
    }
}

/// A cheap scramble of `x`, for video noise.
pub fn hash(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

/// Analog video static over the whole picture: snow, and bands of lines
/// knocked sideways. `strength` runs from 0, a clean picture, to 1, and
/// `seed` picks the pattern, so change it to make the snow move.
pub fn static_noise(fb: &mut Framebuffer, u: i32, strength: f32, seed: u32) {
    let w = fb.width as usize;
    let strength = strength.clamp(0.0, 1.0);
    if w == 0 || strength <= 0.0 {
        return;
    }
    let u = u.max(1) as usize;
    let grain = (u / 2).max(1);
    let band = 5 * u;
    let snow = (strength * 130.0) as u32;
    let mix = 0.35 + 0.6 * strength;
    let torn = (strength * 120.0) as u32;
    let max_shift = (strength * w as f32 * 0.07) as u32;
    // Snow comes in cells `grain` pixels square. Most cells have none, so
    // each row of cells is worked out once and only its snowy cells are
    // painted.
    let mut flakes: Vec<(usize, Color)> = Vec::new();
    let mut flakes_row = usize::MAX;
    for (py, line) in fb.color.chunks_mut(w).enumerate() {
        let hb = hash(seed ^ ((py / band) as u32).wrapping_mul(0x9e37_79b9));
        if max_shift > 0 && (hb & 0xff) < torn {
            let shift = ((hb >> 8) % (2 * max_shift + 1)) as usize;
            line.rotate_left((shift + w - max_shift as usize % w) % w);
        }
        if py / grain != flakes_row {
            flakes_row = py / grain;
            let row = hash(seed.wrapping_mul(31) ^ (flakes_row as u32).wrapping_mul(0x85eb_ca6b));
            flakes.clear();
            for gx in 0..w.div_ceil(grain) {
                let hp = hash(row.wrapping_add(gx as u32));
                if (hp & 0xff) < snow {
                    let v = ((hp >> 8) & 0xff) as u8;
                    flakes.push((gx * grain, Color::new(v, v, v)));
                }
            }
        }
        for &(x, flake) in &flakes {
            for c in &mut line[x..(x + grain).min(w)] {
                *c = c.lerp(flake, mix);
            }
        }
    }
}

pub const TITLE_ADVANCE: i32 = 10;
pub const TITLE_HEIGHT: i32 = 8;
pub const ARROW_W: i32 = 3;
/// Space between an arrow and the value it points away from.
pub const ARROW_GAP: i32 = 3;

pub const SPACED_ADVANCE: i32 = SMALL_ADVANCE + 2;

pub fn spaced_width(text: &str) -> i32 {
    (text.chars().count() as i32 - 1).max(0) * SPACED_ADVANCE + 5
}

pub fn title_width(text: &str) -> i32 {
    (text.chars().count() as i32 - 1).max(0) * TITLE_ADVANCE + 8
}

/// Scale every pixel by `factor(x, y)`, with x and y in menu units.
pub fn shade(fb: &mut Framebuffer, u: i32, factor: impl Fn(i32, i32) -> f32) {
    let w = fb.width as usize;
    if w == 0 {
        return;
    }
    for (py, line) in fb.color.chunks_mut(w).enumerate() {
        let y = py as i32 / u;
        let mut last = (-1, 1.0);
        for (px, c) in line.iter_mut().enumerate() {
            let x = px as i32 / u;
            if x != last.0 {
                last = (x, factor(x, y));
            }
            *c = c.scale(last.1);
        }
    }
}

/// A dot and the radio's name, right aligned at `right`, or a hollow dot
/// when there is none. Left out if it would reach past `left_limit`.
/// `since_change` is how long ago the radio came or went, s.
#[allow(clippy::too_many_arguments)]
pub fn radio_status(
    c: &mut Canvas,
    size: Size,
    controller: Option<&str>,
    since_change: f32,
    right: i32,
    y: i32,
    left_limit: i32,
) {
    let fresh = since_change < RADIO_FLASH_TIME;
    let k = if fresh { 1.0 - since_change / RADIO_FLASH_TIME } else { 0.0 };
    let room = ((right - left_limit) / size.advance()).max(0) as usize;
    let options: Vec<(String, Color, Color)> = match controller {
        Some(name) => {
            let name = short_name(name, room.saturating_sub(2).min(14));
            let text_color = LABEL.lerp(SELECTED, k);
            let mut v = Vec::new();
            if fresh {
                v.push((format!("● {name} CONNECTED"), RADIO_ON, text_color));
            }
            // Just the dot when a few letters of the name would be all that
            // fits.
            if room >= 6 {
                v.push((format!("● {name}"), RADIO_ON, text_color));
            }
            v.push(("●".into(), RADIO_ON, text_color));
            v
        }
        None if fresh => vec![("○ RADIO LOST".into(), ALERT, ALERT), ("○ LOST".into(), ALERT, ALERT)],
        None => vec![("○ NO RADIO".into(), DIM, DIM)],
    };
    let Some((text, dot, color)) = options.into_iter().find(|(t, ..)| t.chars().count() <= room) else {
        return;
    };
    let x = right - size.width(&text);
    chip(c, size, &text, dot, color, x, y);
}

/// A status line led by a dot glyph in its own color, on a soft shade, with
/// its top left at (x, y).
pub fn chip(c: &mut Canvas, size: Size, text: &str, dot: Color, color: Color, x: i32, y: i32) {
    soften(c, x, y, size.width(text), size.height(), 0.55);
    let mut chars = text.chars();
    let first: String = chars.next().into_iter().collect();
    c.write(size, &first, x, y, dot);
    c.write(size, chars.as_str(), x + size.advance(), y, color);
}

/// Darken round a rectangle so text on it reads over a bright view. The
/// edge is soft so it doesn't read as a box. `strength` is how much is taken
/// off at the middle.
pub fn soften(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32, strength: f32) {
    let u = c.u;
    let (x1, y1) = (x + w, y + h);
    let feather = 6;
    let (fw, fh) = (c.fb.width as i32, c.fb.height as i32);
    for py in ((y - feather) * u).max(0)..((y1 + feather) * u).min(fh) {
        for px in ((x - feather) * u).max(0)..((x1 + feather) * u).min(fw) {
            let (ux, uy) = (px / u, py / u);
            let dx = (x - ux).max(ux - x1).max(0);
            let dy = (y - uy).max(uy - y1).max(0);
            let t = 1.0 - (dx.max(dy) as f32 / feather as f32).min(1.0);
            let p = &mut c.fb.color[(py * fw + px) as usize];
            *p = p.scale(1.0 - strength * t);
        }
    }
}

/// Where the HUD keeps its edges, in units. The menu uses the same, so the
/// chip and the strip don't move when a flight starts.
pub struct Frame {
    pub w: i32,
    pub h: i32,
    /// Room left and right.
    pub mx: i32,
    pub top: i32,
    pub bottom: i32,
    /// Top of the key strip.
    pub strip_y: i32,
}

impl Frame {
    pub fn new(w: i32, h: i32) -> Self {
        let edge = if h >= 80 { 3 } else { 2 };
        Self { w, h, mx: if w >= 150 { 4 } else { 3 }, top: edge, bottom: h - edge, strip_y: h - edge - TINY_HEIGHT }
    }
}

/// What is flown with, top right: the radio, or the keyboard when there is
/// none. Kept right of `left_limit`.
pub fn input_chip(c: &mut Canvas, f: &Frame, controller: Option<&str>, since_change: f32, left_limit: i32) {
    let right = f.w - f.mx;
    if controller.is_some() || since_change < RADIO_FLASH_TIME {
        radio_status(c, Size::Tiny, controller, since_change, right, f.top, left_limit);
    } else {
        let text = "○ KEYBOARD";
        let x = right - Size::Tiny.width(text);
        if x >= left_limit {
            chip(c, Size::Tiny, text, DIM, DIM, x, f.top);
        }
    }
}

/// Space kept between the two sides of the key strip.
pub const STRIP_GAP: i32 = 12;

/// The key strip along the bottom: what gets you going on the left, the way
/// out or around on the right.
pub fn key_strip(c: &mut Canvas, f: &Frame, left: &[Hint], right: &[Hint]) {
    let size = Size::Tiny;
    let y = f.strip_y;
    for (hints, x) in [(left, f.mx), (right, f.w - f.mx - hints_width_in(size, right))] {
        if !hints.is_empty() {
            soften(c, x, y, hints_width_in(size, hints), TINY_HEIGHT, 0.4);
            draw_hints_in(c, size, hints, x, y);
        }
    }
}

/// A short notice on the top line from `x`. `k` is how much of its time it
/// has had, 0 to 1, and it fades as that runs out.
pub fn draw_notice(c: &mut Canvas, f: &Frame, text: &str, x: i32, k: f32) {
    soften(c, x, f.top, Size::Tiny.width(text), TINY_HEIGHT, 0.5);
    c.tiny(text, x, f.top, ACCENT.lerp(LABEL, k * k));
}

/// A key, or a radio control, and what it does.
pub type Hint = (String, String);

pub fn hint(cap: &str, label: &str) -> Hint {
    (cap.to_string(), label.to_string())
}

/// Space between hints.
pub const HINT_GAP: i32 = 9;

/// Room round the text on a key cap and between the cap and its label, for
/// each font.
fn cap_pad(size: Size) -> i32 {
    match size {
        Size::Small => 2,
        Size::Tiny => 1,
    }
}

pub fn hint_gap(size: Size) -> i32 {
    match size {
        Size::Small => HINT_GAP,
        Size::Tiny => 6,
    }
}

pub fn hint_width_in(size: Size, (cap, label): &Hint) -> i32 {
    let pad = cap_pad(size);
    size.width(cap) + 2 * pad + 2 * pad + size.width(label)
}

pub fn hints_width_in(size: Size, hints: &[Hint]) -> i32 {
    let gaps = (hints.len() as i32 - 1).max(0) * hint_gap(size);
    hints.iter().map(|h| hint_width_in(size, h)).sum::<i32>() + gaps
}

pub fn draw_hints_in(c: &mut Canvas, size: Size, hints: &[Hint], mut x: i32, y: i32) {
    for h in hints {
        draw_hint_in(c, size, h, x, y);
        x += hint_width_in(size, h) + hint_gap(size);
    }
}

/// A key on a dark cap, then what it does.
pub fn draw_hint_in(c: &mut Canvas, size: Size, (cap, label): &Hint, x: i32, y: i32) {
    let pad = cap_pad(size);
    let cw = size.width(cap);
    c.fill(x, y - 1, cw + 2 * pad, size.height() + 2, CAP);
    c.write(size, cap, x + pad, y, CAP_TEXT);
    c.write(size, label, x + cw + 4 * pad, y, DIM);
}

/// HUD units for a framebuffer: the pixels per unit, then the width and
/// height in units. Text stays the same size in terminal cells in both
/// render modes and grows on a very big terminal.
pub fn units(fb: &Framebuffer, mode: RenderMode) -> (i32, i32, i32) {
    let px = mode.cell_pixels().0.max(1) as i32;
    let scale = ((fb.width as i32 / px) / 200).min((fb.height as i32 / px) / 110).clamp(1, 3);
    let u = px * scale;
    (u, fb.width as i32 / u, fb.height as i32 / u)
}

/// Spacing on the menu screens is written in kitty mode's units. A screen
/// drawn a font smaller is in half block mode, where a unit covers twice
/// the cells, so its gaps are halved to cover about the same cells.
#[derive(Clone, Copy)]
pub struct Space(i32);

impl Space {
    pub fn new(font: Size) -> Self {
        Space(match font {
            Size::Small => 1,
            Size::Tiny => 2,
        })
    }

    /// A gap of `v` kitty units, rounded up.
    pub fn of(self, v: i32) -> i32 {
        (v + self.0 - 1) / self.0
    }

    /// A length in this screen's units as kitty units.
    pub fn kitty(self, v: i32) -> i32 {
        v * self.0
    }
}

/// Units for the menu and the radio setup screen: the pixels per unit, the
/// width and height in units and the font for their text. Both screens are
/// drawn smaller than the HUD, so the course behind them gets most of the
/// screen. Kitty mode has the pixels to halve the unit and keep the fonts. Half block mode at one pixel per unit can't go smaller, so it
/// keeps the unit and draws the text a font smaller instead.
pub fn menu_units(fb: &Framebuffer, mode: RenderMode) -> (i32, i32, i32, Size) {
    let (u, ..) = units(fb, mode);
    let (u, font) = if u >= 2 { (u / 2, Size::Small) } else { (1, Size::Tiny) };
    (u, fb.width as i32 / u, fb.height as i32 / u, font)
}
