//! The file manager.

use crate::arabic::tr;
use crate::theme::theme;
use crate::canvas::{Canvas, Font, Rect};
use crate::desktop::{Action, Ui};
use crate::{FileRow, Key, System};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

const ROW: i32 = 28;
const MAX_NAME: usize = 60;

#[derive(Clone, Copy, PartialEq)]
enum Naming {
    File,
    Folder,
    /// The selected one gets another name.
    Other,
}

/// Deleted files lie here, so that a click brings them back.
const TRASH: &str = ".trash";
/// As many as this; older ones go for good.
const MOST_TRASH: usize = 20;

pub struct Files {
    /// Open folder. The top folder is "/", others end without a slash.
    folder: String,
    rows: Vec<FileRow>,
    usage: Option<(u64, u64)>,
    error: Option<String>,
    selected: Option<String>,
    naming: Option<(Naming, String)>,
    /// (from, to) of what the last rename or delete did.
    undo: Option<(String, String)>,
    top: usize,
    visible: usize,
}

pub fn file_size(n: u64) -> String {
    match n {
        0..=1023 => format!("{n} B"),
        1024..=1048575 => format!("{}.{} KB", n >> 10, (n & 1023) * 10 >> 10),
        _ => format!("{}.{} MB", n >> 20, (n & 0xF_FFFF) * 10 >> 20),
    }
}

impl Files {
    pub fn new() -> Self {
        Files {
            folder: "/".into(),
            rows: Vec::new(),
            usage: None,
            error: None,
            selected: None,
            naming: None,
            undo: None,
            top: 0,
            visible: 1,
        }
    }

    pub fn path_of(&self, name: &str) -> String {
        if self.folder == "/" {
            format!("/{name}")
        } else {
            format!("{}/{name}", self.folder)
        }
    }

    /// Read the open folder again. Goes back to the top if it is gone.
    pub fn reload(&mut self, sys: &mut impl System) {
        let mut list = sys.list(&self.folder);
        if list.is_err() && self.folder != "/" {
            self.folder = "/".into();
            list = sys.list("/");
        }
        self.usage = sys.disk_usage();
        match list {
            Ok(rows) => self.rows = rows,
            Err(e) => {
                self.rows.clear();
                self.error = Some(e);
            }
        }
        if !self.rows.iter().any(|r| Some(&r.name) == self.selected.as_ref()) {
            self.selected = None;
        }
        self.top = self.top.min(self.rows.len().saturating_sub(1));
    }

    fn position(&self) -> Option<usize> {
        self.rows.iter().position(|r| Some(&r.name) == self.selected.as_ref())
    }

    fn select(&mut self, i: usize) {
        if let Some(r) = self.rows.get(i) {
            self.selected = Some(r.name.clone());
            self.error = None;
            self.top = self.top.clamp((i + 1).saturating_sub(self.visible), i);
        }
    }

    /// Open the selected folder here, or return the path of the selected file.
    fn open(&mut self, sys: &mut impl System) -> Option<String> {
        let row = self.rows.get(self.position()?)?;
        let path = self.path_of(&row.name);
        if !row.dir {
            return Some(path);
        }
        self.enter(path, sys);
        None
    }

    fn enter(&mut self, folder: String, sys: &mut impl System) {
        self.folder = folder;
        self.selected = None;
        self.error = None;
        self.top = 0;
        self.reload(sys);
    }

    fn up(&mut self, sys: &mut impl System) {
        let parent = match self.folder.rsplit_once('/') {
            Some((p, _)) if !p.is_empty() => p.to_string(),
            _ => "/".into(),
        };
        self.enter(parent, sys);
    }

    pub fn fail(&mut self, message: String) {
        self.error = Some(message);
    }

    fn rename(&mut self) {
        if let Some(name) = &self.selected {
            self.naming = Some((Naming::Other, name.clone()));
        }
    }

    /// Move it, and remember how to take that back.
    fn change(&mut self, from: String, to: String, sys: &mut impl System) {
        match sys.rename(&from, &to) {
            Ok(()) => (self.undo, self.error) = (Some((from, to)), None),
            Err(e) => self.error = Some(e),
        }
        self.reload(sys);
    }

    fn delete(&mut self, sys: &mut impl System) {
        let Some(name) = self.selected.clone() else { return };
        let from = self.path_of(&name);
        let trash = format!("{}/{TRASH}", sys.home().trim_end_matches('/'));
        // What lies in the trash already goes for good.
        if from == trash || self.folder == trash {
            self.undo = None;
            self.error = if from == trash { empty(sys, &from, 0) } else { erase(sys, &from) }.err();
            return self.reload(sys);
        }
        if let Err(e) = sys.list(&trash).map(|_| ()).or_else(|_| sys.make_dir(&trash)) {
            self.error = Some(e);
            return;
        }
        // Their names begin with the time, so the oldest come first.
        self.error = empty(sys, &trash, MOST_TRASH - 1).err();
        let to = format!("{trash}/{:012} {name}", sys.stats().time * 100 + sys.stats().uptime_ms / 10 % 100);
        self.change(from, to, sys);
    }

    fn back(&mut self, sys: &mut impl System) {
        let Some((from, to)) = &self.undo else { return };
        self.error = sys.rename(to, from).err();
        if self.error.is_none() {
            self.undo = None;
        }
        self.reload(sys);
    }

    /// Returns a file to open in the editor.
    pub fn click(&mut self, action: Action, sys: &mut impl System) -> Option<String> {
        match action {
            Action::Row(i) => {
                // A click on the selected row opens it.
                if self.position() == Some(i) {
                    return self.open(sys);
                }
                self.select(i);
            }
            Action::Up => self.up(sys),
            Action::NewFile => self.naming = Some((Naming::File, String::new())),
            Action::NewFolder => self.naming = Some((Naming::Folder, String::new())),
            Action::Rename => self.rename(),
            Action::Delete => self.delete(sys),
            Action::Undo => self.back(sys),
            _ => {}
        }
        None
    }

    /// Returns a file to open in the editor.
    pub fn key(&mut self, key: Key, sys: &mut impl System) -> Option<String> {
        if let Some((kind, name)) = &mut self.naming {
            match key {
                Key::Char(c) if c != '/' && !c.is_control() && name.len() < MAX_NAME => name.push(c),
                Key::Backspace => {
                    name.pop();
                }
                Key::Escape => self.naming = None,
                Key::Enter if !name.trim().is_empty() => {
                    let (kind, name) = (*kind, name.trim().to_string());
                    self.naming = None;
                    let path = self.path_of(&name);
                    if let (Naming::Other, Some(old)) = (kind, self.selected.clone()) {
                        if old != name {
                            self.change(self.path_of(&old), path, sys);
                            self.selected = Some(if self.error.is_none() { name } else { old });
                        }
                        return None;
                    }
                    let result = if self.rows.iter().any(|r| r.name == name) {
                        Err("that name is already in use".to_string())
                    } else if kind == Naming::Folder {
                        sys.make_dir(&path)
                    } else {
                        sys.write(&path, b"")
                    };
                    self.error = result.err();
                    self.reload(sys);
                    if self.error.is_none() {
                        self.selected = Some(name);
                        if kind == Naming::File {
                            return Some(path);
                        }
                    }
                }
                _ => {}
            }
            return None;
        }
        let last = self.rows.len().saturating_sub(1);
        match key {
            Key::Down => self.select(self.position().map_or(0, |i| (i + 1).min(last))),
            Key::Up => self.select(self.position().map_or(0, |i| i.saturating_sub(1))),
            Key::PageDown => self.select((self.position().unwrap_or(0) + self.visible).min(last)),
            Key::PageUp => self.select(self.position().unwrap_or(0).saturating_sub(self.visible)),
            Key::Enter => return self.open(sys),
            Key::Backspace => self.up(sys),
            Key::Delete => self.delete(sys),
            Key::Ctrl(b'r') => self.rename(),
            Key::Ctrl(b'z') => self.back(sys),
            _ => {}
        }
        None
    }

    pub fn draw(&mut self, ui: &mut Ui, area: Rect, focused: bool) {
        let r = area.inset(14);
        let mut x = r.x;
        for (label, action, w) in [
            ("Up", Action::Up, 44),
            ("New file", Action::NewFile, 90),
            ("New folder", Action::NewFolder, 110),
            ("Rename", Action::Rename, 80),
            ("Delete", Action::Delete, 70),
            ("Undo", Action::Undo, 58),
        ] {
            if action == Action::Undo && self.undo.is_none() {
                break;
            }
            ui.button(Rect::new(x, r.y, w, 30), label, action, action == Action::Undo);
            x += w + 8;
        }
        if let Some((used, total)) = self.usage {
            let text = format!("{} {}", file_size(total - used), tr("free"));
            let tx = r.right() - Font::Regular.width(&text);
            if tx > x {
                ui.canvas.text(tx, r.y + 7, &text, theme().dim, Font::Regular);
            }
        }
        let mut y = r.y + 42;
        ui.canvas.text(r.x, y, &Font::Bold.fit(&self.folder, r.w), theme().accent, Font::Bold);
        y += 24;
        ui.canvas.fill(Rect::new(r.x, y, r.w, 1), theme().line);
        y += 4;

        let footer = Rect::new(r.x, r.bottom() - 20, r.w, 20);
        let list = Rect::new(r.x, y, r.w, footer.y - y - 4);
        self.visible = (list.h / ROW).max(1) as usize;
        if self.rows.is_empty() && self.error.is_none() {
            ui.canvas.text(r.x + 8, y + 8, tr("This folder is empty."), theme().dim, Font::Regular);
        }
        for (i, row) in self.rows.iter().enumerate().skip(self.top).take(self.visible) {
            let line = Rect::new(list.x, list.y + (i - self.top) as i32 * ROW, list.w, ROW);
            let selected = self.selected.as_ref() == Some(&row.name);
            if selected {
                ui.canvas.round(line, 5, if focused { theme().button_hover } else { theme().button });
            }
            icon(&mut ui.canvas, line.x + 8, line.y + 7, row.dir);
            let size = if row.dir { String::new() } else { file_size(row.size) };
            let sx = line.right() - 8 - Font::Regular.width(&size);
            let name = Font::Regular.fit(&row.name, sx - line.x - 48);
            ui.canvas.text(line.x + 32, line.y + 6, &name, theme().text, Font::Regular);
            ui.canvas.text(sx, line.y + 6, &size, theme().dim, Font::Regular);
            ui.hit(line, Action::Row(i));
        }

        if let Some((kind, name)) = &self.naming {
            let label = match kind {
                Naming::File => "Name of the new file: ",
                Naming::Folder => "Name of the new folder: ",
                Naming::Other => "New name: ",
            };
            let x = ui.canvas.text(footer.x, footer.y + 2, tr(label), theme().dim, Font::Regular);
            let x = ui.canvas.text(x, footer.y + 2, name, theme().text, Font::Regular);
            ui.canvas.fill(Rect::new(x + 1, footer.y + 2, 2, 16), theme().accent);
        } else if let Some(e) = &self.error {
            ui.canvas.text(footer.x, footer.y + 2, e, theme().red, Font::Regular);
        } else {
            let text = tr("Enter open   Del delete   Ctrl+R rename   Ctrl+Z undo");
            ui.canvas.text(footer.x, footer.y + 2, text, theme().dim, Font::Regular);
        }
    }
}

/// Remove a file, or a folder with all that is in it.
fn erase(sys: &mut impl System, path: &str) -> Result<(), String> {
    for row in sys.list(path).unwrap_or_default() {
        erase(sys, &format!("{path}/{}", row.name))?;
    }
    sys.remove(path)
}

/// Leave only the newest `most` things in the folder.
fn empty(sys: &mut impl System, folder: &str, most: usize) -> Result<(), String> {
    let mut names: Vec<String> = sys.list(folder)?.into_iter().map(|r| r.name).collect();
    names.sort_unstable();
    names.iter().take(names.len().saturating_sub(most)).try_for_each(|n| erase(sys, &format!("{folder}/{n}")))
}

fn icon(c: &mut Canvas, x: i32, y: i32, dir: bool) {
    if dir {
        c.round(Rect::new(x, y, 8, 5), 2, theme().accent);
        c.round(Rect::new(x, y + 2, 16, 11), 2, theme().accent);
    } else {
        c.round(Rect::new(x + 2, y, 11, 14), 2, theme().dim);
        for i in 0..3 {
            c.fill(Rect::new(x + 5, y + 4 + 3 * i, 5, 1), theme().panel);
        }
    }
}
