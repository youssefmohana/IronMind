//! Tasks and AI jobs.
//!
//! The kernel tasks are the serial console, the supervisor (admits jobs and cleans up
//! after them), the desktop, the team's messenger, and an idle task. Every AI job runs in its own task, and
//! so does each shell session. The timer preempts jobs and sessions, so neither a
//! busy nor a stuck one can block the rest. Like a job, a session has its own
//! memory, and a crash only restarts it.
//!
//! Every core runs tasks. They share one task table; each core picks the next
//! ready task that no other core runs, and has an idle task of its own. On the
//! other cores, idle time goes to the shared math of `smp`.

use crate::cpu::{self, FpState, Global, MAX_CORES};
use crate::interrupts::{kick, segments, yield_now, Frame};
use crate::{jobs, log, memory, smp};
use ai::admit::{admit, Priority, Waiting};
use alloc::alloc::{alloc, dealloc, Layout};
use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::fmt::{self, Write};
use core::mem::size_of;
use core::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, AtomicU64, AtomicU8, AtomicUsize, Ordering};

pub const SHELL: usize = 0;
const SUPERVISOR: usize = 1;
/// The first core's idle task. The other cores' come after the sessions.
const IDLE: usize = 2;
pub const DESKTOP: usize = 3;
/// Talks to the other machines of a team, see `team`.
pub const TEAM: usize = 4;
const FIRST_JOB: usize = 5;
/// Shell sessions, see `session`.
pub const SESSIONS: usize = crate::session::REMOTE + 1;
/// Jobs that may run at once grow with the PC's memory, see `memory::max_jobs`;
/// the sessions' tasks come after them, and the job list keeps 8 per job.
const _: () = assert!(FIRST_JOB + memory::MOST_JOBS + SESSIONS <= 64);
fn first_session() -> usize {
    FIRST_JOB + memory::max_jobs()
}
fn slots() -> usize {
    first_session() + SESSIONS
}
fn history() -> usize {
    8 * memory::max_jobs()
}
/// Jobs and sessions: tasks with their own memory, which the timer preempts.
fn is_user(task: usize) -> bool {
    (FIRST_JOB..slots()).contains(&task)
}
fn idle_task(core: usize) -> usize {
    if core == 0 { IDLE } else { slots() + core - 1 }
}
fn is_idle(task: usize) -> bool {
    task == IDLE || task >= slots()
}
/// Every task, the idle tasks of all cores included.
const MOST_TASKS: usize = 64 + MAX_CORES;
/// For `ON_CPU`: on no core.
const NO_CORE: u8 = u8::MAX;
const NO_TASK: usize = usize::MAX;
const STACK: usize = 128 << 10;
/// The shell nests deeply.
const SESSION_STACK: usize = 1 << 20;
const CANARY: u64 = 0x5AFE_57AC_0DE5_AFE5;

/// Fixed-size text, so job results never live on a heap.
#[derive(Clone, Copy)]
pub struct Text {
    bytes: [u8; 96],
    len: usize,
}

impl Text {
    pub const EMPTY: Text = Text { bytes: [0; 96], len: 0 };
    pub fn new(args: fmt::Arguments) -> Self {
        let mut t = Self::EMPTY;
        let _ = t.write_fmt(args);
        t
    }
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.len]).unwrap_or("")
    }
}

impl Write for Text {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for b in s.bytes().filter(u8::is_ascii) {
            if self.len < self.bytes.len() {
                self.bytes[self.len] = b;
                self.len += 1;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum JobState {
    Empty,
    Queued,
    Running,
    Done,
    Failed,
    Stopped,
}

impl JobState {
    pub fn name(self) -> &'static str {
        match self {
            Self::Empty => "",
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Stopped => "stopped",
        }
    }
    pub fn active(self) -> bool {
        matches!(self, Self::Queued | Self::Running)
    }
}

#[derive(Clone, Copy)]
pub struct Job {
    pub id: u32,
    pub kind: jobs::Kind,
    pub priority: Priority,
    pub mem: usize,
    pub state: JobState,
    pub cpu_ticks: u32,
    /// Most processor time it may use, in percent of one core, or 0 for all it gets.
    pub cpu_limit: u32,
    /// What it has saved up of that, in hundredths of a tick. It waits while there is
    /// none, so what a parallel job overdraws in one tick it gives back later.
    credit: i32,
    pub peak: usize,
    pub result: Text,
    /// Whose rights the job has: the user who started it.
    pub user: u16,
    /// The held changes its files go to, or 0 for the live files.
    pub held: u32,
    /// They were made for this job, so its end is theirs.
    pub holds_alone: bool,
    /// It works on the live files right now, see `directly`.
    direct: bool,
}

impl Job {
    const EMPTY: Job = Job {
        id: 0,
        kind: jobs::Kind::Spin,
        priority: Priority::Low,
        mem: 0,
        state: JobState::Empty,
        cpu_ticks: 0,
        cpu_limit: 0,
        credit: 0,
        peak: 0,
        result: Text::EMPTY,
        user: 0,
        held: 0,
        holds_alone: false,
        direct: false,
    };
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TaskState {
    Free,
    Ready,
    Blocked,
    /// Finished, waiting for the supervisor to release its memory.
    Dead,
}

struct Task {
    state: TaskState,
    rsp: usize,
    stack: *mut u8,
    /// Index into the job table, for job tasks.
    job: usize,
    quantum: u32,
    /// How many kernel calls of the job are running. While it is not 0 the job
    /// runs kernel code and must not be stopped.
    kernel_depth: u32,
    /// Stop the job as soon as it leaves the kernel.
    kill: bool,
    /// Tick at which a blocked task wakes by itself, or 0.
    wake_at: u64,
    /// Sleeps until the first core's next timer interrupt, see `nap`.
    naps: bool,
    /// Woken while it was not blocked yet, see `block_unless`.
    woken: bool,
    fp: FpState,
    /// For a program in user mode: the kernel stack its interrupts land on.
    user_top: usize,
    /// And its page tables, see `user::open`.
    tables: u64,
    /// For a Windows program: its thread block, which it reads through GS.
    gs: u64,
}

impl Task {
    const FREE: Task = Task {
        state: TaskState::Free,
        rsp: 0,
        stack: core::ptr::null_mut(),
        job: 0,
        quantum: 0,
        kernel_depth: 0,
        kill: false,
        wake_at: 0,
        naps: false,
        woken: false,
        fp: FpState::new(),
        user_top: 0,
        tables: 0,
        gs: 0,
    };

    /// Prepare the task so that switching to it calls `entry`.
    fn prepare(&mut self, stack: *mut u8, size: usize, entry: extern "C" fn() -> !) {
        let (cs, ss) = segments();
        let top = stack as usize + size;
        // On entry a function expects rsp to be 8 below a 16-byte boundary, with
        // 32 bytes of scratch space above it.
        let frame = Frame {
            rip: entry as usize as u64,
            cs: cs as u64,
            rflags: 0x202,
            rsp: (top - 40) as u64,
            ss: ss as u64,
            ..Default::default()
        };
        self.rsp = (top - 64 - size_of::<Frame>()) & !15;
        // SAFETY: the stack was just allocated, or its task has ended on every core. Both places
        // lie inside it.
        unsafe {
            (stack as *mut u64).write(CANARY);
            (self.rsp as *mut Frame).write(frame);
        }
        self.stack = stack;
        self.fp = FpState::new();
        self.quantum = 0;
        self.kernel_depth = 0;
        self.kill = false;
        self.wake_at = 0;
        self.woken = false;
        self.user_top = 0;
        self.gs = 0;
        self.state = TaskState::Ready;
    }
}

// SAFETY: a task's stack is the same memory for every core, and is used by the one that runs it.
unsafe impl Send for Task {}

struct Sched {
    tasks: Vec<Task>,
    jobs: Vec<Job>,
    next_id: u32,
    /// The job or session each core ran last, for round robin.
    last_job: [usize; MAX_CORES],
    /// Until this tick, jobs may use only `held_to` percent of a core each, see `hold_back`.
    held_until: u64,
    held_to: u32,
}

static SCHED: Global<Sched> = Global::new(Sched {
    tasks: Vec::new(),
    jobs: Vec::new(),
    next_id: 1,
    last_job: [FIRST_JOB; MAX_CORES],
    held_until: 0,
    held_to: 0,
});
/// The task each core runs. The first core starts as the shell.
static CURRENT: [AtomicUsize; MAX_CORES] = [const { AtomicUsize::new(SHELL) }; MAX_CORES];
/// The core each task runs on, or `NO_CORE`. A task that a core switched away
/// from stays on it until that core has left the task's stack, see `switched`.
static ON_CPU: [AtomicU8; MOST_TASKS] = [const { AtomicU8::new(NO_CORE) }; MOST_TASKS];
/// The task each core just switched away from, for `switched`, and what became of it.
static PREV: [AtomicUsize; MAX_CORES] = [const { AtomicUsize::new(NO_TASK) }; MAX_CORES];
static PREV_STATE: [AtomicU8; MAX_CORES] = [const { AtomicU8::new(LEFT_WAITING) }; MAX_CORES];
const LEFT_WAITING: u8 = 0;
const LEFT_DEAD: u8 = 1;
/// A job or session that could go on running, on another core.
const LEFT_READY: u8 = 2;
/// Ticks of the first core's timer: the system's clock.
static TICKS: AtomicU64 = AtomicU64::new(0);
/// Ticks of all cores' timers, and those that found a core idle.
static ALL_TICKS: AtomicU64 = AtomicU64::new(0);
static IDLE_TICKS: AtomicU64 = AtomicU64::new(0);
static SUPERVISOR_WORK: AtomicBool = AtomicBool::new(false);
/// What ended a session that crashed, until the supervisor restarts it.
static CRASHES: Global<[Option<Text>; SESSIONS]> = Global::new([None; SESSIONS]);
static SESSION_ENTRY: AtomicUsize = AtomicUsize::new(0);

const STACK_LAYOUT: Layout = match Layout::from_size_align(STACK, 16) {
    Ok(l) => l,
    Err(_) => panic!(),
};
const SESSION_LAYOUT: Layout = match Layout::from_size_align(SESSION_STACK, 16) {
    Ok(l) => l,
    Err(_) => panic!(),
};

fn new_stack() -> *mut u8 {
    // SAFETY: the size is not zero.
    unsafe { alloc(STACK_LAYOUT) }
}

/// Number of the running task.
pub fn current() -> usize {
    cpu::without_irqs(|| CURRENT[cpu::core()].load(Ordering::Relaxed))
}

/// Timer ticks since boot.
pub fn ticks() -> u64 {
    TICKS.load(Ordering::Relaxed)
}
/// Ticks in which the processor was idle: those of all cores, scaled to `ticks`.
pub fn idle_ticks() -> u64 {
    let all = ALL_TICKS.load(Ordering::Relaxed).max(1);
    (IDLE_TICKS.load(Ordering::Relaxed) as u128 * ticks() as u128 / all as u128) as u64
}

/// The code that called this becomes the shell task. The other cores' idle
/// tasks are what they run now, see `smp`.
pub fn init(desktop: Option<extern "C" fn() -> !>, team: extern "C" fn() -> !) {
    let (a, b, d) = (new_stack(), new_stack(), new_stack());
    assert!(!a.is_null() && !b.is_null() && !d.is_null());
    let desktop = desktop.map(|entry| (entry, new_stack()));
    let cores = smp::cores() as usize;
    assert!(slots() + cores - 1 <= MOST_TASKS);
    // Built outside the lock, on the kernel heap: no job runs yet.
    let tasks: Vec<Task> = (0..slots() + cores - 1).map(|_| Task::FREE).collect();
    let jobs = alloc::vec![Job::EMPTY; history()];
    crate::windows::init(slots());
    crate::apps::init(memory::max_jobs());
    SCHED.with(|s| {
        s.tasks = tasks;
        s.jobs = jobs;
        s.tasks[SHELL].state = TaskState::Ready;
        ON_CPU[SHELL].store(0, Ordering::Relaxed);
        s.tasks[SUPERVISOR].prepare(a, STACK, supervisor);
        s.tasks[IDLE].prepare(b, STACK, idle);
        s.tasks[TEAM].prepare(d, STACK, team);
        if let Some((entry, c)) = desktop {
            s.tasks[DESKTOP].prepare(c, STACK, entry);
        }
        for core in 1..cores {
            let t = idle_task(core);
            s.tasks[t].state = TaskState::Ready;
            ON_CPU[t].store(core as u8, Ordering::Relaxed);
            CURRENT[core].store(t, Ordering::Relaxed);
        }
    });
}

/// Start the shell sessions. Each has its own memory, see `memory::session_size`.
pub fn start_sessions(entry: extern "C" fn() -> !) {
    SESSION_ENTRY.store(entry as usize, Ordering::Relaxed);
    for slot in first_session()..slots() {
        // SAFETY: the size is not zero.
        let stack = unsafe { alloc(SESSION_LAYOUT) };
        assert!(!stack.is_null(), "no memory for the shell");
        SCHED.with(|s| s.tasks[slot].prepare(stack, SESSION_STACK, entry));
    }
}

/// The session that is running, if one is.
pub fn current_session() -> Option<usize> {
    current().checked_sub(first_session()).filter(|&n| n < SESSIONS)
}

/// The user of each shell session. Root at first, see `users`.
static SESSION_USERS: [AtomicU16; SESSIONS] = [const { AtomicU16::new(0) }; SESSIONS];

pub fn set_session_user(n: usize, user: u16) {
    SESSION_USERS[n].store(user, Ordering::Relaxed);
}

pub fn session_user(n: usize) -> u16 {
    SESSION_USERS[n].load(Ordering::Relaxed)
}

/// Whose rights the current task has: its session's or its job's user. The
/// desktop acts for the user of the window's session, the rest of the kernel as root.
pub fn current_user() -> u16 {
    match current() {
        DESKTOP => session_user(crate::session::WINDOW),
        t if (first_session()..slots()).contains(&t) => session_user(t - first_session()),
        t if (FIRST_JOB..first_session()).contains(&t) => SCHED.with(|s| s.jobs[s.tasks[t].job].user),
        _ => 0,
    }
}

/// The held changes that each session works in, or 0.
static SESSION_HELD: [AtomicU32; SESSIONS] = [const { AtomicU32::new(0) }; SESSIONS];

pub fn set_session_held(n: usize, held: u32) {
    SESSION_HELD[n].store(held, Ordering::Relaxed);
}

/// The held changes that the current task's files go to, if not to the live ones.
pub fn current_held() -> Option<u32> {
    let held = match current() {
        t if (first_session()..slots()).contains(&t) => SESSION_HELD[t - first_session()].load(Ordering::Relaxed),
        t if (FIRST_JOB..first_session()).contains(&t) => SCHED.with(|s| {
            let job = &s.jobs[s.tasks[t].job];
            if job.direct { 0 } else { job.held }
        }),
        _ => 0,
    };
    (held != 0).then_some(held)
}

/// From here on, hold what the current job does to files.
pub fn hold_job(held: u32) {
    let current = current();
    assert!((FIRST_JOB..first_session()).contains(&current), "not a job");
    SCHED.with(|s| {
        let job = &mut s.jobs[s.tasks[current].job];
        (job.held, job.holds_alone) = (held, true);
    });
}

/// Run `f` on the live files, although the current job's changes are held. Only for
/// changes that the system holds for this job alone: under `try`, all of it is held.
pub fn directly<R>(f: impl FnOnce() -> R) -> R {
    let current = current();
    let set = |on: bool| {
        SCHED.with(|s| {
            let job = &mut s.jobs[s.tasks[current].job];
            job.direct = on && (job.holds_alone || job.held == 0);
        })
    };
    if !(FIRST_JOB..first_session()).contains(&current) {
        return f();
    }
    set(true);
    let result = f();
    set(false);
    result
}

/// A job that still works on held changes.
pub fn job_holding(held: u32) -> Option<u32> {
    SCHED.with(|s| s.jobs.iter().find(|j| j.held == held && j.state.active()).map(|j| j.id))
}

/// The task of a session.
pub fn session_task(n: usize) -> usize {
    first_session() + n
}

/// Why a session crashed and was started again. Asked once.
pub fn session_crash(n: usize) -> Option<Text> {
    CRASHES.with(|c| c[n].take())
}

/// Let a session run at once, and for a whole slice, because a person waits for it.
pub fn wake_session(n: usize) {
    SCHED.with(|s| {
        let slot = first_session() + n;
        if s.tasks[slot].state == TaskState::Blocked {
            s.tasks[slot].state = TaskState::Ready;
        }
        if s.tasks[slot].state == TaskState::Ready {
            s.tasks[slot].quantum = Priority::High.quantum();
            s.last_job[cpu::core()] = slot;
        }
    });
    kick_idle();
}

/// Wake session `n` if it sleeps, without a turn before others.
pub fn nudge_session(n: usize) {
    wake(first_session() + n);
}

/// Sleep for a number of ticks, or until woken.
pub fn sleep(ticks: u64) {
    let current = current();
    SCHED.with(|s| {
        s.tasks[current].wake_at = TICKS.load(Ordering::Relaxed) + ticks.max(1);
        s.block(current);
    });
    yield_now();
    SCHED.with(|s| s.tasks[current].wake_at = 0);
}

/// A task sleeps in `nap`.
static NAPPING: AtomicBool = AtomicBool::new(false);

/// Sleep for about a millisecond, for a task that waits for another machine.
pub fn nap() {
    crate::interrupts::hurry(50);
    let current = current();
    SCHED.with(|s| {
        s.tasks[current].naps = true;
        NAPPING.store(true, Ordering::Relaxed);
        s.block(current);
    });
    yield_now();
}

/// End all naps. Whether there were any. The first core's timer calls this.
pub fn wake_nappers() -> bool {
    if !NAPPING.swap(false, Ordering::Relaxed) {
        return false;
    }
    SCHED.with(|s| {
        for t in s.tasks.iter_mut() {
            if core::mem::take(&mut t.naps) && t.state == TaskState::Blocked {
                t.state = TaskState::Ready;
            }
        }
    });
    kick_idle();
    true
}

/// Whether a fault right now is a job's own. Call only if the interrupted code
/// had interrupts on, which means that no kernel lock is held.
pub fn job_at_fault() -> bool {
    let current = current();
    is_user(current) && SCHED.with(|s| s.tasks[current].kernel_depth == 0)
}

/// Run `f` on behalf of the current task as kernel code. Its allocations come
/// from the kernel heap and not from the job's budget, and the job cannot be
/// stopped halfway. Kernel tasks run `f` as it is.
///
/// Calls nest, as when a Windows program's file call reaches storage, which makes
/// its own kernel call. Only the outermost call switches back to the job's arena
/// and stops a job that was killed meanwhile.
pub fn kernel_call<R>(f: impl FnOnce() -> R) -> R {
    let current = current();
    if !is_user(current) {
        return f();
    }
    // Another core may have stopped the job while it ran here. Then it must not
    // start kernel work, such as taking a lock, that nobody would finish.
    let stopped = SCHED.with(|s| {
        if s.tasks[current].state == TaskState::Dead {
            return true;
        }
        s.tasks[current].kernel_depth += 1;
        memory::set_current(memory::NO_ARENA);
        false
    });
    if stopped {
        stop_here();
    }
    let r = f();
    // Self-check: an inner call that has returned must leave this one on the
    // kernel heap, or its allocations would land in the job's arena.
    assert!(memory::current_arena() == memory::NO_ARENA, "kernel call left the kernel heap");
    let killed = SCHED.with(|s| {
        let task = &mut s.tasks[current];
        if task.kernel_depth == 1 && task.kill {
            return true;
        }
        task.kernel_depth -= 1;
        if task.kernel_depth == 0 {
            memory::set_current(current - FIRST_JOB);
        }
        false
    });
    if killed {
        // Nobody else gives back what the call made on the kernel's heap.
        drop(r);
        SCHED.with(|s| {
            s.tasks[current].kernel_depth = 0;
            s.finish(current, JobState::Stopped, Text::EMPTY);
        });
        stop_here();
    }
    r
}

/// A lock for slow work. Waiting tasks sleep and interrupts stay on, unlike with
/// `Global`. Jobs may only take it inside a kernel call.
pub struct Mutex<T> {
    /// (locked, bit mask of waiting tasks)
    state: Global<(bool, u64)>,
    value: UnsafeCell<T>,
}
// SAFETY: `with` gives out the value to one task at a time.
unsafe impl<T: Send> Sync for Mutex<T> {}

impl<T> Mutex<T> {
    pub const fn new(value: T) -> Self {
        Mutex { state: Global::new((false, 0)), value: UnsafeCell::new(value) }
    }

    pub fn with<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        let current = current();
        // Idle tasks never wait, so every task that may has a bit.
        debug_assert!(current < 64);
        loop {
            let taken = self.state.with(|(locked, waiting)| {
                if *locked {
                    *waiting |= 1u64 << current;
                    // Sleep before anyone can unlock, so that no wake-up is missed.
                    SCHED.with(|s| s.block(current));
                    return false;
                }
                *locked = true;
                true
            });
            if taken {
                break;
            }
            yield_now();
        }
        // SAFETY: `locked` was false and is now true, so no other task is in here.
        let r = f(unsafe { &mut *self.value.get() });
        let waiting = self.state.with(|s| core::mem::replace(s, (false, 0)).1);
        for task in (0..slots().min(64)).filter(|t| waiting >> t & 1 == 1) {
            wake(task);
        }
        r
    }
}

extern "C" fn idle() -> ! {
    loop {
        cpu::wait_for_interrupt();
    }
}

/// Called with interrupts off. Returns the stack pointer to resume from.
pub fn switch(frame: &mut Frame, tick: bool) -> usize {
    let core = cpu::core();
    let current = CURRENT[core].load(Ordering::Relaxed);
    if tick {
        ALL_TICKS.fetch_add(1, Ordering::Relaxed);
        IDLE_TICKS.fetch_add(is_idle(current) as u64, Ordering::Relaxed);
    }
    if tick && core == 0 {
        let now = TICKS.fetch_add(1, Ordering::Relaxed) + 1;
        SCHED.with(|s| {
            for t in s.tasks.iter_mut().filter(|t| t.wake_at != 0 && t.wake_at <= now) {
                t.wake_at = 0;
                if t.state == TaskState::Blocked {
                    t.state = TaskState::Ready;
                }
            }
            let held_to = if now < s.held_until { s.held_to } else { 0 };
            for j in s.jobs.iter_mut().filter(|j| j.state == JobState::Running) {
                if let limit @ 1.. = j.limit(held_to) {
                    j.credit = (j.credit + limit as i32).min(SAVED);
                }
            }
        });
    }
    if is_user(current) {
        let stack = SCHED.with(|s| s.tasks[current].stack);
        // SAFETY: every user task has a stack, which stays as long as the task.
        if unsafe { (stack as *const u64).read() } != CANARY {
            // The overflow may have damaged neighbouring kernel memory.
            let (rsp, rip) = (frame.rsp, frame.rip);
            crate::fatal(format_args!("a job overflowed its stack: rsp {rsp:#x} rip {rip:#x}, stack {:#x}..{:#x}", stack as usize, stack as usize + STACK));
        }
    }
    SCHED.with(|s| {
        s.tasks[current].rsp = frame as *mut Frame as usize;
        if tick && is_user(current) {
            if current < first_session() {
                let held_to = s.held_now();
                s.jobs[s.tasks[current].job].charge(held_to);
            }
            s.tasks[current].quantum = s.tasks[current].quantum.saturating_sub(1);
        }
        let next = s.pick(core);
        if is_user(next) && s.tasks[next].quantum == 0 {
            s.tasks[next].quantum = if next >= first_session() {
                Priority::Normal.quantum()
            } else {
                s.jobs[s.tasks[next].job].priority.quantum()
            };
            s.last_job[core] = next;
        }
        if next != current {
            let from = &raw mut s.tasks[current].fp;
            let to = &raw const s.tasks[next].fp;
            // SAFETY: both tasks are in the list, which is locked and not moved, and `current` runs
            // on this core only.
            unsafe { cpu::switch_fp(from, to) };
            CURRENT[core].store(next, Ordering::Relaxed);
            smp::got_task(core);
            ON_CPU[next].store(core as u8, Ordering::Relaxed);
            // The lock's release orders this before any core can pick `current`.
            PREV[core].store(current, Ordering::Relaxed);
            let left = match s.tasks[current].state {
                TaskState::Dead => LEFT_DEAD,
                TaskState::Ready if is_user(current) => LEFT_READY,
                _ => LEFT_WAITING,
            };
            PREV_STATE[core].store(left, Ordering::Relaxed);
            if s.tasks[next].gs != s.tasks[current].gs {
                // The kernel never uses GS, so only programs see the change.
                // SAFETY: only programs read through GS. The address is one that `set_gs` was
                // given.
                unsafe { cpu::wrmsr(GS_BASE, s.tasks[next].gs) };
            }
            if s.tasks[next].user_top != 0 {
                crate::user::set_kernel_stack(s.tasks[next].user_top, s.tasks[next].tables);
                crate::user::program_runs_next(s.jobs[s.tasks[next].job].id);
            } else {
                crate::user::kernel_runs_next();
            }
            let arena = is_user(next) && s.tasks[next].kernel_depth == 0;
            memory::set_current(if arena { next - FIRST_JOB } else { memory::NO_ARENA });
        }
        s.tasks[next].rsp
    })
}

/// Called by every interrupt on its way out, on the stack of the task it resumes.
/// The core has left the stack of the task it switched away from, so now other
/// cores may run that task. Returns the core's gate to ring 3.
pub extern "win64" fn switched() -> usize {
    let core = cpu::core();
    let gate = crate::user::gate(core);
    let prev = PREV[core].swap(NO_TASK, Ordering::Relaxed);
    if prev == NO_TASK {
        return gate;
    }
    ON_CPU[prev].store(NO_CORE, Ordering::Release);
    match PREV_STATE[core].load(Ordering::Relaxed) {
        // Its memory can go now.
        LEFT_DEAD => wake_supervisor(),
        // A kernel task or another job took this core: an idle one can go on with it.
        LEFT_READY => kick_idle(),
        _ => {}
    }
    gate
}

/// Make an idle core pick a task now, rather than at its next tick.
fn kick_idle() {
    cpu::without_irqs(|| {
        let me = cpu::core();
        let cores = smp::cores() as usize;
        if let Some(c) = (0..cores).find(|&c| c != me && CURRENT[c].load(Ordering::Relaxed) == idle_task(c)) {
            kick(c);
        }
    })
}

/// Charge job `id` for a tick that another core spent on its shared work.
pub fn charge(id: u32) {
    SCHED.with(|s| {
        let held_to = s.held_now();
        if let Some(j) = s.jobs.iter_mut().find(|j| j.id == id) {
            j.charge(held_to);
        }
    });
}

/// Most a job with a limit can save up: a tenth of a second of one core.
const SAVED: i32 = 10 * WHOLE;
/// A tick, in what `credit` counts.
const WHOLE: i32 = 100;

impl Job {
    /// Percent of a core that it may use, or 0 for no limit. `held_to` is for jobs beside
    /// the language model, unless they were started with high priority.
    fn limit(&self, held_to: u32) -> u32 {
        match (self.cpu_limit, held_to) {
            (own, 0) => own,
            (own, _) if self.priority == Priority::High => own,
            (0, held) => held,
            (own, held) => own.min(held),
        }
    }

    fn charge(&mut self, held_to: u32) {
        self.cpu_ticks += 1;
        if self.limit(held_to) > 0 {
            self.credit -= WHOLE;
        }
    }
}

impl Sched {
    fn held_now(&self) -> u32 {
        if ticks() < self.held_until { self.held_to } else { 0 }
    }

    /// Whether `core` may run the task: it is ready, and no other core runs it.
    fn free_for(&self, task: usize, core: usize) -> bool {
        // Inside a kernel call it may hold a lock that others wait for, so it goes on.
        if is_user(task) && task < first_session() && self.tasks[task].kernel_depth == 0 {
            let job = &self.jobs[self.tasks[task].job];
            if job.limit(self.held_now()) > 0 && job.credit <= 0 && self.tasks[task].state == TaskState::Ready {
                return false;
            }
        }
        let on = ON_CPU[task].load(Ordering::Acquire);
        self.tasks[task].state == TaskState::Ready && (on == NO_CORE || on as usize == core)
    }

    /// Kernel tasks first, then jobs and sessions in turn.
    fn pick(&self, core: usize) -> usize {
        for t in [SUPERVISOR, SHELL, TEAM, DESKTOP] {
            if self.free_for(t, core) {
                return t;
            }
        }
        // Finish the current slice, including one that a kernel task interrupted.
        let last = self.last_job[core];
        if self.free_for(last, core) && self.tasks[last].quantum > 0 {
            return last;
        }
        let turns = slots() - FIRST_JOB;
        (1..=turns)
            .map(|i| FIRST_JOB + (last - FIRST_JOB + i) % turns)
            .find(|&t| self.free_for(t, core))
            .unwrap_or(idle_task(core))
    }

    /// The running task waits. A task that ended stays dead.
    fn block(&mut self, task: usize) {
        if self.tasks[task].state == TaskState::Ready {
            self.tasks[task].state = TaskState::Blocked;
        }
    }

    /// Mark a task dead and wake the supervisor to clean up, in one step: a dead
    /// task never runs again, so waking the supervisor after this, from the task
    /// itself, is lost if a timer tick comes in between. A task that another
    /// core runs right now stops there at once.
    fn finish(&mut self, slot: usize, state: JobState, result: Text) {
        if self.tasks[slot].state == TaskState::Dead {
            return;
        }
        let on = ON_CPU[slot].load(Ordering::Relaxed);
        if on != NO_CORE && on as usize != cpu::core() {
            kick(on as usize);
        }
        if slot >= first_session() {
            CRASHES.with(|c| c[slot - first_session()] = Some(result));
        } else {
            let job = &mut self.jobs[self.tasks[slot].job];
            job.state = state;
            job.result = result;
        }
        self.tasks[slot].state = TaskState::Dead;
        SUPERVISOR_WORK.store(true, Ordering::Relaxed);
        if self.tasks[SUPERVISOR].state == TaskState::Blocked {
            self.tasks[SUPERVISOR].state = TaskState::Ready;
        }
    }

    fn running_slot(&self, job: usize) -> Option<usize> {
        let alive = |t: &Task| matches!(t.state, TaskState::Ready | TaskState::Blocked);
        (FIRST_JOB..first_session()).find(|&t| alive(&self.tasks[t]) && self.tasks[t].job == job)
    }

    fn free_slot(&self) -> Option<usize> {
        (FIRST_JOB..first_session()).find(|&t| self.tasks[t].state == TaskState::Free)
    }
}

pub fn wake(task: usize) {
    let woke = SCHED.with(|s| {
        if s.tasks[task].state == TaskState::Blocked {
            s.tasks[task].state = TaskState::Ready;
            return true;
        }
        // It may be about to block: then it must not.
        s.tasks[task].woken = true;
        false
    });
    if woke {
        kick_idle();
    }
}

/// Sleep until woken, unless `ready` already holds. Whoever makes `ready` hold
/// must then call `wake`: from another core that can happen between the check
/// and blocking, and then the task does not block.
pub fn block_unless(ready: impl Fn() -> bool) {
    let current = current();
    SCHED.with(|s| s.tasks[current].woken = false);
    if ready() {
        return;
    }
    SCHED.with(|s| {
        if !s.tasks[current].woken {
            s.block(current);
        }
    });
    yield_now();
}

/// The jobs beside the language model, as one number that changes with them: 0 for none.
/// Those with high priority do not count.
pub fn beside_model() -> u32 {
    SCHED.with(|s| s.jobs.iter().filter(|j| j.state == JobState::Running && j.priority != Priority::High).map(|j| j.id).max().unwrap_or(0))
}

/// For the next second, let all jobs without high priority use a fifth of a core
/// together, and at most 5% each. `first` takes away what they saved up. Their calls to
/// the kernel go on, so whoever waits for them gets no lock later.
pub fn hold_back(first: bool) {
    SCHED.with(|s| {
        let others = s.jobs.iter().filter(|j| j.state == JobState::Running).count() as u32;
        (s.held_to, s.held_until) = ((20 / others.max(1)).clamp(1, 5), ticks() + crate::interrupts::TICKS_PER_SECOND as u64);
        if first {
            s.jobs.iter_mut().filter(|j| j.priority != Priority::High).for_each(|j| j.credit = 0);
        }
    });
}

/// Let them go again.
pub fn let_go() {
    SCHED.with(|s| s.held_until = 0);
}

fn wake_supervisor() {
    SUPERVISOR_WORK.store(true, Ordering::Relaxed);
    wake(SUPERVISOR);
}

/// `cpu_limit` is in percent of one core, 0 for none.
pub fn submit(kind: jobs::Kind, priority: Priority, mem: usize, cpu_limit: u32) -> Result<u32, &'static str> {
    let (user, held) = (current_user(), current_held().unwrap_or(0));
    // Leave room for the pool's own alignment and bookkeeping.
    if mem > memory::pool_largest().saturating_sub(64 << 10) {
        return Err("budget is larger than the AI memory pool's largest block (see 'mem')");
    }
    let id = SCHED.with(|s| {
        let id = s.next_id;
        let entry = s
            .jobs
            .iter_mut()
            .filter(|j| !j.state.active())
            .min_by_key(|j| j.id)
            .ok_or("job table is full")?;
        *entry = Job { id, kind, priority, mem, cpu_limit, credit: SAVED, state: JobState::Queued, user, held, ..Job::EMPTY };
        s.next_id += 1;
        Ok::<_, &'static str>(id)
    })?;
    wake_supervisor();
    Ok(id)
}

pub fn kill(id: u32) -> Result<(), &'static str> {
    SCHED.with(|s| {
        let index =
            s.jobs.iter().position(|j| j.id == id && j.state != JobState::Empty).ok_or("no such job")?;
        match s.jobs[index].state {
            JobState::Queued => s.jobs[index].state = JobState::Stopped,
            JobState::Running => {
                let slot = s.running_slot(index).ok_or("job is already ending")?;
                if s.tasks[slot].kernel_depth > 0 {
                    s.tasks[slot].kill = true;
                    // It may wait there for helpers that never end.
                    smp::stop_visits(slot);
                    // It stops when its call returns: wake it, if it sleeps there,
                    // as a program waiting for its next question does.
                    let task = &mut s.tasks[slot];
                    if task.state == TaskState::Blocked {
                        task.state = TaskState::Ready;
                    } else {
                        task.woken = true;
                    }
                } else {
                    s.finish(slot, JobState::Stopped, Text::EMPTY);
                }
            }
            _ => return Err("job has already finished"),
        }
        Ok(())
    })?;
    kick_idle();
    wake_supervisor();
    Ok(())
}

/// Wake a job that sleeps in `block_unless`.
pub fn wake_job(id: u32) {
    let slot = SCHED.with(|s| {
        let index = s.jobs.iter().position(|j| j.id == id && j.state == JobState::Running)?;
        s.running_slot(index)
    });
    if let Some(slot) = slot {
        wake(slot);
    }
}

/// Whether the job is queued or running.
pub fn is_active(id: u32) -> bool {
    SCHED.with(|s| s.jobs.iter().any(|j| j.id == id && j.state.active()))
}

pub fn state(id: u32) -> JobState {
    SCHED.with(|s| s.jobs.iter().find(|j| j.id == id).map_or(JobState::Empty, |j| j.state))
}

pub fn result(id: u32) -> Text {
    SCHED.with(|s| s.jobs.iter().find(|j| j.id == id).map_or(Text::EMPTY, |j| j.result))
}

/// Mark the running job as failed. It must not run any further.
pub fn fail_current(reason: fmt::Arguments) {
    let text = Text::new(reason);
    let current = current();
    SCHED.with(|s| s.finish(current, JobState::Failed, text));
}

/// Mark the running job as done with `result`. It must not run any further.
pub fn end_current(result: Text) {
    let current = current();
    SCHED.with(|s| s.finish(current, JobState::Done, result));
}

const GS_BASE: u32 = 0xC000_0101;

/// The running program's thread block, which it reads through GS.
pub fn set_gs(teb: u64) {
    // On the core that runs the task, which `switch` keeps up to date.
    cpu::without_irqs(|| {
        let current = current();
        SCHED.with(|s| s.tasks[current].gs = teb);
        // SAFETY: only programs read through GS, and an address outside a program's memory gives it
        // a fault.
        unsafe { cpu::wrmsr(GS_BASE, teb) };
    })
}

/// The running task is about to enter user mode; its interrupts land below `top`,
/// and its program has the page tables `tables`. Returns its job.
pub fn set_user_stack(top: usize, tables: u64) -> u32 {
    let current = current();
    SCHED.with(|s| {
        (s.tasks[current].user_top, s.tasks[current].tables) = (top, tables);
        s.jobs[s.tasks[current].job].id
    })
}

/// Job table, oldest first.
pub fn jobs() -> Vec<Job> {
    let mut list: Vec<Job> = Vec::with_capacity(history());
    SCHED.with(|s| {
        for (i, j) in s.jobs.iter().enumerate().filter(|(_, j)| j.state != JobState::Empty) {
            let mut j = *j;
            if let Some(t) = s.running_slot(i) {
                j.peak = memory::arena_peak(t - FIRST_JOB);
            }
            list.push(j);
        }
    });
    list.sort_unstable_by_key(|j| j.id);
    list
}

extern "C" fn job_main() -> ! {
    let current = current();
    let (id, kind) = SCHED.with(|s| {
        let j = &s.jobs[s.tasks[current].job];
        (j.id, j.kind)
    });
    let result = jobs::run(id, kind);
    SCHED.with(|s| s.finish(current, JobState::Done, result));
    stop_here()
}

/// Give up the CPU for good, after the current job was marked finished.
pub fn stop_here() -> ! {
    loop {
        yield_now();
    }
}

extern "C" fn supervisor() -> ! {
    loop {
        while SUPERVISOR_WORK.swap(false, Ordering::Relaxed) {
            while reap_one() {}
            let late = memory::kept_too_long();
            if late > 0 {
                log!("[memory] BUG: the kernel kept {late} pieces of memory longer than the job they came from");
            }
            restart_sessions();
            start_jobs();
        }
        block_unless(|| SUPERVISOR_WORK.load(Ordering::Relaxed));
    }
}

/// Start a crashed session again, with empty memory.
fn restart_sessions() {
    // SAFETY: `start_sessions` stored exactly such a function before the supervisor could run this.
    let entry: extern "C" fn() -> ! = unsafe { core::mem::transmute(SESSION_ENTRY.load(Ordering::Relaxed)) };
    for slot in first_session()..slots() {
        let stack = SCHED.with(|s| (s.tasks[slot].state == TaskState::Dead && off_cpu(slot)).then_some(s.tasks[slot].stack));
        if let Some(stack) = stack {
            memory::reset_arena(slot - FIRST_JOB);
            let reason = CRASHES.with(|c| c[slot - first_session()]).unwrap_or(Text::EMPTY);
            log!("[shell] restarted after: {}", reason.as_str());
            SCHED.with(|s| s.tasks[slot].prepare(stack, SESSION_STACK, entry));
        }
    }
}

/// Whether no core runs the task, or is still on its stack. A dead task can
/// still be on another core for a moment; `switched` wakes the supervisor then.
fn off_cpu(task: usize) -> bool {
    ON_CPU[task].load(Ordering::Acquire) == NO_CORE
}

/// Release the memory of one finished job.
fn reap_one() -> bool {
    let dead = SCHED.with(|s| {
        let t = (FIRST_JOB..first_session()).find(|&t| s.tasks[t].state == TaskState::Dead && off_cpu(t))?;
        let index = s.tasks[t].job;
        s.jobs[index].peak = memory::arena_peak(t - FIRST_JOB);
        Some((t, s.tasks[t].stack, s.jobs[index]))
    });
    let Some((slot, stack, job)) = dead else { return false };
    smp::abandon(slot);
    crate::windows::release(slot);
    memory::close_arena(slot - FIRST_JOB);
    // SAFETY: allocated with this layout, and the dead task has left its stack on every core
    // (`off_cpu`).
    unsafe { dealloc(stack, STACK_LAYOUT) };
    SCHED.with(|s| s.tasks[slot].state = TaskState::Free);
    log!("[job {}] {} {}", job.id, job.state.name(), job.result.as_str());
    if job.holds_alone {
        match crate::storage::settle(job.held) {
            Ok(0) | Err(_) => {}
            Ok(n) => log!("[job {}] {n} changes to files are held as {}: review, accept or discard {}", job.id, job.held, job.held),
        }
    }
    true
}

fn start_jobs() {
    let mut waiting: Vec<Waiting> = Vec::with_capacity(history());
    let slots = SCHED.with(|s| {
        for j in s.jobs.iter().filter(|j| j.state == JobState::Queued) {
            waiting.push(Waiting { id: j.id, priority: j.priority, mem: j.mem });
        }
        s.tasks[FIRST_JOB..].iter().filter(|t| t.state == TaskState::Free).count()
    });
    let pool = memory::pool_usage();
    for id in admit(&waiting, pool.size - pool.used, slots) {
        if !start(id) {
            // Free memory is fragmented. Retry when another job ends.
            break;
        }
        kick_idle();
    }
}

fn start(id: u32) -> bool {
    let found = SCHED.with(|s| {
        let index = s.jobs.iter().position(|j| j.id == id && j.state == JobState::Queued)?;
        Some((index, s.free_slot()?, s.jobs[index].mem))
    });
    let Some((index, slot, mem)) = found else { return false };
    let stack = new_stack();
    if stack.is_null() {
        return false;
    }
    if !memory::open_arena(slot - FIRST_JOB, mem) {
        // SAFETY: just allocated with this layout, and no task has it.
        unsafe { dealloc(stack, STACK_LAYOUT) };
        return false;
    }
    SCHED.with(|s| {
        s.jobs[index].state = JobState::Running;
        s.tasks[slot].job = index;
        s.tasks[slot].prepare(stack, STACK, job_main);
    });
    true
}
