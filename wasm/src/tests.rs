//! Small apps written byte by byte, so the tests need no WebAssembly compiler.

use super::*;
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone, Default)]
struct Out(Rc<RefCell<Vec<u8>>>);

impl Host for Out {
    fn write(&mut self, _: u32, bytes: &[u8]) {
        self.0.borrow_mut().extend_from_slice(bytes);
    }
    fn now(&self) -> u64 {
        5
    }
    fn random(&mut self, buf: &mut [u8]) {
        buf.fill(4);
    }
}

fn leb(mut v: u32, out: &mut Vec<u8>) {
    loop {
        let b = (v & 127) as u8;
        v >>= 7;
        out.push(if v == 0 { b } else { b | 128 });
        if v == 0 {
            return;
        }
    }
}

fn i32_const(v: i32, out: &mut Vec<u8>) {
    // Signed LEB128.
    out.push(0x41);
    let mut v = v as i64;
    loop {
        let b = (v & 127) as u8;
        v >>= 7;
        let done = (v == 0 && b & 64 == 0) || (v == -1 && b & 64 != 0);
        out.push(if done { b } else { b | 128 });
        if done {
            return;
        }
    }
}

fn vec(items: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    leb(items.len() as u32, &mut out);
    items.iter().for_each(|i| out.extend(i));
    out
}

fn name(s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    leb(s.len() as u32, &mut out);
    out.extend(s.as_bytes());
    out
}

/// A module that imports WASI functions `imports` (name, params, results), has
/// one page of memory with `data` at 64, and a `_start` with `body`.
fn app(imports: &[(&str, usize, usize)], data: &[u8], body: &[u8]) -> Vec<u8> {
    let i32s = |n| vec(&vec![vec![0x7F]; n]);
    let mut types: Vec<Vec<u8>> = imports.iter().map(|&(_, p, r)| [vec![0x60], i32s(p), i32s(r)].concat()).collect();
    types.push(vec![0x60, 0, 0]);
    let imports: Vec<Vec<u8>> =
        imports.iter().enumerate().map(|(i, &(n, _, _))| [name("wasi_snapshot_preview1"), name(n), vec![0, i as u8]].concat()).collect();
    let start = imports.len() as u8;
    let mut code = vec![0];
    code.extend(body);
    code.push(0x0B);
    let mut sized = Vec::new();
    leb(code.len() as u32, &mut sized);
    sized.extend(code);
    let mut segment = vec![0];
    i32_const(64, &mut segment);
    segment.push(0x0B);
    leb(data.len() as u32, &mut segment);
    segment.extend(data);
    let sections: [(u8, Vec<u8>); 7] = [
        (1, vec(&types)),
        (2, vec(&imports)),
        (3, vec(&[vec![start]])),
        (5, vec(&[vec![0, 1]])),
        (7, vec(&[[name("memory"), vec![2, 0]].concat(), [name("_start"), vec![0, start]].concat()])),
        (10, vec(&[sized])),
        (11, vec(&[segment])),
    ];
    module(&sections)
}

/// A module from its sections (id, contents).
fn module(sections: &[(u8, Vec<u8>)]) -> Vec<u8> {
    let mut out = b"\0asm\x01\0\0\0".to_vec();
    for (id, body) in sections {
        out.push(*id);
        leb(body.len() as u32, &mut out);
        out.extend(body);
    }
    out
}

const WRITE: (&str, usize, usize) = ("fd_write", 4, 1);
const EXIT: (&str, usize, usize) = ("proc_exit", 1, 0);

/// Calls import `f` with `args`, then exits with what it returned.
fn call_and_exit(f: u8, args: &[i32], exit: u8) -> Vec<u8> {
    let mut body = Vec::new();
    args.iter().for_each(|&a| i32_const(a, &mut body));
    body.extend([0x10, f, 0x10, exit]);
    body
}

fn run_app(wasm: &[u8], memory: usize) -> (Result<i32, String>, String) {
    let out = Out::default();
    let result = run(wasm, &["app", "one"], memory, Box::new(out.clone()));
    let text = String::from_utf8(out.0.borrow().clone()).unwrap();
    (result, text)
}

#[test]
fn hello_writes_and_exits() {
    // At 64: an iovec pointing at the text after it.
    let mut data = Vec::new();
    data.extend(72u32.to_le_bytes());
    data.extend(6u32.to_le_bytes());
    data.extend(b"hello\n");
    let wasm = app(&[WRITE, EXIT], &data, &call_and_exit(0, &[1, 64, 1, 32], 1));
    assert_eq!(run_app(&wasm, 1 << 20), (Ok(0), "hello\n".into()), "fd_write returns 0, the exit code");
    // Writing to a file that is not open, and from outside memory.
    let wasm = app(&[WRITE, EXIT], &data, &call_and_exit(0, &[5, 64, 1, 32], 1));
    assert_eq!(run_app(&wasm, 1 << 20).0, Ok(Fault::NotOpen as i32));
    let wasm = app(&[WRITE, EXIT], &data, &call_and_exit(0, &[1, 65530, 1, 32], 1));
    assert_eq!(run_app(&wasm, 1 << 20).0, Ok(Fault::Pointer as i32));
}

#[test]
fn arguments_reach_the_app() {
    // args_sizes_get writes the count at 0, then the app exits with it.
    let mut body = call_and_exit(0, &[0, 4], 1);
    body.truncate(body.len() - 2);
    body.extend([0x1A]); // drop the status
    i32_const(0, &mut body);
    body.extend([0x28, 2, 0]); // i32.load
    body.extend([0x10, 1]);
    let wasm = app(&[("args_sizes_get", 2, 1), EXIT], &[], &body);
    assert_eq!(run_app(&wasm, 1 << 20).0, Ok(2));
}

#[test]
fn unknown_calls_answer_not_supported() {
    let wasm = app(&[("sock_recv", 6, 1), EXIT], &[], &call_and_exit(0, &[0; 6], 1));
    assert_eq!(run_app(&wasm, 1 << 20).0, Ok(Fault::NoSuchCall as i32));
}

#[test]
fn memory_stays_within_its_cap() {
    // Grow by 100 pages (6.4 MB), exit with the result: -1 if refused.
    let mut body = Vec::new();
    i32_const(100, &mut body);
    body.extend([0x40, 0, 0x10, 0]);
    let wasm = app(&[EXIT], &[], &body);
    assert_eq!(run_app(&wasm, 1 << 20).0, Ok(-1));
    assert_eq!(run_app(&wasm, 16 << 20).0, Ok(1), "the old size in pages");
}

/// Files and rights.
mod shared;
/// Apps that try to break out of the sandbox or take more than they were given.
mod attacks;

#[test]
fn bad_apps_fail_cleanly() {
    assert!(run_app(b"not wasm", 1 << 20).0.unwrap_err().contains("not a WebAssembly app"));
    let wasm = app(&[EXIT], &[], &[0x00]); // unreachable
    assert!(run_app(&wasm, 1 << 20).0.is_err());
}

/// The `hello` app the kernel ships. Rewrite it with `BLESS=1 cargo test -p wasm`.
fn hello() -> Vec<u8> {
    let text = b"Hello from a WebAssembly app on IronMind!\n";
    let mut data = Vec::new();
    data.extend(72u32.to_le_bytes());
    data.extend((text.len() as u32).to_le_bytes());
    data.extend(text);
    app(&[WRITE, EXIT], &data, &call_and_exit(0, &[1, 64, 1, 32], 1))
}

/// An app that never ends and keeps asking for memory, for the system test.
fn spin() -> Vec<u8> {
    // loop: memory.grow(1), drop, br 0
    app(&[], &[], &[0x03, 0x40, 0x41, 1, 0x40, 0, 0x1A, 0x0C, 0, 0x0B])
}

#[test]
fn shipped_apps_are_current() {
    // bomb and deep attack the sandbox, for the system test: a table of 20
    // million entries, and a _start that calls itself.
    let shipped = [("hello", hello()), ("spin", spin()), ("bomb", attacks::with_table(20_000_000, &[])), ("deep", app(&[], &[], &[0x10, 0]))];
    for (name, wasm) in shipped {
        let path = format!("{}/apps/{name}.wasm", env!("CARGO_MANIFEST_DIR"));
        if std::env::var_os("BLESS").is_some() {
            std::fs::write(&path, &wasm).unwrap();
        }
        assert_eq!(std::fs::read(&path).unwrap(), wasm, "run with BLESS=1 to rewrite {path}");
    }
    assert_eq!(run_app(&hello(), 1 << 20), (Ok(0), "Hello from a WebAssembly app on IronMind!\n".into()));
}
