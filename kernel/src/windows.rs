//! Programs in user mode: Windows console programs, and IronMind programs written
//! in Rust with the `rt` crate. The `pe` crate lays a program out in memory that
//! comes from its job's budget; it then runs in user mode (see `user`). Each
//! Windows function it imports points at a small piece of code next to it that
//! calls the kernel through the user-mode gate with the function's number;
//! IronMind programs call the gate themselves, with the numbers in `rt::call`.
//! The rest of the budget becomes the program's heap.
//!
//! shortcut: few kernel32 functions; add more as real programs ask for them,
//! the loader names the missing ones.

use crate::cpu::Global;
use crate::interrupts::Frame;
use crate::sched::{self, Text};
use crate::{cpu, log, memory, storage, user};
use alloc::alloc::{alloc, Layout};

const PAGE: usize = 4096;
const STACK: usize = 256 << 10;
/// (library, function) for each kernel call number.
const FUNCTIONS: [(&str, &str); 3] =
    [("kernel32.dll", "GetStdHandle"), ("kernel32.dll", "WriteFile"), ("kernel32.dll", "ExitProcess")];
const GET_STD_HANDLE: u64 = 0;
const WRITE_FILE: u64 = 1;
const EXIT_PROCESS: u64 = 2;
/// Called when the program's entry function returns: ExitProcess(rax).
const RETURN: usize = FUNCTIONS.len();
// IronMind's own calls, see the `rt` crate.
const WRITE: u64 = 0x100;
const EXIT: u64 = 0x101;
const MICROS: u64 = 0x102;
const HEAP: u64 = 0x103;
const READ: u64 = 0x104;
const SAVE: u64 = 0x105;
const FAIL: u64 = 0x106;
/// Left in the job's arena for what laying out the program allocates.
const MARGIN: usize = 256 << 10;
const MIN_HEAP: usize = 64 << 10;
const MAX_PATH: u64 = 1024;
/// Built-in jobs that run in user mode, from `programs/`.
pub const HOG: &[u8] = include_bytes!("../../pe/apps/hog.exe");
pub const SPIN: &[u8] = include_bytes!("../../pe/apps/spin.exe");
const STDOUT: u64 = 0x14;
const STDERR: u64 = 0x18;
const LINE: usize = 90;

/// A running program, by task slot.
#[derive(Clone, Copy)]
struct Program {
    id: u32,
    name: Text,
    start: usize,
    end: usize,
    heap: usize,
    heap_size: usize,
    line: [u8; LINE],
    len: usize,
}

const NONE: Option<Program> = None;
static PROGRAMS: Global<alloc::vec::Vec<Option<Program>>> = Global::new(alloc::vec::Vec::new());

/// One entry per task slot. Call at boot, before any job runs.
pub fn init(slots: usize) {
    let all = alloc::vec![NONE; slots];
    PROGRAMS.with(|p| *p = all);
}

/// Run a Windows program as job `id`. Returns only if it cannot start.
pub fn run(id: u32, name: &str, file: &[u8]) -> Text {
    match start(id, name, file) {
        Ok((entry, stack)) => user::enter(entry, stack),
        Err(e) => Text::new(format_args!("{name}: {e}")),
    }
}

fn start(id: u32, name: &str, file: &[u8]) -> Result<(u64, u64), alloc::string::String> {
    if !user::available() {
        return Err("this computer's memory layout does not allow user mode".into());
    }
    let image = pe::parse(file)?;
    let code = image.size.next_multiple_of(PAGE) + PAGE; // the program, then the calls into the kernel
    // From the job's own budget: too large a program fails here, not elsewhere.
    // The heap takes what is left; a smaller one if the arena is broken up.
    let mut heap = memory::current_free().saturating_sub(code + STACK + MARGIN) & !(PAGE - 1);
    let (mem, size) = loop {
        let size = code + STACK + heap;
        let mem = unsafe { alloc(Layout::from_size_align(size, PAGE).map_err(|_| "the program is too large")?) };
        if !mem.is_null() {
            break (mem, size);
        }
        if heap < MIN_HEAP {
            return Err("not enough memory for the program: give it more with --mem".into());
        }
        heap = heap / 2 & !(PAGE - 1);
    };
    let region = unsafe { core::slice::from_raw_parts_mut(mem, size) };
    let calls = mem as usize + code - PAGE;
    write_calls(&mut region[code - PAGE..code]);
    let resolve = |library: &str, function: &str| {
        let n = FUNCTIONS.iter().position(|&(l, f)| l == library && f == function)?;
        Some((calls + 16 * n) as u64)
    };
    let entry = image.load(file, &mut region[..image.size], resolve)?;
    let slot = sched::current();
    let (start, end) = (mem as usize, mem as usize + size);
    let program = Program { id, name: Text::new(format_args!("{name}")), start, end, heap: end - heap, heap_size: heap, line: [0; LINE], len: 0 };
    PROGRAMS.with(|p| p[slot] = Some(program));
    user::open(mem as usize, mem as usize + code, mem as usize + size)?;
    // As if called: the return address, then 32 bytes of shadow space above it.
    let stack = (mem as usize + code + STACK - 64) & !15;
    region[stack - mem as usize - 8..stack - mem as usize].copy_from_slice(&((calls + 16 * RETURN) as u64).to_le_bytes());
    Ok((entry, stack as u64 - 8))
}

/// 16 bytes per function: mov eax, n; int GATE; ret. The last one ends the
/// program with what its entry function returned.
fn write_calls(page: &mut [u8]) {
    for n in 0..FUNCTIONS.len() {
        let at = 16 * n;
        page[at] = 0xB8;
        page[at + 1..at + 5].copy_from_slice(&(n as u32).to_le_bytes());
        page[at + 5..at + 8].copy_from_slice(&[0xCD, user::GATE as u8, 0xC3]);
    }
    let at = 16 * RETURN;
    page[at..at + 2].copy_from_slice(&[0x89, 0xC1]); // mov ecx, eax
    page[at + 2] = 0xB8;
    page[at + 3..at + 7].copy_from_slice(&(EXIT_PROCESS as u32).to_le_bytes());
    page[at + 7..at + 10].copy_from_slice(&[0xCD, user::GATE as u8, 0xCC]);
}

/// A call from a program, with interrupts off. Returns the stack to resume.
pub fn call(frame: &mut Frame) -> usize {
    let slot = sched::current();
    let Some(mut p) = PROGRAMS.with(|p| p.get(slot).copied().flatten()) else {
        return end(frame, slot, None, "called the kernel without being a program");
    };
    let (rax, rcx, rdx, r8, r9) = (frame.regs[14], frame.regs[12], frame.regs[11], frame.regs[7], frame.regs[6]);
    let inside = |at: u64, len: u64| at.checked_add(len).is_some_and(|e| at as usize >= p.start && e as usize <= p.end);
    let result = match rax {
        GET_STD_HANDLE => match rcx as u32 as i32 {
            -11 => STDOUT,
            -12 => STDERR,
            _ => u64::MAX, // INVALID_HANDLE_VALUE
        },
        WRITE_FILE => {
            let len = r8 & 0xFFFF_FFFF;
            if !inside(rdx, len) || (r9 != 0 && !inside(r9, 4)) {
                return end(frame, slot, Some(p), "passed WriteFile an address outside its memory");
            }
            if rcx != STDOUT && rcx != STDERR {
                0 // FALSE: no such file
            } else {
                let bytes = unsafe { core::slice::from_raw_parts(rdx as *const u8, len as usize) };
                for &b in bytes {
                    put(&mut p, b);
                }
                if r9 != 0 {
                    unsafe { (r9 as *mut u32).write_unaligned(len as u32) };
                }
                1
            }
        }
        EXIT_PROCESS => {
            flush(&mut p);
            let text = Text::new(format_args!("{} exited with {}", p.name.as_str(), rcx as u32 as i32));
            PROGRAMS.with(|all| all[slot] = Some(p));
            sched::end_current(text);
            return sched::switch(frame, false);
        }
        WRITE => {
            if !inside(rcx, rdx) {
                return end(frame, slot, Some(p), "wrote from an address outside its memory");
            }
            for &b in unsafe { core::slice::from_raw_parts(rcx as *const u8, rdx as usize) } {
                put(&mut p, b);
            }
            0
        }
        EXIT => {
            frame.regs[12] = rcx;
            PROGRAMS.with(|all| all[slot] = Some(p));
            frame.regs[14] = EXIT_PROCESS;
            return call(frame);
        }
        MICROS => cpu::uptime_micros(),
        HEAP => {
            frame.regs[11] = p.heap_size as u64;
            p.heap as u64
        }
        READ | SAVE => {
            if rdx > MAX_PATH || !inside(rcx, rdx) || !inside(r8, r9) {
                return end(frame, slot, Some(p), "passed a file call an address outside its memory");
            }
            let path = unsafe { core::slice::from_raw_parts(rcx as *const u8, rdx as usize) };
            let data = unsafe { core::slice::from_raw_parts_mut(r8 as *mut u8, r9 as usize) };
            PROGRAMS.with(|all| all[slot] = Some(p));
            let done = file_call(rax == READ, path, data);
            frame.regs[14] = done.map_or(u64::MAX, |n| n as u64);
            return frame as *mut Frame as usize;
        }
        FAIL => {
            let text = if inside(rcx, rdx) { unsafe { core::slice::from_raw_parts(rcx as *const u8, rdx.min(96) as usize) } } else { b"(no reason)" };
            flush(&mut p);
            PROGRAMS.with(|all| all[slot] = Some(p));
            sched::fail_current(format_args!("{}", core::str::from_utf8(text).unwrap_or("(not text)")));
            return sched::switch(frame, false);
        }
        _ => return end(frame, slot, Some(p), "called an unknown kernel function"),
    };
    PROGRAMS.with(|all| all[slot] = Some(p));
    frame.regs[14] = result;
    frame as *mut Frame as usize
}

/// Read or save a file for a program. Disk work can wait, so it runs with
/// interrupts on, on the program's own kernel stack, as kernel code.
fn file_call(read: bool, path: &[u8], data: &mut [u8]) -> Result<usize, &'static str> {
    let path = core::str::from_utf8(path).map_err(|_| "not a path")?;
    cpu::irq_on();
    let r = sched::kernel_call(|| {
        if read {
            let bytes = storage::read(path, data.len())?;
            data[..bytes.len()].copy_from_slice(&bytes);
            Ok(bytes.len())
        } else {
            storage::write(path, data).map(|()| 0)
        }
    });
    cpu::irq_off();
    r
}

fn end(frame: &mut Frame, slot: usize, p: Option<Program>, why: &str) -> usize {
    if let Some(mut p) = p {
        flush(&mut p);
        PROGRAMS.with(|all| all[slot] = Some(p));
    }
    sched::fail_current(format_args!("the program {why}"));
    sched::switch(frame, false)
}

fn put(p: &mut Program, b: u8) {
    match b {
        b'\r' => {}
        b'\n' => flush(p),
        _ => {
            if p.len == LINE {
                flush(p);
            }
            p.line[p.len] = b;
            p.len += 1;
        }
    }
}

fn flush(p: &mut Program) {
    if p.len > 0 {
        let text = core::str::from_utf8(&p.line[..p.len]).unwrap_or("(not text)");
        log!("[app {}] {text}", p.id);
        p.len = 0;
    }
}

/// Close the program's pages to user mode before its memory is reused.
pub fn release(slot: usize) {
    if let Some(mut p) = PROGRAMS.with(|all| all.get_mut(slot).and_then(Option::take)) {
        flush(&mut p);
        user::close(p.start, p.end);
    }
}
