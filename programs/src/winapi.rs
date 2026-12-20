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
unsafe impl Sync for TlsDirectory {}
type Callback = unsafe extern "system" fn(*mut c_void, u32, *mut c_void);
#[repr(transparent)]
struct List([Option<Callback>; 2]);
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
    unsafe { WriteFile(GetStdHandle(-11i32 as u32), text.as_ptr(), text.len() as u32, &mut n, null_mut()) };
}

fn check(ok: bool, what: &str) {
    if !ok {
        say("failed: ");
        say(what);
        say("\n");
        unsafe { ExitProcess(1) };
    }
}

fn gs(offset: usize) -> usize {
    let v;
    unsafe { asm!("mov {}, gs:[{}]", out(reg) v, in(reg) offset, options(nostack, readonly)) };
    v
}

#[export_name = "efi_main"]
pub extern "efiapi" fn main(_: usize, _: usize) -> usize {
    unsafe {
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
    unsafe { ExitProcess(101) }
}
