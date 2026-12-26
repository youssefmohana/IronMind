//! The other processor cores.
//!
//! Every core runs tasks, see `sched`. What a helper core does when it has no
//! task is its idle task: it helps with math that a task shares, and sleeps when
//! there is none. A part of the math is never interrupted, so the task that
//! shares it never waits long for a helper that got a task of its own.

use crate::{cpu, interrupts, sched, user};
use alloc::alloc::{alloc, dealloc, Layout};
use core::arch::{asm, global_asm};
use core::hint::spin_loop;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::{Relaxed, SeqCst}};
use uefi::mem::memory_map::{MemoryMap, MemoryMapOwned, MemoryType};

const MAX_HELPERS: usize = 31;
const STACK: usize = 64 << 10;
/// How long a helper looks for more work before it sleeps. While a model
/// answers, matrix products come every few hundred microseconds, with longer
/// gaps for attention and between tokens; a wake-up costs more than a small
/// product, and in a virtual machine each one is a trip through the hypervisor.
const SPIN_US: u64 = 5000;

static HELPERS: AtomicU32 = AtomicU32::new(0);
/// Helpers that started in time, once start-up is over.
static STARTED: AtomicU32 = AtomicU32::new(0);
/// The end of each helper's stack.
static STACKS: [AtomicUsize; MAX_HELPERS] = [const { AtomicUsize::new(0) }; MAX_HELPERS];
/// The scheduler is ready: helpers may start their timers and run tasks.
static JOIN: AtomicBool = AtomicBool::new(false);

// A helper arrives here in 64-bit mode, without a stack.
global_asm!(
    r#"
.globl rustos_helper_entry
rustos_helper_entry:
    mov eax, 1
    lock xadd dword ptr [rip + {count}], eax
    cmp eax, {max}
    jb 3f
2:
    cli
    hlt
    jmp 2b
3:
    lea ecx, [rax + 1]
    lea rdx, [rip + {stacks}]
    mov rsp, qword ptr [rdx + rax * 8]
    sub rsp, 32
    call {main}
"#,
    count = sym HELPERS,
    max = const MAX_HELPERS,
    stacks = sym STACKS,
    main = sym helper,
);

extern "C" {
    fn rustos_helper_entry();
}

/// A free page below 640 KB, where a starting core can run 16-bit code.
pub fn find_page(map: &MemoryMapOwned) -> Option<usize> {
    map.entries()
        .filter(|d| d.ty == MemoryType::CONVENTIONAL)
        .map(|d| ((d.phys_start as usize).max(0x1000), d.phys_start as usize + d.page_count as usize * 4096))
        .find(|&(start, end)| start + 4096 <= end.min(0xA0000))
        .map(|(start, _)| start)
}

/// Start all other cores. Returns how many there are.
pub fn start(page: Option<usize>) -> u32 {
    let Some(page) = page else { return 0 };
    let (cr0, cr3, cr4): (u64, u64, u64);
    let mut gdt = [0u8; 10];
    // SAFETY: only reads this core's settings; the last goes into ten bytes, as the processor
    // wants.
    unsafe {
        asm!("mov {}, cr0", "mov {}, cr3", "mov {}, cr4", out(reg) cr0, out(reg) cr3, out(reg) cr4);
        asm!("sgdt [{}]", in(reg) &mut gdt);
    }
    let efer = cpu::efer();
    // The 16-bit code below can only load 32-bit addresses.
    if cr3 >> 32 != 0 || gdt[6..] != [0; 4] {
        return 0;
    }
    // SAFETY: 4096 is a power of two and STACK a multiple of it.
    let layout = unsafe { Layout::from_size_align_unchecked(STACK, 4096) };
    // One for each core there could be. Those that no core takes are freed below.
    for end in &STACKS {
        // SAFETY: the size is not zero.
        let stack = unsafe { alloc(layout) };
        if stack.is_null() {
            return 0;
        }
        end.store(stack as usize + STACK, SeqCst);
    }

    // The first steps of a core, from 16-bit to 64-bit mode with the settings of
    // this core. Data follows at offset 0x80: the GDT pointer, then the target.
    const GDT: u8 = 0x80;
    const FAR: u8 = 0x90;
    const LONG: usize = 0x60;
    let mut code = [0u8; 0xA0];
    let mut at = 0;
    let mut put = |bytes: &[u8]| {
        code[at..at + bytes.len()].copy_from_slice(bytes);
        at += bytes.len();
    };
    put(&[0xFA, 0x8C, 0xC8, 0x8E, 0xD8]); // cli; mov ax, cs; mov ds, ax
    put(&[0x66, 0x0F, 0x01, 0x16, GDT, 0]); // lgdt [GDT]
    let mut load = |value: u32, then: &[u8]| {
        put(&[0x66, 0xB8]); // mov eax, value
        put(&value.to_le_bytes());
        put(then);
    };
    // Without PCIDE and CET, which cannot be on yet.
    load(cr4 as u32 & !(1 << 17 | 1 << 23), &[0x0F, 0x22, 0xE0]);
    load(cr3 as u32, &[0x0F, 0x22, 0xD8]);
    // mov ecx, EFER; xor edx, edx; wrmsr
    load(efer as u32 & !(1 << 10), &[0x66, 0xB9, 0x80, 0, 0, 0xC0, 0x66, 0x31, 0xD2, 0x0F, 0x30]);
    load(cr0 as u32, &[0x0F, 0x22, 0xC0]);
    put(&[0x66, 0xFF, 0x2E, FAR, 0]); // jmp far [FAR]
    assert!(at <= LONG);
    code[LONG..LONG + 2].copy_from_slice(&[0x48, 0xB8]); // mov rax, entry; jmp rax
    code[LONG + 2..LONG + 10].copy_from_slice(&(rustos_helper_entry as *const () as u64).to_le_bytes());
    code[LONG + 10..LONG + 12].copy_from_slice(&[0xFF, 0xE0]);
    code[GDT as usize..GDT as usize + 6].copy_from_slice(&gdt[..6]);
    code[FAR as usize..FAR as usize + 4].copy_from_slice(&((page + LONG) as u32).to_le_bytes());
    code[FAR as usize + 4..FAR as usize + 6].copy_from_slice(&interrupts::segments().0.to_le_bytes());
    // SAFETY: `find_page` took this page from the firmware's list of free memory, and it holds 4096
    // bytes.
    unsafe { core::ptr::copy_nonoverlapping(code.as_ptr(), page as *mut u8, code.len()) };

    let pause = |us| {
        let start = cpu::tsc();
        while cpu::micros_since(start) < us {
            spin_loop();
        }
    };
    const ALL_OTHERS: u32 = 0xC4000;
    interrupts::send(ALL_OTHERS | 0x500); // reset
    pause(10_000);
    for _ in 0..2 {
        interrupts::send(ALL_OTHERS | 0x600 | (page >> 12) as u32); // start at `page`
        pause(1_000);
    }
    // They count themselves. Stop waiting once no more arrive.
    let mut seen = 0;
    loop {
        pause(20_000);
        let now = HELPERS.load(SeqCst);
        if now == seen {
            break;
        }
        seen = now;
    }
    // Late ones see that the list is closed.
    let taken = HELPERS.fetch_add(MAX_HELPERS as u32, SeqCst) as usize;
    for end in STACKS.iter().skip(taken) {
        // SAFETY: allocated above with this layout. The list is closed, so no core will take this
        // one.
        unsafe { dealloc((end.load(SeqCst) - STACK) as *mut u8, layout) };
    }
    let count = seen.min(MAX_HELPERS as u32);
    STARTED.store(count, SeqCst);
    if count > 0 {
        ai::parallel::set_runner(run);
    }
    count
}

// One piece of shared work at a time. `OPEN` holds its number while helpers may
// take parts, else 0. The other fields only change while it is 0 and `ACTIVE` is 0.
static OPEN: AtomicU64 = AtomicU64::new(0);
static NEXT: AtomicUsize = AtomicUsize::new(0);
static PARTS: AtomicUsize = AtomicUsize::new(0);
static WORK: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];
/// Helpers that are, or may be, working on a part.
static ACTIVE: AtomicU32 = AtomicU32::new(0);
/// A bit for each helper core that sleeps and needs a wake-up to join shared work.
static ASLEEP: AtomicU32 = AtomicU32::new(0);
/// The task whose work it is, plus 1. 0 when there is none.
static OWNER: AtomicUsize = AtomicUsize::new(0);
static COUNT: AtomicU64 = AtomicU64::new(0);

type Work<'a> = &'a (dyn Fn(usize) + Sync);

/// Do `work(0)` to `work(parts - 1)`, spread over the cores.
fn run(parts: usize, work: Work, beside: &mut dyn FnMut()) {
    let me = sched::current() + 1;
    if OWNER.compare_exchange(0, me, SeqCst, SeqCst).is_err() {
        // Another task was interrupted in the middle of its work.
        beside();
        return (0..parts).for_each(work);
    }
    // SAFETY: the reference is only used until `close` returns, or `abandon` if
    // this task is stopped halfway.
    let raw: [usize; 2] = unsafe { core::mem::transmute(work) };
    WORK[0].store(raw[0], SeqCst);
    WORK[1].store(raw[1], SeqCst);
    PARTS.store(parts, SeqCst);
    NEXT.store(0, SeqCst);
    OPEN.store(COUNT.fetch_add(1, SeqCst) + 1, SeqCst);
    // Wake-ups are slow under virtualization, so only send them when needed.
    if ASLEEP.load(SeqCst) != 0 {
        interrupts::wake_others();
    }
    beside();
    loop {
        let i = NEXT.fetch_add(1, SeqCst);
        if i >= parts {
            break;
        }
        work(i);
    }
    close();
    OWNER.store(0, SeqCst);
}

/// No helper touches the work any more after this.
fn close() {
    OPEN.store(0, SeqCst);
    while ACTIVE.load(SeqCst) > 0 {
        spin_loop();
    }
}

/// `core` switches from its idle task to another one. It may have slept: without
/// this it would count as asleep until that task ends, and all shared work until
/// then would send every core a wake-up, which a virtual machine pays dearly for.
pub fn got_task(core: usize) {
    if ASLEEP.load(Relaxed) & 1 << core != 0 {
        ASLEEP.fetch_and(!(1 << core), SeqCst);
    }
}

/// Processor cores, this one included.
pub fn cores() -> u32 {
    STARTED.load(SeqCst) + 1
}

/// Take back the work of a task that was stopped. Call before its memory is freed.
pub fn abandon(task: usize) {
    if OWNER.load(SeqCst) == task + 1 {
        // Helpers on a visit to its program come back at their next tick.
        ABORT.store(true, SeqCst);
        close();
        ABORT.store(false, SeqCst);
        OWNER.store(0, SeqCst);
    }
}

/// A program's shared work: each helper that joins runs `entry(argument)` in
/// ring 3 on its own stack, and the program hands out the parts itself.
static VISIT: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];
static VISIT_JOB: AtomicU32 = AtomicU32::new(0);
/// Why a visit ended badly, for the owner: 0, or `FAULT + vector`, or `CALLED`,
/// `TOO_LONG`, `STOPPED`.
static FAILED: AtomicU64 = AtomicU64::new(0);
static ABORT: AtomicBool = AtomicBool::new(false);
/// The task, plus 1, whose helpers must come back because its job was killed, or 0.
static STOP: AtomicUsize = AtomicUsize::new(0);
static VISIT_START: [AtomicU64; MAX_HELPERS + 1] = [const { AtomicU64::new(0) }; MAX_HELPERS + 1];
pub const DONE: u64 = 1;
pub const FAULT: u64 = 0x100;
pub const CALLED: u64 = 2;
pub const TOO_LONG: u64 = 3;
pub const STOPPED: u64 = 4;
/// A visit's longest time. Parts of one product take milliseconds; a program
/// that loops in its part loses its job, and the helper comes back.
const VISIT_US: u64 = 10_000_000;

/// Open shared work for the current task's program, `stack` bytes of stack per
/// core starting at `stacks`, core n's at the top of the nth. False if another
/// task shares work now: then the program does all of it itself.
pub fn share_program(job: u32, tables: u64, entry: u64, argument: u64, stacks: u64, stack: u64) -> bool {
    let me = sched::current() + 1;
    if STARTED.load(SeqCst) == 0 || OWNER.compare_exchange(0, me, SeqCst, SeqCst).is_err() {
        return false;
    }
    for (slot, v) in VISIT.iter().zip([entry, argument, stacks, stack, tables]) {
        slot.store(v, SeqCst);
    }
    VISIT_JOB.store(job, SeqCst);
    STOP.store(0, SeqCst);
    FAILED.store(0, SeqCst);
    let work: Work<'static> = &visit_part;
    // SAFETY: a reference to a trait object is two words, which only `help` puts together again.
    // `visit_part` is a function, so it lives for ever.
    let raw: [usize; 2] = unsafe { core::mem::transmute(work) };
    WORK[0].store(raw[0], SeqCst);
    WORK[1].store(raw[1], SeqCst);
    // One visit per helper; each takes parts until the program has none left.
    PARTS.store(STARTED.load(SeqCst) as usize, SeqCst);
    NEXT.store(0, SeqCst);
    OPEN.store(COUNT.fetch_add(1, SeqCst) + 1, SeqCst);
    if ASLEEP.load(SeqCst) != 0 {
        interrupts::wake_others();
    }
    true
}

/// Close the current task's shared work once every visit is over. Returns why
/// one ended badly, or 0.
pub fn finish_program() -> u64 {
    if OWNER.load(SeqCst) != sched::current() + 1 {
        return 0;
    }
    close();
    OWNER.store(0, SeqCst);
    FAILED.swap(0, SeqCst)
}

fn visit_part(_: usize) {
    let core = cpu::core();
    let [entry, argument, stacks, stack, tables] = VISIT.each_ref().map(|v| v.load(SeqCst));
    let top = stacks + (core as u64 + 1) * stack;
    VISIT_START[core].store(cpu::tsc(), SeqCst);
    // As if called: 32 bytes of shadow space and a return address.
    let why = user::visit(VISIT_JOB.load(SeqCst), tables, entry, argument, top - 40);
    if why != DONE {
        let _ = FAILED.compare_exchange(0, why, SeqCst, SeqCst);
    }
}

/// End the visits to `task`'s program at the helpers' next tick.
pub fn stop_visits(task: usize) {
    STOP.store(task + 1, SeqCst);
}

/// The job whose program this core visits.
pub fn visited() -> u32 {
    VISIT_JOB.load(Relaxed)
}

/// For a tick or other interrupt on a core on a visit: whether to end it now.
pub fn visit_over() -> Option<u64> {
    let owner = OWNER.load(SeqCst);
    if ABORT.load(SeqCst) || owner != 0 && owner == STOP.load(SeqCst) {
        return Some(STOPPED);
    }
    (cpu::micros_since(VISIT_START[cpu::core()].load(SeqCst)) > VISIT_US).then_some(TOO_LONG)
}

/// Let the helpers run tasks. Call once the scheduler and user mode are set up.
pub fn join() {
    JOIN.store(true, SeqCst);
}

/// Runs on every helper; `core` counts from 1. Becomes the core's idle task.
/// Interrupts are off, except for moments in which the timer may switch to a task.
extern "win64" fn helper(core: u32) -> ! {
    let core = core as usize;
    cpu::set_core(core);
    cpu::init_fp();
    interrupts::init_helper(core);
    while !JOIN.load(SeqCst) {
        spin_loop();
    }
    user::init_core(core);
    interrupts::start_core_timer(core);
    let mut done = 0;
    let mut idle_since = cpu::tsc();
    loop {
        let open = OPEN.load(SeqCst);
        if open != 0 && open != done {
            // Announce first, then check again: `close` waits for everyone who
            // was announced before it closed.
            ACTIVE.fetch_add(1, SeqCst);
            if OPEN.load(SeqCst) == open {
                // The work may be on a program's memory, as when a model is read into it.
                cpu::open_programs();
                help(open);
                done = open;
            }
            ACTIVE.fetch_sub(1, SeqCst);
            idle_since = cpu::tsc();
        } else if cpu::micros_since(idle_since) > SPIN_US && !crate::memory::clear_one() {
            // A guard left up would slow the thread that shares this core.
            crate::user::kernel_runs_next();
            ASLEEP.fetch_or(1 << core, SeqCst);
            // Work that is opened from here on sends a wake-up, which stays
            // pending until interrupts are on.
            if matches!(OPEN.load(SeqCst), n if n == 0 || n == done) {
                // SAFETY: the core sleeps until an interrupt; all it holds is kept by the handlers.
                unsafe { asm!("sti", "hlt", "cli", options(nostack)) };
            }
            // `idle_since` stays: a mere tick must not make an idle core spin again.
            ASLEEP.fetch_and(!(1 << core), SeqCst);
        } else {
            // A tick that came meanwhile may switch to a task here: `sti` lets
            // interrupts in only after the next instruction.
            // SAFETY: as above.
            unsafe { asm!("sti", "nop", "cli", options(nostack)) };
            spin_loop();
        }
    }
}

fn help(open: u64) {
    let raw = [WORK[0].load(SeqCst), WORK[1].load(SeqCst)];
    // SAFETY: the work is open and this helper is announced, so its owner keeps
    // it alive until this helper is done.
    let work: Work = unsafe { core::mem::transmute(raw) };
    let parts = PARTS.load(SeqCst);
    while OPEN.load(SeqCst) == open {
        let i = NEXT.fetch_add(1, SeqCst);
        if i >= parts {
            break;
        }
        work(i);
    }
}
