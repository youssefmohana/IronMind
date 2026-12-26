//! Apps: WebAssembly programs, run by the wasmi interpreter, with the WASI calls
//! that programs built for `wasm32-wasip1` use. Rust, C, C++, Go (TinyGo), Zig
//! and others compile to it, so the same file runs on any IronMind machine.
//!
//! An app sees only what `Host` gives it: its arguments, text output, a clock and
//! random numbers, and, if its user allowed that, folders, the network and the
//! model. It can show a window of cards. Its memory is capped (the kernel also runs
//! it inside a job's budget). Any other WASI call answers "not supported" instead of
//! stopping the app from starting.
#![cfg_attr(not(test), no_std)]
extern crate alloc;

mod calls;
mod files;
mod manifest;

pub use files::{Fault, Item};
pub use manifest::{Manifest, Right};

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use wasmi::{Config, Engine, ExternType, Linker, Module, Store, StoreLimits, StoreLimitsBuilder, Val};

/// What the system gives an app.
pub trait Host {
    /// Text the app writes to its output (fd 1) or errors (fd 2).
    fn write(&mut self, fd: u32, bytes: &[u8]);
    /// Nanoseconds since some fixed time.
    fn now(&self) -> u64;
    /// Unpredictable bytes.
    fn random(&mut self, buf: &mut [u8]);

    /// The folders it may use: (what the app calls it, its path here).
    fn folders(&self) -> Vec<(String, String)> {
        Vec::new()
    }
    // Paths below are full ones, inside the folders.
    fn stat(&mut self, _path: &str) -> Result<Item, Fault> {
        Err(Fault::NotFound)
    }
    fn read(&mut self, _path: &str, _limit: usize) -> Result<Vec<u8>, Fault> {
        Err(Fault::NotFound)
    }
    /// Write a whole file.
    fn save(&mut self, _path: &str, _data: &[u8]) -> Result<(), Fault> {
        Err(Fault::Denied)
    }
    fn list(&mut self, _path: &str) -> Result<Vec<Item>, Fault> {
        Err(Fault::NotFound)
    }
    fn make_dir(&mut self, _path: &str) -> Result<(), Fault> {
        Err(Fault::Denied)
    }
    fn remove(&mut self, _path: &str) -> Result<(), Fault> {
        Err(Fault::Denied)
    }
    fn rename(&mut self, _from: &str, _to: &str) -> Result<(), Fault> {
        Err(Fault::Denied)
    }

    fn sleep(&mut self, _micros: u64) {}
    /// Show the app's window: a list from the `panel` crate.
    fn show(&mut self, _list: &[u8]) -> Result<(), Fault> {
        Err(Fault::NotSupported)
    }
    /// What a person did in the window, or nothing after `ms` milliseconds (-1: ever).
    fn wait(&mut self, _ms: i32) -> Vec<u8> {
        Vec::new()
    }
    /// Fetch an address.
    fn get(&mut self, _url: &str) -> Result<Vec<u8>, Fault> {
        Err(Fault::Denied)
    }
    /// Ask the language model.
    fn ask(&mut self, _question: &str) -> Result<String, Fault> {
        Err(Fault::Denied)
    }
    /// The app made this call, and how it went. For the inspector.
    fn called(&mut self, _name: &'static str, _fault: Option<Fault>) {}
}

struct State {
    host: Box<dyn Host>,
    args: Vec<String>,
    files: files::Files,
    limits: StoreLimits,
}

const MODULE: &str = "wasi_snapshot_preview1";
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
    // An app's open files may take half as much again as its memory.
    let files = files::Files::new(host.folders(), memory / 2);
    let state = State { host, args: args.iter().map(|a| String::from(*a)).collect(), files, limits };
    let mut store = Store::new(&engine, state);
    store.limiter(|s| &mut s.limits);
    let mut linker = Linker::<State>::new(&engine);
    calls::define(&mut linker).map_err(|e| format!("{e}"))?;
    // Anything else the app imports from WASI answers "not supported".
    for import in module.imports() {
        if let (MODULE, ExternType::Func(ty)) = (import.module(), import.ty()) {
            let returns = ty.results().len();
            // Fails only for the calls defined already, which is fine.
            let _ = linker.func_new(MODULE, import.name(), ty.clone(), move |mut c, _, out: &mut [Val]| {
                c.data_mut().host.called("a call IronMind does not have", Some(Fault::NoSuchCall));
                if returns == 1 {
                    out[0] = Val::I32(Fault::NoSuchCall as i32);
                }
                Ok(())
            });
        }
    }
    let instance = linker.instantiate_and_start(&mut store, &module).map_err(|e| format!("{e}"))?;
    let start = instance.get_typed_func::<(), ()>(&store, "_start").map_err(|_| String::from("the app has no _start"))?;
    let result = match start.call(&mut store, ()) {
        Ok(()) => Ok(0),
        Err(e) => e.i32_exit_status().ok_or_else(|| format!("{e}")),
    };
    let State { host, files, .. } = store.data_mut();
    files.end(host.as_mut())?;
    result
}

#[cfg(test)]
mod tests;
