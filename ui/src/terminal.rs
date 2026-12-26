//! The terminal app: a window onto the shell, with colors, line editing, history,
//! suggestions, Tab completion and highlighting of what is typed.

use crate::theme::{paint, theme, DARK};
use crate::arabic;
use crate::canvas::{Color, Font, Rect};
use crate::desktop::{Action, Ui};
use crate::{Key, ShellState, System};
use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;

const MAX_LINES: usize = 3000;
const MAX_INPUT: usize = 4000;
const LINE_HEIGHT: i32 = 19;
const PAD: i32 = 14;
const MAX_HISTORY: usize = 500;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Style {
    fg: Color,
    bg: Option<Color>,
    bold: bool,
}

const PLAIN: Style = Style { fg: paint::TERM_TEXT, bg: None, bold: false };

fn style(fg: Color, bold: bool) -> Style {
    Style { fg, bg: None, bold }
}

/// The 256 colors of xterm.
fn color256(n: u8) -> Color {
    match n {
        0..=15 => paint::TERM[n as usize],
        16..=231 => {
            let level = |v: u8| if v == 0 { 0 } else { 55 + 40 * v as u32 };
            let n = n - 16;
            level(n / 36) << 16 | level(n / 6 % 6) << 8 | level(n % 6)
        }
        _ => {
            let v = 8 + 10 * (n - 232) as u32;
            v << 16 | v << 8 | v
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Cell {
    c: char,
    /// Index into the list of styles.
    style: u8,
}

pub struct Terminal {
    lines: VecDeque<Vec<Cell>>,
    /// Output after the last line end.
    current: Vec<Cell>,
    col: usize,
    styles: Vec<Style>,
    style: Style,
    /// Bytes of an unfinished escape sequence or character.
    pending: Vec<u8>,
    pub(crate) input: Vec<char>,
    cursor: usize,
    history: Vec<String>,
    /// Position while browsing history. Equal to its length when not browsing.
    recall: usize,
    /// What was typed before browsing history.
    draft: Vec<char>,
    /// Rows scrolled up from the bottom.
    scroll: usize,
    state: ShellState,
    /// Characters per row and rows, as last drawn.
    cols: usize,
    rows: usize,
    /// A sum over each row as last drawn, and one over what concerns them all.
    drawn: Vec<u64>,
    area: Rect,
    /// (row, column) on the screen where the mouse went down, and where it is.
    mark: Option<((usize, usize), (usize, usize))>,
    /// Lines typed so far, counting those that are gone, where each command stands.
    commands: VecDeque<usize>,
    /// Lines that are gone.
    gone: usize,
}

/// Words that the shell itself understands, after which a command follows.
const KEYWORDS: [&str; 13] = ["if", "then", "else", "elif", "fi", "for", "in", "while", "until", "do", "done", "!", "{"];

impl Terminal {
    pub fn new() -> Self {
        let mut t = Terminal {
            lines: VecDeque::new(),
            current: Vec::new(),
            col: 0,
            styles: Vec::from([PLAIN]),
            style: PLAIN,
            pending: Vec::new(),
            input: Vec::new(),
            cursor: 0,
            history: Vec::new(),
            recall: 0,
            draft: Vec::new(),
            scroll: 0,
            state: ShellState { folder: "/".into(), ..ShellState::default() },
            cols: 80,
            rows: 20,
            drawn: Vec::new(),
            area: Rect::default(),
            mark: None,
            commands: VecDeque::new(),
            gone: 0,
        };
        let intro = alloc::format!(
            "\x1b[1;38;5;208mIronMind shell\x1b[0m \x1b[2m- \x1b[0m{} commands like cd, ls, grep and pipes, all in Rust.\n",
            sh::COMMANDS.len()
        );
        t.feed(intro.as_bytes());
        t.feed(b"Type \x1b[36mhelp\x1b[0m for the list, \x1b[36mneofetch\x1b[0m for this system, Tab to complete.\n\n");
        t
    }

    fn style_index(&mut self, s: Style) -> u8 {
        if let Some(i) = self.styles.iter().position(|x| *x == s) {
            return i as u8;
        }
        if self.styles.len() < 256 {
            self.styles.push(s);
            return (self.styles.len() - 1) as u8;
        }
        0
    }

    fn cells(&mut self, text: &str, s: Style) -> Vec<Cell> {
        let style = self.style_index(s);
        text.chars().map(|c| Cell { c, style }).collect()
    }

    fn push_line(&mut self, line: Vec<Cell>) {
        if self.lines.len() == MAX_LINES {
            self.lines.pop_front();
            self.gone += 1;
        }
        self.lines.push_back(line);
    }

    fn newline(&mut self) {
        let line = core::mem::take(&mut self.current);
        self.push_line(line);
        self.col = 0;
    }

    fn clear(&mut self) {
        self.gone += self.lines.len();
        self.lines.clear();
        self.current.clear();
        self.mark = None;
        (self.col, self.scroll) = (0, 0);
    }

    fn put(&mut self, c: char) {
        let cell = Cell { c, style: self.style_index(self.style) };
        if self.col < self.current.len() {
            self.current[self.col] = cell;
        } else {
            self.current.resize(self.col, Cell { c: ' ', style: 0 });
            self.current.push(cell);
        }
        self.col += 1;
        if self.col >= 2000 {
            self.newline();
        }
    }

    /// Show output of the shell: UTF-8 with color codes.
    pub fn feed(&mut self, bytes: &[u8]) {
        let mut data = core::mem::take(&mut self.pending);
        data.extend_from_slice(bytes);
        let mut i = 0;
        while i < data.len() {
            let b = data[i];
            match b {
                0x1B => {
                    let Some(&kind) = data.get(i + 1) else { break };
                    if kind != b'[' {
                        i += 2;
                        continue;
                    }
                    let Some(end) = data[i + 2..].iter().position(|b| (0x40..=0x7E).contains(b)) else {
                        if data.len() - i > 64 {
                            i += 2; // not a sequence after all
                            continue;
                        }
                        break;
                    };
                    let params = core::str::from_utf8(&data[i + 2..i + 2 + end]).unwrap_or("");
                    let params: String = params.into();
                    self.escape(&params, data[i + 2 + end]);
                    i += end + 3;
                    continue;
                }
                b'\n' => self.newline(),
                b'\r' => self.col = 0,
                b'\t' => {
                    for _ in 0..8 - self.col % 8 {
                        self.put(' ');
                    }
                }
                8 => self.col = self.col.saturating_sub(1),
                0..=31 | 127 => {}
                0..=127 => self.put(b as char),
                _ => {
                    let len = match b {
                        0xC0..=0xDF => 2,
                        0xE0..=0xEF => 3,
                        0xF0..=0xF7 => 4,
                        _ => 1,
                    };
                    if i + len > data.len() {
                        break;
                    }
                    let c = core::str::from_utf8(&data[i..i + len]).ok().and_then(|s| s.chars().next());
                    self.put(c.unwrap_or('\u{FFFD}'));
                    i += if c.is_some() { len } else { 1 };
                    continue;
                }
            }
            i += 1;
        }
        self.pending = data[i..].to_vec();
    }

    fn escape(&mut self, params: &str, kind: u8) {
        match kind {
            b'm' => self.sgr(params),
            b'J' if params == "2" || params == "3" => self.clear(),
            b'K' => self.current.truncate(self.col),
            _ => {}
        }
    }

    /// Colors and weight.
    fn sgr(&mut self, params: &str) {
        let list: Vec<u32> = params.split(';').map(|p| p.parse().unwrap_or(0)).collect();
        let mut i = 0;
        while i < list.len() {
            let s = &mut self.style;
            match list[i] {
                0 => *s = PLAIN,
                1 => s.bold = true,
                2 => s.fg = paint::TERM[8],
                22 => s.bold = false,
                7 => (s.fg, s.bg) = (paint::TERM_INVERSE, Some(s.fg)),
                n @ 30..=37 => s.fg = paint::TERM[n as usize - 30],
                n @ 90..=97 => s.fg = paint::TERM[n as usize - 82],
                n @ 40..=47 => s.bg = Some(paint::TERM[n as usize - 40]),
                n @ 100..=107 => s.bg = Some(paint::TERM[n as usize - 92]),
                39 => s.fg = PLAIN.fg,
                49 => s.bg = None,
                n @ (38 | 48) => {
                    let color = match list.get(i + 1) {
                        Some(5) => {
                            i += 2;
                            list.get(i).map(|v| color256(*v as u8))
                        }
                        Some(2) => {
                            i += 4;
                            let part = |k: usize| list.get(i + k - 2).copied().unwrap_or(0).min(255);
                            Some(part(0) << 16 | part(1) << 8 | part(2))
                        }
                        _ => None,
                    };
                    if let Some(color) = color {
                        if n == 38 {
                            s.fg = color;
                        } else {
                            s.bg = Some(color);
                        }
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }

    /// A system message.
    pub fn message(&mut self, text: &str) {
        for line in text.lines() {
            let cells = self.cells(line, style(DARK.teal, false));
            self.push_line(cells);
        }
    }

    /// The prompt, as cells.
    fn prompt(&mut self) -> Vec<Cell> {
        if self.state.more {
            return self.cells("  \u{276F} ", style(paint::TERM[8], true));
        }
        let folder = self.state.folder.clone();
        let badge = match self.state.user.as_str() {
            "" | "root" => String::from(" ironmind "),
            user => alloc::format!(" {user}@ironmind "),
        };
        let mut out = self.cells(&badge, Style { fg: DARK.on_accent, bg: Some(DARK.accent), bold: true });
        out.extend(self.cells(&alloc::format!(" {folder} "), Style { fg: paint::TERM[14], bg: Some(paint::TERM_FOLDER), bold: true }));
        out.extend(self.cells(" \u{276F} ", style(DARK.accent, true)));
        out
    }

    /// The typed text, colored by meaning.
    fn highlight(&mut self, text: &[char]) -> Vec<Cell> {
        let command = style(paint::TERM[2], true);
        let unknown = style(paint::TERM[1], false);
        let keyword = style(paint::TERM[5], true);
        let string = style(paint::TERM[3], false);
        let var = style(paint::TERM[13], false);
        let op = style(paint::TERM[6], true);
        let flag = style(paint::TERM[12], false);
        let mut out = Vec::with_capacity(text.len());
        let mut expect = true;
        let mut i = 0;
        while i < text.len() {
            let c = text[i];
            let start = i;
            let s = match c {
                ' ' | '\t' => {
                    i += 1;
                    PLAIN
                }
                '\'' | '"' | '`' => {
                    i += 1;
                    while i < text.len() && text[i] != c {
                        i += 1 + (text[i] == '\\' && c != '\'') as usize;
                    }
                    i = (i + 1).min(text.len());
                    expect = false;
                    string
                }
                '$' => {
                    i += 1;
                    let open = text.get(i).copied();
                    if matches!(open, Some('{' | '(')) {
                        let close = if open == Some('{') { '}' } else { ')' };
                        while i < text.len() && text[i] != close {
                            i += 1;
                        }
                        i = (i + 1).min(text.len());
                    } else {
                        while i < text.len() && (text[i].is_alphanumeric() || "_?#@*!".contains(text[i])) {
                            i += 1;
                            if !text[i - 1].is_alphanumeric() && text[i - 1] != '_' {
                                break;
                            }
                        }
                    }
                    expect = false;
                    var
                }
                '|' | ';' | '&' | '>' | '<' | '(' | ')' => {
                    while i < text.len() && "|;&><()".contains(text[i]) {
                        i += 1;
                    }
                    expect = !matches!(c, '>' | '<' | ')');
                    op
                }
                '#' if expect || text.get(i.wrapping_sub(1)) == Some(&' ') => {
                    i = text.len();
                    style(paint::TERM[8], false)
                }
                _ => {
                    while i < text.len() && !" \t'\"`$|;&><()".contains(text[i]) {
                        i += 1;
                    }
                    let word: String = text[start..i].iter().collect();
                    if expect {
                        if KEYWORDS.contains(&word.as_str()) {
                            keyword
                        } else if word.contains('=') && sh::is_name(word.split('=').next().unwrap_or("")) {
                            var
                        } else {
                            expect = false;
                            if sh::is_command(&word) || ["ll", "la"].contains(&word.as_str()) || word.contains('/') {
                                command
                            } else {
                                unknown
                            }
                        }
                    } else if word.starts_with('-') {
                        flag
                    } else {
                        PLAIN
                    }
                }
            };
            let style = self.style_index(s);
            out.extend(text[start..i].iter().map(|&c| Cell { c, style }));
        }
        out
    }

    /// The rest of an earlier command that starts with what is typed.
    fn suggestion(&self) -> Option<Vec<char>> {
        if self.input.is_empty() || self.cursor != self.input.len() {
            return None;
        }
        let typed: String = self.input.iter().collect();
        let earlier = self.history.iter().rev().find(|h| h.starts_with(&typed) && h.len() > typed.len())?;
        Some(earlier[typed.len()..].chars().collect())
    }

    /// The input line as it looks, and where its cursor is.
    fn input_cells(&mut self) -> (Vec<Cell>, usize) {
        let mut cells = self.prompt();
        let at = cells.len() + self.cursor;
        let input = self.input.clone();
        cells.extend(self.highlight(&input));
        if let Some(rest) = self.suggestion() {
            let ghost = self.style_index(style(paint::TERM_GHOST, false));
            cells.extend(rest.into_iter().map(|c| Cell { c, style: ghost }));
        }
        (cells, at)
    }

    fn set_input(&mut self, text: Vec<char>) {
        self.input = text;
        self.input.truncate(MAX_INPUT);
        self.cursor = self.input.len();
    }

    /// Show the typed line above, as it was typed.
    fn echo(&mut self, extra: &str) {
        let mut line = self.prompt();
        let input = self.input.clone();
        line.extend(self.highlight(&input));
        if !extra.is_empty() {
            line.extend(self.cells(extra, style(paint::TERM[8], false)));
        }
        if !self.current.is_empty() {
            self.newline();
        }
        self.push_line(line);
    }

    /// Run a command as if it were typed, for the buttons of other apps.
    pub fn run(&mut self, command: &str, sys: &mut impl System) {
        if self.state.running {
            self.message("The shell is busy. Press Ctrl+C in the terminal to stop what runs.");
            return;
        }
        let typed = core::mem::replace(&mut self.input, command.chars().collect());
        self.submit(sys);
        self.set_input(typed);
    }

    fn submit(&mut self, sys: &mut impl System) {
        self.commands.push_back(self.gone + self.lines.len() + !self.current.is_empty() as usize);
        if self.commands.len() > MAX_LINES {
            self.commands.pop_front();
        }
        self.echo("");
        let line: String = self.input.iter().collect();
        if !line.trim().is_empty() && self.history.last() != Some(&line) {
            if self.history.len() == MAX_HISTORY {
                self.history.remove(0);
            }
            self.history.push(line.clone());
        }
        self.recall = self.history.len();
        self.set_input(Vec::new());
        match sys.shell_send(&line, self.cols) {
            Ok(()) => self.state.running = true,
            Err(e) => self.message(&e),
        }
    }

    fn complete(&mut self, sys: &mut impl System) {
        let before: String = self.input[..self.cursor].iter().collect();
        let after: Vec<char> = self.input[self.cursor..].to_vec();
        let mut list = |p: &str| {
            let rows = sys.list(p).unwrap_or_default();
            rows.into_iter().map(|r| sh::Item { name: r.name, dir: r.dir, size: r.size, ..Default::default() }).collect()
        };
        let done = sh::complete(&before, &self.state.folder, &mut list);
        if done.line != before {
            let mut new: Vec<char> = done.line.chars().collect();
            self.cursor = new.len();
            new.extend(after);
            self.input = new;
            self.input.truncate(MAX_INPUT);
            self.cursor = self.cursor.min(self.input.len());
        } else if !done.options.is_empty() {
            self.echo("");
            let width = done.options.iter().map(|o| o.chars().count() + 2).max().unwrap_or(1);
            let per_row = (self.cols / width).max(1);
            let rows = done.options.len().div_ceil(per_row);
            for r in 0..rows {
                let mut text = String::new();
                for k in (r..done.options.len()).step_by(rows).take(per_row) {
                    let o = &done.options[k];
                    text += o;
                    text.extend(core::iter::repeat_n(' ', width - o.chars().count()));
                }
                let cells = self.cells(text.trim_end(), style(paint::TERM[14], false));
                self.push_line(cells);
            }
        }
    }

    pub fn key(&mut self, key: Key, clip: &mut String, sys: &mut impl System) {
        let page = self.rows.saturating_sub(2).max(1);
        self.mark = None;
        match key {
            Key::Held { arrow: crate::Arrow::Up, ctrl: true, .. } => return self.jump(true),
            Key::Held { arrow: crate::Arrow::Down, ctrl: true, .. } => return self.jump(false),
            Key::Ctrl(b'o') => {
                if let Some(text) = self.last_output() {
                    *clip = text;
                }
                return;
            }
            Key::PageUp => return self.scroll_by(page as i32),
            Key::PageDown => return self.scroll_by(-(page as i32)),
            Key::Ctrl(b'c') if self.state.running => {
                sys.shell_interrupt();
                return;
            }
            _ => {}
        }
        self.scroll = 0;
        let len = self.input.len();
        match key {
            Key::Char(c) if !c.is_control() && len < MAX_INPUT => {
                self.input.insert(self.cursor, c);
                self.cursor += 1;
            }
            // A password: never shown, never kept in the history.
            Key::Enter if self.state.running && self.state.secret => {
                let line: String = self.input.iter().collect();
                self.set_input(Vec::new());
                self.state.secret = false;
                if let Err(e) = sys.shell_answer(&line) {
                    self.message(&e);
                }
            }
            Key::Backspace if self.state.running && self.state.secret && self.cursor > 0 => {
                self.cursor -= 1;
                self.input.remove(self.cursor);
            }
            // While a command runs, typing goes on, but nothing else.
            _ if self.state.running => {}
            Key::Backspace if self.cursor > 0 => {
                self.cursor -= 1;
                self.input.remove(self.cursor);
            }
            Key::Delete if self.cursor < len => {
                self.input.remove(self.cursor);
            }
            Key::Left if self.cursor > 0 => self.cursor -= 1,
            Key::Right | Key::End | Key::Ctrl(b'e') | Key::Ctrl(b'f') if self.cursor == len => {
                if let Some(rest) = self.suggestion() {
                    self.input.extend(rest);
                    self.cursor = self.input.len();
                }
            }
            Key::Right | Key::Ctrl(b'f') => self.cursor += 1,
            Key::End | Key::Ctrl(b'e') => self.cursor = len,
            Key::Home | Key::Ctrl(b'a') => self.cursor = 0,
            Key::Ctrl(b'b') if self.cursor > 0 => self.cursor -= 1,
            Key::Up | Key::Ctrl(b'p') if self.recall > 0 => {
                if self.recall == self.history.len() {
                    self.draft = self.input.clone();
                }
                self.recall -= 1;
                self.set_input(self.history[self.recall].chars().collect());
            }
            Key::Down | Key::Ctrl(b'n') if self.recall < self.history.len() => {
                self.recall += 1;
                let next = match self.history.get(self.recall) {
                    Some(h) => h.chars().collect(),
                    None => core::mem::take(&mut self.draft),
                };
                self.set_input(next);
            }
            Key::Tab => self.complete(sys),
            Key::Enter => self.submit(sys),
            Key::Ctrl(b'c') => {
                self.echo("^C");
                self.set_input(Vec::new());
                self.recall = self.history.len();
                if self.state.more {
                    self.state.more = false;
                    sys.shell_interrupt();
                }
            }
            Key::Ctrl(b'l') => self.clear(),
            Key::Ctrl(b'v') => {
                // Line ends would run what was pasted before it could be read.
                let text = clip.chars().map(|c| if c.is_control() { ' ' } else { c }).take(MAX_INPUT.saturating_sub(len));
                let new: Vec<char> = text.collect();
                self.cursor += new.len();
                let at = self.cursor - new.len();
                self.input.splice(at..at, new);
            }
            Key::Ctrl(b'u') => {
                self.input.drain(..self.cursor);
                self.cursor = 0;
            }
            Key::Ctrl(b'k') => self.input.truncate(self.cursor),
            Key::Ctrl(b'w') => {
                let mut start = self.cursor;
                while start > 0 && self.input[start - 1] == ' ' {
                    start -= 1;
                }
                while start > 0 && self.input[start - 1] != ' ' {
                    start -= 1;
                }
                self.input.drain(start..self.cursor);
                self.cursor = start;
            }
            Key::Ctrl(b'd') if self.input.is_empty() => {
                self.input = "exit".chars().collect();
                self.submit(sys);
            }
            _ => {}
        }
    }

    fn cell_at(&self, (x, y): (i32, i32)) -> (usize, usize) {
        let inner = Self::inner(self.area);
        let row = ((y - inner.y) / LINE_HEIGHT).clamp(0, self.rows as i32 - 1);
        let col = (x - inner.x + Font::Mono.advance() / 2) / Font::Mono.advance();
        (row as usize, col.clamp(0, self.cols as i32) as usize)
    }

    /// The mouse went down here: text is marked from now on.
    pub fn press(&mut self, mouse: (i32, i32)) {
        let at = self.cell_at(mouse);
        self.mark = Some((at, at));
    }

    pub fn point(&mut self, mouse: (i32, i32)) {
        let at = self.cell_at(mouse);
        if let Some(m) = &mut self.mark {
            m.1 = at;
        }
    }

    fn mark_in_order(&self) -> Option<((usize, usize), (usize, usize))> {
        self.mark.filter(|(a, b)| a != b).map(|(a, b)| (a.min(b), a.max(b)))
    }

    /// The marked text, if there is any.
    pub fn marked(&mut self) -> Option<String> {
        let (from, to) = self.mark_in_order()?;
        let (input, at) = self.typed();
        let first = self.arrange(self.area, &input, at);
        let (rows, _) = self.on_screen(first, &input, at);
        let part = |r: usize| {
            let cells = rows.get(r).copied().unwrap_or(&[]);
            let start = if r == from.0 { from.1.min(cells.len()) } else { 0 };
            let end = if r == to.0 { to.1.min(cells.len()) } else { cells.len() };
            cells[start..end.max(start)].iter().map(|c| c.c).collect::<String>()
        };
        Some((from.0..=to.0).map(|r| String::from(part(r).trim_end())).collect::<Vec<_>>().join("\n"))
    }

    /// What the last command printed.
    fn last_output(&self) -> Option<String> {
        let start = (self.commands.back()? + 1).checked_sub(self.gone)?;
        let lines = self.lines.iter().skip(start);
        let text: Vec<String> = lines.map(|l| l.iter().map(|c| c.c).collect::<String>()).collect();
        (!text.is_empty()).then(|| text.join("\n"))
    }

    /// Bring the command before the first row, or the one after it, to the top.
    fn jump(&mut self, back: bool) {
        let rows_of = |len: usize| len.div_ceil(self.cols).max(1);
        let below = |line: usize| self.lines.iter().skip(line).map(|l| rows_of(l.len())).sum::<usize>() + 1;
        let starts = self.commands.iter().filter_map(|c| c.checked_sub(self.gone)).filter(|c| *c < self.lines.len());
        // How far up each command would have to be to stand in the first row.
        let places = starts.map(|c| below(c).saturating_sub(self.rows));
        self.scroll = if back { places.filter(|p| *p > self.scroll).min().unwrap_or(self.scroll) } else { places.filter(|p| *p < self.scroll).max().unwrap_or(0) };
    }

    pub fn scroll_by(&mut self, rows: i32) {
        self.mark = None;
        self.scroll = (self.scroll as i32 + rows).max(0) as usize;
    }

    /// Take what the shell wrote. Returns its state when there was news.
    pub fn poll(&mut self, sys: &mut impl System) -> Option<ShellState> {
        if !sys.shell_news() {
            return None;
        }
        let mut out = Vec::new();
        let state = sys.shell_take(&mut out);
        self.feed(&out);
        if !state.running && !self.current.is_empty() {
            // The prompt starts on a line of its own.
            self.newline();
        }
        self.state = ShellState { open: None, exit: false, ..state.clone() };
        if !out.is_empty() {
            self.scroll = 0;
        }
        Some(state)
    }

    /// What is typed, as cells, and where the cursor is in it.
    fn typed(&mut self) -> (Vec<Cell>, usize) {
        if self.state.running { (Vec::new(), 0) } else { self.input_cells() }
    }

    fn inner(area: Rect) -> Rect {
        Rect::new(area.x + PAD, area.y + PAD - 4, area.w - 2 * PAD, area.h - 2 * PAD + 4)
    }

    /// Fit the text into `area`, and return the first row to show.
    fn arrange(&mut self, area: Rect, input: &[Cell], at: usize) -> usize {
        let inner = Self::inner(area);
        let cols = (inner.w / Font::Mono.advance()).max(10) as usize;
        let fit = (inner.h / LINE_HEIGHT).max(1) as usize;
        (self.cols, self.rows) = (cols, fit);
        let rows_of = |len: usize| len.div_ceil(cols).max(1);
        let show_current = !self.current.is_empty();
        let total: usize = self.lines.iter().map(|l| rows_of(l.len())).sum::<usize>()
            + if show_current { rows_of(self.current.len()) } else { 0 }
            + if self.state.running { 0 } else { rows_of(input.len().max(at + 1)) };
        self.scroll = self.scroll.min(total.saturating_sub(fit));
        // The rows to draw, as pieces of lines: from the top, or ending at the bottom.
        total.saturating_sub(fit + self.scroll)
    }

    /// The rows on screen, and where the cursor is in them.
    fn on_screen<'a>(&'a self, first: usize, input: &'a [Cell], at: usize) -> (Vec<&'a [Cell]>, Option<(usize, usize)>) {
        let (cols, fit) = (self.cols, self.rows);
        let rows_of = |len: usize| len.div_ceil(cols).max(1);
        let show_current = !self.current.is_empty();
        let mut row = 0;
        let mut pieces: Vec<&[Cell]> = Vec::with_capacity(fit);
        let mut cursor_row = None;
        let all = self.lines.iter().map(|l| (l.as_slice(), false));
        let current = show_current.then_some((self.current.as_slice(), false));
        let typed = (!self.state.running).then_some((input, true));
        for (line, is_input) in all.chain(current).chain(typed) {
            let n = rows_of(if is_input { line.len().max(at + 1) } else { line.len() });
            if row + n <= first {
                row += n;
                continue;
            }
            for k in 0..n {
                if row >= first && pieces.len() < fit {
                    if is_input && at / cols == k {
                        cursor_row = Some((pieces.len(), at % cols));
                    }
                    let start = (k * cols).min(line.len());
                    pieces.push(&line[start..(start + cols).min(line.len())]);
                }
                row += 1;
            }
            if pieces.len() >= fit {
                break;
            }
        }
        (pieces, cursor_row)
    }

    /// One sum for each row, different when the row looks different.
    fn sums(&self, pieces: &[&[Cell]], cursor: Option<(usize, usize)>, focused: bool) -> Vec<u64> {
        let add = |sum: u64, v: u64| (sum.rotate_left(23) ^ v).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let row = |(r, cells): (usize, &&[Cell])| {
            let start = cursor.filter(|c| c.0 == r).map_or(1, |c| add(2, c.1 as u64));
            cells.iter().fold(start, |sum, cell| add(sum, (cell.c as u64) << 8 | cell.style as u64))
        };
        let mark = self.mark_in_order().map_or(0, |(a, b)| add(add(a.0 as u64, a.1 as u64), add(b.0 as u64, b.1 as u64)));
        let all = add(add(self.scroll as u64, focused as u64 | mark << 1), (self.cols << 32 | self.rows) as u64);
        pieces.iter().enumerate().map(row).chain([all]).collect()
    }

    /// The part of `area` that looks different from when it was last drawn.
    pub fn changed(&mut self, area: Rect, focused: bool) -> Rect {
        let (input, at) = self.typed();
        let first = self.arrange(area, &input, at);
        let (pieces, cursor) = self.on_screen(first, &input, at);
        let sums = self.sums(&pieces, cursor, focused);
        if sums.last() != self.drawn.last() {
            return area;
        }
        // The shorter one ends with the sum over all, which is no row.
        let rows = sums.len().max(self.drawn.len()) - 1;
        let row = |sums: &[u64], r: usize| if r + 1 < sums.len() { sums[r] } else { 0 };
        let differs = |r: &usize| row(&sums, *r) != row(&self.drawn, *r);
        let Some(top) = (0..rows).find(differs) else { return Rect::default() };
        let bottom = (0..rows).rfind(differs).unwrap_or(top) + 1;
        Rect::new(area.x, Self::inner(area).y + top as i32 * LINE_HEIGHT, area.w, (bottom - top) as i32 * LINE_HEIGHT)
    }

    pub fn draw(&mut self, ui: &mut Ui, area: Rect, focused: bool) {
        let font = Font::Mono;
        let advance = font.advance();
        let inner = Self::inner(area);
        self.area = area;
        ui.hit(area, Action::Text);
        let mark = self.mark_in_order();
        let (input, at) = self.typed();
        let first = self.arrange(area, &input, at);
        let (pieces, cursor_row) = self.on_screen(first, &input, at);
        let sums = self.sums(&pieces, cursor_row, focused);

        let c = &mut ui.canvas;
        let styles = &self.styles;
        c.clipped(area, |c| {
            // Programs choose their colours for a dark ground.
            if theme().name != DARK.name {
                c.fill(area, DARK.well);
            }
            let mut cursor_row = cursor_row;
            for (r, cells) in pieces.iter().enumerate() {
                let y = inner.y + r as i32 * LINE_HEIGHT;
                if y >= c.clip.bottom() || y + LINE_HEIGHT <= c.clip.y {
                    continue;
                }
                // Arabic rows: joined shapes, drawn in the order they are read.
                let arabic = cells.iter().any(|cell| ('\u{600}'..='\u{6FF}').contains(&cell.c)).then(|| {
                    arabic::display_cells(&cells.iter().map(|cell| cell.c).collect::<Vec<_>>())
                });
                if let (Some((shown, order)), Some((cr, col))) = (&arabic, cursor_row.as_mut()) {
                    if *cr == r {
                        *col = Self::cursor_place(order, shown, *col);
                    }
                }
                for place in 0..cells.len() {
                    let (ch, cell) = match &arabic {
                        Some((shown, order)) => (shown[place], &cells[order[place]]),
                        None => (cells[place].c, &cells[place]),
                    };
                    let s = styles.get(cell.style as usize).copied().unwrap_or(PLAIN);
                    // A vowel mark goes over the letter before it.
                    let vowel = arabic.is_some() && place > 0 && ('\u{64B}'..='\u{652}').contains(&ch);
                    let x = inner.x + (place - vowel as usize) as i32 * advance;
                    if let Some(bg) = s.bg.filter(|_| !vowel) {
                        c.fill(Rect::new(x, y, advance, LINE_HEIGHT), bg);
                    }
                    if mark.is_some_and(|(a, b)| (r, place) >= a && (r, place) < b) {
                        c.fill(Rect::new(x, y, advance, LINE_HEIGHT), DARK.selected);
                    }
                    if ch != ' ' {
                        let mut buf = [0; 4];
                        c.text(x, y, ch.encode_utf8(&mut buf), s.fg, if s.bold { Font::MonoBold } else { font });
                    }
                }
            }
            if let Some((r, col)) = cursor_row {
                let (x, y) = (inner.x + col as i32 * advance, inner.y + r as i32 * LINE_HEIGHT);
                if focused {
                    c.tint(Rect::new(x - 2, y, advance + 4, LINE_HEIGHT), DARK.accent, 50);
                    c.fill(Rect::new(x, y + 1, 2, LINE_HEIGHT - 2), DARK.accent);
                } else {
                    c.fill(Rect::new(x, y + LINE_HEIGHT - 2, advance, 2), DARK.line);
                }
            }
            if self.scroll > 0 {
                let note = alloc::format!(" {} more below ", self.scroll);
                let w = Font::Small.width(&note) + 12;
                let r = Rect::new(area.right() - w - 10, area.bottom() - 30, w, 22);
                c.round(r, 11, DARK.accent);
                c.text(r.x + 6, r.y + 3, &note, DARK.on_accent, Font::Small);
            }
        });
        self.drawn = sums;
    }

/// Where the cursor goes on a row drawn in reading order: before the character
/// it is at, on that character's reading side.
/// shortcut: one cursor bar on the left edge of a cell, so in Arabic it sits one cell
/// off from the exact spot between letters; draw it on the right edge if users mind.
pub fn cursor_place(order: &[usize], shown: &[char], col: usize) -> usize {
    let at = |i: usize| order.iter().position(|&o| o == i);
    match at(col) {
        Some(p) => p,
        // At the end: right after the last character, which in Arabic is to its left.
        None => match col.checked_sub(1).and_then(at) {
            Some(p) if arabic::has_arabic(shown[p].encode_utf8(&mut [0; 4])) => p,
            Some(p) => p + 1,
            None => col,
        },
    }
}

    #[cfg(test)]
    pub fn contents(&self) -> String {
        let text = |l: &Vec<Cell>| l.iter().map(|c| c.c).collect::<String>();
        let mut all: Vec<String> = self.lines.iter().map(text).collect();
        all.push(text(&self.current));
        all.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_and_line_ends_are_understood() {
        let mut t = Terminal::new();
        t.clear();
        t.feed(b"a\x1b[1;31mred\x1b[0m b\r\nnext\ttab\x1b[2");
        t.feed(b"Jafter \xe4\xbd");
        t.feed(b"\xa0 done\x1b[38;5;208mx\x1b[48;2;1;2;3my");
        assert_eq!(t.contents(), "after \u{4f60} donexy");
        let red = t.style_index(style(paint::TERM[1], true));
        assert!(red > 0);
        t.feed(b"\n12345\rab\n");
        assert_eq!(t.contents(), "after \u{4f60} donexy\nab345\n");
    }

    #[test]
    fn typing_is_colored_by_meaning() {
        let mut t = Terminal::new();
        let colors = |t: &mut Terminal, text: &str| {
            let chars: Vec<char> = text.chars().collect();
            let cells = t.highlight(&chars);
            cells.iter().map(|c| t.styles[c.style as usize].fg).collect::<Vec<_>>()
        };
        let got = colors(&mut t, "ls -l | nope 'x' $HOME");
        assert_eq!(got[0], paint::TERM[2]);
        assert_eq!(got[3], paint::TERM[12]);
        assert_eq!(got[6], paint::TERM[6]);
        assert_eq!(got[8], paint::TERM[1]);
        assert_eq!(got[13], paint::TERM[3]);
        assert_eq!(got[17], paint::TERM[13]);
        assert_eq!(colors(&mut t, "x=1 if true")[4], paint::TERM[5]);
    }
}
