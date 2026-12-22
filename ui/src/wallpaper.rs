//! The desktop background: a dark holographic workshop. A cyan light behind the
//! system core, warm iron glows low at the edges, a faint grid of hexagons that
//! grows brighter near the core, a grid floor running to a glowing horizon, and
//! scan lines. Also the frosted copy that glass windows show through.
//!
//! Drawn once, with whole numbers only, so it costs nothing while the desktop runs.

use crate::canvas::{mix, Canvas, Color};
use alloc::{vec, vec::Vec};

/// The sky is computed for every 8th pixel and blended in between.
const STEP: usize = 8;
const TOP: [i32; 3] = [2, 5, 11];
const BOTTOM: [i32; 3] = [3, 6, 12];
/// Lights: center and size in percent of the screen, color. The first follows the core.
const LIGHTS: [(i32, i32, i32, i32, [i32; 3]); 5] = [
    (84, 38, 30, 44, [16, 110, 150]),
    (20, 18, 44, 30, [8, 44, 92]),
    (4, 104, 40, 36, [150, 30, 16]),
    (50, 72, 64, 9, [16, 84, 120]),
    (98, 104, 34, 30, [150, 88, 18]),
];
/// The holographic cyan, and the warm iron color at the edges of the floor.
const HOLO: Color = 0x38D6F5;
const IRON: Color = 0xFF8A3D;
/// Hexagons with flat tops: a step across, a step down, and the distance from
/// the middle to an edge, in pixels.
const HEX_ACROSS: i32 = 36;
const HEX_DOWN: i32 = 42;
const HEX_EDGE: i32 = 21;

/// Color in 1/256ths of a level, red first.
fn sky(x: i32, y: i32, w: i32, h: i32, core: (i32, i32)) -> [i32; 3] {
    let mut c = [0; 3];
    for i in 0..3 {
        c[i] = (TOP[i] * (h - y) + BOTTOM[i] * y) * 256 / h;
    }
    for (k, (cx, cy, rx, ry, color)) in LIGHTS.into_iter().enumerate() {
        let (cx, cy) = if k == 0 { core } else { (cx * w / 100, cy * h / 100) };
        // Distances where 1024 is the edge of the light.
        let dx = (x - cx) as i64 * 1024 / (rx * w / 100) as i64;
        let dy = (y - cy) as i64 * 1024 / (ry * h / 100) as i64;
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

/// Where the floor meets the sky.
fn horizon(h: i32) -> i32 {
    h * 70 / 100
}

/// The background for a screen of `w` by `h`, with the system core centered at `core`.
pub fn draw(w: i32, h: i32, core: Option<(i32, i32)>) -> Vec<Color> {
    let core = core.unwrap_or((w * 84 / 100, h * 38 / 100));
    let mut canvas = Canvas::new(w, h);
    let cols = w as usize / STEP + 2;
    let line = |row: usize| -> Vec<[i32; 3]> { (0..cols).map(|col| sky((col * STEP) as i32, (row * STEP) as i32, w, h, core)).collect() };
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
    hexagons(&mut canvas, core);
    floor(&mut canvas);
    // Scan lines, as on a projected display.
    for y in (0..h).step_by(3) {
        for p in canvas.row_mut(y) {
            *p = mix(*p, 0x000000, 26);
        }
    }
    canvas.px
}

/// Distance from (dx, dy), in sixteenths of a pixel, to the middle of a hexagon,
/// measured so that its edge is HEX_EDGE * 16 all round.
fn hex_norm(dx: i32, dy: i32) -> i32 {
    let (dx, dy) = (dx.abs(), dy.abs());
    // 222/256 is about the sine of 60 degrees.
    dy.max((dx * 222 + dy * 128) >> 8)
}

/// How far (x, y) is from the nearest edge of a hexagon, in sixteenths of a pixel.
fn hex_edge(x: i32, y: i32) -> i32 {
    let (px, py) = (x * 16 + 8, y * 16 + 8);
    let col = x.div_euclid(HEX_ACROSS);
    let mut nearest = i32::MAX;
    for c in [col, col + 1] {
        let shift = if c.rem_euclid(2) == 1 { HEX_EDGE } else { 0 };
        let row = (y - shift + HEX_DOWN / 2).div_euclid(HEX_DOWN);
        for r in [row - 1, row, row + 1] {
            let (cx, cy) = (c * HEX_ACROSS * 16, (r * HEX_DOWN + shift) * 16);
            nearest = nearest.min(hex_norm(px - cx, py - cy));
        }
    }
    HEX_EDGE * 16 - nearest
}

/// Thin cyan hexagons over the sky, bright near the core and faint far from it.
fn hexagons(c: &mut Canvas, core: (i32, i32)) {
    let (w, top) = (c.w, horizon(c.h));
    let reach = (w * 45 / 100) as i64;
    for y in 0..top {
        // Fade out towards the horizon, where the floor takes over.
        let fade = ((top - y) * 256 / (top / 5).max(1)).min(256) as u32;
        for x in 0..w {
            let edge = hex_edge(x, y);
            if edge >= 24 {
                continue;
            }
            let (dx, dy) = ((x - core.0) as i64, (y - core.1) as i64);
            let near = (256 - (dx * dx + dy * dy) * 256 / (reach * reach)).max(0) as u32;
            let strength = (12 + near * 70 / 256) * fade / 256;
            c.set(x, y, HOLO, strength * (24 - edge) as u32 / 24);
        }
    }
}

/// A grid on the floor, running away to the horizon: cyan in the middle and iron
/// at the sides, with a bright line where it meets the sky.
fn floor(c: &mut Canvas) {
    let (w, h) = (c.w, c.h);
    let top = horizon(h);
    let depth = (h - top).max(1);
    let middle = w / 2;
    // How tall a row of the grid is near the bottom, and how wide a column.
    let near = (depth * depth / 40).max(1) as i64;
    let across = 6i64;
    for y in top + 1..h {
        let t = (y - top) as i64;
        // Fade in from the horizon, where the lines would crowd together.
        let fade = (t * t * 256 / (depth as i64 * depth as i64)).min(256) as u32;
        // Rows: the position along the floor in 256ths of a row, and how much it
        // changes from one pixel row to the next.
        let along = near * 256 / t;
        let per_row = (near * 256 / (t * t)).max(1);
        let row_off = (along % 256).min(256 - along % 256);
        let row_cover = (256 - row_off * 256 / per_row).max(0) as u32;
        let per_px = (256 * across / t).max(1);
        for x in 0..w {
            let side = (x - middle) as i64;
            let v = (side * 256 * across / t).rem_euclid(256);
            let col_cover = (256 - v.min(256 - v) * 256 / per_px).max(0) as u32;
            let cover = row_cover.max(col_cover).min(256);
            if cover == 0 {
                continue;
            }
            let color = mix(HOLO, IRON, (side.unsigned_abs() * 256 / middle as u64).min(256) as u32);
            c.set(x, y, color, cover * fade / 256 * 110 / 256);
        }
    }
    // The horizon: a bright line that fades towards the sides, over a soft glow.
    for x in 0..w {
        let side = (x - middle).unsigned_abs();
        let k = 256u32.saturating_sub(side * 256 / middle as u32);
        let k = k * k / 256;
        for (dy, a) in [(-3, 20), (-2, 40), (-1, 90), (0, 220), (1, 90), (2, 40), (3, 20)] {
            c.set(x, top + dy, mix(HOLO, 0xFFFFFF, 60), a * k / 256);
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
