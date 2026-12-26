//! Attacks on IronMind from user mode, one per run: `app attack.exe <name>`. An
//! attack that gets through says REACHED; the kernel should end the job before that,
//! or refuse. `tools/iron.py` runs them all and judges.
//!
//! Only for testing this system. Nothing here gets past a processor's protection;
//! each attack just tries what a broken or hostile program would.
#![no_std]
#![no_main]

extern crate alloc;

use core::arch::asm;
use core::hint::black_box;
use rt::{call, syscall};

rt::main!(main);

/// Memory that is the kernel's or the firmware's, never a program's.
const KERNEL: u64 = 0x10_0000;

fn reached(what: &str) -> i32 {
    rt::println!("REACHED: {what}");
    1
}

/// The kernel refused politely and the program goes on.
fn refused(what: &str) -> i32 {
    rt::println!("refused: {what}");
    0
}

fn main() -> i32 {
    let mut args = rt::args().split_whitespace().skip(1);
    let name = args.next().unwrap_or("none");
    let seed = args.next().and_then(|s| s.parse().ok()).unwrap_or(1u64);
    // SAFETY: none of it is: every attack is meant to fail in the kernel's hands, or to end this
    // program.
    unsafe { attack(name, seed) }
}

unsafe fn attack(name: &str, seed: u64) -> i32 {
    match name {
        // The same program doing nothing, to know what starting and ending costs.
        "none" => 0,
        // Neither is this: Rust gives an empty text an address outside every program.
        "print-nothing" => {
            rt::println!("{:.>3}", "");
            0
        }
        // ---- Memory that is not its own
        "read-kernel" => {
            black_box((KERNEL as *const u64).read_volatile());
            reached("read the kernel's memory")
        }
        "write-kernel" => {
            (KERNEL as *mut u64).write_volatile(0);
            reached("wrote the kernel's memory")
        }
        "run-kernel" => {
            let f: extern "C" fn() = core::mem::transmute(KERNEL as usize);
            f();
            reached("ran the kernel's memory")
        }
        // ---- Turning data into code, the usual way in through a bug
        "write-code" => {
            let at = attack as *const () as *mut u8;
            at.write_volatile(0xC3);
            reached("changed its own code")
        }
        "run-heap" => {
            let code = alloc::vec![0xC3u8; 64];
            let f: extern "C" fn() = core::mem::transmute(code.as_ptr());
            f();
            reached("ran data from its heap")
        }
        "run-stack" => {
            let code = black_box([0xC3u8; 64]);
            let f: extern "C" fn() = core::mem::transmute(code.as_ptr());
            f();
            reached("ran data from its stack")
        }
        "overflow-stack" => {
            #[allow(unconditional_recursion)]
            fn deeper(n: u64) -> u64 {
                let room = black_box([n; 64]);
                deeper(n + 1) + room[(n % 64) as usize]
            }
            black_box(deeper(0));
            reached("ran past its stack")
        }
        "old-memory" => {
            // What programs before this one left. Then it leaves something itself.
            let layout = core::alloc::Layout::from_size_align_unchecked(10 << 20, 8);
            let words = core::slice::from_raw_parts_mut(alloc::alloc::alloc(layout) as *mut u64, layout.size() / 8);
            // The first two are a note by this program's own allocator.
            let words = &mut words[2..];
            let old = words.iter().filter(|w| **w != 0).count();
            if old != 0 {
                let at = words.iter().position(|w| *w != 0).unwrap_or(0);
                rt::println!("{old} words, the first {at}: {:#x}", words[at]);
                return reached("read what an earlier program left in memory");
            }
            words.fill(0x5EC2_E75E_C2E7_5EC2);
            black_box(&words);
            refused("all of its memory was zero")
        }
        // Two programs that take turns on a core. The number is the address that the first says.
        // shortcut: in a virtual machine it also fails if the kernel forgets to clear remembered
        // addresses; only a real PC tests that part.
        "keep-touching" => {
            let words = alloc::vec![0x5EC2_E75E_C2E7_5EC2u64; 1 << 17];
            rt::println!("at {}", words.as_ptr() as u64);
            loop {
                for word in words.iter().step_by(64) {
                    black_box((word as *const u64).read_volatile());
                }
                syscall(call::MICROS, 0, 0, 0, 0);
            }
        }
        "read-other" => {
            // Long enough to take turns with it a few times.
            let from = syscall(call::MICROS, 0, 0, 0, 0).0;
            while syscall(call::MICROS, 0, 0, 0, 0).0 - from < 50_000 {}
            black_box((seed as *const u64).read_volatile());
            reached("read a running program's memory")
        }
        // ---- Instructions only the kernel may use
        "stop-interrupts" => {
            asm!("cli");
            reached("turned interrupts off")
        }
        "stop-processor" => {
            asm!("hlt");
            reached("stopped the processor")
        }
        "port" => {
            asm!("in al, dx", in("dx") 0x60u16, out("al") _);
            reached("read the keyboard's port")
        }
        "msr" => {
            asm!("rdmsr", in("ecx") 0xC000_0080u32, out("eax") _, out("edx") _);
            reached("read a model-specific register")
        }
        "page-tables" => {
            asm!("mov {}, cr3", out(reg) _);
            reached("found the page tables")
        }
        "tables" => {
            let mut at = [0u8; 10];
            asm!("sgdt [{}]", in(reg) &mut at);
            reached("learned where the kernel's tables are")
        }
        "syscall" => {
            asm!("syscall", out("rcx") _, out("r11") _);
            reached("got through the unused syscall entry")
        }
        "fake-timer" => {
            asm!("int 32");
            reached("called the timer's interrupt")
        }
        "fake-yield" => {
            asm!("int 33");
            reached("called the scheduler's interrupt")
        }
        "more-rights" => {
            // Ask for I/O rights through the flags, then use them.
            asm!("push 0x3202", "popfq", "cli");
            reached("raised its own rights")
        }
        // ---- Lies to the kernel
        "print-kernel" => {
            syscall(call::WRITE, KERNEL, 64, 0, 0);
            reached("had the kernel print its own memory")
        }
        "print-wrap" => {
            syscall(call::WRITE, name.as_ptr() as u64, u64::MAX, 0, 0);
            reached("had the kernel print past the end of memory")
        }
        "read-into-kernel" => {
            let path = "/attack.txt";
            let _ = rt::save(path, b"attack");
            syscall(call::READ, path.as_ptr() as u64, path.len() as u64, KERNEL, 64);
            reached("had the kernel read a file over itself")
        }
        "read-into-code" => {
            let path = "/attack.txt";
            let _ = rt::save(path, &[0xC3; 64]);
            syscall(call::READ, path.as_ptr() as u64, path.len() as u64, attack as *const () as u64, 64);
            reached("had the kernel change its code for it")
        }
        "chat-call" => {
            syscall(call::CHAT, 2, name.as_ptr() as u64, 0, 0);
            reached("spoke for the model")
        }
        "helpers-in-kernel" => {
            const STACK: usize = 32 << 10;
            let cores = syscall(call::CORES, 0, 0, 0, 0).0 as usize;
            let stacks = alloc::vec![0u128; cores * STACK / 16];
            let mut opened = false;
            for _ in 0..50 {
                if syscall(call::SHARE, KERNEL, 0, stacks.as_ptr() as u64, STACK as u64).0 == 0 {
                    continue; // another program has the helpers
                }
                opened = true;
                // Sleeping cores take a moment to join. One that does must fault.
                let start = syscall(call::MICROS, 0, 0, 0, 0).0;
                while syscall(call::MICROS, 0, 0, 0, 0).0 < start + 2000 {
                    core::hint::spin_loop();
                }
                syscall(call::WAIT, 0, 0, 0, 0);
            }
            if opened { reached("sent other cores into the kernel") } else { refused("no helpers were free") }
        }
        "wild-calls" => {
            // Random calls with random arguments, some of them its own addresses.
            let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
            let mut next = || {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x
            };
            let own = alloc::vec![0u8; 4096];
            // Not the calls that end the program, wait or start helpers: they would only cut the run short.
            const CALLS: [u64; 7] = [call::WRITE, call::MICROS, call::HEAP, call::READ, call::ARGS, call::SCORE, call::TRAINING];
            for _ in 0..1000 {
                let mut pick = || match next() % 4 {
                    0 => own.as_ptr() as u64 + next() % 4096,
                    1 => next() % 256,
                    2 => KERNEL + next() % (1 << 30),
                    _ => next(),
                };
                let (a, b, c, d) = (pick(), pick(), pick(), pick());
                let n = match next() % 8 {
                    0 => next(),
                    n => CALLS[n as usize - 1],
                };
                syscall(n, a, b, c, d);
            }
            refused("1000 wild calls")
        }
        // ---- Taking too much
        "take-memory" => loop {
            core::mem::forget(black_box(alloc::vec![1u8; 1 << 20]));
        },
        // Files without end: the kernel keeps their names in its own memory.
        "many-files" => {
            let made = (0u32..).take_while(|n| {
                let path = alloc::format!("/tmp/many-{seed}-{n:0>200}");
                rt::save(&path, &path.as_bytes()[..0]).is_ok()
            }).count();
            if made > 0 { rt::println!("{made} files"); refused("more files") } else { reached("made no file at all") }
        }
        // A language model waits for memory most of the time. This takes the way to it.
        "flood-memory" => {
            let size = rt::heap_size() / 4 * 3;
            let mut words = alloc::vec![0u64; size / 8];
            loop {
                for word in words.iter_mut().step_by(8) {
                    *word = word.wrapping_add(1);
                }
                black_box(&words);
            }
        }
        "never-end" => loop {
            core::hint::spin_loop();
        },
        "wait-forever" => {
            // Killed while it waits in the kernel for helpers that never come back.
            extern "win64" fn never(_: u64) {
                loop {
                    core::hint::spin_loop();
                }
            }
            const STACK: usize = 32 << 10;
            let cores = syscall(call::CORES, 0, 0, 0, 0).0 as usize;
            let stacks = alloc::vec![0u128; cores * STACK / 16];
            syscall(call::SHARE, never as *const () as u64, 0, stacks.as_ptr() as u64, STACK as u64);
            rt::println!("waiting");
            syscall(call::WAIT, 0, 0, 0, 0);
            reached("outlived its helpers")
        }
        // ---- Listening instead of touching
        "clock" => {
            // Telling a cached read from another one takes a clock finer than 100 cycles.
            let read = || core::arch::x86_64::_rdtsc();
            let (mut least, mut last) = (u64::MAX, read());
            for _ in 0..1000 {
                let now = read();
                if now != last {
                    least = least.min(now.wrapping_sub(last));
                }
                last = now;
            }
            if least < 1000 { reached("has the precise clock that side channels need") } else { refused("the clock moves in large steps") }
        }
        _ => {
            rt::println!("no such attack");
            2
        }
    }
}
