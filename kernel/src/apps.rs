//! Apps: WebAssembly programs (the `wasm` crate) run as jobs. An app's memory,
//! the interpreter's included, comes out of its job's budget, `kill` stops it at
//! any instruction, and what it prints goes to the system messages.

use crate::cpu::{self, Global};
use crate::sched::{self, Text};
use crate::{jobs, log, storage};
use ai::admit::Priority;
use alloc::boxed::Box;
use alloc::vec::Vec;

pub const FOLDER: &str = "/apps";
/// Apps waiting to start or running: (job, command line).
/// One per job that may run at once. Sized at boot, see `init`.
static LINES: Global<Vec<(u32, Text)>> = Global::new(Vec::new());
/// Held while an app is started.
static STARTING: Global<()> = Global::new(());

pub fn init(jobs: usize) {
    let lines = alloc::vec![(0, Text::EMPTY); jobs];
    LINES.with(|l| *l = lines);
}

/// A small app that comes with the system.
const HELLO: &[u8] = include_bytes!("../../wasm/apps/hello.wasm");

/// Start `line` ("<file> [args]") as a job with `mem` bytes. Returns the job.
pub fn start(line: &str, mem: usize) -> Result<u32, &'static str> {
    let text = Text::new(format_args!("{line}"));
    if text.as_str() != line {
        return Err("the command line is too long or has special characters");
    }
    // Nothing may come between finding a free slot and filling it.
    STARTING.with(|()| {
        let free = LINES.with(|l| l.iter().position(|(job, _)| *job == 0 || !sched::is_active(*job)));
        let slot = free.ok_or("too many apps are running")?;
        let id = sched::submit(jobs::Kind::App, Priority::Normal, mem)?;
        LINES.with(|l| l[slot] = (id, text));
        Ok(id)
    })
}

struct Output {
    id: u32,
    line: Vec<u8>,
    seed: u64,
}

impl Output {
    fn flush(&mut self) {
        let text = core::str::from_utf8(&self.line).unwrap_or("(not text)");
        log!("[app {}] {text}", self.id);
        self.line.clear();
    }
}

impl wasm::Host for Output {
    fn write(&mut self, _: u32, bytes: &[u8]) {
        for &b in bytes {
            match b {
                b'\n' => self.flush(),
                // shortcut: one line per message, longer lines are split; upgrade with an app window.
                _ if self.line.len() >= 90 => {
                    self.flush();
                    self.line.push(b);
                }
                _ => self.line.push(b),
            }
        }
    }
    fn now(&self) -> u64 {
        cpu::micros_since(0).saturating_mul(1000)
    }
    fn random(&mut self, buf: &mut [u8]) {
        // shortcut: xorshift seeded from the clock, not for keys; upgrade to RDRAND when apps need secrets.
        for b in buf {
            self.seed ^= self.seed << 13;
            self.seed ^= self.seed >> 7;
            self.seed ^= self.seed << 17;
            *b = self.seed as u8;
        }
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        if !self.line.is_empty() {
            self.flush();
        }
    }
}

pub fn run(id: u32) -> Text {
    let Some(line) = LINES.with(|l| l.iter().find(|(job, _)| *job == id).map(|(_, t)| *t)) else {
        return Text::new(format_args!("lost its command line"));
    };
    let args: Vec<&str> = line.as_str().split_whitespace().collect();
    let Some(&name) = args.first() else { return Text::new(format_args!("no app given")) };
    let budget = sched::jobs().iter().find(|j| j.id == id).map_or(16 << 20, |j| j.mem);
    let bytes = if name == "hello" || name == "hello.wasm" {
        HELLO.to_vec()
    } else {
        let path = if name.starts_with('/') { name.into() } else { alloc::format!("{FOLDER}/{name}") };
        match storage::read(&path, budget / 2) {
            Ok(b) => b,
            Err(e) => return Text::new(format_args!("{path}: {e}")),
        }
    };
    if bytes.starts_with(b"MZ") {
        return crate::windows::run(id, name, &bytes);
    }
    // Leave room for the interpreter's own tables next to the app's memory.
    let memory = budget.saturating_sub(bytes.len() * 4 + (2 << 20));
    let host = Output { id, line: Vec::new(), seed: cpu::tsc() | 1 };
    let start = cpu::micros_since(0);
    let result = wasm::run(&bytes, &args, memory, Box::new(host));
    let ms = (cpu::micros_since(0) - start) / 1000;
    match result {
        Ok(code) => Text::new(format_args!("{name} exited with {code} after {ms} ms")),
        Err(e) => Text::new(format_args!("{name}: {e}")),
    }
}
