//! Does the time of the cryptography tell anything about secrets? Two kinds of input,
//! in random order, and Welch's t-test on their times, as dudect does it (Reparaz,
//! Balasch, Verbauwhede 2017). |t| above 4.5 means the kinds can be told apart.
//!   timing [measurements in thousands, default 400]
//! The last line is a comparison that does leak: if the test does not see that one,
//! its other answers mean nothing.
//! shortcut: x86-64 only, and only these pairs of inputs; no result proves the absence
//! of a leak, it only fails to find one.

use std::arch::x86_64::{__rdtscp, _mm_lfence};
use std::hint::black_box;

fn cycles(f: &mut dyn FnMut()) -> u64 {
    let mut core = 0;
    unsafe {
        let start = __rdtscp(&mut core);
        _mm_lfence();
        f();
        let end = __rdtscp(&mut core);
        _mm_lfence();
        end - start
    }
}

/// Welch's t for the two kinds, with the slowest times (interrupts) left out.
fn t_value(times: &[(bool, u64)]) -> f64 {
    let mut all: Vec<u64> = times.iter().map(|t| t.1).collect();
    all.sort_unstable();
    let mut worst: f64 = 0.0;
    for keep in [0.5, 0.75, 0.9, 0.95, 0.99] {
        let limit = all[(all.len() as f64 * keep) as usize];
        let stats = |kind: bool| {
            let v: Vec<f64> = times.iter().filter(|t| t.0 == kind && t.1 <= limit).map(|t| t.1 as f64).collect();
            if v.len() < 2 {
                return (0.0, f64::INFINITY); // all of the others: that is a difference
            }
            let mean = v.iter().sum::<f64>() / v.len() as f64;
            (mean, v.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (v.len() - 1) as f64 / v.len() as f64)
        };
        let ((a, va), (b, vb)) = (stats(false), stats(true));
        let t = if (va + vb).is_infinite() { f64::INFINITY } else { (a - b) / (va + vb).sqrt().max(1e-9) };
        if t.abs() > worst.abs() {
            worst = t;
        }
    }
    worst
}

/// Both kinds of input must be made by the same steps: a branch here would leave the
/// processor in a different state, and the test would find that instead.
fn mask(kind: bool) -> u8 {
    black_box((kind as u8).wrapping_neg())
}

fn main() {
    let count = std::env::args().nth(1).and_then(|a| a.parse::<usize>().ok()).unwrap_or(400) * 1000;
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    let mut random = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    let mut leaks = 0;
    let mut check = |name: &str, should_leak: bool, one: &mut dyn FnMut(bool, u64) -> u64| {
        let times: Vec<(bool, u64)> = (0..count).map(|_| { let r = random(); (r >> 40 & 1 == 1, r) }).map(|(kind, r)| (kind, one(kind, r))).skip(count / 20).collect();
        let t = t_value(&times);
        let seen = t.abs() > 4.5;
        leaks += (seen != should_leak) as i32;
        println!("{} {name}: t = {t:.1}, {}", if seen == should_leak { "ok  " } else { "FAIL" }, if seen { "the times differ" } else { "no difference found" });
    };

    let key = team::Key::new("a key that nobody knows").unwrap();
    let (called, caller) = ([1; 32], [2; 32]);
    let (called_public, caller_public) = (seal::public(&called), seal::public(&caller));
    let mut sealed = Vec::new();
    team::Wire::new(&key, &caller, &called_public, true).unwrap().seal(team::Kind::Run, &[7; 100], &mut sealed);
    let mut from = Vec::with_capacity(sealed.len());
    let tag = sealed.len() - 16;
    check("team message, wrong signature: first byte or last byte", false, &mut |kind, _| {
        from.clear();
        from.extend_from_slice(&sealed);
        // Both kinds touch both places, so that the cache is the same.
        from[tag] ^= !kind as u8;
        from[tag + 15] ^= kind as u8;
        let mut wire = team::Wire::new(&key, &called, &caller_public, false).unwrap();
        cycles(&mut || drop(black_box(wire.open(&mut from))))
    });
    check("X25519, secret of zeros or random secret", false, &mut |kind, r| {
        let mut secret = [0u8; 32];
        for (i, b) in secret.iter_mut().enumerate() {
            *b = (r.rotate_left(i as u32 * 3) as u8 ^ i as u8) & mask(kind);
        }
        cycles(&mut || { black_box(seal::agree(black_box(&secret), &called_public)); })
    });
    check("ChaCha20-Poly1305, message of zeros or random message", false, &mut |kind, r| {
        let mut text = Vec::with_capacity(600);
        text.extend((0..512).map(|i| (r.rotate_left(i as u32 * 5) as u8 ^ i as u8) & mask(kind)));
        cycles(&mut || seal::seal(&[9; 32], &[3; 12], b"", black_box(&mut text), 0))
    });
    let mut data = [0u8; 512];
    check("ChaCha20, key of zeros or random key", false, &mut |kind, r| {
        let mut secret = [0u8; 32];
        for (i, b) in secret.iter_mut().enumerate() {
            *b = (r.rotate_left(i as u32 * 3) as u8 ^ i as u8) & mask(kind);
        }
        cycles(&mut || bench::chacha20(black_box(&secret), &[3; 12], 0, black_box(&mut data)))
    });
    check("SHA-256, message of zeros or random message", false, &mut |kind, r| {
        let mut m = [0u8; 256];
        for (i, b) in m.iter_mut().enumerate() {
            *b = (r.rotate_left(i as u32 * 5) as u8 ^ i as u8) & mask(kind);
        }
        cycles(&mut || {
            let mut s = sh::Sha256::new();
            s.add(black_box(&m));
            black_box(s.digest());
        })
    });
    let right = [5u8; 512];
    check("control: a comparison that stops at the first difference", true, &mut |kind, _| {
        let mut wrong = right;
        wrong[0] ^= !kind as u8;
        wrong[511] ^= kind as u8;
        cycles(&mut || {
            black_box(black_box(&wrong).iter().zip(black_box(&right)).all(|(a, b)| a == b));
        })
    });
    std::process::exit(leaks);
}
