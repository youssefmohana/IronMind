//! Interrupt table and timer.

use crate::cpu::{self, inb, outb, rdmsr, wrmsr, Global, MAX_CORES};
#[cfg(feature = "desktop")]
use crate::desktop;
use crate::{input, sched, user};
use core::arch::{asm, global_asm};
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

pub const TICKS_PER_SECOND: u32 = 100;
const NMI: u64 = 2;
const TIMER: u64 = 32;
const YIELD: u64 = 33;
const SPURIOUS: u64 = 34;
/// From another core: pick a task again.
const RESCHEDULE: u64 = 37;
/// From another core: page tables changed.
const FLUSH: u64 = 38;
const UNEXPECTED: usize = 39;

/// Registers saved on a task's stack when it is interrupted.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Frame {
    pub regs: [u64; 15],
    pub vector: u64,
    pub error: u64,
    pub rip: u64,
    pub cs: u64,
    pub rflags: u64,
    pub rsp: u64,
    pub ss: u64,
}

// One 16-byte stub per vector. Each leaves (vector, error code) on the stack.
// The CPU pushes an error code itself for some exceptions, the others push zero.
// `interrupt` returns the stack pointer of the task to resume.
global_asm!(
    r#"
.balign 16
.globl interrupt_stubs
interrupt_stubs:
.macro STUB n
.balign 16
.if (\n == 8) || (\n == 10) || (\n == 11) || (\n == 12) || (\n == 13) || (\n == 14) || (\n == 17) || (\n == 21) || (\n == 29) || (\n == 30)
.else
    push 0
.endif
    push \n
    jmp interrupt_common
.endm
.irp n,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31,32,33,34,35,36,37,38,39
    STUB \n
.endr

interrupt_common:
    push rax
    push rbx
    push rcx
    push rdx
    push rsi
    push rdi
    push rbp
    push r8
    push r9
    push r10
    push r11
    push r12
    push r13
    push r14
    push r15
    cld
    mov rcx, rsp
    sub rsp, 32
    call {handler}
    mov rsp, rax
    # Only now is the task that was interrupted off this core's stack, so only
    # now may another core run it. The frame is 16-byte aligned.
    sub rsp, 32
    call {switched}
    add rsp, 32
    pop r15
    pop r14
    pop r13
    pop r12
    pop r11
    pop r10
    pop r9
    pop r8
    pop rbp
    pop rdi
    pop rsi
    pop rdx
    pop rcx
    pop rbx
    pop rax
    add rsp, 16
    iretq
"#,
    handler = sym interrupt,
    switched = sym sched::switched,
);

extern "C" {
    fn interrupt_stubs();
}

extern "win64" fn interrupt(frame: &mut Frame) -> usize {
    if user::visiting(frame) {
        return visit_interrupt(frame);
    }
    match frame.vector {
        TIMER => {
            apic_write(0xB0, 0);
            if cpu::core() == 0 {
                input::poll();
                #[cfg(feature = "desktop")]
                if desktop::due() {
                    sched::wake(sched::DESKTOP);
                }
            }
            sched::switch(frame, true)
        }
        YIELD => sched::switch(frame, false),
        RESCHEDULE => {
            apic_write(0xB0, 0);
            sched::switch(frame, false)
        }
        FLUSH => {
            apic_write(0xB0, 0);
            serve_flush();
            frame as *mut Frame as usize
        }
        NMI if HALTING.load(Ordering::Relaxed) => cpu::halt(),
        SPURIOUS => frame as *mut Frame as usize,
        user::GATE if frame.cs & 3 == 3 => crate::windows::call(frame),
        v if v < 32 => exception(frame),
        _ => {
            apic_write(0xB0, 0);
            frame as *mut Frame as usize
        }
    }
}

/// An interrupt while this helper runs part of a program's shared work in ring
/// 3. The helper's own task is not switched: the visit ends, or goes on.
fn visit_interrupt(frame: &mut Frame) -> usize {
    use crate::smp;
    match frame.vector {
        NMI if HALTING.load(Ordering::Relaxed) => cpu::halt(),
        // The program's helper entry calls the kernel once, when it is done.
        user::GATE => user::leave(frame, if frame.regs[14] == crate::windows::DONE { smp::DONE } else { smp::CALLED }),
        v if v >= 32 => {
            if v == FLUSH {
                serve_flush();
            }
            if v != SPURIOUS {
                apic_write(0xB0, 0);
            }
            match smp::visit_over() {
                Some(why) => user::leave(frame, why),
                None => frame as *mut Frame as usize,
            }
        }
        v => user::leave(frame, smp::FAULT + v),
    }
}

fn exception(frame: &mut Frame) -> usize {
    let name = match frame.vector {
        0 => "divide error",
        6 => "invalid instruction",
        8 => "double fault",
        13 => "protection fault",
        14 => "page fault",
        _ => "CPU exception",
    };
    // A fault while interrupts were off happened inside the kernel itself.
    let address: u64;
    unsafe { asm!("mov {}, cr2", out(reg) address) };
    if frame.cs & 3 == 3 || frame.rflags & 0x200 != 0 && sched::job_at_fault() {
        // For a page fault, also the address it reached for and whether it wrote.
        match frame.vector {
            14 => sched::fail_current(format_args!(
                "{name} at {:#x} (+{:#x}), {} {address:#x}",
                frame.rip,
                crate::windows::offset(frame.rip).unwrap_or(0),
                if frame.error & 2 != 0 { "writing" } else { "reading" }
            )),
            _ => sched::fail_current(format_args!("{name} at {:#x}", frame.rip)),
        }
        return sched::switch(frame, false);
    }
    crate::fatal(format_args!(
        "{name} (vector {}, error {:#x}) at {:#x}, cr2 {address:#x}",
        frame.vector, frame.error, frame.rip
    ))
}

pub fn yield_now() {
    unsafe { asm!("int 33") }
}

/// Code and stack segment selectors in use.
pub fn segments() -> (u16, u16) {
    let (cs, ss): (u16, u16);
    unsafe { asm!("mov {0:x}, cs", "mov {1:x}, ss", out(reg) cs, out(reg) ss) };
    (cs, ss)
}

#[repr(C, packed)]
struct TablePointer {
    limit: u16,
    base: u64,
}

/// Where the table is, for the other cores.
static IDT_AT: AtomicUsize = AtomicUsize::new(0);
static IDT: Global<[[u64; 2]; 256]> = Global::new([[0; 2]; 256]);

pub fn init() {
    let cs = segments().0 as u64;
    IDT.with(|idt| {
        for (v, entry) in idt.iter_mut().enumerate() {
            let at = interrupt_stubs as *const () as u64 + 16 * v.min(UNEXPECTED) as u64;
            // Present 64-bit interrupt gate; programs in ring 3 may call only the kernel's.
            let kind: u64 = if v as u64 == user::GATE { 0xEE } else { 0x8E };
            entry[0] = at & 0xFFFF | cs << 16 | kind << 40 | (at >> 16 & 0xFFFF) << 48;
            entry[1] = at >> 32;
        }
        IDT_AT.store(idt.as_ptr() as usize, Ordering::Relaxed);
    });
    load_table();
    // Silence the legacy interrupt controllers. The local APIC drives the timer.
    outb(0x21, 0xFF);
    outb(0xA1, 0xFF);
    start_timer();
}

fn load_table() {
    let ptr = TablePointer { limit: 4095, base: IDT_AT.load(Ordering::Relaxed) as u64 };
    unsafe { asm!("lidt [{}]", in(reg) &ptr) };
}

/// Let one of the other cores receive messages, with its timer still off.
pub fn init_helper(core: usize) {
    load_table();
    let mode = (X2APIC.load(Ordering::Relaxed) as u64) << 10 | 1 << 11;
    unsafe { wrmsr(0x1B, rdmsr(0x1B) | mode) };
    apic_write(0xF0, 0x100 | SPURIOUS as u32);
    apic_write(0x80, 0);
    for line in [0x320, 0x350, 0x360] {
        apic_write(line, 1 << 16); // no timer or outside interrupts
    }
    APIC_IDS[core].store(apic_id(), Ordering::Relaxed);
}

/// Start this core's timer, at the rate measured on the first core. From now
/// on it switches tasks and must answer page table flushes.
pub fn start_core_timer(core: usize) {
    apic_write(0x3E0, 3); // divide by 16
    apic_write(0x320, 1 << 17 | TIMER as u32); // periodic
    apic_write(0x380, TIMER_COUNT.load(Ordering::Relaxed));
    ONLINE[core].store(true, Ordering::SeqCst);
}

/// Send a message to other cores. `command` includes who receives it.
pub fn send(command: u32) {
    cpu::without_irqs(|| {
        wait_sent();
        apic_write(0x300, command);
    })
}

/// In the older mode, the previous message must have left.
fn wait_sent() {
    while !X2APIC.load(Ordering::Relaxed) && apic_read(0x300) >> 12 & 1 == 1 {
        core::hint::spin_loop();
    }
}

/// Send a message to one core. `command` holds the vector and the kind.
fn send_to(core: usize, command: u32) {
    let id = APIC_IDS[core].load(Ordering::Relaxed);
    cpu::without_irqs(|| {
        wait_sent();
        if X2APIC.load(Ordering::Relaxed) {
            unsafe { wrmsr(0x830, (id as u64) << 32 | command as u64) };
        } else {
            apic_write(0x310, id << 24);
            apic_write(0x300, command);
        }
    })
}

/// Make `core` pick its task again soon, as if its timer ticked.
pub fn kick(core: usize) {
    if ONLINE[core].load(Ordering::Relaxed) {
        send_to(core, 0x4000 | RESCHEDULE as u32);
    }
}

/// Wake all other cores. Their interrupt does nothing else.
pub fn wake_others() {
    send(0xC4000 | UNEXPECTED as u32);
}

static HALTING: AtomicBool = AtomicBool::new(false);

/// Stop all other cores for good, before a final message.
pub fn stop_others() {
    HALTING.store(true, Ordering::SeqCst);
    let me = cpu::core();
    for c in (0..MAX_CORES).filter(|&c| c != me && ONLINE[c].load(Ordering::SeqCst)) {
        send_to(c, 0x4400); // a non-maskable interrupt
    }
}

/// Cores whose timers run: they run tasks and answer flushes.
static ONLINE: [AtomicBool; MAX_CORES] = [const { AtomicBool::new(false) }; MAX_CORES];
static FLUSHES: AtomicU64 = AtomicU64::new(0);
/// The last flush each core has done.
static FLUSHED: [AtomicU64; MAX_CORES] = [const { AtomicU64::new(0) }; MAX_CORES];

/// After page tables changed, and this core forgot its old translations: make
/// every other core forget them too, and wait until they did. Call with
/// interrupts off and no kernel lock held.
pub fn flush_others() {
    let me = cpu::core();
    let flush = FLUSHES.fetch_add(1, Ordering::SeqCst) + 1;
    FLUSHED[me].fetch_max(flush, Ordering::SeqCst);
    let online = |c: usize| c != me && ONLINE[c].load(Ordering::SeqCst);
    if !(0..MAX_CORES).any(online) {
        return;
    }
    send(0xC4000 | FLUSH as u32);
    for c in (0..MAX_CORES).filter(|&c| online(c)) {
        // Another core may wait for this one in the same way.
        while FLUSHED[c].load(Ordering::SeqCst) < flush {
            serve_flush();
            core::hint::spin_loop();
        }
    }
}

fn serve_flush() {
    let me = cpu::core();
    let flush = FLUSHES.load(Ordering::SeqCst);
    if FLUSHED[me].load(Ordering::SeqCst) < flush {
        cpu::flush_tlb();
        FLUSHED[me].fetch_max(flush, Ordering::SeqCst);
    }
}

static X2APIC: AtomicBool = AtomicBool::new(false);
static APIC_BASE: AtomicUsize = AtomicUsize::new(0);
static APIC_IDS: [AtomicU32; MAX_CORES] = [const { AtomicU32::new(0) }; MAX_CORES];
static TIMER_COUNT: AtomicU32 = AtomicU32::new(0);

fn apic_id() -> u32 {
    if X2APIC.load(Ordering::Relaxed) {
        unsafe { rdmsr(0x802) as u32 }
    } else {
        apic_read(0x20) >> 24
    }
}

fn apic_write(reg: u32, v: u32) {
    unsafe {
        if X2APIC.load(Ordering::Relaxed) {
            wrmsr(0x800 + (reg >> 4), v as u64);
        } else {
            ((APIC_BASE.load(Ordering::Relaxed) + reg as usize) as *mut u32).write_volatile(v);
        }
    }
}

fn apic_read(reg: u32) -> u32 {
    unsafe {
        if X2APIC.load(Ordering::Relaxed) {
            rdmsr(0x800 + (reg >> 4)) as u32
        } else {
            ((APIC_BASE.load(Ordering::Relaxed) + reg as usize) as *const u32).read_volatile()
        }
    }
}

fn start_timer() {
    let base = unsafe { rdmsr(0x1B) } | 1 << 11;
    unsafe { wrmsr(0x1B, base) };
    X2APIC.store(base >> 10 & 1 == 1, Ordering::Relaxed);
    APIC_BASE.store((base & 0xF_FFFF_F000) as usize, Ordering::Relaxed);

    apic_write(0xF0, 0x100 | SPURIOUS as u32);
    apic_write(0x80, 0); // accept all priorities
    apic_write(0x350, 1 << 16); // mask the legacy interrupt line
    apic_write(0x320, 1 << 16); // timer masked while measuring
    apic_write(0x3E0, 3); // divide by 16

    // Measure the APIC timer and the CPU clock against the 1.193182 MHz PIT.
    const MS: u64 = 50;
    let count = (1_193_182 * MS / 1000) as u16;
    outb(0x61, inb(0x61) & 0xFC | 1);
    outb(0x43, 0xB0);
    outb(0x42, count as u8);
    outb(0x42, (count >> 8) as u8);
    apic_write(0x380, u32::MAX);
    let start = cpu::tsc();
    while inb(0x61) & 0x20 == 0 {
        if cpu::tsc() - start > 1 << 33 {
            panic!("no PIT timer to calibrate against");
        }
    }
    let ticks = u32::MAX - apic_read(0x390);
    cpu::set_clock((cpu::tsc() - start) / MS);

    APIC_IDS[0].store(apic_id(), Ordering::Relaxed);
    TIMER_COUNT.store((ticks as u64 * 1000 / MS / TICKS_PER_SECOND as u64).max(1) as u32, Ordering::Relaxed);
    start_core_timer(0);
}
