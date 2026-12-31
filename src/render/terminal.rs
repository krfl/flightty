use std::collections::VecDeque;
use std::ffi::CString;
use std::io::{self, Write};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use flate2::Compression;
use flate2::write::ZlibEncoder;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color as RatColor;
use ratatui::widgets::Widget;

use crate::render::framebuffer::Framebuffer;

#[derive(Clone, Copy, PartialEq)]
pub enum RenderMode {
    HalfBlock,
    Kitty,
}

/// Source-image resolution for kitty mode, in framebuffer pixels per terminal
/// cell. The terminal stretches the image to fill the cell grid (`c=`/`r=`)
/// and smooths it as it does, so more pixels per cell gives a sharper picture
/// for more work and more bytes per frame. At 4x8 a 200x55 terminal gets an
/// 800x440 image, which takes about 2.6 ms to draw, compress and encode and
/// sends about 35 KB a frame. Terminals that read shared memory skip the
/// compressing and encoding. Keep the ratio at 1:2 so pixels
/// stay square and the aspect matches half block mode. The menu and HUD are
/// sized in cells, so they look the same at any setting.
pub const KITTY_CELL_PX: (u32, u32) = (4, 8);

impl RenderMode {
    /// Pixel dimensions per terminal cell.
    pub fn cell_pixels(self) -> (u32, u32) {
        match self {
            RenderMode::HalfBlock => (1, 2),
            RenderMode::Kitty => KITTY_CELL_PX,
        }
    }

    pub fn toggle(self, kitty_supported: bool) -> Self {
        match self {
            RenderMode::HalfBlock => {
                if kitty_supported { RenderMode::Kitty } else { RenderMode::HalfBlock }
            }
            RenderMode::Kitty => RenderMode::HalfBlock,
        }
    }
}

/// What the terminal can do with the kitty graphics protocol.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct KittySupport {
    /// It shows pictures sent with the protocol.
    pub graphics: bool,
    /// It also reads pictures from shared memory, which saves compressing and
    /// encoding every frame.
    pub shared_memory: bool,
}

/// Detect if the terminal supports the Kitty graphics protocol, and whether
/// it can take frames through shared memory.
///
/// Asks the terminal directly, the way the kitty spec suggests: send graphics
/// queries followed by a primary device attributes request (DA1). Every
/// terminal answers DA1, so once that reply arrives we know whether graphics
/// replies came before it. Falls back to guessing from env vars if the
/// terminal stays quiet or stdin isn't a terminal, and then sticks to sending
/// pictures in-band. Expects raw mode to be on already.
pub fn detect_kitty_support() -> KittySupport {
    match query_kitty_support() {
        Some(support) => support,
        None => KittySupport { graphics: kitty_support_from_env(), shared_memory: false },
    }
}

/// How long to wait for the terminal's replies. Local terminals answer within
/// a millisecond or two, so this only matters over slow links or when the
/// terminal never answers at all.
#[cfg(unix)]
const QUERY_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(1000);

#[cfg(unix)]
fn query_kitty_support() -> Option<KittySupport> {
    // A one pixel picture in shared memory, for the second query. A terminal
    // that reads it removes it, and if it doesn't, it's removed below.
    let name = shm_name("q");
    let probe = shm::write(&name, &[0, 0, 0]).is_ok();
    let support = ask_terminal(probe.then_some(&name));
    if probe {
        shm::unlink(&name);
    }
    support
}

#[cfg(unix)]
fn ask_terminal(shm_probe: Option<&CString>) -> Option<KittySupport> {
    use std::time::Instant;

    // SAFETY: isatty only inspects the descriptor.
    if unsafe { libc::isatty(libc::STDOUT_FILENO) == 0 } {
        return None;
    }
    // Read the reply where crossterm reads input: stdin if it's a terminal,
    // otherwise the controlling terminal.
    let tty;
    // SAFETY: isatty only inspects the descriptor.
    let stdin_fd = if unsafe { libc::isatty(libc::STDIN_FILENO) } == 1 {
        libc::STDIN_FILENO
    } else {
        tty = std::fs::File::open("/dev/tty").ok()?;
        std::os::fd::AsRawFd::as_raw_fd(&tty)
    };

    {
        let mut stdout = io::stdout().lock();
        // A 1x1 RGB image, query only (a=q), so nothing gets stored or drawn.
        // First sent in-band, then from shared memory.
        let mut query = b"\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\".to_vec();
        if let Some(name) = shm_probe {
            query.extend_from_slice(b"\x1b_Gi=32,s=1,v=1,a=q,t=s,f=24,S=3;");
            query.extend_from_slice(STANDARD.encode(name.as_bytes()).as_bytes());
            query.extend_from_slice(b"\x1b\\");
        }
        query.extend_from_slice(b"\x1b[c");
        stdout.write_all(&query).ok()?;
        stdout.flush().ok()?;
    }

    let deadline = Instant::now() + QUERY_TIMEOUT;
    let mut reply = Vec::new();
    let mut chunk = [0u8; 256];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return None;
        }
        let mut pfd = libc::pollfd { fd: stdin_fd, events: libc::POLLIN, revents: 0 };
        // SAFETY: pfd is a valid pollfd and we pass a count of one.
        let ready = unsafe { libc::poll(&mut pfd, 1, left.as_millis().max(1) as libc::c_int) };
        if ready < 0 {
            if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return None;
        }
        if ready == 0 {
            return None;
        }
        // SAFETY: chunk is a valid buffer of the length we pass.
        let n = unsafe { libc::read(stdin_fd, chunk.as_mut_ptr().cast(), chunk.len()) };
        if n <= 0 {
            return None;
        }
        reply.extend_from_slice(&chunk[..n as usize]);
        if let Some(supported) = parse_query_reply(&reply) {
            return Some(supported);
        }
    }
}

#[cfg(not(unix))]
fn query_kitty_support() -> Option<KittySupport> {
    None
}

/// Reads the replies to the graphics queries and DA1. Returns `None` until
/// the DA1 reply is complete, then which graphics replies said OK.
fn parse_query_reply(reply: &[u8]) -> Option<KittySupport> {
    let da1_start = find(reply, b"\x1b[?")?;
    let da1_body = &reply[da1_start + 3..];
    let end = da1_body.iter().position(|&b| !(b.is_ascii_digit() || b == b';'))?;
    if da1_body[end] != b'c' {
        return None;
    }
    let before_da1 = &reply[..da1_start];
    let ok = |id: &[u8]| {
        let mut prefix = b"\x1b_Gi=".to_vec();
        prefix.extend_from_slice(id);
        prefix.push(b';');
        find(before_da1, &prefix).is_some_and(|i| before_da1[i + prefix.len()..].starts_with(b"OK"))
    };
    let graphics = ok(b"31");
    Some(KittySupport { graphics, shared_memory: graphics && ok(b"32") })
}

/// A name for a shared memory object that no other run will pick. macOS
/// allows at most 31 characters, which fits a 7 digit process id and a tag
/// of up to 16 characters, like a frame count in hex.
fn shm_name(tag: &str) -> CString {
    CString::new(format!("/fltty-{}-{tag}", std::process::id())).expect("no NUL in the name")
}

/// POSIX shared memory, for handing frames to the terminal without sending
/// them through the output.
#[cfg(unix)]
mod shm {
    use std::ffi::CString;
    use std::io;

    /// Put `data` in a new shared memory object called `name`.
    pub fn write(name: &CString, data: &[u8]) -> io::Result<()> {
        if data.is_empty() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        // SAFETY: plain calls on a descriptor this function opens and closes.
        // The mapping is exactly `data.len()` bytes and is unmapped before
        // returning.
        unsafe {
            let fd = libc::shm_open(
                name.as_ptr(),
                libc::O_CREAT | libc::O_EXCL | libc::O_RDWR,
                0o600 as libc::c_uint,
            );
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            let result = (|| {
                if libc::ftruncate(fd, data.len() as libc::off_t) != 0 {
                    return Err(io::Error::last_os_error());
                }
                let map = libc::mmap(
                    std::ptr::null_mut(),
                    data.len(),
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_SHARED,
                    fd,
                    0,
                );
                if map == libc::MAP_FAILED {
                    return Err(io::Error::last_os_error());
                }
                std::ptr::copy_nonoverlapping(data.as_ptr(), map.cast::<u8>(), data.len());
                libc::munmap(map, data.len());
                Ok(())
            })();
            libc::close(fd);
            if result.is_err() {
                libc::shm_unlink(name.as_ptr());
            }
            result
        }
    }

    /// Whether a shared memory object is still there, that is, the terminal
    /// hasn't read it yet.
    pub fn exists(name: &CString) -> bool {
        // SAFETY: opens and closes a descriptor, reading nothing.
        unsafe {
            let fd = libc::shm_open(name.as_ptr(), libc::O_RDONLY, 0 as libc::c_uint);
            if fd < 0 {
                return false;
            }
            libc::close(fd);
            true
        }
    }

    /// Remove a shared memory object, if it's still there.
    pub fn unlink(name: &CString) {
        // SAFETY: shm_unlink only reads the name.
        unsafe {
            libc::shm_unlink(name.as_ptr());
        }
    }
}

#[cfg(not(unix))]
mod shm {
    use std::ffi::CString;
    use std::io;

    pub fn write(_: &CString, _: &[u8]) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub fn exists(_: &CString) -> bool {
        false
    }

    pub fn unlink(_: &CString) {}
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Guess kitty graphics support from env vars, for when the terminal can't be
/// asked.
fn kitty_support_from_env() -> bool {
    if let Ok(term) = std::env::var("TERM") {
        if term.contains("kitty") {
            return true;
        }
    }
    if let Ok(prog) = std::env::var("TERM_PROGRAM") {
        let prog_lower = prog.to_lowercase();
        if prog_lower.contains("wezterm")
            || prog_lower.contains("ghostty")
            || prog_lower.contains("kitty")
        {
            return true;
        }
    }
    false
}

/// Widget that renders a Framebuffer to the terminal.
pub struct FpvView<'a> {
    pub framebuffer: &'a Framebuffer,
    pub mode: RenderMode,
}

impl Widget for FpvView<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        match self.mode {
            RenderMode::HalfBlock => render_halfblock(self.framebuffer, area, buf),
            RenderMode::Kitty => {} // handled separately
        }
    }
}

/// Delete every kitty graphics image and its data. Called at startup, when
/// leaving kitty mode, when clearing the screen and on the way out.
pub fn cleanup_kitty() -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    write!(stdout, "\x1b_Ga=d,d=A,q=2\x1b\\")?;
    stdout.flush()
}

/// How many shared memory frames may wait for the terminal to read them.
/// A frame sent this way is only a name, so it never makes the game wait
/// for the terminal the way in-band frames do. Once this many are unread,
/// new frames are skipped rather than piling up in memory.
const RECENT_FRAMES: usize = 8;
/// A terminal that hasn't read a frame for this long has stopped reading
/// them, and frames go in-band from then on.
const SHM_GIVE_UP: std::time::Duration = std::time::Duration::from_secs(2);

/// What happened to a frame offered to shared memory.
enum Shared {
    Sent,
    /// The terminal is behind, so this frame is skipped.
    Skipped,
    /// Shared memory isn't in use. Send the frame in-band.
    Unavailable,
}

/// Reusable scratch buffers and transmit state for kitty-protocol rendering.
///
/// Holding the buffers across frames avoids reallocating roughly half a
/// megabyte every frame. Uses double buffering: it alternates between image
/// IDs 1 and 2 so the old frame stays visible until the new one is fully
/// transmitted and placed.
///
/// When the terminal reads shared memory, each frame goes into a new shared
/// memory object and only its name is sent. The terminal removes the object
/// once it has read it. That skips compressing and encoding, which is most
/// of the cost of a frame. If making an object ever fails, or the terminal
/// stops reading them, frames go in-band from then on.
pub struct KittyEncoder {
    frame: u32,
    compressed: Vec<u8>,
    encoded: Vec<u8>,
    out: Vec<u8>,
    shared_memory: bool,
    shm_frames: u64,
    recent: VecDeque<CString>,
    /// When the terminal fell behind on reading frames, if it has.
    behind_since: Option<std::time::Instant>,
}

impl KittyEncoder {
    pub fn new() -> Self {
        Self {
            frame: 0,
            compressed: Vec::new(),
            encoded: Vec::new(),
            out: Vec::new(),
            shared_memory: false,
            shm_frames: 0,
            recent: VecDeque::new(),
            behind_since: None,
        }
    }

    /// Send frames through shared memory, for terminals that said they can
    /// read it.
    pub fn use_shared_memory(&mut self, on: bool) {
        self.shared_memory = on;
    }

    /// Stop using shared memory, removing any frames still waiting.
    fn give_up_shared(&mut self) {
        self.shared_memory = false;
        for name in self.recent.drain(..) {
            shm::unlink(&name);
        }
    }

    /// Put the frame in shared memory and add the command that points the
    /// terminal at it.
    fn push_shared(&mut self, rgb: &[u8], width: u32, height: u32, id: u32) -> io::Result<Shared> {
        if !self.shared_memory || rgb.is_empty() {
            return Ok(Shared::Unavailable);
        }
        // Don't run ahead of the terminal. The oldest frame we remember
        // still being there means it hasn't caught up.
        if self.recent.len() >= RECENT_FRAMES && self.recent.front().is_some_and(shm::exists) {
            let since = *self.behind_since.get_or_insert_with(std::time::Instant::now);
            if since.elapsed() < SHM_GIVE_UP {
                return Ok(Shared::Skipped);
            }
            self.give_up_shared();
            return Ok(Shared::Unavailable);
        }
        self.behind_since = None;
        let name = shm_name(&format!("{:x}", self.shm_frames));
        self.shm_frames += 1;
        if shm::write(&name, rgb).is_err() {
            self.give_up_shared();
            return Ok(Shared::Unavailable);
        }
        write!(
            self.out,
            "\x1b_Ga=t,i={},f=24,s={},v={},t=s,S={},q=2;{}\x1b\\",
            id,
            width,
            height,
            rgb.len(),
            STANDARD.encode(name.as_bytes()),
        )?;
        self.recent.push_back(name);
        if self.recent.len() > RECENT_FRAMES {
            self.recent.pop_front();
        }
        Ok(Shared::Sent)
    }

    /// Reset transmit state. Call when entering/leaving kitty mode or after
    /// clearing the screen, so the next frame is always transmitted in full.
    pub fn reset(&mut self) {
        self.frame = 0;
    }

    /// Render the framebuffer via the Kitty Graphics Protocol directly to
    /// stdout, bypassing ratatui. The HUD is already rasterized into the
    /// framebuffer as pixels. Every screen has the moving flyby or the flight
    /// view behind it, so every frame is sent.
    pub fn render_frame(&mut self, fb: &Framebuffer, term_cols: u16, term_rows: u16) -> io::Result<()> {
        // Reinterpret the framebuffer colors as a tightly packed RGB byte slice.
        // Sound because `Color` is `#[repr(C)]` with three `u8` fields and no
        // padding, so `&[Color]` is exactly `3 * len` contiguous bytes. This
        // feeds the compressor directly, with no per-frame pack copy.
        let rgb: &[u8] = unsafe {
            std::slice::from_raw_parts(fb.color.as_ptr() as *const u8, fb.color.len() * 3)
        };

        let new_id = if self.frame.is_multiple_of(2) { 1 } else { 2 };
        let old_id = if self.frame.is_multiple_of(2) { 2 } else { 1 };

        self.out.clear();
        // Move cursor to top-left.
        self.out.extend_from_slice(b"\x1b[H");

        // Step 1: transmit the new image without showing it yet, through
        // shared memory if the terminal takes it, else in-band.
        match self.push_shared(rgb, fb.width, fb.height, new_id)? {
            Shared::Sent => {}
            // The old frame stays up until the terminal catches up.
            Shared::Skipped => return Ok(()),
            Shared::Unavailable => self.push_in_band(rgb, fb.width, fb.height, new_id)?,
        }

        // Step 2: place new image, atomically replacing the old placement.
        write!(
            self.out,
            "\x1b_Ga=p,i={},p=1,c={},r={},q=2,C=1\x1b\\",
            new_id, term_cols, term_rows,
        )?;

        // Step 3: take the old image off the screen. Lowercase d=i removes its
        // placement only. Its data stays until the next frame is sent under
        // the same id, so the terminal holds two images at most.
        if self.frame > 0 {
            write!(self.out, "\x1b_Ga=d,d=i,i={},q=2\x1b\\", old_id)?;
        }

        // Single write + flush.
        let mut stdout = io::stdout().lock();
        stdout.write_all(&self.out)?;
        stdout.flush()?;

        self.frame += 1;
        Ok(())
    }

    /// Add the frame to the output itself: zlib, then base64, in chunks.
    fn push_in_band(&mut self, rgb: &[u8], width: u32, height: u32, id: u32) -> io::Result<()> {
        // zlib-compress (o=z) straight from the framebuffer bytes. The sky
        // gradient and flat-shaded meshes compress several-fold, which is where
        // most of the wire savings come from.
        self.compressed.clear();
        {
            let mut enc = ZlibEncoder::new(&mut self.compressed, Compression::fast());
            enc.write_all(rgb)?;
            enc.finish()?;
        }

        // base64-encode into the reused buffer.
        let needed = 4 * (self.compressed.len() / 3 + 1) + 4;
        if self.encoded.len() < needed {
            self.encoded.resize(needed, 0);
        }
        let n = STANDARD
            .encode_slice(&self.compressed, &mut self.encoded)
            .expect("encoded buffer sized for compressed payload");
        let encoded = &self.encoded[..n];

        const CHUNK_SIZE: usize = 4096;
        let total_chunks = encoded.len().div_ceil(CHUNK_SIZE);
        for (i, chunk) in encoded.chunks(CHUNK_SIZE).enumerate() {
            let m = if i == total_chunks - 1 { 0 } else { 1 };
            if i == 0 {
                write!(
                    self.out,
                    "\x1b_Ga=t,i={},f=24,s={},v={},o=z,q=2,m={};",
                    id, width, height, m,
                )?;
            } else {
                write!(self.out, "\x1b_Gm={};", m)?;
            }
            self.out.extend_from_slice(chunk);
            self.out.extend_from_slice(b"\x1b\\");
        }
        Ok(())
    }
}

impl Drop for KittyEncoder {
    /// Remove any shared memory frames the terminal hasn't got to, so none
    /// are left behind after the game.
    fn drop(&mut self) {
        for name in &self.recent {
            shm::unlink(name);
        }
    }
}

impl Default for KittyEncoder {
    fn default() -> Self {
        Self::new()
    }
}

/// Half-block rendering: each terminal cell = 1x2 pixels.
fn render_halfblock(fb: &Framebuffer, area: Rect, buf: &mut Buffer) {
    let fb_w = fb.width;
    let fb_h = fb.height;
    let cols = area.width.min(fb_w as u16);
    let rows = area.height.min((fb_h / 2) as u16);

    for cy in 0..rows {
        let py_top = cy as u32 * 2;
        let py_bot = py_top + 1;
        let top_row = (py_top * fb_w) as usize;
        let bot_row = if py_bot < fb_h {
            (py_bot * fb_w) as usize
        } else {
            top_row
        };

        for cx in 0..cols {
            let px = cx as usize;
            let top = fb.color[top_row + px];
            let bot = if py_bot < fb_h {
                fb.color[bot_row + px]
            } else {
                crate::render::framebuffer::Color::BLACK
            };

            if let Some(cell) = buf.cell_mut((area.x + cx, area.y + cy)) {
                cell.set_char('▀');
                cell.set_fg(RatColor::Rgb(top.r, top.g, top.b));
                cell.set_bg(RatColor::Rgb(bot.r, bot.g, bot.b));
            }
        }
    }
}


#[cfg(test)]
mod tests {
    use super::{KittySupport, parse_query_reply, shm, shm_name};

    const NONE: KittySupport = KittySupport { graphics: false, shared_memory: false };
    const IN_BAND: KittySupport = KittySupport { graphics: true, shared_memory: false };
    const SHARED: KittySupport = KittySupport { graphics: true, shared_memory: true };

    #[test]
    fn graphics_ok_before_da1_means_supported() {
        assert_eq!(parse_query_reply(b"\x1b_Gi=31;OK\x1b\\\x1b[?62;22c"), Some(IN_BAND));
    }

    #[test]
    fn both_ok_means_shared_memory() {
        let reply = b"\x1b_Gi=31;OK\x1b\\\x1b_Gi=32;OK\x1b\\\x1b[?62;22c";
        assert_eq!(parse_query_reply(reply), Some(SHARED));
    }

    #[test]
    fn shared_memory_error_means_in_band() {
        let reply = b"\x1b_Gi=31;OK\x1b\\\x1b_Gi=32;EBADF:Failed to read image file\x1b\\\x1b[?62;52;c";
        assert_eq!(parse_query_reply(reply), Some(IN_BAND));
    }

    #[test]
    fn da1_alone_means_unsupported() {
        assert_eq!(parse_query_reply(b"\x1b[?62;4;22c"), Some(NONE));
    }

    #[test]
    fn graphics_error_means_unsupported() {
        let reply = b"\x1b_Gi=31;ENOTSUPPORTED:no\x1b\\\x1b[?62c";
        assert_eq!(parse_query_reply(reply), Some(NONE));
    }

    #[test]
    fn waits_for_complete_da1() {
        assert_eq!(parse_query_reply(b"\x1b_Gi=31;OK\x1b\\"), None);
        assert_eq!(parse_query_reply(b"\x1b_Gi=31;OK\x1b\\\x1b[?62;2"), None);
    }

    #[test]
    fn ignores_input_mixed_in() {
        assert_eq!(parse_query_reply(b"w\x1b_Gi=31;OK\x1b\\a\x1b[?1;2c"), Some(IN_BAND));
    }

    #[test]
    fn names_fit_on_macos() {
        let longest = shm_name(&format!("{:x}", u64::MAX)).as_bytes().len();
        // Allow for the longest process id Linux hands out, 7 digits.
        let pid_digits = std::process::id().to_string().len();
        assert!(longest - pid_digits + 7 <= 31, "{longest}");
    }

    /// What goes into shared memory reads back the same, and unlinking
    /// removes it.
    #[cfg(unix)]
    #[test]
    fn shared_memory_round_trip() {
        let name = shm_name("test");
        let data: Vec<u8> = (0..3000u32).map(|i| (i * 7) as u8).collect();
        shm::write(&name, &data).unwrap();
        assert!(shm::write(&name, &data).is_err(), "a second object with the same name");
        // SAFETY: opens, maps, reads and closes the object made above.
        let read = unsafe {
            let fd = libc::shm_open(name.as_ptr(), libc::O_RDONLY, 0 as libc::c_uint);
            assert!(fd >= 0);
            let map = libc::mmap(std::ptr::null_mut(), data.len(), libc::PROT_READ, libc::MAP_SHARED, fd, 0);
            assert_ne!(map, libc::MAP_FAILED);
            let read = std::slice::from_raw_parts(map.cast::<u8>(), data.len()).to_vec();
            libc::munmap(map, data.len());
            libc::close(fd);
            read
        };
        assert_eq!(read, data);
        shm::unlink(&name);
        // SAFETY: only checks that the name is gone.
        let fd = unsafe { libc::shm_open(name.as_ptr(), libc::O_RDONLY, 0 as libc::c_uint) };
        assert!(fd < 0);
    }
}
