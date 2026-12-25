use crate::app::MenuOption;
use crate::render::font;
use crate::render::framebuffer::{Color, Framebuffer};
use crate::render::terminal::RenderMode;

const TITLE: Color = Color::new(255, 200, 50);
const SUBTITLE: Color = Color::new(150, 150, 190);
const SELECTED: Color = Color::new(255, 255, 255);
const SELECTED_BAR: Color = Color::new(45, 50, 95);
const NORMAL: Color = Color::new(165, 165, 190);
const VALUE: Color = Color::new(120, 200, 255);
const INFO: Color = Color::new(140, 140, 165);
const RADIO: Color = Color::new(80, 220, 255);
const HINT: Color = Color::new(110, 110, 140);

/// Characters in the widest menu row, "DRONE  < TINYWHOOP >".
const ROW_CHARS: i32 = 20;
/// Label column width, so values line up.
const LABEL_CHARS: usize = 7;

/// Everything the menu shows.
pub struct MenuView<'a> {
    pub selection: usize,
    pub options: &'a [MenuOption],
    pub drone_label: &'a str,
    pub drone_summary: &'a str,
    pub map: u32,
    pub muted: bool,
    pub render_mode: RenderMode,
    /// Name of the connected radio or gamepad, if any.
    pub controller: Option<&'a str>,
}

/// Draw the menu over whatever is in the framebuffer, which the caller fills
/// with a view of the course.
pub fn render_menu(fb: &mut Framebuffer, view: &MenuView) {
    let w = fb.width as i32;
    let h = fb.height as i32;
    if w < 16 || h < 16 {
        return;
    }
    fb.shade_rect(0, 0, w, h, 0.45);

    // Aim for the same text size in terminal cells in both render modes, but
    // shrink it until the title, the rows and the key hints fit. Kitty has
    // more pixels per cell, so it can go smaller than half blocks.
    let (px_w, _) = view.render_mode.cell_pixels();
    let cols = w / px_w as i32;
    let rows_n = view.options.len() as i32;
    let largest = (cols / 190).clamp(1, 3) as u32 * px_w;
    // Height of the rows plus `extra` more lines of text, with gaps.
    let fits = |s: u32, extra: i32| {
        let ch = 8 * s as i32;
        let needed = rows_n * line_height(s) + ch / 2 + (2 + extra) * (ch + ch / 2);
        (ROW_CHARS + 2) * 8 * s as i32 <= w && needed <= h
    };
    // Everything at the largest size that holds it, or failing that the
    // largest size that holds the title, rows and hints.
    let scale = (1..=largest)
        .rev()
        .find(|&s| fits(s, 4))
        .or_else(|| (1..=largest).rev().find(|&s| fits(s, 0)))
        .unwrap_or(1);
    let char_h = 8 * scale as i32;
    let line_h = line_height(scale);
    let title_scale = if 8 * 8 * scale as i32 * 2 <= w * 9 / 10 && fits(scale, 5) { scale * 2 } else { scale };

    // Stack the parts top to bottom. The rows, title and key hints always
    // show. The rest drops out, least useful first, when there is no room.
    let panel_h = rows_n * line_h + char_h / 2;
    let mut parts = vec![(Part::Title, 8 * title_scale as i32), (Part::Panel, panel_h), (Part::Hint, char_h)];
    for (part, at) in [(Part::Status, 2), (Part::Info, 2), (Part::Subtitle, 1)] {
        let used: i32 = parts.iter().map(|p| p.1).sum::<i32>() + parts.len() as i32 * char_h / 2;
        if used + line_h <= h {
            parts.insert(at, (part, char_h));
        }
    }
    let total: i32 = parts.iter().map(|p| p.1).sum();
    let gap = ((h - total) / (parts.len() as i32 + 1)).clamp(1, char_h * 2);
    let mut y = (h - total - gap * (parts.len() as i32 - 1)) / 2;

    let centered = |text: &str, s: u32| (w - text.len() as i32 * 8 * s as i32) / 2;
    for (part, height) in parts {
        match part {
            Part::Title => {
                let title = "FLIGHTTY";
                font::draw_string(fb, title, centered(title, title_scale), y, TITLE, None, title_scale);
            }
            Part::Subtitle => {
                let sub = "TERMINAL EDITION";
                font::draw_string(fb, sub, centered(sub, scale), y, SUBTITLE, None, scale);
            }
            Part::Panel => draw_rows(fb, view, y, scale),
            Part::Info => {
                font::draw_string(fb, view.drone_summary, centered(view.drone_summary, scale), y, INFO, None, scale);
            }
            Part::Status => {
                let status = match view.controller {
                    Some(name) => {
                        let name: String = name.to_uppercase().chars().take(ROW_CHARS as usize - 7).collect();
                        format!("RADIO: {name}")
                    }
                    None => "NO RADIO: KEYBOARD".to_string(),
                };
                let color = if view.controller.is_some() { RADIO } else { HINT };
                font::draw_string(fb, &status, centered(&status, scale), y, color, None, scale);
            }
            Part::Hint => {
                let hint = "ENTER OK  < > CHANGE";
                font::draw_string(fb, hint, centered(hint, scale), y, HINT, None, scale);
            }
        }
        y += height + gap;
    }
}

#[derive(Clone, Copy)]
enum Part {
    Title,
    Subtitle,
    Panel,
    Info,
    Status,
    Hint,
}

fn line_height(scale: u32) -> i32 {
    let ch = 8 * scale as i32;
    ch + (ch / 4).max(2)
}

/// The menu rows in a dark panel, values lined up after the labels.
fn draw_rows(fb: &mut Framebuffer, view: &MenuView, top: i32, scale: u32) {
    let char_w = 8 * scale as i32;
    let char_h = 8 * scale as i32;
    let line_h = line_height(scale);
    let rows: Vec<(String, Option<String>)> = view.options.iter().map(|o| row(o, view)).collect();
    let panel_w = (ROW_CHARS + 2) * char_w;
    let panel_h = rows.len() as i32 * line_h + char_h / 2;
    let panel_x = (fb.width as i32 - panel_w) / 2;
    fb.shade_rect(panel_x, top, panel_w, panel_h, 0.4);

    let text_x = panel_x + char_w;
    for (i, (label, value)) in rows.iter().enumerate() {
        let bar_y = top + char_h / 4 + i as i32 * line_h;
        let y = bar_y + (line_h - char_h) / 2;
        let selected = i == view.selection;
        if selected {
            font::fill_rect(fb, panel_x, bar_y, panel_w, line_h, SELECTED_BAR);
        }
        let color = if selected { SELECTED } else { NORMAL };
        font::draw_string(fb, label, text_x, y, color, None, scale);
        if let Some(value) = value {
            let shown = if selected { format!("< {value} >") } else { format!("  {value}") };
            let x = text_x + LABEL_CHARS as i32 * char_w;
            font::draw_string(fb, &shown, x, y, if selected { SELECTED } else { VALUE }, None, scale);
        }
    }
}

/// Label and value for one row.
fn row(option: &MenuOption, view: &MenuView) -> (String, Option<String>) {
    let pad = |s: &str| format!("{s:<LABEL_CHARS$}");
    match option {
        MenuOption::Fly => ("FLY".into(), None),
        MenuOption::Drone => (pad("DRONE"), Some(view.drone_label.to_string())),
        MenuOption::Map => (pad("MAP"), Some(format!("{:06}", view.map))),
        MenuOption::Controller => ("CONTROLLER SETUP".into(), None),
        MenuOption::Music => (pad("MUSIC"), Some(if view.muted { "OFF" } else { "ON" }.into())),
        MenuOption::Screen => {
            let mode = match view.render_mode {
                RenderMode::Kitty => "KITTY",
                RenderMode::HalfBlock => "BLOCKS",
            };
            (pad("SCREEN"), Some(mode.into()))
        }
        MenuOption::Quit => ("QUIT".into(), None),
    }
}
