//! The desktop background: a great library in perspective. Shelves of leather
//! books run away on both sides to a tall window of light, a lamp glows on every
//! pillar, a carpet runs down the middle, and above it floats an open book with
//! light rising from its pages. Also the frosted copy that glass windows show
//! through.
//!
//! Each pixel follows a ray into the room, with whole numbers only, once at
//! start. After that the desktop only copies the picture, so it costs nothing.

use crate::canvas::{mix, Canvas, Color};
use alloc::{vec, vec::Vec};

type Rgb = [i32; 3];

/// One unit of the room, in fixed point. The hall is two units wide.
const U: i64 = 1024;
const WALL: i64 = U;
/// The eye is this far above the floor and below the ceiling.
const FLOOR: i64 = 600;
const CEILING: i64 = 1300;
/// The end wall, with its window.
const FAR: i64 = 40 * U;
/// Pillars along the shelves, and on each a lamp.
const BAY: i64 = 2600;
const PILLAR: i64 = 140;
const LAMP: i64 = 560;
/// Cupboards below the shelves, the shelves, and the cornice above them.
const BASE: i64 = -300;
const SHELF: i64 = 330;
const BOARD: i64 = 30;
const BOOK: i64 = 70;
const CORNICE: i64 = 1000;
const CARPET: i64 = 330;
/// The window at the end: half its width, and where its arch starts.
const WINDOW: i64 = 560;
const ARCH: i64 = 500;
const FOG: Rgb = [14, 18, 28];
const LIGHT: Rgb = [196, 232, 255];
const WARM: Rgb = [255, 176, 92];
const GOLD: Rgb = [176, 134, 60];
const LEATHER: [Rgb; 8] =
    [[118, 28, 24], [34, 70, 48], [30, 44, 86], [92, 58, 30], [130, 92, 34], [70, 24, 52], [24, 74, 80], [60, 60, 66]];

fn hash(a: i64, b: i64, c: i64) -> u32 {
    let mut x = (a as u32).wrapping_mul(0x9E37_79B1) ^ (b as u32).wrapping_mul(0x85EB_CA77) ^ (c as u32).wrapping_mul(0xC2B2_AE3D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^ x >> 12
}

/// `c` times `k` / 256.
fn scale(c: Rgb, k: i32) -> Rgb {
    c.map(|v| v * k >> 8)
}

fn pack(c: Rgb) -> Color {
    (c[0].clamp(0, 255) as u32) << 16 | (c[1].clamp(0, 255) as u32) << 8 | c[2].clamp(0, 255) as u32
}

/// Light from the nearest lamp, 0 to 256, at `z` along the hall and `off` away
/// from the lamp across or up.
fn lamp_light(z: i64, off: i64) -> i32 {
    let k = (z + BAY / 2).div_euclid(BAY);
    let dz = z - (k * BAY + PILLAR / 2);
    let r2 = 800 * 800;
    (256 * r2 / (r2 + dz * dz + off * off)) as i32
}

/// A point on a wall of shelves: `z` along the hall, `y` up from the eye.
fn shelves(z: i64, y: i64, side: i64) -> Rgb {
    let bay = z.rem_euclid(BAY);
    let lit = 70 + lamp_light(z, y - LAMP) * 230 / 256;
    let c = if bay < PILLAR {
        // A round pillar: lighter in the middle.
        let m = (bay - PILLAR / 2).abs() * 256 / (PILLAR / 2);
        scale([88, 54, 30], 140 + (256 - m * m / 256) as i32 * 116 / 256)
    } else if y < BASE {
        let panel = (bay - PILLAR).rem_euclid(620);
        if panel < 24 || y > BASE - 30 || y < -FLOOR + 40 { [44, 26, 15] } else { [66, 40, 23] }
    } else if y > CORNICE {
        if y < CORNICE + 26 { GOLD } else { [36, 24, 17] }
    } else {
        let (row, v) = ((y - BASE) / SHELF, (y - BASE) % SHELF);
        if v < BOARD {
            if v > BOARD - 8 { [120, 78, 44] } else { [80, 50, 28] }
        } else {
            book_spine(z - PILLAR, row, v - BOARD, side)
        }
    };
    scale(c, lit)
}

/// The spine of a book on a shelf, `t` up from the board.
fn book_spine(along: i64, row: i64, t: i64, side: i64) -> Rgb {
    let id = hash(along.div_euclid(BOOK), row, side);
    let height = (SHELF - BOARD) * (62 + (id % 32) as i64) / 100;
    let x = along.rem_euclid(BOOK);
    if t > height || x < 5 {
        return [16, 11, 8]; // the back of the shelf, between and above books
    }
    // Gold bands near the top and the bottom of most spines.
    if id % 3 != 0 && ((28..40).contains(&(height - t)) || (26..34).contains(&t)) {
        return GOLD;
    }
    // Round spines: lighter in the middle.
    let m = (x - BOOK / 2).abs() * 256 / (BOOK / 2);
    let c = scale(LEATHER[(id >> 8) as usize % LEATHER.len()], 200 + ((id >> 12) % 90) as i32);
    scale(c, 290 - (m * m / 256) as i32 * 120 / 256)
}

/// A point on the floor: `x` across from the middle, `z` along the hall.
fn floor(x: i64, z: i64) -> Rgb {
    let across = x.abs();
    let lit = 60 + lamp_light(z, across - WALL + 100) * 170 / 256;
    let c = if across < CARPET {
        if (CARPET - 42..CARPET - 24).contains(&across) {
            GOLD
        } else if (across + (z.rem_euclid(700) - 350).abs()).rem_euclid(350) < 20 {
            [150, 40, 32]
        } else {
            [112, 22, 20]
        }
    } else {
        // Planks along the hall, their ends staggered.
        let at = x + 16 * U;
        let plank = at.div_euclid(180);
        let joint = (z + (hash(plank, 0, 7) % 1500) as i64).rem_euclid(1500) < 14;
        if at.rem_euclid(180) < 8 || joint {
            [26, 16, 10]
        } else {
            scale([70, 44, 26], 200 + (hash(plank, 1, 9) % 60) as i32)
        }
    };
    scale(c, lit)
}

fn ceiling(x: i64, z: i64) -> Rgb {
    let beam = z.rem_euclid(BAY) < 160 || (x.abs() - WALL / 2).abs() < 40;
    let lit = 60 + lamp_light(z, CEILING - LAMP) * 140 / 256;
    scale(if beam { [58, 38, 26] } else { [28, 20, 17] }, lit)
}

/// The end wall, and whether the point is in its window of light.
fn end_wall(x: i64, y: i64) -> (Rgb, bool) {
    let across = x.abs();
    let dy = (y - ARCH).max(0);
    let inside = across < WINDOW && y > -FLOOR + 80 && across * across + dy * dy < WINDOW * WINDOW;
    if !inside {
        return ([34, 30, 36], false);
    }
    // Stone bars across the glass, as in a tall church window.
    if across.rem_euclid(280) < 22 || (180..210).contains(&y) {
        return ([60, 70, 84], true);
    }
    let bright = 256 - (y + FLOOR) * 60 / (ARCH + WINDOW + FLOOR);
    (scale(LIGHT, bright as i32), true)
}

/// The background for a screen of `w` by `h`. `core` is where the system core
/// sits, which gets a darker patch so that its numbers read well.
pub fn draw(w: i32, h: i32, core: Option<(i32, i32)>) -> Vec<Color> {
    let mut c = Canvas::new(w, h);
    let (vx, vy, f) = (w as i64 / 2, h as i64 * 44 / 100, (w as i64 * 55 / 100).max(1));
    for y in 0..h {
        let py = vy - y as i64;
        let row = c.row_mut(y);
        for (x, p) in row.iter_mut().enumerate() {
            let px = x as i64 - vx;
            // How far along the hall the ray meets each surface: the nearest wins.
            let wall_z = if px != 0 { WALL * f / px.abs() } else { i64::MAX };
            let floor_z = if py < 0 { FLOOR * f / -py } else { i64::MAX };
            let ceiling_z = if py > 0 { CEILING * f / py } else { i64::MAX };
            let z = wall_z.min(floor_z).min(ceiling_z).min(FAR);
            let color = if z == FAR {
                let (color, window) = end_wall(px * FAR / f, py * FAR / f);
                if window {
                    *p = pack(color);
                    continue;
                }
                color
            } else if z == wall_z {
                shelves(z, py * z / f, px.signum())
            } else if z == floor_z {
                floor(px * z / f, z)
            } else {
                ceiling(px * z / f, z)
            };
            // Further away is hazier.
            let k = (z * 256 / FAR) as i32;
            let haze = (256 - (256 - k) * (256 - k) / 256) * 230 / 256;
            *p = pack(core::array::from_fn(|i| color[i] + (FOG[i] - color[i]) * haze / 256));
        }
    }
    let window_y = (vy - 200 * f / FAR) as i32;
    glow(&mut c, w / 2, window_y, h * 45 / 100, pack(LIGHT), 110);
    reflection(&mut c, vx as i32, vy as i32);
    lamps(&mut c, vx, vy, f);
    dust(&mut c, w / 2, window_y, h);
    let page_w = (w / 10).max(40);
    book(&mut c, w / 2, h * 64 / 100, page_w, page_w * 70 / 100);
    // Darker corners, and a darker patch behind the system core.
    shade(&mut c, w / 2, h / 2, w * 3 / 4, 150, true);
    if let Some((x, y)) = core {
        shade(&mut c, x, y + 60, 260, 130, false);
    }
    c.px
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

/// The window's light on the polished floor: a streak that widens towards the eye.
fn reflection(c: &mut Canvas, vx: i32, vy: i32) {
    let depth = (c.h - vy).max(1);
    for y in vy + 1..c.h {
        let t = y - vy;
        let half = 10 + t / 3;
        let fade = (256 - t * 256 / depth) as i64;
        for x in (vx - half).max(0)..(vx + half).min(c.w) {
            let k = (256 - ((x - vx).abs() * 256 / half)) as i64;
            c.set(x, y, pack(LIGHT), (k * k / 256 * fade / 256 * 60 / 256) as u32);
        }
    }
}

/// A warm lamp on every pillar, on both sides, smaller and hazier far away.
fn lamps(c: &mut Canvas, vx: i64, vy: i64, f: i64) {
    let mut k = 1;
    loop {
        let z = k * BAY + PILLAR / 2;
        if z >= FAR {
            break;
        }
        for side in [-1, 1] {
            let x = (vx + side * (WALL - 60) * f / z) as i32;
            let y = (vy - LAMP * f / z) as i32;
            let r = ((90 * f / z) as i32).max(2);
            let fade = 256 - z * 180 / FAR;
            glow(c, x, y, r * 3, pack(WARM), 200 * fade / 256);
            glow(c, x, y, (r / 3).max(1), 0xFFF0D8, 240 * fade / 256);
        }
        k += 1;
    }
}

/// Specks of dust in the light from the window.
fn dust(c: &mut Canvas, cx: i32, cy: i32, h: i32) {
    for i in 0..(c.w * c.h / 2400) as i64 {
        let r = hash(i, 3, 11);
        let spread = (r % 1000) as i32 * h / 1000;
        let x = cx + ((r >> 10) % 2001) as i32 * spread / 1000 - spread;
        let y = cy + ((r >> 21) % 1001) as i32 * h / 2000 - h / 8;
        c.set(x, y, pack(LIGHT), 40 + r % 140);
    }
}

/// An open book floating above the carpet at (cx, cy), with pages `w` wide and
/// `h` deep, and light rising from it.
fn book(c: &mut Canvas, cx: i32, cy: i32, w: i32, h: i32) {
    // Its shadow on the carpet, and the light it gives.
    for y in cy + h / 2..cy + h * 3 / 2 {
        for x in cx - w * 3 / 2..cx + w * 3 / 2 {
            let dx = (x - cx) as i64 * 256 / (w as i64 * 3 / 2);
            let dy = (y - cy - h) as i64 * 256 / (h as i64 / 2);
            let k = 256 - (dx * dx + dy * dy) / 256;
            if k > 0 {
                c.set(x, y, 0x000000, (k * 140 / 256) as u32);
            }
        }
    }
    glow(c, cx, cy - h / 2, w * 2, pack(LIGHT), 90);
    // A column of light rising from the pages.
    for y in (cy - h * 3).max(0)..cy {
        let up = (cy - y) as i64 * 256 / (h as i64 * 3);
        let half = w * 3 / 4 - (w / 2) * up as i32 / 256;
        for x in cx - half..cx + half {
            let k = 256 - ((x - cx).abs() * 256 / half.max(1)) as i64;
            c.set(x, y, pack(LIGHT), (k * k / 256 * (256 - up) / 256 * 50 / 256) as u32);
        }
    }
    // How far each column of a page rises: most in the middle of the page.
    let columns = 2 * w as usize;
    let lift: Vec<i32> =
        (0..=columns).map(|i| (libm::sinf(i as f32 / columns as f32 * core::f32::consts::PI) * h as f32 * 0.22) as i32).collect();
    // The cover, two layers of pages under the top one, then the top pages.
    for (reach, deep, rise, down, layer) in [(1060, 40, 2, 6, 0), (1020, 10, 1, 5, 1), (1020, 10, 1, 3, 1), (1000, 0, 1, 0, 2)] {
        for side in [-1, 1] {
            page(c, (cx, cy + down), (w, h), side, (reach, deep, rise), &lift, layer);
        }
    }
    // A ring of light on the right page, like a seal.
    let (sx, sy, r) = (cx + w / 2, cy - h * 22 / 100, (h / 7).max(3));
    c.ring(sx, sy, r, r + 2, 0, 3600, (0x38D6F5, 0x38D6F5), 220);
    c.ring(sx, sy, 0, r + 8, 0, 3600, (0x38D6F5, 0x38D6F5), 40);
    // Light rising from the pages.
    for i in 0..(w * 6) as i64 {
        let r = hash(i, 5, 17);
        let t = (r % 1024) as i32;
        let y = cy - h / 4 - t * h * 5 / 2 / 1024;
        let spread = w * (300 + t * 3 / 2) / 1024;
        let x = cx + ((r >> 10) % 2001) as i32 * spread / 1000 - spread;
        let color = if r >> 31 == 0 { 0x8EE8FF } else { 0xFFD58A };
        let a = (230 * (1024 - t) / 1024) as u32;
        c.set(x, y, color, a);
        if r % 7 == 0 {
            for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                c.set(x + dx, y + dy, color, a / 3);
            }
        }
    }
}

/// One side of the book. `reach` and `deep` say how far past the page it goes,
/// in 1/1000ths, and the lift is divided by `rise`; `layer` is 0 for the cover,
/// 1 for pages below, 2 for the top page.
fn page(c: &mut Canvas, (cx, cy): (i32, i32), (w, h): (i32, i32), side: i32, (reach, deep, rise): (i32, i32, i32), lift: &[i32], layer: u8) {
    let columns = (lift.len() - 1) as i32;
    let rows = 2 * h;
    for iu in 0..=columns * reach / 1000 {
        let u = iu * 1000 / columns; // 0 at the spine, 1000 at the edge
        let up = lift[iu.min(columns) as usize] / rise;
        for iv in -rows * deep / 1000..=rows + rows * deep / 1000 {
            let v = iv * 1000 / rows; // 0 at the far edge, 1000 at the near one
            // The far edge looks narrower than the near one.
            let width = w * (860 + 140 * v.clamp(0, 1000) / 1000) / 1000;
            let x = cx + side * u * width / 1000;
            let y = cy - h / 2 + v * h / 1000 - up;
            let color = match layer {
                0 if u > 1000 || !(0..=1000).contains(&v) => pack(GOLD),
                0 => 0x4A1410,
                1 => 0xB8AA8A,
                _ => paper(u, v, side),
            };
            if x >= 0 && y >= 0 && x < c.w && y < c.h {
                c.px[(y * c.w + x) as usize] = color;
            }
        }
    }
}

/// The color of a page at (u, v): paper, darker near the spine, with lines of text.
fn paper(u: i32, v: i32, side: i32) -> Color {
    let mut color = scale([238, 228, 204], 170 + u.min(250) * 86 / 250);
    let line = v * 16 / 1000;
    let in_line = v * 16 % 1000 < 280;
    let word = hash(side as i64, line as i64, (u * 14 / 1000) as i64) % 5 != 0;
    // Text, with room on the right page for the seal.
    if (2..15).contains(&line) && in_line && (100..900).contains(&u) && word && !(side > 0 && (3..9).contains(&line)) {
        color = scale(color, 150);
    }
    // The book's light tints the middle of the pages.
    let k = (256 - (u - 500).abs() * 256 / 500).max(0) * 40 / 256;
    pack(core::array::from_fn(|i| color[i] + (LIGHT[i] - color[i]) * k / 256))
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
