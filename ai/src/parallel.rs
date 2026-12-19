//! Sharing work between processor cores. The operating system supplies the
//! runner. Without one, everything runs on the calling core.

use core::sync::atomic::{AtomicPtr, Ordering};

/// Calls `work` once for every number below `parts`, in any order and possibly
/// at the same time, and `beside` once on the calling core while other cores
/// start on the parts. Returns when all calls have ended.
pub type Runner = fn(parts: usize, work: &(dyn Fn(usize) + Sync), beside: &mut dyn FnMut());

static RUNNER: AtomicPtr<()> = AtomicPtr::new(core::ptr::null_mut());

pub fn set_runner(r: Runner) {
    RUNNER.store(r as *mut (), Ordering::Release);
}

struct Shared<T>(*mut T);
// SAFETY: every part of the work uses its own range, see below.
unsafe impl<T: Send> Sync for Shared<T> {}
impl<T> Shared<T> {
    fn at(&self, i: usize) -> *mut T {
        self.0.wrapping_add(i)
    }
}

/// Split `out` into pieces of `size` (the last may be shorter) and call
/// `work(start, piece)` for each. `work` must not allocate, lock or panic,
/// because it may run on a core without an operating system.
pub fn for_pieces<T: Send>(out: &mut [T], size: usize, work: impl Fn(usize, &mut [T]) + Sync) {
    for_pieces_beside(out, size, work, || {});
}

/// The same, and `beside` runs on the calling core while the other cores start:
/// for reading the next input while this one is worked on.
pub fn for_pieces_beside<T: Send>(out: &mut [T], size: usize, work: impl Fn(usize, &mut [T]) + Sync, mut beside: impl FnMut()) {
    let (len, size) = (out.len(), size.max(1));
    let parts = len.div_ceil(size);
    let runner = RUNNER.load(Ordering::Acquire);
    if parts < 2 || runner.is_null() {
        beside();
        for (i, piece) in out.chunks_mut(size).enumerate() {
            work(i * size, piece);
        }
        return;
    }
    let base = Shared(out.as_mut_ptr());
    // SAFETY: only `set_runner` stores a value, and only a `Runner`.
    let runner: Runner = unsafe { core::mem::transmute(runner) };
    runner(parts, &|i| {
        let start = i * size;
        // SAFETY: the pieces do not overlap and lie within `out`, which is
        // borrowed until the runner returns.
        let piece = unsafe { core::slice::from_raw_parts_mut(base.at(start), size.min(len - start)) };
        work(start, piece);
    }, &mut beside);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_cover_everything_once() {
        fn threads(parts: usize, work: &(dyn Fn(usize) + Sync), beside: &mut dyn FnMut()) {
            std::thread::scope(|s| {
                (0..parts).for_each(|i| {
                    s.spawn(move || work(i));
                });
                beside();
            });
        }
        // Other tests get the same results either way.
        for runner in [None, Some(threads as Runner)] {
            if let Some(r) = runner {
                set_runner(r);
            }
            for len in [0, 1, 7, 64, 65] {
                let mut out = vec![0; len];
                let mut besides = 0;
                for_pieces_beside(&mut out, 8, |start, piece| {
                    assert!(piece.len() <= 8);
                    piece.iter_mut().enumerate().for_each(|(i, v)| *v += start + i + 1);
                }, || besides += 1);
                assert!(out.iter().enumerate().all(|(i, &v)| v == i + 1), "{out:?}");
                assert_eq!(besides, 1);
            }
        }
        RUNNER.store(core::ptr::null_mut(), Ordering::Release);
    }
}
