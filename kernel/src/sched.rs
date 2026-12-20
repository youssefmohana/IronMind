//! Tasks and AI jobs.
//!
//! The kernel tasks are the serial console, the supervisor (admits jobs and cleans up
//! after them), the desktop, and an idle task. Every AI job runs in its own task, and
//! so does each shell session. The timer preempts jobs and sessions, so neither a
//! busy nor a stuck one can block the rest. Like a job, a session has its own
//! memory, and a crash only restarts it.

use crate::cpu::{self, FpState, Global};
use crate::interrupts::{segments, yield_now, Frame};
use crate::{jobs, log, memory, smp};
use ai::admit::{admit, Priority, Waiting};
use alloc::alloc::{alloc, dealloc, Layout};
use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::fmt::{self, Write};
use core::mem::size_of;
use core::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, AtomicUsize, Ordering};

pub const SHELL: usize = 0;
const SUPERVISOR: usize = 1;
const IDLE: usize = 2;
pub const DESKTOP: usize = 3;
const FIRST_JOB: usize = 4;
/// Shell sessions, see `session`.
pub const SESSIONS: usize = 2;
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
    pub peak: usize,
    pub result: Text,
    /// Whose rights the job has: the user who started it.
    pub user: u16,
}

impl Job {
    const EMPTY: Job = Job {
        id: 0,
        kind: jobs::Kind::Spin,
        priority: Priority::Low,
        mem: 0,
        state: JobState::Empty,
        cpu_ticks: 0,
        peak: 0,
        result: Text::EMPTY,
        user: 0,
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
    /// The job is running kernel code and must not be stopped right now.
    in_kernel: bool,
    /// Stop the job as soon as it leaves the kernel.
    kill: bool,
    /// Tick at which a blocked task wakes by itself, or 0.
    wake_at: u64,
    fp: FpState,
    /// For a program in user mode: the kernel stack its interrupts land on.
    user_top: usize,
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
        in_kernel: false,
        kill: false,
        wake_at: 0,
        fp: FpState::new(),
        user_top: 0,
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
        unsafe {
            (stack as *mut u64).write(CANARY);
            (self.rsp as *mut Frame).write(frame);
        }
        self.stack = stack;
        self.fp = FpState::new();
        self.quantum = 0;
        self.in_kernel = false;
        self.kill = false;
        self.wake_at = 0;
        self.user_top = 0;
        self.gs = 0;
        self.state = TaskState::Ready;
    }
}

struct Sched {
    tasks: Vec<Task>,
    jobs: Vec<Job>,
    next_id: u32,
    last_job: usize,
}

static SCHED: Global<Sched> = Global::new(Sched {
    tasks: Vec::new(),
    jobs: Vec::new(),
    next_id: 1,
    last_job: FIRST_JOB,
});
static CURRENT: AtomicUsize = AtomicUsize::new(SHELL);
static TICKS: AtomicU64 = AtomicU64::new(0);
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
    unsafe { alloc(STACK_LAYOUT) }
}

/// Number of the running task.
pub fn current() -> usize {
    CURRENT.load(Ordering::Relaxed)
}

/// Timer ticks since boot.
pub fn ticks() -> u64 {
    TICKS.load(Ordering::Relaxed)
}
pub fn idle_ticks() -> u64 {
    IDLE_TICKS.load(Ordering::Relaxed)
}

/// The code that called this becomes the shell task.
pub fn init(desktop: Option<extern "C" fn() -> !>) {
    let (a, b, c) = (new_stack(), new_stack(), new_stack());
    assert!(!a.is_null() && !b.is_null() && !c.is_null());
    // Built outside the lock, on the kernel heap: no job runs yet.
    let tasks: Vec<Task> = (0..slots()).map(|_| Task::FREE).collect();
    let jobs = alloc::vec![Job::EMPTY; history()];
    crate::windows::init(slots());
    crate::apps::init(memory::max_jobs());
    SCHED.with(|s| {
        s.tasks = tasks;
        s.jobs = jobs;
        s.tasks[SHELL].state = TaskState::Ready;
        s.tasks[SUPERVISOR].prepare(a, STACK, supervisor);
        s.tasks[IDLE].prepare(b, STACK, idle);
        if let Some(entry) = desktop {
            s.tasks[DESKTOP].prepare(c, STACK, entry);
        }
    });
}

/// Start the shell sessions. Each has its own memory, see `memory::session_size`.
pub fn start_sessions(entry: extern "C" fn() -> !) {
    SESSION_ENTRY.store(entry as usize, Ordering::Relaxed);
    for slot in first_session()..slots() {
        let stack = unsafe { alloc(SESSION_LAYOUT) };
        assert!(!stack.is_null(), "no memory for the shell");
        SCHED.with(|s| s.tasks[slot].prepare(stack, SESSION_STACK, entry));
    }
}

/// The session that is running, if one is.
pub fn current_session() -> Option<usize> {
    CURRENT.load(Ordering::Relaxed).checked_sub(first_session()).filter(|&n| n < SESSIONS)
}

/// The user of each shell session. Root at first, see `users`.
static SESSION_USERS: [AtomicU16; SESSIONS] = [AtomicU16::new(0), AtomicU16::new(0)];

pub fn set_session_user(n: usize, user: u16) {
    SESSION_USERS[n].store(user, Ordering::Relaxed);
}

pub fn session_user(n: usize) -> u16 {
    SESSION_USERS[n].load(Ordering::Relaxed)
}

/// Whose rights the current task has: its session's or its job's user. The
/// desktop acts for the user of the window's session, the rest of the kernel as root.
pub fn current_user() -> u16 {
    let current = CURRENT.load(Ordering::Relaxed);
    match current {
        DESKTOP => session_user(crate::session::WINDOW),
        t if (first_session()..slots()).contains(&t) => session_user(t - first_session()),
        t if (FIRST_JOB..first_session()).contains(&t) => SCHED.with(|s| s.jobs[s.tasks[t].job].user),
        _ => 0,
    }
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
            s.last_job = slot;
        }
    });
}

/// Sleep for a number of ticks, or until woken.
pub fn sleep(ticks: u64) {
    let current = CURRENT.load(Ordering::Relaxed);
    cpu::without_irqs(|| {
        SCHED.with(|s| {
            s.tasks[current].wake_at = TICKS.load(Ordering::Relaxed) + ticks.max(1);
            s.tasks[current].state = TaskState::Blocked;
        })
    });
    yield_now();
    SCHED.with(|s| s.tasks[current].wake_at = 0);
}

/// Whether a fault right now is a job's own. Call only if the interrupted code
/// had interrupts on, which means that no kernel lock is held.
pub fn job_at_fault() -> bool {
    let current = CURRENT.load(Ordering::Relaxed);
    current >= FIRST_JOB && SCHED.with(|s| !s.tasks[current].in_kernel)
}

/// Run `f` on behalf of the current task as kernel code. Its allocations come
/// from the kernel heap and not from the job's budget, and the job cannot be
/// stopped halfway. Kernel tasks run `f` as it is.
pub fn kernel_call<R>(f: impl FnOnce() -> R) -> R {
    let current = CURRENT.load(Ordering::Relaxed);
    if current < FIRST_JOB {
        return f();
    }
    SCHED.with(|s| {
        s.tasks[current].in_kernel = true;
        memory::set_current(memory::NO_ARENA);
    });
    let r = f();
    let killed = SCHED.with(|s| {
        s.tasks[current].in_kernel = false;
        memory::set_current(current - FIRST_JOB);
        if s.tasks[current].kill {
            s.finish(current, JobState::Stopped, Text::EMPTY);
        }
        s.tasks[current].kill
    });
    if killed {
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
unsafe impl<T: Send> Sync for Mutex<T> {}

impl<T> Mutex<T> {
    pub const fn new(value: T) -> Self {
        Mutex { state: Global::new((false, 0)), value: UnsafeCell::new(value) }
    }

    pub fn with<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        let current = CURRENT.load(Ordering::Relaxed);
        loop {
            let taken = self.state.with(|(locked, waiting)| {
                if *locked {
                    *waiting |= 1u64 << current;
                    // Sleep before anyone can unlock, so that no wake-up is missed.
                    SCHED.with(|s| s.tasks[current].state = TaskState::Blocked);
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
        let r = f(unsafe { &mut *self.value.get() });
        let waiting = self.state.with(|s| core::mem::replace(s, (false, 0)).1);
        for task in (0..slots()).filter(|t| waiting >> t & 1 == 1) {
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
    let current = CURRENT.load(Ordering::Relaxed);
    if tick {
        let now = TICKS.fetch_add(1, Ordering::Relaxed) + 1;
        IDLE_TICKS.fetch_add((current == IDLE) as u64, Ordering::Relaxed);
        SCHED.with(|s| {
            for t in s.tasks.iter_mut().filter(|t| t.wake_at != 0 && t.wake_at <= now) {
                t.wake_at = 0;
                if t.state == TaskState::Blocked {
                    t.state = TaskState::Ready;
                }
            }
        });
    }
    if current >= FIRST_JOB {
        let stack = SCHED.with(|s| s.tasks[current].stack);
        if unsafe { (stack as *const u64).read() } != CANARY {
            // The overflow may have damaged neighbouring kernel memory.
            let (rsp, rip) = (frame.rsp, frame.rip);
            crate::fatal(format_args!("a job overflowed its stack: rsp {rsp:#x} rip {rip:#x}, stack {:#x}..{:#x}", stack as usize, stack as usize + STACK));
        }
    }
    SCHED.with(|s| {
        s.tasks[current].rsp = frame as *mut Frame as usize;
        if tick && current >= FIRST_JOB {
            if current < first_session() {
                s.jobs[s.tasks[current].job].cpu_ticks += 1;
            }
            s.tasks[current].quantum = s.tasks[current].quantum.saturating_sub(1);
        }
        let next = s.pick();
        if next >= FIRST_JOB && s.tasks[next].quantum == 0 {
            s.tasks[next].quantum = if next >= first_session() {
                Priority::Normal.quantum()
            } else {
                s.jobs[s.tasks[next].job].priority.quantum()
            };
            s.last_job = next;
        }
        if next != current {
            let from = &raw mut s.tasks[current].fp;
            let to = &raw const s.tasks[next].fp;
            unsafe { cpu::switch_fp(from, to) };
            CURRENT.store(next, Ordering::Relaxed);
            if s.tasks[next].gs != s.tasks[current].gs {
                // The kernel never uses GS, so only programs see the change.
                unsafe { cpu::wrmsr(GS_BASE, s.tasks[next].gs) };
            }
            if s.tasks[next].user_top != 0 {
                crate::user::set_kernel_stack(s.tasks[next].user_top);
            }
            let arena = next >= FIRST_JOB && !s.tasks[next].in_kernel;
            memory::set_current(if arena { next - FIRST_JOB } else { memory::NO_ARENA });
        }
        s.tasks[next].rsp
    })
}

impl Sched {
    /// Kernel tasks first, then jobs and sessions in turn.
    fn pick(&self) -> usize {
        for t in [SUPERVISOR, SHELL, DESKTOP] {
            if self.tasks[t].state == TaskState::Ready {
                return t;
            }
        }
        // Finish the current slice, including one that a kernel task interrupted.
        let last = self.last_job;
        if self.tasks[last].state == TaskState::Ready && self.tasks[last].quantum > 0 {
            return last;
        }
        let turns = slots() - FIRST_JOB;
        (1..=turns)
            .map(|i| FIRST_JOB + (last - FIRST_JOB + i) % turns)
            .find(|&t| self.tasks[t].state == TaskState::Ready)
            .unwrap_or(IDLE)
    }

    /// Mark a task dead and wake the supervisor to clean up, in one step: a dead
    /// task never runs again, so waking the supervisor after this, from the task
    /// itself, is lost if a timer tick comes in between.
    fn finish(&mut self, slot: usize, state: JobState, result: Text) {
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
    SCHED.with(|s| {
        if s.tasks[task].state == TaskState::Blocked {
            s.tasks[task].state = TaskState::Ready;
        }
    });
}

/// Sleep until woken, unless `ready` already holds.
pub fn block_unless(ready: impl Fn() -> bool) {
    cpu::without_irqs(|| {
        if !ready() {
            SCHED.with(|s| s.tasks[CURRENT.load(Ordering::Relaxed)].state = TaskState::Blocked);
        }
    });
    yield_now();
}

fn wake_supervisor() {
    SUPERVISOR_WORK.store(true, Ordering::Relaxed);
    wake(SUPERVISOR);
}

pub fn submit(kind: jobs::Kind, priority: Priority, mem: usize) -> Result<u32, &'static str> {
    let user = current_user();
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
        *entry = Job { id, kind, priority, mem, state: JobState::Queued, user, ..Job::EMPTY };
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
                if s.tasks[slot].in_kernel {
                    s.tasks[slot].kill = true;
                } else {
                    s.finish(slot, JobState::Stopped, Text::EMPTY);
                }
            }
            _ => return Err("job has already finished"),
        }
        Ok(())
    })?;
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

pub fn result(id: u32) -> Text {
    SCHED.with(|s| s.jobs.iter().find(|j| j.id == id).map_or(Text::EMPTY, |j| j.result))
}

/// Mark the running job as failed. It must not run any further.
pub fn fail_current(reason: fmt::Arguments) {
    let text = Text::new(reason);
    SCHED.with(|s| s.finish(CURRENT.load(Ordering::Relaxed), JobState::Failed, text));
}

/// Mark the running job as done with `result`. It must not run any further.
pub fn end_current(result: Text) {
    SCHED.with(|s| s.finish(CURRENT.load(Ordering::Relaxed), JobState::Done, result));
}

const GS_BASE: u32 = 0xC000_0101;

/// The running program's thread block, which it reads through GS.
pub fn set_gs(teb: u64) {
    SCHED.with(|s| s.tasks[CURRENT.load(Ordering::Relaxed)].gs = teb);
    unsafe { cpu::wrmsr(GS_BASE, teb) };
}

/// The running task is about to enter user mode; its interrupts land below `top`.
pub fn set_user_stack(top: usize) {
    SCHED.with(|s| s.tasks[CURRENT.load(Ordering::Relaxed)].user_top = top);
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
    let (id, kind) = SCHED.with(|s| {
        let j = &s.jobs[s.tasks[CURRENT.load(Ordering::Relaxed)].job];
        (j.id, j.kind)
    });
    let result = jobs::run(id, kind);
    SCHED.with(|s| s.finish(CURRENT.load(Ordering::Relaxed), JobState::Done, result));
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
            restart_sessions();
            start_jobs();
        }
        block_unless(|| SUPERVISOR_WORK.load(Ordering::Relaxed));
    }
}

/// Start a crashed session again, with empty memory.
fn restart_sessions() {
    let entry: extern "C" fn() -> ! = unsafe { core::mem::transmute(SESSION_ENTRY.load(Ordering::Relaxed)) };
    for slot in first_session()..slots() {
        let stack = SCHED.with(|s| (s.tasks[slot].state == TaskState::Dead).then_some(s.tasks[slot].stack));
        if let Some(stack) = stack {
            memory::reset_arena(slot - FIRST_JOB);
            let reason = CRASHES.with(|c| c[slot - first_session()]).unwrap_or(Text::EMPTY);
            log!("[shell] restarted after: {}", reason.as_str());
            SCHED.with(|s| s.tasks[slot].prepare(stack, SESSION_STACK, entry));
        }
    }
}

/// Release the memory of one finished job.
fn reap_one() -> bool {
    let dead = SCHED.with(|s| {
        let t = (FIRST_JOB..first_session()).find(|&t| s.tasks[t].state == TaskState::Dead)?;
        let index = s.tasks[t].job;
        s.jobs[index].peak = memory::arena_peak(t - FIRST_JOB);
        Some((t, s.tasks[t].stack, s.jobs[index]))
    });
    let Some((slot, stack, job)) = dead else { return false };
    smp::abandon(slot);
    crate::windows::release(slot);
    memory::close_arena(slot - FIRST_JOB);
    unsafe { dealloc(stack, STACK_LAYOUT) };
    SCHED.with(|s| s.tasks[slot].state = TaskState::Free);
    log!("[job {}] {} {}", job.id, job.state.name(), job.result.as_str());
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
