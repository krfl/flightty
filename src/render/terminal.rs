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
/// cell. The kitty placement scales this image to fill the cell grid (`c=`/`r=`),
/// so it is decoupled from the on-screen size: lowering it shrinks the
/// framebuffer and cuts per-frame pack/compress/encode/transmit cost roughly
/// quadratically, at the price of a softer image. Keep the ratio at 1:2 so
/// pixels stay square and the aspect matches half-block mode. (2, 4) is full
/// quality; (1, 2) quarters the cost.
pub const KITTY_CELL_PX: (u32, u32) = (2, 4);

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

/// Detect if the terminal supports the Kitty graphics protocol.
///
/// Asks the terminal directly, the way the kitty spec suggests: send a graphics
/// query followed by a primary device attributes request (DA1). Every terminal
/// answers DA1, so once that reply arrives we know whether a graphics reply came
/// before it. Falls back to guessing from env vars if the terminal stays quiet
/// or stdin isn't a terminal. Expects raw mode to be on already.
pub fn detect_kitty_support() -> bool {
    match query_kitty_support() {
        Some(supported) => supported,
        None => kitty_support_from_env(),
    }
}

/// How long to wait for the terminal's replies. Local terminals answer within
/// a millisecond or two, so this only matters over slow links or when the
/// terminal never answers at all.
#[cfg(unix)]
const QUERY_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(1000);

#[cfg(unix)]
fn query_kitty_support() -> Option<bool> {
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
        stdout
            .write_all(b"\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\\x1b[c")
            .ok()?;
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
fn query_kitty_support() -> Option<bool> {
    None
}

/// Reads the replies to the graphics query and DA1. Returns `None` until the
/// DA1 reply is complete, then whether a graphics reply said OK.
fn parse_query_reply(reply: &[u8]) -> Option<bool> {
    let da1_start = find(reply, b"\x1b[?")?;
    let da1_body = &reply[da1_start + 3..];
    let end = da1_body.iter().position(|&b| !(b.is_ascii_digit() || b == b';'))?;
    if da1_body[end] != b'c' {
        return None;
    }
    let before_da1 = &reply[..da1_start];
    Some(
        find(before_da1, b"\x1b_Gi=31;")
            .is_some_and(|i| before_da1[i + 8..].starts_with(b"OK")),
    )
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

/// Render framebuffer via Kitty Graphics Protocol directly to stdout.
/// Bypasses ratatui by writing escape sequences directly.
/// Delete all kitty graphics images (call when leaving kitty mode or exiting).
pub fn cleanup_kitty() -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    write!(stdout, "\x1b_Ga=d,d=A,q=2\x1b\\")?;
    stdout.flush()
}

/// Reusable scratch buffers and transmit state for kitty-protocol rendering.
///
/// Holding the buffers across frames avoids reallocating roughly half a
/// megabyte every frame, and the stored frame signature lets us skip
/// retransmitting a frame that is identical to the last one (static menus,
/// paused scenes). Uses double buffering: it alternates between image IDs 1
/// and 2 so the old frame stays visible until the new one is fully transmitted
/// and placed.
pub struct KittyEncoder {
    frame: u32,
    compressed: Vec<u8>,
    encoded: Vec<u8>,
    out: Vec<u8>,
    prev_sig: Option<(u64, u32, u32)>,
}

impl KittyEncoder {
    pub fn new() -> Self {
        Self {
            frame: 0,
            compressed: Vec::new(),
            encoded: Vec::new(),
            out: Vec::new(),
            prev_sig: None,
        }
    }

    /// Reset transmit state. Call when entering/leaving kitty mode or after
    /// clearing the screen, so the next frame is always transmitted in full.
    pub fn reset(&mut self) {
        self.frame = 0;
        self.prev_sig = None;
    }

    /// Render the framebuffer via the Kitty Graphics Protocol directly to
    /// stdout. The HUD is already rasterized into the framebuffer as pixels.
    ///
    /// `allow_skip` should be true only on screens that can be static (menus):
    /// it enables an unchanged-frame check that suppresses redundant transmits.
    /// During flight the frame changes essentially every time, so the caller
    /// passes false to skip the hash entirely.
    pub fn render_frame(
        &mut self,
        fb: &Framebuffer,
        term_cols: u16,
        term_rows: u16,
        allow_skip: bool,
    ) -> io::Result<()> {
        // Reinterpret the framebuffer colors as a tightly packed RGB byte slice.
        // Sound because `Color` is `#[repr(C)]` with three `u8` fields and no
        // padding, so `&[Color]` is exactly `3 * len` contiguous bytes. This
        // feeds the compressor directly, with no per-frame pack copy.
        let rgb: &[u8] = unsafe {
            std::slice::from_raw_parts(fb.color.as_ptr() as *const u8, fb.color.len() * 3)
        };

        // On potentially static screens, skip retransmitting a byte-identical
        // frame: the previous placement is still on screen. FNV-1a over the
        // pixels; only paid when skipping is worthwhile.
        let sig = if allow_skip {
            let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
            for &byte in rgb {
                hash ^= byte as u64;
                hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
            let sig = (hash, fb.width, fb.height);
            if self.prev_sig == Some(sig) {
                return Ok(());
            }
            Some(sig)
        } else {
            None
        };

        let new_id = if self.frame.is_multiple_of(2) { 1 } else { 2 };
        let old_id = if self.frame.is_multiple_of(2) { 2 } else { 1 };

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

        // Build the escape-sequence stream in the reused buffer.
        self.out.clear();
        // Move cursor to top-left.
        self.out.extend_from_slice(b"\x1b[H");

        // Step 1: transmit new image data silently (a=t, zlib payload, no display yet).
        const CHUNK_SIZE: usize = 4096;
        let total_chunks = encoded.len().div_ceil(CHUNK_SIZE);
        for (i, chunk) in encoded.chunks(CHUNK_SIZE).enumerate() {
            let m = if i == total_chunks - 1 { 0 } else { 1 };
            if i == 0 {
                write!(
                    self.out,
                    "\x1b_Ga=t,i={},f=24,s={},v={},o=z,q=2,m={};",
                    new_id, fb.width, fb.height, m,
                )?;
            } else {
                write!(self.out, "\x1b_Gm={};", m)?;
            }
            self.out.extend_from_slice(chunk);
            self.out.extend_from_slice(b"\x1b\\");
        }

        // Step 2: place new image, atomically replacing the old placement.
        write!(
            self.out,
            "\x1b_Ga=p,i={},p=1,c={},r={},q=2,C=1\x1b\\",
            new_id, term_cols, term_rows,
        )?;

        // Step 3: delete old image data (frees terminal memory, no visual effect).
        if self.frame > 0 {
            write!(self.out, "\x1b_Ga=d,d=i,i={},q=2\x1b\\", old_id)?;
        }

        // Single write + flush.
        let mut stdout = io::stdout().lock();
        stdout.write_all(&self.out)?;
        stdout.flush()?;

        self.frame += 1;
        self.prev_sig = sig;
        Ok(())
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
    use super::parse_query_reply;

    #[test]
    fn graphics_ok_before_da1_means_supported() {
        assert_eq!(parse_query_reply(b"\x1b_Gi=31;OK\x1b\\\x1b[?62;22c"), Some(true));
    }

    #[test]
    fn da1_alone_means_unsupported() {
        assert_eq!(parse_query_reply(b"\x1b[?62;4;22c"), Some(false));
    }

    #[test]
    fn graphics_error_means_unsupported() {
        let reply = b"\x1b_Gi=31;ENOTSUPPORTED:no\x1b\\\x1b[?62c";
        assert_eq!(parse_query_reply(reply), Some(false));
    }

    #[test]
    fn waits_for_complete_da1() {
        assert_eq!(parse_query_reply(b"\x1b_Gi=31;OK\x1b\\"), None);
        assert_eq!(parse_query_reply(b"\x1b_Gi=31;OK\x1b\\\x1b[?62;2"), None);
    }

    #[test]
    fn ignores_input_mixed_in() {
        assert_eq!(parse_query_reply(b"w\x1b_Gi=31;OK\x1b\\a\x1b[?1;2c"), Some(true));
    }
}
