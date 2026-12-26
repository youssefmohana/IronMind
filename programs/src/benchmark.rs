//! The built-in `bench` job: the AI and security benchmark, the same code as on
//! Linux (the `bench` crate), on all cores. `bench n` sets the matrix side.
#![no_std]
#![no_main]

extern crate alloc;

rt::main!(main);

fn main() -> i32 {
    // As the kernel does at boot: AVX2 once the CPU and kernel allow it, SSE otherwise.
    ai::simd::detect();
    ai::parallel::set_runner(rt::parallel::run);
    let n = rt::args().split_whitespace().nth(1).and_then(|w| w.parse().ok()).unwrap_or(256);
    // Leave room for the program's own lists and the allocator's bookkeeping.
    let memory = rt::heap_size().saturating_sub(4 << 20);
    let scores = bench::run(n, memory, &rt::micros, |s| {
        rt::println!("{s}");
        let text = alloc::format!("{}\t{}", s.name, s.unit);
        let security = (s.area == bench::Area::Security) as u64;
        // SAFETY: the call reads `text`.
        unsafe { rt::syscall(rt::call::SCORE, text.as_ptr() as u64, text.len() as u64, s.milli, security) };
    });
    let f = scores[0].milli;
    rt::finish(&alloc::format!("{} tests, see the log; {n}x{n} f32 matrix product: {}.{:02} GFLOPS", scores.len(), f / 1000, f % 1000 / 10))
}
