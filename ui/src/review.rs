//! Review: changes that wait for a yes, file by file with their lines, and the keys to
//! take them or leave them out.

use crate::arabic::tr;
use crate::canvas::{Color, Font, Rect};
use crate::desktop::{Action, Ui};
use crate::theme::theme;
use crate::{ChangeRow, HeldRow, Key, System, Wondering};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use sh::compare::compare;

const ROW: i32 = 24;
const LINE: i32 = 18;
/// Largest file whose lines are compared, and the most memory for it, in bytes / 2.
const MAX_FILE: usize = 1 << 20;
const MAX_PAIRS: usize = 1 << 20;
/// Lines shown around a change.
const AROUND: usize = 3;
const MAX_LINES: usize = 20_000;

/// A row of the list on the left.
#[derive(Clone, PartialEq)]
enum Row {
    /// Changes that were made together.
    Set(u32, String, usize),
    File(u32, ChangeRow),
}

/// A line of the comparison: ' ', '+', '-' or '.' for some that are not shown.
type Line = (char, usize, String);

#[derive(Default)]
pub struct Review {
    sets: Vec<HeldRow>,
    rows: Vec<Row>,
    at: usize,
    /// Left out: these go when the rest is accepted.
    out: Vec<(u32, String)>,
    lines: Vec<Line>,
    /// First row and first line on screen.
    top: usize,
    scroll: usize,
    /// Lines that fit.
    visible: usize,
    /// The next X discards the whole set.
    sure: bool,
    status: Option<(bool, String)>,
    /// What the model says about the file, and the question it thinks about.
    notes: Option<String>,
    asked: Wondering,
}

/// Letters of a comparison that the model reads, and how long it may think.
const READS: usize = 2000;
const PATIENCE_MS: u64 = 30_000;

/// What `new` has that `old` had not, with some lines around.
fn differences(old: &[u8], new: &[u8]) -> Result<Vec<Line>, String> {
    if core::str::from_utf8(old).is_err() || core::str::from_utf8(new).is_err() {
        return Err("not a text file".into());
    }
    fn split(t: &[u8]) -> Vec<&[u8]> {
        let mut l: Vec<&[u8]> = t.split(|b| *b == b'\n').collect();
        if l.last().is_some_and(|l| l.is_empty()) {
            l.pop();
        }
        l
    }
    let (x, y) = (split(old), split(new));
    let parts = compare(&x, &y, MAX_PAIRS, || Ok(()))?;
    let text = |l: &[u8]| String::from_utf8_lossy(l).replace('\t', "    ");
    let mut out: Vec<Line> = Vec::new();
    // Up to this line of the new file, all is shown.
    let mut done = 0;
    for (i, p) in parts.iter().enumerate() {
        let from = p.new.start.saturating_sub(AROUND).max(done);
        if from > done {
            out.push(('.', from - done, String::new()));
        }
        out.extend((from..p.new.start).map(|k| (' ', k + 1, text(y[k]))));
        out.extend(p.old.clone().map(|k| ('-', k + 1, text(x[k]))));
        out.extend(p.new.clone().map(|k| ('+', k + 1, text(y[k]))));
        let next = parts.get(i + 1).map_or(y.len(), |n| n.new.start);
        done = (p.new.end + AROUND).min(next);
        out.extend((p.new.end..done).map(|k| (' ', k + 1, text(y[k]))));
        if out.len() > MAX_LINES {
            out.truncate(MAX_LINES);
            return Ok(out);
        }
    }
    if done < y.len() && !parts.is_empty() {
        out.push(('.', y.len() - done, String::new()));
    }
    Ok(out)
}

impl Review {
    /// Look at the held changes again if there are others than before.
    pub fn refresh(&mut self, sets: &[HeldRow], sys: &mut impl System) {
        if self.sets == sets {
            return;
        }
        let old = self.rows.get(self.at).cloned();
        self.sets = sets.into();
        // A new list, not `clear`: a program can hold thousands of changes, and their room
        // must not stay in the kernel's memory.
        self.rows = Vec::new();
        for s in sets {
            self.rows.push(Row::Set(s.id, s.name.clone(), s.changes));
            match sys.changes(s.id) {
                Ok(list) => self.rows.extend(list.into_iter().map(|c| Row::File(s.id, c))),
                Err(e) => self.status = Some((false, e)),
            }
        }
        self.out.retain(|(id, path)| self.rows.iter().any(|r| matches!(r, Row::File(i, c) if i == id && c.path == *path)));
        self.at = self.rows.iter().position(|r| Some(r) == old.as_ref()).unwrap_or(1).min(self.rows.len().saturating_sub(1));
        self.look(sys);
    }

    /// Read what differs in the chosen file.
    fn look(&mut self, sys: &mut impl System) {
        (self.lines, self.scroll, self.sure, self.notes) = (Vec::new(), 0, false, None);
        self.asked.stop();
        let Some(Row::File(id, c)) = self.rows.get(self.at) else { return };
        let side = |before: bool, size: Option<u64>| size.map_or(Ok(Vec::new()), |_| sys.read_held(*id, before, &c.path, MAX_FILE));
        let found = side(true, c.before).and_then(|a| Ok((a, side(false, c.after)?))).and_then(|(a, b)| differences(&a, &b));
        match found {
            Ok(l) if l.is_empty() && !c.dir => self.lines.push(('.', 0, "the same text, other owner or rights".into())),
            Ok(l) => self.lines = l,
            Err(e) => self.lines.push(('.', 0, e)),
        }
    }

    fn set(&self) -> Option<u32> {
        self.rows.get(self.at).map(|r| match r {
            Row::Set(id, ..) | Row::File(id, _) => *id,
        })
    }

    fn choose(&mut self, i: usize, sys: &mut impl System) {
        self.at = i.min(self.rows.len().saturating_sub(1));
        self.look(sys);
    }

    /// `a` accepts, `x` discards, a space leaves a file out or takes it back.
    fn act(&mut self, what: char, sys: &mut impl System) {
        let Some(id) = self.set() else { return };
        let sure = core::mem::take(&mut self.sure);
        self.status = None;
        let done: Result<String, String> = match (what, &self.rows[self.at]) {
            (' ', Row::File(_, c)) => {
                let this = (id, c.path.clone());
                match self.out.iter().position(|o| *o == this) {
                    Some(i) => drop(self.out.remove(i)),
                    None => self.out.push(this),
                }
                return;
            }
            ('a', _) => {
                let left: Vec<String> = self.out.iter().filter(|o| o.0 == id).map(|o| o.1.clone()).collect();
                left.iter().try_for_each(|p| sys.discard(id, Some(p))).and_then(|()| sys.accept(id)).map(|n| format!("Accepted {n}, left out {}", left.len()))
            }
            ('x', Row::File(_, c)) => sys.discard(id, Some(&c.path)).map(|()| format!("Discarded {}", c.path)),
            ('x', _) if !sure => {
                self.sure = true;
                self.status = Some((false, tr("X again discards all of them. This cannot be undone.").into()));
                return;
            }
            ('x', _) => sys.discard(id, None).map(|()| "Discarded".into()),
            _ => return,
        };
        self.status = Some(match done {
            Ok(m) => (true, m),
            Err(e) => (false, e),
        });
        let now = sys.held();
        self.refresh(&now, sys);
    }

    /// Let the model look for mistakes in the file on screen. It only makes remarks.
    fn ask(&mut self, sys: &mut impl System) {
        let mut text = String::from("Review this change to a file. Lines with + are new, lines with - are gone.\n```\n");
        for (sign, n, line) in self.lines.iter().filter(|l| l.0 != '.') {
            text += &format!("{n} {sign} {line}\n");
            if text.len() > READS {
                text.truncate(text.floor_char_boundary(READS));
                break;
            }
        }
        text += "\n```\nName at most two likely mistakes, each as: line number, then the reason. If there is none, say so.";
        self.notes = None;
        self.status = match self.asked.ask(&text, PATIENCE_MS, sys) {
            Ok(()) => Some((true, tr("The model reads it").into())),
            Err(e) => Some((false, e)),
        };
    }

    /// Take the model's notes, if they came. Whether something changed.
    pub fn poll(&mut self, sys: &mut impl System) -> bool {
        let Some(answer) = self.asked.poll(sys, |_| false) else { return false };
        self.status = None;
        match answer {
            Ok(text) => self.notes = Some(text),
            Err(e) => self.status = Some((false, e)),
        }
        true
    }

    /// Accept the set, then a line for the terminal that prepares its commit.
    fn commit(&mut self, sys: &mut impl System) -> Option<String> {
        let id = self.set()?;
        let files: Vec<String> = self.rows.iter().filter_map(|r| match r {
            Row::File(i, c) if *i == id && !c.dir && !self.out.iter().any(|o| o.0 == id && o.1 == c.path) => Some(format!("/{}", c.path.trim_start_matches('/'))),
            _ => None,
        }).collect();
        let root = files.first().and_then(|f| {
            f.match_indices('/').map(|(i, _)| &f[..i]).filter(|r| sys.list(&format!("{r}/.git")).is_ok()).last().map(String::from)
        });
        let Some(root) = root else {
            self.status = Some((false, tr("These files are in no Git project").into()));
            return None;
        };
        self.act('a', sys);
        if matches!(self.status, Some((false, _))) {
            return None;
        }
        let names: Vec<String> = files.iter().filter_map(|f| f.strip_prefix(&format!("{root}/"))).map(quote).collect();
        Some(format!("cd {} && git add {} && git commit", quote(&root), names.join(" ")))
    }

    /// Returns a line for the terminal.
    pub fn key(&mut self, key: Key, sys: &mut impl System) -> Option<String> {
        let most = self.lines.len().saturating_sub(self.visible);
        match key {
            Key::Char('?') => self.ask(sys),
            Key::Char('c' | 'C') => return self.commit(sys),
            Key::Char(c) => self.act(c.to_ascii_lowercase(), sys),
            Key::Delete => self.act('x', sys),
            Key::Up => self.choose(self.at.saturating_sub(1), sys),
            Key::Down => self.choose(self.at + 1, sys),
            Key::Right | Key::PageDown => self.scroll = (self.scroll + self.visible / 2).min(most),
            Key::Left | Key::PageUp => self.scroll = self.scroll.saturating_sub(self.visible / 2),
            Key::Home => self.scroll = 0,
            Key::End => self.scroll = most,
            _ => {}
        }
        None
    }

    pub fn wheel(&mut self, n: i32) {
        let most = self.lines.len().saturating_sub(self.visible) as i32;
        self.scroll = (self.scroll as i32 + 3 * n.signum()).clamp(0, most) as usize;
    }

    pub fn click(&mut self, action: Action, sys: &mut impl System) -> Option<String> {
        match action {
            Action::Row(i) => self.choose(i, sys),
            Action::Change('c') => return self.commit(sys),
            Action::Change('?') => self.ask(sys),
            Action::Change(what) => self.act(what, sys),
            _ => {}
        }
        None
    }

    pub fn draw(&mut self, ui: &mut Ui, area: Rect) {
        let r = area.inset(14);
        if self.rows.is_empty() {
            ui.canvas.text(r.x, r.y, tr("Nothing waits for you."), theme().text, Font::Large);
            let hint = tr("Put try in front of a command, and its changes to files wait here until you accept them.");
            ui.canvas.text(r.x, r.y + 34, &Font::Regular.fit(hint, r.w), theme().dim, Font::Regular);
            if let Some((_, s)) = &self.status {
                ui.canvas.text(r.x, r.y + 60, s, theme().teal, Font::Regular);
            }
            return;
        }
        let foot = r.bottom() - 32;
        for (k, (label, what)) in [("Accept", 'a'), ("Leave out", ' '), ("Discard", 'x'), ("Commit", 'c'), ("Notes", '?')].into_iter().enumerate() {
            ui.button(Rect::new(r.x + k as i32 * 98, foot, 90, 32), label, Action::Change(what), what == 'a');
        }
        let (good, note) = self.status.as_ref().map_or((true, tr("A accept, Space leave out, X discard, C commit, ? notes")), |(g, s)| (*g, s));
        let color = if self.status.is_none() { theme().dim } else if good { theme().teal } else { theme().red };
        ui.canvas.text(r.x + 500, foot + 8, &Font::Regular.fit(note, r.w - 500), color, Font::Regular);

        let list = Rect::new(r.x, r.y, (r.w * 2 / 5).min(300), foot - 10 - r.y);
        let rows = (list.h / ROW).max(1) as usize;
        self.top = self.top.clamp((self.at + 1).saturating_sub(rows), self.at);
        for (i, row) in self.rows.iter().enumerate().skip(self.top).take(rows) {
            let at = Rect::new(list.x, list.y + (i - self.top) as i32 * ROW, list.w, ROW);
            if i == self.at {
                ui.canvas.round(at, 6, theme().selected);
            }
            ui.hit(at, Action::Row(i));
            // The held edge: these changes are not in your files yet.
            for y in (at.y..at.bottom()).filter(|y| y / 4 % 2 == 0) {
                ui.canvas.fill(Rect::new(at.x + 3, y, 2, 1), theme().hold);
            }
            match row {
                Row::Set(id, name, n) => {
                    let n = format!("{n}");
                    let end = at.right() - 8 - Font::Small.width(&n);
                    ui.canvas.text(end, at.y + 5, &n, theme().hold, Font::Small);
                    ui.canvas.text(at.x + 12, at.y + 4, &Font::Bold.fit(&format!("{id} {name}"), end - at.x - 20), theme().text, Font::Bold);
                }
                Row::File(id, c) => {
                    let left = self.out.iter().any(|o| o.0 == *id && o.1 == c.path);
                    let (sign, color) = sign(c);
                    ui.canvas.text(at.x + 14, at.y + 4, if left { "\u{d7}" } else { sign }, if left { theme().faint } else { color }, Font::Bold);
                    // The end of a path tells more than its start.
                    let path = crate::deck::tail(&c.path, at.w - 40);
                    ui.canvas.text(at.x + 30, at.y + 4, path, if left { theme().faint } else { theme().text }, Font::Regular);
                }
            }
        }

        let mut well = Rect::new(list.right() + 12, r.y, r.right() - list.right() - 12, list.h);
        if let Some(text) = &self.notes {
            let mut lines = Vec::new();
            crate::chat::wrap(text.trim(), Font::Regular, well.w - 24, &mut lines);
            lines.truncate(8);
            let h = lines.len() as i32 * 18 + 16;
            let card = Rect::new(well.x, well.bottom() - h, well.w, h);
            well.h -= h + 8;
            ui.canvas.round(card, 6, theme().card);
            ui.canvas.fill(Rect::new(card.x, card.y + 6, 2, card.h - 12), theme().cyan);
            for (i, l) in lines.iter().enumerate() {
                ui.canvas.text(card.x + 12, card.y + 8 + i as i32 * 18, l, theme().text, Font::Regular);
            }
        }
        ui.canvas.round(well, 6, theme().well);
        let inner = well.inset(8);
        self.visible = (inner.h / LINE).max(1) as usize;
        let a = Font::Mono.advance();
        let room = (inner.w / a - 7).max(0) as usize;
        ui.canvas.clipped(well, |c| {
            for (k, (sign, number, text)) in self.lines.iter().skip(self.scroll).take(self.visible).enumerate() {
                let y = inner.y + k as i32 * LINE;
                let ground = match sign {
                    '+' => Some(theme().added),
                    '-' => Some(theme().removed),
                    _ => None,
                };
                if let Some(g) = ground {
                    c.fill(Rect::new(well.x, y, well.w, LINE), g);
                }
                if *sign == '.' {
                    let text = if text.is_empty() { format!("{number} lines as before") } else { text.clone() };
                    c.text(inner.x, y, &text, theme().dim, Font::Regular);
                    continue;
                }
                c.text(inner.x, y, &format!("{number:>4} {sign}"), theme().faint, Font::Mono);
                let shown: String = text.chars().take(room).collect();
                c.text(inner.x + 7 * a, y, &shown, theme().text, Font::Mono);
            }
        });
    }
}

/// A word for the shell, taken literally.
fn quote(word: impl AsRef<str>) -> String {
    format!("'{}'", word.as_ref().replace('\'', "'\\''"))
}

fn sign(c: &ChangeRow) -> (&'static str, Color) {
    match (c.before, c.after) {
        (None, _) => ("+", theme().teal),
        (_, None) => ("-", theme().red),
        _ => ("~", theme().warn),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comparisons_show_changes_with_lines_around() {
        let old: String = (1..=30).map(|i| format!("line {i}\n")).collect();
        let new = old.replace("line 10\n", "line ten\nand more\n").replace("line 30\n", "");
        let l = differences(old.as_bytes(), new.as_bytes()).unwrap();
        let signs: String = l.iter().map(|l| l.0).collect();
        assert_eq!(signs, ".   -++   .   -");
        assert_eq!(l[0].1, 6);
        assert_eq!(l[4], ('-', 10, "line 10".into()));
        assert_eq!(l[6], ('+', 11, "and more".into()));
        assert!(differences(b"a\n", b"a\n").unwrap().is_empty());
        assert_eq!(differences(b"", b"x\n").unwrap(), [('+', 1, "x".into())]);
        assert!(differences(b"\xff", b"x").is_err());
    }

    #[test]
    fn a_long_list_gives_its_memory_back() {
        let (mut r, mut sys) = (Review::default(), crate::desktop::tests::Fake::default());
        sys.held = 5000;
        r.refresh(&[HeldRow { id: 1, name: "many".into(), changes: 5000 }], &mut sys);
        assert_eq!(r.rows.len(), 5001);
        r.refresh(&[], &mut sys);
        assert_eq!(r.rows.capacity(), 0);
    }
}
