//! The menu, drawn over the course flyby. The first page holds what you pick
//! before a flight. Things you set once live on a settings page.
//!
//! The look stays quiet: a title, plain rows, a small marker on the picked
//! row and one dim line about it. The arrows that say what a row does only
//! show on the picked row, and a strip along the bottom names the
//! keys, or the radio controls, for it.

use crate::app::{MenuOption, MAIN_OPTIONS, SETTINGS_OPTIONS};
use crate::physics::profile::PROFILES;
use crate::render::framebuffer::{Color, Framebuffer};
use crate::render::terminal::RenderMode;
use crate::ui::kit::*;

/// Rows on the longest page. Both pages are laid out as if they had this
/// many, so the title stays put when you switch between them.
const MAX_ROWS: i32 = 5;
/// Most space left above the title, units.
const MAX_TOP_GAP: i32 = 8;
/// Longest map seed you can type.
pub const MAP_DIGITS: usize = 6;

/// How long a changed value stays lit, s.
const FLASH_TIME: f32 = 0.6;
/// How long a notice replaces the key hints, s.
const NOTICE_TIME: f32 = 1.8;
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
    /// A short message in place of the key hints, and its age.
    notice: Option<(String, f32)>,
    /// Seconds since the radio came or went.
    radio_changed: f32,
    radio_was: Option<bool>,
    /// Seconds the menu has been showing, for the blinking cursor.
    clock: f32,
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
    }

    pub fn notify(&mut self, text: impl Into<String>) {
        self.notice = Some((text.into(), 0.0));
    }

    /// Advance the animations by `dt` seconds.
    pub fn tick(&mut self, dt: f32, radio_connected: bool) {
        self.clock += dt;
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

/// How the parts stack up the screen, from roomiest to tightest.
#[derive(Clone, Copy)]
struct Stack {
    /// The rows' font.
    size: Size,
    title: bool,
    /// Room for the line about the picked row under the rows.
    detail: bool,
    line: i32,
    title_gap: i32,
    detail_gap: i32,
}

impl Stack {
    fn rows_h(&self) -> i32 {
        (MAX_ROWS - 1) * self.line + self.size.height()
    }

    fn height(&self) -> i32 {
        let title = if self.title { self.size.title_height() + self.title_gap } else { 0 };
        let detail = if self.detail { self.detail_gap + self.size.height() } else { 0 };
        title + self.rows_h() + detail
    }
}

const STACKS: [Stack; 8] = [
    Stack { size: Size::Small, title: true, detail: true, line: 11, title_gap: 11, detail_gap: 8 },
    Stack { size: Size::Small, title: true, detail: true, line: 10, title_gap: 7, detail_gap: 6 },
    Stack { size: Size::Small, title: true, detail: false, line: 11, title_gap: 10, detail_gap: 0 },
    Stack { size: Size::Small, title: true, detail: false, line: 10, title_gap: 7, detail_gap: 0 },
    Stack { size: Size::Small, title: true, detail: false, line: 9, title_gap: 6, detail_gap: 0 },
    Stack { size: Size::Small, title: false, detail: false, line: 10, title_gap: 0, detail_gap: 0 },
    Stack { size: Size::Small, title: false, detail: false, line: 9, title_gap: 0, detail_gap: 0 },
    Stack { size: Size::Small, title: false, detail: false, line: 8, title_gap: 0, detail_gap: 0 },
];

/// The stacks for half block mode, where the menu is drawn a font smaller.
const COMPACT_STACKS: [Stack; 5] = [
    Stack { size: Size::Tiny, title: true, detail: true, line: 7, title_gap: 6, detail_gap: 4 },
    Stack { size: Size::Tiny, title: true, detail: true, line: 7, title_gap: 4, detail_gap: 3 },
    Stack { size: Size::Tiny, title: true, detail: false, line: 7, title_gap: 4, detail_gap: 0 },
    Stack { size: Size::Tiny, title: true, detail: false, line: 6, title_gap: 3, detail_gap: 0 },
    Stack { size: Size::Tiny, title: true, detail: false, line: 6, title_gap: 2, detail_gap: 0 },
];

/// For terminals too small for the rows in the menu font, the HUD's smaller
/// one.
const TINY_STACKS: [Stack; 2] = [
    Stack { size: Size::Tiny, title: false, detail: false, line: 7, title_gap: 0, detail_gap: 0 },
    Stack { size: Size::Tiny, title: false, detail: false, line: 6, title_gap: 0, detail_gap: 0 },
];

/// Draw the menu over the flyby the caller has already put in the
/// framebuffer.
pub fn render_menu(fb: &mut Framebuffer, view: &MenuView) {
    let (u, w, h, font) = menu_units(fb, view.render_mode);
    if w < 48 || h < 40 {
        shade(fb, u, |_, _| SHADE_TEXT);
        return;
    }
    let state = view.state;
    let page = state.page;
    let rows: Vec<Row> = page.options().iter().map(|&o| row(o, view)).collect();
    let selection = state.selection();
    let picked = &rows[selection];

    // Across: rows from a left margin, with room for the marker before it.
    let sp = Space::new(font);
    let x0k = (sp.kitty(w) / 12).clamp(8, 24);
    let x0 = sp.of(x0k);
    let title = if page == Page::Main { "FLIGHTTY" } else { "SETTINGS" };

    // Down: the strip sits on the bottom edge and the rest goes in what is
    // left, dropping the detail line and then the title when short.
    let roomy = sp.kitty(h) >= 80;
    let strip_y = h - font.height() - sp.of(if roomy { 4 } else { 2 });
    let top = sp.of(if roomy { 2 } else { 1 });
    let room = strip_y - sp.of(if roomy { 3 } else { 2 }) - top;
    // The screen's font when the rows fit in it both ways, else the tiny
    // font without the title.
    let small_cols = columns(&rows, x0, w - 2, Size::Small);
    let preferred: &[Stack] = match font {
        Size::Small if small_cols.right <= w - 2 => &STACKS,
        Size::Small => &[],
        Size::Tiny => &COMPACT_STACKS,
    };
    let title_fits = |s: &Stack| !s.title || x0 + s.size.title_width(title) <= w - 2;
    let stack = preferred.iter().copied().chain(TINY_STACKS).find(|s| s.height() <= room && title_fits(s));
    let Some(stack) = stack else {
        shade(fb, u, |_, _| SHADE_TEXT);
        return;
    };
    let size = stack.size;
    let cols = if size == Size::Small { small_cols } else { columns(&rows, x0, w - 2, size) };
    // The title and the radio status keep to the top corners. The rows and
    // the line under them sit in the middle of the height, but never closer
    // to the title than its gap. On a screen they nearly fill, that puts
    // everything in one centered block.
    let title_y = top + ((room - stack.height()).max(0) / 2).min(sp.of(MAX_TOP_GAP));
    let below_title = if stack.title { title_y + size.title_height() + stack.title_gap } else { title_y };
    let block_h = stack.height() - (below_title - title_y);
    let rows_y = below_title.max(top + (room - block_h) / 2);
    let row_y = |i: i32| rows_y + i * stack.line;
    let detail_y = row_y(rows.len() as i32 - 1) + size.height() + stack.detail_gap;

    // Shade the flyby: dark behind the text, easing off to the right so the
    // course still carries the screen, and darker again along the top and
    // bottom edges for the radio status and the strip.
    let text_end = cols.right.max(if stack.title { x0 + size.title_width(title) } else { 0 });
    let ramp = (w as f32 * 0.3).max(1.0);
    let fade_top = strip_y - sp.of(14);
    let band_bottom = if stack.title { title_y + size.title_height() + sp.of(8) } else { 0 };
    let fade = sp.of(12) as f32;
    shade(fb, u, |x, y| {
        let t = ((x - text_end) as f32 / ramp).clamp(0.0, 1.0);
        let t = t * t * (3.0 - 2.0 * t);
        let mut f = SHADE_TEXT + (SHADE_OPEN - SHADE_TEXT) * t;
        if y > fade_top {
            let b = ((y - fade_top) as f32 / fade).min(1.0);
            f *= 1.0 - SHADE_STRIP * b;
        }
        if y < band_bottom {
            let b = ((band_bottom - y) as f32 / fade).min(1.0);
            f *= 1.0 - SHADE_BAND * b;
        }
        f
    });

    let mut c = Canvas { fb, u };
    if stack.title {
        c.heading(size, title, x0, title_y, ACCENT);
    }

    // The marker, sliding between rows, a letter's width before them.
    let marker_y = row_y(0) as f32 + state.marker * stack.line as f32;
    c.fill(x0 - font.advance(), marker_y.round() as i32, sp.of(2), size.height(), ACCENT);

    let flash = state.flash.filter(|f| f.age < FLASH_TIME);
    // Arrows are five units tall, centered on the text.
    let arrow_dy = (size.height() - 5) / 2;
    for (i, r) in rows.iter().enumerate() {
        let selected = i == selection;
        let y = row_y(i as i32);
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
                continue;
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

    // The line about the picked row, if there is room under the rows.
    let detail_room = (text_end + (ramp * 0.75) as i32).min(w - x0) - x0;
    let detail = detail(view, picked)
        .filter(|_| stack.detail)
        .and_then(|(variants, color)| variants.into_iter().find(|t| size.width(t) <= detail_room).map(|t| (t, color)));
    if let Some((text, color)) = &detail {
        c.write(size, text, x0, detail_y, *color);
    }

    // Radio status, top right on the title line.
    let chip_right = w - sp.of(x0k.min(16));
    if stack.title && page == Page::Main {
        let left_limit = x0 + size.title_width(title) + sp.of(10);
        radio_status(&mut c, size, view.controller, state.radio_changed, chip_right, title_y + 1, left_limit);
    }

    // The strip: what the row does on the left, how to move on the right.
    let left: Strip = if let Some((text, _)) = &state.notice {
        Strip::Text(text.clone(), ACCENT)
    } else {
        Strip::Keys(action_hints(view, picked))
    };
    let left_w = left.width(font);
    let nav = nav_hints(view);
    let nav_w = hints_width_in(font, &nav);
    if x0 + left_w + sp.of(12) + nav_w <= chip_right {
        draw_hints_in(&mut c, font, &nav, chip_right - nav_w, strip_y);
    }
    left.draw(&mut c, font, x0, strip_y, chip_right);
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
        MenuOption::Settings => vec!["RADIO  MUSIC  SCREEN".into()],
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

/// The left side of the bottom strip.
enum Strip {
    Text(String, Color),
    Keys(Vec<Hint>),
}

impl Strip {
    fn width(&self, font: Size) -> i32 {
        match self {
            Strip::Text(text, _) => font.width(text),
            Strip::Keys(hints) => hints_width_in(font, hints),
        }
    }

    /// Draw in `font` from `x`, leaving out whatever would reach past
    /// `right`.
    fn draw(&self, c: &mut Canvas, font: Size, x: i32, y: i32, right: i32) {
        match self {
            Strip::Text(text, color) => {
                let fit = ((right - x + 1) / font.advance()).max(0) as usize;
                let text: String = text.chars().take(fit).collect();
                c.write(font, &text, x, y, *color);
            }
            Strip::Keys(hints) => {
                // The tiny font if even the first hint won't fit, so a
                // narrow screen still says what the row's key does.
                let size = match hints.first() {
                    Some(h) if x + hint_width_in(font, h) > right => Size::Tiny,
                    _ => font,
                };
                let (mut x, y) = (x, y + font.height() - size.height());
                for h in hints {
                    if x + hint_width_in(size, h) > right {
                        break;
                    }
                    draw_hint_in(c, size, h, x, y);
                    x += hint_width_in(size, h) + hint_gap(size);
                }
            }
        }
    }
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
    fn moving_off_the_map_row_drops_a_half_typed_number() {
        let mut m = MenuState::new();
        m.select(MenuOption::Map);
        m.map_entry = Some("42".into());
        m.step(1);
        assert!(m.map_entry.is_none());
    }
}
