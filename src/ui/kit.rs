//! Pieces the menu and the radio setup screen share, so they look like one
//! thing: colors, the menu fonts drawn in menu units, the shading over the
//! flyby, the radio status and the key strip.

use crate::render::font::{self, SMALL_ADVANCE, SMALL_HEIGHT};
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

/// How much of the flyby's brightness is kept behind the text, and on the
/// open right side.
pub const SHADE_TEXT: f32 = 0.34;
pub const SHADE_OPEN: f32 = 0.86;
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

/// Draws in menu units. One unit is one framebuffer pixel in half block mode
/// at the smallest size and a 2x2 block in kitty mode, so the menu covers the
/// same terminal cells either way.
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

    /// The title in the bold 8x8 font, with a little air between letters.
    pub fn title(&mut self, text: &str, x: i32, y: i32, color: Color) {
        let u = self.u;
        let mut buf = [0u8; 4];
        for (i, ch) in text.chars().enumerate() {
            let cx = (x + i as i32 * TITLE_ADVANCE) * u;
            font::draw_string(self.fb, ch.encode_utf8(&mut buf), cx, y * u, color, None, u as u32);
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

pub const TITLE_ADVANCE: i32 = 10;
pub const TITLE_HEIGHT: i32 = 8;
pub const ARROW_W: i32 = 3;
/// Space between an arrow and the value it points away from.
pub const ARROW_GAP: i32 = 3;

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
pub fn radio_status(c: &mut Canvas, controller: Option<&str>, since_change: f32, right: i32, y: i32, left_limit: i32) {
    let fresh = since_change < RADIO_FLASH_TIME;
    let k = if fresh { 1.0 - since_change / RADIO_FLASH_TIME } else { 0.0 };
    let room = ((right - left_limit) / SMALL_ADVANCE).max(0) as usize;
    let options: Vec<(String, Color, Color)> = match controller {
        Some(name) => {
            let name = short_name(name, room.saturating_sub(2).min(14));
            let text_color = LABEL.lerp(SELECTED, k);
            let mut v = Vec::new();
            if fresh {
                v.push((format!("● {name} CONNECTED"), RADIO_ON, text_color));
            }
            v.push((format!("● {name}"), RADIO_ON, text_color));
            v
        }
        None if fresh => vec![("○ RADIO LOST".into(), ALERT, ALERT)],
        None => vec![("○ NO RADIO".into(), DIM, DIM)],
    };
    let Some((text, dot, color)) = options.into_iter().find(|(t, ..)| t.chars().count() <= room) else {
        return;
    };
    let x = right - text_width(&text);
    // Darken a little more round it, for when the flyby is bright there.
    // The edge is soft so it doesn't read as a box.
    let u = c.u;
    let (x1, y1) = (x + text_width(&text), y + SMALL_HEIGHT);
    let feather = 6;
    let (fw, fh) = (c.fb.width as i32, c.fb.height as i32);
    for py in ((y - feather) * u).max(0)..((y1 + feather) * u).min(fh) {
        for px in ((x - feather) * u).max(0)..((x1 + feather) * u).min(fw) {
            let (ux, uy) = (px / u, py / u);
            let dx = (x - ux).max(ux - x1).max(0);
            let dy = (y - uy).max(uy - y1).max(0);
            let t = 1.0 - (dx.max(dy) as f32 / feather as f32).min(1.0);
            let p = &mut c.fb.color[(py * fw + px) as usize];
            *p = p.scale(1.0 - 0.55 * t);
        }
    }
    let mut chars = text.chars();
    let first: String = chars.next().into_iter().collect();
    c.text(&first, x, y, dot);
    c.text(chars.as_str(), x + SMALL_ADVANCE, y, color);
}

/// A key, or a radio control, and what it does.
pub type Hint = (String, String);

pub fn hint(cap: &str, label: &str) -> Hint {
    (cap.to_string(), label.to_string())
}

/// Space between hints.
pub const HINT_GAP: i32 = 9;

pub fn hint_width((cap, label): &Hint) -> i32 {
    text_width(cap) + 4 + 4 + text_width(label)
}

pub fn hints_width(hints: &[Hint]) -> i32 {
    let gaps = (hints.len() as i32 - 1).max(0) * HINT_GAP;
    hints.iter().map(hint_width).sum::<i32>() + gaps
}

pub fn draw_hints(c: &mut Canvas, hints: &[Hint], mut x: i32, y: i32) {
    for h in hints {
        draw_hint(c, h, x, y);
        x += hint_width(h) + HINT_GAP;
    }
}

/// A key on a dark cap, then what it does.
pub fn draw_hint(c: &mut Canvas, (cap, label): &Hint, x: i32, y: i32) {
    let cw = text_width(cap);
    c.fill(x, y - 1, cw + 4, SMALL_HEIGHT + 2, CAP);
    c.text(cap, x + 2, y, CAP_TEXT);
    c.text(label, x + cw + 8, y, DIM);
}

/// Menu units for a framebuffer: the pixels per unit, then the width and
/// height in units. Text stays the same size in terminal cells in both
/// render modes and grows on a very big terminal.
pub fn units(fb: &Framebuffer, mode: RenderMode) -> (i32, i32, i32) {
    let px = mode.cell_pixels().0.max(1) as i32;
    let scale = ((fb.width as i32 / px) / 200).min((fb.height as i32 / px) / 110).clamp(1, 3);
    let u = px * scale;
    (u, fb.width as i32 / u, fb.height as i32 / u)
}
