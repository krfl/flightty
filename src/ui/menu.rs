//! The menu, drawn as an analog FPV feed with the flight HUD's chrome over it.
//! The first page holds what you pick before a flight. Things you set once
//! live on a settings page.
//!
//! The course flyby is the camera's picture. Starting the game powers the
//! goggles on: the screen opens, a few lines check the link, then the
//! picture comes in through static. A new map, another drone or coming back
//! from a flight knocks it about for a moment, and a little snow never quite
//! goes away. The picked drone turns on a pad in the open part of the
//! screen.
//!
//! Everything laid over the picture is the flight HUD's: its units, fonts,
//! colors, soft shading, radio chip, notices and key strip, in the same
//! places. The title sits where the flight timer does. So going from here
//! into the air the chrome stays as it is. The rows keep to the left with a
//! small arrow on the picked one and a dim line about it.

use crate::app::{MenuOption, MAIN_OPTIONS, SETTINGS_OPTIONS};
use crate::physics::profile::PROFILES;
use crate::render::font::{SMALL_HEIGHT, TINY_HEIGHT};
use crate::render::framebuffer::{Color, Framebuffer};
use crate::render::terminal::RenderMode;
use crate::ui::drone_model::{self, Shot};
use crate::ui::hangar::Hangar;
use crate::ui::kit::*;
use crate::ui::video::{ANALOG_SNOW, Video};

/// Rows on the longest page. Both pages are laid out as if they had this
/// many, so the rows stay put when you switch between them.
const MAX_ROWS: i32 = 5;
/// Longest map seed you can type.
pub const MAP_DIGITS: usize = 6;

/// How long a changed value stays lit, s.
const FLASH_TIME: f32 = 0.6;
/// How long a notice stays up, s.
const NOTICE_TIME: f32 = 1.8;

/// Power-on, s: the screen opens until `BOOT_POWER`, the link check runs
/// until `BOOT_LINK` and the picture has settled by `BOOT_TIME`.
const BOOT_POWER: f32 = 0.35;
const BOOT_LINK: f32 = 1.55;
const BOOT_TIME: f32 = 2.3;
/// How long after the picture starts coming in the HUD goes over it, s.
const HUD_DELAY: f32 = 0.12;

/// How much of the picture's brightness is kept, so the drone and the text
/// stand out, and how much of that comes back in the light round the pad.
const FEED: f32 = 0.55;
const POOL: f32 = 0.3;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Page {
    Main,
    Settings,
}

impl Page {
    pub fn options(self) -> &'static [MenuOption] {
        match self {
            Page::Main => MAIN_OPTIONS,
            Page::Settings => SETTINGS_OPTIONS,
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// Why the picture breaks up for a moment.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Burst {
    /// A different map: the longest and the heaviest.
    Map,
    /// A different drone, so a different camera.
    Drone,
    /// Back from a flight.
    Link,
}

impl Burst {
    fn time(self) -> f32 {
        match self {
            Burst::Map => 0.7,
            Burst::Drone => 0.35,
            Burst::Link => 0.3,
        }
    }

    /// The most static it makes, 0 to 1. A drone change stays light enough
    /// to see the drones swap through it.
    fn peak(self) -> f32 {
        match self {
            Burst::Map => 1.0,
            Burst::Drone => 0.45,
            Burst::Link => 0.6,
        }
    }
}

/// A value that just changed, so the row can light up. `dir` is the side
/// that was pushed: -1 left, 1 right.
#[derive(Clone, Copy)]
struct Flash {
    option: MenuOption,
    dir: i32,
    age: f32,
}

/// What the menu keeps between frames.
pub struct MenuState {
    pub page: Page,
    /// Cursor row on each page, so going back lands where you left.
    selection: [usize; 2],
    /// Where the marker is drawn, in rows. It slides toward the cursor.
    marker: f32,
    flash: Option<Flash>,
    /// A short message on the top line, and its age.
    notice: Option<(String, f32)>,
    /// Seconds since the radio came or went.
    radio_changed: f32,
    radio_was: Option<bool>,
    /// Seconds the menu has been showing, for the blinking cursor and the
    /// moving static.
    clock: f32,
    /// Seconds since the goggles were switched on.
    boot: f32,
    /// Static on the picture, and its age.
    burst: Option<(Burst, f32)>,
    /// The drone on its pad.
    hangar: Hangar,
    /// Whether the last menu input came from the keyboard. With a radio
    /// connected the hints name radio controls until a key is pressed.
    pub keyboard_last: bool,
    /// Whether the radio stick is still pushed from the last step, up and
    /// down then left and right, so one push makes one step.
    pub stick_held: [bool; 2],
    /// Digits typed on the map seed row, while a seed is being typed.
    pub map_entry: Option<String>,
}

impl MenuState {
    pub fn new() -> Self {
        Self {
            page: Page::Main,
            selection: [0; 2],
            marker: 0.0,
            flash: None,
            notice: None,
            radio_changed: RADIO_FLASH_TIME,
            radio_was: None,
            clock: 0.0,
            boot: 0.0,
            burst: None,
            hangar: Hangar::new(),
            keyboard_last: false,
            stick_held: [false; 2],
            map_entry: None,
        }
    }

    /// Seconds since the radio came or went.
    pub fn radio_changed(&self) -> f32 {
        self.radio_changed
    }

    pub fn selection(&self) -> usize {
        self.selection[self.page.index()]
    }

    pub fn selected(&self) -> MenuOption {
        self.page.options()[self.selection()]
    }

    /// Move the cursor, stopping at the ends so a long push can't wrap round
    /// from FLY onto QUIT.
    pub fn step(&mut self, delta: i32) {
        let last = self.page.options().len() as i32 - 1;
        let i = &mut self.selection[self.page.index()];
        let next = (*i as i32 + delta).clamp(0, last) as usize;
        if next != *i {
            *i = next;
            self.flash = None;
            self.map_entry = None;
        }
    }

    /// Put the cursor on `option` if it is on the page showing.
    pub fn select(&mut self, option: MenuOption) {
        if let Some(i) = self.page.options().iter().position(|&o| o == option) {
            self.step(i as i32 - self.selection() as i32);
        }
    }

    pub fn open(&mut self, page: Page) {
        self.page = page;
        if page == Page::Settings {
            self.selection[page.index()] = 0;
        }
        self.marker = self.selection() as f32;
        self.flash = None;
        self.notice = None;
        self.map_entry = None;
    }

    /// Light up `option` after its value changed.
    pub fn changed(&mut self, option: MenuOption, dir: i32) {
        self.flash = Some(Flash { option, dir, age: 0.0 });
        match option {
            MenuOption::Map => self.burst(Burst::Map),
            MenuOption::Drone => self.burst(Burst::Drone),
            _ => {}
        }
    }

    /// Break the picture up for a moment.
    pub fn burst(&mut self, kind: Burst) {
        // A short one doesn't cut a map's static short.
        let left = |(k, age): (Burst, f32)| k.time() - age;
        if self.burst.map_or(0.0, left) <= kind.time() {
            self.burst = Some((kind, 0.0));
        }
    }

    /// Go straight to the menu if the goggles are still powering on.
    pub fn skip_boot(&mut self) {
        self.boot = self.boot.max(BOOT_TIME);
    }

    /// The menu is coming back on screen after a flight: the link drops for
    /// a moment and the drone comes down onto its pad again.
    pub fn arrive(&mut self) {
        self.burst(Burst::Link);
        self.hangar.arrive();
    }

    /// Advance the pad by `dt` seconds, showing drone `profile`. Only called
    /// while the menu is up. The pad waits for the picture, so the drone
    /// comes down as the static clears.
    pub fn tick_hangar(&mut self, dt: f32, profile: usize) {
        if self.boot < BOOT_LINK {
            return;
        }
        let fly = self.selected() == MenuOption::Fly;
        let dir = self.flash.filter(|f| f.option == MenuOption::Drone).map_or(1, |f| f.dir);
        self.hangar.tick(dt, profile, fly, dir);
    }

    /// How strong the burst's static is right now, 0 to 1.
    fn burst_strength(&self) -> f32 {
        self.burst.map_or(0.0, |(kind, age)| {
            let k = (1.0 - age / kind.time()).clamp(0.0, 1.0);
            kind.peak() * k * k.sqrt()
        })
    }

    pub fn notify(&mut self, text: impl Into<String>) {
        self.notice = Some((text.into(), 0.0));
    }

    /// Advance the animations by `dt` seconds.
    pub fn tick(&mut self, dt: f32, radio_connected: bool) {
        self.clock += dt;
        // A long first frame shouldn't eat the power-on.
        self.boot = (self.boot + dt.min(0.05)).min(60.0);
        if let Some((kind, age)) = self.burst.as_mut() {
            *age += dt;
            if *age > kind.time() {
                self.burst = None;
            }
        }
        let target = self.selection() as f32;
        self.marker += (target - self.marker) * (1.0 - (-dt * 28.0).exp());
        if (target - self.marker).abs() < 0.02 {
            self.marker = target;
        }
        if let Some(f) = self.flash.as_mut() {
            f.age += dt;
            if f.age > FLASH_TIME {
                self.flash = None;
            }
        }
        if let Some((_, age)) = self.notice.as_mut() {
            *age += dt;
            if *age > NOTICE_TIME {
                self.notice = None;
            }
        }
        // The first frame only learns the state. A radio that was there at
        // launch isn't news.
        match self.radio_was {
            Some(was) if was != radio_connected => self.radio_changed = 0.0,
            _ => self.radio_changed += dt,
        }
        self.radio_was = Some(radio_connected);
    }
}

/// Everything the menu shows.
pub struct MenuView<'a> {
    pub state: &'a MenuState,
    pub drone_label: &'a str,
    pub drone_summary: &'a str,
    pub map: u32,
    pub has_previous_map: bool,
    pub muted: bool,
    pub video: Video,
    pub render_mode: RenderMode,
    pub kitty_supported: bool,
    /// Name of the connected radio or gamepad, if any.
    pub controller: Option<&'a str>,
}

impl MenuView<'_> {
    /// Whether the hints should name radio controls rather than keys.
    fn radio_hints(&self) -> bool {
        self.controller.is_some() && !self.state.keyboard_last
    }
}

/// One menu row as drawn.
struct Row {
    option: MenuOption,
    label: &'static str,
    value: Option<String>,
    /// Which arrows work: left, right.
    arrows: (bool, bool),
    /// Opens another screen, so it gets an arrow after it when picked.
    opens: bool,
}

fn row(option: MenuOption, view: &MenuView) -> Row {
    let plain = |label| Row { option, label, value: None, arrows: (false, false), opens: false };
    match option {
        MenuOption::Fly => plain("FLY"),
        MenuOption::Drone => Row {
            value: Some(view.drone_label.to_string()),
            arrows: (true, true),
            ..plain("DRONE")
        },
        MenuOption::Map => Row {
            value: Some(format!("{:06}", view.map)),
            arrows: (view.has_previous_map, true),
            ..plain("MAP SEED")
        },
        MenuOption::Settings => Row { opens: true, ..plain("SETTINGS") },
        MenuOption::Quit => plain("QUIT"),
        MenuOption::Radio => Row {
            value: Some(match view.controller {
                Some(name) => short_name(name, 10),
                None => "NONE".into(),
            }),
            opens: true,
            ..plain("RADIO")
        },
        MenuOption::Music => Row {
            value: Some(if view.muted { "OFF" } else { "ON" }.into()),
            arrows: (true, true),
            ..plain("MUSIC")
        },
        MenuOption::Screen => Row {
            value: Some(screen_name(view.render_mode).into()),
            arrows: (view.kitty_supported, view.kitty_supported),
            ..plain("SCREEN")
        },
        MenuOption::Video => Row {
            value: Some(view.video.name().into()),
            arrows: (true, true),
            ..plain("VIDEO")
        },
        MenuOption::Back => plain("BACK"),
    }
}

fn screen_name(mode: RenderMode) -> &'static str {
    match mode {
        RenderMode::Kitty => "KITTY",
        RenderMode::HalfBlock => "BLOCKS",
    }
}

/// How the rows sit across the screen.
struct Columns {
    /// Where values start, when they line up in one column.
    value_x: i32,
    /// Each value one space after its own label instead, for narrow screens.
    ragged: bool,
    /// Whether there is room for arrows round the picked value.
    arrows: bool,
    /// Right edge of the widest row.
    right: i32,
    /// Width of a character in the rows' font.
    advance: i32,
}

/// Columns wide enough for `rows`, which are both pages' rows so nothing
/// moves from one page to the other.
fn columns(rows: &[Row], x0: i32, limit: i32, size: Size) -> Columns {
    let text_width = |t: &str| size.width(t);
    let advance = size.advance();
    let label_chars = rows.iter().filter(|r| r.value.is_some()).map(|r| r.label.len() as i32).max().unwrap_or(0);
    // Room for the longest drone name, so nothing shifts as you go through
    // them.
    let drones = rows.iter().any(|r| r.option == MenuOption::Drone);
    let longest_drone = if drones { PROFILES.iter().map(|p| text_width(p.label)).max() } else { None };
    let value_w = rows
        .iter()
        .filter_map(|r| r.value.as_deref())
        .map(&text_width)
        .chain(longest_drone)
        .max()
        .unwrap_or(0);
    let plain_w = rows.iter().map(|r| text_width(r.label) + if r.opens { ARROW_GAP + 1 + ARROW_W } else { 0 }).max();
    let plain_w = plain_w.unwrap_or(0);
    let layouts = [(2, true), (2, false), (1, false)];
    let pick = |&(gap, arrows): &(i32, bool)| {
        let value_x = x0 + (label_chars + gap) * advance;
        let tail = if arrows { ARROW_GAP + ARROW_W } else { 0 };
        let right = (value_x + value_w + tail).max(x0 + plain_w);
        Columns { value_x, ragged: false, arrows, right, advance }
    };
    if let Some(c) = layouts.iter().map(pick).find(|c| c.right <= limit) {
        return c;
    }
    let ragged_w = rows
        .iter()
        .map(|r| match (&r.value, r.option) {
            (Some(_), MenuOption::Drone) => (r.label.len() as i32 + 1) * advance + longest_drone.unwrap_or(0),
            (Some(v), _) => (r.label.len() as i32 + 1) * advance + text_width(v),
            (None, _) => text_width(r.label),
        })
        .max()
        .unwrap_or(0);
    Columns { value_x: x0, ragged: true, arrows: false, right: x0 + ragged_w.max(plain_w), advance }
}

impl Columns {
    /// Where the value of `row` starts.
    fn value_x(&self, row: &Row, x0: i32) -> i32 {
        if self.ragged { x0 + (row.label.len() as i32 + 1) * self.advance } else { self.value_x }
    }
}

/// How the rows stack up the screen, from roomiest to tightest.
#[derive(Clone, Copy)]
struct Stack {
    title: bool,
    /// Room for the line about the picked row under the rows.
    detail: bool,
    /// From one row to the next.
    line: i32,
    /// Room kept over and under the rows.
    gap: i32,
}

impl Stack {
    /// Where the rows can start.
    fn top(&self, f: &Frame) -> i32 {
        f.top + if self.title { SMALL_HEIGHT } else { TINY_HEIGHT } + self.gap
    }

    fn height(&self) -> i32 {
        (MAX_ROWS - 1) * self.line + TINY_HEIGHT + if self.detail { DETAIL_GAP + TINY_HEIGHT } else { 0 }
    }

    fn fits(&self, f: &Frame) -> bool {
        self.top(f) + self.height() + self.gap <= f.strip_y
    }
}

/// From the last row down to the line about the picked one.
const DETAIL_GAP: i32 = 4;

const STACKS: [Stack; 5] = [
    Stack { title: true, detail: true, line: 8, gap: 6 },
    Stack { title: true, detail: true, line: 7, gap: 4 },
    Stack { title: true, detail: false, line: 7, gap: 4 },
    Stack { title: true, detail: false, line: 6, gap: 3 },
    Stack { title: false, detail: false, line: 6, gap: 2 },
];

/// The narrowest the pad is drawn, in units and in pixels. Under that the
/// drone is a smudge, in half blocks most of all, so it is left out.
const PAD_MIN: i32 = 30;
const PAD_MIN_PIXELS: i32 = 44;

/// The rows are in the HUD's font.
const SIZE: Size = Size::Tiny;

/// Draw the menu over the flyby the caller has already put in the
/// framebuffer.
pub fn render_menu(fb: &mut Framebuffer, view: &MenuView) {
    let (u, w, h) = units(fb, view.render_mode);
    let f = Frame::new(w, h);
    let state = view.state;
    // The static moves thirty times a second whatever the frame rate.
    let seed = (state.clock * 30.0) as u32;
    if state.boot < BOOT_LINK {
        boot_screen(fb, view, u, &f, seed);
        return;
    }
    // The picture comes up out of the dark and the static clears off it.
    let arriving = ((state.boot - BOOT_LINK) / (BOOT_TIME - BOOT_LINK)).clamp(0.0, 1.0);
    let mut gain = (arriving * 2.5).min(1.0);
    let noise = if view.video.is_analog() {
        (1.0 - arriving).powf(1.5).max(state.burst_strength()).max(ANALOG_SNOW)
    } else {
        // A digital picture has no static. It drops out for a moment
        // instead.
        gain *= 1.0 - 0.85 * state.burst_strength();
        0.0
    };

    let page = state.page;
    let rows: Vec<Row> = page.options().iter().map(|&o| row(o, view)).collect();
    let every: Vec<Row> = MAIN_OPTIONS.iter().chain(SETTINGS_OPTIONS).map(|&o| row(o, view)).collect();
    let selection = state.selection();
    let picked = &rows[selection];

    // Across: the marker on the HUD's left margin, the rows after it.
    let x0 = f.mx + ARROW_W + 2;
    // If lining the values up would leave no room for the pad, they close
    // up to their labels to make some.
    let pad_min = PAD_MIN.max((PAD_MIN_PIXELS + u - 1) / u);
    let beside = w - f.mx - (pad_min * 4 / 3 + 7);
    let cols = Some(columns(&every, x0, beside, SIZE)).filter(|c| c.right <= beside);
    let cols = cols.unwrap_or_else(|| columns(&every, x0, w - 2, SIZE));
    let stack = STACKS.iter().copied().find(|s| s.fits(&f)).filter(|_| cols.right <= w - 2);
    let Some(stack) = stack else {
        // Too small for the rows: just the picture.
        shade(fb, u, |_, _| FEED * gain);
        static_noise(fb, u, noise, seed);
        return;
    };

    // Down: the rows go between the top line and the strip, a little above
    // the middle of that like the HUD's card.
    let top = stack.top(&f);
    let space = f.strip_y - stack.gap - top;
    let rows_y = top + (space - stack.height()) * 2 / 5;
    let row_y = |i: i32| rows_y + i * stack.line;
    let detail_y = row_y(MAX_ROWS - 1) + TINY_HEIGHT + DETAIL_GAP;

    // The pad takes the open part of the screen beside the rows, if that is
    // big enough for the drone to read.
    let open_x = cols.right + 6;
    let (open_top, open_bottom) = (f.top + TINY_HEIGHT + 2, f.strip_y - 3);
    let (open_w, open_h) = (w - f.mx - open_x, open_bottom - open_top);
    // The drone gets three quarters of the room it could have, so it
    // doesn't crowd the screen, but never less than it needs to read.
    let room = (open_w * 3 / 4).min(open_h * 17 / 20);
    let pad_w = (room * 3 / 4).max(pad_min);
    let pad = (room >= pad_min).then(|| (open_x + open_w / 2, open_top + open_h / 2 + pad_w * 3 / 20));

    // The picture steps back, with a pool of light left round the pad. The
    // drone is lit in full. Static is part of the picture, so it goes over
    // all of that and under the HUD.
    match pad {
        Some((px, py)) => {
            let reach = pad_w as f32 * 0.8;
            shade(fb, u, |x, y| {
                let (dx, dy) = ((x - px) as f32, (y - py) as f32 * 1.5);
                let d = ((dx * dx + dy * dy).sqrt() / reach).min(1.0);
                FEED + POOL * (1.0 - d * d) * (1.0 - d * d)
            });
            let shot = Shot { x: (px * u) as f32, y: (py * u) as f32, width: (pad_w * u) as f32 };
            drone_model::draw(fb, shot, state.hangar.table(), &state.hangar.crafts());
        }
        None => shade(fb, u, |_, _| FEED),
    }
    if gain < 1.0 {
        shade(fb, u, |_, _| gain);
    }
    static_noise(fb, u, noise, seed);
    if state.boot < BOOT_LINK + HUD_DELAY {
        return;
    }

    let mut c = Canvas { fb, u };

    // The title, top left where the flight timer goes.
    let mut title_end = 0;
    if stack.title {
        let title = if page == Page::Main { "FLIGHTTY" } else { "SETTINGS" };
        let tw = spaced_width(title);
        soften(&mut c, f.mx, f.top, tw, SMALL_HEIGHT, 0.45);
        c.spaced(title, f.mx, f.top, ACCENT);
        title_end = f.mx + tw;
    }

    // A notice goes top middle as in flight, and the radio chip keeps clear
    // of it. One too long for the line loses its end.
    let mut chip_left = if stack.title { title_end + 6 } else { w / 3 };
    if let Some((text, age)) = &state.notice {
        let from = if stack.title { title_end + 4 } else { f.mx };
        let fit = ((w - f.mx - from + 1) / SIZE.advance()).max(0) as usize;
        let text: String = text.chars().take(fit).collect();
        let tw = SIZE.width(&text);
        let x = ((w - tw) / 2).max(from);
        draw_notice(&mut c, &f, &text, x, age / NOTICE_TIME);
        chip_left = chip_left.max(x + tw + 6);
    }
    input_chip(&mut c, &f, view.controller, state.radio_changed, chip_left);

    // The rows, on the same soft shade as the HUD's card. The line about
    // the picked one stops short of the pad.
    let detail_room = pad.map_or(w - f.mx, |(px, _)| px - pad_w / 2 - 2) - x0;
    let detail = detail(view, picked)
        .filter(|_| stack.detail)
        .and_then(|(variants, color)| variants.into_iter().find(|t| SIZE.width(t) <= detail_room).map(|t| (t, color)));
    let block_h = row_y(rows.len() as i32 - 1) + TINY_HEIGHT - rows_y;
    soften(&mut c, f.mx, rows_y, cols.right - f.mx, block_h, 0.5);
    if let Some((text, _)) = &detail {
        soften(&mut c, x0, detail_y, SIZE.width(text), TINY_HEIGHT, 0.45);
    }

    // The marker, sliding between rows.
    let marker_y = row_y(0) as f32 + state.marker * stack.line as f32;
    c.arrow(f.mx, marker_y.round() as i32, true, ACCENT);
    for (i, r) in rows.iter().enumerate() {
        draw_row(&mut c, view, &cols, r, i == selection, x0, row_y(i as i32), w);
    }
    if let Some((text, color)) = &detail {
        c.write(SIZE, text, x0, detail_y, *color);
    }

    // The strip: what the row does on the left, how to move on the right.
    // When they don't all fit the row's lesser keys go first, then the way
    // to move, so what the row's main key does always shows.
    let room = w - 2 * f.mx;
    let mut left = action_hints(view, picked);
    let mut right = nav_hints(view);
    let wide = |left: &[Hint], right: &[Hint]| hints_width_in(SIZE, left) + STRIP_GAP + hints_width_in(SIZE, right) > room;
    while left.len() > 1 && wide(&left, &right) {
        left.pop();
    }
    while !right.is_empty() && wide(&left, &right) {
        right.pop();
    }
    if hints_width_in(SIZE, &left) > room {
        left.clear();
    }
    key_strip(&mut c, &f, &left, &right);
}

/// One row: its label, its value and, on the picked row, the arrows that
/// say what left and right do. `w` is where the screen ends.
#[allow(clippy::too_many_arguments)]
fn draw_row(c: &mut Canvas, view: &MenuView, cols: &Columns, r: &Row, selected: bool, x0: i32, y: i32, w: i32) {
    let state = view.state;
    let size = SIZE;
    let flash = state.flash.filter(|f| f.age < FLASH_TIME);
    // Arrows are five units tall, centered on the text.
    let arrow_dy = (size.height() - 5) / 2;
    // FLY is the way into the air, so it takes the accent when picked.
    let label_color = match (selected, r.option) {
        (true, MenuOption::Fly) => ACCENT,
        (true, _) => SELECTED,
        _ => LABEL,
    };
    c.write(size, r.label, x0, y, label_color);
    let mut end = x0 + size.width(r.label);

    if let Some(value) = &r.value {
        let value_x = cols.value_x(r, x0);
        let editing = r.option == MenuOption::Map && state.map_entry.is_some();
        let lit = flash.filter(|f| f.option == r.option).map(|f| 1.0 - f.age / FLASH_TIME);
        let mut color = if selected { SELECTED } else { VALUE };
        if r.option == MenuOption::Radio && view.controller.is_none() {
            color = DIM;
        }
        if let Some(k) = lit {
            color = color.lerp(ACCENT, k);
        }
        if editing {
            // The digits typed so far and a blinking cursor after them.
            let typed = state.map_entry.as_deref().unwrap_or("");
            c.write(size, typed, value_x, y, ACCENT);
            end = value_x + typed.len() as i32 * size.advance();
            if (state.clock * 2.5) as i32 % 2 == 0 {
                c.fill(end, y + size.height() - 1, size.advance() - 1, 1, ACCENT);
            }
            return;
        }
        c.write(size, value, value_x, y, color);
        end = value_x + size.width(value);
        if selected && cols.arrows && (r.arrows.0 || r.arrows.1) {
            for (dir, works) in [(-1, r.arrows.0), (1, r.arrows.1)] {
                if !works {
                    continue;
                }
                let pushed = lit.filter(|_| flash.is_some_and(|f| f.dir == dir));
                let color = pushed.map_or(ARROW, |k| ARROW.lerp(ACCENT, k));
                // The pushed arrow hops a unit outward for a moment.
                let hop = if pushed.is_some_and(|k| k > 0.6) { dir } else { 0 };
                let x = if dir < 0 { value_x - ARROW_GAP - ARROW_W } else { end + ARROW_GAP };
                c.arrow(x + hop, y + arrow_dy, dir > 0, color);
            }
        }
    }
    if selected && r.opens && end + ARROW_GAP + 1 + ARROW_W <= w {
        c.arrow(end + ARROW_GAP + 1, y + arrow_dy, true, ARROW);
    }
}

/// Ease out: fast at first, settling at 1.
fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t) * (1.0 - t)
}

/// The goggles powering on: the screen opens from a line, then a few lines
/// check the link over faint static.
fn boot_screen(fb: &mut Framebuffer, view: &MenuView, u: i32, f: &Frame, seed: u32) {
    let (w, h) = (f.w, f.h);
    let boot = view.state.boot;
    fb.color.fill(INK);
    let mut c = Canvas { fb, u };
    let glow = Color::new(18, 21, 32);
    if boot < BOOT_POWER {
        // A bright line grows from the middle, then opens up and down.
        let p = boot / BOOT_POWER;
        let across = ((w as f32 * ease(p / 0.5)) as i32).max(2);
        let open = ((p - 0.5) / 0.5).clamp(0.0, 1.0);
        let tall = ((h as f32 * open * open) as i32).max(1);
        c.fill((w - across) / 2, (h - tall) / 2, across, tall, glow.lerp(SELECTED, 1.0 - open));
        return;
    }
    c.fill(0, 0, w, h, glow);
    if view.video.is_analog() {
        static_noise(c.fb, u, 0.1, seed);
    }

    let t = boot - BOOT_POWER;
    let size = SIZE;
    let (adv, fh) = (size.advance(), size.height());
    let line = fh + 3;
    let title = "FLIGHTTY";
    let title_w = spaced_width(title);
    // A label column, then the values or the link bar.
    let (label_w, value_chars) = (6 * adv, 12);
    let block_w = label_w + value_chars * adv - 1;
    let lines: [(&str, String); 3] = [
        ("RADIO", view.controller.map_or("KEYBOARD".into(), |n| short_name(n, value_chars as usize))),
        ("DRONE", view.drone_label.into()),
        ("MAP", format!("{:06}", view.map)),
    ];
    let block_h = SMALL_HEIGHT + line + 4 * line - (line - fh);
    if block_w + 4 > w || block_h + 4 > h {
        if title_w + 4 <= w && SMALL_HEIGHT + 4 <= h {
            c.spaced(title, (w - title_w) / 2, (h - SMALL_HEIGHT) / 2, ACCENT);
        }
        return;
    }
    let x = (w - block_w) / 2;
    let mut y = (h - block_h) / 2;
    c.spaced(title, (w - title_w) / 2, y, ACCENT);
    y += SMALL_HEIGHT + line;

    // The link bar fills while the other lines come up under it.
    let link_time = BOOT_LINK - BOOT_POWER - 0.25;
    let p = (t / link_time).clamp(0.0, 1.0);
    c.write(size, "LINK", x, y, LABEL);
    if p < 1.0 {
        let bar_w = value_chars * adv - 1;
        c.outline(x + label_w, y, bar_w, fh, FRAME);
        c.fill(x + label_w + 1, y + 1, ((bar_w - 2) as f32 * p) as i32, fh - 2, ACCENT);
    } else {
        c.write(size, "●", x + label_w, y, RADIO_ON);
        c.write(size, "VIDEO OK", x + label_w + 2 * adv, y, RADIO_ON);
    }
    for (i, (label, value)) in lines.iter().enumerate() {
        let at = 0.15 + 0.2 * i as f32;
        if t < at {
            break;
        }
        let ly = y + (i as i32 + 1) * line;
        c.write(size, label, x, ly, LABEL);
        // Each value lands lit and cools.
        c.write(size, value, x + label_w, ly, SELECTED.lerp(ACCENT, 1.0 - ease((t - at) / 0.3)));
    }
}

/// A few ways to say something about the picked row, longest first, and the
/// color to say it in.
fn detail(view: &MenuView, row: &Row) -> Option<(Vec<String>, Color)> {
    let lines: Vec<String> = match row.option {
        MenuOption::Fly => {
            return Some(match view.controller {
                Some(name) => {
                    let name = short_name(name, 14);
                    (vec![format!("WITH {name}  THROTTLE DOWN TO START"), format!("WITH {name}")], RADIO_ON)
                }
                None => (vec!["WITH KEYBOARD".into()], DETAIL),
            });
        }
        MenuOption::Drone => vec![view.drone_summary.into()],
        MenuOption::Map if view.state.map_entry.is_some() => {
            vec![format!("TYPE A MAP SEED, UP TO {MAP_DIGITS} DIGITS"), "TYPE A MAP SEED".into()]
        }
        MenuOption::Map => vec!["SAME SEED, SAME MAP".into()],
        MenuOption::Settings => vec!["RADIO  MUSIC  SCREEN  VIDEO".into(), "RADIO  MUSIC  SCREEN".into()],
        MenuOption::Video if view.video.is_analog() => {
            vec!["STATIC THAT GROWS WITH RANGE".into(), "STATIC WITH RANGE".into()]
        }
        MenuOption::Video => vec!["A CLEAN PICTURE".into()],
        MenuOption::Radio if view.controller.is_some() => vec!["SET UP THE STICKS".into()],
        MenuOption::Radio => vec!["PLUG IN A RADIO OR GAMEPAD".into(), "PLUG IN A RADIO".into()],
        MenuOption::Screen if !view.kitty_supported => {
            vec!["NO KITTY GRAPHICS IN THIS TERMINAL".into(), "NO KITTY GRAPHICS".into()]
        }
        _ => return None,
    };
    Some((lines, DETAIL))
}

/// What the keys do on this row, most important first. Worded for whichever
/// the player is using.
fn action_hints(view: &MenuView, row: &Row) -> Vec<Hint> {
    let radio = view.radio_hints();
    let pick = if radio { "SWITCH" } else { "ENTER" };
    let both = if radio { "STICK ←→" } else { "←→" };
    let left = if radio { "STICK ←" } else { "←" };
    let right = if radio { "STICK →" } else { "→" };
    if row.option == MenuOption::Map && view.state.map_entry.is_some() {
        return vec![hint("ENTER", "LOAD"), hint("ESC", "CANCEL")];
    }
    match row.option {
        MenuOption::Fly => vec![hint(pick, "FLY")],
        MenuOption::Drone if radio => vec![hint(both, "CHANGE")],
        MenuOption::Drone => vec![hint(both, "CHANGE"), hint("N", "NEXT")],
        MenuOption::Map => {
            let mut v = vec![hint(right, "NEW")];
            if view.has_previous_map {
                v.push(hint(left, "LAST"));
            }
            if !radio {
                v.push(hint("0-9", "TYPE"));
            }
            v
        }
        MenuOption::Settings => vec![hint(pick, "OPEN")],
        MenuOption::Quit => vec![hint(pick, "QUIT")],
        MenuOption::Radio if view.controller.is_some() => vec![hint(pick, "SET UP")],
        MenuOption::Radio => vec![hint(pick, "OPEN")],
        MenuOption::Music => {
            let mut v = vec![hint(both, if view.muted { "TURN ON" } else { "TURN OFF" })];
            if !radio {
                v.push(hint("M", "ANY TIME"));
                v.push(hint("[ ]", "TRACK"));
            }
            v
        }
        MenuOption::Screen if view.kitty_supported => {
            let other = screen_name(view.render_mode.toggle(true));
            let mut v = vec![hint(both, &format!("USE {other}"))];
            if !radio {
                v.push(hint("TAB", "ANY TIME"));
            }
            v
        }
        MenuOption::Screen => Vec::new(),
        MenuOption::Video => {
            let mut v = vec![hint(both, &format!("USE {}", view.video.toggle().name()))];
            if !radio {
                v.push(hint("V", "ANY TIME"));
            }
            v
        }
        MenuOption::Back => vec![hint(pick, "BACK")],
    }
}

/// How to get around: up and down, and back out of the settings page.
fn nav_hints(view: &MenuView) -> Vec<Hint> {
    let radio = view.radio_hints();
    let mut v = vec![hint(if radio { "STICK ↑↓" } else { "↑↓" }, "MOVE")];
    if view.state.page == Page::Settings && !radio {
        v.push(hint("ESC", "BACK"));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn radio_names_lose_the_brand_first() {
        assert_eq!(short_name("RadioMaster TX16S Joystick", 9), "TX16S");
        assert_eq!(short_name("Xbox Controller", 20), "XBOX CONTROLLER");
        assert_eq!(short_name("Averyveryverylongname", 6), "AVERYV");
    }

    #[test]
    fn cursor_stops_at_the_ends() {
        let mut m = MenuState::new();
        m.step(-1);
        assert_eq!(m.selected(), MenuOption::Fly);
        for _ in 0..10 {
            m.step(1);
        }
        assert_eq!(m.selected(), MenuOption::Quit);
    }

    #[test]
    fn settings_remember_the_main_cursor() {
        let mut m = MenuState::new();
        m.select(MenuOption::Settings);
        m.open(Page::Settings);
        assert_eq!(m.selected(), MenuOption::Radio);
        m.open(Page::Main);
        assert_eq!(m.selected(), MenuOption::Settings);
    }

    #[test]
    fn any_key_skips_the_power_on() {
        let mut m = MenuState::new();
        m.tick(0.02, false);
        assert!(m.boot < BOOT_LINK);
        m.skip_boot();
        assert!(m.boot >= BOOT_TIME);
    }

    #[test]
    fn a_drone_change_does_not_cut_a_new_map_short() {
        let mut m = MenuState::new();
        m.changed(MenuOption::Map, 1);
        m.tick(0.05, false);
        m.changed(MenuOption::Drone, 1);
        assert_eq!(m.burst.map(|(kind, _)| kind), Some(Burst::Map));
        for _ in 0..60 {
            m.tick(0.02, false);
        }
        assert!(m.burst.is_none());
        assert_eq!(m.burst_strength(), 0.0);
    }

    #[test]
    fn the_pad_waits_for_the_picture() {
        let mut m = MenuState::new();
        m.tick(0.02, false);
        m.tick_hangar(0.02, 0);
        assert!(m.hangar.crafts().is_empty());
        m.skip_boot();
        for _ in 0..120 {
            m.tick_hangar(1.0 / 60.0, 0);
        }
        assert_eq!(m.hangar.crafts().len(), 1);
    }

    #[test]
    fn every_stack_is_no_taller_than_the_one_before() {
        for pair in STACKS.windows(2) {
            let tall = |s: &Stack| s.height() + 2 * s.gap + if s.title { SMALL_HEIGHT } else { TINY_HEIGHT };
            assert!(tall(&pair[1]) <= tall(&pair[0]));
        }
    }

    #[test]
    fn moving_off_the_map_row_drops_a_half_typed_number() {
        let mut m = MenuState::new();
        m.select(MenuOption::Map);
        m.map_entry = Some("42".into());
        m.step(1);
        assert!(m.map_entry.is_none());
    }
}
