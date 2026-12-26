//! Cryptography that packages and the team need: X25519 to agree on a key,
//! ChaCha20-Poly1305 to encrypt, and Ed25519 to check who signed something.
//!
//! What handles a secret takes the same path and the same memory whatever the secret
//! is: no branch, table index or early end depends on one (`bench/examples/timing.rs`
//! measures that). Checking a signature handles no secret and takes shortcuts.
//! shortcut: written here, tested with the vectors of the RFCs and against OpenSSL,
//! and not audited by anyone; use an audited library once one builds without `std`.
#![cfg_attr(not(test), no_std)]
extern crate alloc;

mod aead;
mod chacha;
mod curve;
mod field;
mod sha512;

pub use aead::{open, seal, TAG};
pub use chacha::chacha20;
pub use curve::{agree, public, verify};
pub use sha512::sha512;

/// Compare in a time that does not tell where the difference is.
pub fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && core::hint::black_box(a.iter().zip(b).fold(0, |d, (x, y)| d | (x ^ y))) == 0
}

#[cfg(test)]
mod tests;
