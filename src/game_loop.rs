use std::io::{Stdout, Write};
use std::time::{Duration, Instant};

use crossterm::event::KeyCode;
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;

use crate::app::{App, AppState, MenuOption};
use crate::input::arming::RadioSticks;
use crate::input::gamepad::GamepadInput;
use crate::render::camera;
use crate::render::framebuffer::Color;
use crate::render::rasterizer;
use crate::render::terminal::{self, FpvView, RenderMode};
use crate::input::setup::{Step, Wizard};
use crate::ui::controller_setup;
use crate::ui::hud::{self, HudView, RadioArm};
use crate::ui::video;
use crate::ui::menu::{self, Page};

/// The flight controller's rate loop needs to run this fast to stay stable.
const PHYSICS_HZ: f32 = 1000.0;
const PHYSICS_DT: f32 = 1.0 / PHYSICS_HZ;
const MAX_FRAME_TIME: f32 = 0.1;
/// Rendering a frame costs one or two milliseconds of CPU, so the cap is set
/// by what the terminal can display, not by the rasterizer. Input is sampled
/// once per frame, so this is also the stick-to-physics latency.
const TARGET_FPS: u64 = 60;
/// `thread::sleep` overshoots by a millisecond or two on macOS, which is a
/// noticeable share of a 16 ms frame. Sleep until this close to the deadline
/// and spin the rest.
const SPIN_MARGIN: Duration = Duration::from_micros(1500);
/// Speed of the camera that flies the course behind the menu, m/s.
const MENU_FLYBY_SPEED: f32 = 12.0;
/// How far ahead along the line that camera looks, m.
const MENU_FLYBY_LOOK_AHEAD: f32 = 14.0;
/// How often to retry opening the gamepad backend when it failed at startup.
const GAMEPAD_RETRY_INTERVAL: Duration = Duration::from_secs(2);
/// How often to look for a sound device when there was none.
const SOUND_RETRY_INTERVAL: Duration = Duration::from_secs(3);

pub fn run(terminal: &mut Terminal<CrosstermBackend<Stdout>>, app: &mut App) -> std::io::Result<()> {
    let mut accumulator = 0.0f32;
    let mut last_time = Instant::now();
    let frame_duration = Duration::from_secs_f64(1.0 / TARGET_FPS as f64);

    // Spawn dedicated input thread
    let input_shared = app.input.shared.clone();
    let _input_handle = crate::input::controls::spawn_input_thread(input_shared);

    loop {
        if crate::input::controls::quit_requested() {
            break;
        }
        let now = Instant::now();
        let frame_time = now.duration_since(last_time).as_secs_f32().min(MAX_FRAME_TIME);
        last_time = now;
        // Physics time only builds up while flying. Otherwise the time spent
        // in the menu would all be simulated in one go when a flight starts,
        // which froze the game for as long as that took.
        if app.state == AppState::Flying {
            accumulator += frame_time;
        } else {
            accumulator = 0.0;
        }

        // Sync input from thread
        app.input.sync_from_shared();

        // Poll gamepad. If gilrs failed to start, try again now and then so a
        // radio plugged in after launch still gets picked up.
        match app.gamepad {
            Some(ref mut gp) => {
                if gp.poll() {
                    // A radio plugged in, pulled out or swapped.
                    app.arming.radio_changed(&mut app.input.sticks);
                    // What setup found so far belongs to the old radio.
                    if app.state == AppState::ControllerSetup {
                        app.setup = Wizard::new(gp.connected);
                    }
                }
            }
            None if app.gamepad_retry_at <= now => {
                app.gamepad = GamepadInput::new();
                app.gamepad_retry_at = now + GAMEPAD_RETRY_INTERVAL;
                if app.gamepad.as_ref().is_some_and(|gp| gp.connected) {
                    app.arming.radio_changed(&mut app.input.sticks);
                }
            }
            None => {}
        }

        // Keep the music going unless it is muted. With no sound device,
        // look for one now and then, in case one gets plugged in.
        if app.sound.is_none() && !app.muted && app.sound_retry_at <= now {
            app.sound = crate::audio::music::SoundManager::new();
            app.sound_retry_at = now + SOUND_RETRY_INTERVAL;
        }
        if !app.muted {
            if let Some(ref mut sound) = app.sound {
                sound.play();
            }
        }
        // A track that starts on its own gets its name shown briefly.
        if let Some(n) = app.sound.as_mut().and_then(|s| s.take_started()) {
            match app.state {
                AppState::Menu => app.menu.notify(format!("TRACK {n}")),
                AppState::Flying => app.hud.notify(format!("TRACK {n}")),
                _ => {}
            }
        }

        // Save state before input handling to detect transitions
        let state_before = app.state;

        match app.state {
            AppState::Menu => {
                handle_menu_input(app);
                if !app.running {
                    break;
                }
            }
            AppState::Flying => {
                handle_flying_input(app, frame_time);
            }
            AppState::ControllerSetup => {
                handle_setup_input(app, frame_time);
            }
        }

        // If state changed, skip rendering this frame (clear already handled)
        if app.state != state_before {
            continue;
        }

        // Size the framebuffer after input, so a render mode switch this frame
        // is drawn at the new mode's size.
        let size = terminal.size()?;
        app.resize_framebuffer(size.width, size.height);

        // Render current state
        match app.state {
            AppState::Menu => {
                render_menu_backdrop(app, frame_time);
                let controller = app.gamepad.as_ref().filter(|gp| gp.connected).map(|gp| gp.name.as_str());
                app.menu.tick(frame_time, controller.is_some());
                app.menu.tick_hangar(frame_time, app.profile_index);
                let view = menu::MenuView {
                    state: &app.menu,
                    drone_label: app.drone_label(),
                    drone_summary: app.drone_summary(),
                    map: app.scene.seed,
                    has_previous_map: !app.map_history.is_empty(),
                    muted: app.muted,
                    video: app.video,
                    render_mode: app.render_mode,
                    kitty_supported: app.kitty_supported,
                    controller,
                };
                menu::render_menu(&mut app.framebuffer, &view);
                render_frame(terminal, app, size)?;
            }
            AppState::Flying => {
                let connected = app.gamepad.as_ref().is_some_and(|gp| gp.connected);
                app.menu.tick(frame_time, connected);
                run_flying_frame(app, &mut accumulator, frame_time);
                render_frame(terminal, app, size)?;
            }
            AppState::ControllerSetup => {
                render_menu_backdrop(app, frame_time);
                let gamepad = app.gamepad.as_ref().filter(|gp| gp.connected);
                app.menu.tick(frame_time, gamepad.is_some());
                app.setup_flash.tick(frame_time, &app.setup);
                let view = controller_setup::SetupView {
                    wizard: &app.setup,
                    radio: gamepad.map(|gp| controller_setup::Radio {
                        channels: &gp.channels,
                        saved: gp.sticks_through(&gp.mapping),
                        found: gp.sticks_through(&app.setup.mapping()),
                    }),
                    controller: gamepad.map(|gp| gp.name.as_str()),
                    radio_changed: app.menu.radio_changed(),
                    radio_hints: gamepad.is_some() && !app.menu.keyboard_last,
                    flash: &app.setup_flash,
                    render_mode: app.render_mode,
                };
                controller_setup::render(&mut app.framebuffer, &view);
                render_frame(terminal, app, size)?;
            }
        }

        // Frame pacing. If the frame overran there is nothing to wait for.
        let deadline = now + frame_duration;
        let wake = deadline - SPIN_MARGIN;
        let t = Instant::now();
        if t < wake {
            std::thread::sleep(wake - t);
        }
        while Instant::now() < deadline {
            std::hint::spin_loop();
        }
    }

    Ok(())
}

/// Radio stick deflection that counts as a push in the menu, and the point it
/// has to come back inside before the next push counts.
const MENU_STICK_PUSH: f32 = 0.6;
const MENU_STICK_RELEASE: f32 = 0.3;

/// One step from a held stick: -1, 0 or 1. `held` keeps it to one step per
/// push.
fn stick_step(value: f32, held: &mut bool) -> i32 {
    if value.abs() < MENU_STICK_RELEASE {
        *held = false;
    }
    if *held || value.abs() < MENU_STICK_PUSH {
        return 0;
    }
    *held = true;
    if value < 0.0 { -1 } else { 1 }
}

fn handle_menu_input(app: &mut App) {
    let pressed = |app: &App, keys: &[KeyCode]| keys.iter().any(|&k| app.input.was_pressed(k));
    let mut vertical = 0;
    let mut change = 0;
    // Arrows, WASD and vim's HJKL all move the same way.
    if pressed(app, &[KeyCode::Up, KeyCode::Char('k'), KeyCode::Char('w')]) {
        vertical = -1;
    }
    if pressed(app, &[KeyCode::Down, KeyCode::Char('j'), KeyCode::Char('s')]) {
        vertical = 1;
    }
    if pressed(app, &[KeyCode::Left, KeyCode::Char('h'), KeyCode::Char('a')]) {
        change = -1;
    }
    if pressed(app, &[KeyCode::Right, KeyCode::Char('l'), KeyCode::Char('d')]) {
        change = 1;
    }
    let mut enter = pressed(app, &[KeyCode::Enter, KeyCode::Char(' ')]);
    let back = pressed(app, &[KeyCode::Esc, KeyCode::Backspace, KeyCode::Char('q')]);
    let next_drone = app.input.was_pressed(KeyCode::Char('n'));
    let music_key = app.input.was_pressed(KeyCode::Char('m'));
    let track_key = track_key(app);
    let screen_key = app.input.was_pressed(KeyCode::Tab);
    let video_key = app.input.was_pressed(KeyCode::Char('v'));
    let digits: String = app
        .input
        .pressed
        .iter()
        .filter_map(|k| match k {
            KeyCode::Char(c) if c.is_ascii_digit() => Some(*c),
            _ => None,
        })
        .collect();
    if !app.input.pressed.is_empty() {
        app.menu.keyboard_last = true;
        // Any key cuts the power-on short, and still does its job.
        app.menu.skip_boot();
    }

    // The radio steps through the menu with the right stick: pitch forward
    // is up, roll moves left and right. Any button or switch is enter.
    if let Some(gp) = app.gamepad.as_ref().filter(|gp| gp.connected) {
        let [up_down, left_right] = &mut app.menu.stick_held;
        let stick_v = stick_step(gp.sticks.pitch, up_down);
        let stick_h = stick_step(gp.sticks.roll, left_right);
        if stick_v != 0 || stick_h != 0 || gp.button_pressed {
            app.menu.keyboard_last = false;
            app.menu.skip_boot();
        }
        if stick_v != 0 {
            vertical = stick_v;
        }
        if stick_h != 0 {
            change = stick_h;
        }
        enter |= gp.button_pressed;
    }

    // Typing a map seed takes the keyboard until it is loaded or dropped.
    // Moving up or down drops it too.
    if app.menu.map_entry.is_some() && vertical == 0 {
        type_map_number(app);
        return;
    }

    app.menu.step(vertical);

    // Shortcuts that work from anywhere in the menu. When the row they
    // change is on screen it lights up, otherwise a notice says what
    // happened.
    if next_drone {
        app.next_drone();
        show_change(app, MenuOption::Drone, 1, format!("DRONE {}", app.drone_label()));
        app.menu.burst(menu::Burst::Drone);
    }
    if music_key {
        let notice = toggle_music(app);
        if notice == NO_SOUND {
            app.menu.notify(notice);
        } else {
            show_change(app, MenuOption::Music, 1, notice.into());
        }
    }
    if let Some(forward) = track_key {
        if let Some(notice) = skip_track(app, forward) {
            app.menu.notify(notice);
        }
    }
    if screen_key {
        switch_screen(app, 1);
    }
    if video_key {
        let notice = toggle_video(app);
        show_change(app, MenuOption::Video, 1, notice);
    }

    if back {
        // Back leaves the settings page. On the main page it only moves the
        // cursor to QUIT, which still wants a press to go.
        match app.menu.page {
            Page::Settings => app.menu.open(Page::Main),
            Page::Main => app.menu.select(MenuOption::Quit),
        }
        return;
    }

    let option = app.menu.selected();
    match option {
        MenuOption::Fly if enter => {
            app.reset();
            app.input.release_keys();
            app.state = AppState::Flying;
            app.needs_clear = true;
        }
        MenuOption::Drone if change < 0 => {
            app.previous_drone();
            app.menu.changed(option, -1);
        }
        MenuOption::Drone if change > 0 || enter => {
            app.next_drone();
            app.menu.changed(option, 1);
        }
        MenuOption::Map if !digits.is_empty() => {
            app.menu.map_entry = Some(String::new());
            type_map_number(app);
        }
        MenuOption::Map if change < 0 => {
            if app.previous_map() {
                app.menu.changed(option, -1);
            } else {
                app.menu.notify("NO EARLIER SEED YET");
            }
        }
        MenuOption::Map if change > 0 || enter => {
            app.new_map();
            app.menu.changed(option, 1);
        }
        MenuOption::Settings if enter || change > 0 => app.menu.open(Page::Settings),
        MenuOption::Quit if enter => app.running = false,
        MenuOption::Radio if enter || change > 0 => {
            let connected = app.gamepad.as_ref().is_some_and(|gp| gp.connected);
            app.setup = Wizard::new(connected);
            app.state = AppState::ControllerSetup;
            app.needs_clear = true;
        }
        MenuOption::Music if change != 0 || enter => {
            if toggle_music(app) == NO_SOUND {
                app.menu.notify(NO_SOUND);
            }
            app.menu.changed(option, if change == 0 { 1 } else { change });
        }
        MenuOption::Screen if change != 0 || enter => switch_screen(app, if change == 0 { 1 } else { change }),
        MenuOption::Video if change != 0 || enter => {
            toggle_video(app);
            app.menu.changed(option, if change == 0 { 1 } else { change });
        }
        MenuOption::Back if enter || change < 0 => app.menu.open(Page::Main),
        _ => {}
    }
}

/// Feed this frame's keys to the map seed being typed. Enter loads it,
/// Esc drops it and backspace takes off a digit.
fn type_map_number(app: &mut App) {
    let keys = app.input.pressed.clone();
    let Some(entry) = app.menu.map_entry.as_mut() else { return };
    for key in keys {
        match key {
            KeyCode::Char(c) if c.is_ascii_digit() && entry.len() < menu::MAP_DIGITS => entry.push(c),
            KeyCode::Backspace => {
                entry.pop();
                if entry.is_empty() {
                    app.menu.map_entry = None;
                    return;
                }
            }
            KeyCode::Esc | KeyCode::Char('q') => {
                app.menu.map_entry = None;
                return;
            }
            KeyCode::Enter => {
                let seed = entry.parse::<u32>().ok();
                app.menu.map_entry = None;
                if let Some(seed) = seed {
                    if app.open_map(seed) {
                        app.menu.changed(MenuOption::Map, 1);
                    }
                }
                return;
            }
            _ => {}
        }
    }
}

/// Light up `option` if it is on the page showing, else put up `notice`.
fn show_change(app: &mut App, option: MenuOption, dir: i32, notice: String) {
    if app.menu.page.options().contains(&option) {
        app.menu.changed(option, dir);
    } else {
        app.menu.notify(notice);
    }
}

/// What the music keys say when there is no sound device to play on.
const NO_SOUND: &str = "NO SOUND";

/// Returns what to tell the pilot.
fn toggle_music(app: &mut App) -> &'static str {
    app.muted = !app.muted;
    crate::audio::music::save_muted(app.muted);
    // Turning it back on carries on from the same spot at the top of the
    // next frame.
    if let Some(sound) = app.sound.as_mut().filter(|_| app.muted) {
        sound.pause();
    }
    match (app.muted, app.sound.is_some()) {
        (true, _) => "MUSIC OFF",
        (false, true) => "MUSIC ON",
        (false, false) => NO_SOUND,
    }
}

/// `[` for the track before and `]` for the next one, as `Some(forward)`.
fn track_key(app: &App) -> Option<bool> {
    if app.input.was_pressed(KeyCode::Char(']')) {
        Some(true)
    } else if app.input.was_pressed(KeyCode::Char('[')) {
        Some(false)
    } else {
        None
    }
}

/// Change track and say which one is on. With the music off it stays put
/// and says so, so the key press still gets an answer.
fn skip_track(app: &mut App, forward: bool) -> Option<String> {
    if app.muted {
        return Some("MUSIC OFF".into());
    }
    let Some(sound) = app.sound.as_mut() else {
        return Some(NO_SOUND.into());
    };
    if forward {
        sound.next();
    } else {
        sound.previous();
    }
    sound.take_started().map(|n| format!("TRACK {n}"))
}

fn switch_screen(app: &mut App, dir: i32) {
    if !app.kitty_supported {
        app.menu.notify("NO KITTY GRAPHICS HERE");
        return;
    }
    app.toggle_render_mode();
    let notice = match app.render_mode {
        RenderMode::Kitty => "SCREEN KITTY",
        RenderMode::HalfBlock => "SCREEN BLOCKS",
    };
    show_change(app, MenuOption::Screen, dir, notice.into());
}

/// Switch between analog and digital video and remember it. Returns what
/// to tell the pilot.
fn toggle_video(app: &mut App) -> String {
    app.video = app.video.toggle();
    app.video.save();
    format!("{} VIDEO", app.video.name())
}

/// The course seen from a camera flying round the race line, for behind the
/// menu.
fn render_menu_backdrop(app: &mut App, frame_time: f32) {
    let line = &app.scene.race_line;
    if line.len() < 2 {
        app.framebuffer.clear_gradient(Color::new(15, 20, 60), rasterizer::FOG_COLOR);
        return;
    }
    let n = line.len() as f32;
    app.menu_camera_s = (app.menu_camera_s + frame_time * MENU_FLYBY_SPEED) % n;
    let sample = |s: f32| {
        let s = s.rem_euclid(n);
        let i = s.floor() as usize;
        let a = line[i % line.len()];
        let b = line[(i + 1) % line.len()];
        a + (b - a) * (s - i as f32)
    };
    let eye = sample(app.menu_camera_s);
    let target = sample(app.menu_camera_s + MENU_FLYBY_LOOK_AHEAD);
    let view = nalgebra::Isometry3::look_at_rh(&eye, &target, &nalgebra::Vector3::y()).to_homogeneous();
    let aspect = app.framebuffer.width as f32 / app.framebuffer.height as f32;
    let proj = camera::projection_matrix(100.0, aspect);
    rasterizer::render_scene(
        &mut app.framebuffer,
        &app.scene.meshes,
        &(proj * view),
        &eye,
        &mut app.raster_verts,
        &mut app.draw_order,
    );
}

fn handle_flying_input(app: &mut App, frame_time: f32) {
    if app.input.was_pressed(KeyCode::Esc) || app.input.was_pressed(KeyCode::Char('q')) {
        app.state = AppState::Menu;
        app.menu.open(Page::Main);
        app.menu.arrive();
        app.hud.clear_notices();
        app.needs_clear = true;
        return;
    }

    // Reset
    if app.input.was_pressed(KeyCode::Char('r')) {
        app.reset();
    }

    // Swap drone and respawn
    if app.input.was_pressed(KeyCode::Char('n')) {
        app.next_drone();
        app.reset();
        app.hud.drone_changed();
    }

    // Render mode toggle
    if app.input.was_pressed(KeyCode::Tab) {
        app.toggle_render_mode();
    }

    // Analog or digital video
    if app.input.was_pressed(KeyCode::Char('v')) {
        let notice = toggle_video(app);
        app.hud.notify(notice);
    }

    // Music on and off, and the track before or after
    if app.input.was_pressed(KeyCode::Char('m')) {
        let notice = toggle_music(app);
        app.hud.notify(notice);
    }
    if let Some(forward) = track_key(app) {
        if let Some(notice) = skip_track(app, forward) {
            app.hud.notify(notice);
        }
    }

    // A connected radio has the sticks once it has armed. Otherwise the
    // keyboard does.
    let radio = app.gamepad.as_ref().filter(|gp| gp.connected).map(|gp| RadioSticks {
        sticks: gp.sticks,
        throttle_live: gp.throttle_live(),
    });
    if !app.arming.fly(radio, &mut app.input.sticks) {
        app.input.update_sticks(frame_time);
    }
}

fn run_flying_frame(app: &mut App, accumulator: &mut f32, frame_time: f32) {
    // Fixed timestep physics
    app.hud.begin_frame(&app.drone);
    while *accumulator >= PHYSICS_DT {
        app.hud.physics_step(&app.drone, PHYSICS_DT);
        app.physics.step(&app.config, &app.input.sticks, PHYSICS_DT);
        app.drone = app.physics.state();
        *accumulator -= PHYSICS_DT;
    }
    let gamepad = app.gamepad.as_ref().filter(|gp| gp.connected);
    let radio = gamepad.map(|gp| RadioArm {
        armed: app.arming.armed(),
        throttle: gp.sticks.throttle,
        live: gp.throttle_live(),
    });
    let armed = radio.is_none_or(|r| r.armed);
    app.hud.end_frame(&app.drone, &app.input.sticks, armed, &app.scene.race_line, frame_time);

    // Rasterize scene
    let view = camera::fpv_view_matrix(&app.drone, &app.config);
    let aspect = app.framebuffer.width as f32 / app.framebuffer.height as f32;
    let proj = camera::projection_matrix(app.config.camera_hfov_deg, aspect);
    let view_proj = proj * view;
    rasterizer::render_scene(
        &mut app.framebuffer,
        &app.scene.meshes,
        &view_proj,
        &app.drone.position,
        &mut app.raster_verts,
        &mut app.draw_order,
    );
    // Static is part of the picture, so it goes under the HUD. The pilot
    // stands at the start pad.
    app.video_clock += frame_time;
    if app.video.is_analog() {
        let (u, _, _) = crate::ui::kit::units(&app.framebuffer, app.render_mode);
        let range = (app.drone.position - app.scene.spawn_position).norm();
        let scale = app.world_scale();
        video::analog_flight(&mut app.framebuffer, u, range, scale, app.video_clock);
    }

    let view = HudView {
        hud: &app.hud,
        drone: &app.drone,
        sticks: &app.input.sticks,
        view_proj: &view_proj,
        race_line: &app.scene.race_line,
        gates: &app.scene.gates,
        drone_label: app.drone_label(),
        drone_summary: app.drone_summary(),
        controller: gamepad.map(|gp| gp.name.as_str()),
        radio_changed: app.menu.radio_changed(),
        radio,
        render_mode: app.render_mode,
    };
    hud::render(&mut app.framebuffer, &view);
}

fn handle_setup_input(app: &mut App, frame_time: f32) {
    // Word the hints for whichever was used last, as in the menu.
    if !app.input.pressed.is_empty() {
        app.menu.keyboard_last = true;
    }
    if app.gamepad.as_ref().is_some_and(|gp| gp.connected && gp.button_pressed) {
        app.menu.keyboard_last = false;
    }
    let back = app.input.was_pressed(KeyCode::Esc) || app.input.was_pressed(KeyCode::Char('q'));
    if back {
        app.state = AppState::Menu;
        app.needs_clear = true;
        return;
    }
    let connected = app.gamepad.as_ref().is_some_and(|gp| gp.connected);
    let button = app.gamepad.as_ref().is_some_and(|gp| gp.button_pressed);
    let enter = app.input.was_pressed(KeyCode::Enter) || button;
    match app.setup.step {
        Step::Ready if enter => app.setup.start(),
        Step::Review if app.input.was_pressed(KeyCode::Char('r')) => app.setup.start(),
        Step::Review if enter => {
            // Setup starts over when the radio changes, so this is the radio
            // the mapping was found on. Check anyway rather than save under
            // no name.
            if let Some(gp) = app.gamepad.as_mut().filter(|gp| gp.connected && !gp.name.is_empty()) {
                gp.mapping = app.setup.mapping();
                gp.mapping.save(&gp.name);
            }
            app.state = AppState::Menu;
            app.needs_clear = true;
            return;
        }
        _ => {}
    }
    match app.gamepad.as_ref() {
        Some(gp) => app.setup.update(&gp.channels, connected, frame_time),
        None => app.setup.update(&Default::default(), false, frame_time),
    }
}

/// Render the framebuffer to the terminal (handles both modes).
fn render_frame(
    terminal: &mut Terminal<CrosstermBackend<Stdout>>,
    app: &mut App,
    size: ratatui::layout::Size,
) -> std::io::Result<()> {
    // Clear screen on mode/state transitions to remove previous render artifacts
    if app.needs_clear {
        let _ = terminal::cleanup_kitty();
        app.kitty.reset();
        // Clear terminal screen and reset ratatui state
        write!(std::io::stdout(), "\x1b[2J\x1b[H")?;
        std::io::stdout().flush()?;
        terminal.clear()?;
        app.needs_clear = false;
    }

    match app.render_mode {
        RenderMode::Kitty => {
            app.kitty.render_frame(&app.framebuffer, size.width, size.height)?;
        }
        RenderMode::HalfBlock => {
            terminal.draw(|frame| {
                let area = frame.area();
                let fpv = FpvView {
                    framebuffer: &app.framebuffer,
                    mode: app.render_mode,
                };
                frame.render_widget(fpv, area);
            })?;
        }
    }
    Ok(())
}
