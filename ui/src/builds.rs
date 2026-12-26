//! The Build Board: a row for each project, with its last result, its last times and
//! the first thing that is wrong. A row turns red when a build breaks, not while it runs.

use crate::arabic::tr;
use crate::canvas::{Font, Rect};
use crate::desktop::{Action, Ui};
use crate::theme::theme;
use crate::{BuildRow, Key};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

const ROW: i32 = 74;

#[derive(Default)]
pub struct Board {
    pub rows: Vec<BuildRow>,
    at: usize,
}

/// What a key or click asks the desktop for.
#[derive(Debug, PartialEq)]
pub enum Ask {
    /// Open a file at a line, from 1.
    See(String, usize),
    Run(String),
}

impl Board {
    pub fn key(&mut self, key: Key) -> Option<Ask> {
        let last = self.rows.len().checked_sub(1)?;
        self.at = self.at.min(last);
        let row = &self.rows[self.at];
        let run = |what: &str| Some(Ask::Run(format!("cd '{}' && iron {what}", row.project)));
        match key {
            Key::Down | Key::Tab => self.at = (self.at + 1).min(last),
            Key::Up => self.at = self.at.saturating_sub(1),
            Key::Enter => return row.problem.as_ref().map(|(file, line, _)| Ask::See(file.clone(), *line)),
            Key::Char('b' | 'B') => return run("build"),
            Key::Char('t' | 'T') => return run("test"),
            Key::Char('w' | 'W') => return run(if row.what == "test" { "watch test" } else { "watch" }),
            _ => {}
        }
        None
    }

    pub fn click(&mut self, action: Action) -> Option<Ask> {
        match action {
            Action::Row(i) if i == self.at => self.key(Key::Enter),
            Action::Row(i) => {
                self.at = i;
                None
            }
            _ => None,
        }
    }

    pub fn draw(&self, ui: &mut Ui, area: Rect, focused: bool) {
        let r = area.inset(14);
        if self.rows.is_empty() {
            ui.canvas.text(r.x, r.y, tr("No project was built yet"), theme().text, Font::Bold);
            ui.canvas.text(r.x, r.y + 26, tr("In a project's folder, type: iron build"), theme().dim, Font::Regular);
            return;
        }
        for (i, b) in self.rows.iter().enumerate() {
            let row = Rect::new(r.x, r.y + i as i32 * ROW, r.w, ROW - 8);
            if row.bottom() > r.bottom() - 24 {
                break;
            }
            ui.canvas.round(row, 10, if i == self.at { theme().selected } else { theme().card });
            if i == self.at && focused {
                ui.canvas.outline(row, 10, theme().accent, 256);
            }
            // A word, not only a colour.
            let (word, color) = match b.ok {
                Some(true) => (tr("OK"), theme().teal),
                Some(false) => (tr("BAD"), theme().red),
                None => ("-", theme().dim),
            };
            ui.canvas.text(row.x + 12, row.y + 9, word, color, Font::Bold);
            let times = Rect::new(row.right() - 170, row.y + 8, 158, 26);
            let name = Font::Bold.fit(&b.project, times.x - row.x - 80);
            ui.canvas.text(row.x + 62, row.y + 9, &name, theme().text, Font::Bold);
            let took = b.times.last().map_or(String::new(), |ms| format!("{}.{} s", ms / 1000, ms % 1000 / 100));
            let state = if b.running { tr("running") } else { tr("ended") };
            let detail = match &b.problem {
                Some((file, line, text)) => format!("{}:{line}  {text}", file.strip_prefix(&b.project).map_or(file.as_str(), |f| f.trim_start_matches('/'))),
                None => format!("{} \u{b7} {state} \u{b7} {took}", b.what),
            };
            ui.canvas.text(row.x + 62, row.y + 36, &Font::Regular.fit(&detail, row.w - 80), if b.problem.is_some() { theme().red } else { theme().dim }, Font::Regular);
            let most = b.times.iter().copied().max().unwrap_or(1).max(1);
            for (k, ms) in b.times.iter().enumerate() {
                let h = ((*ms as i64 * times.h as i64 / most as i64) as i32).max(2);
                ui.canvas.fill(Rect::new(times.x + k as i32 * 8, times.bottom() - h, 6, h), theme().cyan);
            }
            ui.hit(row, Action::Row(i));
        }
        ui.canvas.text(r.x, r.bottom() - 16, tr("Enter: first problem   B: build   T: test   W: watch"), theme().dim, Font::Regular);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_open_the_first_problem_and_build_again() {
        let mut b = Board::default();
        assert_eq!(b.key(Key::Enter), None);
        let bad = BuildRow { project: "/p".into(), what: "test", problem: Some(("/p/a.rs".into(), 7, "no".into())), ..BuildRow::default() };
        b.rows = vec![BuildRow { project: "/q".into(), what: "build", ..BuildRow::default() }, bad];
        assert_eq!(b.key(Key::Enter), None);
        assert_eq!(b.key(Key::Char('w')), Some(Ask::Run("cd '/q' && iron watch".into())));
        b.key(Key::Down);
        b.key(Key::Down);
        assert_eq!(b.key(Key::Enter), Some(Ask::See("/p/a.rs".into(), 7)));
        assert_eq!(b.key(Key::Char('w')), Some(Ask::Run("cd '/p' && iron watch test".into())));
        assert_eq!(b.click(Action::Row(1)), Some(Ask::See("/p/a.rs".into(), 7)));
    }
}
