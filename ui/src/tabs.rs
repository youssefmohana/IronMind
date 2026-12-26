//! The files open in the editor, each with its own cursor and undo.

use crate::arabic::tr;
use crate::canvas::{Font, Rect};
use crate::desktop::{Action, Ui};
use crate::editor::Editor;
use crate::theme::theme;
use crate::{Arrow, Key, System};
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

const STRIP: i32 = 28;
const MOST: usize = 20;

pub struct Tabs {
    list: Vec<Editor>,
    at: usize,
    /// Ctrl+W again throws the changes away.
    sure: bool,
    /// Choosing a file by its name.
    find: Option<Find>,
}

struct Find {
    all: Vec<String>,
    typed: String,
    /// The best places in `all`.
    shown: Vec<usize>,
    at: usize,
}

/// Rows of the list of names.
const ROWS: usize = 12;

impl Find {
    /// Every word typed must be in the path. Best is one whose name begins with the
    /// first, then one that has it in its name, and short paths before long ones.
    fn look(&mut self) {
        let typed = self.typed.to_lowercase();
        let words: Vec<&str> = typed.split_whitespace().collect();
        let first = words.first().copied().unwrap_or("");
        let score = |p: &str| {
            let p = p.to_lowercase();
            let name = p.rsplit('/').next().unwrap_or("");
            let place = if name.starts_with(first) { 0 } else { 1 + !name.contains(first) as usize };
            words.iter().all(|w| p.contains(w)).then_some((place, p.len()))
        };
        let mut found: Vec<_> = self.all.iter().enumerate().filter_map(|(i, p)| Some((score(p)?, i))).collect();
        found.sort_unstable();
        self.shown = found.into_iter().take(ROWS).map(|f| f.1).collect();
        self.at = 0;
    }
}

impl Tabs {
    pub fn new() -> Self {
        Tabs { list: vec![Editor::new()], at: 0, sure: false, find: None }
    }

    fn now(&mut self) -> &mut Editor {
        &mut self.list[self.at]
    }

    /// Show a file, in a tab of its own.
    pub fn open(&mut self, path: String, sys: &mut impl System) -> Result<(), String> {
        if let Some(i) = self.list.iter().position(|e| e.path() == Some(&path)) {
            self.at = i;
            // Without changes of ours, show what the file has now.
            return if self.now().modified() { Ok(()) } else { self.now().load(path, sys) };
        }
        if self.now().path().is_none() {
            return self.now().load(path, sys);
        }
        if self.list.len() == MOST {
            return Err("too many files are open, close one with Ctrl+W".into());
        }
        let mut new = Editor::new();
        new.load(path, sys)?;
        self.list.insert(self.at + 1, new);
        self.at += 1;
        Ok(())
    }

    /// Put the cursor of the file in front on a line, from 1.
    pub fn show_line(&mut self, line: usize) {
        self.now().show_line(line);
    }

    fn close(&mut self) {
        if self.now().modified() && !core::mem::replace(&mut self.sure, true) {
            return self.now().fail("Not saved. Ctrl+W again closes it and loses the changes.".into());
        }
        self.list.remove(self.at);
        if self.list.is_empty() {
            self.list.push(Editor::new());
        }
        self.at = self.at.min(self.list.len() - 1);
        self.sure = false;
    }

    /// Whether a list of names is open, which takes the keys.
    fn find_key(&mut self, key: Key, sys: &mut impl System) -> bool {
        let Some(f) = &mut self.find else { return false };
        match key {
            Key::Char(c) if !c.is_control() && f.typed.len() < 100 => f.typed.push(c),
            Key::Backspace => drop(f.typed.pop()),
            Key::Down => {
                f.at = (f.at + 1).min(f.shown.len().saturating_sub(1));
                return true;
            }
            Key::Up => {
                f.at = f.at.saturating_sub(1);
                return true;
            }
            Key::Enter => {
                let path = f.shown.get(f.at).map(|&i| f.all[i].clone());
                self.find = None;
                if let Some(Err(e)) = path.map(|p| self.open(p, sys)) {
                    self.now().fail(e);
                }
                return true;
            }
            _ => {
                self.find = None;
                return key == Key::Escape;
            }
        }
        f.look();
        true
    }

    /// Take what the model answered since the last time. Whether there was something.
    pub fn poll(&mut self, sys: &mut impl System) -> bool {
        self.now().poll(sys)
    }

    pub fn wheel(&mut self, n: i32) {
        self.now().wheel(n);
    }

    pub fn key(&mut self, key: Key, clip: &mut String, sys: &mut impl System) {
        if self.find_key(key, sys) {
            return;
        }
        if key == Key::Ctrl(b'p') {
            let mut find = Find { all: sys.names("/"), typed: String::new(), shown: Vec::new(), at: 0 };
            find.look();
            self.find = Some(find);
            return;
        }
        let n = self.list.len();
        self.sure &= key == Key::Ctrl(b'w');
        match key {
            Key::Ctrl(b'w') => self.close(),
            Key::Held { arrow: Arrow::PageDown, ctrl: true, .. } => self.at = (self.at + 1) % n,
            Key::Held { arrow: Arrow::PageUp, ctrl: true, .. } => self.at = (self.at + n - 1) % n,
            k => self.now().key(k, clip, sys),
        }
    }

    pub fn click(&mut self, action: Action, mouse: (i32, i32), sys: &mut impl System) {
        match action {
            Action::Tab(i) if i < self.list.len() => self.at = i,
            a => self.now().click(a, mouse, sys),
        }
    }

    pub fn point(&mut self, mouse: (i32, i32)) {
        self.now().point(mouse);
    }

    pub fn draw(&mut self, ui: &mut Ui, area: Rect, focused: bool) {
        self.draw_files(ui, area, focused);
        let Some(f) = &self.find else { return };
        let r = Rect::new(area.x + area.w / 10, area.y + 40, area.w * 8 / 10, 50 + f.shown.len().max(1) as i32 * 24);
        ui.canvas.shadow(r, 20, 180);
        ui.canvas.round(r, 10, theme().title);
        ui.canvas.outline(r, 10, theme().accent, 170);
        let x = ui.canvas.text(r.x + 16, r.y + 12, tr("Open: "), theme().accent, Font::Regular);
        let x = ui.canvas.text(x, r.y + 12, &f.typed, theme().text, Font::Regular);
        ui.canvas.fill(Rect::new(x + 1, r.y + 12, 2, 16), theme().accent);
        if f.shown.is_empty() {
            ui.canvas.text(r.x + 16, r.y + 44, tr("No file has that in its path"), theme().dim, Font::Regular);
        }
        for (k, &i) in f.shown.iter().enumerate() {
            let row = Rect::new(r.x + 8, r.y + 40 + k as i32 * 24, r.w - 16, 24);
            if k == f.at {
                ui.canvas.round(row, 6, theme().selected);
            }
            ui.canvas.text(row.x + 8, row.y + 4, crate::deck::tail(&f.all[i], row.w - 16), theme().text, Font::Regular);
        }
    }

    fn draw_files(&mut self, ui: &mut Ui, area: Rect, focused: bool) {
        let n = self.list.len() as i32;
        if n < 2 {
            return self.now().draw(ui, area, focused);
        }
        let w = ((area.w - 16) / n).min(170);
        for (i, e) in self.list.iter().enumerate() {
            let tab = Rect::new(area.x + 8 + i as i32 * w, area.y + 6, w - 4, STRIP - 6);
            let here = i == self.at;
            if here || ui.hovers(Action::Tab(i)) {
                ui.canvas.round(tab, 6, if here { theme().selected } else { theme().button });
            }
            let name = e.path().and_then(|p| p.rsplit('/').next()).unwrap_or("");
            let end = ui.canvas.text(tab.x + 8, tab.y + 4, &Font::Small.fit(name, tab.w - 26), if here { theme().text } else { theme().dim }, Font::Small);
            if e.modified() {
                ui.canvas.disc((end + 8) * 16, (tab.y + 11) * 16, 3 * 16, theme().accent);
            }
            ui.hit(tab, Action::Tab(i));
        }
        self.now().draw(ui, Rect { y: area.y + STRIP, h: area.h - STRIP, ..area }, focused);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::tests::Fake;

    #[test]
    fn files_open_by_a_part_of_their_name() {
        let mut sys = Fake::default();
        for name in ["/p/readme", "/p/src/main.rs", "/q/main.rs", "/domain/x"] {
            sys.files.insert(name.into(), Some(name.into()));
        }
        let (mut t, mut clip) = (Tabs::new(), String::new());
        let mut keys = |t: &mut Tabs, list: &str| {
            t.key(Key::Ctrl(b'p'), &mut clip, &mut sys);
            for c in list.chars() {
                t.key(if c == '\n' { Key::Enter } else { Key::Char(c) }, &mut clip, &mut sys);
            }
        };
        keys(&mut t, "main\n");
        assert_eq!(t.now().path(), Some("/q/main.rs"), "the shorter path first");
        keys(&mut t, "main src\n");
        assert_eq!(t.now().path(), Some("/p/src/main.rs"));
        keys(&mut t, "nothing\n");
        assert!(t.find.is_none() && t.list.len() == 2);
    }

    #[test]
    fn each_file_has_a_tab_and_keeps_its_changes() {
        let mut sys = Fake::default();
        for name in ["/a", "/b"] {
            sys.files.insert(name.into(), Some(name.into()));
        }
        let (mut t, mut clip) = (Tabs::new(), String::new());
        t.open("/a".into(), &mut sys).unwrap();
        t.key(Key::Char('x'), &mut clip, &mut sys);
        t.open("/b".into(), &mut sys).unwrap();
        assert!(t.open("/none".into(), &mut sys).is_err());
        assert_eq!((t.list.len(), t.at), (2, 1));
        t.open("/a".into(), &mut sys).unwrap();
        assert!(t.at == 0 && t.now().modified());
        t.key(Key::Ctrl(b'w'), &mut clip, &mut sys);
        assert_eq!(t.list.len(), 2, "asks first");
        t.key(Key::Ctrl(b'w'), &mut clip, &mut sys);
        assert_eq!((t.list.len(), t.now().path()), (1, Some("/b")));
        t.key(Key::Ctrl(b'w'), &mut clip, &mut sys);
        assert_eq!((t.list.len(), t.now().path()), (1, None));
    }
}
