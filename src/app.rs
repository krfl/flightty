use crate::audio::music::SoundManager;
use crate::input::arming::Arming;
use crate::input::controls::InputState;
use crate::input::gamepad::GamepadInput;
use crate::input::setup::Wizard;
use crate::physics::drone::{DroneConfig, DroneState};
use crate::physics::world::PhysicsWorld;
use crate::physics::profile::{self, PROFILES};
use crate::render::framebuffer::Framebuffer;
use crate::render::terminal::{KittyEncoder, KittySupport, RenderMode};
use crate::ui::controller_setup::SetupFlash;
use crate::ui::hud::HudState;
use crate::ui::menu::MenuState;
use crate::world::procedural;
use crate::world::scene::Scene;

#[derive(Clone, Copy, PartialEq)]
pub enum AppState {
    Menu,
    Flying,
    ControllerSetup,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum MenuOption {
    Fly,
    Drone,
    Map,
    Settings,
    Quit,
    Radio,
    Music,
    Screen,
    Video,
    Back,
}

/// The first page: what you pick before a flight, in the order you want it.
pub const MAIN_OPTIONS: &[MenuOption] = &[
    MenuOption::Fly,
    MenuOption::Drone,
    MenuOption::Map,
    MenuOption::Settings,
    MenuOption::Quit,
];

/// Things you set once and then leave alone.
pub const SETTINGS_OPTIONS: &[MenuOption] = &[
    MenuOption::Radio,
    MenuOption::Music,
    MenuOption::Screen,
    MenuOption::Video,
    MenuOption::Back,
];

/// How many earlier maps the menu remembers, so one you rolled past can be
/// brought back.
const MAP_HISTORY: usize = 32;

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
    /// When to next look for a sound device, while there is none.
    pub sound_retry_at: std::time::Instant,
    pub render_mode: RenderMode,
    pub kitty: KittyEncoder,
    /// Reusable per-mesh clip-space vertex scratch for the rasterizer.
    pub raster_verts: Vec<nalgebra::Vector4<f32>>,
    /// Reusable front-to-back draw order for the rasterizer.
    pub draw_order: Vec<(f32, usize)>,
    pub running: bool,
    pub state: AppState,
    /// Page, cursor and feedback of the menu.
    pub menu: MenuState,
    /// Numbers of earlier maps, newest last.
    pub map_history: Vec<u32>,
    /// Distance along the race line of the camera behind the menu, m.
    pub menu_camera_s: f32,
    pub setup: Wizard,
    /// Lights up each stick on the setup screen as it is found.
    pub setup_flash: SetupFlash,
    pub needs_clear: bool,
    pub kitty_supported: bool,
    pub sound: Option<SoundManager>,
    pub muted: bool,
    /// Analog video puts static on the picture, digital keeps it clean.
    pub video: crate::ui::video::Video,
    /// Seconds of flight, for the moving static.
    pub video_clock: f32,
    /// Whether the radio may fly the drone.
    pub arming: Arming,
    /// HUD level and the telemetry it keeps.
    pub hud: HudState,
}

impl App {
    /// Starts in half block mode; call `set_kitty_support` once the terminal
    /// has been asked.
    pub fn new() -> Self {
        let profile_index = profile::load_choice();
        let config = PROFILES[profile_index].config;
        let scene = procedural::random_course(PROFILES[profile_index].world_scale);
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
            sound_retry_at: std::time::Instant::now(),
            render_mode: RenderMode::HalfBlock,
            kitty: KittyEncoder::new(),
            raster_verts: Vec::new(),
            draw_order: Vec::new(),
            running: true,
            state: AppState::Menu,
            menu: MenuState::new(),
            map_history: Vec::new(),
            menu_camera_s: 0.0,
            setup: Wizard::new(false),
            setup_flash: SetupFlash::new(),
            needs_clear: false,
            kitty_supported: false,
            sound: SoundManager::new(),
            muted: crate::audio::music::load_muted(),
            video: crate::ui::video::Video::load(),
            video_clock: 0.0,
            arming: Arming::default(),
            hud: HudState::new(),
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
        self.input.sticks = crate::input::controls::StickState::default();
        self.arming.flight_starts();
        self.hud.reset();
    }

    /// Switch to the next drone profile and remember the choice.
    pub fn next_drone(&mut self) {
        self.select_drone((self.profile_index + 1) % PROFILES.len());
    }

    pub fn previous_drone(&mut self) {
        self.select_drone((self.profile_index + PROFILES.len() - 1) % PROFILES.len());
    }

    fn select_drone(&mut self, index: usize) {
        let old_scale = self.world_scale();
        self.profile_index = index;
        self.config = PROFILES[index].config;
        profile::save_choice(index);
        // Build the same map again at the new drone's scale.
        if self.world_scale() != old_scale {
            self.load_map(procedural::course_at(self.scene.seed, self.world_scale()));
        }
    }

    /// How many times its normal size the world is around this drone.
    pub fn world_scale(&self) -> f32 {
        PROFILES[self.profile_index].world_scale
    }

    pub fn drone_label(&self) -> &'static str {
        PROFILES[self.profile_index].label
    }

    pub fn drone_summary(&self) -> &'static str {
        PROFILES[self.profile_index].summary
    }

    /// Swap in a new random course and put the drone on its start.
    pub fn new_map(&mut self) {
        self.remember_map();
        self.load_map(procedural::random_course(self.world_scale()));
    }

    /// Load the course with a given number. Returns false if it was already
    /// the one loaded.
    pub fn open_map(&mut self, seed: u32) -> bool {
        if seed == self.scene.seed {
            return false;
        }
        self.remember_map();
        self.load_map(procedural::course_at(seed, self.world_scale()));
        true
    }

    /// Go back to the map before this one. Returns false if there is none.
    pub fn previous_map(&mut self) -> bool {
        let Some(seed) = self.map_history.pop() else { return false };
        self.load_map(procedural::course_at(seed, self.world_scale()));
        true
    }

    fn remember_map(&mut self) {
        if self.map_history.len() == MAP_HISTORY {
            self.map_history.remove(0);
        }
        self.map_history.push(self.scene.seed);
    }

    fn load_map(&mut self, scene: Scene) {
        self.scene = scene;
        self.menu_camera_s = 0.0;
        self.reset();
    }

    /// Use kitty graphics if the terminal has them, through shared memory if
    /// it reads that.
    pub fn set_kitty_support(&mut self, support: KittySupport) {
        self.kitty_supported = support.graphics;
        self.kitty.use_shared_memory(support.shared_memory);
        self.render_mode = if support.graphics { RenderMode::Kitty } else { RenderMode::HalfBlock };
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
