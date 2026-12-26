//! The window of a sandboxed app. The app says what is in it (see the `panel` crate);
//! this gives each thing a place, draws it, and turns keys and clicks into events.
//! An app never draws by itself and never sees keys that belong to other windows.

use crate::canvas::{Font, Rect};
use crate::chat::wrap;
use crate::desktop::{Action, Ui};
use crate::theme::theme;
use crate::{Key, System};
use alloc::string::String;
use alloc::vec::Vec;
use panel::{Event, Item, Tone};

const GAP: i32 = 8;
const LINE: i32 = 18;
const EDGE: i32 = 12;
/// Lines of a stream that show: its end.
const STREAM: i32 = 12;
/// How long what is typed shows although the app has something else.
const ECHO_MS: u64 = 1000;

#[derive(Default)]
pub struct Panel {
    /// 0 for a window that no app has.
    pub job: u32,
    version: u64,
    pub title: String,
    items: Vec<Item>,
    /// The item that keys go to.
    focus: Option<usize>,
    /// What was typed in a field, until the app shows it too.
    echo: Option<(usize, String, u64)>,
    now: u64,
    scroll: i32,
    /// Height of everything, and of the window, when last drawn.
    height: (i32, i32),
}

fn natural(item: &Item) -> Option<i32> {
    match item {
        Item::Chip(t, _) => Some(Font::Small.width(t) + 20),
        Item::Button(t) => Some((Font::Bold.width(t) + 28).max(72)),
        _ => None,
    }
}

fn high(item: &Item, w: i32) -> i32 {
    match item {
        Item::Text(t) => {
            let mut lines = Vec::new();
            t.lines().for_each(|l| wrap(l, Font::Regular, w, &mut lines));
            lines.len().max(1) as i32 * LINE
        }
        Item::Chip(..) => 22,
        Item::Meter(..) => 34,
        Item::Field(..) => 34,
        Item::Button(_) => 32,
        Item::Stream(_) => STREAM * LINE + 16,
        Item::Card(_) | Item::Row | Item::End => 0,
    }
}

/// A place for each item, for a window `w` wide, from (0, 0) on. `End` has none.
/// The list is well formed: cards hold rows, and rows hold single things.
fn places(items: &[Item], w: i32) -> (Vec<Rect>, i32) {
    let mut out: Vec<Rect> = alloc::vec![Rect::default(); items.len()];
    let (mut left, mut width, mut y) = (0, w.max(1), 0);
    let (mut card, mut i) = (None, 0);
    while i < items.len() {
        match &items[i] {
            Item::Card(t) => {
                card = Some(i);
                out[i] = Rect::new(0, y, w, 0);
                (left, width) = (EDGE, (w - 2 * EDGE).max(1));
                y += if t.is_empty() { EDGE } else { EDGE + 24 };
            }
            Item::End => {
                // Only a card: the end of a row is skipped below.
                if let Some(c) = card.take() {
                    y += EDGE - GAP;
                    out[c].h = y - out[c].y;
                    y += GAP;
                }
                (left, width) = (0, w.max(1));
            }
            Item::Row => {
                let end = items[i..].iter().position(|t| *t == Item::End).map_or(items.len(), |n| i + n);
                let inside = &items[i + 1..end];
                let fixed: i32 = inside.iter().filter_map(natural).sum();
                let wide = inside.iter().filter(|t| natural(t).is_none()).count() as i32;
                let gaps = GAP * (inside.len() as i32 - 1).max(0);
                let share = ((width - fixed - gaps) / wide.max(1)).max(24);
                let (mut x, mut tallest) = (left, 0);
                for (k, t) in inside.iter().enumerate() {
                    let cell = natural(t).unwrap_or(share);
                    let h = high(t, cell);
                    out[i + 1 + k] = Rect::new(x, y, cell, h);
                    x += cell + GAP;
                    tallest = tallest.max(h);
                }
                for r in &mut out[i + 1..end] {
                    r.y += (tallest - r.h) / 2;
                }
                out[i] = Rect::new(left, y, width, tallest);
                y += tallest + GAP;
                i = end;
            }
            t => {
                let h = high(t, width);
                out[i] = Rect::new(left, y, natural(t).unwrap_or(width).min(width), h);
                y += h + GAP;
            }
        }
        i += 1;
    }
    (out, y)
}

impl Panel {
    /// Take what the app shows now. The kernel has checked it already.
    pub fn take(&mut self, job: u32, version: u64, list: &[u8]) {
        let Ok((title, items)) = panel::decode(list) else { return };
        if self.job != job {
            *self = Panel { job, now: self.now, ..Panel::default() };
        }
        (self.version, self.title, self.items) = (version, title, items);
        let takes = |i: &usize| matches!(self.items.get(*i), Some(Item::Field(..) | Item::Button(_)));
        self.focus = self.focus.filter(takes).or_else(|| (0..self.items.len()).find(takes));
        if let Some((i, text, _)) = &self.echo {
            if !matches!(self.items.get(*i), Some(Item::Field(_, t)) if t != text) {
                self.echo = None;
            }
        }
    }

    pub fn is(&self, job: u32, version: u64) -> bool {
        self.job == job && self.version == version
    }

    /// Whether something changes by itself.
    pub fn tick(&mut self, now: u64) {
        self.now = now;
        self.echo.take_if(|e| now > e.2 + ECHO_MS);
    }

    fn field(&self, i: usize) -> Option<&str> {
        match (&self.echo, self.items.get(i)) {
            (Some((e, text, _)), Some(Item::Field(..))) if *e == i => Some(text),
            (_, Some(Item::Field(_, text))) => Some(text),
            _ => None,
        }
    }

    fn move_focus(&mut self, back: bool) {
        let takes: Vec<usize> = (0..self.items.len()).filter(|&i| matches!(self.items[i], Item::Field(..) | Item::Button(_))).collect();
        let at = takes.iter().position(|i| Some(*i) == self.focus);
        let next = match (at, back) {
            (None, _) => 0,
            (Some(k), false) => (k + 1) % takes.len(),
            (Some(k), true) => (k + takes.len() - 1) % takes.len(),
        };
        self.focus = takes.get(next).copied();
    }

    pub fn key(&mut self, key: Key, sys: &mut impl System) {
        let event = match (key, self.focus) {
            (Key::Tab | Key::Down, _) => return self.move_focus(false),
            (Key::Up, _) => return self.move_focus(true),
            (Key::PageDown, _) => return self.wheel(-10),
            (Key::PageUp, _) => return self.wheel(10),
            (_, None) => return,
            (k, Some(i)) => match (k, self.field(i)) {
                (Key::Enter, Some(_)) => Event::Enter(i),
                (Key::Enter | Key::Char(' '), None) => Event::Press(i),
                (Key::Char(c), Some(t)) if !c.is_control() && t.len() < panel::MAX_TEXT - 4 => {
                    let mut t = String::from(t);
                    t.push(c);
                    self.echo = Some((i, t.clone(), self.now));
                    Event::Edit(i, t)
                }
                (Key::Backspace, Some(t)) => {
                    let mut t = String::from(t);
                    t.pop();
                    self.echo = Some((i, t.clone(), self.now));
                    Event::Edit(i, t)
                }
                _ => return,
            },
        };
        sys.guest_event(self.job, event.encode());
    }

    pub fn click(&mut self, action: Action, sys: &mut impl System) {
        let Action::Row(i) = action else { return };
        self.focus = Some(i);
        if matches!(self.items.get(i), Some(Item::Button(_))) {
            sys.guest_event(self.job, Event::Press(i).encode());
        }
    }

    pub fn wheel(&mut self, n: i32) {
        self.scroll = (self.scroll - n * 40).clamp(0, (self.height.0 - self.height.1).max(0));
    }

    pub fn draw(&mut self, ui: &mut Ui, area: Rect, focused: bool) {
        let r = area.inset(14);
        let (places, height) = places(&self.items, r.w);
        self.height = (height, r.h);
        self.scroll = self.scroll.clamp(0, (height - r.h).max(0));
        for (i, (item, p)) in self.items.iter().zip(places).enumerate() {
            let p = Rect::new(r.x + p.x, r.y + p.y - self.scroll, p.w, p.h);
            if p.intersect(area).is_empty() {
                continue;
            }
            let selected = focused && self.focus == Some(i);
            match item {
                Item::Card(t) => {
                    ui.canvas.round(p, 10, theme().card);
                    ui.canvas.text(p.x + EDGE, p.y + EDGE - 2, &Font::Bold.fit(t, p.w - 2 * EDGE), theme().text, Font::Bold);
                }
                Item::Row | Item::End => {}
                Item::Text(t) => {
                    let mut lines = Vec::new();
                    t.lines().for_each(|l| wrap(l, Font::Regular, p.w, &mut lines));
                    for (k, l) in lines.iter().enumerate() {
                        ui.canvas.text(p.x, p.y + k as i32 * LINE, l, theme().text, Font::Regular);
                    }
                }
                Item::Chip(t, tone) => {
                    let color = match tone {
                        Tone::Plain => theme().dim,
                        Tone::Good => theme().teal,
                        Tone::Warn => theme().warn,
                        Tone::Bad => theme().red,
                        Tone::Mind => theme().cyan,
                    };
                    ui.canvas.round_tint(p, 11, color, 40);
                    ui.canvas.outline(p, 11, color, 160);
                    ui.canvas.text(p.x + 10, p.y + 4, t, theme().text, Font::Small);
                }
                Item::Meter(t, value, most) => {
                    let part = if *most == 0 { 0 } else { (*value.min(most) as u128 * 100 / *most as u128) as i32 };
                    let text = alloc::format!("{part}%");
                    ui.canvas.text(p.x, p.y, &Font::Small.fit(t, p.w - 50), theme().dim, Font::Small);
                    ui.canvas.text(p.right() - Font::Small.width(&text), p.y, &text, theme().dim, Font::Small);
                    let bar = Rect::new(p.x, p.y + 20, p.w, 8);
                    ui.canvas.round(bar, 4, theme().well);
                    ui.canvas.round(Rect { w: bar.w * part / 100, ..bar }, 4, theme().accent);
                }
                Item::Field(hint, _) => {
                    let text = self.field(i).unwrap_or("");
                    ui.canvas.round(p, 6, theme().well);
                    ui.canvas.outline(p, 6, if selected { theme().accent } else { theme().faint }, 256);
                    let end = ui.canvas.text(p.x + 10, p.y + 9, crate::deck::tail(text, p.w - 24), theme().text, Font::Regular);
                    if text.is_empty() {
                        ui.canvas.text(p.x + 14, p.y + 9, &Font::Regular.fit(hint, p.w - 24), theme().dim, Font::Regular);
                    }
                    if selected {
                        ui.canvas.fill(Rect::new(end + 1, p.y + 9, 2, 16), theme().accent);
                    }
                    ui.hit(p, Action::Row(i));
                }
                Item::Button(t) => {
                    let fill = if ui.hovers(Action::Row(i)) { theme().button_hover } else { theme().button };
                    ui.canvas.round(p, 7, fill);
                    ui.canvas.text_center(p.x + p.w / 2, p.y + 8, &Font::Bold.fit(t, p.w - 8), theme().text, Font::Bold);
                    if selected {
                        ui.canvas.outline(p, 7, theme().accent, 256);
                    }
                    ui.hit(p, Action::Row(i));
                }
                Item::Stream(t) => {
                    ui.canvas.round(p, 6, theme().well);
                    let mut lines = Vec::new();
                    t.lines().for_each(|l| wrap(l, Font::Regular, p.w - 20, &mut lines));
                    for (k, l) in lines.iter().skip(lines.len().saturating_sub(STREAM as usize)).enumerate() {
                        ui.canvas.text(p.x + 10, p.y + 8 + k as i32 * LINE, l, theme().text, Font::Regular);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_covers_anything_and_all_of_it_fits_the_width() {
        let items = ::panel::Ui::build(None, |ui| {
            ui.text("A text that is long enough to need more than one line in a narrow window");
            ui.card("Numbers", |ui| {
                ui.meter("Memory", 3, 10);
                ui.row(|ui| {
                    ui.field("Name", &mut String::new());
                    ui.button("Save");
                    ui.chip("new", Tone::Good);
                });
                ui.button("Alone");
            });
            ui.card("", |ui| ui.stream("one\ntwo"));
            ui.row(|_| {});
        });
        for w in [1, 60, 240, 700] {
            let (places, height) = places(&items, w);
            let leaf = |i: usize| !matches!(items[i], Item::Card(_) | Item::Row | Item::End);
            for i in (0..items.len()).filter(|&i| leaf(i)) {
                assert!(places[i].bottom() <= height && (w < 240 || places[i].right() <= w), "{i} at {w}");
                for j in (0..i).filter(|&j| leaf(j)) {
                    assert!(places[i].intersect(places[j]).is_empty(), "{i} and {j} at {w}");
                }
            }
        }
        // A card surrounds what is in it.
        let (places, _) = places(&items, 400);
        assert!(places[1].y < places[2].y && places[1].bottom() > places[7].bottom());
    }
}
