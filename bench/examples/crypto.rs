//! How fast IronMind's own cryptography is on one core, for `iron bench crypto`, which
//! puts it beside OpenSSL. One line for each: name, tab, value, tab, unit.

use std::{hint::black_box, time::Instant};

const BLOCK: usize = 16 << 10;
const TIME: f64 = 0.1;

/// Calls per second.
fn rate(mut f: impl FnMut()) -> f64 {
    let (start, mut n) = (Instant::now(), 0u64);
    while start.elapsed().as_secs_f64() < TIME {
        for _ in 0..8 {
            f();
        }
        n += 8;
    }
    n as f64 / start.elapsed().as_secs_f64()
}

fn hex<const N: usize>(s: &str) -> [u8; N] {
    std::array::from_fn(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
}

fn main() {
    ai::simd::detect();
    let megabytes = |name: &str, rate: f64| println!("{name}\t{}\tMB/s", rate * BLOCK as f64 / 1e6);
    let mut data = vec![7u8; BLOCK];
    megabytes("ChaCha20", rate(|| bench::chacha20(&[9; 32], &[3; 12], 0, black_box(&mut data))));
    let mut text = Vec::with_capacity(BLOCK + 16);
    megabytes("ChaCha20-Poly1305", rate(|| {
        text.clear();
        text.extend_from_slice(&data);
        seal::seal(&[9; 32], &[3; 12], b"", black_box(&mut text), 0);
    }));
    megabytes("SHA-256", rate(|| {
        let mut s = sh::Sha256::new();
        s.add(black_box(&data));
        black_box(s.digest());
    }));
    megabytes("SHA-512", rate(|| { black_box(seal::sha512(&[black_box(&data)])); }));
    let theirs = seal::public(&[2; 32]);
    println!("X25519, agree on a key\t{}\t/s", rate(|| { black_box(seal::agree(black_box(&[1; 32]), &theirs)); }));
    // RFC 8032, 7.1, test 1.
    let key = hex("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a");
    let signature = hex("e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b");
    assert!(seal::verify(&key, b"", &signature));
    println!("Ed25519, check a signature\t{}\t/s", rate(|| assert!(seal::verify(black_box(&key), b"", &signature))));
}
