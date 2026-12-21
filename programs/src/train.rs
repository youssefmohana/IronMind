//! The built-in `train` job: teaches a small network to tell points inside a
//! circle from those outside, on all cores, and saves it for `infer`.
#![no_std]
#![no_main]

extern crate alloc;
#[path = "circle.rs"]
mod circle;

use ai::nn::{train_circle, CIRCLE_SAMPLES};
use ui::{Training, SAMPLES};

const _: () = assert!(CIRCLE_SAMPLES == SAMPLES);
const STEPS: usize = 1000;
const MODEL: &str = "/models/circle.rnn";

rt::main!(main);

fn main() -> i32 {
    // As the kernel does at boot: AVX2 once the CPU and kernel allow it, SSE otherwise.
    ai::simd::detect();
    ai::parallel::set_runner(rt::parallel::run);
    let start = rt::micros();
    let mut view = Training { steps: STEPS as u32, ..Training::EMPTY };
    let mut result = (0.0, 0);
    let net = train_circle(STEPS, |p| {
        if p.step % 250 == 0 && p.step < STEPS {
            rt::println!("step {}: loss {:.3}, {}/{SAMPLES} correct", p.step, p.loss, p.correct);
        }
        circle::show(&mut view, &p);
        result = (p.loss, p.correct);
    });
    let ms = (rt::micros() - start) / 1000;
    match rt::save(MODEL, &net.to_bytes()) {
        Ok(()) => rt::println!("saved {MODEL}"),
        Err(()) => rt::println!("the network was not saved"),
    }
    rt::finish(&alloc::format!("loss {:.3}, {}/{SAMPLES} correct, {ms} ms", result.0, result.1))
}
