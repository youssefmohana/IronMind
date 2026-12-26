//! Software drawing into a pixel buffer. Integer math only.

use crate::wallpaper::Backdrop;
use alloc::{string::String, vec, vec::Vec};

/// 0x00RRGGBB
pub type Color = u32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Rect { x, y, w, h }
    }
    pub fn right(&self) -> i32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.right() && y < self.bottom()
    }
    pub fn inset(&self, d: i32) -> Rect {
        Rect::new(self.x + d, self.y + d, (self.w - 2 * d).max(0), (self.h - 2 * d).max(0))
    }
    pub fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }
    /// The smallest rectangle around both.
    pub fn around(&self, o: Rect) -> Rect {
        if self.is_empty() || o.is_empty() {
            return if self.is_empty() { o } else { *self };
        }
        let (x, y) = (self.x.min(o.x), self.y.min(o.y));
        Rect::new(x, y, self.right().max(o.right()) - x, self.bottom().max(o.bottom()) - y)
    }
    /// What `o` leaves of this, as up to four rectangles.
    pub fn without(&self, o: Rect) -> [Rect; 4] {
        let o = self.intersect(o);
        if o.is_empty() {
            return [*self, Rect::default(), Rect::default(), Rect::default()];
        }
        [
            Rect::new(self.x, self.y, self.w, o.y - self.y),
            Rect::new(self.x, o.bottom(), self.w, self.bottom() - o.bottom()),
            Rect::new(self.x, o.y, o.x - self.x, o.h),
            Rect::new(o.right(), o.y, self.right() - o.right(), o.h),
        ]
    }
    pub fn intersect(&self, o: Rect) -> Rect {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        Rect::new(x, y, (self.right().min(o.right()) - x).max(0), (self.bottom().min(o.bottom()) - y).max(0))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Font {
    Regular,
    Bold,
    Small,
    Large,
    Huge,
    /// Every character equally wide, for code and commands, with lines and blocks.
    Mono,
    MonoBold,
}

/// A character as drawn by `tools/assets.py`.
struct Glyph {
    w: usize,
    h: usize,
    left: i32,
    top: i32,
    advance: i32,
    pixels: &'static [u8],
}

impl Font {
    fn data(self) -> Option<&'static [u8]> {
        match self {
            Font::Regular => Some(include_bytes!("../assets/regular.font")),
            Font::Bold => Some(include_bytes!("../assets/bold.font")),
            Font::Small => Some(include_bytes!("../assets/small.font")),
            Font::Large => Some(include_bytes!("../assets/large.font")),
            Font::Huge => Some(include_bytes!("../assets/huge.font")),
            Font::Mono => Some(include_bytes!("../assets/mono.font")),
            Font::MonoBold => Some(include_bytes!("../assets/monobold.font")),
        }
    }

    fn glyph(data: &'static [u8], c: char) -> Option<Glyph> {
        let u32_at = |i: usize| u32::from_le_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]);
        let count = u16::from_le_bytes([data[2], data[3]]) as usize;
        let code = c as u32;
        let (mut low, mut high) = (0, count);
        while low < high {
            let middle = (low + high) / 2;
            if u32_at(4 + middle * 16) < code {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        let at = 4 + low * 16;
        if low == count || u32_at(at) != code {
            return None;
        }
        let (w, h) = (data[at + 8] as usize, data[at + 9] as usize);
        let pixels = &data[4 + count * 16 + u32_at(at + 4) as usize..][..w * h];
        Some(Glyph { w, h, left: data[at + 10] as i8 as i32, top: data[at + 11] as i8 as i32, advance: data[at + 12] as i32, pixels })
    }

    fn find(data: &'static [u8], c: char) -> Option<Glyph> {
        // Fonts without Eastern Arabic digits, such as the huge one, show the Western digit.
        let western = |c: char| ('\u{660}'..='\u{669}').contains(&c).then(|| char::from(b'0' + (c as u32 - 0x660) as u8));
        Self::glyph(data, c)
            .or_else(|| western(c).and_then(|d| Self::glyph(data, d)))
            .or_else(|| Self::glyph(data, '\u{FFFD}'))
            .or_else(|| Self::glyph(data, '?'))
    }

    /// Width of one character of the monospaced fonts.
    pub fn advance(self) -> i32 {
        self.char_width('M')
    }
    pub fn height(self) -> i32 {
        self.data().map_or(16, |d| d[0] as i32)
    }
    pub fn char_width(self, c: char) -> i32 {
        self.data().and_then(|d| Self::find(d, c)).map_or(0, |g| g.advance)
    }
    pub fn width(self, s: &str) -> i32 {
        if crate::arabic::has_arabic(s) {
            return crate::arabic::display(s).chars().map(|c| self.char_width(c)).sum();
        }
        s.chars().map(|c| self.char_width(c)).sum()
    }

    /// The text, cut to fit into `room` pixels.
    pub fn fit(self, s: &str, room: i32) -> String {
        if self.width(s) <= room {
            return s.into();
        }
        let mut left = room - self.width("..");
        let mut out: String = s
            .chars()
            .take_while(|&c| {
                left -= self.char_width(c);
                left >= 0
            })
            .collect();
        out.push_str("..");
        out
    }
}

/// A picture with transparency, from `tools/assets.py`.
#[derive(Clone, Copy)]
pub struct Picture {
    pub size: i32,
    pixels: &'static [u8],
}

pub const LOGO: Picture = Picture { size: 28, pixels: include_bytes!("../assets/logo28.rgba") };
pub const MID_LOGO: Picture = Picture { size: 64, pixels: include_bytes!("../assets/logo64.rgba") };
pub const DOCK_LOGO: Picture = Picture { size: 40, pixels: include_bytes!("../assets/logo40.rgba") };
pub const BIG_LOGO: Picture = Picture { size: 300, pixels: include_bytes!("../assets/logo300.rgba") };

/// App icon number `i`, 56 or 24 pixels large.
pub fn icon(i: usize, large: bool) -> Picture {
    let (size, all): (usize, &'static [u8]) =
        if large { (56, include_bytes!("../assets/icons56.rgba")) } else { (24, include_bytes!("../assets/icons24.rgba")) };
    let bytes = size * size * 4;
    Picture { size: size as i32, pixels: &all[i * bytes..][..bytes] }
}

/// Mix `fg` over `bg`. `a` runs from 0 (only bg) to 256 (only fg).
pub fn mix(bg: Color, fg: Color, a: u32) -> Color {
    let b = 256 - a;
    let rb = ((fg & 0xFF00FF) * a + (bg & 0xFF00FF) * b) >> 8 & 0xFF00FF;
    let g = ((fg & 0x00FF00) * a + (bg & 0x00FF00) * b) >> 8 & 0x00FF00;
    rb | g
}

pub struct Canvas {
    pub w: i32,
    pub h: i32,
    pub px: Vec<Color>,
    pub clip: Rect,
}

impl Canvas {
    pub fn new(w: i32, h: i32) -> Self {
        Canvas { w, h, px: vec![0; (w * h) as usize], clip: Rect::new(0, 0, w, h) }
    }

    pub fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.w, self.h)
    }

    /// Draw with a tighter clip, then restore the old one.
    pub fn clipped<R>(&mut self, r: Rect, f: impl FnOnce(&mut Canvas) -> R) -> R {
        let old = self.clip;
        self.clip = old.intersect(r);
        let out = f(self);
        self.clip = old;
        out
    }

    pub fn row_mut(&mut self, y: i32) -> &mut [Color] {
        let w = self.w as usize;
        &mut self.px[y as usize * w..][..w]
    }

    pub fn set(&mut self, x: i32, y: i32, color: Color, a: u32) {
        if self.clip.contains(x, y) {
            let p = &mut self.px[(y * self.w + x) as usize];
            *p = mix(*p, color, a);
        }
    }

    pub fn fill(&mut self, r: Rect, color: Color) {
        let r = r.intersect(self.clip);
        if r.w == 0 {
            return; // may lie outside the screen
        }
        for y in r.y..r.bottom() {
            self.row_mut(y)[r.x as usize..r.right() as usize].fill(color);
        }
    }

    /// Filled rectangle with smooth round corners.
    pub fn round(&mut self, r: Rect, radius: i32, color: Color) {
        let radius = radius.min(r.w / 2).min(r.h / 2).max(0);
        self.fill(Rect::new(r.x, r.y + radius, r.w, r.h - 2 * radius), color);
        self.fill(Rect::new(r.x + radius, r.y, r.w - 2 * radius, radius), color);
        self.fill(Rect::new(r.x + radius, r.bottom() - radius, r.w - 2 * radius, radius), color);
        for dy in 0..radius {
            for dx in 0..radius {
                let a = corner_cover(radius, dx, dy);
                for (x, y) in [
                    (r.x + dx, r.y + dy),
                    (r.right() - 1 - dx, r.y + dy),
                    (r.x + dx, r.bottom() - 1 - dy),
                    (r.right() - 1 - dx, r.bottom() - 1 - dy),
                ] {
                    self.set(x, y, color, a);
                }
            }
        }
    }

    /// Soft shadow around `r`. The area under `r` itself is left alone.
    pub fn shadow(&mut self, r: Rect, size: i32, strength: i32) {
        self.halo(r, size, strength, 0);
    }

    /// Soft light or shadow of a color around `r`, but not under it.
    pub fn halo(&mut self, r: Rect, size: i32, strength: i32, color: Color) {
        let inner = r.inset(8);
        let outer = r.inset(-size).intersect(self.clip);
        if outer.is_empty() {
            return;
        }
        let reach = size + 8;
        // Times a fraction in 65536ths: a division for each pixel takes far longer.
        let part = strength * 65536 / (reach * reach);
        for y in outer.y..outer.bottom() {
            let dy = (inner.y - y).max(y - inner.bottom() + 1).max(0);
            let row = self.row_mut(y);
            let mut some = |from: i32, to: i32| {
                let (from, to) = (from.max(outer.x), to.min(outer.right()));
                for x in from..to.max(from) {
                    let dx = (inner.x - x).max(x - inner.right() + 1).max(0);
                    let left = reach * reach - dx * dx - dy * dy;
                    if left > 0 {
                        let p = &mut row[x as usize];
                        *p = mix(*p, color, (left * part >> 16) as u32);
                    }
                }
            };
            if dy == 0 {
                some(outer.x, inner.x);
                some(inner.right(), outer.right());
            } else {
                some(outer.x, outer.right());
            }
        }
    }

    /// Draw text with its top-left corner at (x, y). Returns the x after it.
    pub fn text(&mut self, x: i32, y: i32, s: &str, color: Color, font: Font) -> i32 {
        let shown;
        let s = if crate::arabic::has_arabic(s) {
            shown = crate::arabic::display(s);
            shown.as_str()
        } else {
            s
        };
        let mut x = x;
        // Marks and tails may reach a little over and under the line.
        let visible = y - font.height() < self.clip.bottom() && y + 2 * font.height() > self.clip.y;
        for c in s.chars() {
            let near = visible && x - font.height() < self.clip.right() && x + 2 * font.height() > self.clip.x;
            let Some(g) = font.data().and_then(|data| Font::find(data, c)) else { continue };
            if near && g.w > 0 {
                let (left, top) = (x + g.left, y + g.top);
                let seen = Rect::new(left, top, g.w as i32, g.h as i32).intersect(self.clip);
                let rows = if seen.is_empty() { 0..0 } else { seen.y..seen.bottom() };
                for y in rows {
                    let from = (y - top) as usize * g.w + (seen.x - left) as usize;
                    let row = &mut self.row_mut(y)[seen.x as usize..seen.right() as usize];
                    for (p, &v) in row.iter_mut().zip(&g.pixels[from..]).filter(|(_, v)| **v > 0) {
                        *p = mix(*p, color, v as u32 + (v >> 7) as u32);
                    }
                }
            }
            x += g.advance;
        }
        x
    }

    /// Draw text with its middle at `x`.
    pub fn text_center(&mut self, x: i32, y: i32, s: &str, color: Color, font: Font) {
        self.text(x - font.width(s) / 2, y, s, color, font);
    }

    /// `strength` runs from 0 (invisible) to 256.
    pub fn picture(&mut self, x: i32, y: i32, p: Picture, strength: u32) {
        for (dy, row) in p.pixels.chunks_exact(p.size as usize * 4).enumerate() {
            let y = y + dy as i32;
            if y < self.clip.y || y >= self.clip.bottom() {
                continue;
            }
            for (dx, c) in row.chunks_exact(4).enumerate().filter(|(_, c)| c[3] > 0) {
                let color = (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32;
                let a = c[3] as u32 + (c[3] >> 7) as u32;
                self.set(x + dx as i32, y, color, a * strength >> 8);
            }
        }
    }

    /// Cover `r` with a color that lets what is below shine through.
    pub fn tint(&mut self, r: Rect, color: Color, strength: u32) {
        let r = r.intersect(self.clip);
        if r.w == 0 {
            return;
        }
        for y in r.y..r.bottom() {
            for p in &mut self.row_mut(y)[r.x as usize..r.right() as usize] {
                *p = mix(*p, color, strength);
            }
        }
    }

    /// Like `round`, but lets what is below shine through.
    pub fn round_tint(&mut self, r: Rect, radius: i32, color: Color, strength: u32) {
        let radius = radius.min(r.w / 2).min(r.h / 2).max(0);
        self.tint(Rect::new(r.x, r.y + radius, r.w, r.h - 2 * radius), color, strength);
        for dy in 0..radius {
            for y in [r.y + dy, r.bottom() - 1 - dy] {
                self.tint(Rect::new(r.x + radius, y, r.w - 2 * radius, 1), color, strength);
                for dx in 0..radius {
                    let a = corner_cover(radius, dx, dy) * strength >> 8;
                    self.set(r.x + dx, y, color, a);
                    self.set(r.right() - 1 - dx, y, color, a);
                }
            }
        }
    }

    /// Filled circle. Positions are in sixteenths of a pixel.
    pub fn disc(&mut self, cx: i32, cy: i32, radius: i32, color: Color) {
        self.line((cx, cy), (cx, cy), 2 * radius, color);
    }

    /// Smooth line with round ends. Everything is in sixteenths of a pixel.
    pub fn line(&mut self, a: (i32, i32), b: (i32, i32), width: i32, color: Color) {
        let half = width / 2;
        let (x0, x1) = (a.0.min(b.0) - half, a.0.max(b.0) + half);
        let (y0, y1) = (a.1.min(b.1) - half, a.1.max(b.1) + half);
        let area = Rect::new((x0 >> 4) - 1, (y0 >> 4) - 1, (x1 - x0 >> 4) + 4, (y1 - y0 >> 4) + 4).intersect(self.clip);
        let (dx, dy) = ((b.0 - a.0) as i64, (b.1 - a.1) as i64);
        let long = dx * dx + dy * dy;
        for y in area.y..area.bottom() {
            for x in area.x..area.right() {
                let (px, py) = ((x * 16 + 8 - a.0) as i64, (y * 16 + 8 - a.1) as i64);
                // Distance from the closest point of the line, squared.
                let along = (px * dx + py * dy).clamp(0, long);
                let (qx, qy) = if long == 0 { (px, py) } else { (px - dx * along / long, py - dy * along / long) };
                let distance = (qx * qx + qy * qy).isqrt() as i32;
                let cover = (half + 8 - distance).clamp(0, 16);
                if cover > 0 {
                    self.set(x, y, color, cover as u32 * 16);
                }
            }
        }
    }

    /// Frosted glass: the picture `below` (as large as the canvas), tinted, in a
    /// rectangle with round corners.
    pub fn glass(&mut self, r: Rect, radius: i32, below: &Backdrop, tint: Color, strength: u32) {
        let strength = strength.max(crate::theme::theme().glass);
        let radius = radius.min(r.w / 2).min(r.h / 2).max(0);
        let area = r.intersect(self.clip);
        let mut samples = Vec::new();
        let mut line = vec![0; if radius > 0 { area.w as usize } else { 0 }];
        for y in area.y..area.bottom() {
            let dy = (y - r.y).min(r.bottom() - 1 - y);
            below.samples(y as usize, area.x as usize, area.w as usize, &mut samples, |c| mix(c, tint, strength));
            let row = &mut self.px[(y * self.w) as usize..][area.x as usize..area.right() as usize];
            if dy >= radius {
                Backdrop::stretch(&samples, area.x as usize, row);
                continue;
            }
            Backdrop::stretch(&samples, area.x as usize, &mut line);
            for ((p, &c), x) in row.iter_mut().zip(&line).zip(area.x..) {
                let dx = (x - r.x).min(r.right() - 1 - x);
                *p = if dx < radius { mix(*p, c, corner_cover(radius, dx, dy)) } else { c };
            }
        }
    }

    /// A line of one pixel along the edge of a rectangle with round corners.
    pub fn outline(&mut self, r: Rect, radius: i32, color: Color, strength: u32) {
        let radius = radius.min(r.w / 2).min(r.h / 2).max(0);
        if r.w < 2 || r.h < 2 {
            return;
        }
        let a = |cover: u32| cover * strength >> 8;
        for x in r.x + radius..r.right() - radius {
            self.set(x, r.y, color, strength);
            self.set(x, r.bottom() - 1, color, strength);
        }
        for y in r.y + radius..r.bottom() - radius {
            self.set(r.x, y, color, strength);
            self.set(r.right() - 1, y, color, strength);
        }
        let cover = |radius: i32, dx: i32, dy: i32| if dx < radius && dy < radius { corner_cover(radius, dx, dy) } else { 256 };
        for dy in 0..radius {
            for dx in 0..radius {
                let outer = cover(radius, dx, dy);
                let inner = if dx == 0 || dy == 0 { 0 } else { cover(radius - 1, dx - 1, dy - 1) };
                let ring = outer.saturating_sub(inner);
                if ring == 0 {
                    continue;
                }
                for (x, y) in [
                    (r.x + dx, r.y + dy),
                    (r.right() - 1 - dx, r.y + dy),
                    (r.x + dx, r.bottom() - 1 - dy),
                    (r.right() - 1 - dx, r.bottom() - 1 - dy),
                ] {
                    self.set(x, y, color, a(ring));
                }
            }
        }
    }

    /// Part of a ring around (cx, cy) between two radii, from one angle to another,
    /// in tenths of a degree clockwise from the top. The color runs from the first
    /// to the second along the way.
    #[allow(clippy::too_many_arguments)]
    pub fn ring(&mut self, cx: i32, cy: i32, inner: i32, outer: i32, from: i32, to: i32, colors: (Color, Color), strength: u32) {
        let span = (to - from).rem_euclid(3600).max(1);
        let span = if to - from >= 3600 { 3600 } else { span };
        let area = Rect::new(cx - outer - 1, cy - outer - 1, 2 * outer + 3, 2 * outer + 3).intersect(self.clip);
        let (far, near) = ((outer + 1) as i64, (inner - 1) as i64);
        // Pixels this far inside the band are fully covered, with no square root needed.
        let solid = ((inner * 16 + 8).max(0) as u32, (outer * 16 - 8).max(0) as u32);
        let solid = (solid.0 * solid.0, solid.1 * solid.1);
        let whole = span == 3600 && colors.0 == colors.1;
        for y in area.y..area.bottom() {
            let dy = y - cy;
            let dy2 = (dy as i64) * (dy as i64);
            if dy2 > far * far {
                continue;
            }
            // Only the pixels of the ring on this row: left of the hole and right of it.
            let reach = (far * far - dy2).isqrt() as i32 + 1;
            let hole = if near > 0 && dy2 < near * near { (near * near - dy2).isqrt() as i32 - 1 } else { -1 };
            let left = (cx - reach).max(area.x)..(cx - hole).min(area.right());
            let right = (cx + hole + 1).max(area.x)..(cx + reach + 1).min(area.right());
            let xs = if hole < 0 { (cx - reach).max(area.x)..(cx + reach + 1).min(area.right()) } else { left.clone() };
            for x in xs.chain(if hole < 0 { 0..0 } else { right }) {
                let dx = x - cx;
                // Distance in sixteenths of a pixel, squared.
                let d2 = ((dx * dx + dy * dy) as u32) << 8;
                let cover = if d2 >= solid.0 && d2 <= solid.1 {
                    16
                } else {
                    let d = d2.isqrt() as i32;
                    (outer * 16 + 8 - d).min(d - inner * 16 + 8).clamp(0, 16)
                };
                if cover == 0 {
                    continue;
                }
                if whole {
                    self.set(x, y, colors.0, strength * cover as u32 / 16);
                    continue;
                }
                let along = (angle(dx, dy) - from).rem_euclid(3600);
                if along >= span {
                    continue;
                }
                let color = if colors.0 == colors.1 { colors.0 } else { mix(colors.0, colors.1, (along * 256 / span) as u32) };
                self.set(x, y, color, strength * cover as u32 / 16);
            }
        }
    }

    /// Line chart. `values` run from 0 to `max` and fill the width of `r`.
    pub fn chart(&mut self, r: Rect, values: &[u32], max: u32, color: Color) {
        if values.len() < 2 || max == 0 || r.w < 2 || r.h < 2 {
            return;
        }
        let height = |px: i32| {
            // Position in the data, in 1/256ths of a step.
            let at = px as i64 * (values.len() as i64 - 1) * 256 / (r.w as i64 - 1);
            let (i, f) = ((at >> 8) as usize, at & 255);
            let a = values[i] as i64;
            let b = values[(i + 1).min(values.len() - 1)] as i64;
            let v = (a * (256 - f) + b * f).min(max as i64 * 256);
            r.bottom() - 1 - (v * (r.h as i64 - 2) / (max as i64 * 256)) as i32
        };
        let mut last = height(0);
        for px in 0..r.w {
            let y = height(px);
            for fy in y..r.bottom() {
                self.set(r.x + px, fy, color, 36);
            }
            for ly in y.min(last)..=y.max(last) {
                self.set(r.x + px, ly, color, 256);
                self.set(r.x + px, ly - 1, color, 150);
            }
            last = y;
        }
    }
}

/// The direction from the origin to (dx, dy) on the screen, in tenths of a degree
/// clockwise from straight up. Good to about a fifth of a degree.
pub fn angle(dx: i32, dy: i32) -> i32 {
    // 32 bits, since dividing 64 bits takes several times as long.
    let (x, y) = (dx, -dy);
    let (ax, ay) = (x.abs(), y.abs());
    if ax == 0 && ay == 0 {
        return 0;
    }
    let (small, large) = if ax < ay { (ax, ay) } else { (ay, ax) };
    let z = small * 1024 / large;
    let a = (450 * z + 156 * z * (1024 - z) / 1024) / 1024;
    let from_up = if ax < ay { a } else { 900 - a };
    match (x >= 0, y >= 0) {
        (true, true) => from_up,
        (true, false) => 1800 - from_up,
        (false, false) => 1800 + from_up,
        (false, true) => 3600 - from_up,
    }
}

/// How much of a pixel lies inside a round corner, 0 to 256.
fn corner_cover(radius: i32, dx: i32, dy: i32) -> u32 {
    let mut inside = 0;
    for sy in 0..4 {
        for sx in 0..4 {
            // Distances in eighths of a pixel.
            let (x, y) = (radius * 8 - dx * 8 - 2 * sx - 1, radius * 8 - dy * 8 - 2 * sy - 1);
            if x * x + y * y <= radius * radius * 64 {
                inside += 1;
            }
        }
    }
    inside * 16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rings_skip_square_roots_without_changing_a_pixel() {
        for (inner, outer, from, to, colors) in
            [(0, 40, 0, 3600, (0x38D6F5, 0x38D6F5)), (20, 34, 0, 3600, (1, 1)), (30, 31, 0, 3600, (7, 7)), (10, 40, 300, 2000, (0xFF0000, 0x00FF00))]
        {
            let mut fast = Canvas::new(100, 100);
            fast.ring(50, 50, inner, outer, from, to, colors, 256);
            // The same ring, one pixel at a time, the slow way.
            let mut slow = Canvas::new(100, 100);
            let span = if to - from >= 3600 { 3600 } else { (to - from).rem_euclid(3600).max(1) };
            for y in 0..100 {
                for x in 0..100 {
                    let (dx, dy) = (x - 50, y - 50);
                    let d = (((dx * dx + dy * dy) as i64) << 8).isqrt() as i32;
                    let cover = (outer * 16 + 8 - d).min(d - inner * 16 + 8).clamp(0, 16);
                    let along = (angle(dx, dy) - from).rem_euclid(3600);
                    if cover > 0 && along < span {
                        let color = if colors.0 == colors.1 { colors.0 } else { mix(colors.0, colors.1, (along * 256 / span) as u32) };
                        slow.set(x, y, color, 256 * cover as u32 / 16);
                    }
                }
            }
            assert!(fast.px == slow.px, "ring {inner}..{outer}");
        }
    }

    #[test]
    fn angles_go_clockwise_from_the_top() {
        for (dx, dy, want) in [(0, -5, 0), (5, -5, 450), (5, 0, 900), (0, 5, 1800), (-5, 0, 2700), (-5, -5, 3150)] {
            assert!((angle(dx, dy) - want).abs() <= 2, "{dx},{dy}: {}", angle(dx, dy));
        }
        let mut c = Canvas::new(40, 40);
        c.ring(20, 20, 5, 15, 0, 900, (0xFF0000, 0xFF0000), 256);
        assert_eq!((c.px[10 * 40 + 24], c.px[35 * 40 + 15]), (0xFF0000, 0));
        c.ring(20, 20, 0, 30, 0, 3600, (0xFF, 0xFF), 256);
        assert_eq!(c.px[35 * 40 + 15], 0xFF);
    }

    #[test]
    fn mixing_endpoints_are_exact() {
        assert_eq!(mix(0x123456, 0xFEDCBA, 0), 0x123456);
        assert_eq!(mix(0x123456, 0xFEDCBA, 256), 0xFEDCBA);
    }

    #[test]
    fn drawing_outside_the_screen_is_safe() {
        let mut c = Canvas::new(50, 40);
        for r in [Rect::new(-30, -30, 60, 60), Rect::new(40, 30, 900, 900), Rect::new(500, 500, 5, 5), Rect::new(5, 5, -9, 2)]
        {
            c.fill(r, 1);
            c.round(r, 8, 2);
            c.shadow(r, 14, 100);
            for font in [Font::Regular, Font::Bold, Font::Small, Font::Large, Font::Huge, Font::Mono] {
                let end = c.text(r.x, r.y, "he\u{e9}\u{4f60}", 3, font);
                assert_eq!(end - r.x, font.width("he\u{e9}\u{4f60}"));
            }
            c.picture(r.x, r.y, BIG_LOGO, 200);
            c.round_tint(r, 8, 2, 100);
            c.line((r.x * 16, r.y * 16), (r.right() * 16, r.bottom() * 16), 40, 5);
            c.chart(r, &[1, 5, 900], 5, 4);
        }
    }

    #[test]
    fn text_is_cut_to_fit() {
        assert_eq!(Font::Regular.fit("short", 100), "short");
        let cut = Font::Regular.fit("a rather long name", 60);
        assert!(cut.ends_with("..") && cut.len() > 4 && Font::Regular.width(&cut) <= 60, "{cut}");
    }

    #[test]
    fn lines_and_discs_have_the_right_size() {
        let mut c = Canvas::new(60, 60);
        c.disc(30 * 16, 30 * 16, 20 * 16, 0xFFFFFF);
        let area: u32 = c.px.iter().map(|p| p & 255).sum::<u32>() / 255;
        assert!((1240..1275).contains(&area), "{area}"); // 400 pi = 1257
        let mut c = Canvas::new(60, 60);
        c.line((10 * 16, 10 * 16), (50 * 16, 40 * 16), 4 * 16, 0xFFFFFF);
        let area: u32 = c.px.iter().map(|p| p & 255).sum::<u32>() / 255;
        assert!((203..223).contains(&area), "{area}"); // 50 * 4 + 4 pi = 213
    }

    #[test]
    fn clip_is_respected_and_restored() {
        let mut c = Canvas::new(10, 10);
        c.clipped(Rect::new(2, 2, 3, 3), |c| c.fill(Rect::new(0, 0, 10, 10), 7));
        assert_eq!(c.px.iter().filter(|&&p| p == 7).count(), 9);
        assert_eq!(c.clip, c.bounds());
    }
}
