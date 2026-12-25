use crate::audio::music::SoundManager;
use crate::input::controls::InputState;
use crate::input::gamepad::GamepadInput;
use crate::physics::drone::{DroneConfig, DroneState};
use crate::physics::world::PhysicsWorld;
use crate::physics::profile::{self, PROFILES};
use crate::render::framebuffer::Framebuffer;
use crate::render::terminal::{KittyEncoder, RenderMode};
use crate::world::scene::Scene;

#[derive(Clone, Copy, PartialEq)]
pub enum AppState {
    Menu,
    Flying,
    AxisMapping,
}

#[derive(Clone, Copy, PartialEq)]
pub enum MenuOption {
    Fly,
    Drone,
    Map,
    Controller,
    Music,
    Screen,
    Quit,
}

pub const MENU_OPTIONS: &[MenuOption] = &[
    MenuOption::Fly,
    MenuOption::Drone,
    MenuOption::Map,
    MenuOption::Controller,
    MenuOption::Music,
    MenuOption::Screen,
    MenuOption::Quit,
];

pub struct App {
    /// Snapshot of the drone after the last physics step, for the camera and HUD.
    pub drone: DroneState,
    pub physics: PhysicsWorld,
    pub config: DroneConfig,
    /// Index into `PROFILES` for the drone being flown.
    pub profile_index: usize,
    pub scene: Scene,
    pub framebuffer: Framebuffer,
    pub input: InputState,
    pub gamepad: Option<GamepadInput>,
    /// When to next try opening the gamepad backend if `gamepad` is None.
    pub gamepad_retry_at: std::time::Instant,
    pub render_mode: RenderMode,
    pub kitty: KittyEncoder,
    /// Reusable per-mesh clip-space vertex scratch for the rasterizer.
    pub raster_verts: Vec<nalgebra::Vector4<f32>>,
    /// Reusable front-to-back draw order for the rasterizer.
    pub draw_order: Vec<(f32, usize)>,
    pub flight_time: f32,
    pub running: bool,
    pub state: AppState,
    pub menu_selection: usize,
    /// Distance along the race line of the camera behind the menu, m.
    pub menu_camera_s: f32,
    /// Whether the radio stick is still pushed from the last menu step, up
    /// and down then left and right, so one push makes one step.
    pub menu_stick_held: [bool; 2],
    // Axis mapping state
    pub axis_map_selection: usize,
    pub axis_map_listening: bool,
    pub needs_clear: bool,
    pub kitty_supported: bool,
    pub sound: Option<SoundManager>,
    pub muted: bool,
    pub flight_controls_armed: bool,
}

impl App {
    pub fn new(scene: Scene, kitty_supported: bool) -> Self {
        let profile_index = profile::load_choice();
        let config = PROFILES[profile_index].config;
        let physics = PhysicsWorld::new(&scene.colliders, scene.spawn_position, scene.spawn_orientation, &config);
        let drone = physics.state();
        let gamepad = GamepadInput::new();

        Self {
            drone,
            physics,
            config,
            profile_index,
            scene,
            framebuffer: Framebuffer::new(160, 96),
            input: InputState::new(),
            gamepad,
            gamepad_retry_at: std::time::Instant::now(),
            render_mode: if kitty_supported { RenderMode::Kitty } else { RenderMode::HalfBlock },
            kitty: KittyEncoder::new(),
            raster_verts: Vec::new(),
            draw_order: Vec::new(),
            flight_time: 0.0,
            running: true,
            state: AppState::Menu,
            menu_selection: 0,
            menu_camera_s: 0.0,
            menu_stick_held: [false; 2],
            axis_map_selection: 0,
            axis_map_listening: false,
            needs_clear: false,
            kitty_supported,
            sound: SoundManager::new(),
            muted: false,
            flight_controls_armed: false,
        }
    }

    pub fn reset(&mut self) {
        self.physics = PhysicsWorld::new(
            &self.scene.colliders,
            self.scene.spawn_position,
            self.scene.spawn_orientation,
            &self.config,
        );
        self.drone = self.physics.state();
        self.flight_time = 0.0;
        self.input.sticks = crate::input::controls::StickState::default();
        self.flight_controls_armed = false;
    }

    /// Switch to the next drone profile and remember the choice.
    pub fn next_drone(&mut self) {
        self.select_drone((self.profile_index + 1) % PROFILES.len());
    }

    pub fn previous_drone(&mut self) {
        self.select_drone((self.profile_index + PROFILES.len() - 1) % PROFILES.len());
    }

    fn select_drone(&mut self, index: usize) {
        self.profile_index = index;
        self.config = PROFILES[index].config;
        profile::save_choice(index);
    }

    pub fn drone_label(&self) -> &'static str {
        PROFILES[self.profile_index].label
    }

    pub fn drone_summary(&self) -> &'static str {
        PROFILES[self.profile_index].summary
    }

    /// Swap in a new random course and put the drone on its start.
    pub fn new_map(&mut self) {
        self.scene = crate::world::procedural::random_course();
        self.menu_camera_s = 0.0;
        self.reset();
    }

    /// Switch between kitty graphics and half blocks, if kitty is there.
    pub fn toggle_render_mode(&mut self) {
        if self.render_mode == RenderMode::Kitty {
            let _ = crate::render::terminal::cleanup_kitty();
        }
        self.render_mode = self.render_mode.toggle(self.kitty_supported);
        if self.render_mode == RenderMode::Kitty {
            self.kitty.reset();
        }
        self.needs_clear = true;
    }

    pub fn resize_framebuffer(&mut self, term_cols: u16, term_rows: u16) {
        let (px_per_col, px_per_row) = self.render_mode.cell_pixels();
        let fb_w = term_cols as u32 * px_per_col;
        let fb_h = term_rows as u32 * px_per_row;
        self.framebuffer.resize(fb_w, fb_h);
    }
}
