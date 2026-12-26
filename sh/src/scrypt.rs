//! scrypt (RFC 7914): turns a password into a key and needs much memory for it, so that
//! guessing on graphics cards costs memory for every guess, too.

use crate::Sha256;
use alloc::vec::Vec;

/// Blocks of 128 bytes that are mixed at once, and words in them.
const R: usize = 8;
const WORDS: usize = 32 * R;

/// HMAC-SHA256 of `parts` one after another.
pub fn hmac(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut whole = [0; 64];
    if key.len() > 64 {
        let mut sum = Sha256::new();
        sum.add(key);
        whole[..32].copy_from_slice(&sum.digest());
    } else {
        whole[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.add(&whole.map(|b| b ^ 0x36));
    parts.iter().for_each(|p| inner.add(p));
    let mut outer = Sha256::new();
    outer.add(&whole.map(|b| b ^ 0x5C));
    outer.add(&inner.digest());
    outer.digest()
}

/// PBKDF2 with one round, which is all that scrypt takes from it.
fn spread(password: &[u8], salt: &[u8], out: &mut [u8]) {
    for (i, part) in out.chunks_mut(32).enumerate() {
        part.copy_from_slice(&hmac(password, &[salt, &(i as u32 + 1).to_be_bytes()])[..part.len()]);
    }
}

fn salsa(x: &mut [u32; 16]) {
    let old = *x;
    for _ in 0..4 {
        for [a, b, c, d] in [
            [0, 4, 8, 12], [5, 9, 13, 1], [10, 14, 2, 6], [15, 3, 7, 11], // columns
            [0, 1, 2, 3], [5, 6, 7, 4], [10, 11, 8, 9], [15, 12, 13, 14], // rows
        ] {
            x[b] ^= x[a].wrapping_add(x[d]).rotate_left(7);
            x[c] ^= x[b].wrapping_add(x[a]).rotate_left(9);
            x[d] ^= x[c].wrapping_add(x[b]).rotate_left(13);
            x[a] ^= x[d].wrapping_add(x[c]).rotate_left(18);
        }
    }
    x.iter_mut().zip(old).for_each(|(x, o)| *x = x.wrapping_add(o));
}

/// Mix `x`, with the even blocks of the result first.
fn mix(x: &mut [u32; WORDS]) {
    let mut last = [0u32; 16];
    last.copy_from_slice(&x[WORDS - 16..]);
    let mut out = [0u32; WORDS];
    for i in 0..2 * R {
        last.iter_mut().zip(&x[16 * i..]).for_each(|(l, x)| *l ^= x);
        salsa(&mut last);
        let at = 16 * (i / 2 + i % 2 * R);
        out[at..at + 16].copy_from_slice(&last);
    }
    *x = out;
}

/// The 32-byte key of a password, using 2^`log` KB of memory. None if there is not
/// that much, or if `log` makes no sense.
pub fn scrypt(password: &[u8], salt: &[u8], log: u8) -> Option<[u8; 32]> {
    let n = 1usize << Some(log).filter(|l| (1..=20).contains(l))?;
    let mut bytes = [0u8; 4 * WORDS];
    spread(password, salt, &mut bytes);
    let mut x = [0u32; WORDS];
    x.iter_mut().zip(bytes.chunks_exact(4)).for_each(|(x, b)| *x = u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let mut seen: Vec<[u32; WORDS]> = Vec::new();
    seen.try_reserve_exact(n).ok()?;
    for _ in 0..n {
        seen.push(x);
        mix(&mut x);
    }
    for _ in 0..n {
        let at = x[WORDS - 16] as usize % n;
        x.iter_mut().zip(&seen[at]).for_each(|(x, s)| *x ^= s);
        mix(&mut x);
    }
    bytes.chunks_exact_mut(4).zip(x).for_each(|(b, x)| b.copy_from_slice(&x.to_le_bytes()));
    let mut key = [0; 32];
    spread(password, &bytes, &mut key);
    Some(key)
}
