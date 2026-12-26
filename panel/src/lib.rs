//! Windows for sandboxed apps. An app describes its whole window each time as a list
//! of cards; IronMind compares it with the last one and draws it in the user's theme.
//! There are no colours, positions or fonts: an app chooses a meaning, the system the look.
//!
//! ```no_run
//! let mut notes: Vec<String> = Vec::new();
//! let mut draft = String::new();
//! panel::run("Notes", |ui| {
//!     ui.card("New note", |c| {
//!         let entered = c.field("Write something", &mut draft);
//!         if c.button("Add") || entered {
//!             notes.push(core::mem::take(&mut draft));
//!         }
//!     });
//!     ui.card("All notes", |c| notes.iter().for_each(|n| c.text(n)));
//! });
//! ```
#![cfg_attr(not(test), no_std)]
extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

/// Limits of one list. The system refuses longer ones.
pub const MAX_BYTES: usize = 64 << 10;
pub const MAX_ITEMS: usize = 512;
pub const MAX_TEXT: usize = 16 << 10;
const MAGIC: &[u8; 4] = b"IMP1";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Tone {
    #[default]
    Plain,
    Good,
    Warn,
    Bad,
    /// A model is at work.
    Mind,
}

/// One thing in a window. Cards and rows hold what follows up to their `End`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Card(String),
    Row,
    End,
    Text(String),
    Chip(String, Tone),
    /// A label, how much, and the most there can be.
    Meter(String, u64, u64),
    /// What to write there, and what is written.
    Field(String, String),
    Button(String),
    /// Text that grows at its end.
    Stream(String),
}

/// What a person did, with the number of the item in the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Press(usize),
    /// The field has this text now.
    Edit(usize, String),
    /// Enter in a field.
    Enter(usize),
    /// The window was closed.
    Close,
}

fn put_text(out: &mut Vec<u8>, t: &str) {
    // Cut between characters, never inside one.
    let mut end = t.len().min(MAX_TEXT);
    while !t.is_char_boundary(end) {
        end -= 1;
    }
    out.extend((end as u16).to_le_bytes());
    out.extend(&t.as_bytes()[..end]);
}

/// Reads what `encode` wrote. Every length is checked: the list comes from an app.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (now, later) = (self.0.get(..n)?, &self.0[n..]);
        self.0 = later;
        Some(now)
    }
    fn byte(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }
    fn u16(&mut self) -> Option<usize> {
        self.take(2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize)
    }
    fn u64(&mut self) -> Option<u64> {
        self.take(8).map(|b| b.iter().rev().fold(0, |n, &b| n << 8 | b as u64))
    }
    fn text(&mut self) -> Option<String> {
        let n = self.u16().filter(|&n| n <= MAX_TEXT)?;
        core::str::from_utf8(self.take(n)?).ok().map(String::from)
    }
}

pub fn encode(title: &str, items: &[Item]) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    put_text(&mut out, title);
    for item in items {
        match item {
            Item::Card(t) => (out.push(1), put_text(&mut out, t)).1,
            Item::Row => out.push(2),
            Item::End => out.push(3),
            Item::Text(t) => (out.push(4), put_text(&mut out, t)).1,
            Item::Chip(t, tone) => (out.extend([5, *tone as u8]), put_text(&mut out, t)).1,
            Item::Meter(t, value, most) => {
                out.push(6);
                put_text(&mut out, t);
                out.extend(value.to_le_bytes());
                out.extend(most.to_le_bytes());
            }
            Item::Field(hint, t) => (out.push(7), put_text(&mut out, hint), put_text(&mut out, t)).2,
            Item::Button(t) => (out.push(8), put_text(&mut out, t)).1,
            Item::Stream(t) => (out.push(9), put_text(&mut out, t)).1,
        }
    }
    out
}

/// The title and the items of a list, or why it is refused.
pub fn decode(list: &[u8]) -> Result<(String, Vec<Item>), &'static str> {
    if list.len() > MAX_BYTES {
        return Err("the list is longer than 64 KB");
    }
    let damaged = "the list is damaged";
    let mut r = Reader(list.strip_prefix(MAGIC).ok_or(damaged)?);
    let title = r.text().ok_or(damaged)?;
    // What is open around the next item: a card, a row, or a row in a card.
    let (mut items, mut card, mut row) = (Vec::new(), false, false);
    while let Some(kind) = r.byte() {
        if items.len() == MAX_ITEMS {
            return Err("the list has more than 512 items");
        }
        let item = (|| {
            Some(match kind {
                1 => Item::Card(r.text()?),
                2 => Item::Row,
                3 => Item::End,
                4 => Item::Text(r.text()?),
                5 => {
                    let tone = [Tone::Plain, Tone::Good, Tone::Warn, Tone::Bad, Tone::Mind].get(r.byte()? as usize).copied()?;
                    Item::Chip(r.text()?, tone)
                }
                6 => Item::Meter(r.text()?, r.u64()?, r.u64()?),
                7 => Item::Field(r.text()?, r.text()?),
                8 => Item::Button(r.text()?),
                9 => Item::Stream(r.text()?),
                _ => return None,
            })
        })();
        let item = item.ok_or(damaged)?;
        match item {
            Item::Card(_) if card || row => return Err("a card lies inside something"),
            Item::Row if row => return Err("a row lies inside a row"),
            Item::Card(_) => card = true,
            Item::Row => row = true,
            Item::End if row => row = false,
            Item::End if card => card = false,
            Item::End => return Err("something ends that did not begin"),
            _ => {}
        }
        items.push(item);
    }
    if card || row {
        return Err("something does not end");
    }
    Ok((title, items))
}

impl Event {
    pub fn encode(&self) -> Vec<u8> {
        let (kind, i, text) = match self {
            Event::Close => (0, 0, ""),
            Event::Press(i) => (1, *i, ""),
            Event::Edit(i, t) => (2, *i, t.as_str()),
            Event::Enter(i) => (3, *i, ""),
        };
        let mut out = Vec::from([kind]);
        out.extend((i as u16).to_le_bytes());
        put_text(&mut out, text);
        out
    }

    pub fn decode(b: &[u8]) -> Option<Self> {
        let mut r = Reader(b);
        let (kind, i, text) = (r.byte()?, r.u16()?, r.text()?);
        Some(match kind {
            0 => Event::Close,
            1 => Event::Press(i),
            2 => Event::Edit(i, text),
            3 => Event::Enter(i),
            _ => return None,
        })
    }
}

/// The window while an app describes it.
#[derive(Default)]
pub struct Ui {
    items: Vec<Item>,
    event: Option<Event>,
}

impl Ui {
    /// The list that `describe` gives when `event` has happened.
    pub fn build(event: Option<Event>, describe: impl FnOnce(&mut Ui)) -> Vec<Item> {
        let mut ui = Ui { items: Vec::new(), event };
        describe(&mut ui);
        ui.items
    }

    pub fn card(&mut self, title: &str, f: impl FnOnce(&mut Ui)) {
        self.items.push(Item::Card(title.into()));
        f(self);
        self.items.push(Item::End);
    }
    /// Things beside each other.
    pub fn row(&mut self, f: impl FnOnce(&mut Ui)) {
        self.items.push(Item::Row);
        f(self);
        self.items.push(Item::End);
    }
    pub fn text(&mut self, t: &str) {
        self.items.push(Item::Text(t.into()));
    }
    pub fn stream(&mut self, t: &str) {
        self.items.push(Item::Stream(t.into()));
    }
    pub fn chip(&mut self, t: &str, tone: Tone) {
        self.items.push(Item::Chip(t.into(), tone));
    }
    pub fn meter(&mut self, t: &str, value: u64, most: u64) {
        self.items.push(Item::Meter(t.into(), value, most));
    }
    /// Whether it was just pressed.
    pub fn button(&mut self, t: &str) -> bool {
        self.items.push(Item::Button(t.into()));
        self.happened(Event::Press(self.items.len() - 1))
    }
    /// Text that a person can change. Whether Enter was just pressed in it.
    pub fn field(&mut self, hint: &str, text: &mut String) -> bool {
        let i = self.items.len();
        if matches!(&self.event, Some(Event::Edit(at, _)) if *at == i) {
            if let Some(Event::Edit(_, new)) = self.event.take() {
                *text = new;
            }
        }
        self.items.push(Item::Field(hint.into(), text.clone()));
        self.happened(Event::Enter(i))
    }
    fn happened(&mut self, e: Event) -> bool {
        let yes = self.event.as_ref() == Some(&e);
        if yes {
            self.event = None;
        }
        yes
    }
}

#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "ui")]
extern "C" {
    fn show(list: *const u8, len: usize) -> i32;
    fn wait(buffer: *mut u8, len: usize, ms: i32) -> i32;
}

/// Show the window until it is closed. `describe` runs after each thing a person
/// does: once with it, and once more for what the window looks like then.
#[cfg(target_arch = "wasm32")]
pub fn run(title: &str, mut describe: impl FnMut(&mut Ui)) {
    let mut buffer = alloc::vec![0u8; MAX_TEXT + 8];
    let mut event = None;
    loop {
        if event.is_some() {
            Ui::build(event.take(), &mut describe);
        }
        let list = encode(title, &Ui::build(None, &mut describe));
        // SAFETY: both calls only use the memory they are given here.
        let n = unsafe {
            if show(list.as_ptr(), list.len()) != 0 {
                return;
            }
            wait(buffer.as_mut_ptr(), buffer.len(), -1)
        };
        event = buffer.get(..n as usize).and_then(Event::decode);
        if matches!(event, None | Some(Event::Close)) {
            return;
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn run(_: &str, _: impl FnMut(&mut Ui)) {
    panic!("windows exist only on IronMind: build for wasm32-wasip1");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notes(event: Option<Event>, draft: &mut String, notes: &mut Vec<String>) -> Vec<Item> {
        Ui::build(event, |ui| {
            ui.card("New note", |c| {
                c.chip("sandboxed", Tone::Mind);
                let entered = c.field("Write something", draft);
                if c.button("Add") || entered {
                    notes.push(core::mem::take(draft));
                }
                c.row(|r| r.meter("Notes", notes.len() as u64, 100));
            });
            ui.card("All notes", |c| notes.iter().for_each(|n| c.text(n)));
        })
    }

    #[test]
    fn an_app_gets_what_a_person_does() {
        let (mut draft, mut list) = (String::new(), Vec::new());
        let items = notes(None, &mut draft, &mut list);
        assert_eq!(decode(&encode("Notes", &items)), Ok(("Notes".into(), items.clone())));
        let at = |f: fn(&Item) -> bool| items.iter().position(f).unwrap();
        let (field, button) = (at(|i| matches!(i, Item::Field(..))), at(|i| matches!(i, Item::Button(_))));
        for e in [Event::Edit(field, "شاي".into()), Event::Press(button), Event::Edit(field, "b".into()), Event::Enter(field)] {
            assert_eq!(Event::decode(&e.encode()), Some(e.clone()));
            notes(Some(e), &mut draft, &mut list);
        }
        assert_eq!((list, draft), (vec!["شاي".to_string(), "b".into()], String::new()));
    }

    #[test]
    fn broken_lists_are_refused() {
        let l = |items: &[Item]| decode(&encode("", items)).map(|_| ());
        assert!(l(&[Item::Card(String::new())]).is_err());
        assert!(l(&[Item::End]).is_err());
        assert!(l(&[Item::Row, Item::Row, Item::End, Item::End]).is_err());
        assert!(l(&[Item::Card(String::new()), Item::Card(String::new()), Item::End, Item::End]).is_err());
        assert!(l(&(0..514).map(|i| if i % 2 == 0 { Item::Row } else { Item::End }).collect::<Vec<_>>()).is_err());
        assert_eq!(l(&[Item::Card(String::new()), Item::Row, Item::End, Item::End, Item::Row, Item::End]), Ok(()));
    }

    /// Damaged lists never stop the reader, and a list it takes is within the limits.
    #[test]
    fn random_lists_do_no_harm() {
        let mut s = 7u64;
        let mut next = move || {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (s >> 33) as usize
        };
        let good = encode("T", &notes(None, &mut "x".into(), &mut vec!["one".into(), "two".into()]));
        let rounds = if cfg!(debug_assertions) { 20_000 } else { 1_000_000 };
        for _ in 0..rounds {
            let mut l = good.clone();
            for _ in 0..1 + next() % 4 {
                let i = next() % l.len();
                match next() % 3 {
                    0 => l[i] = next() as u8,
                    1 => l.truncate(i.max(1)),
                    _ => l.insert(i, next() as u8 % 12),
                }
            }
            if let Ok((_, items)) = decode(&l) {
                assert!(items.len() <= MAX_ITEMS);
            }
            let _ = Event::decode(&l[l.len().min(4)..]);
        }
    }
}
