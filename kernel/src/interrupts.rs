//! Interrupt table and timer.

use crate::cpu::{self, inb, outb, rdmsr, wrmsr, Global};
use crate::{desktop, input, sched, user};
use core::arch::{asm, global_asm};
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

pub const TICKS_PER_SECOND: u32 = 100;
const TIMER: u64 = 32;
const YIELD: u64 = 33;
const SPURIOUS: u64 = 34;
const UNEXPECTED: usize = 37;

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
.irp n,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31,32,33,34,35,36,37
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
);

extern "C" {
    fn interrupt_stubs();
}

extern "win64" fn interrupt(frame: &mut Frame) -> usize {
    match frame.vector {
        TIMER => {
            apic_write(0xB0, 0);
            input::poll();
            if desktop::due() {
                sched::wake(sched::DESKTOP);
            }
            sched::switch(frame, true)
        }
        YIELD => sched::switch(frame, false),
        SPURIOUS => frame as *mut Frame as usize,
        user::GATE if frame.cs & 3 == 3 => crate::windows::call(frame),
        v if v < 32 => exception(frame),
        _ => {
            apic_write(0xB0, 0);
            frame as *mut Frame as usize
        }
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
    if frame.cs & 3 == 3 || frame.rflags & 0x200 != 0 && sched::job_at_fault() {
        sched::fail_current(format_args!("{name} at {:#x}", frame.rip));
        return sched::switch(frame, false);
    }
    let address: u64;
    unsafe { asm!("mov {}, cr2", out(reg) address) };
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

/// Let one of the other cores receive wake-ups.
pub fn init_helper() {
    load_table();
    let mode = (X2APIC.load(Ordering::Relaxed) as u64) << 10 | 1 << 11;
    unsafe { wrmsr(0x1B, rdmsr(0x1B) | mode) };
    apic_write(0xF0, 0x100 | SPURIOUS as u32);
    apic_write(0x80, 0);
    for line in [0x320, 0x350, 0x360] {
        apic_write(line, 1 << 16); // no timer or outside interrupts
    }
}

/// Send a message to other cores. `command` includes who receives it.
pub fn send(command: u32) {
    // In the older mode, the previous message must have left.
    while !X2APIC.load(Ordering::Relaxed) && apic_read(0x300) >> 12 & 1 == 1 {
        core::hint::spin_loop();
    }
    apic_write(0x300, command);
}

/// Wake all other cores. Their interrupt does nothing else.
pub fn wake_others() {
    cpu::without_irqs(|| send(0xC4000 | UNEXPECTED as u32));
}

static X2APIC: AtomicBool = AtomicBool::new(false);
static APIC_BASE: AtomicUsize = AtomicUsize::new(0);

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

    apic_write(0x320, 1 << 17 | TIMER as u32); // periodic
    apic_write(0x380, (ticks as u64 * 1000 / MS / TICKS_PER_SECOND as u64).max(1) as u32);
}
