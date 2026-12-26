#![cfg_attr(not(any(test, feature = "std")), no_std)]
extern crate alloc;

pub mod admit;
pub mod nn;
pub mod parallel;
#[cfg(feature = "std")]
pub mod pool;
pub mod simd;
pub mod tensor;
pub mod yielding;
