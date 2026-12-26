//! Memory for a Windows program's HeapAlloc and VirtualAlloc, kept from the
//! outside: the lists of free and used blocks live with the kernel, and the
//! program only ever gets addresses. A program that writes over its own memory
//! can damage its data, but never the lists the kernel walks.

use alloc::collections::BTreeMap;

pub struct Blocks {
    /// start -> length
    free: BTreeMap<usize, usize>,
    used: BTreeMap<usize, usize>,
}

impl Blocks {
    pub fn new(start: usize, len: usize) -> Self {
        let mut free = BTreeMap::new();
        if len > 0 {
            free.insert(start, len);
        }
        Blocks { free, used: BTreeMap::new() }
    }

    /// The first free place for `size` bytes at a multiple of `align`.
    pub fn alloc(&mut self, size: usize, align: usize) -> Option<usize> {
        let size = size.max(1).checked_next_multiple_of(16)?;
        let align = align.max(16);
        let (at, len, start) = self.free.iter().find_map(|(&at, &len)| {
            let start = at.checked_next_multiple_of(align)?;
            (start.checked_add(size)? <= at + len).then_some((at, len, start))
        })?;
        self.free.remove(&at);
        if start > at {
            self.free.insert(at, start - at);
        }
        if start + size < at + len {
            self.free.insert(start + size, at + len - start - size);
        }
        self.used.insert(start, size);
        Some(start)
    }

    /// The size of a block from `alloc`.
    pub fn size(&self, at: usize) -> Option<usize> {
        self.used.get(&at).copied()
    }

    /// Give a block back, joining it with free neighbours. False if `at` is not a block.
    pub fn free(&mut self, at: usize) -> bool {
        let Some(size) = self.used.remove(&at) else { return false };
        let (mut start, mut end) = (at, at + size);
        if let Some(next) = self.free.remove(&end) {
            end += next;
        }
        if let Some((&before, &len)) = self.free.range(..at).next_back() {
            if before + len == at {
                self.free.remove(&before);
                start = before;
            }
        }
        self.free.insert(start, end - start);
        true
    }

    /// Entries in the lists.
    pub fn count(&self) -> usize {
        self.free.len() + self.used.len()
    }

    /// Bytes not given out.
    pub fn available(&self) -> usize {
        self.free.values().sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_are_aligned_reused_and_joined() {
        let mut b = Blocks::new(0x1000, 0x10000);
        let a = b.alloc(10, 16).unwrap();
        let page = b.alloc(100, 4096).unwrap();
        assert_eq!((a, page % 4096), (0x1000, 0));
        assert_eq!(b.size(a), Some(16));
        let c = b.alloc(32, 16).unwrap();
        assert!(c != a && c != page);
        assert!(b.free(a) && !b.free(a), "a block is given back once");
        assert!(!b.free(0x1234), "an address that is not a block is refused");
        assert!(b.free(page) && b.free(c));
        assert_eq!(b.available(), 0x10000, "neighbours are joined again");
        assert_eq!(b.alloc(0x10000, 16), Some(0x1000), "all of it in one piece");
        assert_eq!(b.alloc(16, 16), None);
    }

    #[test]
    fn sizes_that_overflow_fail() {
        let mut b = Blocks::new(usize::MAX - 0x2000, 0x1000);
        assert_eq!(b.alloc(usize::MAX, 16), None);
        assert_eq!(b.alloc(0x100, usize::MAX / 2 + 1), None);
    }
}
