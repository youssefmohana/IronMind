//! The calculator. Takes whole expressions such as `2 + 3 × (4 − 1)`.

use crate::theme::theme;
use crate::canvas::{Font, Rect};
use crate::desktop::{Action, Ui};
use crate::Key;
use alloc::format;
use alloc::string::{String, ToString};
use sh::math::{evaluate, show};

/// `C` clears, `<` deletes the last character.
const KEYS: [[char; 4]; 5] =
    [['C', '(', ')', '/'], ['7', '8', '9', '*'], ['4', '5', '6', '-'], ['1', '2', '3', '+'], ['0', '.', '<', '=']];
const MAX: usize = 60;

pub struct Calculator {
    input: String,
    /// The last calculation, above the input.
    above: String,
    /// The input is a result. A new number replaces it.
    done: bool,
}

/// The same with the signs people write.
fn pretty(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '*' => '\u{d7}',
            '/' => '\u{f7}',
            '-' => '\u{2212}',
            c => c,
        })
        .collect()
}

impl Calculator {
    pub fn new() -> Self {
        Calculator { input: String::new(), above: String::new(), done: false }
    }

    fn press(&mut self, c: char) {
        match c {
            'C' => *self = Self::new(),
            '<' if self.done => *self = Self::new(),
            '<' => {
                self.input.pop();
            }
            '=' => {
                if let Some(v) = evaluate(&self.input) {
                    self.above = format!("{} =", pretty(&self.input));
                    self.input = show(v);
                    self.done = true;
                }
            }
            _ if self.input.len() >= MAX => {}
            _ => {
                let number = self.input.parse::<f64>().is_ok();
                if self.done && (c.is_ascii_digit() || ".(".contains(c) || !number) {
                    self.input.clear();
                }
                if self.done {
                    self.above.clear();
                }
                self.done = false;
                // A second sign replaces the first. A minus may follow × and ÷.
                let sign = |c: char| "+-*/".contains(c);
                if sign(c) {
                    while self.input.ends_with(sign) && !(c == '-' && self.input.ends_with(['*', '/'])) {
                        self.input.pop();
                    }
                    if self.input.is_empty() && c != '-' {
                        return;
                    }
                }
                self.input.push(c);
            }
        }
    }

    pub fn key(&mut self, key: Key) {
        match key {
            Key::Char(c) if c.is_ascii_digit() || "+-*/.()=".contains(c) => self.press(c),
            Key::Char('c' | 'C') | Key::Escape | Key::Delete => self.press('C'),
            Key::Char('x') => self.press('*'),
            Key::Char(',') => self.press('.'),
            Key::Enter => self.press('='),
            Key::Backspace => self.press('<'),
            _ => {}
        }
    }

    pub fn click(&mut self, action: Action) {
        if let Action::Digit(c) = action {
            self.press(c);
        }
    }

    pub fn draw(&self, ui: &mut Ui, area: Rect) {
        let r = area.inset(14);
        let display = Rect::new(r.x, r.y, r.w, 96);
        ui.canvas.round(display, 10, theme().well);
        let right = display.right() - 14;
        let room = display.w - 28;
        // While typing, the line above shows the result so far.
        let above = match evaluate(&self.input) {
            Some(v) if !self.done && self.input.parse::<f64>().is_err() => format!("= {}", pretty(&show(v))),
            _ => self.above.clone(),
        };
        let above = Font::Regular.fit(&above, room);
        ui.canvas.text(right - Font::Regular.width(&above), display.y + 14, &above, theme().dim, Font::Regular);
        let text = if self.input.is_empty() { "0".into() } else { pretty(&self.input) };
        // The end of a long line is what matters.
        let font = if Font::Large.width(&text) > room { Font::Bold } else { Font::Large };
        let mut shown = text.as_str();
        while font.width(shown) > room {
            let mut c = shown.chars();
            c.next();
            shown = c.as_str();
        }
        ui.canvas.text(right - font.width(shown), display.bottom() - 18 - font.height(), shown, theme().text, font);

        let top = display.bottom() + 12;
        let (w, h) = ((r.w - 24) / 4, (r.bottom() - top - 32) / 5);
        for (row, keys) in KEYS.iter().enumerate() {
            for (col, &key) in keys.iter().enumerate() {
                let b = Rect::new(r.x + col as i32 * (w + 8), top + row as i32 * (h + 8), w, h);
                let action = Action::Digit(key);
                let hover = ui.hovers(action);
                let (fill, color) = match key {
                    '=' => (if hover { theme().accent_hover } else { theme().accent }, theme().on_accent),
                    '0'..='9' | '.' => (if hover { theme().button_hover } else { theme().button }, theme().text),
                    _ => (if hover { theme().button } else { theme().card }, theme().accent_hover),
                };
                ui.canvas.round(b, 9, fill);
                let (cx, cy) = (b.x + b.w / 2, b.y + b.h / 2);
                if key == '<' {
                    ui.canvas.text_center(cx, cy - 8, "\u{232b}", color, Font::Bold);
                } else {
                    ui.canvas.text_center(cx, cy - Font::Large.height() / 2, &pretty(&key.to_string()), color, Font::Large);
                }
                ui.hit(b, action);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(text: &str) -> String {
        let mut c = Calculator::new();
        text.chars().for_each(|k| c.press(k));
        c.input
    }

    #[test]
    fn expressions() {
        for (text, want) in [
            ("2+3*4=", "14"),
            ("(2+3)*4=", "20"),
            ("0.1+0.2=", "0.3"),
            ("10/4=", "2.5"),
            ("7-10=", "-3"),
            ("2*-3=", "-6"),
            ("8/2/2=", "2"),
            ("(1+2=", "3"),
            ("1/3=", "0.333333333333"),
            ("1/0=", "Cannot divide by zero"),
            ("99999999999*99999999999=", "9.9999999998e21"),
        ] {
            assert_eq!(typed(text), want, "{text}");
        }
    }

    #[test]
    fn keys_do_what_people_expect() {
        assert_eq!(typed("2+3=*2="), "10"); // go on with the result
        assert_eq!(typed("2+3=7"), "7"); // or start again
        assert_eq!(typed("5+*3"), "5*3"); // a sign replaces the one before
        assert_eq!(typed("*5"), "5");
        assert_eq!(typed("2+="), "2+"); // not complete yet
        assert_eq!(typed("12<3"), "13");
        assert_eq!(typed("1/0=+5"), "5"); // nothing to go on with
        assert_eq!(typed("1.2.3="), "1.2.3");
        assert_eq!(typed(&"(".repeat(200)), "(".repeat(MAX));
        assert_eq!(evaluate(&"(".repeat(MAX)), None);
    }
}
