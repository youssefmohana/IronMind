//! The desktop background: a few glossy spheres floating in soft light over a
//! dark gradient, shaded in 3D. Also the frosted copy that glass windows show
//! through.
//!
//! It is drawn once at start, and only inside each sphere's square, so it is
//! quick. After that the desktop only copies the picture.

use crate::canvas::{mix, Canvas, Color};
use alloc::{vec, vec::Vec};

type Rgb = [i64; 3];

/// A sphere: its middle across and down the screen and its radius, in
/// thousandths of the screen's width, height and height, and its color.
struct Ball {
    x: i64,
    y: i64,
    r: i64,
    color: Rgb,
}

/// Back to front, so nearer spheres cover further ones.
const BALLS: [Ball; 4] = [
    Ball { x: 640, y: 200, r: 80, color: [70, 120, 245] },
    Ball { x: 170, y: 720, r: 60, color: [160, 105, 245] },
    Ball { x: 630, y: 750, r: 45, color: [230, 234, 245] },
    Ball { x: 420, y: 520, r: 240, color: [244, 123, 60] },
];
const TOP: Rgb = [22, 26, 46];
const BOTTOM: Rgb = [7, 8, 15];
const RIM: Rgb = [70, 210, 245];

fn pack(c: Rgb) -> Color {
    (c[0].clamp(0, 255) as u32) << 16 | (c[1].clamp(0, 255) as u32) << 8 | c[2].clamp(0, 255) as u32
}

/// The background for a screen of `w` by `h`. `core` is where the system core
/// sits, which gets a darker patch so that its numbers read well.
pub fn draw(w: i32, h: i32, core: Option<(i32, i32)>) -> Vec<Color> {
    let mut c = Canvas::new(w, h);
    for y in 0..h {
        let color = pack(core::array::from_fn(|i| TOP[i] + (BOTTOM[i] - TOP[i]) * y as i64 / h as i64));
        c.row_mut(y).fill(color);
    }
    // Soft colored light around each sphere, then the spheres.
    let (w64, h64) = (w as i64, h as i64);
    let place = |b: &Ball| ((b.x * w64 / 1000) as i32, (b.y * h64 / 1000) as i32, (b.r * h64 / 1000) as i32);
    for b in &BALLS {
        let (x, y, r) = place(b);
        glow(&mut c, x, y, r * 3, pack(b.color), 40);
        glow(&mut c, x + r / 4, y + r * 6 / 5, r * 6 / 5, 0x000000, 150); // its shadow, below and behind
    }
    for b in &BALLS {
        let (x, y, r) = place(b);
        ball(&mut c, x, y, r.max(2), b.color);
    }
    // Darker corners, and a darker patch behind the system core.
    shade(&mut c, w / 2, h / 2, w * 3 / 4, 150, true);
    if let Some((x, y)) = core {
        shade(&mut c, x, y + 60, 260, 110, false);
    }
    c.px
}

/// One glossy sphere: lit from the top left, with a sharp highlight and a cool
/// light on its lower right edge. Whole numbers only, in 1/256ths: a virtual
/// machine without a float unit would take seconds over floats.
fn ball(c: &mut Canvas, cx: i32, cy: i32, r: i32, color: Rgb) {
    const LIGHT: [i64; 3] = [-131, -167, 143]; // towards the light
    const HALF: [i64; 3] = [-74, -95, 226]; // halfway between it and the eye
    const BACK: [i64; 3] = [194, 167, 0]; // towards the cool rim light
    let r2 = 2 * r as i64; // in half pixels, to sample pixel middles
    for y in (cy - r - 1).max(0)..(cy + r + 2).min(c.h) {
        for x in (cx - r - 1).max(0)..(cx + r + 2).min(c.w) {
            let (dx, dy) = (2 * (x - cx) as i64 + 1, 2 * (y - cy) as i64 + 1);
            let d = ((dx * dx + dy * dy) * 64).isqrt(); // in 1/16ths of a pixel
            let cover = ((r as i64 * 16 - d + 8) * 16).clamp(0, 256);
            if cover == 0 {
                continue;
            }
            let (nx, ny) = ((dx * 256 / r2).clamp(-256, 256), (dy * 256 / r2).clamp(-256, 256));
            let n = [nx, ny, (65536 - nx * nx - ny * ny).max(0).isqrt()];
            let dot = |v: [i64; 3]| (n[0] * v[0] + n[1] * v[1] + n[2] * v[2]).max(0);
            let diffuse = dot(LIGHT) >> 8;
            let mut spec = dot(HALF);
            for _ in 0..6 {
                spec = spec * spec >> 16; // to the power 64
            }
            let edge = 256 - n[2];
            let rim = (edge * edge * edge >> 16) * (dot(BACK) >> 8) * 410 >> 16;
            let shaded: Rgb = core::array::from_fn(|i| (color[i] * (31 + 225 * diffuse / 256) >> 8) + (191 * spec >> 16) + (RIM[i] * rim >> 8));
            c.set(x, y, pack(shaded), cover as u32);
        }
    }
}

/// A soft round light, strongest in the middle.
fn glow(c: &mut Canvas, cx: i32, cy: i32, radius: i32, color: Color, strength: i64) {
    let r2 = (radius as i64 * radius as i64).max(1);
    for y in (cy - radius).max(0)..(cy + radius).min(c.h) {
        for x in (cx - radius).max(0)..(cx + radius).min(c.w) {
            let (dx, dy) = ((x - cx) as i64, (y - cy) as i64);
            let left = 256 - (dx * dx + dy * dy) * 256 / r2;
            if left > 0 {
                c.set(x, y, color, (left * left / 256 * strength / 256) as u32);
            }
        }
    }
}

/// Darken around (cx, cy): outside `radius` when `outside`, else inside it.
fn shade(c: &mut Canvas, cx: i32, cy: i32, radius: i32, strength: i64, outside: bool) {
    let r2 = (radius as i64 * radius as i64).max(1);
    for y in 0..c.h {
        for x in 0..c.w {
            let (dx, dy) = ((x - cx) as i64, (y - cy) as i64);
            let d = ((dx * dx + dy * dy) * 256 / r2).min(512);
            let k = if outside { (d - 200).clamp(0, 256) } else { (256 - d).max(0) };
            if k > 0 {
                c.set(x, y, 0x000000, (k * k / 256 * strength / 256) as u32);
            }
        }
    }
}

/// A blurred and darkened copy, for the glass of windows and panels.
pub fn frosted(px: &[Color], w: i32, h: i32) -> Vec<Color> {
    let (w, h) = (w as usize, h as usize);
    let mut channels: [Vec<u32>; 3] = core::array::from_fn(|i| px.iter().map(|p| p >> (16 - 8 * i) & 255).collect());
    let radius = 18;
    for ch in &mut channels {
        for _ in 0..2 {
            blur(ch, w, h, 1, w, radius);
            blur(ch, h, w, w, 1, radius);
        }
    }
    (0..w * h).map(|i| mix(channels[0][i] << 16 | channels[1][i] << 8 | channels[2][i], 0x07080F, 60)).collect()
}

/// Box blur along lines of `len` values `step` apart; `count` lines `next` apart.
fn blur(v: &mut [u32], len: usize, count: usize, step: usize, next: usize, radius: usize) {
    let mut line = vec![0u32; len];
    let size = 2 * radius as u32 + 1;
    for l in 0..count {
        let at = |i: usize| l * next + i * step;
        for (i, x) in line.iter_mut().enumerate() {
            *x = v[at(i)];
        }
        let get = |i: isize| line[i.clamp(0, len as isize - 1) as usize];
        let mut sum: u32 = (-(radius as isize)..=radius as isize).map(get).sum();
        for i in 0..len {
            v[at(i)] = sum / size;
            sum += get(i as isize + radius as isize + 1);
            sum -= get(i as isize - radius as isize);
        }
    }
}
