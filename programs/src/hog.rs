//! The built-in `hog` job: allocates until its budget runs out, to show that the
//! limit holds. Runs in user mode, so it cannot touch anything but its own memory.
#![no_std]
#![no_main]

extern crate alloc;
use alloc::vec::Vec;

rt::main!(main);

fn main() -> i32 {
    let mut blocks: Vec<Vec<u8>> = Vec::new();
    loop {
        blocks.push(alloc::vec![1u8; 1 << 20]);
        if blocks.len() % 8 == 0 {
            rt::println!("holding {} MB", blocks.len());
        }
    }
}
