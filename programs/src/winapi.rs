//! A Windows program, as MSVC and MinGW programs are: it imports kernel32.dll
//! by name, keeps thread-local storage through a TLS directory with a callback,
//! and reaches its thread block through GS. The tests run it on IronMind.
#![no_std]
#![no_main]

use core::arch::asm;
use core::ffi::c_void;
use core::ptr::{addr_of, addr_of_mut, null_mut};

type Handle = isize;

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetStdHandle(n: u32) -> Handle;
    fn WriteFile(h: Handle, buf: *const u8, len: u32, written: *mut u32, overlapped: *mut c_void) -> i32;
    fn ExitProcess(code: u32) -> !;
    fn GetProcessHeap() -> Handle;
    fn HeapAlloc(heap: Handle, flags: u32, size: usize) -> *mut u8;
    fn HeapReAlloc(heap: Handle, flags: u32, p: *mut u8, size: usize) -> *mut u8;
    fn HeapSize(heap: Handle, flags: u32, p: *mut u8) -> usize;
    fn HeapFree(heap: Handle, flags: u32, p: *mut u8) -> i32;
    fn VirtualAlloc(at: *mut c_void, size: usize, kind: u32, protect: u32) -> *mut u8;
    fn VirtualFree(at: *mut u8, size: usize, kind: u32) -> i32;
    fn TlsAlloc() -> u32;
    fn TlsSetValue(i: u32, v: *mut c_void) -> i32;
    fn TlsGetValue(i: u32) -> *mut c_void;
    fn CreateFileA(name: *const u8, access: u32, share: u32, security: *mut c_void, disposition: u32, flags: u32, template: Handle) -> Handle;
    fn ReadFile(h: Handle, buf: *mut u8, len: u32, read: *mut u32, overlapped: *mut c_void) -> i32;
    fn CloseHandle(h: Handle) -> i32;
    fn GetFileSize(h: Handle, high: *mut u32) -> u32;
    fn SetFilePointer(h: Handle, distance: i32, high: *mut i32, method: u32) -> u32;
    fn QueryPerformanceCounter(count: *mut i64) -> i32;
    fn GetLastError() -> u32;
    fn GetCommandLineA() -> *const u8;
    fn MultiByteToWideChar(page: u32, flags: u32, from: *const u8, len: i32, to: *mut u16, room: i32) -> i32;
    fn WriteConsoleW(h: Handle, text: *const u16, len: u32, written: *mut u32, reserved: *mut c_void) -> i32;
    fn SetFilePointerEx(h: Handle, distance: i64, new: *mut i64, method: u32) -> i32;
}

// The TLS directory, as MSVC's start-up code defines it: the linker finds
// `_tls_used` and points the program's TLS directory at it.
#[repr(C)]
struct TlsDirectory {
    start: *const u8,
    end: *const u8,
    index: *const u32,
    callbacks: *const Option<Callback>,
    zeros: u32,
    flags: u32,
}
// SAFETY: only the loader reads it.
unsafe impl Sync for TlsDirectory {}
type Callback = unsafe extern "system" fn(*mut c_void, u32, *mut c_void);
#[repr(transparent)]
struct List([Option<Callback>; 2]);
// SAFETY: only the loader reads it.
unsafe impl Sync for List {}

#[link_section = ".tls"]
#[used]
static TEMPLATE: [u8; 8] = [7; 8];
#[no_mangle]
static mut _tls_index: u32 = 0xFFFF;
static mut ATTACHED: u32 = 0;
static CALLBACKS: List = List([Some(attach), None]);
#[no_mangle]
#[used]
static _tls_used: TlsDirectory = TlsDirectory {
    start: TEMPLATE.as_ptr(),
    // SAFETY: one past its 8 bytes.
    end: unsafe { TEMPLATE.as_ptr().add(8) },
    index: addr_of!(_tls_index),
    callbacks: CALLBACKS.0.as_ptr(),
    zeros: 8,
    flags: 0,
};

unsafe extern "system" fn attach(_: *mut c_void, reason: u32, _: *mut c_void) {
    *addr_of_mut!(ATTACHED) = reason;
}

fn say(text: &str) {
    let mut n = 0;
    // SAFETY: the call reads `text` and writes `n`.
    unsafe { WriteFile(GetStdHandle(-11i32 as u32), text.as_ptr(), text.len() as u32, &mut n, null_mut()) };
}

fn check(ok: bool, what: &str) {
    if !ok {
        say("failed: ");
        say(what);
        say("\n");
        // SAFETY: never returns.
        unsafe { ExitProcess(1) };
    }
}

fn gs(offset: usize) -> usize {
    let v;
    // SAFETY: only reads the thread block, which every Windows program has there.
    unsafe { asm!("mov {}, gs:[{}]", out(reg) v, in(reg) offset, options(nostack, readonly)) };
    v
}

/// Attacks on what the kernel does for Windows programs, `app winapi.exe <name>`:
/// calls that a real Windows allows, but in amounts or places that no program needs.
unsafe fn attack(name: &[u8]) {
    let heap = GetProcessHeap();
    match name {
        // Each block costs the kernel a note.
        b"many-blocks" => {
            let (mut n, mut last) = (0u32, null_mut::<u8>());
            loop {
                let p = HeapAlloc(heap, 0, 1);
                if p.is_null() {
                    break;
                }
                *(p as *mut *mut u8) = last;
                (last, n) = (p, n + 1);
            }
            // Holes between them cost notes too.
            while !last.is_null() {
                let next = *(last as *mut *mut u8);
                HeapFree(heap, 0, last);
                last = if next.is_null() { next } else { *(next as *mut *mut u8) };
            }
            check(n > 1000, "a thousand blocks");
            say("refused: more blocks\n");
        }
        // Text that goes on for megabytes, by length and up to a zero that never comes.
        b"long-text" | b"endless-text" => {
            const SIZE: usize = 6 << 20;
            let text = VirtualAlloc(null_mut(), SIZE, 0x3000, 4);
            check(!text.is_null(), "VirtualAlloc");
            core::slice::from_raw_parts_mut(text, SIZE).fill(b'A');
            MultiByteToWideChar(65001, 0, text, if name == b"long-text" { SIZE as i32 } else { -1 }, null_mut(), 0);
            say("refused: the text\n");
        }
        // One call that prints for a long time, to be stopped in the middle.
        b"flood" => {
            const SIZE: usize = 12 << 20;
            let text = VirtualAlloc(null_mut(), SIZE, 0x3000, 4);
            check(!text.is_null(), "VirtualAlloc");
            core::slice::from_raw_parts_mut(text as *mut u16, SIZE / 2).fill(0x0645);
            let mut n = 0;
            WriteConsoleW(-1, text as *const u16, SIZE as u32 / 2, &mut n, null_mut());
            say("REACHED: the end of the flood\n");
        }
        // Every function with made up arguments. Most are plausible, as a wild one ends
        // the program at once and the rest would never run.
        [b'w', b'i', b'l', b'd', b' ', seed @ ..] => {
            let mut x = seed.iter().fold(7u64, |s, b| s * 31 + *b as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
            let mut next = || {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x >> 8
            };
            let own = VirtualAlloc(null_mut(), 1 << 20, 0x3000, 4) as u64;
            check(own != 0, "VirtualAlloc");
            let mut given = [own; 16];
            const LAST: u64 = 92;
            // These only end the program, or sleep.
            const NOT: [u64; 5] = [2, 29, 52, 55, 61];
            for i in 0..4000 {
                let mut pick = || match next() % 32 {
                    0..=15 => own + next() % (1 << 20),
                    16..=19 => next() % 300,
                    20 | 21 => next() % (2 << 20),
                    22 | 23 => 0x100 + 4 * (next() % 9), // a file
                    24..=28 => given[next() as usize % 16],
                    29 | 30 => u64::MAX - next() % 3,
                    _ => 0,
                };
                let (a, b, c, d) = (pick(), pick(), pick(), pick());
                // The fifth and sixth argument.
                let more = [0, 0, 0, 0, 0, pick(), pick(), 0];
                let n = next() % (LAST + 1);
                if NOT.contains(&n) {
                    continue;
                }
                let result: u64;
                asm!("xchg rsp, {s}", "int 36", "xchg rsp, {s}", s = inout(reg) more.as_ptr() => _,
                    inlateout("rax") n => result, inlateout("rcx") a => _, inlateout("rdx") b => _, inlateout("r8") c => _, inlateout("r9") d => _,
                    lateout("r10") _, lateout("r11") _);
                given[i % 16] = result;
            }
            say("4000 calls\n");
        }
        // The kernel keeps a word below the stack pointer. This one leaves it address 0.
        b"no-stack" => {
            let f = CreateFileA(b"C:\\attack.txt\0".as_ptr(), 0x4000_0000, 0, null_mut(), 2, 0x80, 0);
            check(f != -1, "CreateFileA");
            asm!("mov rsp, 64", "jmp {f}", f = in(reg) SetFilePointerEx, in("rcx") f, in("rdx") 0, in("r8") 0, in("r9") 0, options(noreturn));
        }
        // A file larger than the kernel's own memory.
        [b'/', ..] => {
            let f = CreateFileA(name.as_ptr(), 0x8000_0000, 1, null_mut(), 3, 0x80, 0);
            if f == -1 {
                return say("refused: the file\n");
            }
            let (mut n, mut at) = (0, [0u8; 4]);
            check(ReadFile(f, at.as_mut_ptr(), 4, &mut n, null_mut()) == 1 && at == *b"GGUF", "ReadFile");
            say("read the file\n");
        }
        _ => check(false, "no such attack"),
    }
    ExitProcess(0)
}

#[export_name = "efi_main"]
pub extern "efiapi" fn main(_: usize, _: usize) -> usize {
    // SAFETY: calls as Windows documents them, on this program's own memory.
    unsafe {
        let line = core::ffi::CStr::from_ptr(GetCommandLineA() as *const _).to_bytes();
        if let Some(space) = line.iter().position(|&b| b == b' ') {
            attack(&line[space + 1..]);
        }
        // Thread-local storage: the callback ran, the index is set, the block has the template.
        check(*addr_of!(ATTACHED) == 1, "TLS callback");
        check(*addr_of!(_tls_index) == 0, "TLS index");
        let block = *(gs(0x58) as *const *const u8);
        check(core::slice::from_raw_parts(block, 16) == [7, 7, 7, 7, 7, 7, 7, 7, 0, 0, 0, 0, 0, 0, 0, 0], "TLS block");
        check(gs(0x30) == *((gs(0x30) + 0x30) as *const usize), "thread block");
        let i = TlsAlloc();
        check(TlsSetValue(i, 0x1234 as *mut c_void) == 1 && TlsGetValue(i) as usize == 0x1234, "TlsGetValue");
        check(gs(0x1480 + 8 * i as usize) == 0x1234, "TlsSlots in the thread block");

        // Memory.
        let heap = GetProcessHeap();
        let p = HeapAlloc(heap, 8, 100);
        check(!p.is_null() && *p == 0 && HeapSize(heap, 0, p) >= 100, "HeapAlloc");
        *p = 42;
        let q = HeapReAlloc(heap, 0, p, 5000);
        check(!q.is_null() && *q == 42 && HeapFree(heap, 0, q) == 1, "HeapReAlloc");
        let page = VirtualAlloc(null_mut(), 3 << 20, 0x3000, 4);
        check(!page.is_null() && page as usize % 4096 == 0, "VirtualAlloc");
        page.add((3 << 20) - 1).write(1);
        check(VirtualFree(page, 0, 0x8000) == 1, "VirtualFree");

        // Files.
        let name = b"C:\\winapi.txt\0".as_ptr();
        let f = CreateFileA(name, 0x4000_0000, 0, null_mut(), 2, 0x80, 0);
        check(f != -1, "CreateFileA for writing");
        let text = b"files from a Windows program";
        let mut n = 0;
        check(WriteFile(f, text.as_ptr(), text.len() as u32, &mut n, null_mut()) == 1 && n == text.len() as u32, "WriteFile to a file");
        check(CloseHandle(f) == 1, "CloseHandle");
        let f = CreateFileA(name, 0x8000_0000, 1, null_mut(), 3, 0x80, 0);
        check(f != -1 && GetFileSize(f, null_mut()) == text.len() as u32, "GetFileSize");
        check(SetFilePointer(f, 6, null_mut(), 0) == 6, "SetFilePointer");
        let mut back = [0u8; 64];
        check(ReadFile(f, back.as_mut_ptr(), 64, &mut n, null_mut()) == 1 && back[..n as usize] == text[6..], "ReadFile");
        CloseHandle(f);
        let missing = CreateFileA(b"/no/such/file\0".as_ptr(), 0x8000_0000, 1, null_mut(), 3, 0x80, 0);
        check(missing == -1 && GetLastError() == 2, "a missing file");

        let mut t = 0;
        check(QueryPerformanceCounter(&mut t) == 1 && t > 0, "QueryPerformanceCounter");
        say("TLS, heap, virtual memory and files work\n");
        ExitProcess(0)
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    say("panic\n");
    // SAFETY: never returns.
    unsafe { ExitProcess(101) }
}
