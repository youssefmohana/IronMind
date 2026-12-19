//! The desktop background: deep space with nebulas, a planet rising at the bottom
//! with a glowing atmosphere, a moon and stars. Also the frosted copy that glass
//! windows show through.

use crate::canvas::{mix, Canvas, Color};
use alloc::{vec, vec::Vec};

/// The sky is computed for every 8th pixel and blended in between.
const STEP: usize = 8;
const TOP: [i32; 3] = [2, 3, 10];
const BOTTOM: [i32; 3] = [9, 6, 24];
/// Nebulas: center and size in percent of the screen, waves, color.
const LIGHTS: [(i32, i32, i32, i32, f32, [i32; 3]); 6] = [
    (8, 18, 42, 24, 1.4, [16, 110, 160]),
    (42, 30, 46, 18, 1.0, [58, 30, 130]),
    (88, 20, 36, 24, 1.7, [130, 26, 100]),
    (74, 62, 46, 18, 1.2, [190, 70, 24]),
    (16, 70, 40, 20, 0.9, [18, 80, 140]),
    (50, 96, 70, 22, 0.8, [40, 18, 90]),
];

/// Color in 1/256ths of a level, red first.
fn sky(x: i32, y: i32, w: i32, h: i32, waves: &[i32; LIGHTS.len()]) -> [i32; 3] {
    let mut c = [0; 3];
    for i in 0..3 {
        c[i] = (TOP[i] * (h - y) + BOTTOM[i] * y) * 256 / h;
    }
    for ((cx, cy, rx, ry, _, color), wave) in LIGHTS.into_iter().zip(waves) {
        // Distances where 1024 is the edge of the light.
        let dx = (x * 100 - cx * w) as i64 * 1024 / (rx * w) as i64;
        let dy = (y * 100 - cy * h - wave) as i64 * 1024 / (ry * h) as i64;
        let left = 1024 - ((dx * dx + dy * dy) >> 10);
        if left > 0 {
            let glow = (left * left >> 10) as i32;
            for i in 0..3 {
                c[i] += color[i] * glow * 150 / 1024;
            }
        }
    }
    c
}

/// Where the planet is: center and radius.
fn planet(w: i32, h: i32) -> (i32, i32, i32) {
    (w * 58 / 100, h + h * 52 / 100, h * 86 / 100)
}

const RIM_LEFT: Color = 0x38D6FF;
const RIM_RIGHT: Color = 0xFF7A2E;

pub fn draw(w: i32, h: i32) -> Vec<Color> {
    let mut canvas = Canvas::new(w, h);
    let cols = w as usize / STEP + 2;
    // Computed once, because the kernel has no hardware floating point.
    let waves: Vec<[i32; LIGHTS.len()]> = (0..cols)
        .map(|col| {
            let angle = (col * STEP) as f32 / w as f32 * core::f32::consts::TAU;
            LIGHTS.map(|(cx, _, _, _, waves, _)| {
                let wave = libm::sinf(angle * waves + cx as f32) * 3.5 + libm::sinf(angle * waves * 2.7) * 1.5;
                (wave * h as f32) as i32
            })
        })
        .collect();
    let line = |row: usize| -> Vec<[i32; 3]> {
        (0..cols).map(|col| sky((col * STEP) as i32, (row * STEP) as i32, w, h, &waves[col])).collect()
    };
    // A pattern of small steps hides the edges between neighbouring levels.
    const DITHER: [i32; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
    let (mut above, mut below) = (vec![[0; 3]; cols], line(0));
    for y in 0..h as usize {
        let fy = (y % STEP) as i32;
        if fy == 0 {
            above = core::mem::replace(&mut below, line(y / STEP + 1));
        }
        let row = canvas.row_mut(y as i32);
        for (x, p) in row.iter_mut().enumerate() {
            let (col, fx) = (x / STEP, (x % STEP) as i32);
            let step = DITHER[(y % 4) * 4 + x % 4] * 16;
            let level = |i: usize| {
                let a = above[col][i] * (8 - fx) + above[col + 1][i] * fx;
                let b = below[col][i] * (8 - fx) + below[col + 1][i] * fx;
                (((a * (8 - fy) + b * fy) / 64 + step) >> 8).min(255) as u32
            };
            *p = level(0) << 16 | level(1) << 8 | level(2);
        }
    }

    let mut seed = 0x9E37_79B9u32;
    let mut random = |below: i32| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed >> 8) as i32 % below.max(1)
    };
    let tints = [0xE8F0FF, 0xBFEFFF, 0xFFE2C8, 0xD8D0FF];
    for i in 0..w * h / 3500 {
        let (x, y) = (random(w), random(h * 6 / 7));
        let light = 30 + random(160) as u32;
        let tint = tints[random(4) as usize];
        canvas.set(x, y, tint, light);
        if i % 11 == 0 {
            for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                canvas.set(x + dx, y + dy, tint, light / 3);
            }
            canvas.set(x, y, 0xFFFFFF, 230);
        }
        if i % 97 == 0 {
            // A bright star with rays.
            for k in 2..7 {
                let a = 150 - k as u32 * 22;
                for (dx, dy) in [(k, 0), (-k, 0), (0, k), (0, -k)] {
                    canvas.set(x + dx, y + dy, tint, a);
                }
            }
        }
    }

    moon(&mut canvas, w * 12 / 100, h * 20 / 100, (h / 30).max(8));
    horizon(&mut canvas);
    canvas.px
}

/// A small moon, lit from the bottom right by the planet's sun.
fn moon(c: &mut Canvas, cx: i32, cy: i32, r: i32) {
    let reach = r + r;
    for y in cy - reach..cy + reach {
        for x in cx - reach..cx + reach {
            let (dx, dy) = (x - cx, y - cy);
            let d = (((dx * dx + dy * dy) as i64) << 8).isqrt() as i32; // sixteenths
            if d < r * 16 + 8 {
                let cover = (r * 16 + 8 - d).clamp(0, 16) as u32 * 16;
                // Lit where it faces the light.
                let light = ((dx + dy) * 256 / (2 * r) + 128).clamp(0, 256) as u32;
                let surface = mix(0x1A2033, 0xC9D6EE, light);
                c.set(x, y, surface, cover);
            } else {
                let left = reach * 16 - d;
                if left > 0 {
                    c.set(x, y, 0x7FB8FF, (left * left / (r * r * 4)).min(60) as u32);
                }
            }
        }
    }
}

/// The planet rising at the bottom, with a thin bright rim and a wide glow.
fn horizon(c: &mut Canvas) {
    let (w, h) = (c.w, c.h);
    let (cx, cy, r) = planet(w, h);
    let glow = h / 6;
    let top = (cy - r - glow).max(0);
    for y in top..h {
        for x in 0..w {
            let (dx, dy) = ((x - cx) as i64, (y - cy) as i64);
            let d = ((dx * dx + dy * dy) << 8).isqrt() as i32; // sixteenths
            let edge = r * 16 - d;
            // Rim color by where along the arc: cyan on the left, orange on the right.
            let along = ((x - (cx - r)) * 256 / (2 * r)).clamp(0, 256) as u32;
            let rim = mix(RIM_LEFT, RIM_RIGHT, along);
            // How much the light shines here: most at the top of the arc.
            let facing = ((cy - y) * 256 / r).clamp(0, 256) as u32;
            if edge > 0 {
                // The planet: dark, a little lighter towards the rim.
                let depth = edge / 16;
                let mut color = mix(0x03040A, 0x0B1020, (256 - (depth * 256 / (r / 2)).min(256)) as u32);
                if depth < 40 {
                    let k = (40 - depth) as u32;
                    color = mix(color, rim, k * k * facing / 1600 * 120 / 256);
                }
                // Faint rings, as on a map of heights.
                if depth > 6 && depth % 28 == 0 {
                    color = mix(color, rim, 14 * facing / 256);
                }
                let cover = edge.min(16) as u32 * 16;
                c.set(x, y, color, cover);
                if edge < 40 {
                    c.set(x, y, mix(rim, 0xFFFFFF, 90), (40 - edge) as u32 * facing / 48);
                }
            } else {
                let out = -edge / 16;
                if out < glow {
                    let k = (glow - out) as u32 * 256 / glow as u32;
                    c.set(x, y, rim, (k * k >> 8) * facing / 256 * 150 / 256);
                    if out < 3 {
                        c.set(x, y, mix(rim, 0xFFFFFF, 120), (3 - out) as u32 * facing / 4);
                    }
                }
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
