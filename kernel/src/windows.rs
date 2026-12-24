//! Programs in user mode: Windows console programs, and IronMind programs written
//! in Rust with the `rt` crate. The `pe` crate lays a program out in memory that
//! comes from its job's budget; it then runs in user mode (see `user`). Each
//! Windows function it imports points at a small piece of code next to it that
//! calls the kernel through the user-mode gate with the function's number (see
//! `win32`); IronMind programs call the gate themselves, with the numbers in
//! `rt::call`.
//!
//! A program's memory, in one piece: its image, the page of calls into the
//! kernel, its stack, its thread block (with thread-local storage), and its
//! heap. The kernel keeps the heap's lists for Windows programs, in the job's
//! own arena, where the program cannot reach them.

use crate::cpu::Global;
use crate::interrupts::Frame;
use crate::sched::{self, Text};
use crate::win32::{self, File, EXIT_PROCESS, FILES, FUNCTIONS, TEB_TLS_SLOTS};
use crate::{cpu, log, memory, storage, user};
use alloc::alloc::{alloc, Layout};
use pe::heap::Blocks;

const PAGE: usize = 4096;
const STACK: usize = 256 << 10;
/// Called when the program's entry function returns: ExitProcess(rax).
const RETURN: usize = FUNCTIONS.len();
/// In the page of calls: code that runs the TLS callbacks, then the command line.
const STARTER: usize = 2048;
const COMMAND_LINE: usize = 3072;
// IronMind's own calls, see the `rt` crate.
const WRITE: u64 = 0x100;
const EXIT: u64 = 0x101;
const MICROS: u64 = 0x102;
const HEAP: u64 = 0x103;
const READ: u64 = 0x104;
const SAVE: u64 = 0x105;
const FAIL: u64 = 0x106;
/// cores() -> processor cores, for `SHARE`'s stacks.
const CORES: u64 = 0x107;
/// share(entry, argument, stacks, stack) -> 1 if helpers join: each runs
/// entry(argument) in ring 3 on the top of its core's stack, then calls `DONE`.
const SHARE: u64 = 0x108;
/// wait(): returns once every helper is done; ends the job if one failed.
const WAIT: u64 = 0x109;
/// From a helper only: its part of the shared work is done.
pub const DONE: u64 = 0x10A;
/// finish(text, len): end the job as done, with the text as its result.
const FINISH: u64 = 0x10B;
/// args() -> the command line, address in rax and length in rdx.
const ARGS: u64 = 0x10C;
/// score(text, len, thousandths, security): a benchmark result for the
/// desktop, text as "name\tunit".
const SCORE: u64 = 0x10D;
/// training(view, len): a `ui::Training` for the desktop.
const TRAINING: u64 = 0x10E;
/// chat(op, a, b, c): the chat job's program, see `chat::call`.
const CHAT_CALL: u64 = 0x10F;
/// Left in the job's arena for laying out the program and, for Windows
/// programs, the heap's lists: at least this, or a 16th of the budget.
const MARGIN: usize = 256 << 10;
const MIN_HEAP: usize = 64 << 10;
/// A program's memory is cleared in pieces of this size, on every core.
const CLEAR: usize = 4 << 20;
const MAX_PATH: u64 = 1024;
/// The thread block: 2 pages, like Windows' TEB, with the PEB inside, then a
/// page for the PEB's process parameters, all zero: MSVC's static C runtime
/// reads their flags at start-up.
const TEB: usize = 3 * PAGE;
const TEB_PARAMETERS: usize = 2 * PAGE;
/// The command line's room in the calls page.
const LINE_ROOM: usize = PAGE - COMMAND_LINE - 1;
const TEB_TLS_ARRAY: usize = 0x1700;
const TEB_PEB: usize = 0x1800;
/// Built-in jobs that run in user mode, from `programs/`.
pub const HOG: &[u8] = include_bytes!("../../pe/apps/hog.exe");
pub const SPIN: &[u8] = include_bytes!("../../pe/apps/spin.exe");
pub const TRAIN: &[u8] = include_bytes!("../../pe/apps/train.exe");
pub const INFER: &[u8] = include_bytes!("../../pe/apps/infer.exe");
pub const BENCH: &[u8] = include_bytes!("../../pe/apps/bench.exe");
pub const CHAT: &[u8] = include_bytes!("../../pe/apps/chat.exe");
/// The C runtime for Windows programs, see `programs/src/crt.rs`.
pub const CRT: &[u8] = include_bytes!("../../pe/apps/ucrt.exe");
const LINE: usize = 128;

/// A running program, by task slot.
pub struct Program {
    pub id: u32,
    name: Text,
    pub start: usize,
    end: usize,
    heap: usize,
    heap_size: usize,
    /// The heap's lists, for Windows programs. IronMind programs keep their own.
    pub blocks: Option<Blocks>,
    pub teb: usize,
    pub tls_used: u64,
    pub files: [Option<File>; FILES],
    pub last_error: u32,
    pub command_line: usize,
    /// GetCommandLineW's copy, or 0 until asked for.
    pub command_line_wide: usize,
    line: [u8; LINE],
    len: usize,
}

impl Program {
    pub fn name(&self) -> &str {
        self.name.as_str()
    }

    /// Whether [at, at + len) is the program's own memory.
    pub fn check(&self, at: u64, len: u64) -> bool {
        at.checked_add(len).is_some_and(|e| at as usize >= self.start && e as usize <= self.end)
    }
    /// Set the error for GetLastError. Returns FALSE, what failed calls return.
    pub fn fail(&mut self, code: u32) -> bool {
        self.last_error = code;
        false
    }
}

static PROGRAMS: Global<alloc::vec::Vec<Option<Program>>> = Global::new(alloc::vec::Vec::new());

/// One entry per task slot. Call at boot, before any job runs.
pub fn init(slots: usize) {
    let all = (0..slots).map(|_| None).collect();
    PROGRAMS.with(|p| *p = all);
}

/// Run a program as job `id`, `line` being its name and arguments. Returns only
/// if it cannot start.
pub fn run(id: u32, line: &str, file: &[u8]) -> Text {
    let name = line.split_whitespace().next().unwrap_or("program");
    match start(id, name, line, file) {
        Ok((entry, stack)) => user::enter(entry, stack),
        Err(e) => Text::new(format_args!("{name}: {e}")),
    }
}

fn start(id: u32, name: &str, line: &str, file: &[u8]) -> Result<(u64, u64), alloc::string::String> {
    if !user::available() {
        return Err("this computer's memory layout does not allow user mode".into());
    }
    let image = pe::parse(file)?;
    // Windows programs get the C runtime beside them, as Windows keeps ucrtbase.
    let crt = if image.native { None } else { Some(pe::parse(CRT)?) };
    let crt_at = image.size.next_multiple_of(PAGE);
    let crt_size = crt.as_ref().map_or(0, |c| c.size.next_multiple_of(PAGE));
    let code = crt_at + crt_size + PAGE; // the program, the C runtime, then the calls into the kernel
    // Thread-local storage needs a block per thread; its size is in the TLS
    // directory, which can be read only once the program is laid out, so
    // leave room for a block as large as the image.
    let thread = TEB + image.size.next_multiple_of(PAGE);
    let fixed = code + STACK + thread;
    // From the job's own budget: too large a program fails here, not elsewhere.
    // The heap takes what is left; a smaller one if the arena is broken up.
    let free = memory::current_free();
    let mut heap = free.saturating_sub(fixed + MARGIN.max(free / 16)) & !(PAGE - 1);
    let (mem, size) = loop {
        let size = fixed + heap;
        let mem = unsafe { alloc(Layout::from_size_align(size, PAGE).map_err(|_| "the program is too large")?) };
        if !mem.is_null() {
            break (mem, size);
        }
        if heap < MIN_HEAP {
            return Err("not enough memory for the program: give it more with --mem".into());
        }
        heap = heap / 2 & !(PAGE - 1);
    };
    let base = mem as usize;
    let region = unsafe { core::slice::from_raw_parts_mut(mem, size) };
    ai::parallel::for_pieces(region, CLEAR, |_, piece| piece.fill(0));
    let calls = base + code - PAGE;
    write_calls(&mut region[code - PAGE..code]);
    let kernel = |library: &str, function: &str| {
        let n = FUNCTIONS.iter().position(|&(l, f)| l == library && f == function)?;
        Some((calls + 16 * n) as u64)
    };
    let crt_exports = match &crt {
        Some(c) => {
            let mem = &mut region[crt_at..crt_at + c.size];
            c.load(CRT, mem, kernel).map_err(|e| alloc::format!("the C runtime: {e}"))?;
            c.exports(mem)?
        }
        None => alloc::vec::Vec::new(),
    };
    let resolve = |library: &str, function: &str| {
        if is_crt(library) {
            return crt_exports.iter().find(|(name, _)| name == function).map(|&(_, at)| at);
        }
        kernel(library, function)
    };
    let mut entry = image.load(file, &mut region[..image.size], resolve)?;
    let (stack_bottom, teb) = (base + code, base + code + STACK);
    let stack_top = teb;
    // The thread block, which the program finds through GS.
    let put = |region: &mut [u8], at: usize, v: u64| region[at - base..at - base + 8].copy_from_slice(&v.to_le_bytes());
    put(region, teb + 0x08, stack_top as u64);
    put(region, teb + 0x10, stack_bottom as u64);
    put(region, teb + 0x30, teb as u64);
    put(region, teb + 0x40, id as u64);
    put(region, teb + 0x48, id as u64);
    put(region, teb + 0x58, (teb + TEB_TLS_ARRAY) as u64);
    put(region, teb + 0x60, (teb + TEB_PEB) as u64);
    put(region, teb + TEB_PEB + 0x10, base as u64);
    put(region, teb + TEB_PEB + 0x20, (teb + TEB_PARAMETERS) as u64);
    if let Some(tls) = image.tls(region, base as u64)? {
        let block = teb + TEB;
        let len = tls.len.checked_add(tls.zeros).filter(|&n| n <= thread - TEB).ok_or("the program's thread-local storage is too large")?;
        region.copy_within(tls.template..tls.template + tls.len, block - base);
        region[block - base + tls.len..block - base + len].fill(0);
        put(region, teb + TEB_TLS_ARRAY, block as u64);
        region[tls.index..tls.index + 4].copy_from_slice(&0u32.to_le_bytes());
        if !tls.callbacks.is_empty() {
            write_starter(&mut region[code - PAGE + STARTER..code - PAGE + COMMAND_LINE], base as u64, &tls.callbacks, entry);
            entry = (calls + STARTER) as u64;
        }
    }
    let room = &mut region[code - PAGE + COMMAND_LINE..code - 1];
    let n = line.len().min(room.len() - 1);
    room[..n].copy_from_slice(&line.as_bytes()[..n]);

    let heap_start = base + size - heap;
    let program = Program {
        id,
        name: Text::new(format_args!("{name}")),
        start: base,
        end: base + size,
        heap: heap_start,
        heap_size: heap,
        blocks: (!image.native).then(|| Blocks::new(heap_start, heap)),
        teb,
        tls_used: 0,
        files: [None; FILES],
        last_error: 0,
        command_line: calls + COMMAND_LINE,
        command_line_wide: 0,
        line: [0; LINE],
        len: 0,
    };
    let slot = sched::current();
    PROGRAMS.with(|p| p[slot] = Some(program));
    user::open(base, base + code, base + size)?;
    sched::set_gs(teb as u64);
    // As if called: the return address, then 32 bytes of shadow space above it.
    let stack = (stack_top - 64) & !15;
    put(region, stack - 8, (calls + 16 * RETURN) as u64);
    Ok((entry, stack as u64 - 8))
}

/// Where `at` lies in the running program's memory, counted from its start,
/// for fault reports: the program's image is first, then the C runtime's.
pub fn offset(at: u64) -> Option<u64> {
    let slot = sched::current();
    PROGRAMS.with(|p| p.get(slot)?.as_ref().filter(|p| p.check(at, 1)).map(|p| at - p.start as u64))
}

/// The libraries of Microsoft's C runtime, which `CRT` stands in for: the
/// universal one under its api-ms-win-crt-* names, and MinGW's msvcrt.
fn is_crt(library: &str) -> bool {
    library.starts_with("api-ms-win-crt-") || matches!(library, "ucrtbase.dll" | "vcruntime140.dll" | "vcruntime140_1.dll" | "msvcrt.dll")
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

/// Code that calls each TLS callback as callback(image, DLL_PROCESS_ATTACH, 0),
/// then jumps to the entry point with the stack as it found it.
fn write_starter(code: &mut [u8], image: u64, callbacks: &[u64], entry: u64) {
    let mut at = 0;
    let mut put = |bytes: &[u8]| {
        code[at..at + bytes.len()].copy_from_slice(bytes);
        at += bytes.len();
    };
    put(&[0x48, 0x83, 0xEC, 0x28]); // sub rsp, 40: aligned, with shadow space
    for &f in callbacks {
        put(&[0x48, 0xB9]); // mov rcx, image
        put(&image.to_le_bytes());
        put(&[0xBA, 1, 0, 0, 0]); // mov edx, 1
        put(&[0x45, 0x31, 0xC0]); // xor r8d, r8d
        put(&[0x48, 0xB8]); // mov rax, f; call rax
        put(&f.to_le_bytes());
        put(&[0xFF, 0xD0]);
    }
    put(&[0x48, 0x83, 0xC4, 0x28]); // add rsp, 40
    put(&[0x48, 0xB8]); // mov rax, entry; jmp rax
    put(&entry.to_le_bytes());
    put(&[0xFF, 0xE0]);
}

/// A call from a program, with interrupts off. Returns the stack to resume.
pub fn call(frame: &mut Frame) -> usize {
    let slot = sched::current();
    // Out of the table while the call runs: nothing else uses a running
    // program's entry, and the table's lock must not be held while it allocates.
    let Some(mut p) = PROGRAMS.with(|p| p.get_mut(slot).and_then(Option::take)) else {
        return end(frame, slot, None, "called the kernel without being a program");
    };
    let (rax, rcx, rdx, r8, r9) = (frame.regs[14], frame.regs[12], frame.regs[11], frame.regs[7], frame.regs[6]);
    let result = match rax {
        EXIT_PROCESS | EXIT => {
            flush(&mut p);
            let text = Text::new(format_args!("{} exited with {}", p.name.as_str(), rcx as u32 as i32));
            PROGRAMS.with(|all| all[slot] = Some(p));
            sched::end_current(text);
            return sched::switch(frame, false);
        }
        WRITE => {
            if !p.check(rcx, rdx) {
                return end(frame, slot, Some(p), "wrote from an address outside its memory");
            }
            for &b in unsafe { core::slice::from_raw_parts(rcx as *const u8, rdx as usize) } {
                output(&mut p, b);
            }
            0
        }
        MICROS => cpu::uptime_micros(),
        HEAP => {
            frame.regs[11] = if p.blocks.is_none() { p.heap_size as u64 } else { 0 };
            p.heap as u64
        }
        READ | SAVE => {
            if rdx > MAX_PATH || !p.check(rcx, rdx) || !p.check(r8, r9) {
                return end(frame, slot, Some(p), "passed a file call an address outside its memory");
            }
            let path = unsafe { core::slice::from_raw_parts(rcx as *const u8, rdx as usize) };
            let data = unsafe { core::slice::from_raw_parts_mut(r8 as *mut u8, r9 as usize) };
            file_call(rax == READ, path, data).map_or(u64::MAX, |n| n as u64)
        }
        FAIL => {
            let text = if p.check(rcx, rdx) { unsafe { core::slice::from_raw_parts(rcx as *const u8, rdx.min(96) as usize) } } else { b"(no reason)" };
            flush(&mut p);
            PROGRAMS.with(|all| all[slot] = Some(p));
            sched::fail_current(format_args!("{}", core::str::from_utf8(text).unwrap_or("(not text)")));
            return sched::switch(frame, false);
        }
        CORES => crate::smp::cores() as u64,
        SHARE => {
            let cores = crate::smp::cores() as u64;
            let stacks_fit = r9 >= 16 << 10 && r9 % 16 == 0 && r8 % 16 == 0 && r9.checked_mul(cores).is_some_and(|n| p.check(r8, n));
            if !stacks_fit {
                return end(frame, slot, Some(p), "gave helpers stacks outside its memory");
            }
            crate::smp::share_program(rcx, rdx, r8, r9) as u64
        }
        WAIT => {
            let why = slow(crate::smp::finish_program);
            if why != 0 {
                let why = match why {
                    crate::smp::CALLED => "called the kernel from shared work",
                    crate::smp::TOO_LONG => "ran shared work for over 10 s",
                    crate::smp::STOPPED => "was stopped",
                    _ => "faulted in shared work",
                };
                return end(frame, slot, Some(p), why);
            }
            0
        }
        FINISH => {
            let text = if p.check(rcx, rdx) { unsafe { core::slice::from_raw_parts(rcx as *const u8, rdx.min(96) as usize) } } else { b"(no result)" };
            flush(&mut p);
            PROGRAMS.with(|all| all[slot] = Some(p));
            sched::end_current(Text::new(format_args!("{}", core::str::from_utf8(text).unwrap_or("(not text)"))));
            return sched::switch(frame, false);
        }
        ARGS => {
            let at = p.command_line as u64;
            let len = unsafe { core::slice::from_raw_parts(at as *const u8, LINE_ROOM) }.iter().position(|&b| b == 0).unwrap_or(0);
            frame.regs[11] = len as u64;
            at
        }
        SCORE => {
            if rdx > 128 || !p.check(rcx, rdx) {
                return end(frame, slot, Some(p), "passed a score from outside its memory");
            }
            let text = core::str::from_utf8(unsafe { core::slice::from_raw_parts(rcx as *const u8, rdx as usize) }).unwrap_or("?\t?");
            let (name, unit) = text.split_once('\t').unwrap_or((text, ""));
            crate::jobs::show_score(p.id, ui::Score { security: r9 != 0, name: intern(name), unit: intern(unit), milli: r8 });
            0
        }
        TRAINING => {
            if rdx != size_of::<ui::Training>() as u64 || !p.check(rcx, rdx) {
                return end(frame, slot, Some(p), "passed a training view from outside its memory");
            }
            // Every field is a number, so any bytes make a valid view.
            let view = unsafe { (rcx as *const ui::Training).read_unaligned() };
            crate::jobs::show_training(p.id, view);
            0
        }
        CHAT_CALL => {
            let memory = |at: u64, len: u64| p.check(at, len);
            let result = crate::chat::call(p.id, rcx, rdx, r8, r9, &memory, &|f| slow(f));
            match result {
                Ok(r) => r,
                Err(crate::chat::Refused::Bad(why)) => return end(frame, slot, Some(p), why),
                Err(crate::chat::Refused::Load(text)) => {
                    flush(&mut p);
                    PROGRAMS.with(|all| all[slot] = Some(p));
                    sched::end_current(text);
                    return sched::switch(frame, false);
                }
            }
        }
        n => match win32::call(&mut p, n, frame) {
            Ok(r) => r,
            Err(why) => return end(frame, slot, Some(p), why),
        },
    };
    PROGRAMS.with(|all| all[slot] = Some(p));
    frame.regs[14] = result;
    frame as *mut Frame as usize
}

/// Run work that may wait, such as for the disk, from a program's call: with
/// interrupts on, on the program's own kernel stack, as kernel code.
pub fn slow<R>(f: impl FnOnce() -> R) -> R {
    cpu::irq_on();
    let r = sched::kernel_call(f);
    cpu::irq_off();
    r
}

fn file_call(read: bool, path: &[u8], data: &mut [u8]) -> Result<usize, &'static str> {
    let path = core::str::from_utf8(path).map_err(|_| "not a path")?;
    slow(|| {
        if read {
            let bytes = storage::read(path, data.len())?;
            data[..bytes.len()].copy_from_slice(&bytes);
            Ok(bytes.len())
        } else {
            // Its folder too, if that is missing.
            if let Some((folder, _)) = path.rsplit_once('/').filter(|(f, _)| !f.is_empty()) {
                if storage::is_dir(folder).is_err() {
                    storage::make_dir(folder)?;
                }
            }
            storage::write(path, data).map(|()| 0)
        }
    })
}

/// Names that programs give the desktop live as long as the kernel; the same
/// name is kept once, and at most `NAMES` of them.
fn intern(name: &str) -> &'static str {
    const NAMES: usize = 64;
    static ALL: Global<alloc::vec::Vec<&'static str>> = Global::new(alloc::vec::Vec::new());
    let mut end = name.len().min(40);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    let name = &name[..end];
    // From the kernel's heap: the job's memory goes when the job ends.
    sched::kernel_call(|| ALL.with(|all| {
        if let Some(&known) = all.iter().find(|&&n| n == name) {
            return known;
        }
        if all.len() == NAMES {
            return "(other)";
        }
        let kept: &'static str = alloc::boxed::Box::leak(name.into());
        all.push(kept);
        kept
    }))
}

fn end(frame: &mut Frame, slot: usize, p: Option<Program>, why: &str) -> usize {
    if let Some(mut p) = p {
        flush(&mut p);
        PROGRAMS.with(|all| all[slot] = Some(p));
    }
    sched::fail_current(format_args!("the program {why}"));
    sched::switch(frame, false)
}

/// A byte of the program's output, shown a line at a time.
pub fn output(p: &mut Program, b: u8) {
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

const _: () = assert!(16 * (FUNCTIONS.len() + 1) <= STARTER && STARTER + 4 + 40 * pe::MAX_CALLBACKS + 16 <= COMMAND_LINE);
const _: () = assert!(TEB_TLS_SLOTS + 8 * win32::TLS_SLOTS <= TEB_TLS_ARRAY);
