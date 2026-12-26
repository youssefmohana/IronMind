//! What comes from outside in one piece: compressed data, archives, signed packages,
//! and the files Git keeps. All of it is untrusted input, so everything here is safe
//! Rust, has a limit on what it unpacks, and never recurses.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]
extern crate alloc;

pub mod deflate;
pub mod git;
pub mod package;
mod sha1;
pub mod tar;

pub use sha1::Sha1;

#[cfg(test)]
mod tests;
