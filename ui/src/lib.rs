//! The IronMind desktop: drawing, windows and built-in apps.
//!
//! Nothing here touches hardware. The kernel supplies input events and a `System`,
//! and receives changed pixels, so the whole desktop can also run on a host.

#![cfg_attr(not(test), no_std)]
extern crate alloc;

mod apps;
pub mod arabic;
mod calculator;
pub mod canvas;
mod chat;
mod clock;
mod desktop;
mod files;
mod music;
mod terminal;
mod wallpaper;
mod widgets;

pub use clock::seconds;
pub use desktop::Desktop;

use alloc::string::String;
use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// A typed character, in any script.
    Char(char),
    Enter,
    Backspace,
    Delete,
    Tab,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    AltTab,
    /// Ctrl+S
    Save,
    /// Alt+F4
    CloseWindow,
    /// The Windows key or Ctrl+Escape
    Menu,
    /// Ctrl with a letter, in lower case. Ctrl+S is `Save`.
    Ctrl(u8),
    /// Alt+Shift: switch the keyboard between English and Arabic.
    Layout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Key(Key),
    /// Relative movement. Positive y is down.
    Mouse { dx: i16, dy: i16, left: bool },
    /// A position on the screen, where 65535 is the right or bottom edge.
    MouseAt { x: u16, y: u16, left: bool },
    /// The mouse wheel. Positive is towards the user, to see what comes later.
    Wheel(i8),
}

/// How the shell of the terminal is doing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShellState {
    /// A line is being run.
    pub running: bool,
    /// The command goes on in the next line.
    pub more: bool,
    /// The user typed `exit`.
    pub exit: bool,
    pub folder: String,
    /// `edit:<path>` or `app:<name>`: something to show.
    pub open: Option<String>,
    /// The running command asks for a password: send it with `shell_answer`.
    pub secret: bool,
    /// Who the shell runs as.
    pub user: String,
}

/// A machine of the team, for the panel on the desktop.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AgentRow {
    pub name: String,
    pub cores: u16,
    /// Processor load in percent.
    pub load: u8,
    /// It works for another machine.
    pub busy: bool,
    /// It has a language model that answers questions.
    pub thinks: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct JobRow {
    pub id: u32,
    pub name: &'static str,
    pub state: &'static str,
    pub priority: &'static str,
    /// Bytes.
    pub budget: usize,
    pub peak: usize,
    pub cpu_ms: u32,
    /// Queued or running.
    pub active: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FileRow {
    pub name: String,
    pub dir: bool,
    pub size: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    /// Timer ticks since boot, and how many of them were idle.
    pub ticks: u64,
    pub idle_ticks: u64,
    pub pool_used: usize,
    pub pool_size: usize,
    pub kernel_used: usize,
    pub kernel_size: usize,
    pub uptime_ms: u64,
    /// Local time, in seconds since the start of 1970.
    pub time: u64,
}

pub const GRID: usize = 32;
pub const SAMPLES: usize = 256;
pub const LOSS_POINTS: usize = 101;

/// Live view of a training run. Fixed size, so a job can publish it without
/// allocating memory that outlives it.
#[derive(Clone)]
pub struct Training {
    pub job: u32,
    pub step: u32,
    pub steps: u32,
    pub correct: u32,
    /// Loss in thousandths.
    pub loss: [u32; LOSS_POINTS],
    pub loss_len: usize,
    /// Predicted probability over the input square, 0 to 255, top row first.
    pub grid: [u8; GRID * GRID],
    /// Training points as (x, y, label). x and y run from 0 to 255.
    pub points: [[u8; 3]; SAMPLES],
}

impl Training {
    pub const EMPTY: Training = Training {
        job: 0,
        step: 0,
        steps: 0,
        correct: 0,
        loss: [0; LOSS_POINTS],
        loss_len: 0,
        grid: [0; GRID * GRID],
        points: [[0; 3]; SAMPLES],
    };
}

/// One result of the AI and security benchmark (the `bench` crate).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Score {
    pub security: bool,
    pub name: &'static str,
    pub unit: &'static str,
    /// Thousandths of `unit`.
    pub milli: u64,
}

/// The latest benchmark run, filled in as its tests finish. Fixed size, like
/// `Training`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scores {
    /// 0 before the first run.
    pub job: u32,
    pub len: usize,
    pub rows: [Score; 8],
}

impl Scores {
    pub const EMPTY: Scores =
        Scores { job: 0, len: 0, rows: [Score { security: false, name: "", unit: "", milli: 0 }; 8] };

    pub fn push(&mut self, score: Score) {
        if self.len < self.rows.len() {
            self.rows[self.len] = score;
            self.len += 1;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatState {
    /// No model is loaded.
    Off,
    /// Waiting for free memory.
    Waiting,
    /// Percent done.
    Loading(u8),
    Ready,
    /// Reading the question, percent done.
    Reading(u8),
    Writing,
}

const CHAT_TEXT: usize = 16 << 10;

/// A conversation with a language model. Fixed size, like `Training`.
#[derive(Clone)]
pub struct Chat {
    /// The model's job, or 0 if there never was one.
    pub job: u32,
    pub state: ChatState,
    /// Length of the conversation, and how long it can get.
    pub tokens: u32,
    pub limit: u32,
    /// Tokens per second, times 10.
    pub speed: u32,
    model: [u8; 48],
    model_len: usize,
    /// Parts, each starting with a byte that tells who wrote it.
    text: [u8; CHAT_TEXT],
    len: usize,
}

impl Chat {
    pub const QUESTION: u8 = 1;
    pub const ANSWER: u8 = 2;
    pub const NOTE: u8 = 3;

    pub const EMPTY: Chat = Chat {
        job: 0,
        state: ChatState::Off,
        tokens: 0,
        limit: 0,
        speed: 0,
        model: [0; 48],
        model_len: 0,
        text: [0; CHAT_TEXT],
        len: 0,
    };

    pub fn set_model(&mut self, name: &str) {
        self.model_len = name.len().min(self.model.len());
        self.model[..self.model_len].copy_from_slice(&name.as_bytes()[..self.model_len]);
    }
    pub fn model(&self) -> &str {
        core::str::from_utf8(&self.model[..self.model_len]).unwrap_or("")
    }

    pub fn clear(&mut self) {
        self.len = 0;
    }
    /// Start a part. `kind` is one of the constants above.
    pub fn begin(&mut self, kind: u8) {
        self.store(kind);
    }
    /// Add text to the current part. Characters may arrive in pieces.
    pub fn push(&mut self, bytes: &[u8]) {
        for &b in bytes.iter().filter(|&&b| b >= 32 || b == b'\n' || b == b'\t') {
            self.store(b);
        }
    }
    fn store(&mut self, b: u8) {
        if self.len == self.text.len() {
            // Forget the older half.
            self.text.copy_within(CHAT_TEXT / 2.., 0);
            self.len -= CHAT_TEXT / 2;
        }
        self.text[self.len] = b;
        self.len += 1;
    }

    /// Bytes of text so far.
    pub fn length(&self) -> usize {
        self.len
    }

    /// The parts from oldest to newest, as (kind, text).
    pub fn parts(&self) -> impl Iterator<Item = (u8, &[u8])> {
        let mut rest = &self.text[..self.len];
        core::iter::from_fn(move || {
            let (&first, after) = rest.split_first()?;
            // Without its start, a part counts as an answer.
            let (kind, body) = if first <= Self::NOTE { (first, after) } else { (Self::ANSWER, rest) };
            let end = body.iter().position(|&b| b <= Self::NOTE).unwrap_or(body.len());
            let (part, next) = body.split_at(end);
            rest = next;
            Some((kind, part))
        })
    }
}

/// What the desktop needs from the operating system.
pub trait System {
    /// Hand a line to the terminal's shell. Fails while it still runs the last one.
    /// `width` is the number of characters per line.
    fn shell_send(&mut self, line: &str, width: usize) -> Result<(), String>;
    /// Whether the shell has output or finished.
    fn shell_news(&self) -> bool;
    /// Move the shell's output into `into`.
    fn shell_take(&mut self, into: &mut Vec<u8>) -> ShellState;
    /// Ctrl+C
    fn shell_interrupt(&mut self);
    /// The line a running command asked for, such as a password.
    fn shell_answer(&mut self, _line: &str) -> Result<(), String> {
        Err("nothing is asking".into())
    }
    /// System messages since the last call.
    fn new_messages(&mut self) -> Vec<String>;
    fn jobs(&self) -> Vec<JobRow>;
    fn stats(&self) -> Stats;
    /// The machines of the team, this one first. Empty without a team.
    fn team(&self) -> Vec<AgentRow> {
        Vec::new()
    }
    /// The latest training run. Its job id is 0 when there was none.
    fn training(&self, into: &mut Training);
    /// The latest benchmark run.
    fn scores(&self) -> Scores;
    fn cpu_name(&self) -> String;

    /// Name of the sound card, if there is one.
    fn sound_card(&self) -> Option<&'static str>;
    /// Fill all free space of the sound card. `fill` gets the number of samples per
    /// second, and the place for the next samples. Returns how many samples wait
    /// to be heard.
    fn play(&mut self, fill: &mut dyn FnMut(u32, &mut [i16])) -> usize;
    /// Stop playing and drop what has not been heard yet.
    fn silence(&mut self);

    /// The conversation with the language model. Returns why the model ended, if
    /// it did.
    fn chat(&self, into: &mut Chat) -> String;
    /// Load a model file.
    fn chat_load(&mut self, path: &str) -> Result<(), String>;
    fn chat_ask(&mut self, text: &str) -> Result<(), String>;
    /// End the current answer.
    fn chat_stop(&mut self);
    /// Start a new conversation.
    fn chat_forget(&mut self);

    /// (used, total) bytes, or `None` without a usable disk.
    fn disk_usage(&self) -> Option<(u64, u64)>;
    fn list(&self, folder: &str) -> Result<Vec<FileRow>, String>;
    /// Fails if the file has more than `limit` bytes.
    fn read(&self, path: &str, limit: usize) -> Result<Vec<u8>, String>;
    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), String>;
    fn make_dir(&mut self, path: &str) -> Result<(), String>;
    /// Deletes a file or an empty folder.
    fn remove(&mut self, path: &str) -> Result<(), String>;
}
