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

/// Detect if the terminal supports the Kitty graphics protocol via env vars.
pub fn detect_kitty_support() -> bool {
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

