//! Text output: the serial console, and the screen until the desktop takes over.
//! Also keeps recent system messages for the desktop.

use crate::cpu::{inb, outb, Global};
use crate::sched::Text;
use core::fmt::{self, Write};
use font8x8::legacy::BASIC_LEGACY;

const COM1: u16 = 0x3F8;
const MAX_COLS: usize = 240;
const MAX_ROWS: usize = 136;
const CELL_W: usize = 8;
const CELL_H: usize = 16;
pub const LINE_MAX: usize = 1000;
const PROMPT_MAX: usize = 300;
const MESSAGES: usize = 64;

#[derive(Clone, Copy)]
pub struct Framebuffer {
    pub base: *mut u32,
    pub width: usize,
    pub height: usize,
    pub stride: usize,
    /// Blue in the lowest byte. Otherwise red is.
    pub bgr: bool,
}

// SAFETY: the screen's memory is the same for every core.
unsafe impl Send for Framebuffer {}

pub struct Console {
    fb: Option<Framebuffer>,
    cells: [[u8; MAX_COLS]; MAX_ROWS],
    cols: usize,
    rows: usize,
    x: usize,
    y: usize,
    line: [u8; LINE_MAX],
    len: usize,
    prompt: [u8; PROMPT_MAX],
    prompt_len: usize,
    prompting: bool,
    /// The line is a password: typing shows nothing.
    pub hidden: bool,
    /// Progress through an escape sequence that is typed, such as an arrow key.
    escape: u8,
    /// False once the desktop draws the screen.
    on_screen: bool,
    messages: [Text; MESSAGES],
    message_count: usize,
}

pub static CONSOLE: Global<Console> = Global::new(Console {
    fb: None,
    cells: [[b' '; MAX_COLS]; MAX_ROWS],
    cols: 0,
    rows: 0,
    x: 0,
    y: 0,
    line: [0; LINE_MAX],
    len: 0,
    prompt: [0; PROMPT_MAX],
    prompt_len: 0,
    prompting: false,
    hidden: false,
    escape: 0,
    on_screen: true,
    messages: [Text::EMPTY; MESSAGES],
    message_count: 0,
});

pub fn init(fb: Option<Framebuffer>) {
    // 115200 baud, 8N1, FIFO on, interrupts off (input is polled).
    for (reg, v) in [(1, 0), (3, 0x80), (0, 1), (1, 0), (3, 3), (2, 0xC7), (4, 3)] {
        outb(COM1 + reg, v);
    }
    CONSOLE.with(|c| {
        if let Some(f) = &fb {
            c.cols = (f.width / CELL_W).min(MAX_COLS);
            c.rows = (f.height / CELL_H).min(MAX_ROWS);
        }
        c.fb = fb;
        c.clear();
    });
}

/// Hand the screen to the desktop.
pub fn take_screen() -> Option<Framebuffer> {
    CONSOLE.with(|c| {
        c.on_screen = false;
        c.fb
    })
}

/// Show text on the screen again, for a fatal error.
pub fn reclaim_screen() {
    CONSOLE.with(|c| {
        c.on_screen = true;
        c.clear();
    });
}

/// The oldest message still kept with a number of `from` or higher, and the
/// number to ask for next.
pub fn message(from: usize) -> Option<(usize, Text)> {
    CONSOLE.with(|c| {
        let i = from.max(c.message_count.saturating_sub(MESSAGES));
        (i < c.message_count).then(|| (i + 1, c.messages[i % MESSAGES]))
    })
}

pub fn serial_read() -> Option<u8> {
    let status = inb(COM1 + 5);
    // 0xFF means there is no serial port.
    (status != 0xFF && status & 1 == 1).then(|| inb(COM1))
}

fn serial_write(b: u8) {
    for _ in 0..100_000 {
        if inb(COM1 + 5) & 0x20 != 0 {
            break;
        }
    }
    outb(COM1, b);
}

impl Console {
    pub fn clear(&mut self) {
        (self.x, self.y) = (0, 0);
        self.cells = [[b' '; MAX_COLS]; MAX_ROWS];
        if let Some(f) = &self.fb {
            for i in 0..f.stride * f.height {
                // SAFETY: inside the picture, whose size the firmware gave.
                unsafe { f.base.add(i).write_volatile(0) };
            }
        }
    }

    fn draw(&self, x: usize, y: usize) {
        let Some(f) = &self.fb else { return };
        let glyph = BASIC_LEGACY[(self.cells[y][x] & 0x7F) as usize];
        for py in 0..CELL_H {
            for px in 0..CELL_W {
                let on = glyph[py / 2] >> px & 1 == 1;
                let at = (y * CELL_H + py) * f.stride + x * CELL_W + px;
                // SAFETY: `x` and `y` are inside the text's grid, which `init` made to fit the
                // picture.
                unsafe { f.base.add(at).write_volatile(if on { 0x00D0D0D0 } else { 0 }) };
            }
        }
    }

    fn newline(&mut self) {
        self.x = 0;
        if self.y + 1 < self.rows {
            self.y += 1;
            return;
        }
        // Reading video memory is slow, so compare text and redraw what changed.
        for y in 0..self.rows {
            let next = if y + 1 < self.rows { self.cells[y + 1] } else { [b' '; MAX_COLS] };
            let old = core::mem::replace(&mut self.cells[y], next);
            for x in 0..self.cols {
                if old[x] != next[x] {
                    self.draw(x, y);
                }
            }
        }
    }

    fn put(&mut self, b: u8) {
        if b == b'\n' {
            serial_write(b'\r');
        }
        serial_write(b);
        self.put_screen(b);
    }

    fn put_screen(&mut self, b: u8) {
        if !self.on_screen || self.cols == 0 || self.rows == 0 {
            return;
        }
        match b {
            b'\n' => self.newline(),
            b'\r' => self.x = 0,
            8 => self.x = self.x.saturating_sub(1),
            _ => {
                if self.x == self.cols {
                    self.newline();
                }
                self.cells[self.y][self.x] = b;
                self.draw(self.x, self.y);
                self.x += 1;
            }
        }
    }

    fn show_prompt(&mut self) {
        for i in 0..self.prompt_len {
            self.put(self.prompt[i]);
        }
        self.write_bytes_of_line();
    }

    fn write_bytes_of_line(&mut self) {
        if self.hidden {
            return;
        }
        for i in 0..self.len {
            let b = self.line[i];
            if b.is_ascii() { self.put(b) } else { serial_write(b) }
        }
    }

    pub fn start_line(&mut self, prompt: &str) {
        let n = prompt.len().min(PROMPT_MAX);
        self.prompt[..n].copy_from_slice(&prompt.as_bytes()[..n]);
        (self.len, self.prompt_len, self.escape) = (0, n, 0);
        self.prompting = true;
        self.show_prompt();
    }

    /// Bytes as they are on the serial line, and as far as possible on the screen.
    pub fn write_bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            if b.is_ascii() {
                self.put(b);
            } else {
                serial_write(b);
                if b & 0xC0 != 0x80 {
                    self.put_screen(b'?');
                }
            }
        }
    }

    /// Feed one typed byte. Returns the finished line when Enter is pressed, or
    /// `None` in it for Ctrl+C.
    pub fn edit(&mut self, b: u8) -> Option<Option<alloc::vec::Vec<u8>>> {
        // Keys such as the arrows send ESC [ and a letter. They do nothing here.
        let escape = self.escape;
        self.escape = match (escape, b) {
            (_, 27) => 1,
            (1, b'[' | b'O') => 2,
            (2, 0x40..=0x7E) | (1, _) => 0,
            (e, _) => e,
        };
        if escape > 0 || b == 27 {
            return None;
        }
        match b {
            b'\r' | b'\n' => {
                self.prompting = false;
                self.put(b'\n');
                return Some(Some(self.line[..self.len].to_vec()));
            }
            3 => {
                self.prompting = false;
                let _ = self.write_str("^C\n");
                return Some(None);
            }
            8 | 127 if self.len > 0 => {
                // A whole character of UTF-8.
                while self.len > 0 {
                    self.len -= 1;
                    if self.line[self.len] & 0xC0 != 0x80 {
                        break;
                    }
                }
                if !self.hidden {
                    for c in [8, b' ', 8] {
                        self.put(c);
                    }
                }
            }
            128.. if self.len < LINE_MAX => {
                self.line[self.len] = b;
                self.len += 1;
                if !self.hidden {
                    serial_write(b);
                }
            }
            32..=126 if self.len < LINE_MAX => {
                self.line[self.len] = b;
                self.len += 1;
                if !self.hidden {
                    self.put(b);
                }
            }
            _ => {}
        }
        None
    }

    /// Print a message above the line being typed.
    fn log(&mut self, args: fmt::Arguments) {
        if self.prompting {
            self.put(b'\r');
            for _ in 0..self.prompt_len + if self.hidden { 0 } else { self.len } {
                self.put(b' ');
            }
            self.put(b'\r');
        }
        let _ = self.write_fmt(args);
        self.put(b'\n');
        if self.prompting {
            self.show_prompt();
        }
    }
}

impl Write for Console {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for c in s.chars() {
            self.put(if c.is_ascii() { c as u8 } else { b'?' });
        }
        Ok(())
    }
}

pub fn print(args: fmt::Arguments) {
    CONSOLE.with(|c| {
        let _ = c.write_fmt(args);
    });
}

pub fn log(args: fmt::Arguments) {
    let text = Text::new(args);
    CONSOLE.with(|c| {
        c.messages[c.message_count % MESSAGES] = text;
        c.message_count += 1;
        c.log(args);
    });
}

#[macro_export]
macro_rules! println {
    ($($t:tt)*) => { $crate::console::print(format_args!("{}\n", format_args!($($t)*))) };
}

#[macro_export]
macro_rules! log {
    ($($t:tt)*) => { $crate::console::log(format_args!($($t)*)) };
}
