//! Apps: WebAssembly programs, run by the wasmi interpreter, with the WASI calls
//! that programs built for `wasm32-wasip1` use. Rust, C, C++, Go (TinyGo), Zig
//! and others compile to it, so the same file runs on any IronMind machine.
//!
//! An app sees only what `Host` gives it: its arguments, text output, a clock
//! and random numbers. It has no files and no network, and its memory is capped
//! (the kernel also runs it inside a job's budget). Any other WASI call answers
//! "not supported" instead of stopping the app from starting.
#![cfg_attr(not(test), no_std)]
extern crate alloc;

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use wasmi::{Caller, Config, Engine, Error, Extern, ExternType, Linker, Module, Store, StoreLimits, StoreLimitsBuilder, Val};

/// What the system gives an app.
pub trait Host {
    /// Text the app writes to its output (fd 1) or errors (fd 2).
    fn write(&mut self, fd: u32, bytes: &[u8]);
    /// Nanoseconds since some fixed time.
    fn now(&self) -> u64;
    /// Unpredictable bytes.
    fn random(&mut self, buf: &mut [u8]);
}

struct State {
    host: Box<dyn Host>,
    args: Vec<String>,
    limits: StoreLimits,
}

// WASI error numbers.
const OK: i32 = 0;
const BADF: i32 = 8;
const FAULT: i32 = 21;
const NOSYS: i32 = 52;
const MODULE: &str = "wasi_snapshot_preview1";
/// The most one fd_write passes on; the app is told how much went, as POSIX allows.
const MAX_WRITE: usize = 64 << 10;
/// Tables an app may have; compilers make one.
const TABLES: usize = 4;

/// Runs the app's `_start` with `args` (the first is its name), its memory capped
/// at `memory` bytes. Returns its exit code, or why it failed.
pub fn run(wasm: &[u8], args: &[&str], memory: usize, host: Box<dyn Host>) -> Result<i32, String> {
    let engine = Engine::new(&Config::default());
    let module = Module::new(&engine, wasm).map_err(|e| format!("not a WebAssembly app: {e}"))?;
    // Tables live in host memory too: without a cap, a declared table of millions
    // of entries would get past `memory`. 16 bytes covers an entry and its overhead.
    let limits = StoreLimitsBuilder::new()
        .memory_size(memory)
        .table_elements(memory / 16)
        .tables(TABLES)
        .memories(1)
        .instances(1)
        .build();
    let state = State { host, args: args.iter().map(|a| String::from(*a)).collect(), limits };
    let mut store = Store::new(&engine, state);
    store.limiter(|s| &mut s.limits);
    let mut linker = Linker::<State>::new(&engine);
    wasi(&mut linker).map_err(|e| format!("{e}"))?;
    // Anything else the app imports from WASI answers "not supported".
    for import in module.imports() {
        if let (MODULE, ExternType::Func(ty)) = (import.module(), import.ty()) {
            let returns = ty.results().len();
            // Fails only for the calls `wasi` defined already, which is fine.
            let _ = linker.func_new(MODULE, import.name(), ty.clone(), move |_, _, out: &mut [Val]| {
                if returns == 1 {
                    out[0] = Val::I32(NOSYS);
                }
                Ok(())
            });
        }
    }
    let instance = linker.instantiate_and_start(&mut store, &module).map_err(|e| format!("{e}"))?;
    let start = instance.get_typed_func::<(), ()>(&store, "_start").map_err(|_| String::from("the app has no _start"))?;
    match start.call(&mut store, ()) {
        Ok(()) => Ok(0),
        Err(e) => e.i32_exit_status().ok_or_else(|| format!("{e}")),
    }
}

/// The app's memory, or None if it exports none.
fn memory<'a>(caller: &'a mut Caller<'_, State>) -> Option<(&'a mut [u8], &'a mut State)> {
    let m = caller.get_export("memory").and_then(Extern::into_memory)?;
    Some(m.data_and_store_mut(caller))
}

/// `len` bytes at `at`, if they lie within `mem`.
fn at(mem: &mut [u8], at: i32, len: usize) -> Option<&mut [u8]> {
    mem.get_mut(at as u32 as usize..(at as u32 as usize).checked_add(len)?)
}

fn put_u32(mem: &mut [u8], to: i32, v: u32) -> Option<()> {
    at(mem, to, 4)?.copy_from_slice(&v.to_le_bytes());
    Some(())
}

fn get_u32(mem: &mut [u8], from: i32) -> Option<u32> {
    Some(u32::from_le_bytes(at(mem, from, 4)?.try_into().ok()?))
}

/// The error number for a host call: 0, or FAULT if the app gave bad pointers.
fn status(done: Option<i32>) -> i32 {
    done.unwrap_or(FAULT)
}

fn wasi(l: &mut Linker<State>) -> Result<(), wasmi::errors::LinkerError> {
    l.func_wrap(MODULE, "proc_exit", |_: Caller<'_, State>, code: i32| -> Result<(), Error> { Err(Error::i32_exit(code)) })?;
    l.func_wrap(MODULE, "args_sizes_get", |mut c: Caller<'_, State>, count: i32, size: i32| -> i32 {
        status((|| {
            let (mem, s) = memory(&mut c)?;
            let bytes: usize = s.args.iter().map(|a| a.len() + 1).sum();
            put_u32(mem, count, s.args.len() as u32)?;
            put_u32(mem, size, bytes as u32)?;
            Some(OK)
        })())
    })?;
    l.func_wrap(MODULE, "args_get", |mut c: Caller<'_, State>, list: i32, buf: i32| -> i32 {
        status((|| {
            let (mem, s) = memory(&mut c)?;
            let mut to = buf;
            for (i, a) in s.args.iter().enumerate() {
                put_u32(mem, list.checked_add(4 * i as i32)?, to as u32)?;
                let room = at(mem, to, a.len() + 1)?;
                room[..a.len()].copy_from_slice(a.as_bytes());
                room[a.len()] = 0;
                to = to.checked_add(a.len() as i32 + 1)?;
            }
            Some(OK)
        })())
    })?;
    l.func_wrap(MODULE, "environ_sizes_get", |mut c: Caller<'_, State>, count: i32, size: i32| -> i32 {
        status((|| {
            let (mem, _) = memory(&mut c)?;
            put_u32(mem, count, 0)?;
            put_u32(mem, size, 0)?;
            Some(OK)
        })())
    })?;
    l.func_wrap(MODULE, "environ_get", |_: Caller<'_, State>, _: i32, _: i32| -> i32 { OK })?;
    l.func_wrap(MODULE, "fd_write", |mut c: Caller<'_, State>, fd: i32, iovs: i32, count: i32, written: i32| -> i32 {
        if fd != 1 && fd != 2 {
            return BADF;
        }
        status((|| {
            let (mem, s) = memory(&mut c)?;
            let mut total = 0u32;
            for i in 0..count {
                let iov = iovs.checked_add(i.checked_mul(8)?)?;
                let (ptr, len) = (get_u32(mem, iov)?, get_u32(mem, iov.checked_add(4)?)?);
                let bytes = at(mem, ptr as i32, len as usize)?;
                let room = MAX_WRITE - total as usize;
                s.host.write(fd as u32, &bytes[..bytes.len().min(room)]);
                total += bytes.len().min(room) as u32;
                if total as usize == MAX_WRITE {
                    break;
                }
            }
            put_u32(mem, written, total)?;
            Some(OK)
        })())
    })?;
    // No input: reading gives end of file.
    l.func_wrap(MODULE, "fd_read", |mut c: Caller<'_, State>, fd: i32, _: i32, _: i32, read: i32| -> i32 {
        if fd != 0 {
            return BADF;
        }
        status((|| put_u32(memory(&mut c)?.0, read, 0).map(|_| OK))())
    })?;
    // fd 0-2 are character devices, nothing else is open, and no folders are shared.
    l.func_wrap(MODULE, "fd_fdstat_get", |mut c: Caller<'_, State>, fd: i32, stat: i32| -> i32 {
        if !(0..=2).contains(&fd) {
            return BADF;
        }
        status((|| {
            let room = at(memory(&mut c)?.0, stat, 24)?;
            room.fill(0);
            room[0] = 2; // character device
            room[8..16].fill(0xFF); // all rights
            Some(OK)
        })())
    })?;
    l.func_wrap(MODULE, "fd_prestat_get", |_: Caller<'_, State>, _: i32, _: i32| -> i32 { BADF })?;
    l.func_wrap(MODULE, "fd_close", |_: Caller<'_, State>, fd: i32| -> i32 { if (0..=2).contains(&fd) { OK } else { BADF } })?;
    l.func_wrap(MODULE, "clock_time_get", |mut c: Caller<'_, State>, _: i32, _: i64, time: i32| -> i32 {
        status((|| {
            let (mem, s) = memory(&mut c)?;
            at(mem, time, 8)?.copy_from_slice(&s.host.now().to_le_bytes());
            Some(OK)
        })())
    })?;
    l.func_wrap(MODULE, "clock_res_get", |mut c: Caller<'_, State>, _: i32, res: i32| -> i32 {
        status((|| at(memory(&mut c)?.0, res, 8).map(|r| r.copy_from_slice(&1000u64.to_le_bytes())).map(|_| OK))())
    })?;
    l.func_wrap(MODULE, "random_get", |mut c: Caller<'_, State>, buf: i32, len: i32| -> i32 {
        status((|| {
            let (mem, s) = memory(&mut c)?;
            s.host.random(at(mem, buf, len as u32 as usize)?);
            Some(OK)
        })())
    })?;
    l.func_wrap(MODULE, "sched_yield", |_: Caller<'_, State>| -> i32 { OK })?;
    Ok(())
}

#[cfg(test)]
mod tests;
