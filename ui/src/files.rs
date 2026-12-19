//! The file manager and the text editor.

use crate::canvas::{Canvas, Font, Rect};
use crate::desktop::{theme, Action, Ui};
use crate::{FileRow, Key, System};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

const ROW: i32 = 28;
const MAX_NAME: usize = 60;
/// Largest file the editor opens.
const MAX_TEXT: usize = 256 << 10;

#[derive(Clone, Copy, PartialEq)]
enum Naming {
    File,
    Folder,
}

pub struct Files {
    /// Open folder. The top folder is "/", others end without a slash.
    folder: String,
    rows: Vec<FileRow>,
    usage: Option<(u64, u64)>,
    error: Option<String>,
    selected: Option<String>,
    naming: Option<(Naming, String)>,
    /// Delete was clicked once and needs a second click.
    confirm: bool,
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
            confirm: false,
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
            self.confirm = false;
        }
        self.top = self.top.min(self.rows.len().saturating_sub(1));
    }

    fn position(&self) -> Option<usize> {
        self.rows.iter().position(|r| Some(&r.name) == self.selected.as_ref())
    }

    fn select(&mut self, i: usize) {
        if let Some(r) = self.rows.get(i) {
            self.selected = Some(r.name.clone());
            self.confirm = false;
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

    /// Returns a file to open in the editor.
    pub fn click(&mut self, action: Action, sys: &mut impl System) -> Option<String> {
        if action != Action::Delete {
            self.confirm = false;
        }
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
            Action::Delete => {
                let Some(name) = self.selected.clone() else { return None };
                if !self.confirm {
                    self.confirm = true;
                    return None;
                }
                self.confirm = false;
                self.error = sys.remove(&self.path_of(&name)).err();
                self.reload(sys);
            }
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
            Key::Escape => self.confirm = false,
            _ => {}
        }
        None
    }

    pub fn draw(&mut self, ui: &mut Ui, area: Rect, focused: bool) {
        let r = area.inset(14);
        let delete = if self.confirm { "Really?" } else { "Delete" };
        let mut x = r.x;
        for (label, action, w) in [
            ("Up", Action::Up, 44),
            ("New file", Action::NewFile, 90),
            ("New folder", Action::NewFolder, 110),
            (delete, Action::Delete, 76),
        ] {
            ui.button(Rect::new(x, r.y, w, 30), label, action, action == Action::Delete && self.confirm);
            x += w + 8;
        }
        if let Some((used, total)) = self.usage {
            let text = format!("{} free", file_size(total - used));
            let tx = r.right() - Font::Regular.width(&text);
            if tx > x {
                ui.canvas.text(tx, r.y + 7, &text, theme::DIM, Font::Regular);
            }
        }
        let mut y = r.y + 42;
        ui.canvas.text(r.x, y, &Font::Bold.fit(&self.folder, r.w), theme::ACCENT, Font::Bold);
        y += 24;
        ui.canvas.fill(Rect::new(r.x, y, r.w, 1), theme::LINE);
        y += 4;

        let footer = Rect::new(r.x, r.bottom() - 20, r.w, 20);
        let list = Rect::new(r.x, y, r.w, footer.y - y - 4);
        self.visible = (list.h / ROW).max(1) as usize;
        if self.rows.is_empty() && self.error.is_none() {
            ui.canvas.text(r.x + 8, y + 8, "This folder is empty.", theme::DIM, Font::Regular);
        }
        for (i, row) in self.rows.iter().enumerate().skip(self.top).take(self.visible) {
            let line = Rect::new(list.x, list.y + (i - self.top) as i32 * ROW, list.w, ROW);
            let selected = self.selected.as_ref() == Some(&row.name);
            if selected {
                ui.canvas.round(line, 5, if focused { theme::BUTTON_HOVER } else { theme::BUTTON });
            }
            icon(&mut ui.canvas, line.x + 8, line.y + 7, row.dir);
            let size = if row.dir { String::new() } else { file_size(row.size) };
            let sx = line.right() - 8 - Font::Regular.width(&size);
            let name = Font::Regular.fit(&row.name, sx - line.x - 48);
            ui.canvas.text(line.x + 32, line.y + 6, &name, theme::TEXT, Font::Regular);
            ui.canvas.text(sx, line.y + 6, &size, theme::DIM, Font::Regular);
            ui.hit(line, Action::Row(i));
        }

        if let Some((kind, name)) = &self.naming {
            let label = if *kind == Naming::File { "Name of the new file: " } else { "Name of the new folder: " };
            let x = ui.canvas.text(footer.x, footer.y + 2, label, theme::DIM, Font::Regular);
            let x = ui.canvas.text(x, footer.y + 2, name, theme::TEXT, Font::Regular);
            ui.canvas.fill(Rect::new(x + 1, footer.y + 2, 2, 16), theme::ACCENT);
        } else if let Some(e) = &self.error {
            ui.canvas.text(footer.x, footer.y + 2, e, theme::RED, Font::Regular);
        } else if self.confirm {
            let text = format!("Click Really? to delete '{}' for good.", self.selected.as_deref().unwrap_or(""));
            ui.canvas.text(footer.x, footer.y + 2, &text, theme::ACCENT, Font::Regular);
        } else {
            let text = "Click a selected item again to open it.";
            ui.canvas.text(footer.x, footer.y + 2, text, theme::DIM, Font::Regular);
        }
    }
}

fn icon(c: &mut Canvas, x: i32, y: i32, dir: bool) {
    if dir {
        c.round(Rect::new(x, y, 8, 5), 2, theme::ACCENT);
        c.round(Rect::new(x, y + 2, 16, 11), 2, theme::ACCENT);
    } else {
        c.round(Rect::new(x + 2, y, 11, 14), 2, theme::DIM);
        for i in 0..3 {
            c.fill(Rect::new(x + 5, y + 4 + 3 * i, 5, 1), theme::PANEL);
        }
    }
}

pub struct Editor {
    path: Option<String>,
    /// ASCII only, so a column is also a byte position.
    lines: Vec<String>,
    row: usize,
    col: usize,
    top: usize,
    left: usize,
    modified: bool,
    status: Option<(bool, String)>,
    /// Where the text was last drawn, and the rows that fit.
    area: Rect,
    visible: usize,
}

const LINE_HEIGHT: i32 = 18;

impl Editor {
    pub fn new() -> Self {
        Editor {
            path: None,
            lines: Vec::new(),
            row: 0,
            col: 0,
            top: 0,
            left: 0,
            modified: false,
            status: None,
            area: Rect::default(),
            visible: 1,
        }
    }

    /// Open a file. On error, what was open before stays open.
    pub fn open(&mut self, path: String, sys: &mut impl System) -> Result<(), String> {
        if self.modified && self.path.as_ref() != Some(&path) {
            return Err("save or revert the file in the editor first".into());
        }
        if self.modified {
            return Ok(()); // already open, keep the changes
        }
        let data = sys.read(&path, MAX_TEXT)?;
        if !data.iter().all(|&b| (32..127).contains(&b) || b"\n\r\t".contains(&b)) {
            return Err("that is not a plain text file".into());
        }
        let text = String::from_utf8(data).map_err(|_| "that is not a plain text file")?;
        *self = Editor { area: self.area, visible: self.visible, ..Editor::new() };
        self.lines = text.split('\n').map(String::from).collect();
        self.path = Some(path);
        Ok(())
    }

    pub fn click(&mut self, action: Action, mouse: (i32, i32), sys: &mut impl System) {
        match action {
            Action::Save => self.save(sys),
            Action::Revert if self.modified => {
                if let Some(path) = self.path.clone() {
                    self.modified = false;
                    if let Err(e) = self.open(path, sys) {
                        self.modified = true;
                        self.status = Some((false, e));
                    }
                }
            }
            Action::Text if self.path.is_some() => {
                self.row = (self.top + ((mouse.1 - self.area.y) / LINE_HEIGHT).max(0) as usize).min(self.lines.len() - 1);
                let a = Font::Mono.advance();
                let col = self.left + ((mouse.0 - self.area.x + a / 2) / a).max(0) as usize;
                self.col = col.min(self.lines[self.row].len());
            }
            _ => {}
        }
    }

    fn save(&mut self, sys: &mut impl System) {
        if let Some(path) = &self.path {
            self.status = Some(match sys.write(path, self.lines.join("\n").as_bytes()) {
                Ok(()) => {
                    self.modified = false;
                    (true, "Saved".into())
                }
                Err(e) => (false, e),
            });
        }
    }

    pub fn key(&mut self, key: Key, sys: &mut impl System) {
        if self.path.is_none() {
            return;
        }
        let before = self.modified;
        let last = self.lines.len() - 1;
        match key {
            Key::Save => return self.save(sys),
            Key::Char(c) => self.insert(c.encode_utf8(&mut [0; 4])),
            Key::Tab => self.insert("    "),
            Key::Enter => {
                let rest = self.lines[self.row].split_off(self.col);
                self.row += 1;
                self.lines.insert(self.row, rest);
                self.col = 0;
                self.modified = true;
            }
            Key::Backspace => {
                if self.col > 0 {
                    self.col -= 1;
                    self.lines[self.row].remove(self.col);
                    self.modified = true;
                } else if self.row > 0 {
                    self.row -= 1;
                    self.col = self.lines[self.row].len();
                    self.join_next();
                }
            }
            Key::Delete => {
                if self.col < self.lines[self.row].len() {
                    self.lines[self.row].remove(self.col);
                    self.modified = true;
                } else if self.row < last {
                    self.join_next();
                }
            }
            Key::Left if self.col > 0 => self.col -= 1,
            Key::Left if self.row > 0 => {
                self.row -= 1;
                self.col = self.lines[self.row].len();
            }
            Key::Right if self.col < self.lines[self.row].len() => self.col += 1,
            Key::Right if self.row < last => {
                self.row += 1;
                self.col = 0;
            }
            Key::Up => self.row = self.row.saturating_sub(1),
            Key::Down => self.row = (self.row + 1).min(last),
            Key::PageUp => self.row = self.row.saturating_sub(self.visible),
            Key::PageDown => self.row = (self.row + self.visible).min(last),
            Key::Home => self.col = 0,
            Key::End => self.col = self.lines[self.row].len(),
            _ => {}
        }
        self.col = self.col.min(self.lines[self.row].len());
        if self.modified && !before {
            self.status = None;
        }
    }

    fn insert(&mut self, s: &str) {
        self.lines[self.row].insert_str(self.col, s);
        self.col += s.len();
        self.modified = true;
    }

    fn join_next(&mut self) {
        let next = self.lines.remove(self.row + 1);
        self.lines[self.row].push_str(&next);
        self.modified = true;
    }

    pub fn draw(&mut self, ui: &mut Ui, area: Rect, focused: bool) {
        let r = area.inset(14);
        let a = Font::Mono.advance();
        let Some(path) = &self.path else {
            ui.canvas.text(r.x, r.y, "Open a text file from the Files window.", theme::DIM, Font::Regular);
            return;
        };
        let buttons = r.right() - 84 - 8 - 70;
        let name = Font::Bold.fit(path, buttons - r.x - 90);
        let x = ui.canvas.text(r.x, r.y + 7, &name, theme::TEXT, Font::Bold);
        if self.modified {
            ui.canvas.text(x + a, r.y + 7, "(unsaved)", theme::ACCENT, Font::Regular);
        } else if let Some((good, text)) = &self.status {
            if *good {
                ui.canvas.text(x + a, r.y + 7, text, theme::TEAL, Font::Regular);
            }
        }
        ui.button(Rect::new(buttons, r.y, 84, 30), "Revert", Action::Revert, false);
        ui.button(Rect::new(r.right() - 70, r.y, 70, 30), "Save", Action::Save, self.modified);

        let footer = r.bottom() - 18;
        let well = Rect::new(r.x, r.y + 40, r.w, footer - 8 - (r.y + 40));
        ui.canvas.round(well, 6, theme::WELL);
        ui.hit(well, Action::Text);
        self.area = well.inset(8);
        self.visible = (self.area.h / LINE_HEIGHT).max(1) as usize;
        let cols = (self.area.w / a).max(1) as usize;
        // Keep the cursor in view.
        self.top = self.top.clamp((self.row + 1).saturating_sub(self.visible), self.row);
        self.left = self.left.clamp((self.col + 1).saturating_sub(cols), self.col);

        let (text, top, left) = (self.area, self.top, self.left);
        let cursor = (text.x + (self.col - left) as i32 * a, text.y + (self.row - top) as i32 * LINE_HEIGHT);
        ui.canvas.clipped(text, |c| {
            for (i, line) in self.lines.iter().skip(top).take(self.visible).enumerate() {
                let shown: String =
                    line.chars().skip(left).take(cols).map(|c| if c.is_ascii_control() { ' ' } else { c }).collect();
                c.text(text.x, text.y + i as i32 * LINE_HEIGHT, &shown, theme::TEXT, Font::Mono);
            }
            c.fill(Rect::new(cursor.0, cursor.1, 2, 16), if focused { theme::ACCENT } else { theme::LINE });
        });
        match &self.status {
            Some((false, e)) => ui.canvas.text(r.x, footer, e, theme::RED, Font::Regular),
            _ => {
                let place = format!("Line {}, column {}   Ctrl+S saves", self.row + 1, self.col + 1);
                ui.canvas.text(r.x, footer, &place, theme::DIM, Font::Regular)
            }
        };
    }
}
