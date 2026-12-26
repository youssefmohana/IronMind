//! CPU access: ports, registers, interrupt-safe locking, and floating-point state.

use core::arch::asm;
use core::arch::x86_64::_rdtsc;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};

pub fn outb(port: u16, v: u8) {
    // SAFETY: kernel code only; the ports are those of devices the kernel drives, which do not
    // touch memory through them unless given an address.
    unsafe { asm!("out dx, al", in("dx") port, in("al") v, options(nomem, nostack)) }
}
pub fn inb(port: u16) -> u8 {
    let v: u8;
    // SAFETY: as in `outb`.
    unsafe { asm!("in al, dx", in("dx") port, out("al") v, options(nomem, nostack)) }
    v
}
pub fn outw(port: u16, v: u16) {
    // SAFETY: as in `outb`.
    unsafe { asm!("out dx, ax", in("dx") port, in("ax") v, options(nomem, nostack)) }
}
pub fn inw(port: u16) -> u16 {
    let v: u16;
    // SAFETY: as in `outb`.
    unsafe { asm!("in ax, dx", in("dx") port, out("ax") v, options(nomem, nostack)) }
    v
}
pub fn outl(port: u16, v: u32) {
    // SAFETY: as in `outb`. PCI settings go through here too, where `pci` writes only what turns a
    // device on.
    unsafe { asm!("out dx, eax", in("dx") port, in("eax") v, options(nomem, nostack)) }
}
pub fn inl(port: u16) -> u32 {
    let v: u32;
    // SAFETY: as in `outb`.
    unsafe { asm!("in eax, dx", in("dx") port, out("eax") v, options(nomem, nostack)) }
    v
}
pub unsafe fn rdmsr(msr: u32) -> u64 {
    let (lo, hi): (u32, u32);
    asm!("rdmsr", in("ecx") msr, out("eax") lo, out("edx") hi, options(nostack));
    (hi as u64) << 32 | lo as u64
}
pub unsafe fn wrmsr(msr: u32, v: u64) {
    asm!("wrmsr", in("ecx") msr, in("eax") v as u32, in("edx") (v >> 32) as u32, options(nostack));
}

/// Where the page tables in use are.
pub fn cr3() -> u64 {
    let v;
    // SAFETY: only reads.
    unsafe { asm!("mov {}, cr3", out(reg) v, options(nomem, nostack)) };
    v
}
pub fn cr4() -> u64 {
    let v;
    // SAFETY: only reads.
    unsafe { asm!("mov {}, cr4", out(reg) v, options(nomem, nostack)) };
    v
}
/// The extended features in use.
pub fn efer() -> u64 {
    // SAFETY: every 64-bit processor has this register.
    unsafe { rdmsr(0xC000_0080) }
}

pub fn irq_off() {
    // SAFETY: only this core's interrupts change, which is always allowed in the kernel.
    unsafe { asm!("cli", options(nostack)) }
}
pub fn irq_on() {
    // SAFETY: as in `irq_off`. Who holds a `Global` lock has them off and never calls this.
    unsafe { asm!("sti", options(nostack)) }
}
/// Let the kernel touch programs' memory, until this core's flags are next restored:
/// each interrupt and each switch of tasks closes it again. Without it, reaching
/// into a program by mistake is a fault, where the processor has SMAP.
pub fn open_programs() {
    // SAFETY: sets only the flag that lets the kernel reach programs' pages. It changes no memory.
    unsafe { asm!("pushfq", "or qword ptr [rsp], 0x40000", "popfq") }
}

pub fn irqs_enabled() -> bool {
    let flags: u64;
    // SAFETY: reads the flags through the stack and leaves it as it was.
    unsafe { asm!("pushfq", "pop {}", out(reg) flags) }
    flags & 0x200 != 0
}
pub fn wait_for_interrupt() {
    // SAFETY: stops the core until an interrupt. It touches nothing.
    unsafe { asm!("hlt", options(nomem, nostack)) }
}
pub fn halt() -> ! {
    loop {
        irq_off();
        wait_for_interrupt();
    }
}

/// Run `f` with interrupts off, so no other task can run in between.
pub fn without_irqs<R>(f: impl FnOnce() -> R) -> R {
    let on = irqs_enabled();
    irq_off();
    let r = f();
    if on {
        irq_on();
    }
    r
}

/// Most processor cores IronMind uses: the first and up to 31 helpers.
pub const MAX_CORES: usize = 32;

static RDTSCP: AtomicBool = AtomicBool::new(false);
/// Core numbers by local APIC id, for CPUs without `rdtscp`.
static BY_APIC: [AtomicU8; 256] = [const { AtomicU8::new(0) }; 256];

/// Give this core its number. The first core is 0.
pub fn set_core(n: usize) {
    if cpuid(0x8000_0000)[0] >= 0x8000_0001 && cpuid(0x8000_0001)[3] >> 27 & 1 == 1 {
        // SAFETY: this register exists where `cpuid` has just named the feature, and only holds a
        // number.
        unsafe { wrmsr(0xC000_0103, n as u64) }; // TSC_AUX, which `rdtscp` returns
        RDTSCP.store(true, Ordering::Relaxed);
    }
    BY_APIC[(cpuid(1)[1] >> 24) as usize].store(n as u8, Ordering::Relaxed);
}

/// The number of the core this runs on. A task can move to another core at any
/// timer tick, so only trust it while interrupts are off.
pub fn core() -> usize {
    if RDTSCP.load(Ordering::Relaxed) {
        let aux: u32;
        // SAFETY: `set_core` saw that the processor has the instruction. It only reads.
        unsafe { asm!("rdtscp", out("eax") _, out("edx") _, out("ecx") aux, options(nomem, nostack)) };
        aux as usize
    } else {
        BY_APIC[(cpuid(1)[1] >> 24) as usize].load(Ordering::Relaxed) as usize
    }
}

/// Shared kernel state behind a spinlock. Interrupts stay off while it is held,
/// so the holder is never preempted and no core waits long. Taking the same lock
/// twice on one core is a bug and panics.
pub struct Global<T> {
    /// The core that holds the lock, plus 1, or 0.
    owner: AtomicU32,
    value: UnsafeCell<T>,
}
// SAFETY: `with` gives out the value to one core at a time, with interrupts off, so also to one
// task.
unsafe impl<T: Send> Sync for Global<T> {}

impl<T> Global<T> {
    pub const fn new(value: T) -> Self {
        Global { owner: AtomicU32::new(0), value: UnsafeCell::new(value) }
    }
    pub fn with<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        without_irqs(|| {
            if self.owner.compare_exchange(0, 1 + core() as u32, Ordering::Acquire, Ordering::Relaxed).is_err() {
                let me = 1 + core() as u32;
                loop {
                    let owner = self.owner.load(Ordering::Relaxed);
                    if owner == me {
                        panic!("kernel lock taken twice");
                    }
                    if owner == 0 && self.owner.compare_exchange_weak(0, me, Ordering::Acquire, Ordering::Relaxed).is_ok() {
                        break;
                    }
                    core::hint::spin_loop();
                }
            }
            // SAFETY: the lock is held, so this is the only reference.
            let r = f(unsafe { &mut *self.value.get() });
            self.owner.store(0, Ordering::Release);
            r
        })
    }
    /// Break the lock. Only for the final message before halting.
    pub unsafe fn force_unlock(&self) {
        self.owner.store(0, Ordering::Release);
    }
}

static TSC_PER_MS: AtomicU64 = AtomicU64::new(1_000_000);
static BOOT_TSC: AtomicU64 = AtomicU64::new(0);

pub fn tsc() -> u64 {
    // SAFETY: every 64-bit processor has it. It only reads.
    unsafe { _rdtsc() }
}
pub fn set_clock(tsc_per_ms: u64) {
    TSC_PER_MS.store(tsc_per_ms.max(1), Ordering::Relaxed);
    BOOT_TSC.store(tsc(), Ordering::Relaxed);
}
pub fn tsc_mhz() -> u64 {
    TSC_PER_MS.load(Ordering::Relaxed) / 1000
}
pub fn micros_since(start: u64) -> u64 {
    let ticks = tsc().wrapping_sub(start) as u128;
    (ticks * 1000 / TSC_PER_MS.load(Ordering::Relaxed) as u128) as u64
}
/// Wait for something to happen. Returns false if it took too long.
pub fn wait(limit_us: u64, mut done: impl FnMut() -> bool) -> bool {
    let start = tsc();
    while !done() {
        if micros_since(start) > limit_us {
            return false;
        }
        core::hint::spin_loop();
    }
    true
}
pub fn uptime_ms() -> u64 {
    uptime_micros() / 1000
}
pub fn uptime_micros() -> u64 {
    micros_since(BOOT_TSC.load(Ordering::Relaxed))
}

#[allow(unused_unsafe)] // __cpuid became a safe function in newer toolchains
pub fn cpuid(leaf: u32) -> [u32; 4] {
    // SAFETY: every 64-bit processor has it. It only reads.
    let r = unsafe { core::arch::x86_64::__cpuid(leaf) };
    [r.eax, r.ebx, r.ecx, r.edx]
}

/// Saved vector registers of one task. 1024 bytes covers x87, SSE and AVX.
#[repr(C, align(64))]
pub struct FpState([u8; 1024]);

impl FpState {
    pub const fn new() -> Self {
        let mut s = [0; 1024];
        // Power-on control words: every floating-point exception masked.
        s[0] = 0x7f;
        s[1] = 0x03;
        s[24] = 0x80;
        s[25] = 0x1f;
        FpState(s)
    }
}

static XSAVE: AtomicBool = AtomicBool::new(false);

/// Turn on SSE, and AVX where the CPU has it.
pub fn init_fp() {
    // SAFETY: only the bits for features that `cpuid` names are set, at boot, before anything uses
    // them.
    unsafe {
        let mut cr4: u64;
        asm!("mov {}, cr4", out(reg) cr4);
        cr4 |= 1 << 9 | 1 << 10;
        let features = cpuid(1)[2];
        let avx = features >> 26 & 1 == 1 && features >> 28 & 1 == 1;
        if avx {
            cr4 |= 1 << 18;
        }
        asm!("mov cr4, {}", in(reg) cr4);
        // Every floating-point exception masked.
        asm!("ldmxcsr [{}]", in(reg) &0x1F80u32);
        if avx {
            asm!("xsetbv", in("ecx") 0, in("eax") 7, in("edx") 0);
            XSAVE.store(true, Ordering::Relaxed);
        }
    }
}

pub unsafe fn switch_fp(from: *mut FpState, to: *const FpState) {
    if XSAVE.load(Ordering::Relaxed) {
        asm!("xsave64 [{}]", in(reg) from, in("eax") 7, in("edx") 0);
        asm!("xrstor64 [{}]", in(reg) to, in("eax") 7, in("edx") 0);
    } else {
        asm!("fxsave64 [{}]", in(reg) from);
        asm!("fxrstor64 [{}]", in(reg) to);
    }
}

/// Forget all cached page translations of this core, global ones included.
pub fn flush_tlb() {
    // SAFETY: writing back what was there; the processor then forgets cached translations and
    // nothing else.
    unsafe {
        let cr4: u64;
        asm!("mov {}, cr4", out(reg) cr4);
        if cr4 >> 7 & 1 == 1 {
            asm!("mov cr4, {}", "mov cr4, {}", in(reg) cr4 & !(1 << 7), in(reg) cr4);
        } else {
            asm!("mov {0}, cr3", "mov cr3, {0}", out(reg) _);
        }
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
    sh::time::seconds(2000 + number(year) % 100, number(month).clamp(1, 12), number(day).clamp(1, 31), of_day)
}

/// 32 bytes that nobody can guess: from the processor's own generator where it has
/// one, mixed with the uneven time that reading the clock takes.
pub fn random() -> [u8; 32] {
    static CALLS: AtomicU64 = AtomicU64::new(0);
    let mut sum = sh::Sha256::new();
    sum.add(&CALLS.fetch_add(1, Ordering::Relaxed).to_le_bytes());
    if cpuid(1)[2] >> 30 & 1 == 1 {
        for _ in 0..8 {
            let word: u64;
            // Leaves 0 in the register if it has run dry.
            // SAFETY: `cpuid` has just named the instruction. It writes one register.
            unsafe { asm!("rdrand {}", out(reg) word) };
            sum.add(&word.to_le_bytes());
        }
    }
    for _ in 0..64 {
        sum.add(&tsc().to_le_bytes());
    }
    sum.digest()
}
