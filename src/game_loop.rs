use std::io::{Stdout, Write};
use std::time::{Duration, Instant};

use crossterm::event::KeyCode;
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;

use crate::app::{App, AppState, MenuOption, MENU_OPTIONS};
use crate::audio::music::Track;
use crate::input::controls::StickState;
use crate::input::gamepad::GamepadInput;
use crate::physics::drone::DroneState;
use crate::render::camera;
use crate::render::font;
use crate::render::framebuffer::{Color, Framebuffer};
use crate::render::rasterizer;
use crate::render::terminal::{self, FpvView, RenderMode};
use crate::input::setup::{Step, Wizard};
use crate::ui::controller_setup;
use crate::ui::menu;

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

pub fn run(terminal: &mut Terminal<CrosstermBackend<Stdout>>, app: &mut App) -> std::io::Result<()> {
    let mut accumulator = 0.0f32;
    let mut last_time = Instant::now();
    let frame_duration = Duration::from_secs_f64(1.0 / TARGET_FPS as f64);

    // Spawn dedicated input thread
    let input_shared = app.input.shared.clone();
    let _input_handle = crate::input::controls::spawn_input_thread(input_shared);

    loop {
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
                    app.flight_controls_armed = false;
                }
            }
            None if app.gamepad_retry_at <= now => {
                app.gamepad = GamepadInput::new();
                app.gamepad_retry_at = now + GAMEPAD_RETRY_INTERVAL;
            }
            None => {}
        }

        // Get terminal size + resize framebuffer
        let size = terminal.size()?;
        app.resize_framebuffer(size.width, size.height);

        // State dispatch
        // Music follows state (unless muted)
        if !app.muted {
            if let Some(ref mut sound) = app.sound {
                match app.state {
                    AppState::Menu | AppState::ControllerSetup => sound.play(Track::Menu),
                    AppState::Flying => sound.play(Track::Flight),
                }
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
                handle_flying_input(app, frame_time, &mut accumulator);
            }
            AppState::ControllerSetup => {
                handle_setup_input(app, frame_time);
            }
        }

        // If state changed, skip rendering this frame (clear already handled)
        if app.state != state_before {
            continue;
        }

        // Render current state
        match app.state {
            AppState::Menu => {
                render_menu_backdrop(app, frame_time);
                let controller = app.gamepad.as_ref().filter(|gp| gp.connected).map(|gp| gp.name.as_str());
                let view = menu::MenuView {
                    selection: app.menu_selection,
                    options: MENU_OPTIONS,
                    drone_label: app.drone_label(),
                    drone_summary: app.drone_summary(),
                    map: app.scene.seed,
                    muted: app.muted,
                    render_mode: app.render_mode,
                    controller,
                };
                menu::render_menu(&mut app.framebuffer, &view);
                render_frame(terminal, app, size)?;
            }
            AppState::Flying => {
                run_flying_frame(app, &mut accumulator);
                render_frame(terminal, app, size)?;
            }
            AppState::ControllerSetup => {
                let radio = app.gamepad.as_ref().filter(|gp| gp.connected).map(|gp| controller_setup::Radio {
                    channels: &gp.channels,
                    saved: gp.sticks_through(&gp.mapping),
                    found: gp.sticks_through(&app.setup.mapping()),
                });
                controller_setup::render(&mut app.framebuffer, &app.setup, radio.as_ref());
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
    if pressed(app, &[KeyCode::Up, KeyCode::Char('i'), KeyCode::Char('w')]) {
        vertical = -1;
    }
    if pressed(app, &[KeyCode::Down, KeyCode::Char('k'), KeyCode::Char('s')]) {
        vertical = 1;
    }
    if pressed(app, &[KeyCode::Left, KeyCode::Char('j'), KeyCode::Char('a')]) {
        change = -1;
    }
    if pressed(app, &[KeyCode::Right, KeyCode::Char('l'), KeyCode::Char('d')]) {
        change = 1;
    }
    let mut enter = app.input.was_pressed(KeyCode::Enter);

    // The radio steps through the menu with the right stick: pitch forward
    // is up, roll moves left and right. Any button or switch is enter.
    if let Some(gp) = app.gamepad.as_ref().filter(|gp| gp.connected) {
        let [up_down, left_right] = &mut app.menu_stick_held;
        vertical = match stick_step(gp.sticks.pitch, up_down) {
            0 => vertical,
            step => step,
        };
        change = match stick_step(gp.sticks.roll, left_right) {
            0 => change,
            step => step,
        };
        enter |= gp.button_pressed;
    }

    let count = MENU_OPTIONS.len() as i32;
    app.menu_selection = (app.menu_selection as i32 + vertical).clamp(0, count - 1) as usize;

    if app.input.was_pressed(KeyCode::Char('n')) {
        app.next_drone();
    }

    match MENU_OPTIONS[app.menu_selection] {
        MenuOption::Fly if enter => {
            app.reset();
            app.state = AppState::Flying;
            app.needs_clear = true;
        }
        MenuOption::Drone if change < 0 => app.previous_drone(),
        MenuOption::Drone if change > 0 || enter => app.next_drone(),
        MenuOption::Map if change != 0 || enter => app.new_map(),
        MenuOption::Controller if enter => {
            let connected = app.gamepad.as_ref().is_some_and(|gp| gp.connected);
            app.setup = Wizard::new(connected);
            app.state = AppState::ControllerSetup;
            app.needs_clear = true;
        }
        MenuOption::Music if change != 0 || enter => {
            app.muted = !app.muted;
            // Unmuting restarts the music at the top of the next frame.
            if let Some(sound) = app.sound.as_mut().filter(|_| app.muted) {
                sound.stop();
            }
        }
        MenuOption::Screen if change != 0 || enter => app.toggle_render_mode(),
        MenuOption::Quit if enter => app.running = false,
        _ => {}
    }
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

fn handle_flying_input(app: &mut App, frame_time: f32, _accumulator: &mut f32) {
    if app.input.was_pressed(KeyCode::Esc) || app.input.was_pressed(KeyCode::Char('q')) {
        app.state = AppState::Menu;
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
    }

    // Render mode toggle
    if app.input.was_pressed(KeyCode::Tab) {
        app.toggle_render_mode();
    }

    // Update sticks: gamepad priority
    // Only accept gamepad input once throttle has been at zero after entering flight.
    // This prevents the drone launching immediately if throttle was held during menu.
    let use_gamepad = app.gamepad.as_ref().is_some_and(|gp| gp.connected);
    if use_gamepad {
        let gp = app.gamepad.as_ref().unwrap();
        if !app.flight_controls_armed {
            // Wait for a real throttle reading near zero before arming
            if gp.throttle_live() && gp.sticks.throttle < 0.05 {
                app.flight_controls_armed = true;
            }
        }
        if app.flight_controls_armed {
            app.input.sticks.throttle = gp.sticks.throttle;
            app.input.sticks.yaw = gp.sticks.yaw;
            app.input.sticks.pitch = gp.sticks.pitch;
            app.input.sticks.roll = gp.sticks.roll;
        }
    } else {
        app.input.update_sticks(frame_time);
    }
}

fn run_flying_frame(app: &mut App, accumulator: &mut f32) {
    // Fixed timestep physics
    while *accumulator >= PHYSICS_DT {
        app.physics.step(&app.config, &app.input.sticks, PHYSICS_DT);
        app.drone = app.physics.state();
        if !app.drone.crashed {
            app.flight_time += PHYSICS_DT;
        }
        *accumulator -= PHYSICS_DT;
    }

    // Rasterize scene
    let view = camera::fpv_view_matrix(&app.drone, &app.config);
    let aspect = app.framebuffer.width as f32 / app.framebuffer.height as f32;
    let proj = camera::projection_matrix(app.config.camera_hfov_deg, aspect);
    rasterizer::render_scene(
        &mut app.framebuffer,
        &app.scene.meshes,
        &(proj * view),
        &app.drone.position,
        &mut app.raster_verts,
        &mut app.draw_order,
    );

    // Pixel HUD
    let drone_label = app.drone_label();
    render_pixel_hud(
        &mut app.framebuffer,
        &app.input.sticks,
        &app.drone,
        app.flight_time,
        app.gamepad
            .as_ref()
            .filter(|gp| gp.connected)
            .map(|gp| gp.name.as_str()),
        app.render_mode,
        drone_label,
    );
}

fn handle_setup_input(app: &mut App, frame_time: f32) {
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
            if let Some(gp) = app.gamepad.as_mut() {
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
            // The setup screen is often still, so allow the unchanged-frame
            // skip outside flight. The flight view and the menu backdrop
            // change every frame.
            let allow_skip = !matches!(app.state, AppState::Flying);
            app.kitty
                .render_frame(&app.framebuffer, size.width, size.height, allow_skip)?;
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

/// Render HUD directly into the framebuffer as pixels.
fn render_pixel_hud(
    fb: &mut Framebuffer,
    sticks: &StickState,
    drone: &DroneState,
    flight_time: f32,
    gamepad_name: Option<&str>,
    render_mode: RenderMode,
    drone_label: &str,
) {
    let w = fb.width as i32;
    let h = fb.height as i32;

    // Scale font so it covers the same number of terminal cells in both modes.
    // Kitty has 2x pixels per cell vs halfblock, so we multiply scale by px_w
    // to compensate. This makes the font the same visual size on screen.
    let (px_w, _) = render_mode.cell_pixels();
    let base_scale = (w as u32 / 1600).clamp(1, 3);
    let scale = base_scale * px_w;
    let char_w = 8 * scale as i32;
    let pad = scale as i32 * 2;

    let white = Color::new(240, 240, 240);
    let green = Color::new(80, 255, 80);
    let yellow = Color::new(255, 255, 80);
    let gray = Color::new(160, 160, 160);
    let red = Color::new(255, 60, 60);
    let cyan = Color::new(80, 220, 255);
    let bg = Some(Color::new(15, 15, 15));

    // Flight timer (top center)
    let secs = flight_time as u32;
    let timer = format!("{:02}:{:02}", secs / 60, secs % 60);
    let tx = w / 2 - (timer.len() as i32 * char_w) / 2;
    font::draw_string(fb, &timer, tx, pad, white, bg, scale);

    // Drone name under the timer
    let dx = w / 2 - (drone_label.len() as i32 * char_w) / 2;
    font::draw_string(fb, drone_label, dx, pad + 8 * scale as i32 + 2, gray, bg, scale);

    // Render mode (top right)
    let mode_label = match render_mode {
        RenderMode::HalfBlock => "BLOCK",
        RenderMode::Kitty => "KITTY",
    };
    let mode_px = mode_label.len() as i32 * char_w;
    font::draw_string(fb, mode_label, w - mode_px - pad, pad, gray, bg, scale);

    // Controls / gamepad name (top left)
    if let Some(name) = gamepad_name {
        let label: String = name.chars().take(16).collect();
        font::draw_string(fb, &label, pad, pad, cyan, bg, scale);
    } else {
        font::draw_string(fb, "W/S THR", pad, pad, gray, bg, scale);
        font::draw_string(fb, "IJKL FLY", pad, pad + 8 * scale as i32 + 2, gray, bg, scale);
    }

    // Bottom row
    let bot_y = h - 8 * scale as i32 - pad;

    // Throttle (bottom left)
    let throttle_pct = (sticks.throttle * 100.0) as u32;
    let thr_str = format!("THR {:3}%", throttle_pct);
    font::draw_string(fb, &thr_str, pad, bot_y, green, bg, scale);

    // Altitude (bottom center)
    let alt_str = format!("ALT {:.1}M", drone.position.y);
    let ax = w / 2 - (alt_str.len() as i32 * char_w) / 2;
    font::draw_string(fb, &alt_str, ax, bot_y, white, bg, scale);

    // Speed (bottom right)
    let spd_str = format!("{:.1} M/S", drone.velocity.norm());
    let sx = w - spd_str.len() as i32 * char_w - pad;
    font::draw_string(fb, &spd_str, sx, bot_y, yellow, bg, scale);

    // Crosshair (center of screen)
    let cx = w / 2;
    let cy = h / 2;
    let arm = (4 * px_w as i32).max(3); // length of each arm
    let gap = (2 * px_w as i32).max(1); // gap in the center
    let crosshair_color = Color::new(255, 255, 255);

    // Horizontal arms
    for x in (cx - arm - gap)..=(cx - gap) {
        if x >= 0 && x < w { fb.color[(cy * w + x) as usize] = crosshair_color; }
    }
    for x in (cx + gap)..=(cx + arm + gap) {
        if x >= 0 && x < w { fb.color[(cy * w + x) as usize] = crosshair_color; }
    }
    // Vertical arms
    for y in (cy - arm - gap)..=(cy - gap) {
        if y >= 0 && y < h { fb.color[(y * w + cx) as usize] = crosshair_color; }
    }
    for y in (cy + gap)..=(cy + arm + gap) {
        if y >= 0 && y < h { fb.color[(y * w + cx) as usize] = crosshair_color; }
    }

    // Crashed indicator
    if drone.crashed {
        let msg = "CRASHED - PRESS R";
        let cx = w / 2 - (msg.len() as i32 * char_w) / 2;
        let cy = h / 2 - 4 * scale as i32;
        font::draw_string(fb, msg, cx, cy, red, Some(Color::new(40, 0, 0)), scale);
    }
}
