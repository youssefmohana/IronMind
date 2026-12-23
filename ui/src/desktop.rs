//! Windows, the top bar, the dock, the launcher, the system core display, mouse
//! handling and screen updates.

use crate::calculator::Calculator;
use crate::canvas::{icon, Canvas, Color, Font, Rect, DOCK_LOGO, LOGO, MID_LOGO};
use crate::chat::ChatApp;
use crate::clock::Clock;
use crate::files::{Editor, Files};
use crate::music::Music;
use crate::terminal::Terminal;
use crate::widgets::{self, Toasts};
use crate::{apps, wallpaper, Chat, ChatState, Event, JobRow, Key, Scores, Stats, System, Training};
use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

pub mod theme {
    use super::Color;
    pub const TEXT: Color = 0xE8ECF6;
    pub const DIM: Color = 0x8D93A8;
    pub const ACCENT: Color = 0xF47B3C;
    pub const ACCENT_HOVER: Color = 0xFF9A63;
    pub const ON_ACCENT: Color = 0x2A0F04;
    pub const TEAL: Color = 0x3CC8B4;
    pub const RED: Color = 0xFF6B5E;
    pub const PANEL: Color = 0x151722;
    pub const TITLE: Color = 0x1D2030;
    pub const CARD: Color = 0x20232F;
    pub const WELL: Color = 0x0D0E16;
    pub const LINE: Color = 0x30344A;
    pub const BUTTON: Color = 0x292D3F;
    pub const BUTTON_HOVER: Color = 0x3A3F56;
    pub const BAR: Color = 0x07080F;
    /// The second color of the look, next to Rust orange.
    pub const CYAN: Color = 0x3FE0F0;
    pub const VIOLET: Color = 0xA48BFF;
}

const TITLE: i32 = 34;
/// The bar at the top of the screen.
const TOP: i32 = 40;
/// Room at the bottom for the dock.
const DOCK: i32 = 84;
const CPU_SAMPLES: usize = 60;
pub const VERSION: &str = "IronMind 0.6";

/// Where windows go.
fn work(w: i32, h: i32) -> Rect {
    Rect::new(0, TOP, w, (h - TOP - DOCK).max(TITLE))
}

/// The icons in `assets/` have the same order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum App {
    Terminal,
    Chat,
    Files,
    Editor,
    Monitor,
    Lab,
    Bench,
    Music,
    Calculator,
    Clock,
    About,
}

pub const APPS: [App; 11] = [
    App::Terminal,
    App::Chat,
    App::Files,
    App::Editor,
    App::Monitor,
    App::Lab,
    App::Bench,
    App::Music,
    App::Calculator,
    App::Clock,
    App::About,
];

impl App {
    fn title(self) -> &'static str {
        crate::arabic::tr(self.english())
    }
    fn english(self) -> &'static str {
        match self {
            App::Terminal => "Terminal",
            App::Chat => "Chat",
            App::Files => "Files",
            App::Editor => "Editor",
            App::Monitor => "Monitor",
            App::Lab => "Neural Lab",
            App::Bench => "Benchmark",
            App::Music => "Music",
            App::Calculator => "Calculator",
            App::Clock => "Clock",
            App::About => "System",
        }
    }
    fn min_size(self) -> (i32, i32) {
        match self {
            App::Terminal => (320, 160),
            App::Chat => (520, 240),
            App::Files => (440, 240),
            App::Editor => (420, 220),
            App::Monitor => (440, 380),
            App::Lab => (540, 280),
            App::Bench => (420, 420),
            App::Music => (600, 400),
            App::Calculator => (280, 400),
            App::Clock => (520, 320),
            App::About => (460, 320),
        }
    }
    fn start_size(self) -> (i32, i32) {
        match self {
            App::Terminal => (760, 470),
            App::Chat => (760, 620),
            App::Files => (640, 460),
            App::Editor => (700, 500),
            App::Monitor => (540, 600),
            App::Lab => (740, 400),
            App::Bench => (560, 560),
            App::Music => (780, 480),
            App::Calculator => (320, 460),
            App::Clock => (620, 360),
            App::About => (540, 360),
        }
    }
}

/// What a click on some part of the screen does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Only bring the window to the front.
    Focus,
    Move,
    Resize,
    Close,
    Minimize,
    Maximize,
    /// Start an app, or bring its window to the front.
    Open(App),
    /// Show or hide the window of an open app.
    Taskbar(App),
    /// The start menu.
    Menu,
    /// Run a shell command.
    Run(&'static str),
    Kill(u32),
    /// Close a notification card.
    Dismiss(usize),
    // Files
    Row(usize),
    Up,
    NewFile,
    NewFolder,
    Delete,
    // Editor
    Text,
    Save,
    Revert,
    // Chat
    LoadModel(usize),
    Send,
    StopAnswer,
    NewChat,
    // Music
    Song(usize),
    Play,
    Previous,
    Next,
    Volume,
    // Calculator
    Digit(char),
    // Clock
    StartWatch,
    ResetWatch,
    /// Switch the keyboard between English and Arabic.
    Keyboard,
    /// Switch the interface between English and Arabic.
    Language,
}

struct Hit {
    rect: Rect,
    app: Option<App>,
    action: Action,
}

/// Drawing context. Clickable areas are recorded while drawing.
pub struct Ui {
    pub canvas: Canvas,
    hits: Vec<Hit>,
    hover: Option<(Option<App>, Action)>,
    app: Option<App>,
}

impl Ui {
    pub fn hit(&mut self, rect: Rect, action: Action) {
        let rect = rect.intersect(self.canvas.clip);
        self.hits.push(Hit { rect, app: self.app, action });
    }

    /// Whether the pointer is on the part with this action.
    pub fn hovers(&self, action: Action) -> bool {
        self.hover == Some((self.app, action))
    }

    pub fn button(&mut self, r: Rect, label: &str, action: Action, primary: bool) {
        let label = crate::arabic::tr(label);
        let (fill, text) = match (primary, self.hovers(action)) {
            (true, false) => (theme::ACCENT, theme::ON_ACCENT),
            (true, true) => (theme::ACCENT_HOVER, theme::ON_ACCENT),
            (false, false) => (theme::BUTTON, theme::TEXT),
            (false, true) => (theme::BUTTON_HOVER, theme::TEXT),
        };
        self.canvas.round(r, 7, fill);
        self.canvas.text_center(r.x + r.w / 2, r.y + (r.h - Font::Bold.height()) / 2, label, text, Font::Bold);
        self.hit(r, action);
    }
}

/// System state as last sampled, so that drawing never waits for the kernel.
#[derive(Default, PartialEq)]
pub struct Snapshot {
    pub stats: Stats,
    pub jobs: Vec<JobRow>,
    /// Processor load in percent, oldest first.
    pub cpu: Vec<u32>,
    /// Bytes used and in all on the disk.
    pub disk: Option<(u64, u64)>,
    /// The machines of the team, this one first.
    pub team: Vec<crate::AgentRow>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shown {
    Closed,
    Minimized,
    Open,
}

struct Window {
    app: App,
    rect: Rect,
    /// Size to return to from a full or half screen.
    restore: Option<Rect>,
    shown: Shown,
}

struct Drag {
    app: App,
    resize: bool,
    /// Pointer position relative to the window corner being moved.
    dx: i32,
    dy: i32,
}

pub struct Desktop<S: System> {
    sys: S,
    ui: Ui,
    wallpaper: Vec<Color>,
    /// The wallpaper blurred, for glass.
    glass: Vec<Color>,
    /// What the screen currently shows.
    shown: Vec<Color>,
    /// Back to front.
    windows: Vec<Window>,
    /// Apps in the order in which they were opened, for the taskbar.
    opened: Vec<App>,
    /// The launcher, with the chosen app, while it is open.
    menu: Option<usize>,
    /// What is typed in the launcher.
    query: String,
    drag: Option<Drag>,
    mouse: (i32, i32),
    left: bool,
    drawn_cursor: (i32, i32),
    /// The scene changed.
    dirty: bool,
    /// Only the time and load in the taskbar changed.
    status_changed: bool,
    terminal: Terminal,
    /// Keys type Arabic letters.
    arabic_keys: bool,
    files: Files,
    editor: Editor,
    music: Music,
    calculator: Calculator,
    clock: Clock,
    snapshot: Snapshot,
    /// Ticks and idle ticks when the processor load was last computed.
    measured: (u64, u64),
    training: Box<Training>,
    scores: Scores,
    chat: ChatApp,
    conversation: Box<Chat>,
    cpu_name: String,
    /// Cards for jobs that ended.
    toasts: Toasts,
}

impl<S: System> Desktop<S> {
    pub fn new(w: i32, h: i32, sys: S) -> Self {
        let window = |(i, app): (usize, App)| {
            let (min, size) = (app.min_size(), app.start_size());
            let size = ((w - 20).min(size.0).max(min.0), (h - TOP - DOCK - 20).min(size.1).max(min.1));
            // Each a little further down and to the right.
            let step = i as i32 % 6 * 26;
            let left = if w >= 1000 { 56 } else { 10 };
            let x = (left + step).min(w - size.0 - 10).max(0);
            let y = (TOP + 22 + step).min(h - DOCK - size.1 - 10).max(TOP);
            Window { app, rect: Rect::new(x, y, size.0, size.1), restore: None, shown: Shown::Closed }
        };
        let cpu_name = sys.cpu_name();
        let mut background = Canvas { w, h, px: Vec::new(), clip: Rect::new(0, 0, w, h) };
        let hud = hud_area(&background);
        background.px = wallpaper::draw(w, h, hud.map(core_center));
        let glass = wallpaper::frosted(&background.px, w, h);
        if let Some(r) = hud {
            hud_static(&mut background, r);
        }
        let wallpaper = background.px;
        let mut d = Desktop {
            ui: Ui { canvas: Canvas::new(w, h), hits: Vec::new(), hover: None, app: None },
            glass,
            wallpaper,
            shown: vec![Color::MAX; (w * h) as usize],
            windows: APPS.into_iter().enumerate().map(window).collect(),
            opened: Vec::new(),
            menu: None,
            query: String::new(),
            drag: None,
            mouse: (w / 2, h / 2),
            left: false,
            drawn_cursor: (w / 2, h / 2),
            dirty: true,
            status_changed: false,
            terminal: Terminal::new(),
            arabic_keys: false,
            files: Files::new(),
            editor: Editor::new(),
            music: Music::new(),
            calculator: Calculator::new(),
            clock: Clock::new(),
            snapshot: Snapshot { cpu: vec![0; CPU_SAMPLES], ..Default::default() },
            measured: (0, 0),
            training: Box::new(Training::EMPTY),
            scores: Scores::EMPTY,
            chat: ChatApp::new(),
            conversation: Box::new(Chat::EMPTY),
            cpu_name,
            toasts: Toasts::default(),
            sys,
        };
        // Ready for typing.
        d.raise(App::Terminal);
        d.refresh();
        d
    }

    /// Sample the system. Call a few times per second.
    pub fn refresh(&mut self) {
        let stats = self.sys.stats();
        for m in self.sys.new_messages() {
            self.terminal.message(&m);
            self.toasts.take(&m, stats.uptime_ms);
            self.dirty = true;
        }
        self.dirty |= self.toasts.expire(stats.uptime_ms);
        let ticks = stats.ticks.saturating_sub(self.measured.0);
        let idle = stats.idle_ticks.saturating_sub(self.measured.1);
        let mut cpu = core::mem::take(&mut self.snapshot.cpu);
        // Over a quarter of a second, however often this runs.
        if ticks >= 25 {
            cpu.remove(0);
            cpu.push((100 * ticks.saturating_sub(idle) / ticks) as u32);
            self.measured = (stats.ticks, stats.idle_ticks);
        }
        self.snapshot = Snapshot { stats, jobs: self.sys.jobs(), cpu, disk: self.sys.disk_usage(), team: self.sys.team() };
        let version = |t: &Training| (t.job, t.step, t.loss_len);
        let old = version(&self.training);
        self.sys.training(&mut self.training);
        self.dirty |= self.is_open(App::Lab) && old != version(&self.training);
        self.scores = self.sys.scores();

        let version = |c: &Chat| (c.job, c.state, c.tokens, c.length());
        let old = version(&self.conversation);
        let ended = self.sys.chat(&mut self.conversation);
        if self.is_open(App::Chat) {
            self.chat.refresh(&self.conversation, ended, &self.sys);
            self.dirty |= self.conversation.state == ChatState::Off || old != version(&self.conversation);
        }
        self.music.feed(&mut self.sys);
        self.dirty |= self.music.playing && self.is_open(App::Music);
        // These show live numbers.
        self.dirty |= [App::Monitor, App::Bench, App::Clock, App::About].into_iter().any(|a| self.is_open(a));
        self.status_changed = true;
    }

    /// Whether to call `refresh` 10 times per second, for sound or exact times.
    pub fn busy(&self) -> bool {
        self.music.playing || self.clock.running() && self.is_open(App::Clock)
    }

    fn is_open(&self, app: App) -> bool {
        self.windows.iter().any(|w| w.app == app && w.shown == Shown::Open)
    }

    fn front(&self) -> Option<App> {
        self.windows.iter().rev().find(|w| w.shown == Shown::Open).map(|w| w.app)
    }

    fn window(&mut self, app: App) -> &mut Window {
        self.windows.iter_mut().find(|w| w.app == app).expect("every app has a window")
    }

    /// Open the app's window and bring it to the front.
    fn raise(&mut self, app: App) {
        if let Some(i) = self.windows.iter().position(|w| w.app == app) {
            let mut w = self.windows.remove(i);
            w.shown = Shown::Open;
            self.windows.push(w);
        }
        if !self.opened.contains(&app) {
            self.opened.push(app);
        }
    }

    fn lower(&mut self, app: App) {
        if let Some(i) = self.windows.iter().position(|w| w.app == app) {
            let w = self.windows.remove(i);
            self.windows.insert(0, w);
        }
    }

    fn hide(&mut self, app: App, how: Shown) {
        self.window(app).shown = how;
        self.lower(app);
        if how == Shown::Closed {
            self.opened.retain(|a| *a != app);
            if app == App::Music {
                self.music.stop(&mut self.sys);
            }
        }
    }

    fn open(&mut self, app: App) {
        self.raise(app);
        self.files.reload(&mut self.sys);
        self.refresh();
    }

    /// Take what the terminal's shell did.
    fn pump(&mut self) {
        let Some(state) = self.terminal.poll(&mut self.sys) else { return };
        self.dirty = true;
        if let Some(what) = state.open {
            self.show(&what);
        }
        if state.exit {
            self.hide(App::Terminal, Shown::Closed);
        }
        if !state.running {
            // Commands may have changed files or started jobs.
            self.files.reload(&mut self.sys);
            self.refresh();
        }
    }

    /// Show a file or app that the shell asked for.
    fn show(&mut self, what: &str) {
        if let Some(path) = what.strip_prefix("edit:") {
            match self.editor.open(path.into(), &mut self.sys) {
                Ok(()) => self.raise(App::Editor),
                Err(e) => self.terminal.message(&format!("edit: {e}")),
            }
            return;
        }
        let name = what.strip_prefix("app:").unwrap_or(what);
        let found = APPS.into_iter().find(|a| {
            let title = a.title().to_ascii_lowercase();
            title == name || title.split(' ').any(|w| w == name) || format!("{a:?}").eq_ignore_ascii_case(name)
        });
        match found {
            Some(app) => self.open(app),
            None => {
                let names: Vec<String> = APPS.iter().map(|a| format!("{a:?}").to_ascii_lowercase()).collect();
                self.terminal.message(&format!("open: there is no app '{name}', try one of: {}", names.join(", ")));
            }
        }
    }

    pub fn event(&mut self, e: Event) {
        match e {
            Event::Wheel(n) => {
                if self.front() == Some(App::Terminal) {
                    self.terminal.scroll_by(-3 * n as i32);
                    self.dirty = true;
                }
            }
            Event::Key(Key::Layout) => {
                self.dirty = true;
                self.arabic_keys = !self.arabic_keys;
            }
            Event::Key(Key::Char(c)) if self.arabic_keys && !crate::arabic::key(c).is_empty() => {
                self.dirty = true;
                for c in crate::arabic::key(c).chars() {
                    self.key(Key::Char(c));
                }
            }
            Event::Key(k) => {
                self.dirty = true;
                self.key(k);
            }
            Event::Mouse { dx, dy, left } => self.mouse_moved(dx as i32, dy as i32, left),
            Event::MouseAt { x, y, left } => {
                let at = |v: u16, size: i32| ((v as i64 * (size - 1) as i64 + 32767) / 65535) as i32;
                let (x, y) = (at(x, self.ui.canvas.w), at(y, self.ui.canvas.h));
                self.mouse_moved(x - self.mouse.0, y - self.mouse.1, left);
            }
        }
    }

    fn key(&mut self, k: Key) {
        let found = matching(&self.query).len().max(1);
        let cols = launcher_columns(self.ui.canvas.w) as usize;
        match (k, self.menu) {
            (Key::Menu, menu) => {
                self.menu = if menu.is_none() { Some(0) } else { None };
                self.query.clear();
            }
            (Key::Escape, Some(_)) => self.menu = None,
            (Key::Right | Key::Tab, Some(i)) => self.menu = Some((i + 1) % found),
            (Key::Left, Some(i)) => self.menu = Some((i + found - 1) % found),
            (Key::Down, Some(i)) => self.menu = Some(if i + cols < found { i + cols } else { i % cols % found }),
            (Key::Up, Some(i)) => self.menu = Some(if i >= cols { i - cols } else { (found - 1) / cols * cols + i % cols }.min(found - 1)),
            (Key::Enter, Some(i)) => {
                self.menu = None;
                let query = core::mem::take(&mut self.query);
                match matching(&query).get(i) {
                    Some(&app) => self.open(app),
                    None if !query.trim().is_empty() => {
                        // Not an app: a command for the terminal.
                        self.open(App::Terminal);
                        self.terminal.run(query.trim(), &mut self.sys);
                    }
                    None => {}
                }
            }
            (Key::Char(c), Some(_)) if !c.is_control() && self.query.len() < 200 => {
                self.query.push(c);
                self.menu = Some(0);
            }
            (Key::Backspace, Some(_)) => {
                self.query.pop();
                self.menu = Some(0);
            }
            (_, Some(_)) => {}
            (Key::AltTab, None) => {
                if let Some(app) = self.front() {
                    self.lower(app);
                }
            }
            (Key::CloseWindow, None) => {
                if let Some(app) = self.front() {
                    self.hide(app, Shown::Closed);
                }
            }
            (k, None) => self.app_key(k),
        }
    }

    fn app_key(&mut self, k: Key) {
        match self.front() {
            Some(App::Terminal) => self.terminal.key(k, &mut self.sys),
            Some(App::Chat) => {
                self.chat.key(k, &self.conversation, &mut self.sys);
                if matches!(k, Key::Enter | Key::Escape) {
                    self.refresh();
                }
            }
            Some(App::Files) => {
                let file = self.files.key(k, &mut self.sys);
                self.edit(file);
            }
            Some(App::Editor) => {
                self.editor.key(k, &mut self.sys);
                if k == Key::Save {
                    self.files.reload(&mut self.sys);
                }
            }
            Some(App::Calculator) => self.calculator.key(k),
            Some(App::Music) => self.music.key(k, &mut self.sys),
            _ => {}
        }
    }

    /// Open a file in the editor, if there is one to open.
    fn edit(&mut self, path: Option<String>) {
        let Some(path) = path else { return };
        match self.editor.open(path, &mut self.sys) {
            Ok(()) => self.raise(App::Editor),
            Err(e) => self.files.fail(e),
        }
    }

    /// The part of the screen a window gets when it is dropped at an edge.
    fn snap(&self) -> Option<Rect> {
        let r = work(self.ui.canvas.w, self.ui.canvas.h);
        let w = r.w;
        match self.mouse {
            (_, y) if y <= 1 => Some(r),
            (x, _) if x <= 1 => Some(Rect { w: w / 2, ..r }),
            (x, _) if x >= w - 2 => Some(Rect { x: w / 2, w: w - w / 2, ..r }),
            _ => None,
        }
    }

    fn mouse_moved(&mut self, dx: i32, dy: i32, left: bool) {
        let (w, h) = (self.ui.canvas.w, self.ui.canvas.h);
        self.mouse = ((self.mouse.0 + dx).clamp(0, w - 1), (self.mouse.1 + dy).clamp(0, h - 1));
        let (mx, my) = self.mouse;
        let pressed = left && !self.left;
        self.left = left;

        if let Some(d) = &self.drag {
            let (app, resize, dx, dy) = (d.app, d.resize, d.dx, d.dy);
            self.dirty = true;
            if !left {
                self.drag = None;
                if let (false, Some(area)) = (resize, self.snap()) {
                    let win = self.window(app);
                    if win.restore.is_none() {
                        // Come back away from the edge later.
                        let r = win.rect;
                        win.restore = Some(Rect { x: r.x.clamp(20, (w - r.w - 20).max(20)), y: r.y.max(TOP + 20), ..r });
                    }
                    win.rect = area;
                }
                return;
            }
            let win = self.window(app);
            if resize {
                let (min_w, min_h) = app.min_size();
                win.rect.w = (mx - dx - win.rect.x).max(min_w);
                win.rect.h = (my - dy - win.rect.y).max(min_h);
                return;
            }
            let (mut dx, dy) = (dx, dy);
            if let Some(old) = win.restore {
                // Pulled off the edge: back to the old size, under the pointer.
                if (mx - dx - win.rect.x).abs() + (my - dy - win.rect.y).abs() < 8 {
                    return;
                }
                dx = dx * old.w / win.rect.w;
                win.rect = old;
                win.restore = None;
            }
            win.rect.x = mx - dx;
            // Keep the title bar within reach.
            win.rect.y = (my - dy).clamp(TOP, (h - DOCK - TITLE).max(TOP));
            self.drag = Some(Drag { app, resize, dx, dy });
            return;
        }

        if pressed && self.dirty {
            // Windows changed since the last frame. Find out where things are now.
            self.draw(self.ui.canvas.bounds());
        }
        let hit = self.ui.hits.iter().rev().find(|t| t.rect.contains(mx, my)).map(|t| (t.app, t.action));
        if pressed {
            if let Some((app, action)) = hit {
                self.click(app, action);
            }
        }
        if hit != self.ui.hover {
            self.ui.hover = hit;
            self.dirty = true;
        }
    }

    fn click(&mut self, app: Option<App>, action: Action) {
        self.dirty = true;
        let menu = self.menu.take();
        if let Some(app) = app {
            if app == App::Files {
                self.files.reload(&mut self.sys);
            }
            self.raise(app);
            let (mx, my) = self.mouse;
            let screen = work(self.ui.canvas.w, self.ui.canvas.h);
            let win = self.window(app);
            match action {
                Action::Move => {
                    let (dx, dy) = (mx - win.rect.x, my - win.rect.y);
                    self.drag = Some(Drag { app, resize: false, dx, dy });
                }
                Action::Resize => {
                    let (dx, dy) = (mx - win.rect.right(), my - win.rect.bottom());
                    self.drag = Some(Drag { app, resize: true, dx, dy });
                }
                Action::Close => self.hide(app, Shown::Closed),
                Action::Minimize => self.hide(app, Shown::Minimized),
                Action::Maximize => match win.restore.take() {
                    Some(r) => win.rect = r,
                    None => {
                        win.restore = Some(win.rect);
                        win.rect = screen;
                    }
                },
                _ => {}
            }
        }
        match action {
            Action::Menu => {
                self.menu = if menu.is_none() { Some(0) } else { None };
                self.query.clear();
            }
            Action::Open(app) => self.open(app),
            Action::Taskbar(app) if self.front() == Some(app) => self.hide(app, Shown::Minimized),
            Action::Taskbar(app) => self.open(app),
            Action::Run(command) => self.terminal.run(command, &mut self.sys),
            Action::Keyboard => self.arabic_keys = !self.arabic_keys,
            Action::Language => crate::arabic::set(!crate::arabic::on()),
            Action::Kill(id) => self.terminal.run(&format!("kill {id}"), &mut self.sys),
            Action::Dismiss(i) => self.toasts.dismiss(i),
            _ => match app {
                Some(App::Chat) => {
                    self.chat.click(action, &mut self.sys);
                    self.refresh();
                }
                Some(App::Files) => {
                    let file = self.files.click(action, &mut self.sys);
                    self.edit(file);
                }
                Some(App::Editor) => {
                    self.editor.click(action, self.mouse, &mut self.sys);
                    self.files.reload(&mut self.sys);
                }
                Some(App::Music) => self.music.click(action, self.mouse, &mut self.sys),
                Some(App::Calculator) => self.calculator.click(action),
                Some(App::Clock) => {
                    self.refresh();
                    self.clock.click(action, &self.snapshot.stats);
                }
                _ => {}
            },
        }
    }

    /// Bring the screen up to date. Calls `put(x, y, pixels)` for each changed
    /// piece of a row.
    pub fn frame(&mut self, mut put: impl FnMut(usize, usize, &[Color])) {
        self.pump();
        let full = core::mem::take(&mut self.dirty);
        let status = core::mem::take(&mut self.status_changed);
        let all = self.ui.canvas.bounds();
        let areas = match (full, status) {
            (true, _) => vec![all],
            (false, true) => live_areas(&self.ui.canvas),
            (false, false) => Vec::new(),
        };
        for &area in &areas {
            self.draw(area);
        }
        if areas.is_empty() && self.mouse == self.drawn_cursor {
            return;
        }
        // The pointer is drawn over the finished scene, then taken off again.
        let under = draw_cursor(&mut self.ui.canvas, self.mouse);
        let (w, h) = (self.ui.canvas.w as usize, self.ui.canvas.h as usize);
        let (old, new) = (self.drawn_cursor.1 as usize, self.mouse.1 as usize);
        for y in 0..h {
            let near = |top: usize| (top..top + CURSOR.len()).contains(&y);
            let drawn = areas.iter().any(|a| (a.y..a.bottom()).contains(&(y as i32)));
            if !drawn && !near(old) && !near(new) {
                continue;
            }
            let row = &self.ui.canvas.px[y * w..][..w];
            let shown = &mut self.shown[y * w..][..w];
            if row == shown {
                continue;
            }
            let first = row.iter().zip(shown.iter()).position(|(a, b)| a != b).unwrap_or(0);
            let last = row.iter().zip(shown.iter()).rposition(|(a, b)| a != b).unwrap_or(w - 1);
            put(first, y, &row[first..=last]);
            shown[first..=last].copy_from_slice(&row[first..=last]);
        }
        for (i, color) in under {
            self.ui.canvas.px[i] = color;
        }
        self.drawn_cursor = self.mouse;
    }

    /// Draw the part of the scene inside `area`.
    fn draw(&mut self, area: Rect) {
        let front = self.front();
        let snap = if self.drag.as_ref().is_some_and(|d| !d.resize) { self.snap() } else { None };
        let ui = &mut self.ui;
        // Parts outside the area would be missing, so keep the list from before.
        let old_hits = core::mem::take(&mut ui.hits);
        ui.canvas.clip = area;
        for y in area.y..area.bottom() {
            let row = (y * ui.canvas.w + area.x) as usize..(y * ui.canvas.w + area.right()) as usize;
            ui.canvas.px[row.clone()].copy_from_slice(&self.wallpaper[row]);
        }
        ui.app = None;
        // A click on the empty desktop only closes the launcher.
        ui.hit(ui.canvas.bounds(), Action::Focus);
        if let Some(r) = hud_area(&ui.canvas) {
            if r.intersect(area).h > 0 {
                hud(ui, r, &self.snapshot, &self.cpu_name);
            }
        }
        if let Some(r) = widgets::clock_area(ui.canvas.w, ui.canvas.h, TOP) {
            if r.intersect(area).h > 0 {
                widgets::draw_clock(ui, r, self.snapshot.stats.time);
            }
        }
        if let Some(r) = widgets::team_area(ui.canvas.w, ui.canvas.h, TOP) {
            if r.intersect(area).h > 0 {
                widgets::draw_team(ui, r, &self.snapshot.team);
            }
        }

        for win in self.windows.iter().filter(|w| w.shown == Shown::Open) {
            if let (Some(area), true) = (snap, front == Some(win.app)) {
                ui.canvas.round_tint(area.inset(6), 14, theme::CYAN, 40);
                ui.canvas.outline(area.inset(6), 14, theme::CYAN, 160);
            }
            ui.app = Some(win.app);
            let focused = front == Some(win.app);
            let body = window_frame(ui, win, focused, &self.glass);
            let old = ui.canvas.clip;
            ui.canvas.clip = old.intersect(body);
            match win.app {
                App::Terminal => self.terminal.draw(ui, body, focused),
                App::Chat => self.chat.draw(ui, body, focused, &self.conversation),
                App::Files => self.files.draw(ui, body, focused),
                App::Editor => self.editor.draw(ui, body, focused),
                App::Monitor => apps::monitor(ui, body, &self.snapshot),
                App::Lab => apps::lab(ui, body, &self.training),
                App::Bench => apps::bench(ui, body, &self.scores, &self.snapshot),
                App::Music => self.music.draw(ui, body, self.sys.sound_card()),
                App::Calculator => self.calculator.draw(ui, body),
                App::Clock => self.clock.draw(ui, body, &self.snapshot.stats),
                App::About => apps::about(ui, body, &self.snapshot, &self.cpu_name, self.sys.disk_usage()),
            }
            ui.canvas.clip = old;
            if win.restore.is_none() {
                let r = win.rect;
                ui.hit(Rect::new(r.right() - 16, r.bottom() - 16, 20, 20), Action::Resize);
                for i in 1..4 {
                    for k in 0..i * 3 {
                        ui.canvas.set(r.right() - 4 - k, r.bottom() - 4 - i * 3 + k, theme::DIM, 110);
                    }
                }
            }
        }
        ui.app = None;
        top_bar(ui, front, self.menu.is_some(), &self.snapshot, self.arabic_keys, &self.glass);
        let visible: Vec<App> = self.windows.iter().filter(|w| w.shown == Shown::Open).map(|w| w.app).collect();
        dock(ui, front, &self.opened, &visible, self.menu.is_some(), &self.glass);
        widgets::draw_toasts(ui, &self.toasts, TOP, &self.glass);
        if let Some(chosen) = self.menu {
            launcher(ui, chosen, &self.query, &self.glass);
        }
        if area != ui.canvas.bounds() {
            ui.hits = old_hits;
        }
    }

    #[cfg(test)]
    fn find(&self, action: Action) -> Rect {
        self.ui.hits.iter().rev().find(|h| h.action == action).expect("not on screen").rect
    }
}

/// Apps whose name has the typed text, those with a word that starts with it first.
fn matching(query: &str) -> Vec<App> {
    let q = query.trim().to_ascii_lowercase();
    let name = |a: &App| format!("{} {}", a.title(), a.english()).to_ascii_lowercase();
    let mut found: Vec<App> = APPS.into_iter().filter(|a| name(a).split(' ').any(|w| w.starts_with(&q))).collect();
    let rest: Vec<App> = APPS.into_iter().filter(|a| !found.contains(a) && name(a).contains(&q)).collect();
    found.extend(rest);
    found
}

fn launcher_columns(w: i32) -> i32 {
    ((w - 80) / 120).clamp(2, 5)
}

/// What changes without anything happening: the top bar and the system core.
fn live_areas(c: &Canvas) -> Vec<Rect> {
    let mut areas = vec![Rect::new(0, 0, c.w, TOP)];
    areas.extend(hud_area(c));
    areas.extend(widgets::clock_area(c.w, c.h, TOP));
    areas.extend(widgets::team_area(c.w, c.h, TOP));
    areas
}

/// Where the system core is shown, on screens large enough for it.
fn hud_area(c: &Canvas) -> Option<Rect> {
    if c.w < 1100 || c.h < 680 {
        return None;
    }
    let (w, h) = (340, 520);
    let room = c.h - TOP - DOCK;
    Some(Rect::new(c.w - w - 36, TOP + ((room - h) / 2).max(8), w, h))
}

fn percent(used: u64, total: u64) -> i32 {
    match (used, total) {
        (_, 0) => 0,
        (0, _) => 0,
        _ => (used * 100 / total).clamp(1, 100) as i32,
    }
}

fn bytes(b: u64) -> String {
    match b {
        b if b >= 1 << 30 => format!("{}.{} GB", b >> 30, (b & ((1 << 30) - 1)) * 10 >> 30),
        b => format!("{} MB", b >> 20),
    }
}

/// Brackets just outside the corners of `r`.
fn corners(c: &mut Canvas, r: Rect, color: Color) {
    let (l, t, o) = (14, 2, 5);
    let (x0, y0, x1, y1) = (r.x - o, r.y - o, r.right() + o, r.bottom() + o);
    for part in [
        Rect::new(x0, y0, l, t),
        Rect::new(x0, y0, t, l),
        Rect::new(x1 - l, y0, l, t),
        Rect::new(x1 - t, y0, t, l),
        Rect::new(x0, y1 - t, l, t),
        Rect::new(x0, y1 - l, t, l),
        Rect::new(x1 - l, y1 - t, l, t),
        Rect::new(x1 - t, y1 - l, t, l),
    ] {
        c.fill(part, color);
    }
}

/// A line of cyan light from `x0` to `x1`, brightest in the middle.
fn edge_light(c: &mut Canvas, x0: i32, x1: i32, y: i32, strength: u32) {
    let half = ((x1 - x0) / 2).max(1);
    for x in x0..x1 {
        let k = 256 - ((x - x0 - half).unsigned_abs() * 256 / half as u32).min(256);
        c.set(x, y, theme::CYAN, strength * k / 256);
    }
}

/// Radius of the system core, and where its center is in its area.
const CORE: i32 = 150;

fn core_center(r: Rect) -> (i32, i32) {
    (r.x + r.w / 2, r.y + 36 + CORE)
}

/// The parts of the system core that never change, painted once into the wallpaper.
fn hud_static(c: &mut Canvas, r: Rect) {
    let radius = CORE;
    let (cx, cy) = core_center(r);
    c.text(r.x + 6, r.y, "S Y S T E M    C O R E", theme::CYAN, Font::Small);
    c.tint(Rect::new(r.x + 6, r.y + 20, r.w - 12, 1), theme::CYAN, 70);
    c.ring(cx, cy, 0, radius + 4, 0, 3600, (0x04050B, 0x04050B), 150);
    // Brackets on the diagonals, and a dashed track for the light that turns back.
    for k in 0..4 {
        let middle = 450 + k * 900;
        c.ring(cx, cy, radius + 10, radius + 12, middle - 160, middle + 160, (theme::CYAN, theme::CYAN), 170);
    }
    for k in 0..72 {
        c.ring(cx, cy, radius + 5, radius + 6, k * 50, k * 50 + 25, (theme::CYAN, theme::CYAN), 60);
    }
    for k in 0..60 {
        let a = k as f32 * core::f32::consts::TAU / 60.0;
        let (sin, cos) = (libm::sinf(a), libm::cosf(a));
        let major = k % 5 == 0;
        let (from, to) = if major { (radius - 12, radius) } else { (radius - 7, radius - 2) };
        let at = |d: i32| (cx * 16 + 8 + (sin * (d * 16) as f32) as i32, cy * 16 + 8 - (cos * (d * 16) as f32) as i32);
        c.line(at(from), at(to), if major { 28 } else { 18 }, if major { theme::CYAN } else { 0x1C4A57 });
    }
    for (inner, outer) in [(radius - 38, radius - 24), (radius - 50, radius - 42), (radius - 60, radius - 54)] {
        c.ring(cx, cy, inner, outer, 0, 3600, (0xFFFFFF, 0xFFFFFF), 18);
    }
    c.ring(cx, cy, 0, 78, 0, 3600, (0x0A0D1A, 0x0A0D1A), 235);
    // The reactor: ten coils round a middle that glows.
    for k in 0..10 {
        let (from, to) = (k * 360 + 40, k * 360 + 320);
        c.ring(cx, cy, 64, 75, from, to, (0x142230, 0x142230), 256);
        c.ring(cx, cy, 64, 66, from, to, (theme::CYAN, theme::CYAN), 150);
        c.ring(cx, cy, 74, 75, from, to, (theme::CYAN, theme::CYAN), 60);
    }
    for (outer, strength) in [(62, 14), (46, 18), (30, 24)] {
        c.ring(cx, cy, 0, outer, 0, 3600, (theme::CYAN, theme::CYAN), strength);
    }
    c.ring(cx, cy, 77, 79, 0, 3600, (theme::CYAN, theme::CYAN), 110);
    c.picture(cx - 32, cy - 46, MID_LOGO, 256);
    c.text_center(cx, cy + 48, "CPU", theme::DIM, Font::Small);
    let y0 = cy + radius + 20;
    for (i, (color, label)) in [(theme::ACCENT, "Processor"), (theme::CYAN, "AI memory"), (theme::VIOLET, "Disk")].into_iter().enumerate() {
        let y = y0 + i as i32 * 24;
        c.disc((r.x + 14) * 16, (y + 9) * 16, 4 * 16, color);
        c.text(r.x + 26, y, label, theme::TEXT, Font::Regular);
    }
    let chart = Rect::new(r.x + 6, y0 + 78, r.w - 12, 46);
    c.round_tint(chart, 8, 0x04050B, 150);
    c.outline(chart, 8, theme::CYAN, 50);
}

/// The live parts of the system core: gauges for the processor, the AI memory and
/// the disk, a light going round, and the numbers.
fn hud(ui: &mut Ui, r: Rect, s: &Snapshot, cpu_name: &str) {
    let c = &mut ui.canvas;
    let radius = CORE;
    let (cx, cy) = core_center(r);
    let up = s.stats.uptime_ms / 1000;
    let uptime = format!("up {}:{:02}:{:02}", up / 3600, up / 60 % 60, up % 60);
    c.text(r.right() - 6 - Font::Small.width(&uptime), r.y, &uptime, theme::DIM, Font::Small);
    // A light going round shows that the system is alive.
    let turn = (s.stats.uptime_ms / 8 % 3600) as i32;
    c.ring(cx, cy, radius - 19, radius - 16, turn, turn + 500, (0x0A2A33, theme::CYAN), 256);
    let back = 3600 - (s.stats.uptime_ms / 14 % 3600) as i32;
    c.ring(cx, cy, radius + 4, radius + 7, back, back + 300, (0xFFC15E, 0x2A1204), 230);

    let cpu = *s.cpu.last().unwrap_or(&0) as i32;
    let pool = percent(s.stats.pool_used as u64, s.stats.pool_size as u64);
    let disk = s.disk.map_or(0, |(used, all)| percent(used, all));
    for (inner, outer, part, colors) in [
        (radius - 38, radius - 24, cpu, (theme::ACCENT, 0xFFC15E)),
        (radius - 50, radius - 42, pool, (0x2F8CFF, theme::CYAN)),
        (radius - 60, radius - 54, disk, (0x7B5CFF, theme::VIOLET)),
    ] {
        if part > 0 {
            c.ring(cx, cy, inner, outer, 0, part * 36, colors, 256);
        }
    }
    c.text_center(cx, cy + 20, &format!("{cpu}%"), theme::TEXT, Font::Large);

    let y0 = cy + radius + 20;
    let disk_text = match s.disk {
        Some((used, all)) => format!("{} / {}", bytes(used), bytes(all)),
        None => "none".into(),
    };
    let values = [
        format!("{cpu}%"),
        format!("{} / {}", bytes(s.stats.pool_used as u64), bytes(s.stats.pool_size as u64)),
        disk_text,
    ];
    for (i, value) in values.iter().enumerate() {
        let y = y0 + i as i32 * 24;
        c.text(r.right() - 6 - Font::Bold.width(value), y, value, theme::TEXT, Font::Bold);
    }
    let chart = Rect::new(r.x + 6, y0 + 78, r.w - 12, 46);
    c.chart(chart.inset(4), &s.cpu, 100, theme::ACCENT);
    let running = s.jobs.iter().filter(|j| j.state == "running").count();
    let foot = format!("{running} {} running \u{b7} {cpu_name}", if running == 1 { "job" } else { "jobs" });
    let foot = Font::Small.fit(&foot, r.w - 12);
    c.text(r.x + 6, chart.bottom() + 8, &foot, theme::DIM, Font::Small);
}

/// Draw a window's frame of glass and its title bar. Returns the area for its content.
fn window_frame(ui: &mut Ui, win: &Window, focused: bool, glass: &[Color]) -> Rect {
    let r = win.rect;
    let full = win.restore.is_some();
    let radius = if full { 0 } else { 12 };
    if !full {
        ui.canvas.shadow(r, 26, if focused { 170 } else { 100 });
        if focused {
            ui.canvas.halo(r, 12, 50, theme::CYAN);
        }
    }
    ui.canvas.glass(r, radius, glass, theme::PANEL, if focused { 228 } else { 238 });
    ui.hit(r, Action::Focus);

    let title = Rect::new(r.x, r.y, r.w, TITLE);
    ui.canvas.clipped(title, |c| c.glass(r, radius, glass, theme::TITLE, if focused { 190 } else { 225 }));
    if focused {
        edge_light(&mut ui.canvas, r.x + radius, r.right() - radius, r.y + TITLE - 1, 150);
    } else {
        ui.canvas.tint(Rect::new(r.x, r.y + TITLE - 1, r.w, 1), 0xFFFFFF, 16);
    }
    let (edge, strength) = if focused { (theme::CYAN, 120) } else { (0xFFFFFF, 34) };
    ui.canvas.outline(r, radius, edge, strength);
    if focused && !full {
        corners(&mut ui.canvas, r, theme::ACCENT);
    }
    ui.hit(title, Action::Move);
    ui.canvas.picture(r.x + 11, r.y + 5, icon(win.app as usize, false), if focused { 256 } else { 140 });
    let color = if focused { theme::TEXT } else { theme::DIM };
    let name = Font::Bold.fit(win.app.title(), (r.w - 160).max(10));
    ui.canvas.text(r.x + 44, r.y + 10, &name, color, Font::Bold);

    for (i, action) in [Action::Minimize, Action::Maximize, Action::Close].into_iter().enumerate() {
        let b = Rect::new(r.right() - 8 - (3 - i as i32) * 34, r.y + 5, 30, 24);
        let hover = ui.hovers(action);
        let close = action == Action::Close;
        if hover && close {
            ui.canvas.round(b, 7, 0xE5484D);
        } else if hover {
            ui.canvas.round_tint(b, 7, 0xFFFFFF, 34);
        }
        let ink = match (hover && close, focused) {
            (true, _) => 0xFFFFFF,
            (false, true) => 0xC9CFDE,
            (false, false) => 0x6B7085,
        };
        let (cx, cy, d) = ((b.x + b.w / 2) * 16, (b.y + b.h / 2) * 16, 72);
        let c = &mut ui.canvas;
        match action {
            Action::Close => {
                c.line((cx - d, cy - d), (cx + d, cy + d), 22, ink);
                c.line((cx - d, cy + d), (cx + d, cy - d), 22, ink);
            }
            Action::Minimize => c.line((cx - d, cy), (cx + d, cy), 22, ink),
            _ => {
                let p = [(cx - d, cy - d), (cx + d, cy - d), (cx + d, cy + d), (cx - d, cy + d)];
                for k in 0..4 {
                    c.line(p[k], p[(k + 1) % 4], 20, ink);
                }
            }
        }
        ui.hit(b, action);
    }
    Rect::new(r.x + 1, r.y + TITLE, r.w - 2, r.h - TITLE - 1)
}

/// The bar at the top, floating over the wallpaper: the launcher button and the
/// app in front on the left, the date and time in the middle, and the load on
/// the right.
fn top_bar(ui: &mut Ui, front: Option<App>, menu: bool, s: &Snapshot, arabic_keys: bool, glass: &[Color]) {
    let w = ui.canvas.w;
    let bar = Rect::new(8, 5, w - 16, TOP - 10);
    let y = bar.y;
    ui.canvas.shadow(bar, 14, 90);
    ui.canvas.glass(bar, 15, glass, theme::BAR, 150);
    ui.canvas.outline(bar, 15, 0xFFFFFF, 30);
    ui.canvas.tint(Rect::new(bar.x + 16, y, bar.w - 32, 1), 0xFFFFFF, 36);
    edge_light(&mut ui.canvas, bar.x + 16, bar.right() - 16, bar.bottom() - 1, 170);
    ui.hit(Rect::new(0, 0, w, TOP), Action::Focus);

    let start = Rect::new(bar.x + 3, y + 1, 104, bar.h - 2);
    if menu || ui.hovers(Action::Menu) {
        ui.canvas.round_tint(start, 13, 0xFFFFFF, 34);
    }
    ui.canvas.picture(start.x + 4, y + 1, LOGO, 256);
    ui.canvas.text(start.x + 36, y + 7, "IronMind", theme::TEXT, Font::Bold);
    ui.hit(start, Action::Menu);
    let mut left = start.right() + 8;
    if let Some(app) = front {
        ui.canvas.fill(Rect::new(left, y + 9, 1, 12), theme::LINE);
        left = ui.canvas.text(left + 10, y + 7, app.title(), theme::DIM, Font::Regular);
    }

    let mut right = bar.right() - 6;
    // The keyboard: click, or Alt+Shift, to switch.
    let label = if arabic_keys { "\u{639}" } else { "EN" };
    let pill = Rect::new(right - 34, y + 5, 34, 20);
    ui.canvas.round_tint(pill, 10, if arabic_keys { theme::ACCENT } else { 0xFFFFFF }, if ui.hovers(Action::Keyboard) { 70 } else { 34 });
    ui.canvas.text_center(pill.x + pill.w / 2, pill.y + 2, label, theme::TEXT, Font::Bold);
    ui.hit(pill, Action::Keyboard);
    right = pill.x - 14;
    if w >= 700 {
        let running = s.jobs.iter().filter(|j| j.state == "running").count();
        let machines = s.team.len();
        // What is there, with a light: jobs of this machine, and machines of the team.
        for (n, one, many, color, action) in [
            (running, "job", "jobs", theme::CYAN, Action::Open(App::Monitor)),
            (machines, "agent", "agents", theme::TEAL, Action::Run("team")),
        ] {
            if n == 0 {
                continue;
            }
            let label = format!("{n} {}", crate::arabic::tr(if n == 1 { one } else { many }));
            let pill = Rect::new(right - Font::Small.width(&label) - 22, y + 6, Font::Small.width(&label) + 22, 18);
            ui.canvas.round_tint(pill, 9, color, if ui.hovers(action) { 70 } else { 36 });
            ui.canvas.outline(pill, 9, color, 120);
            ui.canvas.disc((pill.x + 9) * 16, (pill.y + 9) * 16, 3 * 16, color);
            ui.canvas.text(pill.x + 16, pill.y + 2, &label, theme::TEXT, Font::Small);
            ui.hit(pill, action);
            right = pill.x - 8;
        }
        right -= 6;
        let pool = percent(s.stats.pool_used as u64, s.stats.pool_size as u64);
        for text in [format!("MEM {pool}%"), format!("CPU {}%", s.cpu.last().unwrap_or(&0))] {
            let x = right - Font::Small.width(&text);
            ui.canvas.text(x, y + 8, &text, theme::TEXT, Font::Small);
            right = x - 12;
        }
        let spark = Rect::new(right - 48, y + 8, 48, 14);
        ui.canvas.chart(spark, &s.cpu[s.cpu.len().saturating_sub(24)..], 100, theme::ACCENT);
        right = spark.x - 14;
    }

    let (day, time) = widgets::day_and_time(s.stats.time);
    let width = Font::Small.width(&day) + 10 + Font::Bold.width(&time);
    let mut x = (w - width) / 2;
    if x + width > right {
        x = right - width;
    }
    if x > left + 10 {
        let end = ui.canvas.text(x, y + 8, &day, theme::DIM, Font::Small);
        ui.canvas.text(end + 10, y + 7, &time, theme::TEXT, Font::Bold);
    }
}

/// The dock: the launcher and every app, with a light under those that are open.
fn dock(ui: &mut Ui, front: Option<App>, opened: &[App], visible: &[App], menu: bool, glass: &[Color]) {
    let (w, h) = (ui.canvas.w, ui.canvas.h);
    let big = w >= 900 && h >= 600;
    let (size, step) = if big { (56, 64) } else { (24, 34) };
    let width = 16 + step + 17 + APPS.len() as i32 * step;
    let height = size + 18;
    let r = Rect::new((w - width) / 2, h - 8 - height, width, height);
    ui.canvas.shadow(r, 22, 120);
    ui.canvas.glass(r, 20, glass, 0x0A0C18, 150);
    ui.canvas.outline(r, 20, 0xFFFFFF, 34);
    edge_light(&mut ui.canvas, r.x + 20, r.right() - 20, r.y, 200);
    ui.hit(r, Action::Focus);

    let tile = Rect::new(r.x + 8 + (step - size) / 2, r.y + 7, size, size);
    let hover = menu || ui.hovers(Action::Menu);
    ui.canvas.round(tile, size / 4, 0x0B0D18);
    ui.canvas.round_tint(tile, size / 4, theme::ACCENT, if hover { 60 } else { 24 });
    ui.canvas.outline(tile, size / 4, theme::ACCENT, if hover { 230 } else { 130 });
    let logo = if big { DOCK_LOGO } else { LOGO };
    ui.canvas.picture(tile.x + (size - logo.size) / 2, tile.y + (size - logo.size) / 2, logo, 256);
    ui.hit(Rect::new(r.x + 8, r.y, step, r.h), Action::Menu);
    let line = r.x + 8 + step + 8;
    ui.canvas.tint(Rect::new(line, r.y + 14, 1, r.h - 28), 0xFFFFFF, 40);

    let mut tip = None;
    for (i, app) in APPS.into_iter().enumerate() {
        let cell = Rect::new(line + 9 + i as i32 * step, r.y, step, r.h);
        let action = if opened.contains(&app) { Action::Taskbar(app) } else { Action::Open(app) };
        let hover = ui.hovers(action);
        let x = cell.x + (step - size) / 2;
        ui.canvas.picture(x, r.y + 7 - if hover { 4 } else { 0 }, icon(i, big), 256);
        let (mid, y) = (cell.x + step / 2, r.bottom() - 5);
        if front == Some(app) {
            ui.canvas.tint(Rect::new(mid - 12, y - 1, 24, 5), theme::ACCENT, 50);
            ui.canvas.round(Rect::new(mid - 8, y, 16, 3), 1, theme::ACCENT);
        } else if opened.contains(&app) {
            let color = if visible.contains(&app) { theme::CYAN } else { theme::DIM };
            ui.canvas.round(Rect::new(mid - 2, y, 4, 3), 1, color);
        }
        ui.hit(cell, action);
        if hover {
            tip = Some((mid, app));
        }
    }
    if let Some((x, app)) = tip {
        let label = app.title();
        let tw = Font::Small.width(label) + 18;
        let b = Rect::new(x - tw / 2, r.y - 32, tw, 24);
        ui.canvas.round(b, 8, 0x10131F);
        ui.canvas.outline(b, 8, theme::CYAN, 110);
        ui.canvas.text_center(x, b.y + 5, label, theme::TEXT, Font::Small);
    }
}

/// The launcher: type to find an app, or a command to run in the terminal.
fn launcher(ui: &mut Ui, chosen: usize, query: &str, glass: &[Color]) {
    let (w, h) = (ui.canvas.w, ui.canvas.h);
    let cols = launcher_columns(w);
    let rows = (APPS.len() as i32 + cols - 1) / cols;
    let cell = (120, 100);
    let (pw, ph) = (cols * cell.0 + 40, 74 + rows * cell.1 + 64);
    let r = Rect::new((w - pw) / 2, TOP + ((h - TOP - DOCK - ph) / 3).max(6), pw, ph);
    let all = ui.canvas.bounds();
    ui.canvas.tint(all, 0x000000, 90);
    ui.canvas.shadow(r, 30, 170);
    ui.canvas.glass(r, 18, glass, 0x0B0D18, 205);
    ui.canvas.outline(r, 18, theme::CYAN, 90);
    corners(&mut ui.canvas, r, theme::ACCENT);
    ui.hit(r, Action::Focus);

    let field = Rect::new(r.x + 20, r.y + 20, pw - 40, 38);
    ui.canvas.round(field, 10, 0x080910);
    ui.canvas.outline(field, 10, theme::ACCENT, 170);
    let (gx, gy) = (field.x + 19, field.y + 17);
    ui.canvas.ring(gx, gy, 5, 7, 0, 3600, (theme::DIM, theme::DIM), 256);
    ui.canvas.line((gx * 16 + 90, gy * 16 + 90), (gx * 16 + 150, gy * 16 + 150), 30, theme::DIM);
    let tx = field.x + 38;
    let caret = if query.is_empty() {
        let hint = Font::Regular.fit(crate::arabic::tr("Search apps, or type a command to run"), field.w - 90);
        ui.canvas.text(tx + 4, field.y + 11, &hint, theme::DIM, Font::Regular);
        tx
    } else {
        let shown = Font::Regular.fit(query, field.w - 90);
        ui.canvas.text(tx, field.y + 11, &shown, theme::TEXT, Font::Regular) + 1
    };
    ui.canvas.fill(Rect::new(caret, field.y + 10, 2, 18), theme::ACCENT);
    ui.canvas.text(field.right() - 12 - Font::Small.width("esc"), field.y + 12, "esc", theme::DIM, Font::Small);

    let list = matching(query);
    let top = field.bottom() + 16;
    if list.is_empty() {
        let mid = r.x + pw / 2;
        ui.canvas.picture(mid - 28, top + 20, icon(App::Terminal as usize, true), 256);
        let line = Font::Regular.fit(&format!("Enter runs \u{201c}{}\u{201d} in the terminal", query.trim()), pw - 60);
        ui.canvas.text_center(mid, top + 90, &line, theme::TEXT, Font::Regular);
    }
    for (k, app) in list.iter().enumerate() {
        let (col, row) = (k as i32 % cols, k as i32 / cols);
        let b = Rect::new(r.x + 20 + col * cell.0, top + row * cell.1, cell.0, cell.1).inset(4);
        let on = k == chosen.min(list.len() - 1) || ui.hovers(Action::Open(*app));
        if on {
            ui.canvas.round_tint(b, 12, theme::CYAN, 30);
            ui.canvas.outline(b, 12, theme::CYAN, 140);
        }
        ui.canvas.picture(b.x + (b.w - 56) / 2, b.y + 8, icon(*app as usize, true), 256);
        ui.canvas.text_center(b.x + b.w / 2, b.y + 70, app.title(), if on { theme::TEXT } else { theme::DIM }, Font::Small);
        ui.hit(b, Action::Open(*app));
    }

    let y = r.bottom() - 50;
    ui.canvas.tint(Rect::new(r.x + 20, y - 8, pw - 40, 1), 0xFFFFFF, 26);
    let end = ui.canvas.text(r.x + 22, y + 10, VERSION, theme::TEXT, Font::Bold);
    if pw >= 600 {
        ui.canvas.text(end + 8, y + 12, crate::arabic::tr("\u{b7} its own kernel, in Rust"), theme::DIM, Font::Small);
    }
    let bw = 110;
    ui.button(Rect::new(r.right() - 20 - bw, y + 2, bw, 34), crate::arabic::tr("Shut down"), Action::Run("shutdown"), false);
    ui.button(Rect::new(r.right() - 28 - 2 * bw, y + 2, bw, 34), crate::arabic::tr("Restart"), Action::Run("reboot"), false);
    // Names itself in the other language, so it can be found in either.
    let other = if crate::arabic::on() { "English" } else { "\u{627}\u{644}\u{639}\u{631}\u{628}\u{64a}\u{629}" };
    if pw >= 500 {
        ui.button(Rect::new(r.right() - 36 - 2 * bw - 90, y + 2, 90, 34), other, Action::Language, false);
    }
}

const CURSOR: [&str; 17] = [
    "X           ",
    "XX          ",
    "X.X         ",
    "X..X        ",
    "X...X       ",
    "X....X      ",
    "X.....X     ",
    "X......X    ",
    "X.......X   ",
    "X........X  ",
    "X.........X ",
    "X......XXXXX",
    "X...X..X    ",
    "X..XX..X    ",
    "X.X  X..X   ",
    "XX   X..X   ",
    "      XX    ",
];

/// Returns the covered pixels as (index, color).
fn draw_cursor(c: &mut Canvas, (mx, my): (i32, i32)) -> Vec<(usize, Color)> {
    let mut under = Vec::with_capacity(17 * 12);
    for (dy, row) in CURSOR.iter().enumerate() {
        for (dx, b) in row.bytes().enumerate().filter(|&(_, b)| b != b' ') {
            let (x, y) = (mx + dx as i32, my + dy as i32);
            if x < c.w && y < c.h {
                let i = (y * c.w + x) as usize;
                under.push((i, c.px[i]));
                c.px[i] = if b == b'X' { 0x05090B } else { 0xF5F8F9 };
            }
        }
    }
    under
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Fake {
        ran: Vec<String>,
        files: alloc::collections::BTreeMap<String, Option<Vec<u8>>>,
        chat: Option<Box<Chat>>,
        played: usize,
        now: core::cell::Cell<u64>,
        out: Vec<u8>,
        news: bool,
        open: Option<String>,
    }
    impl System for Fake {
        fn shell_send(&mut self, line: &str, _: usize) -> Result<(), String> {
            self.ran.push(line.into());
            self.out.extend_from_slice(b"ok\n");
            if let Some(what) = line.strip_prefix("open ") {
                self.open = Some(format!("app:{what}"));
            }
            self.news = true;
            Ok(())
        }
        fn shell_news(&self) -> bool {
            self.news
        }
        fn shell_take(&mut self, into: &mut Vec<u8>) -> crate::ShellState {
            self.news = false;
            into.append(&mut self.out);
            crate::ShellState { folder: "/".into(), open: self.open.take(), exit: false, ..Default::default() }
        }
        fn shell_interrupt(&mut self) {
            self.ran.push("^C".into());
        }
        fn new_messages(&mut self) -> Vec<String> {
            Vec::new()
        }
        fn jobs(&self) -> Vec<JobRow> {
            let job = JobRow {
                id: 7, name: "spin", state: "running", priority: "low", budget: 1 << 24, peak: 0, cpu_ms: 10, active: true,
            };
            vec![job]
        }
        fn stats(&self) -> Stats {
            self.now.set(self.now.get() + 1);
            let n = self.now.get();
            Stats { ticks: n * 30, idle_ticks: n * 7, time: n * 61, ..Stats::default() }
        }
        fn training(&self, _: &mut Training) {}
        fn scores(&self) -> Scores {
            let mut s = Scores { job: 3, ..Scores::EMPTY };
            s.push(crate::Score { security: false, name: "memory read", unit: "GB/s", milli: 14_650 });
            s.push(crate::Score { security: true, name: "ChaCha20 encryption", unit: "MB/s", milli: 1_509_920 });
            s
        }
        fn cpu_name(&self) -> String {
            "test".into()
        }
        fn sound_card(&self) -> Option<&'static str> {
            Some("test")
        }
        fn play(&mut self, fill: &mut dyn FnMut(u32, &mut [i16])) -> usize {
            let mut sound = [0; 512];
            fill(22050, &mut sound);
            self.played += sound.len();
            0
        }
        fn silence(&mut self) {}
        fn chat(&self, into: &mut Chat) -> String {
            if let Some(c) = &self.chat {
                into.clone_from(c);
            }
            String::new()
        }
        fn chat_load(&mut self, path: &str) -> Result<(), String> {
            self.ran.push(format!("load {path}"));
            let mut c = Box::new(Chat::EMPTY);
            (c.job, c.state) = (7, crate::ChatState::Ready);
            self.chat = Some(c);
            Ok(())
        }
        fn chat_ask(&mut self, text: &str) -> Result<(), String> {
            self.ran.push(format!("ask {text}"));
            let c = self.chat.as_mut().ok_or("no model")?;
            c.begin(Chat::QUESTION);
            c.push(text.as_bytes());
            c.begin(Chat::ANSWER);
            c.state = crate::ChatState::Writing;
            Ok(())
        }
        fn chat_stop(&mut self) {
            self.ran.push("stop".into());
        }
        fn chat_forget(&mut self) {
            self.ran.push("forget".into());
        }
        fn disk_usage(&self) -> Option<(u64, u64)> {
            Some((0, 1 << 20))
        }
        fn list(&self, folder: &str) -> Result<Vec<crate::FileRow>, String> {
            if folder != "/" && !self.files.contains_key(folder) {
                return Err("no such folder".into());
            }
            let prefix = if folder == "/" { "/".into() } else { format!("{folder}/") };
            let inside = |p: &String| p.strip_prefix(&prefix).filter(|n| !n.contains('/')).map(String::from);
            Ok(self
                .files
                .iter()
                .filter_map(|(p, f)| {
                    let size = f.as_ref().map_or(0, |d| d.len() as u64);
                    Some(crate::FileRow { name: inside(p)?, dir: f.is_none(), size })
                })
                .collect())
        }
        fn read(&self, path: &str, _: usize) -> Result<Vec<u8>, String> {
            self.files.get(path).cloned().flatten().ok_or("no such file".into())
        }
        fn write(&mut self, path: &str, data: &[u8]) -> Result<(), String> {
            self.files.insert(path.into(), Some(data.into()));
            Ok(())
        }
        fn make_dir(&mut self, path: &str) -> Result<(), String> {
            self.files.insert(path.into(), None);
            Ok(())
        }
        fn remove(&mut self, path: &str) -> Result<(), String> {
            self.files.remove(path).map(|_| ()).ok_or("no such file".into())
        }
    }

    fn desktop() -> Desktop<Fake> {
        let mut d = Desktop::new(1280, 800, Fake::default());
        d.frame(|_, _, _| {});
        d
    }

    fn go(d: &mut Desktop<Fake>, x: i32, y: i32, left: bool) {
        let (mx, my) = d.mouse;
        d.event(Event::Mouse { dx: (x - mx) as i16, dy: (y - my) as i16, left });
        d.frame(|_, _, _| {});
    }

    fn click(d: &mut Desktop<Fake>, action: Action) {
        let r = d.find(action);
        go(d, r.x + r.w / 2, r.y + r.h / 2, false);
        go(d, r.x + r.w / 2, r.y + r.h / 2, true);
        go(d, r.x + r.w / 2, r.y + r.h / 2, false);
    }

    #[test]
    fn typing_runs_commands_and_history_recalls_them() {
        let mut d = desktop();
        for b in b"mem" {
            d.event(Event::Key(Key::Char(*b as char)));
        }
        d.event(Event::Key(Key::Enter));
        d.frame(|_, _, _| {});
        d.event(Event::Key(Key::Up));
        d.event(Event::Key(Key::Enter));
        d.frame(|_, _, _| {});
        assert_eq!(d.sys.ran, ["mem", "mem"]);
        assert!(d.terminal.contents().contains("mem\nok"));
        // A suggestion from history, accepted with the right arrow.
        for k in [Key::Char('m'), Key::Right, Key::Enter] {
            d.event(Event::Key(k));
        }
        d.frame(|_, _, _| {});
        assert_eq!(d.sys.ran[2], "mem");
        for k in [Key::Char('x'), Key::Ctrl(b'c'), Key::Char('o'), Key::Char('p'), Key::Left, Key::Char('o'), Key::Home] {
            d.event(Event::Key(k));
        }
        for b in b"open music" {
            d.event(Event::Key(Key::Char(*b as char)));
        }
        for k in [Key::Ctrl(b'w'), Key::Ctrl(b'w'), Key::Ctrl(b'k')] {
            d.event(Event::Key(k));
        }
        for b in b"open music" {
            d.event(Event::Key(Key::Char(*b as char)));
        }
        d.event(Event::Key(Key::Enter));
        d.frame(|_, _, _| {});
        assert_eq!(d.sys.ran[3], "open music");
        assert_eq!(d.front(), Some(App::Music));
    }

    fn keys(d: &mut Desktop<Fake>, list: &[Key]) {
        for k in list {
            d.event(Event::Key(*k));
            d.frame(|_, _, _| {});
        }
    }
    fn write(d: &mut Desktop<Fake>, text: &str) {
        let list: Vec<Key> = text.chars().map(|c| if c == '\n' { Key::Enter } else { Key::Char(c) }).collect();
        keys(d, &list);
    }

    #[test]
    fn arabic_keyboard_and_interface() {
        let mut d = desktop();
        write(&mut d, "echo ");
        keys(&mut d, &[Key::Layout]);
        write(&mut d, "lvpfh "); // مرحبا on the Arabic layout
        write(&mut d, "fhguhgl"); // بالعالم
        keys(&mut d, &[Key::Layout]);
        write(&mut d, " 2026\n");
        assert_eq!(d.sys.ran, ["echo مرحبا بالعالم 2026"]);
        click(&mut d, Action::Keyboard);
        write(&mut d, "b");
        assert_eq!(d.terminal.input.iter().collect::<String>(), "لا");
        // The interface in Arabic: app names, and search by either name.
        d.click(None, Action::Language);
        assert_eq!(App::Terminal.title(), "الطرفية");
        assert_eq!(matching("الحاس"), [App::Calculator]);
        assert_eq!(matching("calc"), [App::Calculator]);
        d.frame(|_, _, _| {});
        d.click(None, Action::Language);
        assert_eq!(App::Terminal.title(), "Terminal");
    }

    #[test]
    fn creating_editing_and_deleting_files() {
        let mut d = desktop();
        click(&mut d, Action::Open(App::Files));
        click(&mut d, Action::NewFolder);
        write(&mut d, "docs\n");
        assert_eq!(d.sys.files.get("/docs"), Some(&None));
        click(&mut d, Action::Row(0)); // already selected, so this opens it
        click(&mut d, Action::NewFile);
        write(&mut d, "a.txt\n");
        assert_eq!(d.front(), Some(App::Editor));

        write(&mut d, "hello\nworld");
        keys(&mut d, &[Key::Home, Key::Backspace, Key::Char(' '), Key::End, Key::Char('!'), Key::Left, Key::Delete]);
        assert_eq!(d.sys.files["/docs/a.txt"], Some(b"".to_vec()), "changed before saving");
        keys(&mut d, &[Key::Save]);
        assert_eq!(d.sys.files["/docs/a.txt"], Some(b"hello world".to_vec()));

        // Unsaved changes are never dropped by opening another file.
        write(&mut d, "X");
        d.sys.files.insert("/docs/b.txt".into(), Some(b"other".to_vec()));
        d.edit(Some("/docs/b.txt".into()));
        keys(&mut d, &[Key::Save]);
        assert_eq!(d.sys.files["/docs/a.txt"], Some(b"hello worldX".to_vec()));
        assert_eq!(d.sys.files["/docs/b.txt"], Some(b"other".to_vec()));

        d.raise(App::Files);
        d.dirty = true;
        d.frame(|_, _, _| {});
        click(&mut d, Action::Row(1));
        click(&mut d, Action::Delete);
        assert!(d.sys.files.contains_key("/docs/b.txt"), "deleted without a second click");
        click(&mut d, Action::Delete);
        assert!(!d.sys.files.contains_key("/docs/b.txt"));
        assert!(d.sys.files.contains_key("/docs/a.txt"));
    }

    #[test]
    fn long_files_scroll_and_binary_files_are_refused() {
        let mut d = desktop();
        let text: String = (0..500).map(|i| format!("{i} {}\n", "x".repeat(300))).collect();
        d.sys.files.insert("/long".into(), Some(text.clone().into_bytes()));
        d.sys.files.insert("/bin".into(), Some(vec![0, 200, 3]));
        d.edit(Some("/long".into()));
        let mut moves = vec![Key::PageDown; 40];
        moves.extend([Key::Up, Key::End, Key::Right, Key::Left, Key::PageUp, Key::Save]);
        keys(&mut d, &moves);
        assert_eq!(d.sys.files["/long"], Some(text.into_bytes()));
        d.edit(Some("/bin".into()));
        keys(&mut d, &[Key::Save]);
        assert_eq!(d.sys.files["/bin"], Some(vec![0, 200, 3]));
    }

    #[test]
    fn chatting_with_a_model() {
        let mut d = desktop();
        d.sys.files.insert("/models".into(), None);
        d.sys.files.insert("/models/circle.rnn".into(), Some(vec![0]));
        d.sys.files.insert("/models/small.gguf".into(), Some(vec![0]));
        click(&mut d, Action::Open(App::Chat));
        write(&mut d, "too early\n");
        click(&mut d, Action::LoadModel(0));
        assert_eq!(d.sys.ran, ["load /models/small.gguf"]);
        write(&mut d, "\nHow are you?\n"); // what was typed is still there
        assert_eq!(d.sys.ran[1], "ask too early");
        write(&mut d, "x\n");
        assert_eq!(d.sys.ran.len(), 2, "asked while the model was answering");
        click(&mut d, Action::StopAnswer);
        assert_eq!(d.sys.ran[2], "stop");

        // Any text must be drawable, at any scroll position.
        let c = d.sys.chat.as_mut().unwrap();
        c.state = crate::ChatState::Ready;
        for i in 0..3000 {
            c.push(["word ", "\n```rust\nfn main() {}\n```\n", "\u{e9}\u{4f60}", "\n\n", "longwordwithoutspaces", "\t"][i % 6].as_bytes());
            c.push(&[0xF0, 0x9F][..i % 3]);
            if i % 100 == 0 {
                c.begin((i / 100 % 3) as u8 + 1);
            }
        }
        d.refresh();
        for k in [Key::PageUp, Key::PageUp, Key::Up, Key::PageDown, Key::Down] {
            keys(&mut d, &vec![k; 30]);
        }
        write(&mut d, &"a".repeat(1500));
        click(&mut d, Action::NewChat);
        assert_eq!(d.sys.ran.last().unwrap(), "forget");
    }

    #[test]
    fn long_conversations_drop_their_start() {
        let mut c = Box::new(Chat::EMPTY);
        for i in 0..5000 {
            c.begin(Chat::QUESTION);
            c.push(format!("question {i}\u{7}").as_bytes());
        }
        let parts: Vec<(u8, &[u8])> = c.parts().collect();
        assert!(parts.len() > 400);
        assert_eq!(parts.last().unwrap(), &(Chat::QUESTION, b"question 4999".as_slice()));
    }

    #[test]
    fn buttons_run_and_stop_jobs() {
        let mut d = desktop();
        click(&mut d, Action::Open(App::Monitor));
        click(&mut d, Action::Run("run bench"));
        click(&mut d, Action::Kill(7));
        assert_eq!(d.sys.ran, ["run bench", "kill 7"]);
    }

    #[test]
    fn clicks_faster_than_the_screen_reach_the_right_window() {
        let mut d = desktop();
        click(&mut d, Action::Open(App::Monitor));
        let button = d.find(Action::Run("run bench"));
        click(&mut d, Action::Open(App::Chat)); // covers the button
        let taskbar = d.find(Action::Taskbar(App::Monitor));
        for r in [taskbar, button] {
            for left in [false, true, false] {
                let (mx, my) = d.mouse;
                let (x, y) = (r.x + r.w / 2, r.y + r.h / 2);
                d.event(Event::Mouse { dx: (x - mx) as i16, dy: (y - my) as i16, left }); // no frame
            }
        }
        assert_eq!((d.front(), d.sys.ran.last().unwrap().as_str()), (Some(App::Monitor), "run bench"));
    }

    #[test]
    fn windows_move_resize_and_close() {
        let mut d = desktop();
        let start = d.window(App::Terminal).rect;
        go(&mut d, start.x + 100, start.y + 10, false);
        go(&mut d, start.x + 100, start.y + 10, true);
        go(&mut d, start.x + 150, start.y + 40, true);
        go(&mut d, start.x + 150, start.y + 40, false);
        go(&mut d, 5, 5, false);
        let moved = d.window(App::Terminal).rect;
        assert_eq!((moved.x, moved.y), (start.x + 50, start.y + 30));

        go(&mut d, moved.right() - 5, moved.bottom() - 5, true);
        go(&mut d, 0, 0, true);
        go(&mut d, 0, 0, false);
        let small = d.window(App::Terminal).rect;
        assert_eq!((small.w, small.h), App::Terminal.min_size());

        click(&mut d, Action::Minimize);
        assert!(!d.is_open(App::Terminal));
        click(&mut d, Action::Taskbar(App::Terminal));
        assert!(d.is_open(App::Terminal));
        click(&mut d, Action::Close);
        assert!(!d.is_open(App::Terminal) && d.opened.is_empty());
        click(&mut d, Action::Open(App::Terminal));
        assert_eq!(d.front(), Some(App::Terminal));
    }

    #[test]
    fn windows_snap_to_the_edges() {
        let mut d = desktop();
        let start = d.window(App::Terminal).rect;
        let (x, y) = (start.x + 200, start.y + 10);
        go(&mut d, x, y, true);
        go(&mut d, 1279, 300, true);
        go(&mut d, 1279, 300, false);
        assert_eq!(d.window(App::Terminal).rect, Rect::new(640, TOP, 640, 800 - TOP - DOCK));
        // Pulled away, it has its old size again.
        go(&mut d, 900, TOP + 10, true);
        go(&mut d, 700, 200, true);
        go(&mut d, 700, 200, false);
        let back = d.window(App::Terminal).rect;
        assert_eq!((back.w, back.h), (start.w, start.h));
        assert!(back.contains(700, 200));
    }

    #[test]
    fn the_start_menu_opens_apps() {
        let mut d = desktop();
        click(&mut d, Action::Menu);
        click(&mut d, Action::Open(App::Clock));
        assert_eq!((d.front(), d.menu), (Some(App::Clock), None));
        keys(&mut d, &[Key::Menu, Key::Char('c'), Key::Char('a'), Key::Char('l'), Key::Char('c'), Key::Enter]);
        assert_eq!(d.front(), Some(App::Calculator));
        // Names that start with it come first: Chat, Calculator, Clock, then Music.
        keys(&mut d, &[Key::Menu, Key::Char('c'), Key::Right, Key::Enter]);
        assert_eq!(d.front(), Some(App::Calculator));
        keys(&mut d, &[Key::Char('2'), Key::CloseWindow, Key::Menu, Key::Escape]);
        assert_eq!((d.front(), d.menu), (Some(App::Clock), None));
        click(&mut d, Action::Menu);
        go(&mut d, 1200, 700, true); // the empty desktop
        assert_eq!(d.menu, None);
        // Anything else runs in the terminal.
        keys(&mut d, &[Key::Menu, Key::Char('l'), Key::Char('s'), Key::Char('x'), Key::Enter]);
        d.frame(|_, _, _| {});
        assert_eq!((d.front(), d.sys.ran.last().map(|s| s.as_str())), (Some(App::Terminal), Some("lsx")));
    }

    #[test]
    fn music_plays_until_it_is_stopped() {
        let mut d = desktop();
        click(&mut d, Action::Open(App::Music));
        d.refresh();
        assert_eq!((d.sys.played, d.busy()), (0, false));
        click(&mut d, Action::Song(2));
        click(&mut d, Action::Minimize); // goes on in the background
        let before = d.sys.played;
        d.refresh();
        assert!(d.busy() && d.sys.played > before);
        click(&mut d, Action::Taskbar(App::Music));
        for _ in 0..20 {
            d.refresh();
            d.frame(|_, _, _| {});
        }
        click(&mut d, Action::Volume);
        click(&mut d, Action::Next);
        click(&mut d, Action::Close);
        let before = d.sys.played;
        d.refresh();
        assert_eq!((d.sys.played, d.busy()), (before, false));
    }

    #[test]
    fn exact_pointer_positions() {
        let mut d = desktop();
        for (x, y, want) in [(0, 0, (0, 0)), (65535, 65535, (1279, 799)), (32768, 32768, (640, 400))] {
            d.event(Event::MouseAt { x, y, left: false });
            assert_eq!(d.mouse, want);
        }
    }

    #[test]
    fn maximize_and_restore() {
        let mut d = desktop();
        let before = d.window(App::Terminal).rect;
        click(&mut d, Action::Maximize);
        assert_eq!(d.window(App::Terminal).rect, Rect::new(0, TOP, 1280, 800 - TOP - DOCK));
        click(&mut d, Action::Maximize);
        assert_eq!(d.window(App::Terminal).rect, before);
    }

    #[test]
    fn screen_always_matches_the_scene() {
        let mut d = desktop();
        let mut screen = d.shown.clone();
        for (x, y, left) in [(3, 3, false), (200, 30, true), (900, 600, true), (900, 600, false), (1279, 799, false), (640, 400, false)] {
            let (mx, my) = d.mouse;
            d.event(Event::Mouse { dx: (x - mx) as i16, dy: (y - my) as i16, left });
            d.frame(|x, y, row| screen[y * 1280 + x..][..row.len()].copy_from_slice(row));
        }
        d.dirty = true;
        d.shown.fill(Color::MAX);
        let mut fresh = vec![0; screen.len()];
        d.frame(|x, y, row| fresh[y * 1280 + x..][..row.len()].copy_from_slice(row));
        assert!(screen == fresh);
    }

    #[test]
    fn small_updates_give_the_same_picture() {
        for w in [1280, 800] {
            let mut d = Desktop::new(w, 800, Fake::default());
            d.frame(|_, _, _| {});
            // A window behind the taskbar, and the pointer on top of it.
            d.window(App::Terminal).rect = Rect::new(w - 400, 500, 500, 320);
            d.dirty = true;
            d.event(Event::MouseAt { x: 63000, y: 64500, left: false });
            for _ in 0..5 {
                d.frame(|_, _, _| {});
                d.refresh();
                assert!(!d.dirty);
                let mut pixels = 0;
                d.frame(|_, _, row| pixels += row.len());
                assert!((1..w as usize * 200).contains(&pixels), "{pixels}");
                let hits = d.ui.hits.len();
                let partial = d.shown.clone();
                d.dirty = true;
                d.frame(|_, _, _| {});
                assert!(partial == d.shown && hits == d.ui.hits.len());
            }
        }
    }

    #[test]
    fn moving_the_pointer_only_touches_rows_near_it() {
        let mut d = desktop();
        go(&mut d, 640, 10, false); // empty desktop above the windows
        let mut rows = 0;
        d.event(Event::Mouse { dx: 4, dy: 0, left: false });
        d.frame(|_, _, _| rows += 1);
        assert!(rows > 0 && rows <= CURSOR.len());
    }

    #[test]
    fn odd_screen_sizes_do_not_crash() {
        for (w, h) in [(640, 480), (800, 600), (1920, 1080)] {
            let mut d = Desktop::new(w, h, Fake::default());
            d.frame(|_, _, _| {});
            for app in APPS {
                d.raise(app);
                d.dirty = true;
                d.frame(|_, _, _| {});
            }
            for _ in 0..4 {
                d.event(Event::Key(Key::AltTab));
                d.frame(|_, _, _| {});
            }
        }
    }
}
