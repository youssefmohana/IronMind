//! CPU access: ports, registers, interrupt-safe locking, and floating-point state.

use core::arch::asm;
use core::arch::x86_64::_rdtsc;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

pub fn outb(port: u16, v: u8) {
    unsafe { asm!("out dx, al", in("dx") port, in("al") v, options(nomem, nostack)) }
}
pub fn inb(port: u16) -> u8 {
    let v: u8;
    unsafe { asm!("in al, dx", in("dx") port, out("al") v, options(nomem, nostack)) }
    v
}
pub fn outw(port: u16, v: u16) {
    unsafe { asm!("out dx, ax", in("dx") port, in("ax") v, options(nomem, nostack)) }
}
pub fn inw(port: u16) -> u16 {
    let v: u16;
    unsafe { asm!("in ax, dx", in("dx") port, out("ax") v, options(nomem, nostack)) }
    v
}
pub fn outl(port: u16, v: u32) {
    unsafe { asm!("out dx, eax", in("dx") port, in("eax") v, options(nomem, nostack)) }
}
pub fn inl(port: u16) -> u32 {
    let v: u32;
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

pub fn irq_off() {
    unsafe { asm!("cli", options(nostack)) }
}
pub fn irq_on() {
    unsafe { asm!("sti", options(nostack)) }
}
pub fn irqs_enabled() -> bool {
    let flags: u64;
    unsafe { asm!("pushfq", "pop {}", out(reg) flags) }
    flags & 0x200 != 0
}
pub fn wait_for_interrupt() {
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

/// Shared kernel state. All tasks run on one CPU core, so turning interrupts off
/// is enough for exclusive access. Taking the same lock twice is a bug and panics.
pub struct Global<T> {
    busy: AtomicBool,
    value: UnsafeCell<T>,
}
unsafe impl<T> Sync for Global<T> {}

impl<T> Global<T> {
    pub const fn new(value: T) -> Self {
        Global { busy: AtomicBool::new(false), value: UnsafeCell::new(value) }
    }
    pub fn with<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        without_irqs(|| {
            if self.busy.swap(true, Ordering::Relaxed) {
                panic!("kernel lock taken twice");
            }
            let r = f(unsafe { &mut *self.value.get() });
            self.busy.store(false, Ordering::Relaxed);
            r
        })
    }
    /// Break the lock. Only for the final message before halting.
    pub unsafe fn force_unlock(&self) {
        self.busy.store(false, Ordering::Relaxed);
    }
}

static TSC_PER_MS: AtomicU64 = AtomicU64::new(1_000_000);
static BOOT_TSC: AtomicU64 = AtomicU64::new(0);

pub fn tsc() -> u64 {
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
