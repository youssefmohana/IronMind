//! Windows programs: reads 64-bit `.exe` files (the PE format) and lays them out
//! in memory the way Windows does: sections at their places, addresses fixed for
//! where the program landed, and each imported Windows function pointed at the
//! one the host provides. No hardware access, so it is tested on Linux.
//!
//! Only console programs are taken. A program that needs a function the host
//! does not have is refused before it runs, with the names it is missing.
#![cfg_attr(not(test), no_std)]
extern crate alloc;

pub mod heap;

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

/// The largest program accepted, laid out in memory.
pub const MAX_IMAGE: usize = 256 << 20;

const MACHINE_X64: u16 = 0x8664;
const PE32_PLUS: u16 = 0x20B;
const CONSOLE: u16 = 3;
const GUI: u16 = 2;
const EFI_APPLICATION: u16 = 10;
const EXECUTABLE: u16 = 0x2;
const DLL: u16 = 0x2000;
/// A section's rights.
const EXECUTE: usize = 0x2000_0000;
const WRITE: usize = 0x8000_0000;
const EXPORTS: usize = 0;
const IMPORTS: usize = 1;
const RELOCATIONS: usize = 5;
const THREAD_LOCALS: usize = 9;

struct Section {
    at: usize,
    size: usize,
    file_at: usize,
    file_size: usize,
    write: bool,
    execute: bool,
}

/// A piece of a laid-out program and what the program may do with it.
pub struct Part {
    pub at: usize,
    pub size: usize,
    pub write: bool,
    pub execute: bool,
}

/// A checked program, ready to be laid out.
pub struct Image {
    /// Bytes it takes in memory.
    pub size: usize,
    /// Where its code starts, from the start of the image.
    pub entry: usize,
    /// The address the program was built for.
    pub base: u64,
    /// Built for IronMind with `rt`, rather than for Windows.
    pub native: bool,
    headers: usize,
    sections: Vec<Section>,
    /// (place, size) of the tables Windows reads.
    directories: [(usize, usize); 16],
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?))
}
fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}
fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(at..at.checked_add(8)?)?.try_into().ok()?))
}

/// A zero-ended name, at most 255 bytes, as text.
fn name_at(b: &[u8], at: usize) -> Option<&str> {
    let rest = b.get(at..)?;
    let end = rest.iter().take(256).position(|&c| c == 0)?;
    core::str::from_utf8(&rest[..end]).ok()
}

const DAMAGED: &str = "the program file is damaged or not a Windows program";

/// Check a `.exe` file and read what laying it out needs.
pub fn parse(file: &[u8]) -> Result<Image, String> {
    let bad = || DAMAGED.to_string();
    if file.get(..2) != Some(b"MZ") {
        return Err("not a Windows program".into());
    }
    let pe = u32_at(file, 0x3C).ok_or_else(bad)? as usize;
    if file.get(pe..pe.checked_add(4).ok_or_else(bad)?) != Some(b"PE\0\0") {
        return Err(bad());
    }
    let coff = pe + 4;
    if u16_at(file, coff).ok_or_else(bad)? != MACHINE_X64 {
        return Err("only 64-bit x86 programs run on IronMind".into());
    }
    let count = u16_at(file, coff + 2).ok_or_else(bad)? as usize;
    let optional_size = u16_at(file, coff + 16).ok_or_else(bad)? as usize;
    let kind = u16_at(file, coff + 18).ok_or_else(bad)?;
    if kind & EXECUTABLE == 0 || kind & DLL != 0 {
        return Err("this is a library, not a program".into());
    }
    let opt = coff + 20;
    if u16_at(file, opt).ok_or_else(bad)? != PE32_PLUS || optional_size < 112 {
        return Err("only 64-bit programs run on IronMind".into());
    }
    let native = match u16_at(file, opt + 68).ok_or_else(bad)? {
        CONSOLE => false,
        // What Rust's `x86_64-unknown-uefi` target builds: an IronMind program,
        // which calls the kernel directly, see the `rt` crate.
        EFI_APPLICATION => true,
        GUI => return Err("this program opens windows; only console programs run on IronMind yet".into()),
        _ => return Err("this is not a console program".into()),
    };
    let entry = u32_at(file, opt + 16).ok_or_else(bad)? as usize;
    let base = u64_at(file, opt + 24).ok_or_else(bad)?;
    let size = u32_at(file, opt + 56).ok_or_else(bad)? as usize;
    let headers = u32_at(file, opt + 60).ok_or_else(bad)? as usize;
    if size == 0 || size > MAX_IMAGE {
        return Err("the program is too large".into());
    }
    if headers > size || headers > file.len() || entry >= size {
        return Err(bad());
    }
    let listed = (u32_at(file, opt + 108).ok_or_else(bad)? as usize).min(16).min((optional_size - 112) / 8);
    let mut directories = [(0, 0); 16];
    for (i, d) in directories.iter_mut().enumerate().take(listed) {
        let at = u32_at(file, opt + 112 + i * 8).ok_or_else(bad)? as usize;
        let len = u32_at(file, opt + 116 + i * 8).ok_or_else(bad)? as usize;
        if len > 0 && at.checked_add(len).is_none_or(|end| end > size) {
            return Err(bad());
        }
        *d = (at, len);
    }
    let table = opt + optional_size;
    let mut sections = Vec::with_capacity(count.min(96));
    for i in 0..count {
        let s = table + i * 40;
        let field = |k| u32_at(file, s + k).map(|v| v as usize).ok_or_else(bad);
        let (virtual_size, at, file_size, file_at) = (field(8)?, field(12)?, field(16)?, field(20)?);
        let mem_size = if virtual_size == 0 { file_size } else { virtual_size };
        let file_size = file_size.min(mem_size);
        let fits = at.checked_add(mem_size).is_some_and(|end| end <= size)
            && (file_size == 0 || file_at.checked_add(file_size).is_some_and(|end| end <= file.len()));
        if !fits || at < headers {
            return Err(bad());
        }
        let rights = field(36)?;
        // An empty section may name any place in the file.
        let file_at = if file_size == 0 { 0 } else { file_at };
        // Never both: a section that asks for both keeps the right to run.
        let execute = rights & EXECUTE != 0;
        let write = rights & WRITE != 0 && !execute;
        sections.push(Section { at, size: mem_size, file_at, file_size, write, execute });
    }
    Ok(Image { size, entry, base, native, headers, sections, directories })
}

/// The program's thread-local storage, from its TLS directory, once laid out.
pub struct Tls {
    /// Where the starting values are, from the start of the image, and how many.
    pub template: usize,
    pub len: usize,
    /// Zeros after them.
    pub zeros: usize,
    /// Where the program reads its TLS index, from the start of the image.
    pub index: usize,
    /// Functions to call before the entry point, as addresses.
    pub callbacks: Vec<u64>,
}

/// TLS callbacks run at most this many.
pub const MAX_CALLBACKS: usize = 8;

impl Image {
    /// The program's pieces. What lies between them, such as the file's headers, may
    /// only be read.
    pub fn parts(&self) -> impl Iterator<Item = Part> + '_ {
        self.sections.iter().map(|s| Part { at: s.at, size: s.size, write: s.write, execute: s.execute })
    }

    /// Read the TLS directory of a program laid out at `start` in `mem`, if it has one.
    pub fn tls(&self, mem: &[u8], start: u64) -> Result<Option<Tls>, String> {
        let (at, len) = self.directories[THREAD_LOCALS];
        if len < 40 {
            return Ok(None);
        }
        let offset = |va: u64| -> Result<usize, String> {
            let off = va.checked_sub(start).ok_or(DAMAGED)? as usize;
            if off > mem.len() { Err(DAMAGED.into()) } else { Ok(off) }
        };
        let field = |k| u64_at(mem, at + k).ok_or(DAMAGED);
        let (first, last, index, callbacks) = (offset(field(0)?)?, offset(field(8)?)?, offset(field(16)?)?, field(24)?);
        let zeros = u32_at(mem, at + 32).ok_or(DAMAGED)? as usize;
        if last < first || index + 4 > mem.len() || zeros > MAX_IMAGE {
            return Err(DAMAGED.into());
        }
        let mut list = Vec::new();
        if callbacks != 0 {
            let mut at = offset(callbacks)?;
            loop {
                let f = u64_at(mem, at).ok_or(DAMAGED)?;
                if f == 0 {
                    break;
                }
                if list.len() == MAX_CALLBACKS || offset(f)? >= self.size {
                    return Err("the program has too many or damaged TLS callbacks".into());
                }
                list.push(f);
                at += 8;
            }
        }
        Ok(Some(Tls { template: first, len: last - first, zeros, index, callbacks: list }))
    }

    /// Lay the program out in `mem`, which must be `size` bytes or more, and
    /// point its imports at what `resolve(library, function)` gives, with the
    /// library in lower case. Returns where its code starts.
    pub fn load(&self, file: &[u8], mem: &mut [u8], mut resolve: impl FnMut(&str, &str) -> Option<u64>) -> Result<u64, String> {
        let mem = mem.get_mut(..self.size).ok_or("not enough memory for the program")?;
        mem.fill(0);
        mem[..self.headers].copy_from_slice(&file[..self.headers]);
        for s in &self.sections {
            mem[s.at..s.at + s.file_size].copy_from_slice(&file[s.file_at..s.file_at + s.file_size]);
        }
        let start = mem.as_ptr() as u64;
        self.relocate(mem, start.wrapping_sub(self.base))?;
        self.import(mem, &mut resolve)?;
        Ok(start + self.entry as u64)
    }

    /// The functions a laid-out image offers others by name, with their
    /// addresses: how the C runtime gives its functions to programs.
    pub fn exports(&self, mem: &[u8]) -> Result<Vec<(String, u64)>, String> {
        let (at, len) = self.directories[EXPORTS];
        if len == 0 {
            return Ok(Vec::new());
        }
        let start = mem.as_ptr() as u64;
        let field = |k| u32_at(mem, at + k).map(|v| v as usize).ok_or(DAMAGED);
        let (functions, names, addresses, name_list, numbers) = (field(20)?, field(24)?, field(28)?, field(32)?, field(36)?);
        let mut out = Vec::with_capacity(names.min(4096));
        for i in 0..names {
            let name = name_at(mem, u32_at(mem, name_list + 4 * i).ok_or(DAMAGED)? as usize).ok_or(DAMAGED)?;
            let n = u16_at(mem, numbers + 2 * i).ok_or(DAMAGED)? as usize;
            let rva = u32_at(mem, addresses + 4 * n).filter(|_| n < functions).ok_or(DAMAGED)? as usize;
            if rva >= self.size {
                return Err(DAMAGED.into());
            }
            out.push((name.to_string(), start + rva as u64));
        }
        Ok(out)
    }

    /// Add `delta` to every address the program keeps.
    fn relocate(&self, mem: &mut [u8], delta: u64) -> Result<(), String> {
        let (at, len) = self.directories[RELOCATIONS];
        if delta == 0 {
            return Ok(());
        }
        if len == 0 {
            return Err("the program can only run at a fixed address".into());
        }
        let mut block = at;
        while block + 8 <= at + len {
            let page = u32_at(mem, block).ok_or(DAMAGED)? as usize;
            let size = u32_at(mem, block + 4).ok_or(DAMAGED)? as usize;
            if size < 8 || block + size > at + len {
                return Err(DAMAGED.into());
            }
            for k in (block + 8..block + size).step_by(2) {
                let entry = u16_at(mem, k).ok_or(DAMAGED)?;
                let place = page + (entry & 0xFFF) as usize;
                match entry >> 12 {
                    0 => {} // padding
                    10 => {
                        let v = u64_at(mem, place).ok_or(DAMAGED)?.wrapping_add(delta);
                        mem[place..place + 8].copy_from_slice(&v.to_le_bytes());
                    }
                    _ => return Err(DAMAGED.into()),
                }
            }
            block += size;
        }
        Ok(())
    }

    fn import(&self, mem: &mut [u8], resolve: &mut impl FnMut(&str, &str) -> Option<u64>) -> Result<(), String> {
        let (mut at, len) = self.directories[IMPORTS];
        if len == 0 {
            return Ok(());
        }
        let mut missing = Vec::new();
        loop {
            let names = u32_at(mem, at).ok_or(DAMAGED)? as usize;
            let library = u32_at(mem, at + 12).ok_or(DAMAGED)? as usize;
            let slots = u32_at(mem, at + 16).ok_or(DAMAGED)? as usize;
            if library == 0 && slots == 0 {
                break;
            }
            let library = name_at(mem, library).ok_or(DAMAGED)?.to_ascii_lowercase();
            let names = if names == 0 { slots } else { names };
            for i in 0.. {
                let entry = u64_at(mem, names + i * 8).ok_or(DAMAGED)?;
                if entry == 0 {
                    break;
                }
                if entry >> 63 != 0 {
                    return Err(format!("the program asks {library} for a function by number, which IronMind does not support"));
                }
                let function = name_at(mem, (entry as usize).checked_add(2).ok_or(DAMAGED)?).ok_or(DAMAGED)?;
                let slot = slots + i * 8;
                u64_at(mem, slot).ok_or(DAMAGED)?;
                match resolve(&library, function) {
                    Some(address) => mem[slot..slot + 8].copy_from_slice(&address.to_le_bytes()),
                    None => missing.push(format!("{library}!{function}")),
                }
            }
            at += 20;
        }
        if missing.is_empty() {
            return Ok(());
        }
        let shown = missing.iter().take(8).map(String::as_str).collect::<Vec<_>>().join(", ");
        let more = if missing.len() > 8 { format!(" and {} more", missing.len() - 8) } else { String::new() };
        Err(format!("the program needs Windows functions IronMind does not have yet: {shown}{more}"))
    }
}

/// Bytes of a small console program, built here so that its every byte is known:
/// it writes `text` with WriteFile and ends with ExitProcess(0). It runs on
/// Windows too. Its message address is kept as an absolute address, so laying
/// it out anywhere but its base also exercises relocation.
pub fn hello(text: &str) -> Vec<u8> {
    const BASE: u64 = 0x1_4000_0000;
    const CODE: usize = 0x1000;
    let (msg, ptr, desc, names, slots, hints, dll) = (0x1100, 0x1180, 0x1200, 0x1240, 0x1260, 0x1280, 0x1300);
    let functions = ["GetStdHandle", "WriteFile", "ExitProcess"];
    assert!(text.len() <= ptr - msg);

    // The code, with RIP-relative distances filled in as it is put together.
    let mut code: Vec<u8> = Vec::new();
    let rel = |code: &Vec<u8>, target: usize| (target as i64 - (CODE + code.len() + 4) as i64) as i32;
    code.extend([0x48, 0x83, 0xEC, 0x38]); // sub rsp, 56
    code.extend([0xB9, 0xF5, 0xFF, 0xFF, 0xFF]); // mov ecx, -11 (standard output)
    code.extend([0xFF, 0x15]); // call [GetStdHandle]
    code.extend(rel(&code, slots).to_le_bytes());
    code.extend([0x48, 0x89, 0xC1]); // mov rcx, rax
    code.extend([0x48, 0x8B, 0x15]); // mov rdx, [message address]
    code.extend(rel(&code, ptr).to_le_bytes());
    code.extend([0x41, 0xB8]); // mov r8d, length
    code.extend((text.len() as u32).to_le_bytes());
    code.extend([0x4C, 0x8D, 0x4C, 0x24, 0x28]); // lea r9, [rsp + 40] (bytes written)
    code.extend([0x48, 0xC7, 0x44, 0x24, 0x20, 0, 0, 0, 0]); // mov qword [rsp + 32], 0
    code.extend([0xFF, 0x15]); // call [WriteFile]
    code.extend(rel(&code, slots + 8).to_le_bytes());
    code.extend([0x31, 0xC9]); // xor ecx, ecx
    code.extend([0xFF, 0x15]); // call [ExitProcess]
    code.extend(rel(&code, slots + 16).to_le_bytes());
    code.push(0xCC); // int3: never reached

    let mut text_section = vec![0u8; 0x400];
    let put = |s: &mut Vec<u8>, rva: usize, bytes: &[u8]| s[rva - CODE..][..bytes.len()].copy_from_slice(bytes);
    put(&mut text_section, CODE, &code);
    put(&mut text_section, msg, text.as_bytes());
    put(&mut text_section, ptr, &(BASE + msg as u64).to_le_bytes());
    let mut descriptor = [0u8; 20];
    descriptor[..4].copy_from_slice(&(names as u32).to_le_bytes());
    descriptor[12..16].copy_from_slice(&(dll as u32).to_le_bytes());
    descriptor[16..].copy_from_slice(&(slots as u32).to_le_bytes());
    put(&mut text_section, desc, &descriptor);
    let mut hint = hints;
    for (i, f) in functions.iter().enumerate() {
        put(&mut text_section, names + i * 8, &(hint as u64).to_le_bytes());
        put(&mut text_section, slots + i * 8, &(hint as u64).to_le_bytes());
        put(&mut text_section, hint + 2, f.as_bytes());
        hint += (2 + f.len() + 1).next_multiple_of(2);
    }
    put(&mut text_section, dll, b"KERNEL32.dll");
    let mut reloc = vec![0u8; 0x200];
    reloc[..4].copy_from_slice(&(CODE as u32).to_le_bytes());
    reloc[4..8].copy_from_slice(&12u32.to_le_bytes());
    reloc[8..10].copy_from_slice(&((10u16 << 12) | (ptr - CODE) as u16).to_le_bytes());

    let mut f = vec![0u8; 0x200];
    f[..2].copy_from_slice(b"MZ");
    f[0x3C..0x40].copy_from_slice(&0x40u32.to_le_bytes());
    f[0x40..0x44].copy_from_slice(b"PE\0\0");
    let w16 = |f: &mut Vec<u8>, at: usize, v: u16| f[at..at + 2].copy_from_slice(&v.to_le_bytes());
    let w32 = |f: &mut Vec<u8>, at: usize, v: u32| f[at..at + 4].copy_from_slice(&v.to_le_bytes());
    let w64 = |f: &mut Vec<u8>, at: usize, v: u64| f[at..at + 8].copy_from_slice(&v.to_le_bytes());
    let (coff, opt) = (0x44, 0x58);
    w16(&mut f, coff, MACHINE_X64);
    w16(&mut f, coff + 2, 2);
    w16(&mut f, coff + 16, 240);
    w16(&mut f, coff + 18, 0x22); // executable, large addresses
    w16(&mut f, opt, PE32_PLUS);
    w32(&mut f, opt + 4, 0x400);
    w32(&mut f, opt + 8, 0x200);
    w32(&mut f, opt + 16, CODE as u32);
    w32(&mut f, opt + 20, CODE as u32);
    w64(&mut f, opt + 24, BASE);
    w32(&mut f, opt + 32, 0x1000);
    w32(&mut f, opt + 36, 0x200);
    w16(&mut f, opt + 40, 6);
    w16(&mut f, opt + 48, 6);
    w32(&mut f, opt + 56, 0x3000);
    w32(&mut f, opt + 60, 0x200);
    w16(&mut f, opt + 68, CONSOLE);
    w16(&mut f, opt + 70, 0x8160); // movable, no-execute data, terminal server aware
    w64(&mut f, opt + 72, 0x10_0000);
    w64(&mut f, opt + 80, 0x1000);
    w64(&mut f, opt + 88, 0x10_0000);
    w64(&mut f, opt + 96, 0x1000);
    w32(&mut f, opt + 108, 16);
    w32(&mut f, opt + 112 + IMPORTS * 8, desc as u32);
    w32(&mut f, opt + 116 + IMPORTS * 8, 40);
    w32(&mut f, opt + 112 + RELOCATIONS * 8, 0x2000);
    w32(&mut f, opt + 116 + RELOCATIONS * 8, 12);
    w32(&mut f, opt + 112 + 12 * 8, slots as u32); // import address table
    w32(&mut f, opt + 116 + 12 * 8, 32);
    let table = opt + 240;
    let sections: [(&[u8; 8], u32, u32, u32, u32); 2] =
        [(b".text\0\0\0", 0x400, 0x1000, 0x200, 0xE000_0020), (b".reloc\0\0", 12, 0x2000, 0x600, 0x4200_0040)];
    for (i, (name, used, rva, raw, flags)) in sections.iter().enumerate() {
        let s = table + i * 40;
        f[s..s + 8].copy_from_slice(*name);
        w32(&mut f, s + 8, *used);
        w32(&mut f, s + 12, *rva);
        w32(&mut f, s + 16, if i == 0 { 0x400 } else { 0x200 });
        w32(&mut f, s + 20, *raw);
        w32(&mut f, s + 36, *flags);
    }
    f.extend(text_section);
    f.extend(reloc);
    f
}

#[cfg(test)]
mod tests {
    use super::*;

    const MESSAGE: &str = "Hello from a Windows program on IronMind!\r\n";

    fn fake(library: &str, function: &str) -> Option<u64> {
        assert_eq!(library, "kernel32.dll");
        ["GetStdHandle", "WriteFile", "ExitProcess"].iter().position(|f| *f == function).map(|i| 0x1111 * (i as u64 + 1))
    }

    #[test]
    fn a_program_is_laid_out_imported_and_moved() {
        let file = hello(MESSAGE);
        let image = parse(&file).unwrap();
        assert_eq!((image.size, image.entry, image.base), (0x3000, 0x1000, 0x1_4000_0000));
        let mut mem = vec![0xAAu8; image.size];
        let entry = image.load(&file, &mut mem, fake).unwrap();
        let start = mem.as_ptr() as u64;
        assert_eq!(entry, start + 0x1000);
        // Each slot holds the host's function, in the order the program asks.
        for (i, want) in [0x1111u64, 0x2222, 0x3333].iter().enumerate() {
            assert_eq!(u64_at(&mem, 0x1260 + i * 8), Some(*want));
        }
        // The kept address now points at the message where it landed.
        assert_eq!(u64_at(&mem, 0x1180), Some(start + 0x1100));
        assert_eq!(&mem[0x1100..0x1100 + MESSAGE.len()], MESSAGE.as_bytes());
        assert_eq!(mem[0x2fff], 0, "memory past the file is zeroed");
    }

    #[test]
    fn missing_functions_are_named() {
        let file = hello(MESSAGE);
        let mut mem = vec![0; 0x3000];
        let only_one = |_: &str, f: &str| (f == "WriteFile").then_some(1);
        let e = parse(&file).unwrap().load(&file, &mut mem, only_one).unwrap_err();
        assert!(e.contains("kernel32.dll!GetStdHandle") && e.contains("kernel32.dll!ExitProcess") && !e.contains("WriteFile,"), "{e}");
    }

    #[test]
    fn programs_with_windows_are_refused_with_a_reason() {
        let mut file = hello(MESSAGE);
        file[0x58 + 68] = GUI as u8;
        assert!(parse(&file).err().unwrap().contains("only console programs"));
        let mut dll = hello(MESSAGE);
        dll[0x44 + 19] |= 0x20; // the DLL flag, 0x2000
        assert!(parse(&dll).err().unwrap().contains("library"));
        assert_eq!(parse(b"#!/bin/sh\n").err().unwrap(), "not a Windows program");
    }

    #[test]
    fn tls_directory_is_read_after_layout() {
        let start = 0x40_0000u64;
        let mut img = Image { size: 0x3000, entry: 0, base: start, native: false, headers: 0x400, sections: Vec::new(), directories: [(0, 0); 16] };
        let mut mem = vec![0u8; 0x3000];
        img.directories[THREAD_LOCALS] = (0x2000, 40);
        for (k, v) in [(0, start + 0x1000), (8, start + 0x1010), (16, start + 0x1100), (24, start + 0x1200)] {
            mem[0x2000 + k..0x2008 + k].copy_from_slice(&v.to_le_bytes());
        }
        mem[0x2020..0x2024].copy_from_slice(&64u32.to_le_bytes());
        mem[0x1200..0x1208].copy_from_slice(&(start + 0x1500).to_le_bytes());
        let t = img.tls(&mem, start).unwrap().unwrap();
        assert_eq!((t.template, t.len, t.zeros, t.index, t.callbacks), (0x1000, 0x10, 64, 0x1100, vec![start + 0x1500]));
        mem[0x2008..0x2010].copy_from_slice(&(start + 0x0F00).to_le_bytes()); // ends before it starts
        assert!(img.tls(&mem, start).is_err());
        img.directories[THREAD_LOCALS] = (0, 0);
        assert!(img.tls(&mem, start).unwrap().is_none());
    }

    #[test]
    fn exports_are_read_by_name() {
        let mut img = Image { size: 0x2000, entry: 0, base: 0, native: false, headers: 0x400, sections: Vec::new(), directories: [(0, 0); 16] };
        let mut mem = vec![0u8; 0x2000];
        img.directories[EXPORTS] = (0x1000, 40);
        let put = |mem: &mut Vec<u8>, at: usize, v: u32| mem[at..at + 4].copy_from_slice(&v.to_le_bytes());
        // Two functions, two names, listed in the other order.
        for (k, v) in [(20, 2), (24, 2), (28, 0x1100), (32, 0x1200), (36, 0x1300)] {
            put(&mut mem, 0x1000 + k, v);
        }
        put(&mut mem, 0x1100, 0x1800);
        put(&mut mem, 0x1104, 0x1900);
        put(&mut mem, 0x1200, 0x1400);
        put(&mut mem, 0x1204, 0x1410);
        mem[0x1400..0x1405].copy_from_slice(b"puts\0");
        mem[0x1410..0x1417].copy_from_slice(b"malloc\0");
        mem[0x1300..0x1304].copy_from_slice(&[1, 0, 0, 0]);
        let start = mem.as_ptr() as u64;
        assert_eq!(img.exports(&mem).unwrap(), vec![("puts".to_string(), start + 0x1900), ("malloc".to_string(), start + 0x1800)]);
        mem[0x1302] = 9; // a number past the functions
        assert!(img.exports(&mem).is_err());
    }

    #[test]
    fn rust_programs_for_ironmind_are_native() {
        assert!(!parse(&hello(MESSAGE)).unwrap().native);
        let mut file = hello(MESSAGE);
        file[0x58 + 68] = EFI_APPLICATION as u8;
        assert!(parse(&file).unwrap().native);
        let built = include_bytes!("../apps/hello-rust.exe");
        assert!(parse(built).unwrap().native);
    }

    #[test]
    fn damaged_files_fail_cleanly() {
        let file = hello(MESSAGE);
        let mut mem = vec![0; 0x10000];
        // Cut short anywhere, and every byte of the headers and tables changed.
        for len in 0..file.len() {
            if let Ok(image) = parse(&file[..len]) {
                let _ = image.load(&file[..len], &mut mem, fake);
            }
        }
        for at in 0..0x600 {
            for v in [0x00, 0x7F, 0xFF] {
                let mut bad = file.clone();
                bad[at] = v;
                if let Ok(image) = parse(&bad) {
                    let _ = image.load(&bad, &mut mem, |_, _| Some(1));
                }
            }
        }
    }

    /// The fuzzer found this one: it stopped the whole system.
    #[test]
    fn an_empty_section_may_be_anywhere_in_the_file() {
        let mut file = hello(MESSAGE);
        let table = file.windows(6).position(|w| w == b".reloc").unwrap();
        file[table + 16..table + 20].copy_from_slice(&0u32.to_le_bytes());
        file[table + 20..table + 24].copy_from_slice(&0xFFFF_0000u32.to_le_bytes());
        let _ = parse(&file).unwrap().load(&file, &mut vec![0; 0x3000], fake);
    }

    #[test]
    fn code_is_never_writable() {
        // `hello` asks for a section that can be written and run.
        let file = hello(MESSAGE);
        let parts: Vec<_> = parse(&file).unwrap().parts().map(|p| (p.at, p.write, p.execute)).collect();
        assert_eq!(parts, [(0x1000, false, true), (0x2000, false, false)]);
    }

    /// `pe/apps/hello.exe` is what `hello` makes. BLESS=1 writes it again.
    #[test]
    fn shipped_program_is_current() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/apps/hello.exe");
        let made = hello(MESSAGE);
        if std::env::var("BLESS").is_ok() {
            std::fs::create_dir_all(concat!(env!("CARGO_MANIFEST_DIR"), "/apps")).unwrap();
            std::fs::write(path, &made).unwrap();
        }
        assert_eq!(std::fs::read(path).ok(), Some(made), "run the tests with BLESS=1");
    }
}
