//! Draws egui's triangles with the processor, the way a graphics card would: the same rule for
//! which pixels belong to a triangle, the same smooth colours, the same blending.
//!
//! Nothing here knows about Windows. [`Scene::draw`] fills one rectangle of pixels; [`Damage`] says
//! which rectangles need it, so that an unchanged window costs nothing and no picture of the whole
//! window has to be kept in memory.

use std::collections::HashMap;

use egui::epaint::{ClippedPrimitive, ImageData, ImageDelta, Primitive, Vertex};
use egui::{Color32, TextureFilter, TextureId};

/// Corner positions are rounded to this fraction of a pixel, like graphics cards do. With whole
/// numbers, triangles that share an edge never overlap and never leave a gap.
const SUBPIXEL_BITS: u32 = 8;
const SUBPIXEL: i64 = 1 << SUBPIXEL_BITS;
/// Positions beyond this many pixels are nonsense; it keeps the sums below far from overflowing.
const FARTHEST: f32 = 1_000_000.0;
/// 255 * 255: the highest value of a colour times a texel.
const FULL: u32 = 255 * 255;

/// A rectangle of pixels; `right` and `bottom` are just outside of it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Area {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Area {
    pub fn is_empty(&self) -> bool {
        self.left >= self.right || self.top >= self.bottom
    }

    pub fn width(&self) -> usize {
        usize::try_from(self.right - self.left).unwrap_or(0)
    }

    pub fn height(&self) -> usize {
        usize::try_from(self.bottom - self.top).unwrap_or(0)
    }

    pub fn pixels(&self) -> usize {
        self.width() * self.height()
    }

    pub fn intersect(&self, other: &Self) -> Self {
        Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        }
    }

    fn union(&self, other: &Self) -> Self {
        Self {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }
}

/// The pixels of a texture. The letters are white with a varying opacity: one byte says it all.
enum Texels {
    White(Vec<u8>),
    Color(Vec<Color32>),
}

impl Texels {
    fn from(pixels: &[Color32]) -> Self {
        match white(pixels) {
            Some(opacity) => Self::White(opacity),
            None => Self::Color(pixels.to_vec()),
        }
    }
}

/// The opacities, if every pixel is white (with its colour already multiplied by the opacity).
fn white(pixels: &[Color32]) -> Option<Vec<u8>> {
    let is_white = |p: &Color32| p.r() == p.a() && p.g() == p.a() && p.b() == p.a();
    pixels.iter().all(is_white).then(|| pixels.iter().map(Color32::a).collect())
}

struct Texture {
    width: usize,
    height: usize,
    texels: Texels,
    smooth: bool,
    /// Changes with every update, so that what is drawn with the texture counts as changed too.
    version: u64,
}

impl Texture {
    fn texel(&self, x: usize, y: usize) -> [u8; 4] {
        let index = y * self.width + x;
        match &self.texels {
            Texels::White(opacity) => [opacity[index]; 4],
            Texels::Color(pixels) => pixels[index].to_array(),
        }
    }

    /// The colour at a position in texels; the edge pixels go on for ever outside of the texture.
    fn sample(&self, x: f32, y: f32) -> [f32; 4] {
        let (last_x, last_y) = ((self.width - 1) as f32, (self.height - 1) as f32);
        if !self.smooth {
            let (x, y) = (x.floor().clamp(0.0, last_x), y.floor().clamp(0.0, last_y));
            return self.texel(x as usize, y as usize).map(f32::from);
        }
        // The middle of a texel is at one half.
        let (x, y) = ((x - 0.5).clamp(0.0, last_x), (y - 0.5).clamp(0.0, last_y));
        let (left, top) = (x as usize, y as usize);
        let (right, bottom) = ((left + 1).min(self.width - 1), (top + 1).min(self.height - 1));
        let (along, down) = (x - left as f32, y - top as f32);
        let corners = [self.texel(left, top), self.texel(right, top), self.texel(left, bottom), self.texel(right, bottom)];
        std::array::from_fn(|channel| {
            let [a, b, c, d] = corners.map(|corner| f32::from(corner[channel]));
            let (upper, lower) = (a + (b - a) * along, c + (d - c) * along);
            upper + (lower - upper) * down
        })
    }
}

/// The textures egui has handed out: its letters, and the seek bar's preview pictures.
#[derive(Default)]
pub struct Textures {
    by_id: HashMap<TextureId, Texture>,
    updates: u64,
}

impl Textures {
    /// A new texture, or new pixels for a part of one.
    pub fn set(&mut self, id: TextureId, delta: &ImageDelta) {
        let ImageData::Color(image) = &delta.image;
        let [width, height] = image.resolution();
        let pixels = image.pixels();
        if width == 0 || height == 0 || pixels.len() < width * height {
            return;
        }
        self.updates += 1;
        let Some([x, y]) = delta.pos else {
            let texture = Texture {
                width,
                height,
                texels: Texels::from(pixels),
                // The app neither repeats textures nor uses smaller copies of them (mipmaps).
                smooth: delta.options.magnification == TextureFilter::Linear,
                version: self.updates,
            };
            self.by_id.insert(id, texture);
            return;
        };
        let Some(texture) = self.by_id.get_mut(&id) else { return };
        if x + width > texture.width || y + height > texture.height {
            return;
        }
        texture.version = self.updates;
        let opacity = white(pixels);
        if let (Texels::White(old), None) = (&texture.texels, &opacity) {
            texture.texels = Texels::Color(old.iter().map(|&a| Color32::from_rgba_premultiplied(a, a, a, a)).collect());
        }
        for row in 0..height {
            let from = row * width..(row + 1) * width;
            let to = (y + row) * texture.width + x;
            match (&mut texture.texels, &opacity) {
                (Texels::White(old), Some(new)) => old[to..to + width].copy_from_slice(&new[from]),
                (Texels::White(_), None) => {} // it has just been turned into colours
                (Texels::Color(old), _) => old[to..to + width].copy_from_slice(&pixels[from]),
            }
        }
    }

    pub fn free(&mut self, id: TextureId) {
        self.by_id.remove(&id);
    }
}

/// What egui wants on the screen.
pub struct Scene<'a> {
    pub primitives: &'a [ClippedPrimitive],
    pub textures: &'a Textures,
    /// Pixels per egui point.
    pub scale: f32,
}

/// A triangle in pixels, with its corners clockwise.
struct Triangle<'a> {
    corners: [&'a Vertex; 3],
    /// The corners' places, in fractions of a pixel (see [`SUBPIXEL`]).
    at: [(i64, i64); 3],
    /// Twice the size, in the same fractions.
    size: i64,
    /// The pixels it can touch.
    bounds: Area,
}

impl<'a> Triangle<'a> {
    /// `None` for a triangle that covers no pixel inside of `clip`.
    fn new(corners: [&'a Vertex; 3], scale: f32, clip: &Area) -> Option<Self> {
        if !corners.iter().all(|corner| corner.pos.x.is_finite() && corner.pos.y.is_finite()) {
            return None;
        }
        let snap = |points: f32| ((points * scale).clamp(-FARTHEST, FARTHEST) * SUBPIXEL as f32).round() as i64;
        let at = corners.map(|corner| (snap(corner.pos.x), snap(corner.pos.y)));
        let xs = at.map(|(x, _)| x);
        let ys = at.map(|(_, y)| y);
        // The first and the last pixel whose middle lies between the outermost corners.
        let first = |values: [i64; 3]| {
            let [a, b, c] = values;
            ((a.min(b).min(c) + SUBPIXEL / 2 - 1) >> SUBPIXEL_BITS) as i32
        };
        let end = |values: [i64; 3]| {
            let [a, b, c] = values;
            ((a.max(b).max(c) + SUBPIXEL / 2) >> SUBPIXEL_BITS) as i32
        };
        let bounds = Area { left: first(xs), top: first(ys), right: end(xs), bottom: end(ys) }.intersect(clip);
        if bounds.is_empty() {
            return None;
        }
        let [a, b, c] = at;
        let size = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
        match size {
            0 => None,
            1.. => Some(Self { corners, at, size, bounds }),
            _ => {
                let [first, second, third] = corners;
                Some(Self { corners: [first, third, second], at: [a, c, b], size: -size, bounds })
            }
        }
    }

    /// The pixels of row `y` whose middle is inside: the first one, and the one after the last.
    /// A middle exactly on an edge belongs to the triangle below or to the right of that edge.
    fn span(&self, y: i32) -> (i32, i32) {
        let (mut from, mut to) = (i64::from(self.bounds.left), i64::from(self.bounds.right));
        let middle = i64::from(y) * SUBPIXEL + SUBPIXEL / 2;
        for (start, end) in [(self.at[0], self.at[1]), (self.at[1], self.at[2]), (self.at[2], self.at[0])] {
            let (dx, dy) = (end.0 - start.0, end.1 - start.1);
            let owns_its_edge = dy < 0 || (dy == 0 && dx > 0);
            // Inside means `side + step * x >= 0`.
            let side = dx * (middle - start.1) - dy * (SUBPIXEL / 2 - start.0) - i64::from(!owns_its_edge);
            let step = -dy * SUBPIXEL;
            match step {
                1.. => from = from.max(-side.div_euclid(step)),
                0 if side < 0 => return (0, 0),
                0 => {}
                _ => to = to.min(side.div_euclid(-step) + 1),
            }
        }
        if from < to { (from as i32, to as i32) } else { (0, 0) }
    }

    /// How a value that is known at the corners runs over the pixels.
    fn slope(&self, values: [f32; 3]) -> Slope {
        let fraction = SUBPIXEL as f32;
        let [a, b, c] = self.at;
        let [(bx, by), (cx, cy)] = [b, c].map(|(x, y)| ((x - a.0) as f32 / fraction, (y - a.1) as f32 / fraction));
        let size = self.size as f32 / (fraction * fraction);
        let [first, second, third] = values;
        let (second, third) = (second - first, third - first);
        let per_x = (second * cy - third * by) / size;
        let per_y = (third * bx - second * cx) / size;
        // Counted from the middle of the first pixel, which keeps the numbers small.
        let offset = |pixel: i32, corner: i64| {
            (i64::from(pixel) * SUBPIXEL + SUBPIXEL / 2 - corner) as f32 / fraction
        };
        let start = first + per_x * offset(self.bounds.left, a.0) + per_y * offset(self.bounds.top, a.1);
        Slope { start, per_x, per_y, left: self.bounds.left, top: self.bounds.top }
    }
}

/// A value that changes evenly over the picture.
#[derive(Clone, Copy)]
struct Slope {
    /// The value in the middle of the pixel (`left`, `top`).
    start: f32,
    per_x: f32,
    per_y: f32,
    left: i32,
    top: i32,
}

impl Slope {
    fn at(&self, x: i32, y: i32) -> f32 {
        self.start + self.per_x * (x - self.left) as f32 + self.per_y * (y - self.top) as f32
    }
}

/// Splits a pixel (`0x00RRGGBB`) into red, green and blue.
fn channels(pixel: u32) -> [u32; 3] {
    [(pixel >> 16) & 255, (pixel >> 8) & 255, pixel & 255]
}

fn pack([red, green, blue]: [u32; 3]) -> u32 {
    (red << 16) | (green << 8) | blue
}

/// `paint` over `under`. The paint's channels are colour times texel, 0 to [`FULL`], and already
/// multiplied by the opacity, as egui's colours are.
#[inline]
fn blend(under: u32, paint: [u32; 4]) -> u32 {
    let [red, green, blue, opacity] = paint;
    let through = FULL - opacity;
    let [under_red, under_green, under_blue] = channels(under);
    let mix = |over: u32, under: u32| ((over * 255 + under * through + FULL / 2) / FULL).min(255);
    pack([mix(red, under_red), mix(green, under_green), mix(blue, under_blue)])
}

/// The same with fractions, for colours that change from pixel to pixel; channels 0 to 255.
#[inline]
fn blend_smooth(under: u32, paint: [f32; 4]) -> u32 {
    let [red, green, blue, opacity] = paint;
    let through = 1.0 - opacity / 255.0;
    let [under_red, under_green, under_blue] = channels(under);
    let mix = |over: f32, under: u32| ((over + under as f32 * through + 0.5) as u32).min(255);
    pack([mix(red, under_red), mix(green, under_green), mix(blue, under_blue)])
}

fn times(color: [u8; 4], texel: [u8; 4]) -> [u32; 4] {
    std::array::from_fn(|channel| u32::from(color[channel]) * u32::from(texel[channel]))
}

/// The clipping rectangle in whole pixels, as egui's own OpenGL painter rounds it.
fn clip_area(clip: egui::Rect, scale: f32) -> Area {
    let pixel = |points: f32| (points * scale).round() as i32;
    Area { left: pixel(clip.min.x), top: pixel(clip.min.y), right: pixel(clip.max.x), bottom: pixel(clip.max.y) }
}

impl Scene<'_> {
    /// Calls `each` for every triangle that touches `area`, from the back to the front.
    fn triangles(&self, area: &Area, mut each: impl FnMut(&Triangle<'_>, TextureId, &Texture)) {
        for ClippedPrimitive { clip_rect, primitive } in self.primitives {
            // The other kind (a paint callback) is for OpenGL; the app only uses it without Windows.
            let Primitive::Mesh(mesh) = primitive else { continue };
            let clip = clip_area(*clip_rect, self.scale).intersect(area);
            if clip.is_empty() {
                continue;
            }
            let Some(texture) = self.textures.by_id.get(&mesh.texture_id) else { continue };
            for corners in mesh.indices.as_chunks::<3>().0 {
                let corner = |index: usize| mesh.vertices.get(corners[index] as usize);
                let (Some(a), Some(b), Some(c)) = (corner(0), corner(1), corner(2)) else { continue };
                if let Some(triangle) = Triangle::new([a, b, c], self.scale, &clip) {
                    each(&triangle, mesh.texture_id, texture);
                }
            }
        }
    }

    /// Fills `pixels` (`0x00RRGGBB`, row by row) with what belongs into `area`, over `background`.
    pub fn draw(&self, area: Area, background: Color32, pixels: &mut [u32]) {
        let width = area.width();
        if area.is_empty() || pixels.len() < area.pixels() {
            return;
        }
        pixels.fill(pack([background.r(), background.g(), background.b()].map(u32::from)));
        self.triangles(&area, |triangle, _, texture| {
            let paint = Paint::of(triangle, texture);
            for y in triangle.bounds.top..triangle.bounds.bottom {
                let (from, to) = triangle.span(y);
                if from >= to {
                    continue;
                }
                // Inside the area, because the triangle's bounds are.
                let row = (y - area.top) as usize * width;
                let left = row + (from - area.left) as usize;
                let right = row + (to - area.left) as usize;
                paint.row(texture, &mut pixels[left..right], from, y);
            }
        });
    }
}

/// How a triangle is filled.
enum Paint {
    /// One colour everywhere (panels, buttons, the inside of shapes).
    Flat([u32; 4]),
    /// A colour that changes: the soft edges of shapes. In 0 to 255.
    Shaded([Slope; 4]),
    /// A piece of a texture in one colour (letters, pictures). Places in texels.
    Textured { color: [u8; 4], x: Slope, y: Slope },
    /// Both change.
    ShadedTexture { color: [Slope; 4], x: Slope, y: Slope },
}

impl Paint {
    fn of(triangle: &Triangle<'_>, texture: &Texture) -> Self {
        let [a, b, c] = triangle.corners;
        let one_color = a.color == b.color && b.color == c.color;
        let one_texel = a.uv == b.uv && b.uv == c.uv;
        let (width, height) = (texture.width as f32, texture.height as f32);
        let place = || {
            (
                triangle.slope([a, b, c].map(|corner| corner.uv.x * width)),
                triangle.slope([a, b, c].map(|corner| corner.uv.y * height)),
            )
        };
        let shades = |brightness: [f32; 4]| -> [Slope; 4] {
            std::array::from_fn(|channel| {
                triangle.slope([a, b, c].map(|corner| f32::from(corner.color.to_array()[channel]) * brightness[channel]))
            })
        };
        match (one_color, one_texel) {
            (true, true) => {
                let texel = texture.sample(a.uv.x * width, a.uv.y * height).map(|value| value.round() as u8);
                Self::Flat(times(a.color.to_array(), texel))
            }
            (false, true) => {
                Self::Shaded(shades(texture.sample(a.uv.x * width, a.uv.y * height).map(|value| value / 255.0)))
            }
            (true, false) => {
                let (x, y) = place();
                Self::Textured { color: a.color.to_array(), x, y }
            }
            (false, false) => {
                let (x, y) = place();
                Self::ShadedTexture { color: shades([1.0; 4]), x, y }
            }
        }
    }

    /// Paints neighbouring pixels of row `y`, the first of which is at `x`.
    fn row(&self, texture: &Texture, pixels: &mut [u32], x: i32, y: i32) {
        match self {
            Self::Flat([0, 0, 0, 0]) => {}
            Self::Flat(paint @ [red, green, blue, opacity]) => {
                if *opacity == FULL {
                    pixels.fill(pack([red, green, blue].map(|value| ((value + 127) / 255).min(255))));
                } else {
                    for pixel in pixels {
                        *pixel = blend(*pixel, *paint);
                    }
                }
            }
            Self::Shaded(color) => {
                let start = color.map(|slope| slope.at(x, y));
                for (index, pixel) in pixels.iter_mut().enumerate() {
                    let paint = std::array::from_fn(|channel| {
                        (start[channel] + color[channel].per_x * index as f32).clamp(0.0, 255.0)
                    });
                    *pixel = blend_smooth(*pixel, paint);
                }
            }
            Self::Textured { color, x: across, y: down } => {
                if let Some(first) = whole_texels(texture, across, down, x, y, pixels.len()) {
                    return paint_texels(texture, first, *color, pixels);
                }
                let color = color.map(|value| f32::from(value) / 255.0);
                let (left, top) = (across.at(x, y), down.at(x, y));
                for (index, pixel) in pixels.iter_mut().enumerate() {
                    let texel = texture.sample(left + across.per_x * index as f32, top + down.per_x * index as f32);
                    *pixel = blend_smooth(*pixel, std::array::from_fn(|channel| texel[channel] * color[channel]));
                }
            }
            Self::ShadedTexture { color, x: across, y: down } => {
                for (index, pixel) in pixels.iter_mut().enumerate() {
                    let x = x + index as i32;
                    let texel = texture.sample(across.at(x, y), down.at(x, y));
                    *pixel = blend_smooth(
                        *pixel,
                        std::array::from_fn(|channel| texel[channel] * color[channel].at(x, y).clamp(0.0, 255.0) / 255.0),
                    );
                }
            }
        }
    }
}

/// If this row of pixels falls exactly on a row of texels, one on one (all letters do), where in the
/// texture it starts. Graphics cards cannot tell a difference below 1/256 of a texel either.
fn whole_texels(texture: &Texture, across: &Slope, down: &Slope, x: i32, y: i32, count: usize) -> Option<usize> {
    const NEAR: f32 = 1.0 / 256.0;
    let last = x + count as i32 - 1;
    let whole = |value: f32| ((value - 0.5) - (value - 0.5).round()).abs() <= NEAR;
    let (left, right) = (across.at(x, y), across.at(last, y));
    let (top, end) = (down.at(x, y), down.at(last, y));
    if !(whole(left) && whole(right) && whole(top) && whole(end)) {
        return None;
    }
    let index = |value: f32| (value - 0.5).round() as i64;
    let (column, row) = (index(left), index(top));
    let fits = column >= 0
        && row >= 0
        && row < texture.height as i64
        && index(right) - column == count as i64 - 1
        && index(right) < texture.width as i64
        && index(end) == row;
    fits.then(|| row as usize * texture.width + column as usize)
}

/// Paints texels one on one, starting at the texel number `first`.
fn paint_texels(texture: &Texture, first: usize, color: [u8; 4], pixels: &mut [u32]) {
    let range = first..first + pixels.len();
    match &texture.texels {
        Texels::White(opacity) => {
            for (pixel, &opacity) in pixels.iter_mut().zip(&opacity[range]) {
                if opacity != 0 {
                    *pixel = blend(*pixel, times(color, [opacity; 4]));
                }
            }
        }
        Texels::Color(texels) => {
            for (pixel, texel) in pixels.iter_mut().zip(&texels[range]) {
                *pixel = blend(*pixel, times(color, texel.to_array()));
            }
        }
    }
}

/// The side of a tile, in pixels: the window is compared with its last picture tile by tile.
const TILE: i32 = 64;
/// With more separate rectangles than this, one around all of them is quicker.
const MANY: usize = 24;

/// Finds out which parts of the window look different from last time.
#[derive(Default)]
pub struct Damage {
    size: (i32, i32),
    scale: f32,
    /// A number for each tile, made from everything that is drawn in it.
    tiles: Vec<u64>,
}

/// Mixes `value` into `sum`, so that any difference gives a completely different number.
fn mix(sum: u64, value: u64) -> u64 {
    let product = u128::from(sum ^ value ^ 0x9e37_79b9_7f4a_7c15) * 0xd6e8_feb8_6659_fd93_u128;
    (product as u64) ^ ((product >> 64) as u64)
}

fn pair(a: u32, b: u32) -> u64 {
    (u64::from(a) << 32) | u64::from(b)
}

impl Damage {

    /// The rectangles to draw so that a window of `width` x `height` pixels shows `scene`, knowing
    /// that it still shows the scene of the last call, except in `lost`.
    pub fn update(&mut self, scene: &Scene<'_>, width: i32, height: i32, lost: Option<Area>) -> Vec<Area> {
        let window = Area { left: 0, top: 0, right: width, bottom: height };
        if window.is_empty() {
            self.tiles.clear();
            return Vec::new();
        }
        let columns = width.div_euclid(TILE) + i32::from(width % TILE != 0);
        let rows = height.div_euclid(TILE) + i32::from(height % TILE != 0);
        let mut tiles = vec![0_u64; columns as usize * rows as usize];
        scene.triangles(&window, |triangle, id, texture| {
            let id = match id {
                TextureId::Managed(number) => number,
                TextureId::User(number) => !number,
            };
            let mut sum = mix(id, texture.version);
            let Area { left, top, right, bottom } = triangle.bounds;
            sum = mix(sum, pair(left as u32, top as u32));
            sum = mix(sum, pair(right as u32, bottom as u32));
            for corner in triangle.corners {
                sum = mix(sum, pair(corner.pos.x.to_bits(), corner.pos.y.to_bits()));
                sum = mix(sum, pair(corner.uv.x.to_bits(), corner.uv.y.to_bits()));
                sum = mix(sum, u64::from(u32::from_le_bytes(corner.color.to_array())));
            }
            for row in top / TILE..=(bottom - 1) / TILE {
                for column in left / TILE..=(right - 1) / TILE {
                    let tile = &mut tiles[(row * columns + column) as usize];
                    *tile = mix(*tile, sum);
                }
            }
        });

        let same_window = self.size == (width, height) && self.scale == scene.scale && self.tiles.len() == tiles.len();
        let lost = lost.map(|lost| lost.intersect(&window)).filter(|lost| !lost.is_empty());
        let changed = |row: i32, column: i32| {
            let index = (row * columns + column) as usize;
            !same_window || self.tiles[index] != tiles[index] || lost.is_some_and(|lost| !tile(row, column).intersect(&lost).is_empty())
        };
        let mut areas: Vec<Area> = Vec::new();
        for row in 0..rows {
            let mut column = 0;
            while column < columns {
                if !changed(row, column) {
                    column += 1;
                    continue;
                }
                let mut run = tile(row, column);
                while column < columns && changed(row, column) {
                    run.right = tile(row, column).right;
                    column += 1;
                }
                // Continue the rectangle right above, if it is just as wide.
                match areas.iter_mut().find(|a| a.bottom == run.top && a.left == run.left && a.right == run.right) {
                    Some(above) => above.bottom = run.bottom,
                    None => areas.push(run),
                }
            }
        }
        if areas.len() > MANY {
            areas = areas.into_iter().reduce(|all, area| all.union(&area)).into_iter().collect();
        }
        self.size = (width, height);
        self.scale = scene.scale;
        self.tiles = tiles;
        areas.into_iter().map(|area| area.intersect(&window)).collect()
    }
}

fn tile(row: i32, column: i32) -> Area {
    Area { left: column * TILE, top: row * TILE, right: (column + 1) * TILE, bottom: (row + 1) * TILE }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use egui::epaint::{ColorImage, Mesh};
    use egui::{Pos2, Rect, TextureOptions, pos2, vec2};

    const ID: TextureId = TextureId::Managed(0);
    const EVERYWHERE: Rect = Rect::EVERYTHING;

    fn image(size: [usize; 2], pixels: Vec<Color32>) -> ImageData {
        ImageData::Color(Arc::new(ColorImage::new(size, pixels)))
    }

    /// A 4 x 4 texture: white, except for its last row, which is 0, 1/3, 2/3 and fully opaque.
    fn textures() -> Textures {
        let mut pixels = vec![Color32::WHITE; 16];
        for (index, opacity) in [0, 85, 170, 255].into_iter().enumerate() {
            pixels[12 + index] = Color32::from_white_alpha(opacity);
        }
        let mut textures = Textures::default();
        textures.set(ID, &ImageDelta::full(image([4, 4], pixels), TextureOptions::LINEAR));
        textures
    }

    fn vertex(x: f32, y: f32, color: Color32) -> Vertex {
        Vertex { pos: pos2(x, y), uv: pos2(0.125, 0.125), color }
    }

    fn mesh(vertices: Vec<Vertex>, indices: Vec<u32>, clip_rect: Rect) -> ClippedPrimitive {
        let mesh = Mesh { indices, vertices, texture_id: ID };
        ClippedPrimitive { clip_rect, primitive: Primitive::Mesh(mesh) }
    }

    fn quad(rect: Rect, color: Color32) -> ClippedPrimitive {
        let vertices = [rect.left_top(), rect.right_top(), rect.left_bottom(), rect.right_bottom()];
        mesh(vertices.map(|p| vertex(p.x, p.y, color)).to_vec(), vec![0, 1, 2, 2, 1, 3], EVERYWHERE)
    }

    fn draw(primitives: &[ClippedPrimitive], scale: f32, width: i32, height: i32) -> Vec<u32> {
        let textures = textures();
        let area = Area { left: 0, top: 0, right: width, bottom: height };
        let mut pixels = vec![0; area.pixels()];
        Scene { primitives, textures: &textures, scale }.draw(area, Color32::BLACK, &mut pixels);
        pixels
    }

    #[test]
    fn a_rectangle_covers_exactly_its_pixels() {
        let pixels = draw(&[quad(Rect::from_min_size(pos2(2.0, 1.0), vec2(3.0, 2.0)), Color32::RED)], 1.0, 8, 4);
        let red: Vec<usize> = (0..32).filter(|&i| pixels[i] == 0xff0000).collect();
        assert_eq!(red, [10, 11, 12, 18, 19, 20]);
        assert_eq!(pixels.iter().filter(|&&p| p != 0).count(), 6);
    }

    #[test]
    fn the_scale_turns_points_into_pixels() {
        let pixels = draw(&[quad(Rect::from_min_size(pos2(1.0, 0.0), vec2(1.0, 1.0)), Color32::RED)], 2.0, 6, 2);
        assert_eq!(pixels[..6], [0, 0, 0xff0000, 0xff0000, 0, 0]);
        assert_eq!(pixels[..6], pixels[6..]);
    }

    /// With half-transparent paint a pixel painted twice, or not at all, has another colour.
    #[test]
    fn neighbouring_triangles_neither_overlap_nor_leave_gaps() {
        let color = Color32::from_rgba_premultiplied(100, 100, 100, 100);
        // Fans around many centres, including ones exactly on the middle of a pixel.
        for (x, y) in [(20.5, 20.5), (20.0, 20.0), (17.3, 22.9), (3.21, 38.7), (20.501_95, 19.996)] {
            let corners = [pos2(0.0, 0.0), pos2(13.7, 0.0), pos2(40.0, 0.0), pos2(40.0, 21.3), pos2(40.0, 40.0), pos2(8.5, 40.0), pos2(0.0, 40.0), pos2(0.0, 7.5)];
            let mut vertices = vec![vertex(x, y, color)];
            vertices.extend(corners.map(|p: Pos2| vertex(p.x, p.y, color)));
            let indices = (0..8).flat_map(|i| [0, 1 + i, 1 + (i + 1) % 8]).collect();
            let pixels = draw(&[mesh(vertices, indices, EVERYWHERE)], 1.0, 40, 40);
            assert!(pixels.iter().all(|&p| p == 0x646464), "centre {x}, {y}");
        }
    }

    #[test]
    fn both_directions_around_a_triangle_give_the_same_picture() {
        let corners = [(1.2, 0.7), (9.6, 3.1), (4.4, 8.9)].map(|(x, y)| vertex(x, y, Color32::GREEN)).to_vec();
        let one = draw(&[mesh(corners.clone(), vec![0, 1, 2], EVERYWHERE)], 1.0, 10, 10);
        let other = draw(&[mesh(corners, vec![0, 2, 1], EVERYWHERE)], 1.0, 10, 10);
        assert!(one.contains(&0x00ff00));
        assert_eq!(one, other);
    }

    #[test]
    fn nothing_is_painted_outside_of_the_clipping_rectangle() {
        let mut primitive = quad(Rect::from_min_size(Pos2::ZERO, vec2(8.0, 8.0)), Color32::WHITE);
        primitive.clip_rect = Rect::from_min_max(pos2(1.6, 2.0), pos2(3.4, 4.0));
        let pixels = draw(&[primitive], 1.0, 8, 8);
        let painted: Vec<usize> = (0..64).filter(|&i| pixels[i] != 0).collect();
        assert_eq!(painted, [18, 26], "1.6 rounds to 2 and 3.4 to 3");
    }

    #[test]
    fn paint_is_blended_like_egui_expects() {
        let square = Rect::from_min_size(Pos2::ZERO, vec2(1.0, 1.0));
        let under = quad(square, Color32::from_rgb(200, 100, 0));
        let half = quad(square, Color32::from_rgba_premultiplied(64, 0, 128, 128));
        // 64 + 200 * 127/255 = 163.6; 100 * 127/255 = 49.8; 128
        assert_eq!(draw(&[under.clone(), half], 1.0, 1, 1), [0xa43280]);
        // Opacity 0 with a colour adds light, and stops at white.
        let light = quad(square, Color32::from_rgba_premultiplied(100, 100, 100, 0));
        assert_eq!(draw(&[under, light], 1.0, 1, 1), [0xffc864]);
    }

    #[test]
    fn colours_run_smoothly_from_corner_to_corner() {
        let (dark, bright) = (Color32::BLACK, Color32::WHITE);
        let vertices = vec![vertex(0.0, 0.0, dark), vertex(4.0, 0.0, bright), vertex(0.0, 1.0, dark), vertex(4.0, 1.0, bright)];
        let pixels = draw(&[mesh(vertices, vec![0, 1, 2, 2, 1, 3], EVERYWHERE)], 1.0, 4, 1);
        let gray: Vec<u32> = pixels.iter().map(|p| p & 255).collect();
        assert_eq!(gray, [32, 96, 159, 223], "1/8, 3/8, 5/8 and 7/8 of 255");
    }

    fn textured(rect: Rect, uv: Rect, color: Color32) -> ClippedPrimitive {
        let corner = |x: f32, y: f32, u: f32, v: f32| Vertex { pos: pos2(x, y), uv: pos2(u, v), color };
        let vertices = vec![
            corner(rect.left(), rect.top(), uv.left(), uv.top()),
            corner(rect.right(), rect.top(), uv.right(), uv.top()),
            corner(rect.left(), rect.bottom(), uv.left(), uv.bottom()),
            corner(rect.right(), rect.bottom(), uv.right(), uv.bottom()),
        ];
        mesh(vertices, vec![0, 1, 2, 2, 1, 3], EVERYWHERE)
    }

    #[test]
    fn letters_are_copied_texel_by_texel_in_their_colour() {
        let last_row = Rect::from_min_max(pos2(0.0, 0.75), pos2(1.0, 1.0));
        let place = Rect::from_min_size(pos2(1.0, 0.0), vec2(4.0, 1.0));
        let pixels = draw(&[textured(place, last_row, Color32::from_rgb(255, 0, 51))], 1.0, 6, 1);
        assert_eq!(pixels, [0, 0, 0x550011, 0xaa0022, 0xff0033, 0]);
    }

    #[test]
    fn an_enlarged_picture_is_smooth_and_does_not_bleed_over_its_edge() {
        let last_row = Rect::from_min_max(pos2(0.0, 0.875), pos2(1.0, 0.875));
        let place = Rect::from_min_size(pos2(0.0, 0.0), vec2(8.0, 1.0));
        let pixels = draw(&[textured(place, last_row, Color32::WHITE)], 1.0, 8, 1);
        let gray: Vec<u32> = pixels.iter().map(|p| p & 255).collect();
        assert_eq!(gray, [0, 21, 64, 106, 149, 191, 234, 255]);
    }

    #[test]
    fn a_part_of_a_texture_can_be_replaced() {
        let mut textures = textures();
        let before = textures.by_id[&ID].version;
        let gray = Color32::from_white_alpha(9);
        textures.set(ID, &ImageDelta::partial([1, 2], image([2, 1], vec![gray; 2]), TextureOptions::LINEAR));
        let texture = &textures.by_id[&ID];
        assert!(matches!(texture.texels, Texels::White(_)), "still one byte for each texel");
        assert_eq!([0, 1, 2, 3].map(|x| texture.texel(x, 2)[3]), [255, 9, 9, 255]);
        assert_ne!(texture.version, before);

        textures.set(ID, &ImageDelta::partial([3, 3], image([1, 1], vec![Color32::RED]), TextureOptions::LINEAR));
        let texture = &textures.by_id[&ID];
        assert_eq!(texture.texel(3, 3), [255, 0, 0, 255]);
        assert_eq!(texture.texel(1, 2), [9; 4], "the rest is as before");

        // One that does not fit is ignored.
        textures.set(ID, &ImageDelta::partial([3, 3], image([2, 1], vec![gray; 2]), TextureOptions::LINEAR));
        assert_eq!(textures.by_id[&ID].texel(3, 3), [255, 0, 0, 255]);
    }

    #[test]
    fn silly_triangles_are_harmless() {
        let far = [(f32::NAN, 0.0), (f32::INFINITY, 0.0), (1e30, -1e30)];
        for (x, y) in far {
            let vertices = vec![vertex(0.0, 0.0, Color32::RED), vertex(x, y, Color32::RED), vertex(0.0, 4.0, Color32::RED)];
            draw(&[mesh(vertices, vec![0, 1, 2], EVERYWHERE)], 1.0, 4, 4);
        }
        // An index that does not exist, and a triangle without a size.
        let line = vec![vertex(0.0, 0.0, Color32::RED), vertex(2.0, 2.0, Color32::RED), vertex(4.0, 4.0, Color32::RED)];
        let pixels = draw(&[mesh(line, vec![0, 1, 2, 0, 1, 9], EVERYWHERE)], 1.0, 4, 4);
        assert!(pixels.iter().all(|&p| p == 0));
    }

    const WIDTH: i32 = 200;
    const HEIGHT: i32 = 150;

    fn update(damage: &mut Damage, primitives: &[ClippedPrimitive], textures: &Textures, lost: Option<Area>) -> Vec<Area> {
        damage.update(&Scene { primitives, textures, scale: 1.0 }, WIDTH, HEIGHT, lost)
    }

    #[test]
    fn only_what_changed_is_drawn_again() {
        let textures = textures();
        let back = quad(Rect::from_min_size(Pos2::ZERO, vec2(200.0, 150.0)), Color32::GRAY);
        let button = |color| quad(Rect::from_min_size(pos2(70.0, 70.0), vec2(20.0, 10.0)), color);
        let mut damage = Damage::default();
        let all = Area { left: 0, top: 0, right: WIDTH, bottom: HEIGHT };
        assert_eq!(update(&mut damage, &[back.clone(), button(Color32::RED)], &textures, None), [all]);
        assert_eq!(update(&mut damage, &[back.clone(), button(Color32::RED)], &textures, None), []);
        let tile = Area { left: 64, top: 64, right: 128, bottom: 128 };
        assert_eq!(update(&mut damage, &[back.clone(), button(Color32::BLUE)], &textures, None), [tile]);
        assert_eq!(update(&mut damage, std::slice::from_ref(&back), &textures, None), [tile], "it is gone");
        // Uncovered by another window.
        let lost = Area { left: 190, top: 0, right: 195, bottom: 70 };
        let corner = Area { left: 128, top: 0, right: 200, bottom: 128 };
        assert_eq!(update(&mut damage, std::slice::from_ref(&back), &textures, Some(lost)), [corner]);
        // Another size: everything.
        let scene = Scene { primitives: &[back], textures: &textures, scale: 1.0 };
        assert_eq!(damage.update(&scene, 100, HEIGHT, None), [Area { right: 100, ..all }]);
    }

    #[test]
    fn new_texels_count_as_a_change() {
        let mut textures = textures();
        let button = quad(Rect::from_min_size(pos2(10.0, 10.0), vec2(20.0, 10.0)), Color32::RED);
        let mut damage = Damage::default();
        update(&mut damage, std::slice::from_ref(&button), &textures, None);
        textures.set(ID, &ImageDelta::partial([0, 0], image([1, 1], vec![Color32::GREEN]), TextureOptions::LINEAR));
        assert_eq!(update(&mut damage, &[button], &textures, None), [Area { left: 0, top: 0, right: 64, bottom: 64 }]);
    }

    /// Drawing piece by piece must give the same picture as drawing it in one go.
    #[test]
    fn pieces_fit_together() {
        let textures = textures();
        let mut primitives = vec![quad(Rect::from_min_size(pos2(3.3, 4.7), vec2(150.2, 99.9)), Color32::from_rgb(90, 20, 200))];
        let shades = [Color32::from_rgba_premultiplied(9, 200, 9, 200), Color32::TRANSPARENT, Color32::from_white_alpha(120)];
        let corners = [(5.1, 140.2), (190.4, 77.7), (61.3, 2.2)];
        let vertices = corners.iter().zip(shades).map(|(&(x, y), color)| vertex(x, y, color)).collect();
        primitives.push(mesh(vertices, vec![0, 1, 2], EVERYWHERE));
        let scene = Scene { primitives: &primitives, textures: &textures, scale: 1.0 };
        let all = Area { left: 0, top: 0, right: WIDTH, bottom: HEIGHT };
        let mut whole = vec![0; all.pixels()];
        scene.draw(all, Color32::BLACK, &mut whole);
        let piece = Area { left: 60, top: 31, right: 131, bottom: 97 };
        let mut pixels = vec![0; piece.pixels()];
        scene.draw(piece, Color32::BLACK, &mut pixels);
        for (index, &pixel) in pixels.iter().enumerate() {
            let (x, y) = (piece.left as usize + index % piece.width(), piece.top as usize + index / piece.width());
            let expected = whole[y * WIDTH as usize + x];
            let near = channels(pixel).iter().zip(channels(expected)).all(|(a, b)| a.abs_diff(b) <= 1);
            assert!(near, "{x}, {y}: {pixel:06x} instead of {expected:06x}");
        }
    }
}
