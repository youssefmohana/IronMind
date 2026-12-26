//! Windows, the top bar, the dock, the launcher, the system core display, mouse
//! handling and screen updates.

use crate::theme::{paint, theme, DARK};
use crate::calculator::Calculator;
use crate::canvas::{icon, Canvas, Color, Font, Rect, DOCK_LOGO, LOGO, MID_LOGO};
use crate::chat::ChatApp;
use crate::clock::Clock;
use crate::deck::Deck;
use crate::tabs::Tabs;
use crate::files::Files;
use crate::builds::{Ask, Board};
use crate::inspector::Inspector;
use crate::panel::Panel;
use crate::map::Map;
use crate::music::Music;
use crate::review::Review;
use crate::terminal::Terminal;
use crate::wallpaper::{self, Backdrop};
use crate::widgets::{self, Toasts};
use crate::{theme as themes, tiles};
use crate::{apps, Question, Arrow, Chat, ChatState, Event, JobRow, Key, Scores, Stats, System, Training};
use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

mod desks;
mod guests;

const TITLE: i32 = 34;
/// The bar at the top of the screen.
const TOP: i32 = 40;
/// Room at the bottom for the dock.
const DOCK: i32 = 84;
/// Of the corners of windows.
const RADIUS: i32 = 12;
/// How far a window's shadow and light reach.
const SHADOW: i32 = 26;
/// Pixels that are sent to the screen together.
const PIECE: usize = 64;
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
    Deck,
    Review,
    Map,
    Apps,
    Builds,
    // Windows of sandboxed apps.
    Guest1,
    Guest2,
    Guest3,
    Guest4,
}

/// In the order of the dock and the launcher.
pub const APPS: [App; 16] = [
    App::Terminal,
    App::Chat,
    App::Deck,
    App::Files,
    App::Editor,
    App::Review,
    App::Builds,
    App::Monitor,
    App::Lab,
    App::Bench,
    App::Music,
    App::Calculator,
    App::Clock,
    App::Map,
    App::Apps,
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
            App::Deck => "Agents",
            App::Review => "Review",
            App::Map => "Team",
            App::Apps => "Apps",
            App::Builds => "Builds",
            App::Guest1 | App::Guest2 | App::Guest3 | App::Guest4 => "App",
        }
    }
    /// Sandboxed apps share one.
    fn icon(self) -> usize {
        (self as usize).min(App::Guest1 as usize)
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
            App::Deck => (480, 340),
            App::Review => (560, 260),
            App::Map => (420, 320),
            App::Apps => (520, 300),
            App::Builds => (420, 200),
            App::Guest1 | App::Guest2 | App::Guest3 | App::Guest4 => (260, 160),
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
            App::Deck => (900, 560),
            App::Review => (860, 520),
            App::Map => (700, 520),
            App::Apps => (760, 480),
            App::Builds => (700, 420),
            App::Guest1 | App::Guest2 | App::Guest3 | App::Guest4 => (520, 420),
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
    /// Of the Deck or the team.
    Card(usize),
    /// What `Deck::act` takes.
    Agent(char),
    /// What `Review::act` takes.
    Change(char),
    /// To the question of an app.
    Answer(usize),
    /// Another theme.
    Theme,
    /// Go to a workspace.
    Desk(u8),
    // Files
    Row(usize),
    Up,
    NewFile,
    NewFolder,
    Rename,
    Undo,
    Delete,
    // Editor
    Tab(usize),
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
    /// Where clicks count, whatever part is being drawn.
    bounds: Rect,
    hover: Option<(Option<App>, Action)>,
    app: Option<App>,
}

impl Ui {
    pub fn hit(&mut self, rect: Rect, action: Action) {
        let rect = rect.intersect(self.bounds);
        self.hits.push(Hit { rect, app: self.app, action });
    }

    /// Whether the pointer is on the part with this action.
    pub fn hovers(&self, action: Action) -> bool {
        self.hover == Some((self.app, action))
    }

    pub fn button(&mut self, r: Rect, label: &str, action: Action, primary: bool) {
        let label = crate::arabic::tr(label);
        let (fill, text) = match (primary, self.hovers(action)) {
            (true, false) => (theme().accent, theme().on_accent),
            (true, true) => (theme().accent_hover, theme().on_accent),
            (false, false) => (theme().button, theme().text),
            (false, true) => (theme().button_hover, theme().text),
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
    pub agents: Vec<crate::AgentCard>,
    /// Changes that wait for a yes.
    pub held: Vec<crate::HeldRow>,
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
    /// The workspace it is on, from 1.
    desk: u8,
}

impl Window {
    fn seen(&self, desk: u8) -> bool {
        self.shown == Shown::Open && self.desk == desk
    }
}

/// A workspace: do its windows share the screen, and what part does the first one get?
#[derive(Clone, Copy, PartialEq)]
struct Layout {
    tiled: bool,
    split: i32,
}

const DESKS: usize = 9;
/// Answers on the Deck are shown up to this many bytes from their end.
const DECK_TAIL: usize = 4000;
/// The arrangement is saved at most this often.
const SAVE_MS: u64 = 5000;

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
    wallpaper: Backdrop,
    /// The wallpaper blurred, for glass.
    glass: Backdrop,
    /// A sum over each piece of a row that the screen currently shows, to send only
    /// what differs. A second copy of the screen would take 60 times the memory.
    shown: Vec<u64>,
    /// Back to front.
    windows: Vec<Window>,
    /// Apps in the order in which they were opened, for the taskbar.
    opened: Vec<App>,
    /// The launcher, with the chosen app, while it is open.
    menu: Option<usize>,
    /// What is typed in the launcher.
    query: String,
    drag: Option<Drag>,
    /// The button is held down over the text of the editor.
    selecting: Option<App>,
    /// What was last copied.
    clip: String,
    /// The place that the dragged window would snap to is shown.
    snapping: bool,
    mouse: (i32, i32),
    left: bool,
    drawn_cursor: (i32, i32),
    /// The scene changed in many places.
    dirty: bool,
    /// Else, what is inside these windows did.
    touched: Vec<App>,
    /// And these parts did.
    damage: Vec<Rect>,
    /// The parts drawn in the last frame.
    #[cfg(test)]
    last: Vec<Rect>,
    /// Only the time and load in the taskbar changed.
    status_changed: bool,
    terminal: Terminal,
    /// Keys type Arabic letters.
    arabic_keys: bool,
    files: Files,
    editor: Tabs,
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
    deck: Deck,
    review: Review,
    map: Map,
    inspector: Inspector,
    board: Board,
    guests: [Panel; crate::GUESTS],
    asking: Option<guests::Asking>,
    desk: u8,
    layouts: [Layout; DESKS],
    /// What was last saved of the arrangement, and when.
    saved: (String, u64),
    /// Cards for jobs that ended.
    toasts: Toasts,
}

impl<S: System> Desktop<S> {
    pub fn new(w: i32, h: i32, sys: S) -> Self {
        let window = |app: App| {
            let (min, size) = (app.min_size(), app.start_size());
            let size = ((w - 20).min(size.0).max(min.0), (h - TOP - DOCK - 20).min(size.1).max(min.1));
            // Each a little further down and to the right.
            let step = app as i32 % 6 * 26;
            let left = if w >= 1000 { 56 } else { 10 };
            let x = (left + step).min(w - size.0 - 10).max(0);
            let y = (TOP + 22 + step).min(h - DOCK - size.1 - 10).max(TOP);
            Window { app, rect: Rect::new(x, y, size.0, size.1), restore: None, shown: Shown::Closed, desk: 1 }
        };
        let cpu_name = sys.cpu_name();
        let mut background = Canvas { w, h, px: Vec::new(), clip: Rect::new(0, 0, w, h) };
        let hud = hud_area(&background);
        background.px = wallpaper::draw(w, h, hud.map(core_center));
        let glass = Backdrop::frosted(&background.px, w as usize, h as usize);
        if let Some(r) = hud {
            hud_static(&mut background, r);
        }
        let wallpaper = Backdrop::new(&background.px, w as usize, h as usize);
        let mut d = Desktop {
            ui: Ui { bounds: background.bounds(), canvas: background, hits: Vec::new(), hover: None, app: None },
            glass,
            wallpaper,
            shown: vec![0; (w as usize).div_ceil(PIECE) * h as usize],
            windows: APPS.into_iter().chain(guests::WINDOWS).map(window).collect(),
            opened: Vec::new(),
            menu: None,
            query: String::new(),
            drag: None,
            selecting: None,
            clip: String::new(),
            snapping: false,
            mouse: (w / 2, h / 2),
            left: false,
            drawn_cursor: (w / 2, h / 2),
            dirty: true,
            touched: Vec::new(),
            damage: Vec::new(),
            #[cfg(test)]
            last: Vec::new(),
            status_changed: false,
            terminal: Terminal::new(),
            arabic_keys: false,
            files: Files::new(),
            editor: Tabs::new(),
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
            deck: Deck::default(),
            review: Review::default(),
            map: Map::default(),
            inspector: Inspector::default(),
            board: Board::default(),
            guests: Default::default(),
            asking: None,
            desk: 1,
            layouts: [Layout { tiled: false, split: 60 }; DESKS],
            saved: (String::new(), 0),
            toasts: Toasts::default(),
            sys,
        };
        // Ready for typing.
        d.raise(App::Terminal);
        d.come_back();
        d.refresh();
        d
    }

    /// What it keeps in large blocks, with their bytes, for `mem`.
    pub fn parts(&self) -> [(&'static str, usize); 4] {
        [
            ("picture of the screen", 4 * self.ui.canvas.px.len()),
            ("wallpaper", self.wallpaper.bytes()),
            ("wallpaper behind glass", self.glass.bytes()),
            ("sums of what the screen shows", 8 * self.shown.len()),
        ]
    }

    /// Sample the system. Call a few times per second.
    pub fn refresh(&mut self) {
        let stats = self.sys.stats();
        for m in self.sys.new_messages() {
            self.terminal.message(&m);
            let came = self.toasts.take(&m, stats.uptime_ms);
            self.toasts_changed(came);
            self.touched.push(App::Terminal);
        }
        let went = self.toasts.expire(stats.uptime_ms);
        self.toasts_changed(went);
        let ticks = stats.ticks.saturating_sub(self.measured.0);
        let idle = stats.idle_ticks.saturating_sub(self.measured.1);
        let mut cpu = core::mem::take(&mut self.snapshot.cpu);
        // Over a quarter of a second, however often this runs.
        if ticks >= 25 {
            cpu.remove(0);
            cpu.push((100 * ticks.saturating_sub(idle) / ticks) as u32);
            self.measured = (stats.ticks, stats.idle_ticks);
        }
        self.snapshot = Snapshot { stats: stats.clone(), jobs: self.sys.jobs(), cpu, disk: self.sys.disk_usage(), team: self.sys.team(), agents: core::mem::take(&mut self.snapshot.agents), held: self.sys.held() };
        self.sys.agents(&mut self.snapshot.agents, DECK_TAIL);
        self.deck.refresh(&self.snapshot.agents, stats.uptime_ms, &mut self.sys);
        self.review.refresh(&self.snapshot.held, &mut self.sys);
        self.save(stats.uptime_ms);
        if self.is_open(App::Apps) {
            self.inspector.refresh(&self.sys);
        }
        self.board.rows = self.sys.builds();
        self.follow_guests();
        let version = |t: &Training| (t.job, t.step, t.loss_len);
        let old = version(&self.training);
        self.sys.training(&mut self.training);
        if old != version(&self.training) {
            self.touched.push(App::Lab);
        }
        self.scores = self.sys.scores();

        self.look_at_chat();
        self.follow_model();
        if self.music.feed(&mut self.sys) {
            self.touched.push(App::Music);
        }
        // These show live numbers.
        self.touched.extend([App::Monitor, App::Bench, App::Clock, App::About, App::Deck, App::Review, App::Map, App::Apps, App::Builds]);
        self.status_changed = true;
    }

    /// Show what the model wrote since the last time. Whether its window is open.
    pub fn follow_chat(&mut self) -> bool {
        self.follow_model();
        let open = self.is_open(App::Chat);
        if open {
            self.look_at_chat();
        }
        let deck = self.is_open(App::Deck);
        if deck {
            self.sys.agents(&mut self.snapshot.agents, DECK_TAIL);
            self.touched.push(App::Deck);
        }
        open || deck
    }

    /// Answers that parts of windows asked for.
    fn follow_model(&mut self) {
        if self.editor.poll(&mut self.sys) {
            self.touched.push(App::Editor);
        }
        if self.review.poll(&mut self.sys) {
            self.touched.push(App::Review);
        }
    }

    fn look_at_chat(&mut self) {
        let version = |c: &Chat| (c.job, c.state, c.tokens, c.length());
        let old = version(&self.conversation);
        let ended = self.sys.chat(&mut self.conversation);
        if self.is_open(App::Chat) {
            self.chat.refresh(&self.conversation, ended, &self.sys);
            if self.conversation.state == ChatState::Off || old != version(&self.conversation) {
                self.touched.push(App::Chat);
            }
        }
    }

    fn toasts_changed(&mut self, changed: bool) {
        if changed {
            self.damage.push(widgets::toast_area(self.ui.canvas.w, TOP));
        }
    }

    /// Whether to call `refresh` 10 times per second, for sound or exact times.
    pub fn busy(&self) -> bool {
        self.music.playing || self.clock.running() && self.is_open(App::Clock)
    }

    fn is_open(&self, app: App) -> bool {
        self.windows.iter().any(|w| w.app == app && w.seen(self.desk))
    }

    fn front(&self) -> Option<App> {
        self.windows.iter().rev().find(|w| w.seen(self.desk)).map(|w| w.app)
    }

    /// The windows as they lie on the desktop, and whether the launcher is over them.
    fn scene(&self) -> (Vec<(App, Rect)>, bool) {
        (self.windows.iter().filter(|w| w.seen(self.desk)).map(|w| (w.app, w.rect)).collect(), self.menu.is_some())
    }

    /// Draw again what differs from the scene as it was before: windows that came,
    /// went or moved, the front one then and now, and the launcher.
    fn rearranged(&mut self, before: (Vec<(App, Rect)>, bool)) {
        self.arrange();
        let after = self.scene();
        if after.1 || before.1 {
            self.damage.push(launcher_area(self.ui.canvas.w, self.ui.canvas.h).inset(-LAUNCHER_SHADOW));
        }
        if after == before {
            return;
        }
        self.bars();
        let ((before, _), (after, _)) = (before, after);
        let went = before.iter().filter(|w| !after.contains(w)).chain(before.last());
        let came = after.iter().filter(|w| !before.contains(w)).chain(after.last());
        self.damage.extend(went.chain(came).map(|(_, r)| r.inset(-SHADOW)));
    }

    /// Draw the top bar and the dock again.
    fn bars(&mut self) {
        let (w, h) = (self.ui.canvas.w, self.ui.canvas.h);
        self.damage.extend([Rect::new(0, 0, w, TOP), dock_area(w, h).0.inset(-DOCK_TIPS)]);
    }

    fn window(&mut self, app: App) -> &mut Window {
        self.windows.iter_mut().find(|w| w.app == app).expect("every app has a window")
    }

    /// Open the app's window and bring it to the front.
    fn raise(&mut self, app: App) {
        if let Some(i) = self.windows.iter().position(|w| w.app == app) {
            let mut w = self.windows.remove(i);
            if w.shown == Shown::Closed {
                w.desk = self.desk;
            }
            w.shown = Shown::Open;
            let desk = w.desk;
            self.windows.push(w);
            self.go(desk);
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
        if how == Shown::Closed {
            self.close_guest(app);
        }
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
        let before = self.scene();
        self.touched.push(App::Terminal);
        if let Some(what) = state.open {
            self.show(&what);
        }
        if state.exit {
            self.hide(App::Terminal, Shown::Closed);
        }
        if !state.running {
            // Commands may have changed files or started jobs.
            self.files.reload(&mut self.sys);
            self.touched.push(App::Files);
            self.refresh();
        }
        self.rearranged(before);
    }

    /// Show a file or app that the shell asked for.
    fn show(&mut self, what: &str) {
        if let Some(name) = what.strip_prefix("theme:") {
            return self.set_theme(name);
        }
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
                // What is under the pointer, which need not be in front.
                let (x, y) = self.mouse;
                let Some(app) = self.ui.hits.iter().rev().find(|h| h.rect.contains(x, y)).and_then(|h| h.app) else { return };
                let keys = if n > 0 { Key::Down } else { Key::Up };
                match app {
                    App::Terminal => self.terminal.scroll_by(-3 * n as i32),
                    App::Editor => self.editor.wheel(n as i32),
                    App::Chat => (0..n.unsigned_abs()).for_each(|_| self.chat.key(if n > 0 { Key::PageDown } else { Key::PageUp }, &self.conversation, &mut self.sys)),
                    App::Files => (0..n.unsigned_abs()).for_each(|_| drop(self.files.key(keys, &mut self.sys))),
                    App::Review => (0..n.unsigned_abs()).for_each(|_| self.review.wheel(n as i32)),
                    app => match Self::slot(app) {
                        Some(i) => self.guests[i].wheel(n as i32),
                        None => return,
                    },
                }
                self.touched.push(app);
            }
            Event::Key(Key::Layout) => {
                self.dirty = true;
                self.arabic_keys = !self.arabic_keys;
            }
            Event::Key(Key::Char(c)) if self.arabic_keys && !crate::arabic::key(c).is_empty() => {
                for c in crate::arabic::key(c).chars() {
                    self.key(Key::Char(c));
                }
            }
            Event::Key(k) => self.key(k),
            Event::Mouse { dx, dy, left } => self.mouse_moved(dx as i32, dy as i32, left),
            Event::MouseAt { x, y, left } => {
                let at = |v: u16, size: i32| ((v as i64 * (size - 1) as i64 + 32767) / 65535) as i32;
                let (x, y) = (at(x, self.ui.canvas.w), at(y, self.ui.canvas.h));
                self.mouse_moved(x - self.mouse.0, y - self.mouse.1, left);
            }
        }
    }

    fn key(&mut self, k: Key) {
        let before = self.scene();
        self.touched.extend(self.front());
        self.press(k);
        self.touched.extend(self.front());
        self.rearranged(before);
    }

    fn press(&mut self, k: Key) {
        if self.question_key(k) {
            return;
        }
        let found = matching(&self.query).len().max(1);
        let cols = launcher_columns(self.ui.canvas.w) as usize;
        if let Key::Super(c, shift) = k {
            self.menu = None;
            return self.shortcut(c, shift);
        }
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
                    None if !query.trim().is_empty() => self.order(query.trim()),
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
            (Key::Snap(to), None) if self.layout().tiled => self.focus(to),
            (Key::Shift(to), None) if self.layout().tiled => self.trade(to),
            (Key::Snap(to) | Key::Shift(to), None) => self.snap_to(to),
            (k, None) => self.app_key(k),
        }
    }

    /// Put the front window on a half of the screen, on all of it, or back.
    fn snap_to(&mut self, to: Arrow) {
        let r = self.work();
        let Some(app) = self.front() else { return };
        let win = self.window(app);
        let place = match to {
            Arrow::Left => Rect { w: r.w / 2, ..r },
            Arrow::Right => Rect { x: r.w / 2, w: r.w - r.w / 2, ..r },
            Arrow::Up => r,
            _ => {
                match win.restore.take() {
                    Some(old) => win.rect = old,
                    None => self.hide(app, Shown::Minimized),
                }
                return;
            }
        };
        win.restore = win.restore.or(Some(win.rect));
        win.rect = place;
    }

    fn app_key(&mut self, k: Key) {
        // Only the editor tells arrows with Shift or Ctrl from others.
        let k = match k {
            Key::Held { arrow, .. } if self.front() != Some(App::Editor) => arrow.key(),
            k => k,
        };
        match self.front() {
            Some(App::Terminal) => self.terminal.key(k, &mut self.clip, &mut self.sys),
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
                self.editor.key(k, &mut self.clip, &mut self.sys);
                if k == Key::Save {
                    self.files.reload(&mut self.sys);
                }
            }
            Some(App::Calculator) => self.calculator.key(k),
            Some(App::Deck) => {
                self.deck.key(k, &self.snapshot.agents, &mut self.sys);
                self.sys.agents(&mut self.snapshot.agents, DECK_TAIL);
            }
            Some(App::Review) => {
                let line = self.review.key(k, &mut self.sys);
                self.start(line);
                self.files.reload(&mut self.sys);
            }
            Some(App::Map) => {
                let line = self.map.key(k, &self.snapshot.team);
                self.start(line);
            }
            Some(App::Apps) => {
                let line = self.inspector.key(k);
                self.start(line);
            }
            Some(App::Builds) => {
                let ask = self.board.key(k);
                self.follow(ask);
            }
            Some(app) => match Self::slot(app) {
                Some(i) => self.guests[i].key(k, &mut self.sys),
                None if app == App::Music => self.music.key(k, &mut self.sys),
                None => {}
            },
            None => {}
        }
    }

    /// Run a command where its output can be read.
    fn start(&mut self, line: Option<String>) {
        if let Some(line) = line {
            self.open(App::Terminal);
            self.terminal.run(&line, &mut self.sys);
        }
    }

    fn follow(&mut self, ask: Option<Ask>) {
        match ask {
            Some(Ask::Run(line)) => self.start(Some(line)),
            Some(Ask::See(file, line)) => {
                self.edit(Some(file));
                self.editor.show_line(line);
            }
            None => {}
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
            // Letting go, and the place it would snap to, change more than the window.
            self.dirty |= !left || self.snap().is_some() || self.snapping;
            self.snapping = self.snap().is_some();
            let old = self.window(app).rect;
            self.damage.push(old.inset(-SHADOW));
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
                let new = win.rect;
                self.damage.push(new.inset(-SHADOW));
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
            let new = win.rect;
            self.damage.push(new.inset(-SHADOW));
            self.drag = Some(Drag { app, resize, dx, dy });
            return;
        }

        if let Some(app) = self.selecting {
            // Another window can have come to the front meanwhile.
            if !left || self.front() != Some(app) {
                self.selecting = None;
            }
            if (dx, dy) != (0, 0) {
                if app == App::Terminal { self.terminal.point(self.mouse) } else { self.editor.point(self.mouse) }
                self.touched.push(app);
            }
            if let (App::Terminal, false, Some(text)) = (app, left, self.terminal.marked()) {
                self.clip = text;
            }
        }
        if pressed && (self.dirty || !self.damage.is_empty() || !self.touched.is_empty()) {
            // Windows changed since the last frame. Find out where things are now.
            self.dirty = true;
            self.draw(self.ui.canvas.bounds());
        }
        let hit = self.ui.hits.iter().rev().find(|t| t.rect.contains(mx, my)).map(|t| (t.app, t.action));
        if pressed {
            if let Some((app, action)) = hit {
                self.click(app, action);
            }
        }
        if hit != self.ui.hover {
            for (app, action) in [hit, self.ui.hover].into_iter().flatten() {
                match (app, action) {
                    (Some(app), _) => {
                        let r = self.window(app).rect;
                        self.damage.push(r);
                    }
                    (None, Action::Focus) => {}
                    (None, Action::Answer(_)) => self.damage.push(guests::question_area(w, h)),
                    (None, Action::Dismiss(_)) => self.damage.push(widgets::toast_area(w, TOP)),
                    (None, _) => {
                        self.bars();
                        if self.menu.is_some() {
                            self.damage.push(launcher_area(w, h));
                        }
                    }
                }
            }
            self.ui.hover = hit;
        }
    }

    fn click(&mut self, app: Option<App>, action: Action) {
        let before = self.scene();
        self.dirty |= matches!(action, Action::Keyboard | Action::Language | Action::Dismiss(_));
        // The app itself, and those that others act on.
        self.touched.extend(self.front().into_iter().chain(app).chain([App::Terminal, App::Files]));
        self.act(app, action);
        self.touched.extend(self.front());
        self.rearranged(before);
    }

    fn act(&mut self, app: Option<App>, action: Action) {
        let menu = self.menu.take();
        if let Some(app) = app {
            if app == App::Files {
                self.files.reload(&mut self.sys);
            }
            self.raise(app);
            let (mx, my) = self.mouse;
            let screen = self.work();
            let tiled = self.layout().tiled;
            let win = self.window(app);
            match action {
                // Shared places come from the arrangement.
                Action::Move | Action::Resize if tiled => {}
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
            Action::Answer(i) => self.answer(i),
            Action::Theme => self.set_theme(themes::next()),
            Action::Desk(n) => self.go(n),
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
                    self.selecting = (action == Action::Text).then_some(App::Editor);
                    self.files.reload(&mut self.sys);
                }
                Some(App::Terminal) if action == Action::Text => {
                    self.terminal.press(self.mouse);
                    self.selecting = Some(App::Terminal);
                }
                Some(App::Music) => self.music.click(action, self.mouse, &mut self.sys),
                Some(App::Calculator) => self.calculator.click(action),
                Some(App::Deck) => {
                    self.deck.click(action, &self.snapshot.agents, &mut self.sys);
                    self.sys.agents(&mut self.snapshot.agents, DECK_TAIL);
                }
                Some(App::Review) => {
                    let line = self.review.click(action, &mut self.sys);
                    self.start(line);
                    self.files.reload(&mut self.sys);
                }
                Some(App::Map) => self.map.click(action, &self.snapshot.team),
                Some(App::Apps) => {
                    let line = self.inspector.click(action);
                    self.start(line);
                }
                Some(App::Builds) => {
                    let ask = self.board.click(action);
                    self.follow(ask);
                }
                Some(App::Clock) => {
                    self.refresh();
                    self.clock.click(action, &self.snapshot.stats);
                }
                Some(app) => {
                    if let Some(i) = Self::slot(app) {
                        self.guests[i].click(action, &mut self.sys);
                    }
                }
                None => {}
            },
        }
    }

    /// Bring the screen up to date. Calls `put(x, y, pixels)` for each changed
    /// piece of a row.
    pub fn frame(&mut self, mut put: impl FnMut(usize, usize, &[Color])) {
        self.pump();
        let full = core::mem::take(&mut self.dirty);
        let status = core::mem::take(&mut self.status_changed);
        let areas = self.changed(full, status);
        #[cfg(test)]
        self.last.clone_from(&areas);
        for &area in &areas {
            self.draw(area);
        }
        if areas.is_empty() && self.mouse == self.drawn_cursor {
            return;
        }
        // The pointer is drawn over the finished scene, then taken off again.
        let under = draw_cursor(&mut self.ui.canvas, self.mouse);
        let w = self.ui.canvas.w as usize;
        let pointer = |(x, y)| Rect::new(x, y, 12, CURSOR.len() as i32).intersect(self.ui.canvas.bounds());
        for a in areas.into_iter().chain([pointer(self.drawn_cursor), pointer(self.mouse)]) {
            for y in a.y as usize..a.bottom() as usize {
                let row = &self.ui.canvas.px[y * w..][..w];
                let shown = &mut self.shown[y * w.div_ceil(PIECE)..][..w.div_ceil(PIECE)];
                let pieces = a.x as usize / PIECE..(a.right() as usize).div_ceil(PIECE);
                for (i, piece) in row.chunks(PIECE).enumerate().take(pieces.end).skip(pieces.start) {
                    let sum = sum(piece);
                    if shown[i] != sum {
                        shown[i] = sum;
                        put(i * PIECE, y, piece);
                    }
                }
            }
        }
        for (i, color) in under {
            self.ui.canvas.px[i] = color;
        }
        self.drawn_cursor = self.mouse;
    }

    /// The parts of the screen to draw again. None of them overlap.
    fn changed(&mut self, full: bool, status: bool) -> Vec<Rect> {
        let mut parts = core::mem::take(&mut self.damage);
        let mut touched = core::mem::take(&mut self.touched);
        let all = self.ui.canvas.bounds();
        if full {
            return vec![all];
        }
        if status {
            parts.extend(live_areas(&self.ui.canvas));
        }
        let front = self.front();
        touched.sort_unstable_by_key(|a| *a as u8);
        touched.dedup();
        for w in self.windows.iter().filter(|w| w.seen(self.desk) && touched.contains(&w.app)) {
            parts.push(match w.app {
                App::Terminal => self.terminal.changed(body(w.rect), front == Some(w.app)),
                _ => w.rect,
            });
        }
        let mut areas: Vec<Rect> = Vec::new();
        for mut part in parts {
            part = part.intersect(all);
            // Joined, they may meet another one.
            while let Some(i) = areas.iter().position(|a| !a.intersect(part).is_empty()) {
                part = part.around(areas.swap_remove(i));
            }
            if !part.is_empty() {
                areas.push(part);
            }
        }
        areas
    }

    /// For each open window, back to front, the part of `area` in which it can be
    /// seen, and what is left for the wallpaper. Glass shows the wallpaper and not the
    /// window behind it, so windows cover each other.
    fn visible(&self, area: Rect) -> (Vec<Rect>, Vec<Rect>) {
        let mut left = vec![area];
        let mut seen = Vec::new();
        for w in self.windows.iter().rev().filter(|w| w.seen(self.desk)) {
            let reach = w.rect.inset(-SHADOW);
            seen.push(left.iter().fold(Rect::default(), |all, r| all.around(r.intersect(reach))));
            // All but the round corners.
            let d = if w.restore.is_some() { 0 } else { RADIUS };
            for solid in [Rect::new(w.rect.x, w.rect.y + d, w.rect.w, w.rect.h - 2 * d), Rect::new(w.rect.x + d, w.rect.y, w.rect.w - 2 * d, w.rect.h)] {
                left = left.iter().flat_map(|r| r.without(solid)).filter(|r| !r.is_empty()).collect();
            }
        }
        seen.reverse();
        (seen, left)
    }

    /// Draw the part of the scene inside `area`.
    fn draw(&mut self, area: Rect) {
        let (seen, left) = self.visible(area);
        let front = self.front();
        let tiled = self.layout().tiled;
        let desks = (self.desk, self.used_desks());
        let snap = if self.drag.as_ref().is_some_and(|d| !d.resize) { self.snap() } else { None };
        let ui = &mut self.ui;
        // Of windows that are not drawn now, keep the list from before.
        let mut old_hits = core::mem::take(&mut ui.hits);
        for r in left {
            self.wallpaper.copy(&mut ui.canvas, r);
        }
        ui.canvas.clip = area;
        ui.bounds = ui.canvas.bounds();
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

        for (win, seen) in self.windows.iter().filter(|w| w.seen(self.desk)).zip(seen) {
            if seen.is_empty() {
                ui.hits.extend(old_hits.extract_if(.., |h| h.app == Some(win.app)));
                continue;
            }
            if let (Some(place), true) = (snap, front == Some(win.app)) {
                ui.canvas.clip = area;
                ui.canvas.round_tint(place.inset(6), 14, theme().cyan, 40);
                ui.canvas.outline(place.inset(6), 14, theme().cyan, 160);
            }
            ui.canvas.clip = seen;
            ui.app = Some(win.app);
            let focused = front == Some(win.app);
            let guest = Self::slot(win.app);
            let title = guest.map_or(win.app.title(), |i| self.guests[i].title.as_str());
            let body = window_frame(ui, win, title, focused, &self.glass);
            ui.canvas.clip = seen.intersect(body);
            ui.bounds = ui.canvas.bounds().intersect(body);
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
                App::Deck => self.deck.draw(ui, body, focused, &self.snapshot, if self.conversation.state == ChatState::Off { "" } else { self.conversation.model() }),
                App::Review => self.review.draw(ui, body),
                App::Map => self.map.draw(ui, body, focused, &self.snapshot.team),
                App::Apps => self.inspector.draw(ui, body, focused),
                App::Builds => self.board.draw(ui, body, focused),
                App::Guest1 | App::Guest2 | App::Guest3 | App::Guest4 => {
                    if let Some(i) = guest {
                        self.guests[i].draw(ui, body, focused);
                    }
                }
                App::About => apps::about(ui, body, &self.snapshot, &self.cpu_name, self.sys.disk_usage()),
            }
            ui.canvas.clip = seen;
            ui.bounds = ui.canvas.bounds();
            if win.restore.is_none() && !tiled {
                let r = win.rect;
                ui.hit(Rect::new(r.right() - 16, r.bottom() - 16, 20, 20), Action::Resize);
                for i in 1..4 {
                    for k in 0..i * 3 {
                        ui.canvas.set(r.right() - 4 - k, r.bottom() - 4 - i * 3 + k, theme().dim, 110);
                    }
                }
            }
        }
        ui.app = None;
        ui.canvas.clip = area;
        top_bar(ui, front, self.menu.is_some(), desks, &self.snapshot, self.arabic_keys, &self.glass);
        let visible: Vec<App> = self.windows.iter().filter(|w| w.seen(self.desk)).map(|w| w.app).collect();
        if !tiled {
            dock(ui, front, &self.opened, &visible, self.menu.is_some(), &self.glass);
        }
        widgets::draw_toasts(ui, &self.toasts, TOP, &self.glass);
        if let Some(chosen) = self.menu {
            launcher(ui, chosen, &self.query, &self.glass);
        }
        self.draw_question();
    }

    #[cfg(test)]
    fn find(&self, action: Action) -> Rect {
        self.ui.hits.iter().rev().find(|h| h.action == action).expect("not on screen").rect
    }
}

/// Different for different pixels, but for one time in billions of billions.
fn sum(px: &[Color]) -> u64 {
    let (mut a, mut b) = (1u64, 2u64);
    for four in px.chunks(4) {
        let at = |i: usize| four.get(i).map_or(0, |p| *p as u64);
        a = (a.rotate_left(23) ^ (at(0) << 32 | at(1))).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        b = (b.rotate_left(29) ^ (at(2) << 32 | at(3))).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
    }
    // Never zero, which stands for nothing shown yet.
    (a ^ b.rotate_left(32)) | 1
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

/// Size of an app in the launcher.
const LAUNCHER_CELL: (i32, i32) = (120, 100);
const LAUNCHER_SHADOW: i32 = 40;

fn launcher_area(w: i32, h: i32) -> Rect {
    let cols = launcher_columns(w);
    let rows = (APPS.len() as i32 + cols - 1) / cols;
    let (pw, ph) = (cols * LAUNCHER_CELL.0 + 40, 74 + rows * LAUNCHER_CELL.1 + 64);
    Rect::new((w - pw) / 2, TOP + ((h - TOP - DOCK - ph) / 3).max(6), pw, ph)
}

/// Where the dock is, how large its pictures are, and how far apart.
fn dock_area(w: i32, h: i32) -> (Rect, i32, i32) {
    let (size, step) = if w >= 1140 && h >= 600 { (56, 64) } else { (24, 34) };
    let (width, height) = (16 + step + 17 + APPS.len() as i32 * step, size + 18);
    (Rect::new((w - width) / 2, h - 8 - height, width, height), size, step)
}

/// Room for the names over the dock, and for its shadow.
const DOCK_TIPS: i32 = 36;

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

pub(crate) fn bytes(b: u64) -> String {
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
        c.set(x, y, theme().cyan, strength * k / 256);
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
    c.text(r.x + 6, r.y, "S Y S T E M    C O R E", DARK.cyan, Font::Small);
    c.tint(Rect::new(r.x + 6, r.y + 20, r.w - 12, 1), DARK.cyan, 70);
    c.ring(cx, cy, 0, radius + 4, 0, 3600, (paint::CORE, paint::CORE), 150);
    // Brackets on the diagonals, and a dashed track for the light that turns back.
    for k in 0..4 {
        let middle = 450 + k * 900;
        c.ring(cx, cy, radius + 10, radius + 12, middle - 160, middle + 160, (DARK.cyan, DARK.cyan), 170);
    }
    for k in 0..72 {
        c.ring(cx, cy, radius + 5, radius + 6, k * 50, k * 50 + 25, (DARK.cyan, DARK.cyan), 60);
    }
    for k in 0..60 {
        let a = k as f32 * core::f32::consts::TAU / 60.0;
        let (sin, cos) = (libm::sinf(a), libm::cosf(a));
        let major = k % 5 == 0;
        let (from, to) = if major { (radius - 12, radius) } else { (radius - 7, radius - 2) };
        let at = |d: i32| (cx * 16 + 8 + (sin * (d * 16) as f32) as i32, cy * 16 + 8 - (cos * (d * 16) as f32) as i32);
        c.line(at(from), at(to), if major { 28 } else { 18 }, if major { DARK.cyan } else { paint::CORE_MARK });
    }
    for (inner, outer) in [(radius - 38, radius - 24), (radius - 50, radius - 42), (radius - 60, radius - 54)] {
        c.ring(cx, cy, inner, outer, 0, 3600, (paint::WHITE, paint::WHITE), 18);
    }
    c.ring(cx, cy, 0, 78, 0, 3600, (paint::CORE_HOLE, paint::CORE_HOLE), 235);
    // The reactor: ten coils round a middle that glows.
    for k in 0..10 {
        let (from, to) = (k * 360 + 40, k * 360 + 320);
        c.ring(cx, cy, 64, 75, from, to, (paint::CORE_CELL, paint::CORE_CELL), 256);
        c.ring(cx, cy, 64, 66, from, to, (DARK.cyan, DARK.cyan), 150);
        c.ring(cx, cy, 74, 75, from, to, (DARK.cyan, DARK.cyan), 60);
    }
    for (outer, strength) in [(62, 14), (46, 18), (30, 24)] {
        c.ring(cx, cy, 0, outer, 0, 3600, (DARK.cyan, DARK.cyan), strength);
    }
    c.ring(cx, cy, 77, 79, 0, 3600, (DARK.cyan, DARK.cyan), 110);
    c.picture(cx - 32, cy - 46, MID_LOGO, 256);
    c.text_center(cx, cy + 48, "CPU", DARK.dim, Font::Small);
    let y0 = cy + radius + 20;
    for (i, (color, label)) in [(DARK.accent, "Processor"), (DARK.cyan, "AI memory"), (DARK.violet, "Disk")].into_iter().enumerate() {
        let y = y0 + i as i32 * 24;
        c.disc((r.x + 14) * 16, (y + 9) * 16, 4 * 16, color);
        c.text(r.x + 26, y, label, DARK.text, Font::Regular);
    }
    let chart = Rect::new(r.x + 6, y0 + 78, r.w - 12, 46);
    c.round_tint(chart, 8, paint::CORE, 150);
    c.outline(chart, 8, DARK.cyan, 50);
}

/// The live parts of the system core: gauges for the processor, the AI memory and
/// the disk, a light going round, and the numbers.
fn hud(ui: &mut Ui, r: Rect, s: &Snapshot, cpu_name: &str) {
    let c = &mut ui.canvas;
    let radius = CORE;
    let (cx, cy) = core_center(r);
    let up = s.stats.uptime_ms / 1000;
    let uptime = format!("up {}:{:02}:{:02}", up / 3600, up / 60 % 60, up % 60);
    c.text(r.right() - 6 - Font::Small.width(&uptime), r.y, &uptime, DARK.dim, Font::Small);
    // A light going round shows that the system is alive.
    let turn = (s.stats.uptime_ms / 8 % 3600) as i32;
    c.ring(cx, cy, radius - 19, radius - 16, turn, turn + 500, (paint::CORE_FADE, DARK.cyan), 256);
    let back = 3600 - (s.stats.uptime_ms / 14 % 3600) as i32;
    c.ring(cx, cy, radius + 4, radius + 7, back, back + 300, (paint::HOT, paint::CORE_EMBER), 230);

    let cpu = *s.cpu.last().unwrap_or(&0) as i32;
    let pool = percent(s.stats.pool_used as u64, s.stats.pool_size as u64);
    let disk = s.disk.map_or(0, |(used, all)| percent(used, all));
    for (inner, outer, part, colors) in [
        (radius - 38, radius - 24, cpu, (DARK.accent, paint::HOT)),
        (radius - 50, radius - 42, pool, (paint::BLUE, DARK.cyan)),
        (radius - 60, radius - 54, disk, (paint::INDIGO, DARK.violet)),
    ] {
        if part > 0 {
            c.ring(cx, cy, inner, outer, 0, part * 36, colors, 256);
        }
    }
    c.text_center(cx, cy + 20, &format!("{cpu}%"), DARK.text, Font::Large);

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
        c.text(r.right() - 6 - Font::Bold.width(value), y, value, DARK.text, Font::Bold);
    }
    let chart = Rect::new(r.x + 6, y0 + 78, r.w - 12, 46);
    c.chart(chart.inset(4), &s.cpu, 100, DARK.accent);
    let running = s.jobs.iter().filter(|j| j.state == "running").count();
    let foot = format!("{running} {} running \u{b7} {cpu_name}", if running == 1 { "job" } else { "jobs" });
    let foot = Font::Small.fit(&foot, r.w - 12);
    c.text(r.x + 6, chart.bottom() + 8, &foot, DARK.dim, Font::Small);
}

/// The content of a window.
fn body(r: Rect) -> Rect {
    Rect::new(r.x + 1, r.y + TITLE, r.w - 2, r.h - TITLE - 1)
}

/// Draw a window's frame of glass and its title bar. Returns the area for its content.
fn window_frame(ui: &mut Ui, win: &Window, name: &str, focused: bool, glass: &Backdrop) -> Rect {
    let r = win.rect;
    let full = win.restore.is_some();
    let radius = if full { 0 } else { RADIUS };
    if !full {
        ui.canvas.shadow(r, SHADOW, if focused { 170 } else { 100 });
        if focused {
            ui.canvas.halo(r, 12, 50, theme().cyan);
        }
    }
    ui.canvas.glass(r, radius, glass, theme().panel, if focused { 228 } else { 238 });
    ui.hit(r, Action::Focus);

    let title = Rect::new(r.x, r.y, r.w, TITLE);
    ui.canvas.clipped(title, |c| c.glass(r, radius, glass, theme().title, if focused { 190 } else { 225 }));
    if focused {
        edge_light(&mut ui.canvas, r.x + radius, r.right() - radius, r.y + TITLE - 1, 150);
    } else {
        ui.canvas.tint(Rect::new(r.x, r.y + TITLE - 1, r.w, 1), theme().ink, 16);
    }
    let (edge, strength) = if focused { (theme().cyan, 120) } else { (theme().ink, 34) };
    ui.canvas.outline(r, radius, edge, strength);
    if focused && !full {
        corners(&mut ui.canvas, r, theme().accent);
    }
    ui.hit(title, Action::Move);
    ui.canvas.picture(r.x + 11, r.y + 5, icon(win.app.icon(), false), if focused { 256 } else { 140 });
    let color = if focused { theme().text } else { theme().dim };
    let name = Font::Bold.fit(name, (r.w - 160).max(10));
    ui.canvas.text(r.x + 44, r.y + 10, &name, color, Font::Bold);

    for (i, action) in [Action::Minimize, Action::Maximize, Action::Close].into_iter().enumerate() {
        let b = Rect::new(r.right() - 8 - (3 - i as i32) * 34, r.y + 5, 30, 24);
        let hover = ui.hovers(action);
        let close = action == Action::Close;
        if hover && close {
            ui.canvas.round(b, 7, theme().red);
        } else if hover {
            ui.canvas.round_tint(b, 7, theme().ink, 34);
        }
        let ink = match (hover && close, focused) {
            (true, _) => theme().on_red,
            (false, true) => theme().text,
            (false, false) => theme().faint,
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
    body(r)
}

/// The bar at the top, floating over the wallpaper: the launcher button and the
/// app in front on the left, the date and time in the middle, and the load on
/// the right.
fn top_bar(ui: &mut Ui, front: Option<App>, menu: bool, desks: (u8, u16), s: &Snapshot, arabic_keys: bool, glass: &Backdrop) {
    let w = ui.canvas.w;
    let bar = Rect::new(8, 5, w - 16, TOP - 10);
    let y = bar.y;
    ui.canvas.shadow(bar, 14, 90);
    ui.canvas.glass(bar, 15, glass, theme().bar, 150);
    ui.canvas.outline(bar, 15, theme().ink, 30);
    ui.canvas.tint(Rect::new(bar.x + 16, y, bar.w - 32, 1), theme().ink, 36);
    edge_light(&mut ui.canvas, bar.x + 16, bar.right() - 16, bar.bottom() - 1, 170);
    ui.hit(Rect::new(0, 0, w, TOP), Action::Focus);

    let start = Rect::new(bar.x + 3, y + 1, 104, bar.h - 2);
    if menu || ui.hovers(Action::Menu) {
        ui.canvas.round_tint(start, 13, theme().ink, 34);
    }
    ui.canvas.picture(start.x + 4, y + 1, LOGO, 256);
    ui.canvas.text(start.x + 36, y + 7, "IronMind", theme().text, Font::Bold);
    ui.hit(start, Action::Menu);
    let mut left = start.right() + 8;
    // The workspaces in use.
    for n in (1..=DESKS as u8).filter(|n| desks.1 >> n & 1 == 1 && w >= 700 && desks.1.count_ones() > 1) {
        let cell = Rect::new(left, y + 5, 20, 20);
        let here = n == desks.0;
        if here || ui.hovers(Action::Desk(n)) {
            ui.canvas.round_tint(cell, 6, if here { theme().accent } else { theme().ink }, if here { 90 } else { 34 });
        }
        ui.canvas.text_center(cell.x + 10, cell.y + 2, &format!("{n}"), if here { theme().text } else { theme().dim }, Font::Bold);
        ui.hit(cell, Action::Desk(n));
        left = cell.right() + 2;
    }
    if let Some(app) = front {
        ui.canvas.fill(Rect::new(left, y + 9, 1, 12), theme().line);
        left = ui.canvas.text(left + 10, y + 7, app.title(), theme().dim, Font::Regular);
    }

    let mut right = bar.right() - 6;
    // The keyboard: click, or Alt+Shift, to switch.
    let label = if arabic_keys { "\u{639}" } else { "EN" };
    let pill = Rect::new(right - 34, y + 5, 34, 20);
    ui.canvas.round_tint(pill, 10, if arabic_keys { theme().accent } else { theme().ink }, if ui.hovers(Action::Keyboard) { 70 } else { 34 });
    ui.canvas.text_center(pill.x + pill.w / 2, pill.y + 2, label, theme().text, Font::Bold);
    ui.hit(pill, Action::Keyboard);
    right = pill.x - 14;
    if w >= 700 {
        let running = s.jobs.iter().filter(|j| j.state == "running").count();
        let machines = s.team.len();
        // What is there, with a light: jobs of this machine, and machines of the team.
        for (n, one, many, color, action) in [
            (s.held.iter().map(|h| h.changes).sum(), "held", "held", theme().hold, Action::Open(App::Review)),
            (s.agents.iter().filter(|a| a.state.active()).count(), "at work", "at work", theme().cyan, Action::Open(App::Deck)),
            (running, "job", "jobs", theme().cyan, Action::Open(App::Monitor)),
            (machines, "agent", "agents", theme().teal, Action::Open(App::Map)),
        ] {
            if n == 0 {
                continue;
            }
            let label = format!("{n} {}", crate::arabic::tr(if n == 1 { one } else { many }));
            let pill = Rect::new(right - Font::Small.width(&label) - 22, y + 6, Font::Small.width(&label) + 22, 18);
            ui.canvas.round_tint(pill, 9, color, if ui.hovers(action) { 70 } else { 36 });
            ui.canvas.outline(pill, 9, color, 120);
            ui.canvas.disc((pill.x + 9) * 16, (pill.y + 9) * 16, 3 * 16, color);
            ui.canvas.text(pill.x + 16, pill.y + 2, &label, theme().text, Font::Small);
            ui.hit(pill, action);
            right = pill.x - 8;
        }
        right -= 6;
        let pool = percent(s.stats.pool_used as u64, s.stats.pool_size as u64);
        for text in [format!("MEM {pool}%"), format!("CPU {}%", s.cpu.last().unwrap_or(&0))] {
            let x = right - Font::Small.width(&text);
            ui.canvas.text(x, y + 8, &text, theme().text, Font::Small);
            right = x - 12;
        }
        let spark = Rect::new(right - 48, y + 8, 48, 14);
        ui.canvas.chart(spark, &s.cpu[s.cpu.len().saturating_sub(24)..], 100, theme().accent);
        right = spark.x - 14;
    }

    let (day, time) = widgets::day_and_time(s.stats.time);
    let width = Font::Small.width(&day) + 10 + Font::Bold.width(&time);
    let mut x = (w - width) / 2;
    if x + width > right {
        x = right - width;
    }
    if x > left + 10 {
        let end = ui.canvas.text(x, y + 8, &day, theme().dim, Font::Small);
        ui.canvas.text(end + 10, y + 7, &time, theme().text, Font::Bold);
    }
}

/// The dock: the launcher and every app, with a light under those that are open.
fn dock(ui: &mut Ui, front: Option<App>, opened: &[App], visible: &[App], menu: bool, glass: &Backdrop) {
    let (r, size, step) = dock_area(ui.canvas.w, ui.canvas.h);
    let big = size == 56;
    ui.canvas.shadow(r, 22, 120);
    ui.canvas.glass(r, 20, glass, theme().bar, 150);
    ui.canvas.outline(r, 20, theme().ink, 34);
    edge_light(&mut ui.canvas, r.x + 20, r.right() - 20, r.y, 200);
    ui.hit(r, Action::Focus);

    let tile = Rect::new(r.x + 8 + (step - size) / 2, r.y + 7, size, size);
    let hover = menu || ui.hovers(Action::Menu);
    ui.canvas.round(tile, size / 4, theme().well);
    ui.canvas.round_tint(tile, size / 4, theme().accent, if hover { 60 } else { 24 });
    ui.canvas.outline(tile, size / 4, theme().accent, if hover { 230 } else { 130 });
    let logo = if big { DOCK_LOGO } else { LOGO };
    ui.canvas.picture(tile.x + (size - logo.size) / 2, tile.y + (size - logo.size) / 2, logo, 256);
    ui.hit(Rect::new(r.x + 8, r.y, step, r.h), Action::Menu);
    let line = r.x + 8 + step + 8;
    ui.canvas.tint(Rect::new(line, r.y + 14, 1, r.h - 28), theme().ink, 40);

    let mut tip = None;
    for (i, app) in APPS.into_iter().enumerate() {
        let cell = Rect::new(line + 9 + i as i32 * step, r.y, step, r.h);
        let action = if opened.contains(&app) { Action::Taskbar(app) } else { Action::Open(app) };
        let hover = ui.hovers(action);
        let x = cell.x + (step - size) / 2;
        ui.canvas.picture(x, r.y + 7 - if hover { 4 } else { 0 }, icon(app.icon(), big), 256);
        let (mid, y) = (cell.x + step / 2, r.bottom() - 5);
        if front == Some(app) {
            ui.canvas.tint(Rect::new(mid - 12, y - 1, 24, 5), theme().accent, 50);
            ui.canvas.round(Rect::new(mid - 8, y, 16, 3), 1, theme().accent);
        } else if opened.contains(&app) {
            let color = if visible.contains(&app) { theme().cyan } else { theme().dim };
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
        ui.canvas.round(b, 8, theme().title);
        ui.canvas.outline(b, 8, theme().cyan, 110);
        ui.canvas.text_center(x, b.y + 5, label, theme().text, Font::Small);
    }
}

/// The launcher: type to find an app, or a command to run in the terminal.
fn launcher(ui: &mut Ui, chosen: usize, query: &str, glass: &Backdrop) {
    let cols = launcher_columns(ui.canvas.w);
    let cell = LAUNCHER_CELL;
    let r = launcher_area(ui.canvas.w, ui.canvas.h);
    let pw = r.w;
    ui.canvas.shadow(r, LAUNCHER_SHADOW, 210);
    ui.canvas.glass(r, 18, glass, theme().bar, 205);
    ui.canvas.outline(r, 18, theme().cyan, 90);
    corners(&mut ui.canvas, r, theme().accent);
    ui.hit(r, Action::Focus);

    let field = Rect::new(r.x + 20, r.y + 20, pw - 40, 38);
    ui.canvas.round(field, 10, theme().well);
    ui.canvas.outline(field, 10, theme().accent, 170);
    let (gx, gy) = (field.x + 19, field.y + 17);
    ui.canvas.ring(gx, gy, 5, 7, 0, 3600, (theme().dim, theme().dim), 256);
    ui.canvas.line((gx * 16 + 90, gy * 16 + 90), (gx * 16 + 150, gy * 16 + 150), 30, theme().dim);
    let tx = field.x + 38;
    let caret = if query.is_empty() {
        let hint = Font::Regular.fit(crate::arabic::tr("Search apps, or type a command to run"), field.w - 90);
        ui.canvas.text(tx + 4, field.y + 11, &hint, theme().dim, Font::Regular);
        tx
    } else {
        let shown = Font::Regular.fit(query, field.w - 90);
        ui.canvas.text(tx, field.y + 11, &shown, theme().text, Font::Regular) + 1
    };
    ui.canvas.fill(Rect::new(caret, field.y + 10, 2, 18), theme().accent);
    ui.canvas.text(field.right() - 12 - Font::Small.width("esc"), field.y + 12, "esc", theme().dim, Font::Small);

    let list = matching(query);
    let top = field.bottom() + 16;
    if list.is_empty() {
        let mid = r.x + pw / 2;
        ui.canvas.picture(mid - 28, top + 20, icon(App::Terminal as usize, true), 256);
        let line = Font::Regular.fit(&format!("Enter runs \u{201c}{}\u{201d} in the terminal", query.trim()), pw - 60);
        ui.canvas.text_center(mid, top + 90, &line, theme().text, Font::Regular);
    }
    for (k, app) in list.iter().enumerate() {
        let (col, row) = (k as i32 % cols, k as i32 / cols);
        let b = Rect::new(r.x + 20 + col * cell.0, top + row * cell.1, cell.0, cell.1).inset(4);
        let on = k == chosen.min(list.len() - 1) || ui.hovers(Action::Open(*app));
        if on {
            ui.canvas.round_tint(b, 12, theme().cyan, 30);
            ui.canvas.outline(b, 12, theme().cyan, 140);
        }
        ui.canvas.picture(b.x + (b.w - 56) / 2, b.y + 8, icon(app.icon(), true), 256);
        ui.canvas.text_center(b.x + b.w / 2, b.y + 70, app.title(), if on { theme().text } else { theme().dim }, Font::Small);
        ui.hit(b, Action::Open(*app));
    }

    let y = r.bottom() - 50;
    ui.canvas.tint(Rect::new(r.x + 20, y - 8, pw - 40, 1), theme().ink, 26);
    let end = ui.canvas.text(r.x + 22, y + 10, VERSION, theme().text, Font::Bold);
    if pw >= 600 {
        ui.canvas.text(end + 8, y + 12, crate::arabic::tr("\u{b7} its own kernel, in Rust"), theme().dim, Font::Small);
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
                c.px[i] = if b == b'X' { paint::CURSOR_EDGE } else { paint::CURSOR };
            }
        }
    }
    under
}

#[cfg(test)]
pub mod tests {
    use super::*;

    #[derive(Default)]
    pub struct Fake {
        ran: Vec<String>,
        pub files: alloc::collections::BTreeMap<String, Option<Vec<u8>>>,
        chat: Option<Box<Chat>>,
        played: usize,
        now: core::cell::Cell<u64>,
        out: Vec<u8>,
        news: bool,
        open: Option<String>,
        guests: Vec<(u32, u64, Vec<u8>)>,
        events: Vec<(u32, ::panel::Event)>,
        questions: Vec<crate::Question>,
        answers: Vec<(u32, crate::Allow)>,
        /// How many changes are held.
        pub held: usize,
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
                id: 7, name: "spin", state: "running", priority: "low", budget: 1 << 24, peak: 0, cpu_ms: 10, active: true, said: String::new(),
            };
            vec![job]
        }
        fn stats(&self) -> Stats {
            self.now.set(self.now.get() + 1);
            let n = self.now.get();
            Stats { ticks: n * 30, idle_ticks: n * 7, time: n * 61, uptime_ms: n * 300, ..Stats::default() }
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
        fn guests(&self) -> Vec<(u32, u64)> {
            self.guests.iter().map(|g| (g.0, g.1)).collect()
        }
        fn guest_list(&self, job: u32) -> Vec<u8> {
            self.guests.iter().find(|g| g.0 == job).unwrap().2.clone()
        }
        fn guest_event(&mut self, job: u32, event: Vec<u8>) {
            self.events.push((job, ::panel::Event::decode(&event).unwrap()));
        }
        fn questions(&self) -> Vec<crate::Question> {
            self.questions.clone()
        }
        fn answer(&mut self, id: u32, answer: crate::Allow) -> Result<(), String> {
            self.questions.retain(|q| q.id != id);
            self.answers.push((id, answer));
            Ok(())
        }
        fn disk_usage(&self) -> Option<(u64, u64)> {
            Some((0, 1 << 20))
        }
        fn changes(&self, _: u32) -> Result<Vec<crate::ChangeRow>, String> {
            Ok((0..self.held).map(|i| crate::ChangeRow { path: format!("tmp/{i}"), before: None, after: Some(0), dir: false }).collect())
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
        fn rename(&mut self, from: &str, to: &str) -> Result<(), String> {
            if self.files.contains_key(to) {
                return Err("exists".into());
            }
            let data = self.files.remove(from).ok_or("no such file")?;
            self.files.insert(to.into(), data);
            Ok(())
        }
        fn names(&self, _: &str) -> Vec<String> {
            self.files.iter().filter(|f| f.1.is_some()).map(|f| f.0.clone()).collect()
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
    fn apps_get_windows_keys_and_answers_only_through_the_desktop() {
        use ::panel::{encode, Event as E, Item};
        let mut d = desktop();
        let list = |name: &str| encode("Notes", &[Item::Text("Hi".into()), Item::Field("Name".into(), name.into()), Item::Button("Save".into())]);
        d.sys.guests = vec![(9, 1, list(""))];
        d.refresh();
        d.frame(|_, _, _| {});
        assert_eq!(d.front(), Some(App::Guest1));
        // What is typed shows before the app answers, and is not lost when it is slow.
        write(&mut d, "ab");
        keys(&mut d, &[Key::Backspace, Key::Enter, Key::Tab, Key::Char(' ')]);
        click(&mut d, Action::Row(2));
        let edit = |t: &str| (9, E::Edit(1, t.into()));
        assert_eq!(core::mem::take(&mut d.sys.events), [edit("a"), edit("ab"), edit("a"), (9, E::Enter(1)), (9, E::Press(2)), (9, E::Press(2))]);
        // A question: the first keys do not answer it, and "not now" has the focus.
        let question = |id| crate::Question { id, app: "notes".into(), wants: "read /docs".into(), ..Default::default() };
        d.sys.questions = vec![question(1), question(2), question(3)];
        d.follow_guests();
        keys(&mut d, &[Key::Enter]);
        assert!(d.sys.answers.is_empty());
        d.refresh();
        keys(&mut d, &[Key::Char('y'), Key::Enter, Key::Enter]);
        assert_eq!(d.sys.answers, [(1, crate::Allow::No)]);
        d.refresh();
        d.refresh();
        keys(&mut d, &[Key::Right, Key::Enter]);
        for _ in 0..3 {
            d.refresh();
        }
        d.frame(|_, _, _| {});
        click(&mut d, Action::Answer(2));
        assert_eq!(d.sys.answers[1..], [(2, crate::Allow::Once), (3, crate::Allow::Always)]);
        assert!(d.sys.events.is_empty());
        // Closing the window tells the app; an app that ends takes its window along.
        keys(&mut d, &[Key::CloseWindow]);
        assert_eq!(d.sys.events, [(9, E::Close)]);
        d.sys.guests = vec![(10, 1, list("x")), (11, 1, b"damaged".to_vec())];
        d.refresh();
        assert_eq!(d.guests.iter().map(|g| g.job).collect::<Vec<_>>(), [10, 0, 0, 0]);
        d.sys.guests.clear();
        d.refresh();
        assert!(!d.is_open(App::Guest1));
    }

    #[test]
    fn terminal_text_is_marked_with_the_mouse_and_the_wheel_works_behind() {
        let mut d = desktop();
        d.terminal.feed(b"\x1b[2Jone two\nthree\n");
        d.touched.push(App::Terminal);
        d.frame(|_, _, _| {});
        let r = body(d.window(App::Terminal).rect);
        let (x, y) = (r.x + 14, r.y + 14);
        let a = Font::Mono.advance();
        go(&mut d, x + 4 * a, y, false);
        go(&mut d, x + 4 * a, y, true);
        go(&mut d, x + 2 * a, y + 18, true);
        go(&mut d, x + 2 * a, y + 18, false);
        assert_eq!(d.clip, "two\nth");
        // A click marks nothing and keeps what was copied. Ctrl+O copies the last output.
        go(&mut d, x, y, true);
        go(&mut d, x, y, false);
        assert_eq!(d.clip, "two\nth");
        write(&mut d, "mem");
        keys(&mut d, &[Key::Enter]);
        d.frame(|_, _, _| {});
        keys(&mut d, &[Key::Ctrl(b'o')]);
        assert_eq!(d.clip, "ok");
        for _ in 0..80 {
            d.terminal.feed(b"line\n");
        }
        d.event(Event::Wheel(-2));
        let up = d.terminal.contents().len();
        d.frame(|_, _, _| {});
        assert!(up > 0 && d.ui.hits.iter().any(|h| h.app == Some(App::Terminal)));
    }

    #[test]
    fn deleted_and_renamed_files_come_back() {
        let mut d = desktop();
        d.sys.files.insert("/a".into(), Some(b"1".to_vec()));
        click(&mut d, Action::Open(App::Files));
        keys(&mut d, &[Key::Down, Key::Delete]);
        assert!(!d.sys.files.contains_key("/a") && d.sys.files.len() == 2, "in the trash");
        // Undo does not write over what took its place.
        d.sys.files.insert("/a".into(), Some(b"2".to_vec()));
        keys(&mut d, &[Key::Ctrl(b'z')]);
        assert_eq!(d.sys.files["/a"], Some(b"2".to_vec()));
        d.sys.files.remove("/a");
        d.sys.files.insert("/b".into(), Some(b"3".to_vec()));
        d.files.reload(&mut d.sys);
        keys(&mut d, &[Key::Down, Key::Down, Key::Ctrl(b'r'), Key::Char('c'), Key::Enter]);
        assert!(d.sys.files.contains_key("/bc"), "{:?}", d.sys.files.keys());
        keys(&mut d, &[Key::Ctrl(b'z')]);
        assert!(d.sys.files.contains_key("/b"));
        for i in 0..30 {
            d.sys.files.insert(format!("/f{i}"), Some(Vec::new()));
        }
        d.files.reload(&mut d.sys);
        for _ in 0..30 {
            keys(&mut d, &[Key::End, Key::PageDown, Key::PageDown, Key::PageDown, Key::Delete]);
        }
        let trash = d.sys.files.keys().filter(|k| k.starts_with("/.trash/")).count();
        assert_eq!(trash, 20);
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
        keys(&mut d, &[Key::Save, Key::Held { arrow: Arrow::PageUp, shift: false, ctrl: true }]);
        assert_eq!(d.sys.files["/docs/a.txt"], Some(b"hello world".to_vec()));
        keys(&mut d, &[Key::Save]);
        assert_eq!(d.sys.files["/docs/a.txt"], Some(b"hello worldX".to_vec()));
        assert_eq!(d.sys.files["/docs/b.txt"], Some(b"other".to_vec()));

        d.raise(App::Files);
        d.dirty = true;
        d.frame(|_, _, _| {});
        click(&mut d, Action::Row(1));
        click(&mut d, Action::Delete);
        assert!(!d.sys.files.contains_key("/docs/b.txt"));
        click(&mut d, Action::Undo);
        assert_eq!(d.sys.files["/docs/b.txt"], Some(b"other".to_vec()));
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
        let mut screen = vec![0; 1280 * 800];
        d.shown.fill(0);
        d.dirty = true;
        for (x, y, left) in [(3, 3, false), (200, 30, true), (900, 600, true), (900, 600, false), (1279, 799, false), (640, 400, false)] {
            let (mx, my) = d.mouse;
            d.event(Event::Mouse { dx: (x - mx) as i16, dy: (y - my) as i16, left });
            d.frame(|x, y, row| screen[y * 1280 + x..][..row.len()].copy_from_slice(row));
        }
        d.dirty = true;
        d.shown.fill(0);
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

    /// Whatever happens, drawing only what changed gives the picture and the places
    /// to click that drawing everything gives.
    fn check_drawing(w: i32, h: i32) {
        let mut d = Desktop::new(w, h, Fake::default());
        let mut random = 7u64;
        let mut next = |n: usize| {
            random = random.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (random >> 33) as usize % n
        };
        let list = |d: &Desktop<Fake>| d.ui.hits.iter().map(|h| (h.app, h.action, h.rect)).collect::<Vec<_>>();
        let (mut all, mut partial) = (0, 0);
        for i in 0..450 {
            let what = next(12);
            let hover = d.ui.hover;
            match what {
                11 => {
                    // Click anywhere.
                    go(&mut d, next(w as usize) as i32, next(h as usize) as i32, true);
                    d.event(Event::Mouse { dx: 0, dy: 0, left: false });
                }
                0 => {
                    d.raise(APPS[next(APPS.len())]);
                    d.dirty = true;
                }
                1 => d.event(Event::Key([Key::AltTab, Key::Menu, Key::Escape, Key::Layout, Key::CloseWindow, Key::Snap(Arrow::Left), Key::Snap(Arrow::Down)][next(7)])),
                2 => d.event(Event::Wheel(next(5) as i8 - 2)),
                3 => d.event(Event::Key(Key::Enter)),
                4 => {
                    if next(3) == 0 {
                        d.toasts.take("[job 3] done ok", d.snapshot.stats.uptime_ms);
                        d.toasts_changed(true);
                    }
                    d.refresh();
                }
                5 | 6 => {
                    // Drag a window by its title or its corner.
                    let Some(win) = d.windows.iter().rfind(|w| w.shown == Shown::Open) else { continue };
                    let r = win.rect;
                    let (x, y) = if next(2) == 0 { (r.x + 60, r.y + 12) } else { (r.right() - 5, r.bottom() - 5) };
                    go(&mut d, x, y, true);
                    for _ in 0..next(4) {
                        go(&mut d, next(w as usize) as i32, next(h as usize) as i32, true);
                        d.frame(|_, _, _| {});
                    }
                }
                7 | 8 => go(&mut d, next(w as usize) as i32, next(h as usize) as i32, false),
                _ => d.event(Event::Key(Key::Char(char::from(b'a' + next(26) as u8)))),
            }
            if [0, 4].contains(&(i % 5)) && d.menu.is_none() {
                continue; // several changes in one frame
            }
            d.dirty |= i % 7 == 0;
            let before = d.dirty;
            d.frame(|_, _, _| {});
            let areas = d.last.clone();
            let (px, shown, hits) = (d.ui.canvas.px.clone(), d.shown.clone(), list(&d));
            let whole = d.ui.canvas.bounds();
            d.draw(whole);
            let differ = px.iter().zip(&d.ui.canvas.px).position(|(a, b)| a != b);
            assert!(differ.is_none(), "step {i} ({what}), hover {hover:?} to {:?}, menu {:?}, at {:?}, drew {areas:?}, windows {:?}", d.ui.hover, d.menu, differ.map(|p| (p % w as usize, p / w as usize)), d.scene());
            assert!(hits.iter().filter(|h| !h.2.is_empty()).all(|h| list(&d).contains(h)), "step {i}");
            d.dirty = true;
            d.frame(|x, y, row| panic!("step {i}: {} pixels at {x}, {y} were not sent", row.len()));
            assert!(shown == d.shown);
            *(if before { &mut all } else { &mut partial }) += 1;
        }
        assert!(partial > 120, "{partial} of {} in part", all + partial);
    }

    #[test]
    fn drawing_changes_gives_the_same_picture_as_drawing_all() {
        check_drawing(1280, 800);
    }
    #[test]
    fn drawing_changes_gives_the_same_picture_on_small_screens() {
        check_drawing(1001, 700);
    }

    #[test]
    fn typing_draws_one_line() {
        let mut d = desktop();
        write(&mut d, "echo");
        d.event(Event::Key(Key::Char('x')));
        let areas = d.changed(false, false);
        assert_eq!(areas.len(), 1);
        assert!(areas[0].h < 30, "{areas:?}");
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
