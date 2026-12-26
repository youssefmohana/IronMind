//! User mode. Native programs, which IronMind cannot check the way it checks
//! WebAssembly, run in ring 3: they can touch only the pages given to them, use
//! no privileged instructions, and reach the kernel only through one interrupt
//! gate. A fault, or anything else they get wrong, ends only their job.
//!
//! Every core has its own TSS, with the kernel stack of the program it runs.
//! In the kernel the firmware's page tables stay in use, shared by all cores: a
//! program's pages are marked for user access while it runs and closed again before
//! its memory goes back to the pool, and every core forgets the old rights.
//!
//! On processors that let programs read past these marks (Meltdown), a program runs
//! on tables of its own. They hold its own pages, the code that enters and leaves the
//! kernel, and `Shared`: what is not there cannot be read, whatever the processor does.

use crate::cpu::{self, Global, MAX_CORES};
use alloc::alloc::Layout;
use core::arch::{asm, global_asm};
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use crate::interrupts::Frame;

/// The interrupt that programs call the kernel with.
pub const GATE: u64 = 36;

const PRESENT: u64 = 1;
const WRITE: u64 = 2;
const USER: u64 = 4;
const HUGE: u64 = 0x80;
const NO_EXECUTE: u64 = 1 << 63;
const ADDRESS: u64 = 0x000F_FFFF_FFFF_F000;
const PAGE: usize = 4096;

/// The firmware's entries, two for ring 3, then two for each core's TSS.
const ENTRIES: usize = 16 + 2 * MAX_CORES;
static GDT_AT: AtomicU64 = AtomicU64::new(0);
/// Selector of the first core's TSS; each next core's is 16 further.
static FIRST_TSS: AtomicU16 = AtomicU16::new(0);

/// A 64-bit TSS, as 32-bit words: the kernel stack for interrupts from ring 3
/// is at byte 4. No I/O bitmap, so programs reach no ports.
type Tss = [u32; 26];
/// The way of one core in and out of ring 3. Interrupts from there land on `stack`.
/// `interrupts.rs` knows this layout by its offsets.
#[repr(C, align(64))]
pub struct Gate {
    stack: [u64; 32],
    /// The kernel stack of the program that runs.
    kernel: u64,
    /// Its page tables, or 0 to stay on the kernel's.
    tables: u64,
    /// A selector for `verw`, which clears the processor's buffers where that is needed.
    clear: u64,
}

/// All data of the kernel that a program's page tables contain. Nothing secret.
#[repr(C, align(4096))]
pub struct Shared {
    pub idt: [[u64; 2]; 256],
    gdt: [u64; ENTRIES],
    tss: [Tss; MAX_CORES],
    gates: [Gate; MAX_CORES],
    /// The kernel's page tables, or 0 if programs run on them too.
    pub tables: u64,
}
/// The table and gate of a core are written only by itself, with interrupts off, and
/// the rest at boot.
pub struct SharedCell(pub UnsafeCell<Shared>);
// SAFETY: see above: no two cores write the same part, and what all of them read is written before
// they start.
unsafe impl Sync for SharedCell {}
pub static SHARED: SharedCell = SharedCell(UnsafeCell::new(Shared {
    idt: [[0; 2]; 256],
    gdt: [0; ENTRIES],
    tss: [[0; 26]; MAX_CORES],
    gates: [const { Gate { stack: [0; 32], kernel: 0, tables: 0, clear: 0 } }; MAX_CORES],
    tables: 0,
}));
extern "C" {
    fn interrupt_stubs();
    fn rustos_entry_end();
    fn rustos_leave();
}
/// Selectors for ring 3, or 0 if user mode is not available.
static CODE: AtomicU16 = AtomicU16::new(0);
static DATA: AtomicU16 = AtomicU16::new(0);
/// The processor can forget what branches did before (IBPB).
static FORGETS: AtomicBool = AtomicBool::new(false);
/// 1 if the kernel has to say on every way in that branches in ring 3 must not steer its
/// own (IBRS). On newer processors saying it once is enough, and this is 0.
pub static GUARDS: AtomicU32 = AtomicU32::new(0);
const SPEC_CTRL: u32 = 0x48;
/// The job whose program ran last on each core, or 0 once the kernel's own tasks did.
static LAST: [AtomicU32; MAX_CORES] = [const { AtomicU32::new(0) }; MAX_CORES];
/// Tables made for pages that `open` split. They stay, one for 2 MB at most, so that a
/// program that starts there later finds them.
static KEPT: AtomicUsize = AtomicUsize::new(0);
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
    // SAFETY: the processor writes ten bytes, which `old` has.
    unsafe { asm!("sgdt [{}]", in(reg) &mut old) };
    let count = (old.limit as usize + 1) / 8;
    // 4-level paging only: the page walk below knows no fifth level.
    let cr4 = cpu::cr4();
    // And no user mode where the firmware lets it into the kernel.
    if count + 2 + 2 * cores > ENTRIES || cr4 >> 12 & 1 == 1 || open_to_programs(init as *const () as usize) {
        return;
    }
    // SAFETY: only this core runs, and it does not use the table yet.
    let shared = unsafe { &mut *SHARED.0.get() };
    {
        let g = &mut shared.gdt;
        for (i, entry) in g.iter_mut().enumerate().take(count) {
            // SAFETY: the firmware's table has `count` entries, says the processor.
            *entry = unsafe { (old.base as *const u64).add(i).read() };
        }
        g[count] = 0x00CF_F200_0000_FFFF; // data, ring 3
        g[count + 1] = 0x00AF_FA00_0000_FFFF; // 64-bit code, ring 3
        for (n, t) in shared.tss.iter_mut().enumerate().take(cores) {
            t[25] = (size_of::<Tss>() as u32) << 16; // I/O bitmap past the end: none
            // Interrupts from ring 3 land on the core's gate.
            let top = &raw const shared.gates[n].kernel as u64;
            (t[1], t[2]) = (top as u32, (top >> 32) as u32);
            let tss = t.as_ptr() as u64;
            let limit = size_of::<Tss>() as u64 - 1;
            g[count + 2 + 2 * n] = limit | (tss & 0xFF_FFFF) << 16 | 0x89 << 40 | (tss >> 24 & 0xFF) << 56;
            g[count + 3 + 2 * n] = tss >> 32;
        }
        GDT_AT.store(g.as_ptr() as u64, Ordering::Relaxed);
    }
    if leaks() {
        shared.tables = cpu::cr3();
    }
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
    // SAFETY: `init` filled the table before any core came here. Every setting is one that `cpuid`
    // names, and is this core's own.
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
        {
            let [_, ebx, _, edx] = if cpu::cpuid(0)[0] >= 7 { cpu::cpuid(7) } else { [0; 4] };
            let cr4: u64;
            asm!("mov {}, cr4", out(reg) cr4);
            // The kernel never runs code in programs' pages (SMEP), and reaches into
            // their data only while it serves them (SMAP), see `cpu::open_programs`.
            let more = (ebx >> 7 & 1) << 20 | (ebx >> 20 & 1) << 21;
            // No translation outlives a change of tables (PGE off).
            // Programs that read the processor's clock get it from `windows::clock`.
            asm!("mov cr4, {}", in(reg) (cr4 | more as u64 | 1 << 2) & !(1 << 7));
            if edx >> 10 & 1 == 1 {
                (*gate_of(core)).clear = crate::interrupts::segments().1 as u64;
            }
            let forgets = edx >> 26 & 1 == 1;
            FORGETS.store(forgets, Ordering::Relaxed);
            // ARCH_CAPABILITIES says whether once is enough.
            if forgets && edx >> 29 & 1 == 1 && cpu::rdmsr(0x10A) >> 1 & 1 == 1 {
                cpu::wrmsr(SPEC_CTRL, 1);
            } else {
                GUARDS.store(forgets as u32, Ordering::Relaxed);
            }
            if cpu::cpuid(0x8000_0000)[0] >= 0x8000_0021 && cpu::cpuid(0x8000_0021)[0] >> 8 & 1 == 1 {
                // AMD's way to say it once.
                cpu::wrmsr(0xC000_0080, cpu::rdmsr(0xC000_0080) | 1 << 21);
                GUARDS.store(0, Ordering::Relaxed);
            }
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
/// `tables` are the page tables of the program that runs then.
pub fn set_kernel_stack(top: usize, tables: u64) {
    // SAFETY: this core's own gate, with interrupts off.
    let g = unsafe { &mut *gate_of(cpu::core()) };
    (g.kernel, g.tables) = (top as u64, tables);
}

fn gate_of(core: usize) -> *mut Gate {
    // SAFETY: only an address is taken.
    unsafe { &raw mut (*SHARED.0.get()).gates[core] }
}

/// What the way out to ring 3 needs, see `rustos_leave`: the end of the gate's stack.
pub fn gate(core: usize) -> usize {
    gate_of(core) as usize + core::mem::offset_of!(Gate, kernel)
}

/// Can programs on this processor read what their page tables forbid them (Meltdown)?
/// Only Intel's could, until they said that they no longer do.
fn leaks() -> bool {
    let [most, b, c, d] = cpu::cpuid(0);
    let intel = [b, d, c] == [0x756E_6547, 0x4965_6E69, 0x6C65_746E];
    let tells = most >= 7 && cpu::cpuid(7)[3] >> 29 & 1 == 1;
    // SAFETY: `cpuid` says that this register exists.
    intel && !(tells && unsafe { cpu::rdmsr(0x10A) } & 1 == 1)
}

/// Bytes of page tables kept for programs that start later.
pub fn kept() -> usize {
    KEPT.load(Ordering::Relaxed) * PAGE
}

/// How much of the kernel's memory programs have in their page tables, in KB, or None if all.
pub fn exposed() -> Option<usize> {
    // SAFETY: written only at boot.
    let on = unsafe { (*SHARED.0.get()).tables } != 0;
    let code = rustos_entry_end as *const () as usize - interrupt_stubs as *const () as usize;
    on.then_some((code + size_of::<Shared>()) / 1024)
}

/// Run `f` with page tables writable and the lock on them held, then make every
/// core forget the old translations.
fn edit_tables<R>(f: impl FnOnce() -> R) -> R {
    cpu::without_irqs(|| {
        // SAFETY: only one core at a time is in here, with interrupts off, and write protection is
        // back before it leaves. What `f` may change is up to `open` and `close`: pages of a
        // program that has not started or has ended.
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
    // SAFETY: entries with PRESENT lead to a table, and memory is mapped one to one. The tables
    // change only under `TABLES`, and `kernel_entry` and `own_tables` work on tables no other core
    // changes.
    unsafe { &mut *((entry & ADDRESS) as *mut [u64; 512]) }
}

/// Whether ring 3 can reach the page at `at`.
fn open_to_programs(at: usize) -> bool {
    let mut entries = table(cpu::cr3());
    for level in (0..4).rev() {
        let entry = entries[at >> (12 + 9 * level) & 511];
        if entry & (PRESENT | USER) != PRESENT | USER {
            return false;
        }
        if level == 0 || entry & HUGE != 0 {
            return true;
        }
        entries = table(entry);
    }
    true
}

/// The program of `job` runs next on this core. What branches did in another
/// program must not steer it, or tell it anything.
pub fn runs_next(job: u32) {
    if LAST[cpu::core()].swap(job, Ordering::Relaxed) != job && FORGETS.load(Ordering::Relaxed) {
        // SAFETY: `FORGETS` says that this register exists. It has no other effect.
        unsafe { cpu::wrmsr(0x49, 1) };
    }
}

/// Whether the kernel's branches are guarded from now on, on this core.
fn guard(on: bool) {
    if GUARDS.load(Ordering::Relaxed) != 0 {
        // SAFETY: `GUARDS` says that this register exists. It has no other effect.
        unsafe { cpu::wrmsr(SPEC_CTRL, on as u64) };
    }
}

/// A task of the kernel runs next on this core, or an app inside it. The guard would slow
/// it down for as long as it runs, so the processor forgets what programs left instead.
pub fn kernel_runs_next() {
    if LAST[cpu::core()].load(Ordering::Relaxed) != 0 {
        runs_next(0);
        guard(false);
    }
}

/// The program's own task goes on, perhaps in the middle of a call to the kernel. The
/// way out to ring 3 takes the guard down.
pub fn program_runs_next(job: u32) {
    runs_next(job);
    guard(true);
}

/// The last-level entry for `at`, splitting large pages on the way. Memory is
/// mapped one to one, so a table's address is where it is.
fn leaf(at: usize, code: bool, new_table: &mut impl FnMut() -> Option<&'static mut [u64; 512]>) -> Option<&'static mut u64> {
    let entries = walk(at, 1, code, new_table)?;
    Some(&mut entries[at >> 12 & 511])
}

/// The 2 MB entry for `at`, if a 2 MB page maps it, splitting a 1 GB page on
/// the way: a program's data keeps large pages, so reading its model through
/// them costs as few TLB misses as in the kernel.
fn large(at: usize, new_table: &mut impl FnMut() -> Option<&'static mut [u64; 512]>) -> Option<&'static mut u64> {
    let entry = &mut walk(at, 2, false, new_table)?[at >> 21 & 511];
    (*entry & (PRESENT | HUGE) == PRESENT | HUGE).then_some(entry)
}

/// The table of level `last - 1` that maps `at` (level 1 holds 4 KB pages),
/// opening every level above to ring 3 and splitting large pages down to it.
fn walk(at: usize, last: usize, code: bool, new_table: &mut impl FnMut() -> Option<&'static mut [u64; 512]>) -> Option<&'static mut [u64; 512]> {
    let mut entries = table(cpu::cr3());
    for level in (last..4).rev() {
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
    Some(entries)
}

const LARGE: usize = 2 << 20;

/// Open the pages of [start, end) to ring 3. Those before `code_end` get the rights
/// that `rights(page)` gives, as (write, execute), never both; the others hold data.
/// Tables made for split pages come from the kernel heap and stay. Returns the
/// program's own page tables, or 0 if it runs on the kernel's.
pub fn open(start: usize, code_end: usize, end: usize, rights: &dyn Fn(usize) -> (bool, bool)) -> Result<u64, &'static str> {
    debug_assert!(start % PAGE == 0 && end % PAGE == 0 && start <= code_end && code_end <= end);
    let can_forbid = cpu::efer() >> 11 & 1 == 1;
    let mut new_table = || {
        // SAFETY: the size is not zero.
        let t = unsafe { alloc::alloc::alloc(Layout::from_size_align(PAGE, PAGE).ok()?) } as *mut [u64; 512];
        KEPT.fetch_add(1, Ordering::Relaxed);
        // SAFETY: just allocated, and no one else has it.
        (!t.is_null()).then(|| unsafe { &mut *t })
    };
    crate::sched::kernel_call(|| {
        edit_tables(|| {
            let mut at = start;
            while at < end {
                // Whole 2 MB pages of data stay whole.
                if at >= code_end && at % LARGE == 0 && at + LARGE <= end {
                    if let Some(entry) = large(at, &mut new_table) {
                        *entry |= USER | if can_forbid { NO_EXECUTE } else { 0 };
                        at += LARGE;
                        continue;
                    }
                }
                let entry = leaf(at, at < code_end, &mut new_table).ok_or("memory for page tables ran out")?;
                *entry |= USER;
                let (write, execute) = if at < code_end { rights(at) } else { (true, false) };
                if execute {
                    *entry &= !NO_EXECUTE;
                } else if can_forbid {
                    *entry |= NO_EXECUTE;
                }
                if !write || execute {
                    *entry &= !WRITE;
                }
                at += PAGE;
            }
            Ok::<_, &'static str>(())
        })?;
        if exposed().is_none() {
            return Ok(0);
        }
        let root = own_tables(start, end, if can_forbid { NO_EXECUTE } else { 0 });
        root.ok_or("memory for page tables ran out")
    })
}

/// Marks an entry of a program's own tables that leads to a table made for them.
/// The processor leaves this bit alone.
const OWN: u64 = 1 << 9;

/// The kernel's entry for the 2 MB around `at`, where `open` left no larger page.
fn kernel_entry(at: usize) -> u64 {
    // SAFETY: written only at boot.
    let mut entries = table(unsafe { (*SHARED.0.get()).tables });
    for level in [3, 2] {
        entries = table(entries[at >> (12 + 9 * level) & 511]);
    }
    entries[at >> 21 & 511]
}

/// A program's own page tables: its pages in [start, end) as the kernel's tables have
/// them, and what `Shared` and the entry code need.
fn own_tables(start: usize, end: usize, forbid: u64) -> Option<u64> {
    let root = new_own_table()?;
    let filled = (|| {
        let mut at = start;
        while at < end {
            let next = ((at / LARGE + 1) * LARGE).min(end);
            // The kernel's entry for these 2 MB: a page as a whole, or a table.
            let from = kernel_entry(at);
            let whole = at % LARGE == 0 && next - at == LARGE;
            if whole {
                *own_entry(root, at, 2)? = from;
            } else {
                for page in (at..next).step_by(PAGE) {
                    *own_entry(root, page, 1)? = table(from)[page >> 12 & 511];
                }
            }
            at = next;
        }
        let code = interrupt_stubs as *const () as usize..rustos_entry_end as *const () as usize;
        for page in code.step_by(PAGE) {
            *own_entry(root, page, 1)? = page as u64 | PRESENT;
        }
        let data = SHARED.0.get() as usize;
        for page in (data..data + size_of::<Shared>()).step_by(PAGE) {
            *own_entry(root, page, 1)? = page as u64 | PRESENT | WRITE | forbid;
        }
        Some(())
    })();
    if filled.is_none() {
        free_own_tables(root, 3);
        return None;
    }
    Some(root)
}

fn new_own_table() -> Option<u64> {
    // SAFETY: the size is not zero.
    let t = unsafe { alloc::alloc::alloc_zeroed(Layout::from_size_align(PAGE, PAGE).ok()?) };
    (!t.is_null()).then_some(t as u64)
}

/// The entry for `at` in the own tables `root`: of a 4 KB page at level 1, of 2 MB at level 2.
fn own_entry(root: u64, at: usize, last: usize) -> Option<&'static mut u64> {
    let mut entries = table(root);
    for level in (last..4).rev() {
        let entry = &mut entries[at >> (12 + 9 * level) & 511];
        if *entry == 0 {
            // The last level decides on every right.
            *entry = new_own_table()? | PRESENT | WRITE | USER | OWN;
        }
        entries = table(*entry);
    }
    Some(&mut entries[at >> (3 + 9 * last) & 511])
}

fn free_own_tables(at: u64, level: usize) {
    if level > 0 {
        for e in table(at).iter().filter(|e| **e & OWN != 0) {
            free_own_tables(*e & ADDRESS, level - 1);
        }
    }
    // SAFETY: made by `new_own_table`, and no core runs the program any more.
    unsafe { alloc::alloc::dealloc(at as *mut u8, Layout::from_size_align_unchecked(PAGE, PAGE)) };
}

/// Close [start, end) to ring 3 again, before the memory is used for anything else.
/// The program with these `tables` must not run any more.
pub fn close(start: usize, end: usize, tables: u64) {
    if tables != 0 {
        free_own_tables(tables, 3);
    }
    let forbid = if cpu::efer() >> 11 & 1 == 1 { NO_EXECUTE } else { 0 };
    // Opening left 2 MB pages whole and split the rest down to 4 KB, so no
    // table is needed here.
    let mut none = || None;
    edit_tables(|| {
        let mut at = start;
        while at < end {
            if at % LARGE == 0 && at + LARGE <= end {
                if let Some(entry) = large(at, &mut none) {
                    *entry = *entry & !USER | forbid;
                    at += LARGE;
                    continue;
                }
            }
            if let Some(entry) = leaf(at, false, &mut none) {
                *entry = *entry & !USER | WRITE | forbid;
            }
            at += PAGE;
        }
    });
}

/// Leave the kernel and run `entry` in ring 3 with the stack at `stack`. The
/// task's kernel stack from here up stays as it is; interrupts from ring 3 land
/// below it. Never returns: the job ends from a kernel call or a fault.
pub fn enter(entry: u64, stack: u64, tables: u64) -> ! {
    let here: usize;
    // SAFETY: only reads.
    unsafe { asm!("mov {}, rsp", out(reg) here) };
    let top = (here - 256) & !15;
    cpu::irq_off();
    runs_next(crate::sched::set_user_stack(top, tables));
    set_kernel_stack(top, tables);
    guard(false);
    let (cs, ss) = (CODE.load(Ordering::Relaxed) as u64, DATA.load(Ordering::Relaxed) as u64);
    // SAFETY: the pushes make the frame that `rustos_leave` takes apart. The task's stack below
    // `top` is not used by anyone, as this function never returns.
    unsafe {
        asm!(
            "push {ss}", "push {stack}", "push 0x202", "push {cs}", "push {entry}", "push 0", "push {gate}",
            // Nothing of the kernel's is left in the registers.
            "xor eax, eax", "xor ebx, ebx", "xor ecx, ecx", "xor edx, edx", "xor esi, esi", "xor edi, edi",
            "xor ebp, ebp", "xor r8d, r8d", "xor r9d, r9d", "xor r10d, r10d", "xor r11d, r11d",
            "xor r12d, r12d", "xor r13d, r13d", "xor r14d, r14d", "xor r15d, r15d",
            "jmp {leave}",
            gate = in(reg) gate(cpu::core()), leave = sym rustos_leave,
            ss = in(reg) ss, stack = in(reg) stack, cs = in(reg) cs, entry = in(reg) entry,
            options(noreturn)
        )
    }
}

/// Per core: while a helper runs part of a program's shared work in ring 3,
/// the kernel stack pointer to come back to; else 0.
static VISITING: [AtomicU64; MAX_CORES] = [const { AtomicU64::new(0) }; MAX_CORES];

// rustos_visit(entry, argument, stack, &VISITING[core], cs, ss, gate) -> rax at the
// way back: saves the kernel's registers and enters ring 3 with interrupts on,
// as `enter` does. `leave` makes the next return from an interrupt land in
// rustos_visit_back, on the saved stack.
global_asm!(
    r#"
.globl rustos_visit
rustos_visit:
    mov r10, [rsp + 40]
    mov r11, [rsp + 48]
    mov rax, [rsp + 56]
    push rbx
    push rbp
    push rdi
    push rsi
    push r12
    push r13
    push r14
    push r15
    mov [r9], rsp
    push r11
    push r8
    push 0x202
    push r10
    push rcx
    push 0
    push rax
    mov rcx, rdx
    xor eax, eax
    xor ebx, ebx
    xor edx, edx
    xor esi, esi
    xor edi, edi
    xor ebp, ebp
    xor r8d, r8d
    xor r9d, r9d
    xor r10d, r10d
    xor r11d, r11d
    xor r12d, r12d
    xor r13d, r13d
    xor r14d, r14d
    xor r15d, r15d
    jmp rustos_leave

.globl rustos_visit_back
rustos_visit_back:
    pop r15
    pop r14
    pop r13
    pop r12
    pop rsi
    pop rdi
    pop rbp
    pop rbx
    ret
"#
);

extern "win64" {
    fn rustos_visit(entry: u64, argument: u64, stack: u64, slot: *const AtomicU64, cs: u64, ss: u64, gate: usize) -> u64;
    fn rustos_visit_back();
}

/// Run `entry(argument)` of a job's program in ring 3 on this core, on `stack`, until the program
/// says it is done or `leave` ends the visit. Returns what `leave` was given.
/// For helper cores, with interrupts off; the program's pages must be open.
pub fn visit(job: u32, tables: u64, entry: u64, argument: u64, stack: u64) -> u64 {
    runs_next(job);
    let core = cpu::core();
    let here: usize;
    // SAFETY: only reads.
    unsafe { asm!("mov {}, rsp", out(reg) here) };
    let g = gate_of(core);
    // SAFETY: this core's own gate, with interrupts off.
    let old = unsafe { ((*g).kernel, (*g).tables) };
    // Interrupts from ring 3 land well below what rustos_visit pushes.
    set_kernel_stack((here - 1024) & !15, tables);
    guard(false);
    let (cs, ss) = (CODE.load(Ordering::Relaxed) as u64, DATA.load(Ordering::Relaxed) as u64);
    // SAFETY: `rustos_visit` saves what a function must, and `leave` comes back to it with the same
    // stack. The gate is this core's, and the program's pages are open.
    let result = unsafe { rustos_visit(entry, argument, stack, &VISITING[core], cs, ss, gate(core)) };
    set_kernel_stack(old.0 as usize, old.1);
    result
}

/// Whether this core is on a visit and the interrupt came from ring 3.
pub fn visiting(frame: &Frame) -> bool {
    frame.cs & 3 == 3 && VISITING[cpu::core()].load(Ordering::Relaxed) != 0
}

/// End this core's visit: the interrupt returns to `visit`, which returns `result`.
pub fn leave(frame: &mut Frame, result: u64) -> usize {
    let (cs, ss) = crate::interrupts::segments();
    frame.rip = rustos_visit_back as *const () as u64;
    frame.cs = cs as u64;
    frame.ss = ss as u64;
    frame.rsp = VISITING[cpu::core()].swap(0, Ordering::Relaxed);
    // Interrupts stay off, as on the way in.
    frame.rflags = 2;
    frame.regs[14] = result;
    frame as *mut Frame as usize
}
