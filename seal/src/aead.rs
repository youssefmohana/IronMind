//! ChaCha20-Poly1305 (RFC 8439): encrypts, and shows when something was changed.

use crate::chacha20;
use alloc::vec::Vec;

pub const TAG: usize = 16;

/// Poly1305 in limbs of 44, 44 and 42 bits.
struct Poly {
    r: [u64; 3],
    pad: [u64; 2],
    h: [u64; 3],
}

const M44: u64 = (1 << 44) - 1;
const M42: u64 = (1 << 42) - 1;

fn two(b: &[u8]) -> [u64; 2] {
    core::array::from_fn(|i| (0..8).rev().fold(0, |n, k| n << 8 | b[8 * i + k] as u64))
}

impl Poly {
    fn new(key: &[u8]) -> Self {
        let [a, b] = two(key);
        Poly { r: [a & 0xffc_0fff_ffff, (a >> 44 | b << 20) & 0xfff_ffc0_ffff, b >> 24 & 0x00f_ffff_fc0f], pad: two(&key[16..]), h: [0; 3] }
    }

    /// Whole blocks, the last one filled up with zeros.
    fn add(&mut self, data: &[u8]) {
        let [r0, r1, r2] = self.r;
        let (s1, s2) = (r1 * 20, r2 * 20);
        let m = |x: u64, y: u64| x as u128 * y as u128;
        for part in data.chunks(16) {
            let mut full = [0; 16];
            full[..part.len()].copy_from_slice(part);
            let [a, b] = two(&full);
            let h = [self.h[0] + (a & M44), self.h[1] + ((a >> 44 | b << 20) & M44), self.h[2] + (b >> 24 | 1 << 40)];
            let d0 = m(h[0], r0) + m(h[1], s2) + m(h[2], s1);
            let d1 = m(h[0], r1) + m(h[1], r0) + m(h[2], s2) + (d0 >> 44);
            let d2 = m(h[0], r2) + m(h[1], r1) + m(h[2], r0) + (d1 >> 44);
            let h0 = (d0 as u64 & M44) + (d2 >> 42) as u64 * 5;
            self.h = [h0 & M44, (d1 as u64 & M44) + (h0 >> 44), d2 as u64 & M42];
        }
    }

    fn finish(self) -> [u8; TAG] {
        let [mut h0, mut h1, mut h2] = self.h;
        for _ in 0..2 {
            h2 += h1 >> 44;
            h1 &= M44;
            h0 += (h2 >> 42) * 5;
            h2 &= M42;
            h1 += h0 >> 44;
            h0 &= M44;
        }
        h2 += h1 >> 44;
        h1 &= M44;
        // Less 2^130 - 5, if it is not below that.
        let g0 = h0 + 5;
        let g1 = h1 + (g0 >> 44);
        let g2 = (h2 + (g1 >> 44)).wrapping_sub(1 << 42);
        let keep = core::hint::black_box((g2 >> 63).wrapping_neg());
        let pick = |h: u64, g: u64| h & keep | g & !keep;
        let (h0, h1, h2) = (pick(h0, g0 & M44), pick(h1, g1 & M44), pick(h2, g2 & M42));
        let [a, b] = self.pad;
        let h0 = h0 + (a & M44);
        let h1 = h1 + ((a >> 44 | b << 20) & M44) + (h0 >> 44);
        let h2 = h2 + (b >> 24) + (h1 >> 44);
        let mut out = [0; TAG];
        out[..8].copy_from_slice(&(h0 & M44 | h1 << 44).to_le_bytes());
        out[8..].copy_from_slice(&((h1 & M44) >> 20 | h2 << 24).to_le_bytes());
        out
    }
}

fn tag(key: &[u8; 32], nonce: &[u8; 12], with: &[u8], sealed: &[u8]) -> [u8; TAG] {
    let mut once = [0; 64];
    chacha20(key, nonce, 0, &mut once);
    let mut poly = Poly::new(&once[..32]);
    poly.add(with);
    poly.add(sealed);
    let mut lengths = [0; 16];
    lengths[..8].copy_from_slice(&(with.len() as u64).to_le_bytes());
    lengths[8..].copy_from_slice(&(sealed.len() as u64).to_le_bytes());
    poly.add(&lengths);
    poly.finish()
}

/// Encrypt `data[from..]` where it is and add a tag, which covers `with` too. The same
/// nonce must never be used twice with one key.
pub fn seal(key: &[u8; 32], nonce: &[u8; 12], with: &[u8], data: &mut Vec<u8>, from: usize) {
    chacha20(key, nonce, 1, &mut data[from..]);
    let tag = tag(key, nonce, with, &data[from..]);
    data.extend_from_slice(&tag);
}

/// Decrypt what `seal` made, tag included. None if anything was changed.
pub fn open(key: &[u8; 32], nonce: &[u8; 12], with: &[u8], sealed: &[u8]) -> Option<Vec<u8>> {
    let (text, theirs) = sealed.split_last_chunk::<TAG>()?;
    if !crate::same(&tag(key, nonce, with, text), theirs) {
        return None;
    }
    let mut out = text.to_vec();
    chacha20(key, nonce, 1, &mut out);
    Some(out)
}
