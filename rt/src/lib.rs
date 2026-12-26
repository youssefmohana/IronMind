//! The IronMind runtime for programs written in Rust.
//!
//! A program is built for the `x86_64-unknown-uefi` target, which gives a PE
//! file that IronMind runs in user mode, inside its job's memory budget. It
//! reaches the kernel through one interrupt gate with a call number in `rax`
//! and arguments in `rcx`, `rdx`, `r8` and `r9`, as listed in `call`.
//!
//! ```ignore
//! #![no_std]
//! #![no_main]
//! rt::main!(main);
//! fn main() -> i32 {
//!     rt::println!("hello");
//!     0
//! }
//! ```

#![no_std]

extern crate alloc;

use core::alloc::{GlobalAlloc, Layout};
use core::arch::asm;
use core::cell::UnsafeCell;
use core::fmt::{self, Write};
use core::sync::atomic::{AtomicUsize, Ordering};
use linked_list_allocator::Heap;

/// Kernel call numbers. Windows functions use the numbers below 0x100.
pub mod call {
    /// write(text, len): to the job's output.
    pub const WRITE: u64 = 0x100;
    /// exit(code): end the job.
    pub const EXIT: u64 = 0x101;
    /// micros() -> microseconds since boot.
    pub const MICROS: u64 = 0x102;
    /// heap() -> start in rax, size in rdx: the rest of the job's budget.
    pub const HEAP: u64 = 0x103;
    /// read(path, len, buffer, size) -> bytes read, or u64::MAX.
    pub const READ: u64 = 0x104;
    /// save(path, len, data, size) -> 0, or u64::MAX.
    pub const SAVE: u64 = 0x105;
    /// fail(text, len): end the job as failed, with the reason.
    pub const FAIL: u64 = 0x106;
    /// cores() -> processor cores.
    pub const CORES: u64 = 0x107;
    /// share(entry, argument, stacks, stack) -> 1 if other cores join, see `parallel`.
    pub const SHARE: u64 = 0x108;
    /// wait(): once the other cores are done with the shared work.
    pub const WAIT: u64 = 0x109;
    /// From a helper: done with the shared work.
    pub const DONE: u64 = 0x10A;
    /// finish(text, len): end the job as done, with the text as its result.
    pub const FINISH: u64 = 0x10B;
    /// args() -> the command line: address in rax, length in rdx.
    pub const ARGS: u64 = 0x10C;
    /// score(text, len, thousandths, security): a benchmark result, "name\tunit".
    pub const SCORE: u64 = 0x10D;
    /// training(view, len): a `ui::Training` for the desktop.
    pub const TRAINING: u64 = 0x10E;
    /// chat(op, a, b, c): for the chat job, see `kernel/src/chat.rs`.
    pub const CHAT: u64 = 0x10F;
}

/// The interrupt that programs call the kernel with.
const GATE: u8 = 36;

/// Call the kernel. Returns (rax, rdx).
///
/// # Safety
/// The arguments must be what the call expects: pointers to readable or
/// writable memory of the given lengths.
#[inline(always)]
pub unsafe fn syscall(n: u64, a: u64, b: u64, c: u64, d: u64) -> (u64, u64) {
    let (rax, rdx);
    asm!(
        "int {gate}",
        gate = const GATE,
        inlateout("rax") n => rax,
        inlateout("rcx") a => _,
        inlateout("rdx") b => rdx,
        inlateout("r8") c => _,
        inlateout("r9") d => _,
        lateout("r10") _,
        lateout("r11") _,
        options(nostack)
    );
    (rax, rdx)
}

pub fn write(bytes: &[u8]) {
    // SAFETY: the call reads `bytes`, and nothing else.
    unsafe { syscall(call::WRITE, bytes.as_ptr() as u64, bytes.len() as u64, 0, 0) };
}

pub fn exit(code: i32) -> ! {
    // SAFETY: the call takes no address and never returns.
    unsafe { syscall(call::EXIT, code as u32 as u64, 0, 0, 0) };
    // The kernel never returns from EXIT.
    loop {}
}

/// Microseconds since IronMind started.
pub fn micros() -> u64 {
    // SAFETY: the call takes no address.
    unsafe { syscall(call::MICROS, 0, 0, 0, 0).0 }
}

/// Read a file into `buffer`. Returns how many bytes it has, at most `buffer.len()`.
pub fn read(path: &str, buffer: &mut [u8]) -> Result<usize, ()> {
    // SAFETY: the call reads `path` and writes at most `buffer.len()` bytes into `buffer`.
    let (n, _) = unsafe { syscall(call::READ, path.as_ptr() as u64, path.len() as u64, buffer.as_mut_ptr() as u64, buffer.len() as u64) };
    if n == u64::MAX { Err(()) } else { Ok(n as usize) }
}

/// Create or replace a file.
pub fn save(path: &str, data: &[u8]) -> Result<(), ()> {
    // SAFETY: the call reads `path` and `data`.
    let (n, _) = unsafe { syscall(call::SAVE, path.as_ptr() as u64, path.len() as u64, data.as_ptr() as u64, data.len() as u64) };
    if n == u64::MAX { Err(()) } else { Ok(()) }
}

/// Processor cores, this one included. They never change while a program runs.
pub fn cores() -> usize {
    static CORES: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
    let mut n = CORES.load(Ordering::Relaxed);
    if n == 0 {
        // SAFETY: the call takes no address.
        n = unsafe { syscall(call::CORES, 0, 0, 0, 0).0 as usize };
        CORES.store(n, Ordering::Relaxed);
    }
    n
}

/// Bytes the heap started with: what is left of the job's memory budget.
pub fn heap_size() -> usize {
    HEAP_SIZE.load(Ordering::Relaxed)
}

static HEAP_SIZE: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

/// The command line: the program's name, then its arguments.
pub fn args() -> &'static str {
    // SAFETY: the call takes no address.
    let (at, len) = unsafe { syscall(call::ARGS, 0, 0, 0, 0) };
    // SAFETY: the kernel wrote it into the program's own memory, which stays.
    core::str::from_utf8(unsafe { core::slice::from_raw_parts(at as *const u8, len as usize) }).unwrap_or("")
}

/// End the job as done, with `result` as what it gave.
pub fn finish(result: &str) -> ! {
    // SAFETY: the call reads `result`.
    unsafe { syscall(call::FINISH, result.as_ptr() as u64, result.len() as u64, 0, 0) };
    // The kernel never returns from FINISH.
    loop {}
}

/// Work on all cores. The other cores run `helper` in user mode on stacks of
/// this program's; the kernel only lets them in and takes them back out.
pub mod parallel {
    use super::{call, syscall};
    use alloc::vec::Vec;
    use core::cell::UnsafeCell;
    use core::sync::atomic::{AtomicUsize, Ordering};

    const STACK: usize = 64 << 10;

    struct Work<'a> {
        next: AtomicUsize,
        parts: usize,
        work: &'a (dyn Fn(usize) + Sync),
    }

    impl Work<'_> {
        fn take_parts(&self) {
            loop {
                let i = self.next.fetch_add(1, Ordering::Relaxed);
                if i >= self.parts {
                    return;
                }
                (self.work)(i);
            }
        }
    }

    /// Where helpers start, with the shared work as argument.
    extern "efiapi" fn helper(work: *const Work<'static>) -> ! {
        // SAFETY: `run` keeps the work alive until every helper has called DONE.
        unsafe { (*work).take_parts() };
        unsafe { syscall(call::DONE, 0, 0, 0, 0) };
        // The kernel never returns from DONE.
        loop {}
    }

    struct Stacks(UnsafeCell<Vec<u8>>);
    // Only the program's own thread uses the list; helpers only run on the stacks.
    // SAFETY: see above.
    unsafe impl Sync for Stacks {}
    static STACKS: Stacks = Stacks(UnsafeCell::new(Vec::new()));

    /// Calls `work` for every number below `parts`, spread over the cores, and
    /// `beside` on this one meanwhile: an `ai::parallel::Runner`, for `set_runner`.
    pub fn run(parts: usize, work: &(dyn Fn(usize) + Sync), beside: &mut dyn FnMut()) {
        let shared = Work { next: AtomicUsize::new(0), parts, work };
        let cores = super::cores();
        // SAFETY: only this thread uses the list, and never while helpers run.
        let stacks = unsafe { &mut *STACKS.0.get() };
        if stacks.len() < cores * STACK + 16 {
            *stacks = alloc::vec![0; cores * STACK + 16];
        }
        let base = (stacks.as_ptr() as u64 + 15) & !15;
        let entry = helper as extern "efiapi" fn(*const Work<'static>) -> ! as usize as u64;
        let at = &shared as *const Work as u64;
        // SAFETY: `shared` and the stacks stay until WAIT below: this function does not return
        // before.
        let joined = cores > 1 && parts > 1 && unsafe { syscall(call::SHARE, entry, at, base, STACK as u64).0 == 1 };
        beside();
        shared.take_parts();
        if joined {
            // SAFETY: the call takes no address, and returns once no helper uses `shared`.
            unsafe { syscall(call::WAIT, 0, 0, 0, 0) };
        }
    }
}

pub struct Out;

impl Write for Out {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        write(s.as_bytes());
        Ok(())
    }
}

#[macro_export]
macro_rules! print {
    ($($t:tt)*) => {{ let _ = core::fmt::Write::write_fmt(&mut $crate::Out, format_args!($($t)*)); }};
}

#[macro_export]
macro_rules! println {
    ($($t:tt)*) => { $crate::print!("{}\n", format_args!($($t)*)) };
}

/// The program's entry. `$main` returns the exit code.
#[macro_export]
macro_rules! main {
    ($main:path) => {
        #[export_name = "efi_main"]
        pub extern "efiapi" fn __ironmind_start(_: usize, _: usize) -> usize {
            // SAFETY: the first thing the program does, once.
            unsafe { $crate::start_heap() };
            let code: i32 = $main();
            $crate::exit(code)
        }
    };
}

/// The program runs alone in its address space, with one thread, so the heap
/// needs no lock.
///
/// Beside it, the address from which on the heap was never used: the kernel
/// hands it over cleared, so `alloc_zeroed` need not clear that part again.
struct Alloc(UnsafeCell<Heap>, AtomicUsize);
// SAFETY: see above. Helpers must not allocate, see `parallel`.
unsafe impl Sync for Alloc {}

#[global_allocator]
static HEAP: Alloc = Alloc(UnsafeCell::new(Heap::empty()), AtomicUsize::new(0));

/// Room for the allocator's note at the start of free memory.
const NOTE: usize = 16;

// SAFETY: one thread uses the heap, which hands out memory that no one else has.
unsafe impl GlobalAlloc for Alloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let Ok(p) = (*self.0.get()).allocate_first_fit(layout) else { return core::ptr::null_mut() };
        // The allocator keeps a note of two words in the free memory that follows.
        let end = (p.as_ptr() as usize + layout.size()).next_multiple_of(NOTE) + NOTE;
        self.1.fetch_max(end, Ordering::Relaxed);
        p.as_ptr()
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let clean = self.1.load(Ordering::Relaxed);
        let p = self.alloc(layout);
        if !p.is_null() {
            p.write_bytes(0, clean.saturating_sub(p as usize).min(layout.size()));
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        (*self.0.get()).deallocate(core::ptr::NonNull::new_unchecked(p), layout)
    }
}

/// Take the memory the kernel set aside for the heap. Called by `main!`.
///
/// # Safety
/// Only once, before anything is allocated.
pub unsafe fn start_heap() {
    let (start, size) = syscall(call::HEAP, 0, 0, 0, 0);
    HEAP_SIZE.store(size as usize, Ordering::Relaxed);
    if size > 0 {
        (*HEAP.0.get()).init(start as *mut u8, size as usize);
        HEAP.1.store(start as usize + 2 * NOTE, Ordering::Relaxed);
    }
}

/// Up to 160 bytes of a message, without allocating: the heap may be what failed.
struct Short {
    bytes: [u8; 160],
    len: usize,
}

impl Write for Short {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for &b in s.as_bytes() {
            if self.len < self.bytes.len() {
                self.bytes[self.len] = b;
                self.len += 1;
            }
        }
        Ok(())
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    let mut text = Short { bytes: [0; 160], len: 0 };
    let _ = write!(text, "{}", info.message());
    // SAFETY: the call reads the text.
    unsafe { syscall(call::FAIL, text.bytes.as_ptr() as u64, text.len as u64, 0, 0) };
    // The kernel never returns from FAIL.
    loop {}
}
