//! The desktop background: a few glossy spheres floating in soft light over a
//! dark gradient, shaded in 3D. Also the frosted copy that glass windows show
//! through.
//!
//! It is drawn once at start, and only inside each sphere's square, so it is
//! quick. After that the desktop keeps it at a sixteenth of its size.

use crate::canvas::{mix, Canvas, Color, Rect};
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

/// Pixels of the screen to one of a small picture, across and down.
const SCALE: usize = 4;
/// From one pixel to the next between two samples, in 256ths.
const STEP: u32 = 256 / SCALE as u32;
/// Side of the squares that are kept whole.
const TILE: usize = 32;
/// Most that a color may be off, of 255, before its square is kept whole.
const CLOSE: u32 = 3;

/// A picture as large as the screen, kept small. Soft parts are stretched from a
/// copy with a quarter of the width and height; squares with sharp edges are kept.
pub struct Backdrop {
    w: usize,
    small: Vec<Color>,
    sw: usize,
    sh: usize,
    /// Which square of `whole` each square of the screen has, or `SOFT`.
    tiles: Vec<u32>,
    whole: Vec<Color>,
}

const SOFT: u32 = u32::MAX;

/// Red, green and blue apart from each other, with room to calculate.
fn spread(c: Color) -> u64 {
    (c as u64 & 0xFF0000) << 16 | (c as u64 & 0xFF00) << 8 | c as u64 & 0xFF
}

/// Back from 256ths.
fn join(v: u64) -> Color {
    (v >> 24 & 0xFF0000 | v >> 16 & 0xFF00 | v >> 8 & 0xFF) as Color
}

/// The sample before pixel `x`, counted from one, and how far on `x` is, in 256ths.
fn sample(x: usize) -> (usize, u32) {
    ((2 * x + 5) / 8, ((2 * x + 5) % 8) as u32 * 32)
}

impl Backdrop {
    pub fn new(px: &[Color], w: usize, h: usize) -> Self {
        let mut b = Self::shrunk(px, w, h);
        let across = w.div_ceil(TILE);
        b.tiles = vec![SOFT; across * h.div_ceil(TILE)];
        let mut lines = vec![0; w * TILE];
        for top in (0..h).step_by(TILE) {
            let rows = TILE.min(h - top);
            for (k, line) in lines.chunks_exact_mut(w).enumerate().take(rows) {
                b.line(top + k, 0, line);
            }
            for left in (0..w).step_by(TILE) {
                let cols = TILE.min(w - left);
                let off = |a: Color, b: Color| (0..3).map(|i| (a >> (8 * i) & 255).abs_diff(b >> (8 * i) & 255)).max().unwrap_or(0);
                let real = |k: usize| &px[(top + k) * w + left..][..cols];
                if (0..rows).any(|k| real(k).iter().zip(&lines[k * w + left..]).any(|(a, b)| off(*a, *b) > CLOSE)) {
                    b.tiles[top / TILE * across + left / TILE] = (b.whole.len() / (TILE * TILE)) as u32;
                    let at = b.whole.len();
                    b.whole.resize(at + TILE * TILE, 0);
                    for k in 0..rows {
                        b.whole[at + k * TILE..][..cols].copy_from_slice(real(k));
                    }
                }
            }
        }
        b.whole.shrink_to_fit();
        b
    }

    /// Only the soft copy: each pixel the average of `SCALE` by `SCALE`.
    fn shrunk(px: &[Color], w: usize, h: usize) -> Self {
        let (sw, sh) = (w.div_ceil(SCALE), h.div_ceil(SCALE));
        let mut small = Vec::with_capacity(sw * sh);
        for y in 0..sh {
            for x in 0..sw {
                let mut sum = 0;
                for dy in 0..SCALE {
                    let row = (y * SCALE + dy).min(h - 1) * w;
                    for dx in 0..SCALE {
                        sum += spread(px[row + (x * SCALE + dx).min(w - 1)]);
                    }
                }
                small.push(join(sum * (256 / (SCALE * SCALE)) as u64));
            }
        }
        Backdrop { w, small, sw, sh, tiles: Vec::new(), whole: Vec::new() }
    }

    /// A blurred and darkened copy, for the glass of windows and panels.
    pub fn frosted(px: &[Color], w: usize, h: usize) -> Self {
        let mut b = Self::shrunk(px, w, h);
        let mut channels: [Vec<u32>; 3] = core::array::from_fn(|i| b.small.iter().map(|p| p >> (16 - 8 * i) & 255).collect());
        let radius = 18 / SCALE;
        for ch in &mut channels {
            for _ in 0..2 {
                blur(ch, b.sw, b.sh, 1, b.sw, radius);
                blur(ch, b.sh, b.sw, b.sw, 1, radius);
            }
        }
        b.small = (0..b.small.len()).map(|i| mix(channels[0][i] << 16 | channels[1][i] << 8 | channels[2][i], 0x07080F, 60)).collect();
        b
    }

    /// The samples needed for `len` pixels of line `y` from `x` on, each through `change`.
    pub fn samples(&self, y: usize, x: usize, len: usize, into: &mut Vec<Color>, change: impl Fn(Color) -> Color) {
        let (k, part) = sample(y);
        let row = |k: usize| &self.small[k.clamp(1, self.sh) * self.sw - self.sw..][..self.sw];
        let (above, below) = (row(k), row(k + 1));
        let at = |i: usize| change(mix(above[i], below[i], part));
        // The outer ones count twice, since the screen reaches half a sample further.
        let (first, last) = (sample(x).0, sample(x + len.max(1) - 1).0 + 1);
        into.clear();
        into.extend((first == 0).then(|| at(0)));
        let inside = first.max(1) - 1..last.min(self.sw);
        into.extend(above[inside.clone()].iter().zip(&below[inside]).map(|(&a, &b)| change(mix(a, b, part))));
        into.extend((last > self.sw).then(|| at(self.sw - 1)));
    }

    /// Stretch these samples over the pixels from `x` on.
    pub fn stretch(samples: &[Color], x: usize, out: &mut [Color]) {
        let one = |s: &[Color], part: u32| mix(s[0], s[1], part);
        let part = sample(x).1;
        // Up to where a pair of samples starts.
        let ahead = if part == STEP / 2 { 0 } else { (256 - part).div_ceil(STEP) as usize };
        let (start, rest) = out.split_at_mut(ahead.min(out.len()));
        for (i, p) in start.iter_mut().enumerate() {
            *p = one(samples, part + i as u32 * STEP);
        }
        let mut pairs = samples[(ahead > 0) as usize..].windows(2);
        let mut fours = rest.chunks_exact_mut(SCALE);
        for (four, s) in fours.by_ref().zip(pairs.by_ref()) {
            // Two pixels at a time, each in one half: red and blue together, green apart.
            let (rb, g) = (|c: Color| (c & 0xFF00FF) as u64, |c: Color| (c & 0x00FF00) as u64);
            let (rb, g) = ((rb(s[0]), rb(s[1])), (g(s[0]), g(s[1])));
            let both = |(a, b): (u64, u64), p: u64| (a * (256 - p) + b * p) | (a * (256 - p - STEP as u64) + b * (p + STEP as u64)) << 32;
            let pair = |p: u64| both(rb, p) >> 8 & 0x00FF_00FF_00FF_00FF | both(g, p) >> 8 & 0x0000_FF00_0000_FF00;
            let (x, y) = (pair(STEP as u64 / 2), pair(STEP as u64 * 5 / 2));
            four.copy_from_slice(&[x as u32, (x >> 32) as u32, y as u32, (y >> 32) as u32]);
        }
        let last = fours.into_remainder();
        if let (false, Some(s)) = (last.is_empty(), pairs.next()) {
            for (i, p) in last.iter_mut().enumerate() {
                *p = one(s, STEP / 2 + i as u32 * STEP);
            }
        }
    }

    /// Line `y` of the picture, from pixel `x` on.
    pub fn line(&self, y: usize, x: usize, out: &mut [Color]) {
        let mut samples = Vec::new();
        let (row, end) = (y / TILE * self.w.div_ceil(TILE), x + out.len());
        let tile = |t: usize| self.tiles.get(row + t).copied().unwrap_or(SOFT);
        let mut from = x;
        while from < end {
            let t = from / TILE;
            let n = tile(t);
            let mut to = end.min((t + 1) * TILE);
            if n == SOFT {
                while to < end && tile(to / TILE) == SOFT {
                    to = end.min(to + TILE);
                }
                self.samples(y, from, to - from, &mut samples, |c| c);
                Self::stretch(&samples, from, &mut out[from - x..to - x]);
            } else {
                let square = &self.whole[n as usize * TILE * TILE + y % TILE * TILE..][..TILE];
                out[from - x..to - x].copy_from_slice(&square[from - t * TILE..to - t * TILE]);
            }
            from = to;
        }
    }

    pub fn copy(&self, c: &mut Canvas, area: Rect) {
        for y in area.y..area.bottom() {
            self.line(y as usize, area.x as usize, &mut c.row_mut(y)[area.x as usize..area.right() as usize]);
        }
    }

    pub fn bytes(&self) -> usize {
        4 * (self.small.len() + self.whole.len() + self.tiles.len())
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_copy_looks_the_same() {
        for (w, h) in [(1920, 1080), (1283, 801), (640, 480)] {
            let px = draw(w, h, Some((w * 3 / 4, h / 2)));
            let (w, h) = (w as usize, h as usize);
            let b = Backdrop::new(&px, w, h);
            assert!(b.bytes() < px.len() * 3 / 2, "{} of {} bytes at {w}x{h}", b.bytes(), 4 * px.len());
            let mut line = vec![0; w];
            for y in 0..h {
                b.line(y, 0, &mut line);
                for (x, (a, b)) in line.iter().zip(&px[y * w..]).enumerate() {
                    for i in 0..3 {
                        assert!((a >> (8 * i) & 255).abs_diff(b >> (8 * i) & 255) <= CLOSE, "at {x}, {y}: {a:06x} {b:06x}");
                    }
                }
                // Any part of it is the same as the whole.
                let (from, to) = (y * 7 % w, w - y % 50);
                if from < to {
                    let mut part = vec![0; to - from];
                    b.line(y, from, &mut part);
                    assert_eq!(part, line[from..to]);
                }
            }
        }
    }
}
