//! More kernel32 functions: the ones the C runtime calls when MSVC builds it
//! into a program (/MT), for start-up, code pages, wide text, the console and
//! error paths. The C runtime in DLLs (/MD) is `programs/src/crt.rs` instead,
//! which runs in user mode on top of these and `win32`'s.

use crate::interrupts::Frame;
use crate::win32::Fault;
use crate::windows::Program;
use alloc::vec::Vec;

pub const FUNCTIONS: [&str; 47] = [
    "RtlCaptureContext", "RtlLookupFunctionEntry", "RtlVirtualUnwind", "UnhandledExceptionFilter",
    "GetStartupInfoW", "IsProcessorFeaturePresent", "TerminateProcess", "InitializeSListHead",
    "WriteConsoleW", "RtlUnwindEx", "FreeLibrary", "GetProcAddress",
    "LoadLibraryExW", "EncodePointer", "DecodePointer", "RaiseException",
    "RtlPcToFileHeader", "GetModuleHandleExW", "GetModuleFileNameW", "GetCommandLineW",
    "FlsAlloc", "FlsGetValue", "FlsSetValue", "FlsFree",
    "VirtualProtect", "CompareStringW", "LCMapStringW", "GetFileType",
    "FindClose", "FindFirstFileExW", "FindNextFileW", "IsValidCodePage",
    "GetACP", "GetOEMCP", "GetCPInfo", "MultiByteToWideChar",
    "WideCharToMultiByte", "GetEnvironmentStringsW", "FreeEnvironmentStringsW", "SetEnvironmentVariableW",
    "SetStdHandle", "GetStringTypeW", "GetConsoleOutputCP", "GetConsoleMode",
    "SetFilePointerEx", "ReadConsoleW", "SetEndOfFile",
];

const TRUE: u64 = 1;
const UTF8: u64 = 65001;
/// The code page programs see: Windows' Western European one, a byte a character.
const ANSI: u64 = 1252;
const OEM: u64 = 437;
const INVALID: u64 = u64::MAX;
const INVALID_HANDLE: u32 = 6;
const INVALID_PARAMETER: u32 = 87;
const FILE_NOT_FOUND: u32 = 2;
const MOD_NOT_FOUND: u32 = 126;
const PROC_NOT_FOUND: u32 = 127;
const INSUFFICIENT_BUFFER: u32 = 122;
const FILE_TYPE_DISK: u64 = 1;
const FILE_TYPE_CHAR: u64 = 2;
const STARTUP_INFO: u64 = 104;

/// Run function `name` for program `p`. Returns what goes to rax.
pub fn call(p: &mut Program, name: &str, frame: &mut Frame) -> Result<u64, Fault> {
    let (rcx, rdx, r8, r9) = (frame.regs[12], frame.regs[11], frame.regs[7], frame.regs[6]);
    let rsp = frame.rsp;
    // Arguments past the fourth are on the stack: the fifth at rsp + 40, above
    // the return address and the shadow space.
    let arg = |p: &Program, i: u64| -> Result<u64, Fault> {
        let at = rsp + 8 * i;
        p.read(at).map(u64::from_le_bytes).ok_or("passed arguments outside its memory")
    };
    Ok(match name {
        // No unwinding tables are read: the C runtime only asks on its way to
        // ending the program, so the program ends here, with why.
        "RtlCaptureContext" => {
            fill(p, rcx, 0x4D0, 0)?;
            0
        }
        "RtlLookupFunctionEntry" | "RtlVirtualUnwind" => 0,
        "RaiseException" => return Err("raised an exception, which IronMind does not handle yet"),
        "RtlUnwindEx" => return Err("unwound the stack, which IronMind does not support yet"),
        // EXCEPTION_EXECUTE_HANDLER: the C runtime then ends the program.
        "UnhandledExceptionFilter" => 1,
        "TerminateProcess" => return Err("ended itself with TerminateProcess"),
        "GetStartupInfoW" => {
            fill(p, rcx, STARTUP_INFO, 0)?;
            put32(p, rcx, STARTUP_INFO as u32)?;
            0
        }
        // SSE, SSE2 and SSE3; not the fast-fail interrupt, so the C runtime uses its other way.
        "IsProcessorFeaturePresent" => matches!(rcx as u32, 6 | 10 | 13) as u64,
        "InitializeSListHead" => {
            fill(p, rcx, 16, 0)?;
            0
        }
        "WriteConsoleW" => {
            let len = r8 as u32 as u64;
            let bytes = p.bytes(rdx, 2 * len).ok_or("passed WriteConsoleW an address outside its memory")?;
            let mut utf8 = [0; 4];
            let text = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]]));
            for c in char::decode_utf16(text).map(|c| c.unwrap_or('?')) {
                c.encode_utf8(&mut utf8).bytes().for_each(|b| crate::windows::output(p, b));
            }
            put32(p, r9, r8 as u32)?;
            TRUE
        }
        "ReadConsoleW" => {
            put32(p, r9, 0)?;
            TRUE
        }
        // shortcut: no DLLs besides the C runtime; add loading them when a program needs one.
        "LoadLibraryExW" => p.fail(MOD_NOT_FOUND) as u64,
        "GetProcAddress" => p.fail(PROC_NOT_FOUND) as u64,
        "FreeLibrary" => TRUE,
        "EncodePointer" | "DecodePointer" => rcx,
        "RtlPcToFileHeader" => {
            let base = if p.check(rcx, 1) { p.start as u64 } else { 0 };
            put64(p, rdx, base)?;
            base
        }
        "GetModuleHandleExW" => {
            put64(p, r8, p.start as u64)?;
            TRUE
        }
        "GetModuleFileNameW" => {
            let name: Vec<u16> = p.name().encode_utf16().collect();
            let room = r8 as u32 as usize;
            let n = name.len().min(room.saturating_sub(1));
            if room > 0 {
                let mut out = name[..n].to_vec();
                out.push(0);
                give(p, rdx, room, &out)?;
            }
            if n < name.len() {
                p.fail(INSUFFICIENT_BUFFER);
            }
            n as u64
        }
        "GetCommandLineW" => p.command_line_wide().ok_or("ran out of memory for its command line")? as u64,
        // Fiber-local storage is thread-local storage while a program has one thread.
        "FlsAlloc" | "FlsGetValue" | "FlsSetValue" | "FlsFree" => {
            let tls = ["TlsAlloc", "TlsGetValue", "TlsSetValue", "TlsFree"][["FlsAlloc", "FlsGetValue", "FlsSetValue", "FlsFree"].iter().position(|&f| f == name).unwrap_or(0)];
            let index = crate::win32::FUNCTIONS.iter().position(|&(_, f)| f == tls).unwrap_or(0) as u64;
            return crate::win32::call(p, index, frame);
        }
        "VirtualProtect" => {
            put32(p, r9, 4)?; // PAGE_READWRITE
            TRUE
        }
        "CompareStringW" => {
            let a = wide_arg(p, r8, r9 as u32 as i32)?;
            let b = wide_arg(p, arg(p, 5)?, arg(p, 6)? as u32 as i32)?;
            // A length of -1 brings the ending zero along; it is not compared.
            let (a, b) = (a.strip_suffix(&[0]).unwrap_or(&a), b.strip_suffix(&[0]).unwrap_or(&b));
            // CSTR_LESS_THAN, CSTR_EQUAL, CSTR_GREATER_THAN
            match a.cmp(&b) {
                core::cmp::Ordering::Less => 1,
                core::cmp::Ordering::Equal => 2,
                core::cmp::Ordering::Greater => 3,
            }
        }
        "LCMapStringW" => {
            const LOWER: u32 = 0x100;
            const UPPER: u32 = 0x200;
            let text = wide_arg(p, r8, r9 as u32 as i32)?;
            let (to, room) = (arg(p, 5)?, arg(p, 6)? as u32 as usize);
            let mapped: Vec<u16> = text
                .iter()
                .map(|&c| match rdx as u32 {
                    f if f & UPPER != 0 && (b'a' as u16..=b'z' as u16).contains(&c) => c - 32,
                    f if f & LOWER != 0 && (b'A' as u16..=b'Z' as u16).contains(&c) => c + 32,
                    _ => c,
                })
                .collect();
            give(p, to, room, &mapped)?
        }
        "GetStringTypeW" => {
            const CTYPE1: u32 = 1;
            let text = wide_arg(p, rdx, r8 as u32 as i32)?;
            if rcx as u32 != CTYPE1 {
                return Ok(p.fail(INVALID_PARAMETER) as u64);
            }
            let types: Vec<u16> = text.iter().map(|&c| char_type(c)).collect();
            give(p, r9, types.len(), &types)?;
            TRUE
        }
        "GetFileType" => match rcx {
            0x10 | 0x14 | 0x18 => FILE_TYPE_CHAR,
            _ => FILE_TYPE_DISK,
        },
        // Not a console: the C runtime then writes bytes with WriteFile.
        "GetConsoleMode" => p.fail(INVALID_HANDLE) as u64,
        "GetConsoleOutputCP" => UTF8,
        "FindFirstFileExW" => p.fail(FILE_NOT_FOUND) as u64 | INVALID,
        "FindNextFileW" => p.fail(FILE_NOT_FOUND) as u64,
        "FindClose" | "SetEnvironmentVariableW" | "SetStdHandle" => TRUE,
        "IsValidCodePage" => matches!(rcx, ANSI | OEM | UTF8) as u64,
        "GetACP" => ANSI,
        "GetOEMCP" => OEM,
        "GetCPInfo" => {
            // CPINFO: MaxCharSize, DefaultChar[2], LeadByte[12].
            if !matches!(rcx, ANSI | OEM | UTF8) {
                return Ok(p.fail(INVALID_PARAMETER) as u64);
            }
            fill(p, rdx, 20, 0)?;
            put32(p, rdx, if rcx == UTF8 { 4 } else { 1 })?;
            fill(p, rdx + 4, 1, b'?')?;
            TRUE
        }
        "MultiByteToWideChar" => {
            let bytes = narrow_arg(p, r8, r9 as u32 as i32)?;
            let (to, room) = (arg(p, 5)?, arg(p, 6)? as u32 as usize);
            let units: Vec<u16> = if rcx == UTF8 {
                alloc::string::String::from_utf8_lossy(&bytes).encode_utf16().collect()
            } else {
                bytes.iter().map(|&b| b as u16).collect()
            };
            give(p, to, room, &units)?
        }
        "WideCharToMultiByte" => {
            let units = wide_arg(p, r8, r9 as u32 as i32)?;
            let (to, room) = (arg(p, 5)?, arg(p, 6)? as u32 as usize);
            let bytes: Vec<u8> = if rcx == UTF8 {
                char::decode_utf16(units.iter().copied()).map(|c| c.unwrap_or('?')).collect::<alloc::string::String>().into_bytes()
            } else {
                units.iter().map(|&c| if c < 256 { c as u8 } else { b'?' }).collect()
            };
            give(p, to, room, &bytes)?
        }
        // An empty environment: just the ending zero, twice.
        "GetEnvironmentStringsW" => p.alloc_zeroed(4).ok_or("ran out of memory for its environment")? as u64,
        "FreeEnvironmentStringsW" => TRUE,
        "SetFilePointerEx" => {
            let index = crate::win32::FUNCTIONS.iter().position(|&(_, f)| f == "SetFilePointer").unwrap_or(0) as u64;
            // SetFilePointer with the high half by address, in a word of the program's stack below its frame.
            let at = rsp.wrapping_sub(64);
            if at == 0 {
                return Err("has no stack"); // `put32` takes 0 for "not wanted"
            }
            put32(p, at, (rdx >> 32) as u32)?;
            let new_pos = r8;
            (frame.regs[11], frame.regs[7], frame.regs[6]) = (rdx & 0xFFFF_FFFF, at, r9);
            let low = crate::win32::call(p, index, frame)?;
            if low == 0xFFFF_FFFF && p.last_error != 0 {
                return Ok(0);
            }
            let high = p.read(at).map_or(0, u32::from_le_bytes) as u64;
            put64(p, new_pos, high << 32 | low)?;
            TRUE
        }
        "SetEndOfFile" => p.truncate_file(rcx).map_or_else(|| p.fail(INVALID_HANDLE) as u64, |()| TRUE),
        _ => return Err("called an unknown kernel function"),
    })
}

/// C's character classes, as GetStringTypeW's CT_CTYPE1 gives them.
fn char_type(c: u16) -> u16 {
    const UPPER: u16 = 1;
    const LOWER: u16 = 2;
    const DIGIT: u16 = 4;
    const SPACE: u16 = 8;
    const PUNCT: u16 = 0x10;
    const CNTRL: u16 = 0x20;
    const BLANK: u16 = 0x40;
    const XDIGIT: u16 = 0x80;
    const ALPHA: u16 = 0x100;
    let Ok(b) = u8::try_from(c) else { return ALPHA };
    let flags = [
        (b.is_ascii_uppercase(), UPPER | ALPHA),
        (b.is_ascii_lowercase(), LOWER | ALPHA),
        (b.is_ascii_digit(), DIGIT),
        (b.is_ascii_hexdigit(), XDIGIT),
        (b.is_ascii_whitespace() || b == 0x0B, SPACE),
        (b == b' ' || b == b'\t', BLANK),
        (b.is_ascii_punctuation(), PUNCT),
        (b.is_ascii_control(), CNTRL),
    ];
    flags.iter().filter(|(on, _)| *on).fold(0, |t, (_, f)| t | f)
}

fn fill(p: &Program, at: u64, len: u64, value: u8) -> Result<(), Fault> {
    p.bytes_mut(at, len).map(|b| b.fill(value)).ok_or("passed an address outside its memory")
}

fn put32(p: &Program, at: u64, v: u32) -> Result<(), Fault> {
    if at == 0 {
        return Ok(());
    }
    p.write(at, &v.to_le_bytes()).ok_or("passed an address outside its memory")
}

fn put64(p: &Program, at: u64, v: u64) -> Result<(), Fault> {
    if at == 0 {
        return Ok(());
    }
    p.write(at, &v.to_le_bytes()).ok_or("passed an address outside its memory")
}

/// `len` UTF-16 units at `at`.
fn wide(p: &Program, at: u64, len: usize) -> Option<Vec<u16>> {
    p.bytes(at, 2 * len as u64).map(|b| b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect())
}

const TOO_LONG: Fault = "passed more text at once than its memory has room to convert: give it more with --mem";

/// Characters that one call may convert. The copies on the way take up to 2 + 3 + 4 bytes
/// for each, twice that while they grow, and running out halfway would stop the kernel.
fn most_text() -> usize {
    crate::memory::current_free() / 32
}

/// Text passed as (address, length), where length -1 means up to and with a zero.
fn wide_arg(p: &Program, at: u64, len: i32) -> Result<Vec<u16>, Fault> {
    let bad = "passed text outside its memory";
    let most = most_text();
    if len >= 0 {
        return if len as usize <= most { wide(p, at, len as usize).ok_or(bad) } else { Err(TOO_LONG) };
    }
    let mut out = Vec::new();
    loop {
        if out.len() >= most {
            return Err(TOO_LONG);
        }
        let c = wide(p, at + 2 * out.len() as u64, 1).ok_or(bad)?[0];
        out.push(c);
        if c == 0 {
            return Ok(out);
        }
    }
}

fn narrow_arg(p: &Program, at: u64, len: i32) -> Result<Vec<u8>, Fault> {
    let bad = "passed text outside its memory";
    let byte = |i: usize| p.read::<1>(at + i as u64).map(|b| b[0]).ok_or(bad);
    let most = most_text();
    if len >= 0 {
        return if len as usize <= most { (0..len as usize).map(byte).collect() } else { Err(TOO_LONG) };
    }
    let mut out = Vec::new();
    loop {
        if out.len() >= most {
            return Err(TOO_LONG);
        }
        let b = byte(out.len())?;
        out.push(b);
        if b == 0 {
            return Ok(out);
        }
    }
}

/// Write converted text to (to, room), as the conversion functions do: with no
/// room, only say how many units it takes.
fn give<T: Copy>(p: &mut Program, to: u64, room: usize, units: &[T]) -> Result<u64, Fault> {
    if room == 0 {
        return Ok(units.len() as u64);
    }
    if room < units.len() {
        return Ok(p.fail(INSUFFICIENT_BUFFER) as u64);
    }
    let bytes = core::mem::size_of_val(units);
    if !p.check_out(to, bytes as u64) {
        return Err("passed an address outside its memory");
    }
    // SAFETY: checked above; `units` is the kernel's, so the two do not overlap.
    unsafe { core::ptr::copy_nonoverlapping(units.as_ptr() as *const u8, to as *mut u8, bytes) };
    Ok(units.len() as u64)
}
