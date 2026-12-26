//! Each test is an app that attacks the sandbox. The sandbox holds if the app
//! fails cleanly or gets only what it was given, and the host is unharmed.

use super::*;

const CAP: usize = 1 << 20;

/// A module with one table of `min` entries, proc_exit as import 0, and a
/// `_start` (function 1) with `body`.
pub(super) fn with_table(min: u32, body: &[u8]) -> Vec<u8> {
    let mut table = vec![1, 0x70, 0];
    leb(min, &mut table);
    let mut code = vec![0];
    code.extend(body);
    code.push(0x0B);
    let mut sized = Vec::new();
    leb(code.len() as u32, &mut sized);
    sized.extend(code);
    module(&[
        (1, vec(&[vec![0x60, 1, 0x7F, 0], vec![0x60, 0, 0]])),
        (2, vec(&[[name(MODULE), name("proc_exit"), vec![0, 0]].concat()])),
        (3, vec(&[vec![1]])),
        (4, table),
        (7, vec(&[[name("_start"), vec![0, 1]].concat()])),
        (10, vec(&[sized])),
    ])
}

/// A module whose `_start` (function 0) does nothing, with `extra` sections.
fn empty(extra: &[(u8, Vec<u8>)]) -> Vec<u8> {
    let mut sections = vec![(1, vec(&[vec![0x60, 0, 0]])), (3, vec(&[vec![0]]))];
    sections.extend(extra.iter().cloned());
    sections.push((7, vec(&[[name("_start"), vec![0, 0]].concat()])));
    sections.push((10, vec(&[vec![2, 0, 0x0B]])));
    sections.sort_by_key(|(id, _)| *id);
    module(&sections)
}

#[test]
fn reading_outside_memory_traps() {
    let mut body = Vec::new();
    i32_const(-16, &mut body); // 4 GB - 16: far past the one page it has
    body.extend([0x28, 2, 0, 0x1A]);
    let err = run_app(&app(&[EXIT], &[], &body), CAP).0.unwrap_err();
    assert!(err.contains("out of bounds"), "{err}");
}

#[test]
fn a_huge_table_cannot_get_around_the_memory_cap() {
    // 20 million entries is about 160 MB of host memory, for an app given 1 MB.
    assert!(run_app(&with_table(20_000_000, &[]), CAP).0.is_err());
    // Growing a small table instead is refused too: table.grow answers -1.
    let mut grow = vec![0xD0, 0x70];
    i32_const(20_000_000, &mut grow);
    grow.extend([0xFC, 15, 0, 0x10, 0]);
    assert_eq!(run_app(&with_table(1, &grow), CAP).0, Ok(-1));
}

#[test]
fn a_huge_first_memory_is_refused() {
    // 1000 pages is 64 MB.
    let mut memory = vec![1, 0];
    leb(1000, &mut memory);
    assert!(run_app(&empty(&[(5, memory)]), CAP).0.is_err());
}

#[test]
fn endless_recursion_traps() {
    // _start calls itself.
    assert!(run_app(&app(&[], &[], &[0x10, 0]), CAP).0.is_err());
}

#[test]
fn one_write_cannot_flood_the_output() {
    // 1000 iovecs, each pointing at the whole 64 KB page: 64 MB from one call.
    let data: Vec<u8> = (0..1000).flat_map(|_| [0u32.to_le_bytes(), 65536u32.to_le_bytes()].concat()).collect();
    let mut body = call_and_exit(0, &[1, 64, 1000, 32], 1);
    body.truncate(body.len() - 2);
    body.push(0x1A);
    i32_const(32, &mut body);
    body.extend([0x28, 2, 0, 0x10, 1]); // exit with the count written
    let (result, text) = run_app(&app(&[WRITE, EXIT], &data, &body), CAP);
    assert_eq!(result, Ok(crate::calls::MAX_WRITE as i32), "a short write, as POSIX allows");
    assert_eq!(text.len(), crate::calls::MAX_WRITE);
}

#[test]
fn host_calls_never_write_past_memory() {
    // The arguments' text would start 2 bytes before the end of memory.
    let wasm = app(&[("args_get", 2, 1), EXIT], &[], &call_and_exit(0, &[0, 65534], 1));
    assert_eq!(run_app(&wasm, CAP).0, Ok(Fault::Pointer as i32));
}

#[test]
fn only_wasi_can_be_imported() {
    let foreign = |kind: Vec<u8>| empty(&[(2, vec(&[[name("env"), name("x"), kind].concat()]))]);
    // A function, or the memory, from anywhere but WASI.
    assert!(run_app(&foreign(vec![0, 0]), CAP).0.is_err());
    assert!(run_app(&foreign(vec![2, 0, 1]), CAP).0.is_err());
    // A WASI call with the wrong signature.
    assert!(run_app(&app(&[("fd_write", 0, 0), EXIT], &[], &[]), CAP).0.is_err());
}
