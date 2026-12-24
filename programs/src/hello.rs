//! A Rust program for IronMind: prints, keeps time, and saves and reads a file
//! through the kernel calls of `rt`.
#![no_std]
#![no_main]

extern crate alloc;

rt::main!(main);

fn main() -> i32 {
    let start = rt::micros();
    rt::println!("Hello from a Rust program on IronMind!");
    let text = alloc::format!("written by a program in user mode at {} us", start);
    if rt::save("/rust-hello.txt", text.as_bytes()).is_err() {
        rt::println!("could not save /rust-hello.txt");
        return 1;
    }
    // The allocator skips clearing memory that was never used: only that.
    for len in [40, 100_000, 300_000] {
        drop(core::hint::black_box(alloc::vec![0xFFu8; len]));
        if core::hint::black_box(alloc::vec![0u8; 2 * len]).iter().any(|&b| b != 0) {
            rt::println!("new memory was not clear");
            return 3;
        }
    }
    let mut back = [0u8; 128];
    match rt::read("/rust-hello.txt", &mut back) {
        Ok(n) if &back[..n] == text.as_bytes() => rt::println!("saved and read back {n} bytes"),
        _ => {
            rt::println!("the file came back different");
            return 2;
        }
    }
    rt::println!("took {} us", rt::micros() - start);
    0
}
