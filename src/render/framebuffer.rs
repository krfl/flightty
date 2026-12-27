/// RGB color.
///
/// `repr(C)` guarantees the three bytes are laid out in field order with no
/// padding, so a `&[Color]` can be soundly reinterpreted as a tightly packed
/// RGB byte slice (see `KittyEncoder::render_frame`).
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Color {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    pub const BLACK: Self = Self::new(0, 0, 0);

    pub fn scale(self, factor: f32) -> Self {
        Self {
            r: (self.r as f32 * factor).min(255.0) as u8,
            g: (self.g as f32 * factor).min(255.0) as u8,
            b: (self.b as f32 * factor).min(255.0) as u8,
        }
    }

    /// Linearly interpolate between two colors.
    #[inline]
    pub fn lerp(self, other: Color, t: f32) -> Color {
        Color {
            r: (self.r as f32 + (other.r as f32 - self.r as f32) * t) as u8,
            g: (self.g as f32 + (other.g as f32 - self.g as f32) * t) as u8,
            b: (self.b as f32 + (other.b as f32 - self.b as f32) * t) as u8,
        }
    }
}

/// Software framebuffer with color and depth.
pub struct Framebuffer {
    pub width: u32,
    pub height: u32,
    pub color: Vec<Color>,
    pub depth: Vec<f32>,
}

impl Framebuffer {
    pub fn new(width: u32, height: u32) -> Self {
        let size = (width * height) as usize;
        Self {
            width,
            height,
            color: vec![Color::BLACK; size],
            depth: vec![f32::INFINITY; size],
        }
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if self.width == width && self.height == height {
            return;
        }
        self.width = width;
        self.height = height;
        let size = (width * height) as usize;
        self.color.resize(size, Color::BLACK);
        self.depth.resize(size, f32::INFINITY);
    }

    /// Clear with a vertical gradient from zenith (top) to horizon (bottom).
    pub fn clear_gradient(&mut self, zenith: Color, horizon: Color) {
        self.depth.fill(f32::INFINITY);
        for y in 0..self.height {
            let t = y as f32 / self.height.max(1) as f32;
            let row_color = zenith.lerp(horizon, t);
            let start = (y * self.width) as usize;
            let end = start + self.width as usize;
            self.color[start..end].fill(row_color);
        }
    }
}
