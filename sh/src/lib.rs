//! The IronMind shell: a command language with pipes, variables, loops and
//! functions, and the usual commands, all built in.
//!
//! Nothing here touches hardware. Files, time and output go through `Os`, so the
//! whole shell also runs in tests on a host. Every command is a function call:
//! nothing is loaded from disk to run it. All sizes are limited.

#![cfg_attr(not(test), no_std)]
extern crate alloc;

pub mod compare;
mod complete;
mod files;
mod git;
mod held;
mod info;
pub mod math;
mod options;
mod parse;
mod problems;
mod regex;
mod run;
mod scrypt;
#[cfg(test)]
mod tests;
mod text;
pub mod time;

pub use complete::{complete, is_command, Completion};
pub use info::{Command, COMMANDS};
pub use parse::is_name;
pub use problems::{problems, Problem};
pub use scrypt::{hmac, scrypt};
pub use text::Sha256;

use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use run::Run;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    pub dir: bool,
    pub size: u64,
    /// The owner's name, where files have owners.
    pub owner: Option<String>,
    /// Rights of everyone but the owner: `READ`, `WRITE`.
    pub mode: u8,
}

pub const READ: u8 = 1;
pub const WRITE: u8 = 2;

/// What the computer is made of and how it is used.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub cpu: String,
    pub mhz: u64,
    pub cores: usize,
    pub vectors: &'static str,
    pub pool_used: usize,
    pub pool_size: usize,
    pub kernel_used: usize,
    pub kernel_size: usize,
    /// Number of active jobs.
    pub jobs: usize,
    /// Processor load since boot, in percent.
    pub load: u32,
}

/// Changes to files that wait for a yes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Held {
    pub id: u32,
    /// What made them.
    pub name: String,
    pub owner: String,
    /// Files and folders that differ.
    pub changes: usize,
}

/// One of them. `None` is "not there".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Changed {
    pub path: String,
    pub before: Option<Item>,
    pub after: Option<Item>,
}

/// What the shell needs from the system. Paths are absolute and clean.
pub trait Os {
    fn list(&mut self, path: &str) -> Result<Vec<Item>, String>;
    fn info(&mut self, path: &str) -> Result<Item, String>;
    fn read(&mut self, path: &str, limit: usize) -> Result<Vec<u8>, String>;
    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), String>;
    fn make_dir(&mut self, path: &str) -> Result<(), String>;
    /// Deletes a file or an empty folder.
    fn remove(&mut self, path: &str) -> Result<(), String>;
    fn rename(&mut self, from: &str, to: &str) -> Result<(), String>;
    /// (used, total) bytes.
    fn usage(&mut self) -> Result<(u64, u64), String>;

    /// Seconds since the start of 1970.
    fn time(&mut self) -> u64;
    /// Microseconds since boot.
    fn micros(&mut self) -> u64;
    /// Wait. Returns early when interrupted.
    fn sleep(&mut self, ms: u64);
    /// Whether Ctrl+C was pressed.
    fn interrupted(&mut self) -> bool;

    /// Show output. It may contain color codes if the shell has colors.
    fn put(&mut self, bytes: &[u8]);
    fn facts(&mut self) -> Facts;
    /// Run a command that belongs to the system and not to the shell. Returns its
    /// output, or `None` if there is no such command.
    fn system(&mut self, args: &[String]) -> Option<Result<String, String>>;

    /// Set the rights of everyone but the owner.
    fn chmod(&mut self, _path: &str, _mode: u8) -> Result<(), String> {
        Err("files have no owners here".into())
    }
    fn chown(&mut self, _path: &str, _user: &str) -> Result<(), String> {
        Err("files have no owners here".into())
    }
    /// From now until `release`, every change to files is held. Returns its number.
    fn hold(&mut self, _name: &str) -> Result<u32, String> {
        Err("changes cannot be held here".into())
    }
    fn release(&mut self) {}
    fn held(&mut self) -> Result<Vec<Held>, String> {
        Err("changes cannot be held here".into())
    }
    fn changes(&mut self, _id: u32) -> Result<Vec<Changed>, String> {
        self.held().map(|_| Vec::new())
    }
    /// A changed file as it was `before`, or as it would be.
    fn read_held(&mut self, _id: u32, _before: bool, path: &str, limit: usize) -> Result<Vec<u8>, String> {
        self.read(path, limit)
    }
    /// Make held changes real, all or none. Returns how many.
    fn accept(&mut self, _id: u32) -> Result<usize, String> {
        self.held().map(|_| 0)
    }
    /// Drop held changes, or only those at and below `path`.
    fn discard(&mut self, _id: u32, _path: Option<&str>) -> Result<(), String> {
        self.held().map(|_| ())
    }
    /// Everything below a folder, absolute paths, in one go, or `None` to make
    /// the shell list one folder at a time. Leaves out what may not be read.
    fn walk(&mut self, _folder: &str) -> Option<Result<Vec<(String, Item)>, String>> {
        None
    }
}

/// Largest file or pipe contents.
const LIMIT: usize = 8 << 20;
/// Largest value of a variable, and how many there can be.
const MAX_VALUE: usize = 64 << 10;
const MAX_VARS: usize = 500;
const MAX_HISTORY: usize = 500;

/// Where error messages go.
enum Errors {
    Screen,
    Output,
    Kept(Vec<u8>),
}

/// Why the rest of the commands is not run.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Flow {
    Go,
    Break(u32),
    Continue(u32),
    Return,
    Exit,
    /// The output of this part of a pipe is as large as allowed.
    Full,
    /// Ctrl+C
    Stop,
}

pub struct Shell {
    /// Absolute, without a slash at the end.
    folder: String,
    before: String,
    vars: BTreeMap<String, String>,
    aliases: BTreeMap<String, String>,
    functions: BTreeMap<String, Rc<parse::Node>>,
    /// `$0`, `$1` and so on.
    args: Vec<String>,
    history: Vec<String>,
    /// Lines that do not form a complete command yet.
    pending: String,
    status: i32,
    flow: Flow,
    depth: usize,
    /// Output that was not shown yet, or that goes to a pipe or file.
    out: Vec<u8>,
    captured: bool,
    /// Most bytes of captured output, and whether there was more.
    limit: usize,
    more: bool,
    errors: Errors,
    /// What `<` or a pipe supplies, and how much of it was used.
    input: Option<(Vec<u8>, usize)>,
    /// Something went wrong that did not end the command.
    trouble: bool,
    /// Whether to color output.
    pub color: bool,
    /// Characters per line.
    pub width: usize,
}

impl Shell {
    pub fn new(color: bool) -> Self {
        let mut s = Shell {
            folder: "/".into(),
            before: "/".into(),
            vars: BTreeMap::new(),
            aliases: BTreeMap::new(),
            functions: BTreeMap::new(),
            args: Vec::from(["ironmind".into()]),
            history: Vec::new(),
            pending: String::new(),
            status: 0,
            flow: Flow::Go,
            depth: 0,
            out: Vec::new(),
            captured: false,
            limit: LIMIT,
            more: false,
            errors: Errors::Screen,
            input: None,
            trouble: false,
            color,
            width: 80,
        };
        for (name, value) in [("HOME", "/"), ("USER", "root"), ("UID", "0"), ("SHELL", "ironmind"), ("HOSTNAME", "ironmind")] {
            s.vars.insert(name.into(), value.into());
        }
        for (name, value) in [("ll", "ls -l"), ("la", "ls -a")] {
            s.aliases.insert(name.into(), value.into());
        }
        s
    }

    /// Who the shell runs as, after the system switched users.
    pub fn set_user(&mut self, name: &str, uid: u16, home: &str) {
        for (k, v) in [("USER", name), ("LOGNAME", name), ("HOME", home)] {
            self.vars.insert(k.into(), v.into());
        }
        self.vars.insert("UID".into(), uid.to_string());
    }

    pub fn set_host(&mut self, name: &str) {
        self.vars.insert("HOSTNAME".into(), name.into());
    }

    pub fn folder(&self) -> &str {
        &self.folder
    }

    /// Whether the last line was the start of a longer command.
    pub fn unfinished(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Forget a command that was not finished.
    pub fn cancel(&mut self) {
        self.pending.clear();
    }

    /// Run one typed line. Returns false if the user wants to leave.
    pub fn line(&mut self, text: &str, os: &mut dyn Os) -> bool {
        let mut text = text.to_string();
        if text.contains("!!") && self.pending.is_empty() {
            let Some(last) = self.history.last() else {
                os.put(b"!!: there is no earlier command\n");
                return true;
            };
            text = text.replace("!!", last);
            os.put(text.as_bytes());
            os.put(b"\n");
        }
        if !text.trim().is_empty() && self.history.last() != Some(&text) {
            if self.history.len() == MAX_HISTORY {
                self.history.remove(0);
            }
            self.history.push(text.clone());
        }
        // Questions to a language model are not commands, so take them as they are.
        if let (true, Some(question)) = (self.pending.is_empty(), text.trim_start().strip_prefix("ask ")) {
            let args = ["ask".to_string(), question.trim().to_string()];
            let mut run = Run { sh: self, os };
            run.system(&args);
            run.flush();
            return true;
        }
        let whole = core::mem::take(&mut self.pending) + &text;
        self.flow = Flow::Go;
        self.input = None;
        match parse::parse(&whole) {
            Ok(node) => {
                let mut run = Run { sh: self, os };
                run.exec(&node);
                run.flush();
                if self.flow == Flow::Stop {
                    self.status = 130;
                    os.put(b"^C\n");
                }
            }
            Err(parse::Error::Unfinished) if whole.len() < MAX_VALUE => self.pending = whole + "\n",
            Err(parse::Error::Unfinished) => self.syntax("the command is too long", os),
            Err(parse::Error::Wrong(e)) => self.syntax(&e, os),
        }
        self.flow != Flow::Exit
    }

    fn syntax(&mut self, e: &str, os: &mut dyn Os) {
        self.status = 2;
        let mut run = Run { sh: self, os };
        run.complain("syntax", e);
    }
}

/// An absolute, clean path for what the user wrote.
pub fn resolve(folder: &str, path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    let start = if path.starts_with('/') { "" } else { folder };
    for p in start.split('/').chain(path.split('/')) {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    String::from("/") + &parts.join("/")
}
