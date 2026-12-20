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

use core::alloc::{GlobalAlloc, Layout};
use core::arch::asm;
use core::cell::UnsafeCell;
use core::fmt::{self, Write};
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
    unsafe { syscall(call::WRITE, bytes.as_ptr() as u64, bytes.len() as u64, 0, 0) };
}

pub fn exit(code: i32) -> ! {
    unsafe { syscall(call::EXIT, code as u32 as u64, 0, 0, 0) };
    // The kernel never returns from EXIT.
    loop {}
}

/// Microseconds since IronMind started.
pub fn micros() -> u64 {
    unsafe { syscall(call::MICROS, 0, 0, 0, 0).0 }
}

/// Read a file into `buffer`. Returns how many bytes it has, at most `buffer.len()`.
pub fn read(path: &str, buffer: &mut [u8]) -> Result<usize, ()> {
    let (n, _) = unsafe { syscall(call::READ, path.as_ptr() as u64, path.len() as u64, buffer.as_mut_ptr() as u64, buffer.len() as u64) };
    if n == u64::MAX { Err(()) } else { Ok(n as usize) }
}

/// Create or replace a file.
pub fn save(path: &str, data: &[u8]) -> Result<(), ()> {
    let (n, _) = unsafe { syscall(call::SAVE, path.as_ptr() as u64, path.len() as u64, data.as_ptr() as u64, data.len() as u64) };
    if n == u64::MAX { Err(()) } else { Ok(()) }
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
            unsafe { $crate::start_heap() };
            let code: i32 = $main();
            $crate::exit(code)
        }
    };
}

/// The program runs alone in its address space, with one thread, so the heap
/// needs no lock.
struct Alloc(UnsafeCell<Heap>);
unsafe impl Sync for Alloc {}

#[global_allocator]
static HEAP: Alloc = Alloc(UnsafeCell::new(Heap::empty()));

unsafe impl GlobalAlloc for Alloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        (*self.0.get()).allocate_first_fit(layout).map_or(core::ptr::null_mut(), |p| p.as_ptr())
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
    if size > 0 {
        (*HEAP.0.get()).init(start as *mut u8, size as usize);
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
    unsafe { syscall(call::FAIL, text.bytes.as_ptr() as u64, text.len as u64, 0, 0) };
    // The kernel never returns from FAIL.
    loop {}
}
