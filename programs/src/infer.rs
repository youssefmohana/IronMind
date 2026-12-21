//! The built-in `infer` job: loads the network `train` saved and tests it on
//! points it has not seen.
#![no_std]
#![no_main]

extern crate alloc;
#[path = "circle.rs"]
mod circle;

use ai::nn::{test_circle, Mlp};
use ui::{Training, SAMPLES};

const MODEL: &str = "/models/circle.rnn";

rt::main!(main);

fn main() -> i32 {
    // As the kernel does at boot: AVX2 once the CPU and kernel allow it, SSE otherwise.
    ai::simd::detect();
    ai::parallel::set_runner(rt::parallel::run);
    let mut bytes = alloc::vec![0; 1 << 20];
    let Ok(len) = rt::read(MODEL, &mut bytes) else { rt::finish(&alloc::format!("could not load {MODEL}")) };
    let Some(mut net) = Mlp::from_bytes(&bytes[..len], SAMPLES) else { rt::finish(&alloc::format!("{MODEL} is not a network")) };
    let mut view = Training::EMPTY;
    let mut result = (0.0, 0);
    let fits = test_circle(&mut net, |p| {
        circle::show(&mut view, &p);
        result = (p.loss, p.correct);
    });
    if !fits {
        rt::finish(&alloc::format!("{MODEL} expects different inputs"));
    }
    rt::finish(&alloc::format!("loaded network: loss {:.3}, {}/{SAMPLES} new points correct", result.0, result.1))
}
