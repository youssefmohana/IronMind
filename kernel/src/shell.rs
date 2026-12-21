//! The serial console, and the commands of the system that shells pass on.

use crate::console::{self, CONSOLE};
use crate::jobs::Kind;
use crate::sched::kernel_call;
use crate::session::{self, SERIAL};
use crate::{apps, chat, cpu, input, interrupts, memory, sched, smp, storage};
use ai::admit::{parse_size, Priority};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt::Write;
use uefi::runtime::{reset, ResetType};
use uefi::Status;

/// Write a line. Writing to a `String` cannot fail.
macro_rules! say {
    ($out:expr, $($t:tt)*) => { let _ = writeln!($out, $($t)*); };
}

/// The serial console: reads lines and shows what the serial session makes of them.
pub fn run() -> ! {
    let mut out = Vec::new();
    let mut state = session::take(SERIAL, &mut out);
    loop {
        print_bytes(&out);
        out.clear();
        let who = if state.user == "root" { String::new() } else { format!("{}@", state.user) };
        let prompt = match state.folder.as_str() {
            _ if state.more => String::from("> "),
            "/" => format!("{who}ironmind> "),
            folder => format!("{who}ironmind:{folder}> "),
        };
        CONSOLE.with(|c| c.start_line(&prompt));
        let Some(line) = read_line() else {
            session::interrupt(SERIAL);
            state.more = false;
            continue;
        };
        let text = String::from_utf8_lossy(&line).into_owned();
        if let Err(e) = session::send(SERIAL, &text, 100) {
            console::print(format_args!("{e}\n"));
            continue;
        }
        loop {
            state = session::take(SERIAL, &mut out);
            print_bytes(&out);
            out.clear();
            if input::take_serial(3) {
                session::interrupt(SERIAL);
            }
            if !state.running {
                break;
            }
            if state.secret {
                // A password: read it without showing it.
                CONSOLE.with(|c| {
                    c.hidden = true;
                    c.start_line("");
                });
                let line = read_line();
                CONSOLE.with(|c| c.hidden = false);
                match line {
                    Some(l) => {
                        let _ = session::answer(SERIAL, &String::from_utf8_lossy(&l));
                    }
                    None => session::interrupt(SERIAL),
                }
                continue;
            }
            sched::block_unless(|| session::news(SERIAL) || input::serial_holds(3));
        }
    }
}

fn print_bytes(bytes: &[u8]) {
    CONSOLE.with(|c| c.write_bytes(bytes));
}

/// A typed line, or `None` after Ctrl+C.
fn read_line() -> Option<Vec<u8>> {
    loop {
        match input::read_serial() {
            Some(b) => {
                if let Some(done) = CONSOLE.with(|c| c.edit(b)) {
                    return done;
                }
            }
            None => sched::block_unless(input::has_serial),
        }
    }
}

/// Commands of the system that the shell passes on. Returns their output.
pub fn execute(line: &str) -> Result<String, &'static str> {
    kernel_call(|| {
        let mut out = String::new();
        run_command(line, &mut out)?;
        Ok(out)
    })
}

fn run_command(line: &str, out: &mut String) -> Result<(), &'static str> {
    let mut words = line.split_whitespace();
    match words.next() {
        None => {}
        Some("run") => submit(words, out)?,
        Some("chat") => {
            let (mut path, mut seed) = (None, None);
            while let Some(w) = words.next() {
                match w {
                    "--seed" => seed = Some(words.next().and_then(|n| n.parse().ok()).filter(|&n| n != 0).ok_or("--seed needs a number above 0")?),
                    p => path = Some(p.into()),
                }
            }
            let path = match path {
                Some(p) => p,
                None => chat::first_model()?,
            };
            let (id, mem) = chat::start(&path, seed)?;
            say!(out, "job {id} loads {path}, using up to {} MB", mem.div_ceil(1 << 20));
        }
        Some("app") => {
            let mut line = String::new();
            let mut mem = 16 << 20;
            while let Some(w) = words.next() {
                if w == "--mem" {
                    mem = words.next().and_then(parse_size).ok_or("--mem needs a size like 64M")?;
                } else {
                    line.push_str(w);
                    line.push(' ');
                }
            }
            if line.is_empty() {
                return Err("usage: app <file.wasm | file.exe | hello> [args] [--mem 16M]");
            }
            if mem < 4 << 20 {
                return Err("an app needs at least 4M");
            }
            let id = apps::start(line.trim_end(), mem)?;
            say!(out, "job {id} runs {}, using up to {} MB", line.trim_end(), mem >> 20);
        }
        Some("ps") => list_jobs(out),
        Some("kill") => {
            let id = words.next().and_then(|w| w.parse().ok()).ok_or("give it a job number, see: ps")?;
            sched::kill(id)?;
        }
        Some("mem") => {
            let (k, p) = (memory::kernel_usage(), memory::pool_usage());
            say!(out, "kernel heap   {:>6} KB used of {:>6} MB", k.used >> 10, k.size >> 20);
            say!(out, "AI job pool   {:>6} MB used of {:>6} MB", p.used >> 20, p.size >> 20);
            say!(out, "largest job   {:>6} MB", memory::pool_largest() >> 20);
            say!(out, "each shell    {:>6} MB of its own", memory::session_size() >> 20);
            say!(out, "jobs at once  {:>6}", memory::max_jobs());
        }
        Some("cpu") => {
            let simd = if ai::simd::detect() { "AVX2" } else { "SSE" };
            say!(out, "{}, {} MHz, {} cores, vector math: {simd}", cpu_name(), cpu::tsc_mhz(), smp::cores());
        }
        Some("format") => {
            if words.next() != Some("--erase") {
                return Err("this erases everything on the disk. To go ahead: format --erase");
            }
            storage::format()?;
            say!(out, "the disk is now empty");
        }
        Some("net") => crate::net::status(out)?,
        Some("get") => {
            let url = words.next().ok_or("usage: get <http://...> [file]")?;
            let start = cpu::tsc();
            // Downloads are held in kernel memory until saved.
            let data = crate::net::get(url, memory::kernel_usage().size / 4)?;
            let ms = cpu::micros_since(start) / 1000;
            let speed = data.len() as u64 * 1000 / ms.max(1) >> 10;
            match words.next() {
                Some(file) => {
                    storage::write(file, &data)?;
                    say!(out, "saved {} bytes to {file} in {ms} ms, {speed} KB/s", data.len());
                }
                None => match core::str::from_utf8(&data) {
                    Ok(text) if data.len() <= 4096 => out.push_str(text),
                    _ => {
                        say!(out, "got {} bytes in {ms} ms, {speed} KB/s; give a file name to keep them", data.len());
                    }
                },
            }
        }
        Some("reboot") => reset(ResetType::COLD, Status::SUCCESS, None),
        Some("shutdown") => reset(ResetType::SHUTDOWN, Status::SUCCESS, None),
        Some(_) => return Err("this does not work here"),
    }
    Ok(())
}

fn submit<'a>(mut words: impl Iterator<Item = &'a str>, out: &mut String) -> Result<(), &'static str> {
    let name = words.next().ok_or("usage: run <job> [--mem 16M] [--prio high]")?;
    let (mut size, mut mem, mut priority) = (None, 16 << 20, Priority::Normal);
    while let Some(w) = words.next() {
        match w {
            "--mem" => mem = words.next().and_then(parse_size).ok_or("--mem needs a size like 64M")?,
            "--prio" => {
                priority = words.next().and_then(Priority::parse).ok_or("--prio is low, normal or high")?
            }
            _ => {
                let n = w.parse().ok().filter(|n| (1..=4096).contains(n));
                size = Some(n.ok_or("size must be between 1 and 4096")?);
            }
        }
    }
    if mem < 64 << 10 {
        return Err("a job needs at least 64K");
    }
    let kind = Kind::parse(name, size).ok_or("unknown job, try: help run")?;
    let id = sched::submit(kind, priority, mem)?;
    say!(out, "job {id} queued");
    Ok(())
}

fn list_jobs(out: &mut String) {
    say!(out, "{:>4}  {:<6} {:<8} {:<7} {:>15} {:>9}  RESULT", "ID", "JOB", "STATE", "PRIO", "PEAK/BUDGET", "CPU");
    for j in sched::jobs() {
        say!(out, 
            "{:>4}  {:<6} {:<8} {:<7} {:>6}K/{:>6}K {:>5}.{:02}s  {}",
            j.id,
            j.kind.name(),
            j.state.name(),
            j.priority.name(),
            j.peak >> 10,
            j.mem >> 10,
            j.cpu_ticks / interrupts::TICKS_PER_SECOND,
            j.cpu_ticks % interrupts::TICKS_PER_SECOND,
            j.result.as_str()
        );
    }
}

pub fn cpu_name() -> String {
    let mut brand = [0u8; 48];
    if cpu::cpuid(0x8000_0000)[0] >= 0x8000_0004 {
        for i in 0..3 {
            for (j, r) in cpu::cpuid(0x8000_0002 + i as u32).iter().enumerate() {
                brand[i * 16 + j * 4..][..4].copy_from_slice(&r.to_le_bytes());
            }
        }
    }
    core::str::from_utf8(&brand).unwrap_or("").trim_matches(['\0', ' ']).to_string()
}
