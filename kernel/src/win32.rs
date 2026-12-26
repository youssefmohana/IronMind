//! The kernel32 functions Windows programs call: output, files, memory, thread-
//! local storage, time, and what the start-up code of MSVC and MinGW programs
//! asks for. Every address a program passes is checked to lie in its own memory.
//!
//! Programs have one thread, so critical sections need no work.
//! shortcut: files are read whole at CreateFile and written whole at
//! CloseHandle, in the program's own memory; stream them once programs open
//! files larger than their budget.

use crate::interrupts::Frame;
use crate::sched;
use crate::windows::{output, slow, Program};
use crate::{cpu, storage};

/// (library, function) for each kernel call number.
pub const FUNCTIONS: [(&str, &str); 46 + crate::win32_rt::FUNCTIONS.len()] = {
    const K: &str = "kernel32.dll";
    [
        (K, "GetStdHandle"), (K, "WriteFile"), (K, "ExitProcess"), (K, "ReadFile"),
        (K, "CreateFileA"), (K, "CreateFileW"), (K, "CloseHandle"), (K, "GetFileSize"),
        (K, "GetFileSizeEx"), (K, "SetFilePointer"), (K, "DeleteFileA"), (K, "FlushFileBuffers"),
        (K, "TlsAlloc"), (K, "TlsFree"), (K, "TlsGetValue"), (K, "TlsSetValue"),
        (K, "GetProcessHeap"), (K, "HeapAlloc"), (K, "HeapFree"), (K, "HeapReAlloc"),
        (K, "HeapSize"), (K, "VirtualAlloc"), (K, "VirtualFree"), (K, "GetLastError"),
        (K, "SetLastError"), (K, "QueryPerformanceCounter"), (K, "QueryPerformanceFrequency"), (K, "GetTickCount"),
        (K, "GetTickCount64"), (K, "Sleep"), (K, "GetCurrentProcessId"), (K, "GetCurrentThreadId"),
        (K, "GetCurrentProcess"), (K, "GetCurrentThread"), (K, "InitializeCriticalSection"), (K, "InitializeCriticalSectionAndSpinCount"),
        (K, "InitializeCriticalSectionEx"), (K, "EnterCriticalSection"), (K, "LeaveCriticalSection"), (K, "DeleteCriticalSection"),
        (K, "IsDebuggerPresent"), (K, "SetUnhandledExceptionFilter"), (K, "GetModuleHandleA"), (K, "GetModuleHandleW"),
        (K, "GetSystemTimeAsFileTime"), (K, "GetCommandLineA"),
        // The rest are in `win32_rt`, in its order.
        (K, "RtlCaptureContext"), (K, "RtlLookupFunctionEntry"), (K, "RtlVirtualUnwind"), (K, "UnhandledExceptionFilter"), 
        (K, "GetStartupInfoW"), (K, "IsProcessorFeaturePresent"), (K, "TerminateProcess"), (K, "InitializeSListHead"), 
        (K, "WriteConsoleW"), (K, "RtlUnwindEx"), (K, "FreeLibrary"), (K, "GetProcAddress"), 
        (K, "LoadLibraryExW"), (K, "EncodePointer"), (K, "DecodePointer"), (K, "RaiseException"), 
        (K, "RtlPcToFileHeader"), (K, "GetModuleHandleExW"), (K, "GetModuleFileNameW"), (K, "GetCommandLineW"), 
        (K, "FlsAlloc"), (K, "FlsGetValue"), (K, "FlsSetValue"), (K, "FlsFree"), 
        (K, "VirtualProtect"), (K, "CompareStringW"), (K, "LCMapStringW"), (K, "GetFileType"), 
        (K, "FindClose"), (K, "FindFirstFileExW"), (K, "FindNextFileW"), (K, "IsValidCodePage"), 
        (K, "GetACP"), (K, "GetOEMCP"), (K, "GetCPInfo"), (K, "MultiByteToWideChar"), 
        (K, "WideCharToMultiByte"), (K, "GetEnvironmentStringsW"), (K, "FreeEnvironmentStringsW"), (K, "SetEnvironmentVariableW"), 
        (K, "SetStdHandle"), (K, "GetStringTypeW"), (K, "GetConsoleOutputCP"), (K, "GetConsoleMode"), 
        (K, "SetFilePointerEx"), (K, "ReadConsoleW"), (K, "SetEndOfFile"),
    ]
};
pub const EXIT_PROCESS: u64 = 2;

const STDIN: u64 = 0x10;
const STDOUT: u64 = 0x14;
const STDERR: u64 = 0x18;
const PROCESS_HEAP: u64 = 0x5_0000;
const FIRST_FILE: u64 = 0x100;
pub const FILES: usize = 8;
pub const TLS_SLOTS: usize = 64;
/// In the thread block: TlsSlots, as in Windows.
pub const TEB_TLS_SLOTS: usize = 0x1480;
const INVALID: u64 = u64::MAX;
const TRUE: u64 = 1;
const MEM_RELEASE: u64 = 0x8000;
const PAGE: usize = 4096;
// Windows error codes for GetLastError.
const FILE_NOT_FOUND: u32 = 2;
const TOO_MANY_FILES: u32 = 4;
const INVALID_HANDLE: u32 = 6;
const NOT_ENOUGH_MEMORY: u32 = 8;
const INVALID_PARAMETER: u32 = 87;

/// An open file: its whole contents in the program's memory.
#[derive(Clone, Copy)]
pub struct File {
    path: crate::sched::Text,
    data: usize,
    cap: usize,
    len: usize,
    pos: usize,
    changed: bool,
}

/// A call that ends the program, with why.
pub type Fault = &'static str;

/// Run kernel32 function `n` for program `p`. Returns what goes to rax.
pub fn call(p: &mut Program, n: u64, frame: &mut Frame) -> Result<u64, Fault> {
    let (rcx, rdx, r8, r9) = (frame.regs[12], frame.regs[11], frame.regs[7], frame.regs[6]);
    // Arguments past the fourth are on the program's stack, above the return
    // address and the 32 bytes of shadow space.
    let arg = |p: &Program, i: u64| -> Result<u64, Fault> {
        let at = frame.rsp + 8 * i;
        p.read(at).map(u64::from_le_bytes).ok_or("passed arguments outside its memory")
    };
    let put32 = |p: &Program, at: u64, v: u32| -> Result<(), Fault> {
        if at == 0 {
            return Ok(());
        }
        p.write(at, &v.to_le_bytes()).ok_or("passed an address outside its memory")
    };
    let put64 = |p: &Program, at: u64, v: u64| -> Result<(), Fault> {
        p.write(at, &v.to_le_bytes()).ok_or("passed an address outside its memory")
    };
    let name = FUNCTIONS.get(n as usize).map_or("", |f| f.1);
    Ok(match name {
        "GetStdHandle" => match rcx as u32 as i32 {
            -10 => STDIN,
            -11 => STDOUT,
            -12 => STDERR,
            _ => INVALID,
        },
        "WriteFile" => {
            let len = r8 & 0xFFFF_FFFF;
            let bytes = p.bytes(rdx, len).ok_or("passed WriteFile an address outside its memory")?;
            let done = match rcx {
                STDOUT | STDERR => {
                    bytes.iter().for_each(|&b| output(p, b));
                    true
                }
                h => match file(p, h) {
                    Some(i) => write_file(p, i, bytes),
                    None => p.fail(INVALID_HANDLE),
                },
            };
            if done {
                put32(p, r9, len as u32)?;
            }
            done as u64
        }
        "ReadFile" => {
            let len = r8 & 0xFFFF_FFFF;
            if !p.check_out(rdx, len) {
                return Err("passed ReadFile an address outside its memory");
            }
            let got = match (rcx, file(p, rcx)) {
                (STDIN, _) => Some(0), // no keyboard for programs yet: the end of input
                (_, Some(i)) => {
                    let f = p.files[i].as_mut().ok_or("lost a file")?;
                    let n = (len as usize).min(f.len - f.pos.min(f.len));
                    let (from, n) = (f.data + f.pos, n);
                    f.pos += n;
                    p.bytes(from as u64, n as u64).and_then(|b| p.write(rdx, b)).ok_or("lost a file")?;
                    Some(n)
                }
                _ => None,
            };
            match got {
                Some(n) => {
                    put32(p, r9, n as u32)?;
                    TRUE
                }
                None => p.fail(INVALID_HANDLE) as u64,
            }
        }
        "CreateFileA" | "CreateFileW" => {
            let path = path_arg(p, rcx, name == "CreateFileW").ok_or("passed CreateFile a name outside its memory")?;
            let disposition = arg(p, 5)? as u32;
            open(p, &path, disposition)
        }
        "CloseHandle" => match file(p, rcx) {
            Some(i) => close(p, i) as u64,
            None => TRUE,
        },
        "FlushFileBuffers" => match file(p, rcx) {
            Some(i) => save(p, i) as u64,
            None => TRUE,
        },
        "GetFileSize" => match file(p, rcx).and_then(|i| p.files[i]) {
            Some(f) => {
                put32(p, rdx, 0)?;
                f.len as u64
            }
            None => p.fail(INVALID_HANDLE) as u64 | 0xFFFF_FFFF,
        },
        "GetFileSizeEx" => match file(p, rcx).and_then(|i| p.files[i]) {
            Some(f) => {
                put64(p, rdx, f.len as u64)?;
                TRUE
            }
            None => p.fail(INVALID_HANDLE) as u64,
        },
        "SetFilePointer" => {
            let high = p.read(r8).map_or(0, i32::from_le_bytes);
            let distance = (high as i64) << 32 | (rdx as u32 as i64);
            let distance = if r8 == 0 { rdx as u32 as i32 as i64 } else { distance };
            match file(p, rcx) {
                Some(i) => {
                    let f = p.files[i].as_mut().ok_or("lost a file")?;
                    let from = match r9 {
                        0 => 0,
                        1 => f.pos as i64,
                        2 => f.len as i64,
                        _ => return Ok(p.fail(INVALID_PARAMETER) as u64 | 0xFFFF_FFFF),
                    };
                    match from.checked_add(distance).filter(|&n| n >= 0) {
                        Some(n) => {
                            f.pos = n as usize;
                            put32(p, r8, (n >> 32) as u32)?;
                            n as u64 & 0xFFFF_FFFF
                        }
                        None => p.fail(INVALID_PARAMETER) as u64 | 0xFFFF_FFFF,
                    }
                }
                None => p.fail(INVALID_HANDLE) as u64 | 0xFFFF_FFFF,
            }
        }
        "DeleteFileA" => {
            let path = path_arg(p, rcx, false).ok_or("passed DeleteFile a name outside its memory")?;
            slow(|| storage::remove(&path)).is_ok() as u64
        }
        "TlsAlloc" => match (0..TLS_SLOTS).find(|&i| p.tls_used >> i & 1 == 0) {
            Some(i) => {
                p.tls_used |= 1 << i;
                *tls_slot(p, i) = 0;
                i as u64
            }
            None => 0xFFFF_FFFF,
        },
        "TlsFree" => {
            let ok = (rcx as usize) < TLS_SLOTS && p.tls_used >> rcx & 1 == 1;
            if ok {
                p.tls_used &= !(1 << rcx);
            }
            ok as u64
        }
        "TlsGetValue" if (rcx as usize) < TLS_SLOTS => {
            p.last_error = 0;
            *tls_slot(p, rcx as usize)
        }
        "TlsSetValue" if (rcx as usize) < TLS_SLOTS => {
            *tls_slot(p, rcx as usize) = rdx;
            TRUE
        }
        "TlsGetValue" => p.fail(INVALID_PARAMETER) as u64,
        "TlsSetValue" => p.fail(INVALID_PARAMETER) as u64,
        "GetProcessHeap" => PROCESS_HEAP,
        "HeapAlloc" => alloc(p, r8 as usize, 16).map_or_else(|| p.fail(NOT_ENOUGH_MEMORY) as u64, |a| a as u64),
        "HeapFree" => (r8 == 0 || p.blocks.as_mut().is_some_and(|b| b.free(r8 as usize))) as u64,
        "HeapSize" => p.blocks.as_ref().and_then(|b| b.size(r8 as usize)).map_or(INVALID, |s| s as u64),
        "HeapReAlloc" => {
            let old = p.blocks.as_ref().and_then(|b| b.size(r8 as usize));
            match (old, alloc(p, r9 as usize, 16)) {
                (Some(old), Some(new)) => {
                    let kept = p.bytes(r8, old.min(r9 as usize) as u64).ok_or("lost a block")?;
                    p.write(new as u64, kept);
                    p.blocks.as_mut().map(|b| b.free(r8 as usize));
                    new as u64
                }
                (None, Some(new)) => {
                    p.blocks.as_mut().map(|b| b.free(new));
                    p.fail(INVALID_PARAMETER) as u64
                }
                _ => p.fail(NOT_ENOUGH_MEMORY) as u64,
            }
        }
        "VirtualAlloc" if rcx == 0 => {
            let size = (rdx as usize).checked_next_multiple_of(PAGE).unwrap_or(usize::MAX);
            alloc(p, size, PAGE).map_or_else(|| p.fail(NOT_ENOUGH_MEMORY) as u64, |a| a as u64)
        }
        // shortcut: no reserving an address first and committing it later; add it when a program needs it.
        "VirtualAlloc" => p.fail(INVALID_PARAMETER) as u64,
        "VirtualFree" => (r8 & MEM_RELEASE == 0 || p.blocks.as_mut().is_some_and(|b| b.free(rcx as usize))) as u64,
        "GetLastError" => p.last_error as u64,
        "SetLastError" => {
            p.last_error = rcx as u32;
            0
        }
        "QueryPerformanceCounter" => {
            put64(p, rcx, cpu::uptime_micros())?;
            TRUE
        }
        "QueryPerformanceFrequency" => {
            put64(p, rcx, 1_000_000)?;
            TRUE
        }
        "GetTickCount" => cpu::uptime_ms() & 0xFFFF_FFFF,
        "GetTickCount64" => cpu::uptime_ms(),
        "Sleep" => {
            let ticks = (rcx as u32 as u64 * crate::interrupts::TICKS_PER_SECOND as u64).div_ceil(1000);
            slow(|| sched::sleep(ticks));
            0
        }
        "GetCurrentProcessId" | "GetCurrentThreadId" => p.id as u64,
        "GetCurrentProcess" => u64::MAX,
        "GetCurrentThread" => u64::MAX - 1,
        "InitializeCriticalSection" | "EnterCriticalSection" | "LeaveCriticalSection" | "DeleteCriticalSection" => 0,
        "InitializeCriticalSectionAndSpinCount" | "InitializeCriticalSectionEx" => TRUE,
        "IsDebuggerPresent" | "SetUnhandledExceptionFilter" => 0,
        "GetModuleHandleA" | "GetModuleHandleW" => if rcx == 0 { p.start as u64 } else { 0 },
        // Time since 1601 in 100 ns steps. shortcut: counted from boot; use the clock once programs need dates.
        "GetSystemTimeAsFileTime" => {
            put64(p, rcx, cpu::uptime_micros() * 10)?;
            0
        }
        "GetCommandLineA" => p.command_line as u64,
        _ => return crate::win32_rt::call(p, name, frame),
    })
}

impl Program {
    /// Zeroed memory from the program's heap.
    pub fn alloc_zeroed(&mut self, size: usize) -> Option<usize> {
        alloc(self, size, 16)
    }

    /// The command line as UTF-16, made once on the program's heap.
    pub fn command_line_wide(&mut self) -> Option<usize> {
        if self.command_line_wide == 0 {
            // SAFETY: the kernel wrote it with its zero into a page that the program cannot write.
            let line = unsafe { core::ffi::CStr::from_ptr(self.command_line as *const core::ffi::c_char) };
            let units: alloc::vec::Vec<u8> = line.to_string_lossy().encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
            let at = alloc(self, units.len(), 16)?;
            self.write(at as u64, &units)?;
            self.command_line_wide = at;
        }
        Some(self.command_line_wide)
    }

    /// End file `h` where its position is.
    pub fn truncate_file(&mut self, h: u64) -> Option<()> {
        let f = self.files[file(self, h)?].as_mut()?;
        (f.len, f.changed) = (f.pos.min(f.len), true);
        Some(())
    }
}

/// The program's TlsSlots entry `i`, in its thread block.
fn tls_slot(p: &Program, i: usize) -> &'static mut u64 {
    // SAFETY: the thread block is in the program's memory, which stays until it ends.
    unsafe { &mut *((p.teb + TEB_TLS_SLOTS + 8 * i) as *mut u64) }
}

fn alloc(p: &mut Program, size: usize, align: usize) -> Option<usize> {
    // `free` never adds to the count, so this holds for good.
    let at = p.blocks.as_mut().filter(|b| b.count() + 2 <= p.most_blocks)?.alloc(size, align)?;
    let size = p.blocks.as_ref()?.size(at)?;
    p.bytes_mut(at as u64, size as u64)?.fill(0);
    Some(at)
}

fn file(p: &Program, h: u64) -> Option<usize> {
    let i = h.checked_sub(FIRST_FILE)? as usize / 4;
    (h % 4 == 0 && i < FILES && p.files[i].is_some()).then_some(i)
}

/// A Windows file name as an IronMind path: "C:\dir\x.txt" and "dir\x.txt" become "/dir/x.txt".
fn path_arg(p: &Program, at: u64, wide: bool) -> Option<alloc::string::String> {
    let unit = if wide { 2 } else { 1 };
    let mut name = alloc::string::String::new();
    for i in 0..260u64 {
        let a = at.checked_add(i * unit)?;
        let c = if wide { u16::from_le_bytes(p.read(a)?) as u32 } else { p.read::<1>(a)?[0] as u32 };
        if c == 0 {
            break;
        }
        name.push(char::from_u32(c).unwrap_or('?'));
    }
    let name = name.replace('\\', "/");
    let name = match name.as_bytes() {
        [_, b':', ..] => &name[2..],
        _ => &name[..],
    };
    Some(if name.starts_with('/') { name.into() } else { alloc::format!("/{name}") })
}

fn open(p: &mut Program, path: &str, disposition: u32) -> u64 {
    const CREATE_NEW: u32 = 1;
    const CREATE_ALWAYS: u32 = 2;
    const OPEN_EXISTING: u32 = 3;
    const OPEN_ALWAYS: u32 = 4;
    const TRUNCATE_EXISTING: u32 = 5;
    let Some(i) = p.files.iter().position(Option::is_none) else {
        return p.fail(TOO_MANY_FILES) as u64 | INVALID;
    };
    let existing = slow(|| storage::size(path));
    let keep = match disposition {
        CREATE_NEW if existing.is_ok() => return p.fail(80) as u64 | INVALID, // ERROR_FILE_EXISTS
        OPEN_EXISTING | TRUNCATE_EXISTING if existing.is_err() => return p.fail(FILE_NOT_FOUND) as u64 | INVALID,
        OPEN_EXISTING | OPEN_ALWAYS => true,
        CREATE_NEW | CREATE_ALWAYS | TRUNCATE_EXISTING => false,
        _ => return p.fail(INVALID_PARAMETER) as u64 | INVALID,
    };
    let len = if keep { existing.unwrap_or(0) as usize } else { 0 };
    let cap = len.max(PAGE);
    let Some(data) = alloc(p, cap, 16) else { return p.fail(NOT_ENOUGH_MEMORY) as u64 | INVALID };
    if len > 0 {
        // Straight into the program's memory: the kernel may have less than the file takes.
        let read = p.bytes_mut(data as u64, len as u64).map(|into| slow(|| storage::read_into(path, into)));
        if read != Some(Ok(len)) {
            p.blocks.as_mut().map(|b| b.free(data));
            return p.fail(FILE_NOT_FOUND) as u64 | INVALID;
        }
    }
    let path = crate::sched::Text::new(format_args!("{path}"));
    p.files[i] = Some(File { path, data, cap, len, pos: 0, changed: !keep });
    FIRST_FILE + 4 * i as u64
}

fn write_file(p: &mut Program, i: usize, bytes: &[u8]) -> bool {
    let Some(mut f) = p.files[i] else { return false };
    let Some(end) = f.pos.checked_add(bytes.len()) else { return p.fail(INVALID_PARAMETER) };
    if end > f.cap {
        let cap = end.max(2 * f.cap);
        let Some(data) = alloc(p, cap, 16) else { return p.fail(NOT_ENOUGH_MEMORY) };
        p.bytes(f.data as u64, f.len as u64).and_then(|old| p.write(data as u64, old));
        p.blocks.as_mut().map(|b| b.free(f.data));
        (f.data, f.cap) = (data, cap);
    }
    p.write((f.data + f.pos) as u64, bytes);
    f.pos = end;
    f.len = f.len.max(end);
    f.changed = true;
    p.files[i] = Some(f);
    true
}

fn save(p: &mut Program, i: usize) -> bool {
    let Some(mut f) = p.files[i] else { return false };
    if f.changed {
        let Some(data) = p.bytes(f.data as u64, f.len as u64) else { return false };
        if slow(|| storage::write(f.path.as_str(), data)).is_err() {
            return p.fail(5); // ERROR_ACCESS_DENIED
        }
        f.changed = false;
        p.files[i] = Some(f);
    }
    true
}

fn close(p: &mut Program, i: usize) -> bool {
    let saved = save(p, i);
    if let Some(f) = p.files[i].take() {
        p.blocks.as_mut().map(|b| b.free(f.data));
    }
    saved
}
