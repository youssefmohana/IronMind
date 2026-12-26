//! The chat window: pick a language model, then talk to it.

use crate::theme::theme;
use crate::canvas::{Font, Rect};
use crate::desktop::{Action, Ui};
use crate::files::file_size;
use crate::{Chat, ChatState, FileRow, Key, System};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

const FOLDER: &str = "/models";
const LINE: i32 = 18;
const GAP: i32 = 10;
const PAD: i32 = 8;
const MAX_INPUT: usize = 1000;

pub struct ChatApp {
    input: String,
    models: Vec<FileRow>,
    /// Bytes each needs, so that a file is looked into once.
    needs: Vec<(String, u64, usize)>,
    /// Bytes a job can get.
    room: usize,
    /// How fast each last was, in tenths of a token per second.
    speeds: Vec<(String, u32)>,
    error: Option<String>,
    /// Pixels scrolled up from the end.
    scroll: i32,
}

#[derive(Clone, Copy, PartialEq)]
enum Style {
    Question,
    Answer,
    Code,
    Note,
}

impl Style {
    fn font(self) -> Font {
        if self == Style::Code { Font::Mono } else { Font::Regular }
    }
}

/// Some lines that are drawn together.
struct Block {
    style: Style,
    lines: Vec<String>,
}

impl Block {
    fn height(&self) -> i32 {
        let pad = if matches!(self.style, Style::Question | Style::Code) { 2 * PAD } else { 0 };
        self.lines.len() as i32 * LINE + pad
    }
}

/// Break a line between words so that it fits into `room` pixels.
pub(crate) fn wrap(line: &str, font: Font, room: i32, out: &mut Vec<String>) {
    let (mut now, mut len) = (String::new(), 0);
    for word in line.split_inclusive(' ') {
        let visible = font.width(word.trim_end_matches(' '));
        if len > 0 && len + visible > room {
            out.push(core::mem::take(&mut now));
            len = 0;
        }
        for c in word.chars() {
            let w = font.char_width(c);
            if len + w > room && len > 0 {
                if c == ' ' {
                    continue;
                }
                out.push(core::mem::take(&mut now));
                len = 0;
            }
            now.push(c);
            len += w;
        }
    }
    out.push(now);
}

fn layout(chat: &Chat, room: i32) -> Vec<Block> {
    let mut blocks: Vec<Block> = Vec::new();
    for (kind, bytes) in chat.parts() {
        let text = String::from_utf8_lossy(bytes).replace('\t', "    ");
        // The last character may not have arrived completely.
        let text = text.trim_end_matches('\u{FFFD}').trim_end();
        let (style, room) = match kind {
            Chat::QUESTION => (Style::Question, room * 3 / 4),
            Chat::NOTE => (Style::Note, room),
            _ => (Style::Answer, room),
        };
        let mut code = false;
        let mut lines = Vec::new();
        for line in text.trim_start_matches('\n').lines() {
            let fence = style == Style::Answer && line.trim_start().starts_with("```");
            let paragraph = style == Style::Answer && !code && line.trim().is_empty();
            if fence || paragraph {
                let style = if code { Style::Code } else { style };
                if !lines.is_empty() {
                    blocks.push(Block { style, lines: core::mem::take(&mut lines) });
                }
                code ^= fence;
            } else {
                let (font, room) = if code { (Style::Code.font(), room - 24) } else { (style.font(), room) };
                wrap(line, font, room, &mut lines);
            }
        }
        if !lines.is_empty() {
            blocks.push(Block { style: if code { Style::Code } else { style }, lines });
        }
    }
    blocks
}

fn draw_block(ui: &mut Ui, r: Rect, b: &Block) {
    let font = b.style.font();
    let (mut x, mut y, mut color) = (r.x, r.y, theme().text);
    match b.style {
        Style::Question => {
            let w = b.lines.iter().map(|l| font.width(l)).max().unwrap_or(0) + 24;
            let bubble = Rect::new(r.right() - w, r.y, w, r.h);
            ui.canvas.round(bubble, 10, theme().button);
            (x, y) = (bubble.x + 12, y + PAD);
        }
        Style::Code => {
            ui.canvas.round(r, 6, theme().well);
            (x, y, color) = (x + 12, y + PAD, theme().number);
        }
        Style::Note => color = theme().dim,
        Style::Answer => {}
    }
    for line in &b.lines {
        if y + LINE > ui.canvas.clip.y && y < ui.canvas.clip.bottom() {
            ui.canvas.text(x, y + 1, line, color, font);
        }
        y += LINE;
    }
}

impl ChatApp {
    pub fn new() -> Self {
        ChatApp { input: String::new(), models: Vec::new(), needs: Vec::new(), room: 0, speeds: Vec::new(), error: None, scroll: 0 }
    }

    /// `ended` tells why the model ended, if it did.
    pub fn refresh(&mut self, chat: &Chat, ended: String, sys: &impl System) {
        if chat.state != ChatState::Off {
            if chat.speed > 0 {
                self.speeds.retain(|s| s.0 != chat.model());
                self.speeds.push((chat.model().into(), chat.speed));
            }
            return;
        }
        if self.error.is_none() && !ended.is_empty() {
            self.error = Some(ended);
        }
        self.models = sys.list(FOLDER).unwrap_or_default();
        self.models.retain(|f| !f.dir && f.name.ends_with(".gguf"));
        self.needs.retain(|n| self.models.iter().any(|m| m.name == n.0 && m.size == n.1));
        for m in &self.models {
            if self.needs.iter().any(|n| n.0 == m.name) {
                continue;
            }
            let Some((needs, room)) = sys.model_needs(&format!("{FOLDER}/{}", m.name)) else { continue };
            self.needs.push((m.name.clone(), m.size, needs));
            self.room = room;
        }
    }

    fn send(&mut self, sys: &mut impl System) {
        if self.input.trim().is_empty() {
            return;
        }
        match sys.chat_ask(&self.input) {
            Ok(()) => {
                self.input.clear();
                self.error = None;
                self.scroll = 0;
            }
            Err(e) => self.error = Some(e),
        }
    }

    pub fn key(&mut self, key: Key, chat: &Chat, sys: &mut impl System) {
        match key {
            Key::Char(c) if self.input.len() < MAX_INPUT && !c.is_control() => self.input.push(c),
            Key::Backspace => {
                self.input.pop();
            }
            // What was typed stays until the model can take it.
            Key::Enter if chat.state == ChatState::Ready => self.send(sys),
            Key::Escape if matches!(chat.state, ChatState::Reading(_) | ChatState::Writing) => sys.chat_stop(),
            // Drawing keeps the position within the conversation.
            Key::Up => self.scroll += 2 * LINE,
            Key::Down => self.scroll -= 2 * LINE,
            Key::PageUp => self.scroll += 14 * LINE,
            Key::PageDown => self.scroll -= 14 * LINE,
            _ => {}
        }
        self.scroll = self.scroll.max(0);
    }

    pub fn click(&mut self, action: Action, sys: &mut impl System) {
        match action {
            Action::LoadModel(i) => {
                if let Some(m) = self.models.get(i) {
                    self.error = sys.chat_load(&format!("{FOLDER}/{}", m.name)).err();
                    self.scroll = 0;
                }
            }
            Action::Send => self.send(sys),
            Action::StopAnswer => sys.chat_stop(),
            Action::NewChat => {
                sys.chat_forget();
                self.error = None;
                self.scroll = 0;
            }
            _ => {}
        }
    }

    pub fn draw(&mut self, ui: &mut Ui, area: Rect, focused: bool, chat: &Chat) {
        let r = area.inset(16);
        if chat.state == ChatState::Off {
            self.draw_models(ui, r);
            return;
        }

        // Who you are talking to.
        ui.button(Rect::new(r.right() - 76, r.y, 76, 30), "Unload", Action::Kill(chat.job), false);
        ui.button(Rect::new(r.right() - 172, r.y, 88, 30), "New chat", Action::NewChat, false);
        let room = r.w - 190;
        ui.canvas.text(r.x, r.y - 2, &Font::Bold.fit(chat.model(), room), theme().text, Font::Bold);
        let (status, progress) = match chat.state {
            ChatState::Waiting => ("Waiting for free memory".to_string(), 0),
            ChatState::Loading(p) => (format!("Loading, {p}%"), p),
            ChatState::Reading(p) => (format!("Reading your message, {p}%"), p),
            ChatState::Writing => (format!("Writing, {}.{} tokens/s", chat.speed / 10, chat.speed % 10), 0),
            _ => (format!("Ready, {} of {} tokens used", chat.tokens, chat.limit), 0),
        };
        ui.canvas.text(r.x, r.y + 17, &Font::Regular.fit(&status, room), theme().dim, Font::Regular);
        let line = Rect::new(r.x, r.y + 42, r.w, 2);
        ui.canvas.fill(line, theme().line);
        ui.canvas.fill(Rect::new(line.x, line.y, line.w * progress as i32 / 100, line.h), theme().accent);

        // The input line, showing its end when it is too long.
        let field = Rect::new(r.x, r.bottom() - 36, r.w - 84, 36);
        ui.canvas.round(field, 8, theme().well);
        let mut shown = self.input.as_str();
        while Font::Regular.width(shown) > field.w - 30 {
            shown = &shown[1..]; // always plain ASCII
        }
        let (tx, ty) = (field.x + 12, field.y + 10);
        if self.input.is_empty() {
            let hint = if chat.state == ChatState::Ready { "Type a message" } else { "The model is busy" };
            ui.canvas.text(tx + if focused { 6 } else { 0 }, ty, hint, theme().dim, Font::Regular);
        }
        let end = ui.canvas.text(tx, ty, shown, theme().text, Font::Regular);
        if focused {
            ui.canvas.fill(Rect::new(end + 1, ty, 2, 16), theme().accent);
        }
        let button = Rect::new(r.right() - 76, field.y, 76, 36);
        if matches!(chat.state, ChatState::Reading(_) | ChatState::Writing) {
            ui.button(button, "Stop", Action::StopAnswer, false);
        } else {
            ui.button(button, "Send", Action::Send, chat.state == ChatState::Ready);
        }

        let mut view = Rect::new(r.x, line.bottom() + 8, r.w, field.y - line.bottom() - 16);
        if let Some(e) = &self.error {
            view.h -= 22;
            ui.canvas.text(r.x, view.bottom() + 6, e, theme().red, Font::Regular);
        }
        let blocks = layout(chat, view.w);
        let total: i32 = blocks.iter().map(|b| b.height() + GAP).sum();
        self.scroll = self.scroll.clamp(0, (total - view.h).max(0));
        let mut y = view.y + (view.h - total).min(0) + self.scroll;
        let old = ui.canvas.clip;
        ui.canvas.clip = old.intersect(view);
        for b in &blocks {
            let place = Rect::new(view.x, y, view.w, b.height());
            if place.bottom() > view.y && place.y < view.bottom() {
                draw_block(ui, place, b);
            }
            y = place.bottom() + GAP;
        }
        ui.canvas.clip = old;
    }

    fn draw_models(&self, ui: &mut Ui, r: Rect) {
        ui.canvas.text(r.x, r.y, "Choose a model", theme().text, Font::Large);
        let mut y = r.y + 34;
        let mut say = |ui: &mut Ui, text: &str, color| {
            let mut lines = Vec::new();
            wrap(text, Font::Regular, r.w, &mut lines);
            for l in lines {
                ui.canvas.text(r.x, y, &l, color, Font::Regular);
                y += LINE + 2;
            }
            y += 6;
        };
        if self.models.is_empty() {
            say(ui, "There are no models on the disk yet. Shut down IronMind, then copy a Qwen2.5 model in GGUF format from your computer:", theme().dim);
            say(ui, "./disk.sh disk.img put model.gguf /models/model.gguf", theme().accent);
        } else {
            say(ui, "The model runs on this machine. Nothing you type leaves it.", theme().dim);
        }
        if let Some(e) = &self.error {
            say(ui, e, theme().red);
        }
        for (i, m) in self.models.iter().enumerate() {
            let row = Rect::new(r.x, y, r.w, 54);
            if row.bottom() > r.bottom() {
                break;
            }
            ui.canvas.round(row, 8, theme().well);
            let size = file_size(m.size);
            let button = Rect::new(row.right() - 72, row.y + 12, 64, 30);
            let sx = button.x - 14 - Font::Regular.width(&size);
            let name = Font::Regular.fit(&m.name, sx - row.x - 24);
            ui.canvas.text(row.x + 12, row.y + 10, &name, theme().text, Font::Regular);
            if let Some((_, _, needs)) = self.needs.iter().find(|n| n.0 == m.name) {
                let fits = *needs <= self.room;
                let mut note = if fits { format!("fits, {} MB stay free", (self.room - needs) >> 20) } else { format!("needs {} MB more memory", (needs - self.room).div_ceil(1 << 20)) };
                if let Some((_, s)) = self.speeds.iter().find(|s| s.0 == m.name) {
                    note += &format!("   last {}.{} tokens/s", s / 10, s % 10);
                }
                ui.canvas.text(row.x + 12, row.y + 30, &Font::Small.fit(&note, sx - row.x - 24), if fits { theme().teal } else { theme().warn }, Font::Small);
            }
            ui.canvas.text(sx, row.y + 18, &size, theme().dim, Font::Regular);
            ui.button(button, "Load", Action::LoadModel(i), i == 0);
            y += 62;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_break_between_words() {
        let go = |s: &str, cols| {
            let mut out = Vec::new();
            wrap(s, Font::Mono, cols * Font::Mono.advance(), &mut out);
            out.iter().map(|l| l.trim_end().to_string()).collect::<Vec<_>>()
        };
        assert_eq!(go("one two three", 7), ["one two", "three"]);
        assert_eq!(go("one two three", 8), ["one two", "three"]);
        assert_eq!(go("abcdefgh ij", 3), ["abc", "def", "gh", "ij"]);
        assert_eq!(go("", 3), [""]);
        assert_eq!(go("    x = 1", 20), ["    x = 1"]);
    }

    #[test]
    fn code_is_set_apart() {
        let mut c = Chat::EMPTY;
        c.begin(Chat::QUESTION);
        c.push(b"code?");
        c.begin(Chat::ANSWER);
        c.push(b"Sure:\n```rust\nfn f() {\n\n}\n```\nDone.\n\nBye \xF0\x9F");
        let blocks = layout(&c, 400);
        let seen: Vec<(u8, String)> = blocks.iter().map(|b| (b.style as u8, b.lines.join("|"))).collect();
        let want = [(0, "code?"), (1, "Sure:"), (2, "fn f() {||}"), (1, "Done."), (1, "Bye ")];
        assert_eq!(seen.len(), want.len());
        for ((style, text), (s, t)) in seen.iter().zip(want) {
            assert_eq!((*style, text.trim_end()), (s, t.trim_end()));
        }
    }
}
