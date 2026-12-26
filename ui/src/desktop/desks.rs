//! Workspaces, windows that share the screen, the keys for both, and how they are kept
//! over a restart.

use super::*;

impl<S: System> Desktop<S> {
    pub(super) fn layout(&self) -> Layout {
        self.layouts[self.desk as usize - 1]
    }

    /// Where windows go. Without the dock, when they share the screen.
    pub(super) fn work(&self) -> Rect {
        let (w, h) = (self.ui.canvas.w, self.ui.canvas.h);
        if self.layout().tiled { Rect::new(0, TOP, w, h - TOP).inset(tiles::GAP) } else { work(w, h) }
    }

    /// A bit for each workspace with windows, and this one.
    pub(super) fn used_desks(&self) -> u16 {
        self.windows.iter().filter(|w| w.shown == Shown::Open).fold(1 << self.desk, |all, w| all | 1 << w.desk)
    }

    /// Windows that share the screen: the oldest first, whatever is in front.
    fn sharing(&self) -> Vec<App> {
        let shares = |a: &App| self.windows.iter().any(|w| w.app == *a && w.seen(self.desk) && w.restore.is_none());
        self.opened.iter().copied().filter(shares).collect()
    }

    /// Give the windows their places, if they share the screen.
    pub(super) fn arrange(&mut self) {
        if !self.layout().tiled {
            return;
        }
        let apps = self.sharing();
        let least: Vec<(i32, i32)> = apps.iter().map(|a| a.min_size()).collect();
        let area = self.work();
        for (app, place) in apps.into_iter().zip(tiles::tiles(area, &least, self.layout().split)) {
            self.window(app).rect = place;
        }
    }

    pub(super) fn go(&mut self, desk: u8) {
        if desk != self.desk && (1..=DESKS as u8).contains(&desk) {
            self.desk = desk;
            self.dirty = true;
        }
    }

    /// The window on that side of the front one, among those that share the screen.
    fn beside(&self, to: Arrow) -> Option<(App, App)> {
        let (front, apps) = (self.front()?, self.sharing());
        let at = apps.iter().position(|a| *a == front)?;
        let rect = |a: &App| self.windows.iter().find(|w| w.app == *a).map(|w| w.rect);
        let places: Vec<Rect> = apps.iter().filter_map(rect).collect();
        Some((front, apps[tiles::neighbour(&places, at, to)?]))
    }

    pub(super) fn focus(&mut self, to: Arrow) {
        if let Some((_, other)) = self.beside(to) {
            self.raise(other);
        }
    }

    /// The front window and the one on that side change places.
    pub(super) fn trade(&mut self, to: Arrow) {
        let Some((front, other)) = self.beside(to) else { return };
        for a in &mut self.opened {
            *a = if *a == front { other } else if *a == other { front } else { *a };
        }
    }

    /// The Windows key with another key. It works in every app.
    pub(super) fn shortcut(&mut self, key: char, shift: bool) {
        let front = self.front();
        let screen = self.work();
        match (key, front) {
            ('\n', _) => self.open(App::Terminal),
            ('e', _) => self.open(App::Editor),
            ('d', _) => self.open(App::Files),
            ('r', _) => self.open(App::Review),
            ('b', _) => self.open(App::Builds),
            ('a', _) => self.open(App::Deck),
            ('c', _) => self.open(App::Chat),
            ('t', _) => self.open(App::Map),
            ('1'..='9', Some(app)) if shift => {
                let desk = key as u8 - b'0';
                self.window(app).desk = desk;
                self.go(desk);
            }
            ('1'..='9', _) => self.go(key as u8 - b'0'),
            ('f', Some(app)) => {
                let win = self.window(app);
                win.rect = match win.restore.take() {
                    Some(old) => old,
                    None => {
                        win.restore = Some(win.rect);
                        screen
                    }
                };
            }
            ('m', Some(app)) => self.hide(app, Shown::Minimized),
            ('q', Some(app)) => self.hide(app, Shown::Closed),
            (' ', _) => self.share(!self.layout().tiled),
            ('-' | '=', _) => {
                let l = &mut self.layouts[self.desk as usize - 1];
                l.split = (l.split + if key == '=' { 5 } else { -5 }).clamp(20, 80);
            }
            ('l', _) => self.set_theme(themes::next()),
            ('/', _) => self.order(">keys"),
            _ => {}
        }
    }

    /// Whether windows share the screen or float over each other, on this workspace.
    fn share(&mut self, tiled: bool) {
        self.layouts[self.desk as usize - 1].tiled = tiled;
        self.dirty = true;
        if !tiled {
            // Back to a size of their own, inside the screen.
            let r = self.work();
            for w in self.windows.iter_mut().filter(|w| w.seen(self.desk) && w.restore.is_none()) {
                let (least, size) = (w.app.min_size(), w.app.start_size());
                let (dx, dy) = (w.rect.w.min(size.0).max(least.0), w.rect.h.min(size.1).max(least.1));
                w.rect = Rect::new(w.rect.x.min(r.right() - dx).max(0), w.rect.y.min(r.bottom() - dy).max(TOP), dx, dy);
            }
        }
    }

    pub(super) fn set_theme(&mut self, name: &str) {
        self.dirty |= themes::choose(name);
    }

    /// A line that is no app: `>` runs a command, `?` asks the model, `@` and a name
    /// sends a command to a machine. Else a file to open, or a command.
    pub(super) fn order(&mut self, line: &str) {
        let command = if let Some(q) = line.strip_prefix('?') {
            if self.conversation.state == ChatState::Ready && self.sys.chat_ask(q.trim()).is_ok() {
                return self.open(App::Chat);
            }
            // The model is busy, or there is none: an agent waits for it, or says why not.
            self.open(App::Deck);
            return self.deck.ask(q.trim(), self.snapshot.agents.len(), &mut self.sys);
        } else if let Some(rest) = line.strip_prefix('@') {
            format!("tell {rest}")
        } else if line.starts_with('/') && !line.contains(' ') && self.sys.read(line, 1 << 20).is_ok() {
            return self.edit(Some(line.into()));
        } else {
            line.strip_prefix('>').unwrap_or(line).trim().into()
        };
        self.open(App::Terminal);
        self.terminal.run(&command, &mut self.sys);
    }

    /// The arrangement as text, one thing per line.
    fn arrangement(&self) -> String {
        let mut out = format!("theme {}\ndesk {}\n", themes::theme().name, self.desk);
        for (i, l) in self.layouts.iter().enumerate().filter(|(_, l)| l.tiled || l.split != 60) {
            out += &format!("layout {} {} {}\n", i + 1, l.tiled as u8, l.split);
        }
        // From the back to the front, which is also the order to open them in again.
        for w in self.windows.iter().filter(|w| w.shown == Shown::Open && APPS.contains(&w.app)) {
            let r = w.restore.unwrap_or(w.rect);
            out += &format!("window {:?} {} {} {} {} {} {}\n", w.app, w.desk, r.x, r.y, r.w, r.h, w.restore.is_some() as u8);
        }
        let order: Vec<String> = self.opened.iter().filter(|a| APPS.contains(a)).map(|a| format!("{a:?}")).collect();
        out + "order " + &order.join(" ") + "\n"
    }

    fn desk_file(&self) -> String {
        format!("{}/.config/desk", self.sys.home().trim_end_matches('/'))
    }

    /// Write the arrangement down if it changed.
    pub(super) fn save(&mut self, now_ms: u64) {
        if now_ms < self.saved.1 + SAVE_MS || self.drag.is_some() || self.snapshot.disk.is_none() {
            return;
        }
        let text = self.arrangement();
        if text != self.saved.0 {
            let file = self.desk_file();
            let _ = self.sys.make_dir(file.trim_end_matches("/desk"));
            // Not worth a message: the disk may be full or belong to somebody else.
            let _ = self.sys.write(&file, text.as_bytes());
            self.saved = (text, now_ms);
        }
    }

    /// Arrange the windows as they were. What the file says is checked: it is only a file.
    pub(super) fn come_back(&mut self) {
        let Ok(data) = self.sys.read(&self.desk_file(), 16 << 10) else { return };
        let text = String::from_utf8_lossy(&data).into_owned();
        let app = |name: &str| APPS.into_iter().find(|a| format!("{a:?}") == name);
        let mut desk = 1;
        for line in text.lines() {
            let words: Vec<&str> = line.split(' ').collect();
            let n = |i: usize| words.get(i).and_then(|w| w.parse::<i32>().ok()).unwrap_or(0);
            match words[0] {
                "theme" => drop(themes::choose(words.get(1).unwrap_or(&""))),
                "desk" => desk = n(1).clamp(1, DESKS as i32) as u8,
                "layout" if (1..=DESKS as i32).contains(&n(1)) => self.layouts[n(1) as usize - 1] = Layout { tiled: n(2) == 1, split: n(3).clamp(20, 80) },
                "window" => {
                    let Some(app) = words.get(1).and_then(|w| app(w)) else { continue };
                    self.desk = n(2).clamp(1, DESKS as i32) as u8;
                    self.window(app).shown = Shown::Closed;
                    self.raise(app);
                    let (area, least) = (work(self.ui.canvas.w, self.ui.canvas.h), app.min_size());
                    let (w, h) = (n(5).min(area.w).max(least.0), n(6).min(area.h).max(least.1));
                    let rect = Rect::new(n(3).min(area.right() - w).max(0), n(4).min(area.bottom() - h).max(TOP), w, h);
                    let full = if n(7) == 1 { Some(self.work()) } else { None };
                    let win = self.window(app);
                    (win.rect, win.restore) = (full.unwrap_or(rect), full.map(|_| rect));
                }
                "order" => {
                    let order: Vec<App> = words[1..].iter().filter_map(|w| app(w)).collect();
                    let place = |a: &App| order.iter().position(|o| o == a).unwrap_or(APPS.len());
                    self.opened.sort_by_key(place);
                }
                _ => {}
            }
        }
        self.desk = desk;
        self.arrange();
        self.saved.0 = text;
        self.dirty = true;
    }
}
