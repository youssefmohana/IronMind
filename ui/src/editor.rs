//! The text editor: UTF-8 text in any script, undo, selection, copy and paste, search
//! and replace, several cursors, and colours for code. `tabs.rs` holds one for each file.

use crate::theme::theme;
use crate::arabic::{self, tr};
use crate::canvas::{Font, Rect};
use crate::desktop::{Action, Ui};
use crate::syntax::{self, Kind, Language, State};
use crate::terminal::Terminal;
use crate::{Arrow, Key, System, Wondering};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// Largest file the editor opens.
const MAX_TEXT: usize = 1 << 20;
/// Characters that undo keeps in all, and edits.
const MAX_UNDO: usize = 1 << 20;
const MAX_EDITS: usize = 10_000;
const LINE_HEIGHT: i32 = 18;

/// A line, and a character in it. Both count from zero.
type Place = (usize, usize);

/// `old` was replaced by `new`, which starts at `at`.
struct Edit {
    at: Place,
    old: Vec<char>,
    new: Vec<char>,
    /// The cursor before.
    cursor: Place,
    /// Done and undone together with the edit before it.
    joined: bool,
}

#[derive(Default)]
pub struct Editor {
    path: Option<String>,
    lines: Vec<Vec<char>>,
    cursor: Place,
    /// Where the selection began. It ends at the cursor.
    anchor: Option<Place>,
    top: usize,
    left: usize,
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    /// Number of edits done when the file was last saved, if undo can get back there.
    saved: Option<usize>,
    /// The next typed letter belongs to the last edit.
    typing: bool,
    /// A sum over the file as it was read or saved.
    known: u64,
    /// The file changed on the disk; the next save may replace it.
    warned: bool,
    /// What to search for, while the search is open.
    find: Option<Vec<char>>,
    /// What to put in its place, while replacing, and whether keys go there.
    with: Option<Vec<char>>,
    second: bool,
    /// More places that typing changes as well: empty ones are cursors.
    marks: Vec<(Place, Place)>,
    /// How the lines before each line end, for the colours. Valid up to its length.
    states: Vec<State>,
    status: Option<(bool, String)>,
    /// The rest of this line, as the model or the file would have it.
    ghost: String,
    asked: Wondering,
    /// Where the text was last drawn, and the rows that fit.
    area: Rect,
    visible: usize,
}

fn sum(data: &[u8]) -> u64 {
    data.iter().fold(0xCBF2_9CE4_8422_2325, |h, b| (h ^ *b as u64).wrapping_mul(0x100_0000_01B3))
}

/// What the answer adds to `line`, if it goes on from it.
fn rest_of(answer: &str, line: &str) -> Option<String> {
    let typed = line.trim_start();
    let lines = answer.lines().filter(|l| !l.trim_start().starts_with("```"));
    // Small models often give the whole piece again.
    let whole = lines.clone().filter_map(|l| l.trim_start().strip_prefix(typed)).find(|r| !r.trim().is_empty());
    let rest = if typed.is_empty() { lines.clone().map(|l| l.trim_start()).find(|l| !l.is_empty()) } else { whole }?;
    Some(rest.trim_end().chars().filter(|c| !c.is_control()).take(200).collect())
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The place after `text` that starts at `at`.
fn after(at: Place, text: &[char]) -> Place {
    match text.iter().rposition(|c| *c == '\n') {
        Some(i) => (at.0 + text.iter().filter(|c| **c == '\n').count(), text.len() - i - 1),
        None => (at.0, at.1 + text.len()),
    }
}

impl Editor {
    pub fn new() -> Self {
        Editor { visible: 1, saved: Some(0), ..Default::default() }
    }

    pub fn path(&self) -> Option<&str> {
        self.path.as_deref()
    }

    pub fn modified(&self) -> bool {
        self.saved != Some(self.undo.len())
    }

    /// Read a file. On error, what was open before stays open.
    pub fn load(&mut self, path: String, sys: &mut impl System) -> Result<(), String> {
        let data = sys.read(&path, MAX_TEXT)?;
        if data.contains(&0) {
            return Err("that is not a plain text file".into());
        }
        let text = core::str::from_utf8(&data).map_err(|_| "that is not a plain text file")?;
        let lines = text.split('\n').map(|l| l.chars().collect()).collect();
        *self = Editor { path: Some(path), lines, known: sum(&data), area: self.area, visible: self.visible, ..Editor::new() };
        Ok(())
    }

    /// Ask how the line goes on. Another word of the file is the answer without a model.
    fn finish(&mut self, sys: &mut impl System) {
        let (row, col) = self.cursor;
        if col < self.lines[row].len() {
            return self.fail(tr("Put the cursor at the end of the line first").into());
        }
        let from = row.saturating_sub(BEFORE);
        let code: String = self.lines[from..=row].iter().map(|l| l.iter().collect::<String>()).collect::<Vec<_>>().join("\n");
        let start = code.ceil_char_boundary(code.len().saturating_sub(BEFORE * 100));
        let question = format!("Complete the last line of this code. Answer with that one line only.\n```\n{}\n```", &code[start..]);
        self.status = None;
        if self.asked.ask(&question, PATIENCE_MS, sys).is_err() {
            self.ghost = self.known_word();
        }
    }

    /// The rest of the closest word in the file that begins like the one at the cursor.
    fn known_word(&self) -> String {
        let (row, col) = self.cursor;
        let line = &self.lines[row][..col];
        let start = line.iter().rposition(|c| !is_word(*c)).map_or(0, |i| i + 1);
        let typed = &line[start..];
        if typed.is_empty() {
            return String::new();
        }
        let mut near: Vec<usize> = (0..self.lines.len()).collect();
        near.sort_by_key(|i| i.abs_diff(row));
        let words = near.iter().flat_map(|&i| self.lines[i].split(|c| !is_word(*c)));
        words.filter(|w| w.len() > typed.len() && w.starts_with(typed)).map(|w| w[typed.len()..].iter().collect()).next().unwrap_or_default()
    }

    /// Take the answer, if it came. Whether something changed.
    pub fn poll(&mut self, sys: &mut impl System) -> bool {
        let (row, col) = self.cursor;
        let line: String = self.lines.get(row).map_or(String::new(), |l| l[..col.min(l.len())].iter().collect());
        // Without what comes after the last line end, which may go on.
        let whole = |a: &str| a.rfind('\n').is_some_and(|i| rest_of(&a[..i], &line).is_some());
        let Some(answer) = self.asked.poll(sys, whole) else { return false };
        self.ghost = answer.ok().and_then(|a| rest_of(&a, &line)).unwrap_or_else(|| self.known_word());
        true
    }

    pub fn wheel(&mut self, n: i32) {
        // The cursor comes along, as the view follows it.
        let last = self.lines.len().saturating_sub(1) as i32;
        self.top = (self.top as i32 + 3 * n).clamp(0, last) as usize;
        let row = self.cursor.0.clamp(self.top, (self.top + self.visible - 1).min(last as usize).max(self.top));
        self.cursor = (row, self.cursor.1.min(self.lines.get(row).map_or(0, |l| l.len())));
    }

    /// Put the cursor on a line, from 1.
    pub fn show_line(&mut self, line: usize) {
        self.cursor = (line.clamp(1, self.lines.len().max(1)) - 1, 0);
        self.top = self.cursor.0.saturating_sub(self.visible / 3);
    }

    pub fn fail(&mut self, why: String) {
        self.status = Some((false, why));
    }

    pub fn click(&mut self, action: Action, mouse: (i32, i32), sys: &mut impl System) {
        match action {
            Action::Save => self.save(sys),
            Action::Revert if self.modified() => {
                if let Some(Err(e)) = self.path.clone().map(|path| self.load(path, sys)) {
                    self.status = Some((false, e));
                }
            }
            Action::Text if self.path.is_some() => {
                self.anchor = None;
                self.marks.clear();
                self.point(mouse);
                self.anchor = Some(self.cursor);
            }
            _ => {}
        }
    }

    /// Move the cursor to the pointer. Between a click and letting go, this selects.
    pub fn point(&mut self, mouse: (i32, i32)) {
        let a = Font::Mono.advance();
        let row = self.top as i32 + (mouse.1 - self.area.y).div_euclid(LINE_HEIGHT);
        let row = (row.max(0) as usize).min(self.lines.len().saturating_sub(1));
        let Some(line) = self.lines.get(row) else { return };
        let place = self.left + ((mouse.0 - self.area.x + a / 2) / a).max(0) as usize;
        let col = if has_arabic(line) { arabic::display_cells(line).1.get(place).copied().unwrap_or(line.len()) } else { place };
        self.cursor = (row, col.min(line.len()));
        self.typing = false;
    }

    fn save(&mut self, sys: &mut impl System) {
        let Some(path) = &self.path else { return };
        // Somebody else may have written it since it was opened, such as a program or an agent.
        // A file that is gone, or now too large, changed as well.
        let same = sys.read(path, MAX_TEXT).is_ok_and(|data| sum(&data) == self.known);
        if !same && !self.warned {
            self.warned = true;
            self.status = Some((false, "The file changed on the disk since you opened it. Save again to replace it.".into()));
            return;
        }
        let text: Vec<String> = self.lines.iter().map(|l| l.iter().collect()).collect();
        let data = text.join("\n").into_bytes();
        self.status = Some(match sys.write(path, &data) {
            Ok(()) => {
                (self.known, self.warned, self.typing) = (sum(&data), false, false);
                self.saved = Some(self.undo.len());
                (true, "Saved".into())
            }
            Err(e) => (false, e),
        });
    }

    // ---- Changing the text

    /// The characters between two places, with line ends.
    fn text(&self, from: Place, to: Place) -> Vec<char> {
        let mut out = Vec::new();
        for row in from.0..=to.0 {
            let line = &self.lines[row];
            let (a, b) = (if row == from.0 { from.1 } else { 0 }, if row == to.0 { to.1 } else { line.len() });
            out.extend_from_slice(&line[a..b]);
            if row < to.0 {
                out.push('\n');
            }
        }
        out
    }

    /// Put `new` in place of what is between two places, and go to its end.
    fn put(&mut self, from: Place, to: Place, new: &[char]) {
        let tail = self.lines[to.0].split_off(to.1);
        self.lines.drain(from.0 + 1..=to.0);
        self.lines[from.0].truncate(from.1);
        let mut parts = new.split(|c| *c == '\n');
        self.lines[from.0].extend_from_slice(parts.next().unwrap_or(&[]));
        let more: Vec<Vec<char>> = parts.map(<[char]>::to_vec).collect();
        self.lines.splice(from.0 + 1..from.0 + 1, more);
        self.cursor = after(from, new);
        self.lines[self.cursor.0].extend(tail);
        self.states.truncate(from.0 + 1);
    }

    /// The same as an edit that can be undone.
    fn change(&mut self, from: Place, to: Place, new: &[char]) {
        let typed = new.len() == 1 && new[0] != '\n' && from == to;
        let edit = Edit { at: from, old: self.text(from, to), new: new.into(), cursor: self.cursor, joined: false };
        self.put(from, to, new);
        self.anchor = None;
        self.redo.clear();
        if self.saved.is_some_and(|n| n > self.undo.len()) {
            self.saved = None; // what was saved can no longer be reached
        }
        // Letters typed one after the other are undone together, by words.
        let joins = typed && self.typing && self.saved != Some(self.undo.len()) && !(new[0] == ' ');
        match self.undo.last_mut() {
            Some(last) if joins && after(last.at, &last.new) == from => last.new.extend_from_slice(new),
            _ => self.undo.push(edit),
        }
        self.typing = typed;
        while self.undo.len() > MAX_EDITS || self.undo.len() > 1 && self.undo.iter().map(|e| e.old.len() + e.new.len()).sum::<usize>() > MAX_UNDO {
            self.undo.remove(0);
            self.saved = self.saved.and_then(|n| n.checked_sub(1));
        }
        self.status = None;
    }

    fn undo(&mut self) {
        self.marks.clear();
        while let Some(e) = self.undo.pop() {
            self.put(e.at, after(e.at, &e.new), &e.old);
            (self.cursor, self.anchor, self.typing) = (e.cursor, None, false);
            let joined = e.joined;
            self.redo.push(e);
            if !joined {
                return;
            }
        }
    }

    fn redo(&mut self) {
        self.marks.clear();
        while let Some(e) = self.redo.pop() {
            self.put(e.at, after(e.at, &e.old), &e.new);
            (self.anchor, self.typing) = (None, false);
            self.undo.push(e);
            if !self.redo.last().is_some_and(|e| e.joined) {
                return;
            }
        }
    }

    /// Several changes that are undone together, in the order of the text and not
    /// touching. Returns the end of each.
    fn group(&mut self, edits: Vec<(Place, Place, Vec<char>)>) -> Vec<Place> {
        let mut ends: Vec<Place> = Vec::new();
        // From the last to the first, so that the places of those to come stay right.
        for (from, to, new) in edits.into_iter().rev() {
            self.typing = false;
            self.change(from, to, &new);
            if let Some(e) = self.undo.last_mut().filter(|_| !ends.is_empty()) {
                e.joined = true;
            }
            let end = self.cursor;
            for p in &mut ends {
                *p = if p.0 == to.0 { (end.0, p.1 + end.1 - to.1) } else { (p.0 + end.0 - to.0, p.1) };
            }
            ends.push(end);
        }
        self.typing = false;
        ends.reverse();
        ends
    }

    /// Type at every cursor and over every selection. Without text, take a character
    /// away before (`back`) or after each cursor.
    fn everywhere(&mut self, new: &[char], back: bool) {
        let mut all = core::mem::take(&mut self.marks);
        let here = self.selection().unwrap_or((self.cursor, self.cursor));
        all.push(here);
        all.sort_unstable();
        let first = all.iter().position(|r| *r == here).unwrap_or(0);
        let mut edits: Vec<(Place, Place, Vec<char>)> = Vec::new();
        for (mut from, mut to) in all {
            if from == to && new.is_empty() {
                if back { from = self.step(true, from) } else { to = self.step(false, to) }
            }
            // Two cursors that came together count once each, but change nothing twice.
            if let Some(last) = edits.last() {
                from = from.max(last.1);
                to = to.max(from);
            }
            edits.push((from, to, new.into()));
        }
        let ends = self.group(edits);
        self.cursor = ends[first];
        self.marks = ends.into_iter().enumerate().filter(|(i, _)| *i != first).map(|(_, p)| (p, p)).collect();
    }

    /// Ctrl+D: select the word here, then also the next place with the same text.
    fn same_again(&mut self) {
        let Some((from, to)) = self.selection() else {
            let (row, col) = self.cursor;
            let line = &self.lines[row];
            let start = (0..col).rev().take_while(|i| is_word(line[*i])).last().unwrap_or(col);
            let end = (col..line.len()).take_while(|i| is_word(line[*i])).last().map_or(col, |i| i + 1);
            (self.anchor, self.cursor) = (Some((row, start)), (row, end));
            return;
        };
        if from.0 != to.0 {
            return;
        }
        let what = self.text(from, to);
        if let Some(at) = self.next_place(&what, to, true).filter(|at| *at != from && !self.marks.iter().any(|m| m.0 == *at)) {
            self.marks.push((from, to));
            (self.anchor, self.cursor) = (Some(at), (at.0, at.1 + what.len()));
        }
    }

    /// Ctrl+/: make the selected lines comments, or code again if they all are.
    fn comment(&mut self) {
        let sign: Vec<char> = Language::of(self.path().unwrap_or("")).comment().chars().collect();
        if sign.is_empty() {
            return;
        }
        let (from, to) = self.selection().unwrap_or((self.cursor, self.cursor));
        let indent = |l: &[char]| l.iter().take_while(|c| c.is_whitespace()).count();
        let rows: Vec<(usize, usize)> = (from.0..=to.0).map(|r| (r, indent(&self.lines[r]))).filter(|(r, i)| *i < self.lines[*r].len()).collect();
        let Some(least) = rows.iter().map(|r| r.1).min() else { return };
        let all = rows.iter().all(|(r, i)| self.lines[*r][*i..].starts_with(&sign));
        let (row, col) = self.cursor;
        let edits = rows.into_iter().map(|(r, i)| {
            if all {
                let space = self.lines[r].get(i + sign.len()) == Some(&' ');
                ((r, i), (r, i + sign.len() + space as usize), Vec::new())
            } else {
                ((r, least), (r, least), sign.iter().copied().chain([' ']).collect())
            }
        });
        let edits = edits.collect();
        let before = self.lines[row].len();
        self.group(edits);
        self.cursor = (row, (col + self.lines[row].len()).saturating_sub(before).min(self.lines[row].len()));
    }

    /// What is selected, from its start to its end.
    fn selection(&self) -> Option<(Place, Place)> {
        let a = self.anchor.filter(|a| *a != self.cursor)?;
        Some((a.min(self.cursor), a.max(self.cursor)))
    }

    /// Replace the selection, or what is between the cursor and `other`.
    fn replace(&mut self, other: Place, new: &[char]) {
        let (from, to) = self.selection().unwrap_or((self.cursor.min(other), self.cursor.max(other)));
        if from != to || !new.is_empty() {
            self.change(from, to, new);
        }
    }

    // ---- Moving

    fn step(&self, back: bool, (row, col): Place) -> Place {
        match (back, col, row) {
            (true, 0, 0) => (0, 0),
            (true, 0, _) => (row - 1, self.lines[row - 1].len()),
            (true, ..) => (row, col - 1),
            (false, ..) if col < self.lines[row].len() => (row, col + 1),
            (false, ..) if row + 1 < self.lines.len() => (row + 1, 0),
            _ => (row, col),
        }
    }

    fn word(&self, back: bool) -> Place {
        let mut at = self.step(back, self.cursor);
        // Over what is between words, then over the word.
        let mut inside = false;
        loop {
            let next = self.step(back, at);
            let (row, col) = if back { next } else { at };
            let on_word = self.lines[row].get(col).is_some_and(|c| is_word(*c));
            if next == at || inside && !on_word || at.0 != next.0 && at != self.cursor {
                return at;
            }
            inside |= on_word;
            at = next;
        }
    }

    fn go(&mut self, arrow: Arrow, select: bool, far: bool) {
        let last = self.lines.len() - 1;
        let old = self.cursor;
        if select && self.anchor.is_none() {
            self.anchor = Some(old);
        }
        let selected = self.selection().filter(|_| !select && !far);
        let (row, col) = old;
        self.cursor = match (arrow, far, selected) {
            // Without Shift, the arrows go to an end of the selection.
            (Arrow::Left, _, Some((from, _))) => from,
            (Arrow::Right, _, Some((_, to))) => to,
            (Arrow::Left | Arrow::Right, true, _) => self.word(arrow == Arrow::Left),
            (Arrow::Left | Arrow::Right, false, _) => self.step(arrow == Arrow::Left, old),
            (Arrow::Home, true, _) => (0, 0),
            (Arrow::End, true, _) => (last, self.lines[last].len()),
            (Arrow::Home, ..) => (row, 0),
            (Arrow::End, ..) => (row, self.lines[row].len()),
            (Arrow::Up, ..) => (row.saturating_sub(1), col),
            (Arrow::Down, ..) => ((row + 1).min(last), col),
            (Arrow::PageUp, ..) => (row.saturating_sub(self.visible), col),
            (Arrow::PageDown, ..) => ((row + self.visible).min(last), col),
        };
        self.cursor.1 = self.cursor.1.min(self.lines[self.cursor.0].len());
        if !select {
            self.anchor = None;
        }
        self.typing = false;
    }

    /// Where a line has `what`, from `start` on. Unless `exact`, small letters find
    /// large ones too.
    fn within(&self, what: &[char], row: usize, start: usize, exact: bool) -> Option<usize> {
        let same = |a: &char, b: &char| a == b || !exact && a.to_lowercase().eq(b.to_lowercase());
        let line = &self.lines[row];
        (start..(line.len() + 1).saturating_sub(what.len())).find(|&i| line[i..i + what.len()].iter().zip(what).all(|(a, b)| same(a, b)))
    }

    /// The next place that has `what`, starting over at the end.
    fn next_place(&self, what: &[char], from: Place, exact: bool) -> Option<Place> {
        let n = self.lines.len();
        (0..=n).find_map(|i| {
            let row = (from.0 + i) % n;
            self.within(what, row, if i == 0 { from.1 } else { 0 }, exact).map(|col| (row, col))
        })
    }

    /// Replace what the search found, if it is selected, and go to the next one.
    fn replace_next(&mut self) {
        let (Some(what), Some(with)) = (self.find.clone(), self.with.clone()) else { return };
        if let Some((from, to)) = self.selection() {
            let exact = what.iter().any(|c| c.is_uppercase());
            if from.0 == to.0 && to.1 - from.1 == what.len() && self.within(&what, from.0, from.1, exact) == Some(from.1) {
                self.typing = false;
                self.change(from, to, &with);
            }
        }
        self.find_next(self.cursor);
    }

    fn replace_all(&mut self) {
        let (Some(what), Some(with)) = (self.find.clone(), self.with.clone()) else { return };
        if what.is_empty() {
            return;
        }
        let exact = what.iter().any(|c| c.is_uppercase());
        let mut edits = Vec::new();
        for row in 0..self.lines.len() {
            let mut start = 0;
            while let Some(col) = self.within(&what, row, start, exact) {
                start = col + what.len();
                edits.push(((row, col), (row, start), with.clone()));
            }
        }
        let n = edits.len();
        self.group(edits);
        self.status = Some((true, format!("Replaced {n}")));
    }

    /// Select the next place that has the searched text.
    fn find_next(&mut self, from: Place) {
        let Some(what) = self.find.as_deref().filter(|w| !w.is_empty()) else { return };
        match self.next_place(what, from, what.iter().any(|c| c.is_uppercase())) {
            Some((row, col)) => {
                self.anchor = Some((row, col));
                self.cursor = (row, col + what.len());
                self.status = None;
            }
            None => self.status = Some((false, format!("There is no \"{}\"", what.iter().collect::<String>()))),
        }
    }

    /// A key while the search is open. Whether it was for the search.
    fn find_key(&mut self, key: Key) -> bool {
        let start = self.selection().map_or(self.cursor, |(from, _)| from);
        let second = self.second && self.with.is_some();
        let Some(what) = (if second { &mut self.with } else { &mut self.find }) else { return false };
        match key {
            Key::Char(c) if what.len() < 100 => what.push(c),
            Key::Backspace => {
                what.pop();
            }
            Key::Enter => {
                if second { self.replace_next() } else { self.find_next(self.cursor) }
                return true;
            }
            Key::Tab if self.with.is_some() => {
                self.second = !self.second;
                return true;
            }
            Key::Ctrl(b'a') if self.with.is_some() => {
                self.replace_all();
                return true;
            }
            Key::Escape => {
                (self.find, self.with, self.second, self.status) = (None, None, false, None);
                return true;
            }
            _ => return false,
        }
        if second {
            return true;
        }
        self.find_next(start);
        true
    }

    /// `clip` is what was last copied, on the whole desktop.
    pub fn key(&mut self, key: Key, clip: &mut String, sys: &mut impl System) {
        if self.path.is_none() || self.find_key(key) {
            return;
        }
        let here = self.cursor;
        self.asked.stop();
        let ghost: Vec<char> = core::mem::take(&mut self.ghost).chars().collect();
        match key {
            Key::Ctrl(b' ') if self.marks.is_empty() => return self.finish(sys),
            Key::Tab if !ghost.is_empty() => return self.replace(here, &ghost),
            _ => {}
        }
        if !self.marks.is_empty() {
            match key {
                Key::Char(c) => return self.everywhere(&[c], false),
                Key::Backspace | Key::Delete => return self.everywhere(&[], key == Key::Backspace),
                Key::Ctrl(b'd') | Key::Save => {}
                // Any other key ends it.
                _ => self.marks.clear(),
            }
        }
        match key {
            Key::Ctrl(b'd') => self.same_again(),
            Key::Ctrl(b'/') => self.comment(),
            Key::Save => return self.save(sys),
            Key::Char(c) => self.replace(here, &[c]),
            Key::Tab => self.replace(here, &[' '; 4]),
            Key::Enter => {
                // As far in as this line.
                let indent = self.lines[here.0][..here.1].iter().take_while(|c| **c == ' ' || **c == '\t');
                let new: Vec<char> = core::iter::once('\n').chain(indent.copied()).collect();
                self.replace(here, &new);
            }
            Key::Backspace => self.replace(self.step(true, here), &[]),
            Key::Delete => self.replace(self.step(false, here), &[]),
            Key::Ctrl(b'z') => self.undo(),
            Key::Ctrl(b'y') => self.redo(),
            Key::Ctrl(b'a') => {
                let last = self.lines.len() - 1;
                (self.anchor, self.cursor) = (Some((0, 0)), (last, self.lines[last].len()));
            }
            Key::Ctrl(b'c' | b'x') => {
                if let Some((from, to)) = self.selection() {
                    *clip = self.text(from, to).into_iter().collect();
                    if key == Key::Ctrl(b'x') {
                        self.replace(here, &[]);
                    }
                }
            }
            Key::Ctrl(b'v') => {
                let new: Vec<char> = clip.chars().filter(|c| *c != '\0').collect();
                self.replace(here, &new);
            }
            Key::Ctrl(b'f' | b'h') => {
                self.find = Some(self.selection().filter(|(a, b)| a.0 == b.0).map_or(Vec::new(), |(a, b)| self.text(a, b)));
                (self.with, self.second) = ((key == Key::Ctrl(b'h')).then(Vec::new), false);
            }
            Key::Held { arrow, shift, ctrl } => self.go(arrow, shift, ctrl),
            Key::Left => self.go(Arrow::Left, false, false),
            Key::Right => self.go(Arrow::Right, false, false),
            Key::Up => self.go(Arrow::Up, false, false),
            Key::Down => self.go(Arrow::Down, false, false),
            Key::PageUp => self.go(Arrow::PageUp, false, false),
            Key::PageDown => self.go(Arrow::PageDown, false, false),
            Key::Home => self.go(Arrow::Home, false, false),
            Key::End => self.go(Arrow::End, false, false),
            _ => {}
        }
    }

    pub fn draw(&mut self, ui: &mut Ui, area: Rect, focused: bool) {
        let r = area.inset(14);
        let a = Font::Mono.advance();
        let Some(path) = &self.path else {
            ui.canvas.text(r.x, r.y, "Open a text file from the Files window.", theme().dim, Font::Regular);
            return;
        };
        let modified = self.modified();
        let buttons = r.right() - 84 - 8 - 70;
        let name = Font::Bold.fit(path, buttons - r.x - 90);
        let x = ui.canvas.text(r.x, r.y + 7, &name, theme().text, Font::Bold);
        if modified {
            ui.canvas.text(x + a, r.y + 7, "(unsaved)", theme().accent, Font::Regular);
        } else if let Some((true, text)) = &self.status {
            ui.canvas.text(x + a, r.y + 7, text, theme().teal, Font::Regular);
        }
        ui.button(Rect::new(buttons, r.y, 84, 30), "Revert", Action::Revert, false);
        ui.button(Rect::new(r.right() - 70, r.y, 70, 30), "Save", Action::Save, modified);

        let footer = r.bottom() - 18;
        let well = Rect::new(r.x, r.y + 40, r.w, footer - 8 - (r.y + 40));
        ui.canvas.round(well, 6, theme().well);
        ui.hit(well, Action::Text);
        // Line numbers in front.
        let digits = format!("{}", self.lines.len()).len().max(3) as i32;
        let all = well.inset(8);
        self.area = Rect::new(all.x + (digits + 1) * a, all.y, all.w - (digits + 1) * a, all.h);
        self.visible = (self.area.h / LINE_HEIGHT).max(1) as usize;
        let cols = (self.area.w / a).max(1) as usize;
        // Keep the cursor in view.
        let (row, col) = self.cursor;
        self.top = self.top.clamp((row + 1).saturating_sub(self.visible), row);
        self.left = self.left.clamp((col + 1).saturating_sub(cols), col);

        // How the lines on screen begin: in a comment or a string that began before?
        let lang = Language::of(self.path().unwrap_or(""));
        let end = (self.top + self.visible).min(self.lines.len());
        if self.states.is_empty() {
            self.states.push(State::Code);
        }
        for i in self.states.len() - 1..end {
            let next = syntax::scan(lang, &self.lines[i], self.states[i], |_, _, _| {});
            self.states.push(next);
        }
        let selection = self.selection();
        let text = self.area;
        ui.canvas.clipped(all, |c| {
            for (i, line) in self.lines.iter().enumerate().skip(self.top).take(self.visible) {
                let y = text.y + (i - self.top) as i32 * LINE_HEIGHT;
                let number = format!("{:>1$}", i + 1, digits as usize);
                c.text(all.x, y, &number, if i == row { theme().text } else { theme().line }, Font::Mono);
                c.clipped(text, |c| {
                    // Arabic lines: joined shapes, in the order they are read.
                    let shaped = has_arabic(line).then(|| arabic::display_cells(line));
                    let inside = |&(from, to): &(Place, Place)| move |col: usize| (i, col) >= from && (i, col) < to;
                    let chosen = |col: usize| selection.iter().chain(&self.marks).any(|r| inside(r)(col));
                    let mut colors = alloc::vec![theme().text; line.len()];
                    syntax::scan(lang, line, self.states[i], |from, to, kind: Kind| colors[from..to].fill(kind.color()));
                    let at = |place: usize| text.x + (place as i32 - self.left as i32) * a;
                    for place in self.left..line.len().min(self.left + cols) {
                        let (ch, col) = shaped.as_ref().map_or((line[place], place), |(shown, order)| (shown[place], order[place]));
                        if chosen(col) {
                            c.fill(Rect::new(at(place), y, a, LINE_HEIGHT), theme().selected);
                        }
                        if ch != ' ' && !ch.is_control() {
                            c.text(at(place), y, ch.encode_utf8(&mut [0; 4]), colors[col], Font::Mono);
                        }
                    }
                    if chosen(line.len()) {
                        c.fill(Rect::new(at(line.len()), y, a / 2, LINE_HEIGHT), theme().selected);
                    }
                    for (_, end) in self.marks.iter().filter(|m| m.1.0 == i) {
                        c.fill(Rect::new(at(end.1), y, 2, 16), theme().accent);
                    }
                    if i == row {
                        c.text(at(line.len()), y, &self.ghost, theme().faint, Font::Mono);
                        let place = shaped.as_ref().map_or(col, |(shown, order)| Terminal::cursor_place(order, shown, col));
                        c.fill(Rect::new(at(place), y, 2, 16), if focused { theme().accent } else { theme().line });
                    }
                });
            }
        });
        let room = r.w;
        match (&self.find, &self.status) {
            (_, Some((false, e))) => ui.canvas.text(r.x, footer, &Font::Regular.fit(e, room), theme().red, Font::Regular),
            (Some(what), _) => {
                let mut x = r.x;
                for (label, field, here) in [("Find: ", Some(what), !self.second), ("Replace with: ", self.with.as_ref(), self.second)] {
                    let Some(field) = field else { continue };
                    let field: String = field.iter().collect();
                    x = ui.canvas.text(x, footer, label, theme().accent, Font::Regular);
                    x = ui.canvas.text(x, footer, &field, theme().text, Font::Regular);
                    if here {
                        ui.canvas.fill(Rect::new(x + 1, footer, 2, 16), theme().accent);
                    }
                    x += 14;
                }
                let keys = if self.with.is_some() { "Tab: other field   Enter: next   Ctrl+A: all   Esc: close" } else { "Enter: next   Esc: close" };
                ui.canvas.text(x, footer, &Font::Regular.fit(keys, r.right() - x), theme().dim, Font::Regular)
            }
            _ if self.asked.waits() => ui.canvas.text(r.x, footer, tr("The model reads it, Escape stops"), theme().cyan, Font::Regular),
            _ if !self.ghost.is_empty() => ui.canvas.text(r.x, footer, tr("Tab takes it, any other key drops it"), theme().cyan, Font::Regular),
            _ => {
                let place = format!("Line {}, column {}   Ctrl+S save   Ctrl+F find   Ctrl+H replace   Ctrl+D same word   Ctrl+/ comment   Ctrl+Space finish   Ctrl+P open", row + 1, col + 1);
                ui.canvas.text(r.x, footer, &Font::Regular.fit(&place, room), theme().dim, Font::Regular)
            }
        };
    }
}

/// Lines before the cursor that the model reads, and how long it may think.
const BEFORE: usize = 16;
const PATIENCE_MS: u64 = 1500;

fn has_arabic(line: &[char]) -> bool {
    line.iter().any(|c| ('\u{600}'..='\u{6FF}').contains(c))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::tests::Fake;
    use alloc::string::ToString;

    fn start(text: &str) -> (Editor, Fake, String) {
        let mut sys = Fake::default();
        sys.files.insert("/t".into(), Some(text.into()));
        let mut e = Editor::new();
        e.load("/t".into(), &mut sys).unwrap();
        (e, sys, String::new())
    }
    fn text(e: &Editor) -> String {
        let last = e.lines.len() - 1;
        e.text((0, 0), (last, e.lines[last].len())).into_iter().collect()
    }
    const fn held(arrow: Arrow, shift: bool, ctrl: bool) -> Key {
        Key::Held { arrow, shift, ctrl }
    }

    #[test]
    fn a_line_is_finished_only_when_asked() {
        assert_eq!(rest_of("```rust\nlet a = 1;\n    let b = a + 1;\n```", "    let b ="), Some(" a + 1;".into()));
        assert_eq!(rest_of("I cannot do that", "let b ="), None);
        let mut sys = Fake::default();
        sys.files.insert("/a".into(), Some("counter\nco".into()));
        let mut e = Editor::new();
        e.load("/a".into(), &mut sys).unwrap();
        let mut clip = String::new();
        // Without a model, a word of the file.
        for k in [Key::Down, Key::End, Key::Ctrl(b' '), Key::Tab, Key::Ctrl(b' '), Key::Char('s')] {
            e.key(k, &mut clip, &mut sys);
        }
        let text: Vec<String> = e.lines.iter().map(|l| l.iter().collect()).collect();
        assert_eq!(text, ["counter", "counters"]);
    }

    #[test]
    fn selects_copies_and_undoes() {
        let (mut e, mut sys, mut clip) = start("let a = 1;\nمرحبا بالعالم\nend");
        let mut keys = |e: &mut Editor, list: &[Key]| list.iter().for_each(|k| e.key(*k, &mut clip, &mut sys));
        keys(&mut e, &[held(Arrow::Right, true, true), Key::Ctrl(b'x'), Key::End, Key::Ctrl(b'v')]);
        assert_eq!(text(&e), " a = 1;let\nمرحبا بالعالم\nend");
        // From the middle of one line to the middle of another, replaced by typing.
        keys(&mut e, &[Key::Left, held(Arrow::Down, true, false), held(Arrow::Left, true, false), Key::Char('é'), Key::Char('!')]);
        assert_eq!(text(&e), " a = 1;leé!بالعالم\nend".replace("é!بالعالم", &format!("é!{}", "مرحبا بالعالم".chars().skip(8).collect::<String>())));
        assert!(e.modified());
        keys(&mut e, &[Key::Ctrl(b'z'); 9]);
        assert_eq!(text(&e), "let a = 1;\nمرحبا بالعالم\nend");
        assert!(!e.modified());
        keys(&mut e, &[Key::Ctrl(b'y'); 9]);
        assert!(text(&e).starts_with(" a = 1;leé!"));
        keys(&mut e, &[Key::Ctrl(b'a'), Key::Delete]);
        assert_eq!(text(&e), "");
        keys(&mut e, &[Key::Backspace, Key::Delete, held(Arrow::Left, true, true), held(Arrow::End, false, true)]);
        assert_eq!(text(&e), "");
    }

    #[test]
    fn typing_is_undone_by_words_and_enter_keeps_the_indent() {
        let (mut e, mut sys, mut clip) = start("  x");
        for k in core::iter::once(Key::End).chain("one two".chars().map(Key::Char)) {
            e.key(k, &mut clip, &mut sys);
        }
        e.key(Key::Enter, &mut clip, &mut sys);
        e.key(Key::Char('y'), &mut clip, &mut sys);
        assert_eq!(text(&e), "  xone two\n  y");
        for want in ["  xone two\n  ", "  xone two", "  xone", "  x", "  x"] {
            e.key(Key::Ctrl(b'z'), &mut clip, &mut sys);
            assert_eq!(text(&e), want);
        }
    }

    #[test]
    fn finds_text_and_starts_over_at_the_end() {
        let (mut e, mut sys, mut clip) = start("Error one\nfine\nan error");
        let mut keys = |e: &mut Editor, list: &[Key]| list.iter().for_each(|k| e.key(*k, &mut clip, &mut sys));
        keys(&mut e, &[Key::Ctrl(b'f'), Key::Char('e'), Key::Char('r'), Key::Char('r')]);
        assert_eq!(e.selection(), Some(((0, 0), (0, 3))));
        keys(&mut e, &[Key::Enter]);
        assert_eq!(e.selection(), Some(((2, 3), (2, 6))));
        keys(&mut e, &[Key::Enter]);
        assert_eq!(e.selection(), Some(((0, 0), (0, 3))));
        keys(&mut e, &[Key::Char('x')]);
        assert_eq!(e.status, Some((false, "There is no \"errx\"".to_string())));
        keys(&mut e, &[Key::Escape, Key::Char('E')]);
        assert_eq!(text(&e), "Eor one\nfine\nan error");
    }

    #[test]
    fn a_file_that_somebody_else_wrote_is_not_lost() {
        let (mut e, mut sys, mut clip) = start("mine");
        e.key(Key::Char('+'), &mut clip, &mut sys);
        sys.files.insert("/t".into(), Some(b"theirs".to_vec()));
        e.key(Key::Save, &mut clip, &mut sys);
        assert_eq!(sys.files["/t"], Some(b"theirs".to_vec()));
        e.key(Key::Save, &mut clip, &mut sys);
        assert_eq!(sys.files["/t"], Some(b"+mine".to_vec()));
        e.key(Key::Char('+'), &mut clip, &mut sys);
        e.key(Key::Save, &mut clip, &mut sys);
        assert_eq!(sys.files["/t"], Some(b"++mine".to_vec()));
        assert!(!e.modified());
    }

    #[test]
    fn several_cursors_type_together() {
        let (mut e, mut sys, mut clip) = start("cat dog cat\n cat");
        let mut keys = |e: &mut Editor, list: &[Key]| list.iter().for_each(|k| e.key(*k, &mut clip, &mut sys));
        keys(&mut e, &[Key::Ctrl(b'd'); 5]);
        assert_eq!((e.selection(), e.marks.len()), (Some(((1, 1), (1, 4))), 2));
        keys(&mut e, &[Key::Char('o'), Key::Char('x'), Key::Char('!'), Key::Backspace]);
        assert_eq!(text(&e), "ox dog ox\n ox");
        keys(&mut e, &[Key::Left, Key::Char('_')]);
        assert_eq!(text(&e), "ox dog ox\n o_x");
        keys(&mut e, &[Key::Ctrl(b'z'); 5]);
        assert_eq!(text(&e), "cat dog cat\n cat");
        assert!(!e.modified());
        keys(&mut e, &[Key::Ctrl(b'y'); 4]);
        assert_eq!(text(&e), "ox dog ox\n ox");
    }

    #[test]
    fn replaces_one_by_one_or_all() {
        let (mut e, mut sys, mut clip) = start("a b a\na A");
        let mut keys = |e: &mut Editor, list: &[Key]| list.iter().for_each(|k| e.key(*k, &mut clip, &mut sys));
        keys(&mut e, &[Key::Ctrl(b'h'), Key::Char('a'), Key::Tab, Key::Char('x'), Key::Char('y'), Key::Enter]);
        assert_eq!(text(&e), "xy b a\na A");
        keys(&mut e, &[Key::Ctrl(b'a')]);
        assert_eq!(text(&e), "xy b xy\nxy xy");
        keys(&mut e, &[Key::Escape, Key::Ctrl(b'z')]);
        assert_eq!(text(&e), "xy b a\na A");
    }

    #[test]
    fn comments_lines_and_takes_that_back() {
        let (mut e, mut sys, mut clip) = start("  a\n\n    b\nc");
        e.path = Some("/t.rs".into());
        let mut keys = |e: &mut Editor, list: &[Key]| list.iter().for_each(|k| e.key(*k, &mut clip, &mut sys));
        let two = [held(Arrow::Down, true, false), held(Arrow::Down, true, false), Key::Ctrl(b'/')];
        keys(&mut e, &two);
        assert_eq!(text(&e), "  // a\n\n  //   b\nc");
        keys(&mut e, &[Key::Up, Key::Up]);
        keys(&mut e, &two);
        assert_eq!(text(&e), "  a\n\n    b\nc");
        keys(&mut e, &[Key::Ctrl(b'z'), Key::Ctrl(b'z')]);
        assert_eq!(text(&e), "  a\n\n    b\nc");
    }

    /// Random edits on random text: undoing all of them always gives the start.
    #[test]
    fn undo_always_gets_back() {
        let mut random = 3u64;
        let mut next = |n: usize| {
            random = random.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (random >> 33) as usize % n
        };
        let arrows = [Arrow::Left, Arrow::Right, Arrow::Up, Arrow::Down, Arrow::Home, Arrow::End, Arrow::PageUp, Arrow::PageDown];
        for _ in 0..200 {
            let begin = "one two\n\n  ثلاثة four\nfive";
            let (mut e, mut sys, mut clip) = start(begin);
            for _ in 0..80 {
                let k = match next(9) {
                    0 | 1 => held(arrows[next(8)], next(2) == 0, next(2) == 0),
                    2 => Key::Enter,
                    3 => Key::Backspace,
                    4 => Key::Delete,
                    5 => Key::Ctrl([b'x', b'c', b'v', b'v', b'z', b'y', b'd', b'd', b'/'][next(9)]),
                    _ => Key::Char(['a', ' ', 'ب', '\t'][next(4)]),
                };
                e.key(k, &mut clip, &mut sys);
                clip.truncate(clip.char_indices().nth(50).map_or(clip.len(), |(i, _)| i));
            }
            let end = text(&e);
            let n = e.undo.len();
            (0..n).for_each(|_| e.undo());
            assert_eq!(text(&e), begin);
            (0..n).for_each(|_| e.redo());
            assert_eq!(text(&e), end);
        }
    }
}
