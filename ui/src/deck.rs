//! The Agent Deck: who is working, and how the model is shared. The size of a card is
//! the agent's share of it, so arranging cards divides the machine.

use crate::arabic::tr;
use crate::canvas::{mix, Font, Rect};
use crate::chat::wrap;
use crate::desktop::{bytes, App, Action, Snapshot, Ui};
use crate::theme::theme;
use crate::{AgentCard, AgentOrder, AgentState, Key, System};
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

/// Smallest card.
const CELL: (i32, i32) = (210, 118);
const GAP: i32 = 10;
/// How long a stopped agent can come back.
const UNDO_MS: u64 = 5000;
const LINE: i32 = 18;

#[derive(Default)]
pub struct Deck {
    /// The card with the focus.
    at: usize,
    input: String,
    /// The whole answer of the card with the focus is shown.
    open: bool,
    /// This agent stops at that time.
    stopping: Option<(usize, u64)>,
    error: Option<String>,
    now: u64,
    /// First row of cards on screen, and columns and rows that fit.
    top: usize,
}

/// Where each card goes in a grid with `cols` columns, as (column, row, width,
/// height). A share of 2 is two cells wide, a share of 4 also two high.
fn pack(shares: &[u32], cols: usize) -> Vec<(usize, usize, usize, usize)> {
    let mut used: Vec<Vec<bool>> = Vec::new();
    let place = |share: &u32| {
        let w = if *share > 1 { 2.min(cols) } else { 1 };
        let h = if *share > 2 { 2 } else { 1 };
        for row in 0.. {
            while used.len() < row + h {
                used.push(vec![false; cols]);
            }
            let free = |col: usize| (row..row + h).all(|r| used[r][col..col + w].iter().all(|u| !u));
            if let Some(col) = (0..=cols - w).find(|&c| free(c)) {
                used[row..row + h].iter_mut().for_each(|r| r[col..col + w].fill(true));
                return (col, row, w, h);
            }
        }
        unreachable!()
    };
    shares.iter().map(place).collect()
}

impl Deck {
    /// Called a few times per second. Stops the agent whose time to come back is over.
    pub fn refresh(&mut self, cards: &[AgentCard], now: u64, sys: &mut impl System) {
        self.now = now;
        self.at = self.at.min(cards.len().saturating_sub(1));
        if let Some((i, _)) = self.stopping.filter(|s| s.1 <= now) {
            self.stopping = None;
            self.order(i, AgentOrder::Stop, sys);
        }
    }

    fn order(&mut self, i: usize, what: AgentOrder, sys: &mut impl System) {
        self.error = sys.agent(i, what).err();
    }

    /// `+`, `-`, space, `x` for stop and `u` for taking that back.
    fn act(&mut self, what: char, cards: &[AgentCard], sys: &mut impl System) {
        let i = self.at;
        let Some(c) = cards.get(i).filter(|c| c.state.active()) else { return };
        match what {
            '+' | '=' if c.share < 4 => self.order(i, AgentOrder::Share(c.share * 2), sys),
            '-' if c.share > 1 => self.order(i, AgentOrder::Share(c.share / 2), sys),
            ' ' if c.state == AgentState::Paused && self.stopping.is_none() => self.order(i, AgentOrder::Resume, sys),
            ' ' if c.state != AgentState::Paused => self.order(i, AgentOrder::Pause, sys),
            'x' if self.stopping.is_none() => {
                self.order(i, AgentOrder::Pause, sys);
                self.stopping = Some((i, self.now + UNDO_MS));
            }
            'u' | 'x' => {
                if let Some((i, _)) = self.stopping.take() {
                    self.order(i, AgentOrder::Resume, sys);
                }
            }
            _ => {}
        }
    }

    /// Start an agent. What was asked stays in the field if that fails.
    pub fn ask(&mut self, question: &str, cards: usize, sys: &mut impl System) {
        match sys.agent_ask(question.trim()) {
            Ok(()) => (self.error, self.at) = (None, cards),
            Err(e) => (self.error, self.input) = (Some(e), question.into()),
        }
    }

    pub fn key(&mut self, key: Key, cards: &[AgentCard], sys: &mut impl System) {
        let last = cards.len().saturating_sub(1);
        match key {
            Key::Char(c @ ('+' | '=' | '-' | ' ')) if self.input.is_empty() => self.act(c, cards, sys),
            Key::Char(c) if !c.is_control() && self.input.len() < 1000 => {
                self.open = false;
                self.input.push(c);
            }
            Key::Backspace => {
                self.input.pop();
            }
            Key::Enter if !self.input.trim().is_empty() => {
                let question = core::mem::take(&mut self.input);
                self.ask(&question, cards.len(), sys);
            }
            Key::Enter => self.open = !self.open && !cards.is_empty(),
            Key::Escape if self.open => self.open = false,
            Key::Escape => {
                self.input.clear();
                self.error = None;
            }
            Key::Delete => self.act('x', cards, sys),
            Key::Ctrl(b'z') => self.act('u', cards, sys),
            Key::Right | Key::Down | Key::Tab => self.at = (self.at + 1).min(last),
            Key::Left | Key::Up => self.at = self.at.saturating_sub(1),
            Key::Home => self.at = 0,
            Key::End => self.at = last,
            _ => {}
        }
    }

    pub fn click(&mut self, action: Action, cards: &[AgentCard], sys: &mut impl System) {
        match action {
            // A click on the card with the focus opens it.
            Action::Card(i) if i == self.at => self.open = !self.open,
            Action::Card(i) => self.at = i,
            Action::Agent(what) => self.act(what, cards, sys),
            _ => {}
        }
    }

    pub fn draw(&mut self, ui: &mut Ui, area: Rect, focused: bool, s: &Snapshot, model: &str) {
        let r = area.inset(14);
        let cards = &s.agents;
        let working = cards.iter().filter(|c| c.state.active()).count();
        let speed: u32 = cards.iter().filter(|c| c.state == AgentState::Working).map(|c| c.speed).sum();
        let title = if model.is_empty() { String::from(tr("No model is loaded")) } else { format!("{model} \u{b7} {working} {}", tr("at work")) };
        ui.canvas.text(r.x, r.y, &Font::Bold.fit(&title, r.w / 2), theme().text, Font::Bold);
        let numbers = format!("{}.{} tokens/s \u{b7} {} of {}", speed / 10, speed % 10, bytes(s.stats.pool_used as u64), bytes(s.stats.pool_size as u64));
        ui.canvas.text(r.right() - Font::Regular.width(&numbers), r.y, &numbers, theme().dim, Font::Regular);

        // Typing starts an agent.
        let field = Rect::new(r.x, r.bottom() - 34, r.w, 34);
        ui.canvas.round(field, 6, theme().well);
        ui.canvas.outline(field, 6, theme().faint, 256);
        let shown = tail(&self.input, field.w - 30);
        let end = ui.canvas.text(field.x + 12, field.y + 9, shown, theme().text, Font::Regular);
        if self.input.is_empty() {
            let hint = tr("Type a question to start an agent");
            ui.canvas.text(field.x + 18, field.y + 9, hint, theme().dim, Font::Regular);
        }
        if focused {
            ui.canvas.fill(Rect::new(end + 1, field.y + 9, 2, 16), theme().accent);
        }
        let mut view = Rect::new(r.x, r.y + 28, r.w, field.y - r.y - 28 - 26);
        let note = match (&self.error, self.stopping) {
            (Some(e), _) => (e.clone(), theme().red),
            (_, Some((i, at))) => (format!("agent {i} stops in {} s; Ctrl+Z brings it back", at.saturating_sub(self.now).div_ceil(1000)), theme().warn),
            _ => (String::from(tr("+ and - change the share, Space pauses, Delete stops, Enter opens")), theme().dim),
        };
        ui.canvas.text(r.x, view.bottom() + 6, &Font::Small.fit(&note.0, r.w), note.1, Font::Small);

        if model.is_empty() {
            ui.canvas.text(view.x, view.y + 8, tr("Agents share one model. Choose it first."), theme().dim, Font::Regular);
            ui.button(Rect::new(view.x, view.y + 36, 150, 32), "Choose a model", Action::Open(App::Chat), true);
            return;
        }
        if self.open && self.at < cards.len() {
            self.whole(ui, view, &cards[self.at]);
            return;
        }
        let cols = ((view.w + GAP) / (CELL.0 + GAP)).max(1) as usize;
        let rows = ((view.h + GAP) / (CELL.1 + GAP)).max(1) as usize;
        let wide = (view.w + GAP) / cols as i32;
        let high = (view.h + GAP) / rows as i32;
        let shares: Vec<u32> = cards.iter().map(|c| if c.state.active() { c.share } else { 1 }).collect();
        let places = pack(&shares, cols);
        if let Some((_, row, _, h)) = places.get(self.at) {
            self.top = self.top.clamp((row + h).saturating_sub(rows), *row);
        }
        view = view.inset(-3); // the outline of the focus
        for (i, ((col, row, w, h), c)) in places.iter().zip(cards).enumerate() {
            if *row + *h <= self.top || *row >= self.top + rows {
                continue;
            }
            let at = Rect::new(view.x + 3 + *col as i32 * wide, view.y + 3 + (*row as i32 - self.top as i32) * high, *w as i32 * wide - GAP, *h as i32 * high - GAP);
            let old = ui.canvas.clip;
            ui.canvas.clip = old.intersect(view);
            self.card(ui, at, i, c, speed, focused);
            ui.canvas.clip = old;
        }
    }

    fn card(&self, ui: &mut Ui, r: Rect, i: usize, c: &AgentCard, all: u32, focused: bool) {
        ui.canvas.round(r, 10, theme().card);
        // Heat: its part of the tokens right now.
        let part = if c.state == AgentState::Working { c.speed * 256 / all.max(1) } else { 0 };
        ui.canvas.fill(Rect::new(r.x + 10, r.y, r.w - 20, 2), mix(theme().line, theme().accent, part.min(256)));
        if i == self.at {
            ui.canvas.outline(r.inset(-2), 11, theme().accent, if focused { 256 } else { 120 });
            ui.canvas.outline(r.inset(-1), 11, theme().accent, if focused { 256 } else { 120 });
        }
        ui.hit(r, Action::Card(i));
        let x = r.x + 12;
        let share = format!("\u{d7}{}", c.share);
        ui.canvas.text(r.right() - 12 - Font::Bold.width(&share), r.y + 9, &share, theme().dim, Font::Bold);
        let color = match c.state {
            AgentState::Working => theme().cyan,
            AgentState::Stopped | AgentState::Full => theme().red,
            _ => theme().faint,
        };
        ui.canvas.disc((x + 4) * 16, (r.y + 17) * 16, 4 * 16, color);
        ui.canvas.text(x + 14, r.y + 9, &Font::Bold.fit(&c.question, r.w - 74), theme().text, Font::Bold);

        let foot = r.bottom() - 22;
        let selected = i == self.at && c.state.active();
        let words = format!("{} \u{b7} {}.{} tok/s \u{b7} {}", tr(c.state.name()), c.speed / 10, c.speed % 10, c.tokens);
        ui.canvas.text(x, foot, &Font::Small.fit(&words, r.w - 24 - if selected { 92 } else { 0 }), theme().dim, Font::Small);
        if selected {
            let pause = if c.state == AgentState::Paused { "\u{25b6}" } else { "||" };
            for (k, (label, what)) in [("-", '-'), ("+", '+'), (pause, ' '), ("\u{d7}", 'x')].into_iter().enumerate() {
                ui.button(Rect::new(r.right() - 98 + 23 * k as i32, foot - 4, 21, 20), label, Action::Agent(what), false);
            }
        }
        // The end of the answer.
        let room = (foot - 6 - (r.y + 30)) / LINE;
        let lines = lines(&c.answer, r.w - 24);
        for (k, l) in lines.iter().skip(lines.len().saturating_sub(room.max(0) as usize)).enumerate() {
            ui.canvas.text(x, r.y + 31 + k as i32 * LINE, l, theme().text, Font::Regular);
        }
    }

    fn whole(&self, ui: &mut Ui, r: Rect, c: &AgentCard) {
        ui.canvas.round(r, 10, theme().card);
        let r = r.inset(14);
        ui.canvas.text(r.x, r.y, &Font::Bold.fit(&c.question, r.w), theme().text, Font::Bold);
        let lines = lines(&c.answer, r.w);
        let room = ((r.h - 24) / LINE).max(0) as usize;
        for (k, l) in lines.iter().skip(lines.len().saturating_sub(room)).enumerate() {
            ui.canvas.text(r.x, r.y + 26 + k as i32 * LINE, l, theme().text, Font::Regular);
        }
    }
}

fn lines(answer: &[u8], room: i32) -> Vec<String> {
    let mut out = Vec::new();
    // The last character may not have arrived completely.
    let text = String::from_utf8_lossy(answer);
    for l in text.trim_end_matches('\u{FFFD}').trim_end().lines() {
        wrap(l, Font::Regular, room, &mut out);
    }
    out
}

/// The end of `s` that fits.
pub(crate) fn tail(s: &str, room: i32) -> &str {
    let mut from = s.len();
    let mut width = 0;
    for (i, c) in s.char_indices().rev() {
        width += Font::Regular.char_width(c);
        if width > room {
            break;
        }
        from = i;
    }
    &s[from..]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_fill_the_grid_without_covering_each_other() {
        for cols in 1..6 {
            let shares: Vec<u32> = (0..32).map(|i| [1, 4, 2, 1, 1][i * 7 % 5]).collect();
            let places = pack(&shares, cols);
            let mut used = alloc::collections::BTreeSet::new();
            for ((col, row, w, h), share) in places.iter().zip(&shares) {
                assert!(col + w <= cols);
                assert_eq!(w * h, if cols > 1 { *share as usize } else { 1 + (*share == 4) as usize });
                for x in *col..col + w {
                    for y in *row..row + h {
                        assert!(used.insert((x, y)), "covered twice");
                    }
                }
            }
        }
    }

    #[test]
    fn only_the_end_of_a_long_question_shows() {
        assert_eq!(tail("abc", 1000), "abc");
        assert!(tail("aaaaaaaaaaaaaaaaaaaaaaaab", 40).ends_with("ab"));
        assert_eq!(tail("\u{633}\u{644}\u{627}\u{645}", 0), "");
    }
}
