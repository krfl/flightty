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

    #[allow(dead_code)]
    pub fn luminance(self) -> f32 {
        (0.299 * self.r as f32 + 0.587 * self.g as f32 + 0.114 * self.b as f32) / 255.0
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

    #[allow(dead_code)]
    pub fn clear(&mut self, sky_color: Color) {
        self.color.fill(sky_color);
        self.depth.fill(f32::INFINITY);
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

    #[inline]
    #[allow(dead_code)]
    pub fn set_pixel(&mut self, x: u32, y: u32, z: f32, color: Color) {
        if x >= self.width || y >= self.height {
            return;
        }
        let idx = (y * self.width + x) as usize;
        if z < self.depth[idx] {
            self.depth[idx] = z;
            self.color[idx] = color;
        }
    }

    #[inline]
    #[allow(dead_code)]
    pub fn get_pixel(&self, x: u32, y: u32) -> Color {
        self.color[(y * self.width + x) as usize]
    }

    /// Darken a rectangle by `factor`, clipped to the buffer.
    pub fn shade_rect(&mut self, x: i32, y: i32, w: i32, h: i32, factor: f32) {
        let (fw, fh) = (self.width as i32, self.height as i32);
        for py in y.max(0)..(y + h).min(fh) {
            let row = (py * fw) as usize;
            for px in x.max(0)..(x + w).min(fw) {
                let c = &mut self.color[row + px as usize];
                *c = c.scale(factor);
            }
        }
    }

    /// Merge another framebuffer into this one using depth comparison.
    #[allow(dead_code)]
    pub fn merge(&mut self, other: &Framebuffer) {
        for i in 0..self.depth.len() {
            if other.depth[i] < self.depth[i] {
                self.depth[i] = other.depth[i];
                self.color[i] = other.color[i];
            }
        }
    }
}
