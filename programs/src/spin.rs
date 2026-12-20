//! The built-in `spin` job: busy forever in user mode, until stopped.
#![no_std]
#![no_main]

rt::main!(main);

fn main() -> i32 {
    loop {
        core::hint::spin_loop();
    }
}
