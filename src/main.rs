use std::io;

use crossterm::event::{
    DisableFocusChange, EnableFocusChange, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags,
    PushKeyboardEnhancementFlags,
};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;

mod app;
mod audio;
mod game_loop;
mod input;
mod physics;
mod render;
mod ui;
mod world;

fn main() -> io::Result<()> {
    // Open the audio device and the gamepad backend before the screen is
    // taken over, so anything they print to stderr (ALSA does on a machine
    // with no sound card) lands in the normal terminal instead of on top of
    // the game.
    let scene = world::procedural::random_course();
    let mut app = app::App::new(scene);

    // From here on the terminal is put back however the game ends: by
    // returning, by an error, by a panic or by a signal.
    let _restore = TerminalGuard;
    std::panic::set_hook({
        let default_hook = std::panic::take_hook();
        Box::new(move |info| {
            restore_terminal();
            default_hook(info);
        })
    });
    input::controls::catch_quit_signals();

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableFocusChange)?;

    // Ask for key release events. Terminals that don't know the request
    // ignore it, and keys then count as held for a moment after each press.
    let _ = execute!(
        stdout,
        PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::REPORT_EVENT_TYPES)
    );

    // Ask the terminal whether it speaks the kitty graphics protocol. This has
    // to happen in raw mode and before crossterm starts reading input, so the
    // reply doesn't end up parsed as key presses.
    app.set_kitty_support(render::terminal::detect_kitty_support());
    // Clear away any images left on screen by an earlier run that didn't get
    // to clean up.
    let _ = render::terminal::cleanup_kitty();
    // Anything printed to stderr from here on would land on top of the game,
    // like the audio library's message when headphones are unplugged.
    stderr::silence();

    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;
    terminal.clear()?;

    let size = terminal.size()?;
    app.resize_framebuffer(size.width, size.height);

    game_loop::run(&mut terminal, &mut app)
}

/// Puts the terminal back when dropped, so it happens on every way out of
/// `main`.
struct TerminalGuard;

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        restore_terminal();
    }
}

/// Undo everything `main` did to the terminal. Each step is tried even if an
/// earlier one fails, and it is safe to run more than once.
fn restore_terminal() {
    stderr::restore();
    let mut stdout = io::stdout();
    let _ = render::terminal::cleanup_kitty();
    let _ = execute!(stdout, PopKeyboardEnhancementFlags);
    let _ = execute!(stdout, DisableFocusChange, LeaveAlternateScreen, crossterm::cursor::Show);
    let _ = disable_raw_mode();
}

/// Sends stderr to /dev/null while the game has the screen, and back again
/// after, so a panic message still shows.
#[cfg(unix)]
mod stderr {
    use std::sync::atomic::{AtomicI32, Ordering};

    /// A copy of the real stderr while it is silenced, else -1.
    static SAVED: AtomicI32 = AtomicI32::new(-1);

    pub fn silence() {
        // SAFETY: plain calls on file descriptors this process owns.
        unsafe {
            let saved = libc::dup(libc::STDERR_FILENO);
            if saved < 0 {
                return;
            }
            let null = libc::open(c"/dev/null".as_ptr(), libc::O_WRONLY);
            if null < 0 {
                libc::close(saved);
                return;
            }
            libc::dup2(null, libc::STDERR_FILENO);
            libc::close(null);
            SAVED.store(saved, Ordering::SeqCst);
        }
    }

    pub fn restore() {
        let saved = SAVED.swap(-1, Ordering::SeqCst);
        if saved >= 0 {
            // SAFETY: `saved` came from `dup` above and is closed only here.
            unsafe {
                libc::dup2(saved, libc::STDERR_FILENO);
                libc::close(saved);
            }
        }
    }
}

#[cfg(not(unix))]
mod stderr {
    pub fn silence() {}
    pub fn restore() {}
}
