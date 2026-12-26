//! Runs the desktop as a kernel task and connects it to the rest of the system.

use crate::console::{self, Framebuffer};
use crate::cpu::{self, Global};
use crate::sound::Sound;
use crate::session::{self, WINDOW};
use crate::{agents, build, chat, guests, input, interrupts, jobs, memory, sched, shell, storage, users};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};
use ui::{AgentCard, AgentOrder, AgentRow, ChangeRow, Desktop, HeldRow, FileRow, JobRow, Scores, ShellState, Stats, System, Training};

/// Ticks between samples of the system state.
const REFRESH: u64 = 25;
/// The same while music plays.
const BUSY_REFRESH: u64 = 10;
/// Ticks between two looks at an answer that is being written.
const CHAT_REFRESH: u64 = 5;
/// Shortest pause between frames, in ticks.
const FRAME: u64 = 1;

static NOT_BEFORE: AtomicU64 = AtomicU64::new(0);
static REFRESH_AT: AtomicU64 = AtomicU64::new(0);
static CHAT_SEEN: AtomicU64 = AtomicU64::new(0);
static GUESTS_SEEN: AtomicU64 = AtomicU64::new(0);
static CHAT_AT: AtomicU64 = AtomicU64::new(0);

/// The window with the conversation is open, and there is more to show in it.
fn chat_due(now: u64) -> bool {
    now >= CHAT_AT.load(Ordering::Relaxed) && chat::news() != CHAT_SEEN.load(Ordering::Relaxed)
}

/// Whether the desktop has something to do. Checked on every timer tick.
pub fn due() -> bool {
    let now = sched::ticks();
    now >= NOT_BEFORE.load(Ordering::Relaxed)
        && (now >= REFRESH_AT.load(Ordering::Relaxed) || input::has_event() || session::news(WINDOW) || chat_due(now) || guests::news() != GUESTS_SEEN.load(Ordering::Relaxed))
}

pub extern "C" fn task() -> ! {
    let Some(screen) = console::take_screen() else { sched::stop_here() };
    let kernel = Kernel { seen: 0, boot_clock: cpu::read_clock(), sound: Sound::start() };
    let mut desktop = Desktop::new(screen.width as i32, screen.height as i32, kernel);
    PARTS.with(|p| *p = desktop.parts());
    input::waiting_since();
    loop {
        let start = sched::ticks();
        let (came, awake) = (input::waiting_since(), cpu::uptime_micros());
        while let Some(e) = input::next_event() {
            desktop.event(e);
        }
        if start >= REFRESH_AT.load(Ordering::Relaxed) {
            desktop.refresh();
            let pause = if desktop.busy() { BUSY_REFRESH } else { REFRESH };
            REFRESH_AT.store(start + pause, Ordering::Relaxed);
        }
        let news = guests::news();
        if news != GUESTS_SEEN.swap(news, Ordering::Relaxed) {
            desktop.follow_guests();
        }
        if chat_due(start) {
            CHAT_SEEN.store(chat::news(), Ordering::Relaxed);
            // Nobody looks at a closed window. It catches up when it opens.
            let next = if desktop.follow_chat() { CHAT_REFRESH } else { REFRESH };
            CHAT_AT.store(start + next, Ordering::Relaxed);
        }
        let handled = cpu::uptime_micros();
        desktop.frame(|x, y, row| blit(&screen, x, y, row));
        if came != 0 {
            let done = cpu::uptime_micros();
            note(Frame { at: came, waited: awake.saturating_sub(came) as u32, handled: (handled - awake) as u32, drawn: (done - handled) as u32 });
        }
        // Rest at least as long as drawing took, so jobs keep half the CPU.
        let now = sched::ticks();
        NOT_BEFORE.store(now + (now - start).max(FRAME), Ordering::Relaxed);
        sched::block_unless(due);
    }
}

/// From a key or the mouse to the finished picture, in microseconds.
#[derive(Clone, Copy)]
struct Frame {
    at: u64,
    /// Until the desktop had a processor.
    waited: u32,
    /// By the window: files, the shell.
    handled: u32,
    drawn: u32,
}

/// What the desktop keeps in memory, for `mem`.
pub static PARTS: Global<[(&str, usize); 4]> = Global::new([("", 0); 4]);

/// The last ones, and how many there were.
static FRAMES: Global<([Frame; 256], usize)> = Global::new(([Frame { at: 0, waited: 0, handled: 0, drawn: 0 }; 256], 0));
/// A picture later than this is felt.
const LATE_US: u32 = 16_000;

fn note(f: Frame) {
    FRAMES.with(|(list, n)| {
        list[*n % list.len()] = f;
        *n += 1;
    });
}

/// The `frames` command: how long keys and the mouse took to show.
pub fn frames() -> String {
    let (list, n) = FRAMES.with(|f| *f);
    let start = n.saturating_sub(list.len());
    let list: Vec<Frame> = (start..n).map(|i| list[i % list.len()]).collect();
    let total = |f: &Frame| f.waited + f.handled + f.drawn;
    let mut times: Vec<u32> = list.iter().map(total).collect();
    times.sort_unstable();
    let Some(&worst) = times.last() else { return "no key or mouse event was drawn yet\n".into() };
    let ms = |us: u32| format!("{}.{:02} ms", us / 1000, us % 1000 / 10);
    let at = |p: usize| ms(times[(times.len() * p / 100).min(times.len() - 1)]);
    let mut out = format!("{} of {n} frames after input: median {}, 99% within {}, worst {}\n", list.len(), at(50), at(99), ms(worst));
    let late = list.iter().filter(|f| total(f) > LATE_US);
    out += &format!("{} took over 16 ms\n", late.clone().count());
    for f in late {
        let why = if f.waited >= f.handled.max(f.drawn) { "waiting for a processor" } else if f.handled >= f.drawn { "files or the shell" } else { "drawing" };
        out += &format!("  at {:>7}.{:03} s  {:>9}  mostly {why}\n", f.at / 1_000_000, f.at / 1000 % 1000, ms(total(f)));
    }
    out
}

fn blit(s: &Framebuffer, x: usize, y: usize, row: &[u32]) {
    // SAFETY: `y` and `x` lie inside the screen, whose size the firmware gave.
    let at = unsafe { s.base.add(y * s.stride + x) };
    if s.bgr {
        // SAFETY: the piece lies inside the screen, and no other code has a reference to it.
        unsafe { core::ptr::copy_nonoverlapping(row.as_ptr(), at, row.len()) };
        return;
    }
    for (i, &p) in row.iter().enumerate() {
        let p = (p & 0xFF) << 16 | p & 0xFF00 | p >> 16;
        // SAFETY: `row` ends inside the screen, as above.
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
            said: j.result.as_str().into(),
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

    fn team(&self) -> Vec<AgentRow> {
        let row = |(s, _): (::team::Status, _)| AgentRow { name: s.name, cores: s.cores, load: s.load, busy: s.busy, thinks: !s.model.is_empty() };
        crate::team::machines().into_iter().map(row).collect()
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
    fn rename(&mut self, from: &str, to: &str) -> Result<(), String> {
        Ok(storage::rename(from, to)?)
    }
    fn names(&self, folder: &str) -> Vec<String> {
        // Not what tools keep for themselves.
        let own = |p: &str| p.split('/').any(|part| part.starts_with('.') || part == "target");
        let all = storage::find(folder, |_, dir| !dir).unwrap_or_default();
        all.into_iter().map(|f| f.0).filter(|p| !own(p)).collect()
    }
    fn wonder(&mut self, question: &str) -> Result<usize, String> {
        Ok(agents::ask(question)?)
    }
    fn thought(&self, number: usize) -> Result<(String, bool), String> {
        Ok(agents::so_far(number)?)
    }
    fn stop_wondering(&mut self, number: usize) {
        agents::stop(number);
    }
    fn model_needs(&self, path: &str) -> Option<(usize, usize)> {
        Some((chat::needs(path).ok()?, memory::pool_largest()))
    }

    fn agents(&self, into: &mut Vec<AgentCard>, tail: usize) {
        agents::cards(into, tail)
    }
    fn agent_ask(&mut self, question: &str) -> Result<(), String> {
        agents::ask(question)?;
        Ok(())
    }
    fn agent(&mut self, i: usize, what: AgentOrder) -> Result<(), String> {
        Ok(agents::change(i, what)?)
    }

    fn held(&self) -> Vec<HeldRow> {
        // Without a disk nothing is held.
        let list = storage::held().unwrap_or_default();
        list.into_iter().map(|h| HeldRow { id: h.id, name: h.name, changes: h.changes }).collect()
    }
    fn changes(&self, id: u32) -> Result<Vec<ChangeRow>, String> {
        let row = |c: fs::Change| {
            let dir = c.after.as_ref().or(c.before.as_ref()).is_some_and(|e| e.dir);
            ChangeRow { path: c.path, before: c.before.map(|e| e.size), after: c.after.map(|e| e.size), dir }
        };
        Ok(storage::changes(id)?.into_iter().map(row).collect())
    }
    fn read_held(&self, id: u32, before: bool, path: &str, limit: usize) -> Result<Vec<u8>, String> {
        Ok(storage::read_held(id, before, path, limit)?)
    }
    fn accept(&mut self, id: u32) -> Result<usize, String> {
        storage::accept(id)
    }
    fn discard(&mut self, id: u32, path: Option<&str>) -> Result<(), String> {
        Ok(storage::discard(id, path)?)
    }
    fn guests(&self) -> Vec<(u32, u64)> {
        guests::windows()
    }
    fn guest_list(&self, job: u32) -> Vec<u8> {
        guests::list(job)
    }
    fn guest_event(&mut self, job: u32, event: Vec<u8>) {
        guests::event(job, event)
    }
    fn questions(&self) -> Vec<ui::Question> {
        guests::questions(sched::current_user())
    }
    fn answer(&mut self, id: u32, answer: ui::Allow) -> Result<(), String> {
        Ok(guests::answer(sched::current_user(), id, answer)?)
    }
    fn reports(&self) -> Vec<ui::AppReport> {
        guests::reports()
    }
    fn builds(&self) -> Vec<ui::BuildRow> {
        build::board()
    }

    fn home(&self) -> String {
        users::home(sched::current_user())
    }
}
