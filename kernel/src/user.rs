//! User mode. Native programs, which IronMind cannot check the way it checks
//! WebAssembly, run in ring 3: they can touch only the pages given to them, use
//! no privileged instructions, and reach the kernel only through one interrupt
//! gate. A fault, or anything else they get wrong, ends only their job.
//!
//! Every core has its own TSS, with the kernel stack of the program it runs.
//! The firmware's page tables stay in use, shared by all cores: a program's
//! pages are marked for user access while it runs and closed again before its
//! memory goes back to the pool, and every core forgets the old rights.

use crate::cpu::{self, Global, MAX_CORES};
use alloc::alloc::{alloc, Layout};
use core::arch::asm;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicU16, AtomicU64, Ordering};

/// The interrupt that programs call the kernel with.
pub const GATE: u64 = 36;

const PRESENT: u64 = 1;
const USER: u64 = 4;
const HUGE: u64 = 0x80;
const NO_EXECUTE: u64 = 1 << 63;
const ADDRESS: u64 = 0x000F_FFFF_FFFF_F000;
const PAGE: usize = 4096;

/// The firmware's entries, two for ring 3, then two for each core's TSS.
const ENTRIES: usize = 16 + 2 * MAX_CORES;
static GDT: Global<[u64; ENTRIES]> = Global::new([0; ENTRIES]);
static GDT_AT: AtomicU64 = AtomicU64::new(0);
/// Selector of the first core's TSS; each next core's is 16 further.
static FIRST_TSS: AtomicU16 = AtomicU16::new(0);

/// A 64-bit TSS, as 32-bit words: the kernel stack for interrupts from ring 3
/// is at byte 4. No I/O bitmap, so programs reach no ports.
type Tss = [u32; 26];
/// One per core, each written only by its own core with interrupts off.
struct Segments(UnsafeCell<[Tss; MAX_CORES]>);
unsafe impl Sync for Segments {}
static TSS: Segments = Segments(UnsafeCell::new([[0; 26]; MAX_CORES]));
/// Selectors for ring 3, or 0 if user mode is not available.
static CODE: AtomicU16 = AtomicU16::new(0);
static DATA: AtomicU16 = AtomicU16::new(0);
/// Page tables change under this lock, one core at a time.
static TABLES: Global<()> = Global::new(());

#[repr(C, packed)]
struct TablePointer {
    limit: u16,
    base: u64,
}

/// Add user segments and a TSS per core to the firmware's descriptor table. The
/// kernel keeps its own selectors, so nothing else changes. `cores` counts the
/// first one; each other core loads the table with `init_core` before it runs tasks.
pub fn init(cores: usize) {
    let mut old = TablePointer { limit: 0, base: 0 };
    unsafe { asm!("sgdt [{}]", in(reg) &mut old) };
    let count = (old.limit as usize + 1) / 8;
    // 4-level paging only: the page walk below knows no fifth level.
    let mut cr4: u64;
    unsafe { asm!("mov {}, cr4", out(reg) cr4) };
    if count + 2 + 2 * cores > ENTRIES || cr4 >> 12 & 1 == 1 {
        return;
    }
    GDT.with(|g| {
        for (i, entry) in g.iter_mut().enumerate().take(count) {
            *entry = unsafe { (old.base as *const u64).add(i).read() };
        }
        g[count] = 0x00CF_F200_0000_FFFF; // data, ring 3
        g[count + 1] = 0x00AF_FA00_0000_FFFF; // 64-bit code, ring 3
        let all = unsafe { &mut *TSS.0.get() };
        for (n, t) in all.iter_mut().enumerate().take(cores) {
            t[25] = (size_of::<Tss>() as u32) << 16; // I/O bitmap past the end: none
            let tss = t.as_ptr() as u64;
            let limit = size_of::<Tss>() as u64 - 1;
            g[count + 2 + 2 * n] = limit | (tss & 0xFF_FFFF) << 16 | 0x89 << 40 | (tss >> 24 & 0xFF) << 56;
            g[count + 3 + 2 * n] = tss >> 32;
        }
        GDT_AT.store(g.as_ptr() as u64, Ordering::Relaxed);
    });
    FIRST_TSS.store((count + 2) as u16 * 8, Ordering::Relaxed);
    DATA.store(count as u16 * 8 | 3, Ordering::Relaxed);
    CODE.store((count + 1) as u16 * 8 | 3, Ordering::Relaxed);
    init_core(0);
}

/// Load the shared descriptor table and this core's TSS.
pub fn init_core(core: usize) {
    if !available() {
        return;
    }
    let table = TablePointer { limit: (ENTRIES * 8 - 1) as u16, base: GDT_AT.load(Ordering::Relaxed) };
    let selector = FIRST_TSS.load(Ordering::Relaxed) + 16 * core as u16;
    unsafe {
        asm!("lgdt [{}]", in(reg) &table);
        asm!("ltr {0:x}", in(reg) selector);
        // No `syscall` into whatever the firmware left there: programs use the gate.
        cpu::wrmsr(0xC000_0080, cpu::rdmsr(0xC000_0080) & !1);
        // Programs may not read where the kernel's tables are.
        if cpu::cpuid(0)[0] >= 7 && cpu::cpuid(7)[2] >> 2 & 1 == 1 {
            let cr4: u64;
            asm!("mov {}, cr4", out(reg) cr4);
            asm!("mov cr4, {}", in(reg) cr4 | 1 << 11);
        }
        // The kernel never uses GS; programs get their own on each switch.
        cpu::wrmsr(0xC000_0101, 0);
    }
}

pub fn available() -> bool {
    CODE.load(Ordering::Relaxed) != 0
}

/// The kernel stack that interrupts from ring 3 land on, on this core. Call
/// with interrupts off.
pub fn set_kernel_stack(top: usize) {
    let t = unsafe { &mut (*TSS.0.get())[cpu::core()] };
    t[1] = top as u32;
    t[2] = (top >> 32) as u32;
}

/// Run `f` with page tables writable and the lock on them held, then make every
/// core forget the old translations.
fn edit_tables<R>(f: impl FnOnce() -> R) -> R {
    cpu::without_irqs(|| {
        let r = TABLES.with(|_| unsafe {
            let cr0: u64;
            asm!("mov {}, cr0", out(reg) cr0);
            // The firmware may keep its page tables read-only.
            asm!("mov cr0, {}", in(reg) cr0 & !(1 << 16));
            let r = f();
            asm!("mov cr0, {}", in(reg) cr0);
            r
        });
        cpu::flush_tlb();
        crate::interrupts::flush_others();
        r
    })
}

fn table(entry: u64) -> &'static mut [u64; 512] {
    unsafe { &mut *((entry & ADDRESS) as *mut [u64; 512]) }
}

/// The last-level entry for `at`, splitting large pages on the way. Memory is
/// mapped one to one, so a table's address is where it is.
fn leaf(at: usize, code: bool, new_table: &mut impl FnMut() -> Option<&'static mut [u64; 512]>) -> Option<&'static mut u64> {
    let cr3: u64;
    unsafe { asm!("mov {}, cr3", out(reg) cr3) };
    let mut entries = table(cr3);
    for level in (1..4).rev() {
        let entry = &mut entries[at >> (12 + 9 * level) & 511];
        if *entry & PRESENT == 0 {
            return None;
        }
        if *entry & HUGE != 0 {
            // Split into 512 pages of the next size, with the same rights.
            let split = new_table()?;
            let size = 1u64 << (12 + 9 * (level - 1));
            let base = *entry & ADDRESS & !((size << 9) - 1);
            let mut flags = *entry & (NO_EXECUTE | 0xFFF);
            if level == 1 {
                // In a 4 KB entry the PAT bit moves from bit 12 to bit 7.
                flags = flags & !HUGE | (*entry >> 12 & 1) << 7;
            }
            for (i, e) in split.iter_mut().enumerate() {
                *e = base + i as u64 * size | flags;
            }
            // The new pages carry the no-execute bit themselves.
            *entry = split.as_ptr() as u64 | (*entry & 0xFFF & !HUGE);
        }
        if code && *entry & NO_EXECUTE != 0 {
            // Move the bit down to every entry below, so that only the program's
            // pages lose it.
            for e in table(*entry).iter_mut().filter(|e| **e & PRESENT != 0) {
                *e |= NO_EXECUTE;
            }
            *entry &= !NO_EXECUTE;
        }
        // Ring 3 needs the user bit at every level; the last level decides.
        *entry |= USER;
        entries = table(*entry);
    }
    Some(&mut entries[at >> 12 & 511])
}

/// Open the pages of [start, end) to ring 3, code only in [start, code_end).
/// Tables made for split pages come from the kernel heap and stay.
pub fn open(start: usize, code_end: usize, end: usize) -> Result<(), &'static str> {
    debug_assert!(start % PAGE == 0 && end % PAGE == 0 && start <= code_end && code_end <= end);
    let efer = unsafe { cpu::rdmsr(0xC000_0080) };
    let can_forbid = efer >> 11 & 1 == 1;
    let mut new_table = || {
        let t = unsafe { alloc(Layout::from_size_align(PAGE, PAGE).ok()?) } as *mut [u64; 512];
        (!t.is_null()).then(|| unsafe { &mut *t })
    };
    crate::sched::kernel_call(|| {
        edit_tables(|| {
            for at in (start..end).step_by(PAGE) {
                let entry = leaf(at, at < code_end, &mut new_table).ok_or("memory for page tables ran out")?;
                *entry |= USER;
                if at < code_end {
                    *entry &= !NO_EXECUTE;
                } else if can_forbid {
                    *entry |= NO_EXECUTE;
                }
            }
            Ok(())
        })
    })
}

/// Close [start, end) to ring 3 again, before the memory is used for anything else.
pub fn close(start: usize, end: usize) {
    let efer = unsafe { cpu::rdmsr(0xC000_0080) };
    let forbid = if efer >> 11 & 1 == 1 { NO_EXECUTE } else { 0 };
    // Opening split every page down to 4 KB, so no table is needed here.
    let mut none = || None;
    edit_tables(|| {
        for at in (start..end).step_by(PAGE) {
            if let Some(entry) = leaf(at, false, &mut none) {
                *entry = *entry & !USER | forbid;
            }
        }
    });
}

/// Leave the kernel and run `entry` in ring 3 with the stack at `stack`. The
/// task's kernel stack from here up stays as it is; interrupts from ring 3 land
/// below it. Never returns: the job ends from a kernel call or a fault.
pub fn enter(entry: u64, stack: u64) -> ! {
    let here: usize;
    unsafe { asm!("mov {}, rsp", out(reg) here) };
    let top = (here - 256) & !15;
    cpu::irq_off();
    crate::sched::set_user_stack(top);
    set_kernel_stack(top);
    let (cs, ss) = (CODE.load(Ordering::Relaxed) as u64, DATA.load(Ordering::Relaxed) as u64);
    unsafe {
        asm!(
            "push {ss}", "push {stack}", "push 0x202", "push {cs}", "push {entry}",
            // Nothing of the kernel's is left in the registers.
            "xor eax, eax", "xor ebx, ebx", "xor ecx, ecx", "xor edx, edx", "xor esi, esi", "xor edi, edi",
            "xor ebp, ebp", "xor r8d, r8d", "xor r9d, r9d", "xor r10d, r10d", "xor r11d, r11d",
            "xor r12d, r12d", "xor r13d, r13d", "xor r14d, r14d", "xor r15d, r15d",
            "iretq",
            ss = in(reg) ss, stack = in(reg) stack, cs = in(reg) cs, entry = in(reg) entry,
            options(noreturn)
        )
    }
}
