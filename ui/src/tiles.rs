//! Where windows go when they share the screen without covering each other: the first
//! one gets the larger part, the others a column beside it. No state, only arithmetic.

use crate::canvas::Rect;
use crate::Arrow;
use alloc::vec;
use alloc::vec::Vec;

pub const GAP: i32 = 8;

/// A place for each window. `least` has their least sizes, `split` is the part of the
/// first one in percent. What does not fit side by side lies on top of each other.
pub fn tiles(area: Rect, least: &[(i32, i32)], split: i32) -> Vec<Rect> {
    let [first, others @ ..] = least else { return Vec::new() };
    let n = others.len() as i32;
    let beside = others.iter().map(|l| l.0).max().unwrap_or(0);
    if n == 0 || first.0 + GAP + beside > area.w {
        return vec![area; least.len()];
    }
    let main = ((area.w - GAP) * split / 100).clamp(first.0, area.w - GAP - beside);
    let column = Rect { x: area.x + main + GAP, w: area.w - main - GAP, ..area };
    let each = (area.h - (n - 1) * GAP) / n;
    let fits = others.iter().all(|l| l.1 <= each);
    let place = |i: i32| {
        if !fits {
            return column;
        }
        let y = area.y + i * (each + GAP);
        // The last one takes what division left over.
        Rect { y, h: if i == n - 1 { area.bottom() - y } else { each }, ..column }
    };
    core::iter::once(Rect { w: main, ..area }).chain((0..n).map(place)).collect()
}

/// The window next to window `from` in a direction, by the middles of their places.
/// Up and Down also go through those that lie on top of each other.
pub fn neighbour(places: &[Rect], from: usize, to: Arrow) -> Option<usize> {
    let middle = |r: &Rect| (r.x + r.w / 2, r.y + r.h / 2);
    let (x, y) = middle(&places[from]);
    let there = |r: &Rect| {
        let (dx, dy) = (middle(r).0 - x, middle(r).1 - y);
        let (along, across) = match to {
            Arrow::Left => (-dx, dy),
            Arrow::Right => (dx, dy),
            Arrow::Up => (-dy, dx),
            _ => (dy, dx),
        };
        // Up and Down stay in the column.
        let sideways = matches!(to, Arrow::Left | Arrow::Right);
        (along > 0 && (sideways || across.abs() < along.max(r.w / 2))).then_some(along + 2 * across.abs())
    };
    let near = (0..places.len()).filter(|i| *i != from).filter_map(|i| Some((there(&places[i])?, i))).min();
    let on_top = || {
        let n = places.len();
        let step = if to == Arrow::Up { n - 1 } else { 1 };
        (1..n).map(|k| (from + k * step) % n).find(|&i| places[i] == places[from])
    };
    near.map(|(_, i)| i).or_else(|| if matches!(to, Arrow::Up | Arrow::Down) { on_top() } else { None })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_share_the_screen_without_covering_each_other() {
        for (w, h) in [(640, 400), (1280, 760), (1920, 1040)] {
            let area = Rect::new(8, 40, w, h);
            for n in 1..9 {
                for split in [10, 50, 60, 90] {
                    let least = vec![(320, 160); n];
                    let r = tiles(area, &least, split);
                    assert_eq!(r.len(), n);
                    for (i, a) in r.iter().enumerate() {
                        assert_eq!(a.intersect(area), *a, "inside the area");
                        assert!(a.w >= 320 && a.h >= 160, "{a:?}");
                        assert!(r[..i].iter().all(|b| a == b || a.intersect(*b).is_empty()), "{r:?}");
                    }
                    // Every pixel belongs to a window or a gap.
                    let mut places = r.clone();
                    places.dedup();
                    let used: i32 = places.iter().map(|r| r.w * r.h).sum();
                    let k = places.len() as i32 - 1;
                    let gaps = if k == 0 { 0 } else { GAP * area.h + (k - 1) * GAP * places[1].w };
                    assert_eq!(used + gaps, area.w * area.h, "{n} windows, {split}%");
                }
            }
        }
        assert!(tiles(Rect::new(0, 0, 9, 9), &[], 60).is_empty());
    }

    #[test]
    fn every_window_can_be_reached_with_arrows() {
        for (n, h) in [(2, 760), (4, 760), (7, 760), (4, 300)] {
            let r = tiles(Rect::new(0, 0, 1280, h), &vec![(320, 160); n], 60);
            let mut seen = vec![0];
            let mut i = 0;
            while i < seen.len() {
                for to in [Arrow::Left, Arrow::Right, Arrow::Up, Arrow::Down] {
                    if let Some(k) = neighbour(&r, seen[i], to).filter(|k| !seen.contains(k)) {
                        seen.push(k);
                    }
                }
                i += 1;
            }
            assert_eq!(seen.len(), n, "{r:?}");
            assert_eq!(neighbour(&r, 0, Arrow::Left), None);
        }
    }
}
