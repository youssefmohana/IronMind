//! One benchmark for AI and security work. The same code runs in IronMind (`run
//! bench`) and on a host such as Linux (`cargo run --release -p bench --example
//! host`), so differences in the numbers come from the systems, not the programs.
//! Every test uses all cores through `ai::parallel`.

#![cfg_attr(not(test), no_std)]
extern crate alloc;

mod chacha;

pub use chacha::chacha20;

use ai::parallel::for_pieces;
use ai::tensor::{Matrix, Rng};
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;
use core::hint::black_box;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Area {
    Ai,
    Security,
}

#[derive(Clone, Copy, Debug)]
pub struct Score {
    pub area: Area,
    pub name: &'static str,
    pub unit: &'static str,
    /// Thousandths of `unit`, in whole numbers: IronMind has no hardware floats
    /// outside its assembly.
    pub milli: u64,
}

impl fmt::Display for Score {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let area = if self.area == Area::Ai { "AI" } else { "security" };
        write!(f, "{area:8} {:30} {:>6}.{:02} {}", self.name, self.milli / 1000, self.milli % 1000 / 10, self.unit)
    }
}

/// Each test repeats its work for at least this long.
const LEAST_US: u64 = 300_000;
/// The security tests work on this many bytes, split into independent streams.
const STREAM: usize = 64 << 10;
/// Tests in the order they run.
pub const COUNT: usize = 6;

/// Runs every test and tells `each` about it as soon as it is done.
/// `size` is the side of the f32 matrices, `memory` the bytes the test may use,
/// at least 4 MB; more gives fairer memory tests, as data leaves the caches.
/// `now` is a clock in microseconds.
pub fn run(size: usize, memory: usize, now: &dyn Fn() -> u64, mut each: impl FnMut(&Score)) -> Vec<Score> {
    let mut scores = Vec::with_capacity(COUNT);
    let mut add = |area, name, unit, milli| {
        let score = Score { area, name, unit, milli };
        each(&score);
        scores.push(score);
    };
    let memory = memory.max(4 << 20);
    // Buffers that fit in the cache measure the cache, so the names say so.
    // shortcut: 32 MB is more than a laptop or desktop cache, not a large server's; measure the cache size there.
    let cached = memory / 2 < 32 << 20;

    // Training and dense layers: f32 multiply-adds, in the AVX2 assembly.
    let n = size.clamp(16, 1024);
    let mut rng = Rng(7);
    let (a, b, mut c) = (Matrix::random(n, n, 1.0, &mut rng), Matrix::random(n, n, 1.0, &mut rng), Matrix::zeros(n, n));
    let (runs, us) = repeat(now, || c.set_product(&a, &b));
    add(Area::Ai, "f32 matrix product", "GFLOPS", rate(2 * (n as u64).pow(3), runs, us, 1_000));
    drop((a, b, c));

    // Language models: 8-bit weights streamed past one token, as each token does.
    let cols = 4096;
    let rows = (memory / 2 / (cols + cols / llm::BLOCK * 4)).max(64);
    let mut weights = vec![0i8; rows * cols];
    weights.iter_mut().enumerate().for_each(|(i, w)| *w = ((i * 7919 % 255) as i8).wrapping_sub(126));
    let m = llm::Matrix { rows, cols, data: weights, scales: vec![0.001; rows * cols / llm::BLOCK], packed: None, six: None };
    let mut x = llm::Quantized::new(cols);
    x.set(&Matrix::random(1, cols, 1.0, &mut rng).data);
    let mut out = vec![0.0; rows];
    let (runs, us) = repeat(now, || m.apply_many(core::slice::from_ref(&x), &mut out));
    add(Area::Ai, if cached { "LLM int8 weights, from cache" } else { "LLM int8 weights streamed" }, "GB/s", rate((rows * cols) as u64, runs, us, 1_000));
    drop((m, out));

    // Feeding data to a model: plain reads, on every core.
    let mut words = vec![1u64; memory / 2 / 8];
    let (runs, us) = repeat(now, || {
        for_pieces(&mut words, 1 << 15, |_, piece| {
            black_box(piece.iter().fold(0u64, |s, &w| s.wrapping_add(w)));
        })
    });
    add(Area::Ai, if cached { "cache read" } else { "memory read" }, "GB/s", rate(words.len() as u64 * 8, runs, us, 1_000));
    drop(words);

    // Security: integrity, hashing and encryption of many independent streams,
    // such as files or connections.
    let mut data = vec![0u8; (4 << 20).min(memory / 2)];
    data.iter_mut().enumerate().for_each(|(i, b)| *b = (i * 131 % 251) as u8);
    let bytes = data.len() as u64;
    let (runs, us) = repeat(now, || {
        // `for_pieces` work must not allocate, so the hashes are made and finished
        // on this core; whole 64-byte blocks of every stream are hashed on all.
        let mut streams: Vec<_> = data.chunks(STREAM).map(|piece| (piece, sh::Sha256::new())).collect();
        for_pieces(&mut streams, 1, |_, s| s.iter_mut().for_each(|(piece, sum)| sum.add(piece)));
        streams.into_iter().for_each(|(_, sum)| drop(black_box(sum.finish())));
    });
    add(Area::Security, "SHA-256 hashing", "MB/s", rate(bytes, runs, us, 1));
    let (runs, us) = repeat(now, || {
        for_pieces(&mut data, STREAM, |at, piece| {
            let nonce = (at as u64).to_le_bytes();
            chacha20(&[7; 32], &[nonce[0], nonce[1], nonce[2], nonce[3], nonce[4], nonce[5], 0, 0, 0, 0, 0, 0], 0, piece)
        })
    });
    add(Area::Security, "ChaCha20 encryption", "MB/s", rate(bytes, runs, us, 1));
    let (runs, us) = repeat(now, || {
        for_pieces(&mut data, STREAM, |_, piece| {
            let mut crc = fs::Crc::START;
            crc.add(piece);
            black_box(crc);
        })
    });
    add(Area::Security, "CRC-32 integrity", "GB/s", rate(bytes, runs, us, 1_000));
    scores
}

/// Runs `f` at least once and for at least `LEAST_US`: (runs, microseconds).
fn repeat(now: &dyn Fn() -> u64, mut f: impl FnMut()) -> (u64, u64) {
    let (start, mut runs) = (now(), 0);
    loop {
        f();
        runs += 1;
        let us = now().saturating_sub(start);
        if us >= LEAST_US {
            return (runs, us);
        }
    }
}

/// Thousandths of the reported unit, for `units` done per run, where the unit is
/// `per` million units a second: bytes with `per` 1 give MB/s, 1000 GB/s.
fn rate(units: u64, runs: u64, us: u64, per: u64) -> u64 {
    (units as u128 * runs as u128 * 1000 / (us.max(1) as u128 * per as u128)) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_are_in_thousandths() {
        // 2 GiB in 1 s is 2.147 GB/s.
        assert_eq!(rate(1 << 30, 2, 1_000_000, 1_000), 2_147);
        // 5 MB in half a second is 10 MB/s.
        assert_eq!(rate(5_000_000, 1, 500_000, 1), 10_000);
    }

    #[test]
    fn every_test_reports_once() {
        ai::simd::detect();
        let start = std::time::Instant::now();
        let mut seen = 0;
        let scores = run(32, 4 << 20, &|| start.elapsed().as_micros() as u64, |_| seen += 1);
        assert_eq!((scores.len(), seen), (COUNT, COUNT));
        assert!(scores.iter().all(|s| s.milli > 0), "{scores:?}");
        assert!(scores[3].to_string().contains("SHA-256 hashing"), "{}", scores[3]);
        assert_eq!(scores[2].name, "cache read", "4 MB fits in the cache");
    }
}
