//! Every colour of the desktop, by what it means. Three themes have the same names
//! with other values, and one of them is in use.
//!
//! What lies directly on the wallpaper, which is always dark, uses `DARK`. So does the
//! terminal, as programs choose their colours for a dark ground.

use crate::canvas::Color;
use core::sync::atomic::{AtomicU8, Ordering};

pub struct Theme {
    pub name: &'static str,
    // Surfaces.
    /// Text fields, code, meters.
    pub well: Color,
    /// Windows and cards.
    pub panel: Color,
    /// Title bars and menus.
    pub title: Color,
    pub card: Color,
    pub bar: Color,
    pub button: Color,
    pub button_hover: Color,
    /// Dividers. Never the only sign of something.
    pub line: Color,
    pub selected: Color,
    /// Light on dark surfaces, shade on light ones. Drawn thinly.
    pub ink: Color,
    /// How much of the wallpaper glass hides at least, of 256.
    pub glass: u32,
    // Text.
    pub text: Color,
    pub dim: Color,
    /// Next to text: line numbers, buttons of windows behind.
    pub faint: Color,
    // Meaning.
    /// You can act here; heat.
    pub accent: Color,
    pub accent_hover: Color,
    pub on_accent: Color,
    /// A model is at work; the window in front.
    pub cyan: Color,
    pub violet: Color,
    pub teal: Color,
    pub warn: Color,
    pub red: Color,
    pub on_red: Color,
    /// Held changes, which wait for a yes. Nothing else.
    pub hold: Color,
    // Code, on `well`.
    pub keyword: Color,
    pub string: Color,
    pub number: Color,
    pub kind: Color,
    pub comment: Color,
    /// The ground of added and removed lines, which also have a sign.
    pub added: Color,
    pub removed: Color,
}

pub const DARK: Theme = Theme {
    name: "dark",
    well: 0x07090D,
    panel: 0x12151C,
    title: 0x1A1E27,
    card: 0x1D212C,
    bar: 0x07080F,
    button: 0x292D3F,
    button_hover: 0x3A3F56,
    line: 0x2A303D,
    selected: 0x1D4A5C,
    ink: 0xFFFFFF,
    glass: 0,
    text: 0xE9ECF2,
    dim: 0x9097A9,
    faint: 0x667085,
    accent: 0xF47B3C,
    accent_hover: 0xFF9A63,
    on_accent: 0x2A0F04,
    cyan: 0x3FE0F0,
    violet: 0xA48BFF,
    teal: 0x3CC8B4,
    warn: 0xF2B84B,
    red: 0xFF6B5E,
    on_red: 0x2B0805,
    hold: 0xB79CFF,
    keyword: 0xC9A6FF,
    string: 0x8FD694,
    number: 0xF2B84B,
    kind: 0x7CC4FF,
    comment: 0x8A92A4,
    added: 0x10261C,
    removed: 0x2E1518,
};

pub const LIGHT: Theme = Theme {
    name: "light",
    well: 0xF7F8FB,
    panel: 0xFFFFFF,
    title: 0xE8EBF1,
    card: 0xF1F3F7,
    bar: 0xFFFFFF,
    button: 0xDDE1EA,
    button_hover: 0xCDD3DE,
    line: 0xCDD3DE,
    selected: 0xBFE3EA,
    ink: 0x000000,
    glass: 244,
    text: 0x14171F,
    dim: 0x4F5667,
    faint: 0x737C8F,
    accent: 0xB34A12,
    accent_hover: 0x9A3D0C,
    on_accent: 0xFFFFFF,
    cyan: 0x0B6E7C,
    violet: 0x6A3FD0,
    teal: 0x0B6B5D,
    warn: 0x8A5A00,
    red: 0xB3261E,
    on_red: 0xFFFFFF,
    hold: 0x6A3FD0,
    keyword: 0x7A2FB8,
    string: 0x1E6B2E,
    number: 0x8A5A00,
    kind: 0x0B5FA5,
    comment: 0x5C6476,
    added: 0xDDF3E4,
    removed: 0xFBE3E4,
};

pub const CONTRAST: Theme = Theme {
    name: "contrast",
    well: 0x000000,
    panel: 0x000000,
    title: 0x000000,
    card: 0x000000,
    bar: 0x000000,
    button: 0x000000,
    button_hover: 0x4A4A4A,
    line: 0xFFFFFF,
    selected: 0x004A5C,
    ink: 0xFFFFFF,
    glass: 256,
    text: 0xFFFFFF,
    dim: 0xFFFFFF,
    faint: 0xFFFFFF,
    accent: 0xFFB38A,
    accent_hover: 0xFFD0B5,
    on_accent: 0x000000,
    cyan: 0x7FF4FF,
    violet: 0xFFFFFF,
    teal: 0xFFFFFF,
    warn: 0xFFFFFF,
    red: 0xFFFFFF,
    on_red: 0x000000,
    hold: 0xFFFFFF,
    keyword: 0x7FF4FF,
    string: 0xFFB38A,
    number: 0xFFB38A,
    kind: 0x7FF4FF,
    comment: 0xFFFFFF,
    added: 0x003A1E,
    removed: 0x4A0008,
};

static ALL: [Theme; 3] = [DARK, LIGHT, CONTRAST];
static CURRENT: AtomicU8 = AtomicU8::new(0);

/// The theme in use.
pub fn theme() -> &'static Theme {
    &ALL[CURRENT.load(Ordering::Relaxed) as usize]
}

/// Use the theme with this name. Whether there is one.
pub fn choose(name: &str) -> bool {
    let found = ALL.iter().position(|t| t.name == name);
    if let Some(i) = found {
        CURRENT.store(i as u8, Ordering::Relaxed);
    }
    found.is_some()
}

/// The one after the theme in use.
pub fn next() -> &'static str {
    ALL[(CURRENT.load(Ordering::Relaxed) as usize + 1) % ALL.len()].name
}

/// Colours that belong to one picture and mean nothing.
pub mod paint {
    use super::Color;
    pub const BLACK: Color = 0x000000;
    pub const WHITE: Color = 0xFFFFFF;
    /// The system core, from its ground to its rings.
    pub const CORE: Color = 0x04050B;
    pub const CORE_MARK: Color = 0x1C4A57;
    pub const CORE_HOLE: Color = 0x0A0D1A;
    pub const CORE_CELL: Color = 0x142230;
    pub const CORE_FADE: Color = 0x0A2A33;
    pub const CORE_EMBER: Color = 0x2A1204;
    pub const HOT: Color = 0xFFC15E;
    pub const BLUE: Color = 0x2F8CFF;
    pub const INDIGO: Color = 0x7B5CFF;
    pub const CURSOR_EDGE: Color = 0x05090B;
    pub const CURSOR: Color = 0xF5F8F9;
    /// The two sides of the training map.
    pub const MAP: (Color, Color) = (0x123F45, 0x8F4420);
    /// The covers of the five pieces of music.
    pub const COVERS: [(Color, Color); 5] =
        [(0xFF4F8B, 0xFF9F45), (0x7C5CFF, 0x3CC8F4), (0xFFB03A, 0xF2603C), (0x2BD9A4, 0x2563C9), (0x4F9DFF, 0x9B5CFF)];
    /// The terminal: its own text, the 16 colours of programs, and the prompt.
    pub const TERM_TEXT: Color = 0xC8D3F5;
    pub const TERM: [Color; 16] = [
        0x2A2F45, 0xFF5C7A, 0x7CE38B, 0xF5C451, 0x5AA9FF, 0xC792EA, 0x4DE1E8, 0xC8D3F5, //
        0x5B6283, 0xFF7E95, 0xA3F7AE, 0xFFD97A, 0x82C1FF, 0xDDB3FF, 0x8AF3F7, 0xFFFFFF,
    ];
    pub const TERM_INVERSE: Color = 0x0B0D16;
    pub const TERM_FOLDER: Color = 0x1E2A44;
    pub const TERM_GHOST: Color = 0x5E668C;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How far apart two colours are in brightness, as WCAG 2 counts it: 1 to 21.
    fn contrast(a: Color, b: Color) -> f64 {
        let light = |c: Color| {
            let part = |shift: u32| {
                let v = (c >> shift & 255) as f64 / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * part(16) + 0.7152 * part(8) + 0.0722 * part(0)
        };
        let (a, b) = (light(a), light(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn text_can_be_read_in_every_theme() {
        assert!((contrast(0, 0xFFFFFF) - 21.0).abs() < 0.01);
        for t in &ALL {
            let check = |what: &str, fore: Color, back: Color, least: f64| {
                let c = contrast(fore, back);
                assert!(c >= least, "{} {what}: {fore:06X} on {back:06X} has {c:.2}, not {least}", t.name);
            };
            for back in [t.panel, t.title, t.card, t.well] {
                for (what, fore) in [("text", t.text), ("dim", t.dim), ("accent", t.accent), ("cyan", t.cyan), ("teal", t.teal), ("red", t.red), ("warn", t.warn), ("hold", t.hold)] {
                    check(what, fore, back, 4.5);
                }
                check("faint", t.faint, back, 3.0);
            }
            for (what, fore) in [("keyword", t.keyword), ("string", t.string), ("number", t.number), ("kind", t.kind), ("comment", t.comment)] {
                check(what, fore, t.well, 4.5);
            }
            for back in [t.button, t.button_hover, t.selected, t.added, t.removed] {
                check("text", t.text, back, 4.5);
            }
            for back in [t.accent, t.accent_hover] {
                check("on accent", t.on_accent, back, 4.5);
            }
            check("on red", t.on_red, t.red, 4.5);
        }
    }

    /// The places that draw name a colour's meaning, so that every theme reaches them.
    #[test]
    fn colours_are_written_only_here() {
        let list = |sub: &str| std::fs::read_dir(format!("{}/src{sub}", env!("CARGO_MANIFEST_DIR"))).unwrap().map(|f| f.unwrap().path());
        for path in list("").chain(list("/desktop")).filter(|p| p.is_file()) {
            let name = path.file_name().unwrap().to_str().unwrap().to_string();
            // These two make and mix colours.
            if ["theme.rs", "canvas.rs", "wallpaper.rs"].contains(&name.as_str()) {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            let code = text.split("#[cfg(test)]\nmod tests").next().unwrap().split("#[cfg(test)]\npub mod tests").next().unwrap();
            for (i, line) in code.lines().enumerate() {
                let hex = line.split("0x").skip(1).any(|r| r.len() >= 6 && r.bytes().take(6).all(|b| b.is_ascii_hexdigit()) && !r.as_bytes().get(6).is_some_and(|b| b.is_ascii_hexdigit() || *b == b'_'));
                assert!(!hex, "{name}:{}: {line}", i + 1);
            }
        }
    }
}
