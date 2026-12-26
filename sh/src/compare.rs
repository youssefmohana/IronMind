//! Which lines of two texts differ. `diff`, `review` and the Review window use it.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::ops::Range;

/// Lines `old` of the first text became lines `new` of the second. One of them may be empty.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub old: Range<usize>,
    pub new: Range<usize>,
}

/// The parts that differ, in order. `most` limits the memory: two bytes for each
/// pair of lines between the first and the last difference.
pub fn compare(x: &[&[u8]], y: &[&[u8]], most: usize, mut check: impl FnMut() -> Result<(), String>) -> Result<Vec<Part>, String> {
    // Only the middle needs a comparison.
    let start = x.iter().zip(y).take_while(|(a, b)| a == b).count();
    let end = x[start..].iter().rev().zip(y[start..].iter().rev()).take_while(|(a, b)| a == b).count();
    let (p, q) = (&x[start..x.len() - end], &y[start..y.len() - end]);
    if p.len() * q.len() > most {
        return Err("the files are too different to compare".into());
    }
    // Longest common part of p[i..] and q[j..], in lines.
    let wide = q.len() + 1;
    let mut table = vec![0u16; (p.len() + 1) * wide];
    for i in (0..p.len()).rev() {
        for j in (0..q.len()).rev() {
            table[i * wide + j] = if p[i] == q[j] {
                table[(i + 1) * wide + j + 1].saturating_add(1)
            } else {
                table[(i + 1) * wide + j].max(table[i * wide + j + 1])
            };
        }
        if i % 64 == 0 {
            check()?;
        }
    }
    let mut parts = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < p.len() || j < q.len() {
        if i < p.len() && j < q.len() && p[i] == q[j] {
            (i, j) = (i + 1, j + 1);
            continue;
        }
        let from = (i, j);
        while (i < p.len() || j < q.len()) && !(i < p.len() && j < q.len() && p[i] == q[j]) {
            if j == q.len() || i < p.len() && table[(i + 1) * wide + j] >= table[i * wide + j + 1] { i += 1 } else { j += 1 }
        }
        parts.push(Part { old: start + from.0..start + i, new: start + from.1..start + j });
    }
    Ok(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_turn_the_first_text_into_the_second() {
        let mut seed = 5u64;
        let mut next = |n: u64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        for _ in 0..500 {
            let mut text = |n: u64| (0..next(n)).map(|_| [&b"a"[..], b"b", b"c"][next(3) as usize]).collect::<Vec<_>>();
            let (x, y) = (text(12), text(12));
            let parts = compare(&x, &y, 1 << 20, || Ok(())).unwrap();
            let (mut out, mut at) = (Vec::new(), 0);
            for p in &parts {
                assert!(!p.old.is_empty() || !p.new.is_empty());
                out.extend_from_slice(&x[at..p.old.start]);
                assert_eq!(out.len(), p.new.start);
                out.extend_from_slice(&y[p.new.clone()]);
                at = p.old.end;
            }
            out.extend_from_slice(&x[at..]);
            assert_eq!(out, y);
        }
        assert!(compare(&[b"a", b"b"], &[b"c", b"d"], 3, || Ok(())).is_err());
    }
}
