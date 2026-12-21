//! Runs the desktop as a kernel task and connects it to the rest of the system.

use crate::console::{self, Framebuffer};
use crate::cpu::{self, inb, outb};
use crate::sound::Sound;
use crate::session::{self, WINDOW};
use crate::{chat, input, interrupts, jobs, memory, sched, shell, storage};
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};
use ui::{Desktop, FileRow, JobRow, Scores, ShellState, Stats, System, Training};

/// Ticks between samples of the system state.
const REFRESH: u64 = 25;
/// The same while music plays.
const BUSY_REFRESH: u64 = 10;
/// Shortest pause between frames, in ticks.
const FRAME: u64 = 2;

static NOT_BEFORE: AtomicU64 = AtomicU64::new(0);
static REFRESH_AT: AtomicU64 = AtomicU64::new(0);

/// Whether the desktop has something to do. Checked on every timer tick.
pub fn due() -> bool {
    let now = sched::ticks();
    now >= NOT_BEFORE.load(Ordering::Relaxed)
        && (now >= REFRESH_AT.load(Ordering::Relaxed) || input::has_event() || session::news(WINDOW))
}

pub extern "C" fn task() -> ! {
    let Some(screen) = console::take_screen() else { sched::stop_here() };
    let kernel = Kernel { seen: 0, boot_clock: read_clock(), sound: Sound::start() };
    let mut desktop = Desktop::new(screen.width as i32, screen.height as i32, kernel);
    loop {
        let start = sched::ticks();
        while let Some(e) = input::next_event() {
            desktop.event(e);
        }
        if start >= REFRESH_AT.load(Ordering::Relaxed) {
            desktop.refresh();
            let pause = if desktop.busy() { BUSY_REFRESH } else { REFRESH };
            REFRESH_AT.store(start + pause, Ordering::Relaxed);
        }
        desktop.frame(|x, y, row| blit(&screen, x, y, row));
        // Rest at least as long as drawing took, so jobs keep half the CPU.
        let now = sched::ticks();
        NOT_BEFORE.store(now + (now - start).max(FRAME), Ordering::Relaxed);
        sched::block_unless(due);
    }
}

fn blit(s: &Framebuffer, x: usize, y: usize, row: &[u32]) {
    let at = unsafe { s.base.add(y * s.stride + x) };
    for (i, &p) in row.iter().enumerate() {
        let p = if s.bgr { p } else { (p & 0xFF) << 16 | p & 0xFF00 | p >> 16 };
        unsafe { at.add(i).write_volatile(p) };
    }
}

struct Kernel {
    /// Number of system messages already shown.
    seen: usize,
    /// Time at boot, in seconds since the start of 1970.
    boot_clock: u64,
    sound: Option<Sound>,
}

impl System for Kernel {
    fn shell_send(&mut self, line: &str, width: usize) -> Result<(), String> {
        Ok(session::send(WINDOW, line, width)?)
    }
    fn shell_news(&self) -> bool {
        session::news(WINDOW)
    }
    fn shell_take(&mut self, into: &mut Vec<u8>) -> ShellState {
        let s = session::take(WINDOW, into);
        ShellState { running: s.running, more: s.more, exit: s.exit, folder: s.folder, open: s.open, secret: s.secret, user: s.user }
    }
    fn shell_answer(&mut self, line: &str) -> Result<(), String> {
        Ok(session::answer(WINDOW, line)?)
    }
    fn shell_interrupt(&mut self) {
        session::interrupt(WINDOW);
    }

    fn new_messages(&mut self) -> Vec<String> {
        let mut list = Vec::new();
        while let Some((next, text)) = console::message(self.seen) {
            self.seen = next;
            list.push(text.as_str().to_string());
        }
        list
    }

    fn jobs(&self) -> Vec<JobRow> {
        let row = |j: sched::Job| JobRow {
            id: j.id,
            name: j.kind.name(),
            state: j.state.name(),
            priority: j.priority.name(),
            budget: j.mem,
            peak: j.peak,
            cpu_ms: j.cpu_ticks * 1000 / interrupts::TICKS_PER_SECOND,
            active: j.state.active(),
        };
        sched::jobs().into_iter().map(row).collect()
    }

    fn stats(&self) -> Stats {
        let (pool, kernel) = (memory::pool_usage(), memory::kernel_usage());
        let uptime_ms = cpu::uptime_ms();
        Stats {
            ticks: sched::ticks(),
            idle_ticks: sched::idle_ticks(),
            pool_used: pool.used,
            pool_size: pool.size,
            kernel_used: kernel.used,
            kernel_size: kernel.size,
            uptime_ms,
            time: self.boot_clock + uptime_ms / 1000,
        }
    }

    fn training(&self, into: &mut Training) {
        jobs::TRAINING.with(|t| into.clone_from(t));
    }

    fn scores(&self) -> Scores {
        jobs::SCORES.with(|s| *s)
    }

    fn sound_card(&self) -> Option<&'static str> {
        self.sound.as_ref().map(|_| "AC97 sound card")
    }
    fn play(&mut self, fill: &mut dyn FnMut(u32, &mut [i16])) -> usize {
        self.sound.as_mut().map_or(0, |s| s.play(fill))
    }
    fn silence(&mut self) {
        if let Some(s) = &mut self.sound {
            s.silence();
        }
    }

    fn chat(&self, into: &mut ui::Chat) -> String {
        chat::view(into)
    }
    fn chat_load(&mut self, path: &str) -> Result<(), String> {
        chat::start(path, None)?;
        Ok(())
    }
    fn chat_ask(&mut self, text: &str) -> Result<(), String> {
        Ok(chat::ask(text, false)?)
    }
    fn chat_stop(&mut self) {
        chat::stop()
    }
    fn chat_forget(&mut self) {
        chat::forget()
    }

    fn cpu_name(&self) -> String {
        shell::cpu_name()
    }

    fn disk_usage(&self) -> Option<(u64, u64)> {
        storage::usage().ok()
    }
    fn list(&self, folder: &str) -> Result<Vec<FileRow>, String> {
        let rows = storage::list(folder)?;
        Ok(rows.into_iter().map(|e| FileRow { name: e.name, dir: e.dir, size: e.size }).collect())
    }
    fn read(&self, path: &str, limit: usize) -> Result<Vec<u8>, String> {
        Ok(storage::read(path, limit)?)
    }
    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), String> {
        Ok(storage::write(path, data)?)
    }
    fn make_dir(&mut self, path: &str) -> Result<(), String> {
        Ok(storage::make_dir(path)?)
    }
    fn remove(&mut self, path: &str) -> Result<(), String> {
        Ok(storage::remove(path)?)
    }
}

/// Seconds since the start of 1970 from the battery-backed clock.
pub fn read_clock() -> u64 {
    let reg = |r: u8| {
        outb(0x70, r);
        inb(0x71)
    };
    let read = || {
        // Wait for a running update to end. Gives up if there is no clock.
        for _ in 0..1_000_000 {
            if reg(0x0A) & 0x80 == 0 {
                break;
            }
        }
        [9, 8, 7, 4, 2, 0].map(reg)
    };
    let mut t = read();
    for _ in 0..10 {
        let again = read();
        if t == again {
            break;
        }
        t = again;
    }
    let mode = reg(0x0B);
    let number = |v: u8| if mode & 4 == 0 { (v & 15) + (v >> 4) * 10 } else { v } as u64;
    let [year, month, day, hour, minute, second] = t;
    let (mut h, pm) = (number(hour & 0x7F), hour & 0x80 != 0);
    if mode & 2 == 0 {
        h = h % 12 + if pm { 12 } else { 0 };
    }
    let of_day = h % 24 * 3600 + number(minute) % 60 * 60 + number(second) % 60;
    ui::seconds(2000 + number(year) % 100, number(month).clamp(1, 12), number(day).clamp(1, 31), of_day)
}
