//! The RustOS benchmark on this system, for comparing the two.
//!   suite [matrix size] [memory MB]     THREADS=n uses n cores (default: all)

use std::time::Instant;

fn main() {
    let args: Vec<usize> = std::env::args().skip(1).filter_map(|a| a.parse().ok()).collect();
    let (size, memory) = (args.first().copied().unwrap_or(256), args.get(1).copied().unwrap_or(256) << 20);
    ai::simd::detect();
    let threads = std::env::var("THREADS").ok().and_then(|t| t.parse().ok());
    let threads = threads.unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get()));
    ai::pool::start(threads - 1);
    println!("RustOS benchmark on this host, {threads} cores");
    let start = Instant::now();
    bench::run(size, memory, &|| start.elapsed().as_micros() as u64, |s| println!("{s}"));
}
