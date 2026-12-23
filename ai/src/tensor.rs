//! Row-major f32 matrices.

use crate::parallel::for_pieces;
use crate::simd::{avx2, axpy, rustos_panel_avx2, Tile, TILE};
use alloc::{vec, vec::Vec};

/// Fewer multiply-adds than this are not worth laying `b` out for tiles.
const LEAST_TILED: usize = 1 << 12;
/// Rows that a core takes at a time: two tiles.
const SHARE: usize = 2 * TILE.0;
/// So many k at a time, so that a panel of `b` stays in the first cache: 16 KB.
const DEEP: usize = 256;

/// Small deterministic generator (xorshift64).
pub struct Rng(pub u64);

impl Rng {
    /// Uniform in [-1, 1).
    pub fn uniform(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u32 << 23) as f32 - 1.0
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Matrix {
    pub rows: usize,
    pub cols: usize,
    pub data: Vec<f32>,
}

impl Matrix {
    pub fn zeros(rows: usize, cols: usize) -> Self {
        Matrix { rows, cols, data: vec![0.0; rows * cols] }
    }
    pub fn random(rows: usize, cols: usize, scale: f32, rng: &mut Rng) -> Self {
        let data = (0..rows * cols).map(|_| rng.uniform() * scale).collect();
        Matrix { rows, cols, data }
    }
    pub fn row(&self, r: usize) -> &[f32] {
        &self.data[r * self.cols..][..self.cols]
    }
    pub fn row_mut(&mut self, r: usize) -> &mut [f32] {
        &mut self.data[r * self.cols..][..self.cols]
    }

    /// self = a * b
    pub fn set_product(&mut self, a: &Matrix, b: &Matrix) {
        assert!(a.cols == b.rows && self.rows == a.rows && self.cols == b.cols);
        let work = a.rows * a.cols * b.cols;
        if avx2() && work >= LEAST_TILED {
            return self.tiled_product(a, b);
        }
        // Small products are not worth sharing between cores.
        let row_cost = (a.cols * b.cols).max(1);
        let rows = if work < 1 << 17 { a.rows } else { ((1 << 15) / row_cost).max(1) };
        for_pieces(&mut self.data, rows * b.cols, |start, piece| {
            piece.fill(0.0);
            for (r, out) in piece.chunks_mut(b.cols).enumerate() {
                a.row(start / b.cols + r).iter().enumerate().for_each(|(k, &v)| axpy(out, v, b.row(k)));
            }
        });
    }

    /// The same in tiles of 6 rows by 16 columns, whose sums stay in registers.
    fn tiled_product(&mut self, a: &Matrix, b: &Matrix) {
        const WIDE: usize = TILE.1;
        let (depth, cols) = (b.rows, b.cols);
        // Small products are not worth sharing between cores.
        let alone = a.rows * depth * cols < 1 << 17;
        // Panels of 16 columns, so that a tile reads `b` in one line.
        let len = cols.div_ceil(WIDE) * WIDE * depth;
        let mut panels: Vec<f32> = Vec::with_capacity(len);
        for_pieces(&mut panels.spare_capacity_mut()[..len], if alone { usize::MAX } else { WIDE * depth }, |start, piece| {
            for (p, panel) in piece.chunks_mut(WIDE * depth).enumerate() {
                let from = (start / (WIDE * depth) + p) * WIDE;
                let wide = WIDE.min(cols - from);
                if wide == WIDE {
                    // SAFETY: `depth` rows of `b` have 16 values from `from` on, and the panel room for them.
                    unsafe { rustos_panel_avx2(b.data[from..].as_ptr(), cols * 4, depth, panel.as_mut_ptr().cast()) };
                    continue;
                }
                for (k, line) in panel.chunks_mut(WIDE).enumerate() {
                    line.iter_mut().enumerate().for_each(|(i, v)| {
                        v.write(if i < wide { b.data[k * cols + from + i] } else { 0.0 });
                    });
                }
            }
        });
        // SAFETY: all of it was written just now, the narrow panel's padding too.
        unsafe { panels.set_len(len) };
        let rows = if alone { a.rows } else { SHARE };
        // Rows `row` on of `a`, `high` of them (the last repeated to make six), from k on:
        // each has `deep` values there, and the panel 16 times that.
        let tile = |row: usize, high: usize, k: usize, deep: usize, panel: &[f32], to: *mut f32, apart: usize| Tile {
            a: core::array::from_fn(|i| a.row(row + i.min(high - 1))[k..][..deep].as_ptr()),
            out: core::array::from_fn(|i| to.wrapping_add(i * apart)),
            b: panel[k * WIDE..][..deep * WIDE].as_ptr(),
            depth: deep,
            more: (k > 0) as usize,
        };
        for_pieces(&mut self.data, rows * cols, |start, piece| {
            let first = start / cols;
            for k in (0..depth).step_by(DEEP) {
                let deep = DEEP.min(depth - k);
                for (p, panel) in panels.chunks(WIDE * depth).enumerate() {
                    let wide = WIDE.min(cols - p * WIDE);
                    for (t, out) in piece.chunks_mut(TILE.0 * cols).enumerate() {
                        let high = out.len() / cols;
                        if high == TILE.0 && wide == WIDE {
                            let to = out[p * WIDE..].as_mut_ptr();
                            // SAFETY: see `tile`; `out` has six rows of 16 there.
                            unsafe { tile(first + t * TILE.0, high, k, deep, panel, to, cols).run() };
                            continue;
                        }
                        // Tiles at the edges are worked out whole, here, and then cut.
                        let mut cut = [0.0f32; TILE.0 * WIDE];
                        for i in 0..if k > 0 { high } else { 0 } {
                            cut[i * WIDE..][..wide].copy_from_slice(&out[i * cols + p * WIDE..][..wide]);
                        }
                        // SAFETY: see `tile`; `cut` has six rows of 16.
                        unsafe { tile(first + t * TILE.0, high, k, deep, panel, cut.as_mut_ptr(), WIDE).run() };
                        for i in 0..high {
                            out[i * cols + p * WIDE..][..wide].copy_from_slice(&cut[i * WIDE..][..wide]);
                        }
                    }
                }
            }
        });
    }

    /// self = transpose(a) * b
    pub fn set_transposed_product(&mut self, a: &Matrix, b: &Matrix) {
        assert!(a.rows == b.rows && self.rows == a.cols && self.cols == b.cols);
        let mut turned = Matrix::zeros(a.cols, a.rows);
        for k in 0..a.rows {
            a.row(k).iter().enumerate().for_each(|(i, &v)| turned.data[i * a.rows + k] = v);
        }
        self.set_product(&turned, b);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(rows: usize, cols: usize, data: &[f32]) -> Matrix {
        Matrix { rows, cols, data: data.to_vec() }
    }

    #[test]
    fn product() {
        let a = m(2, 3, &[1., 2., 3., 4., 5., 6.]);
        let b = m(3, 2, &[7., 8., 9., 10., 11., 12.]);
        let mut c = Matrix::zeros(2, 2);
        c.set_product(&a, &b);
        assert_eq!(c.data, [58., 64., 139., 154.]);
    }

    #[test]
    fn tiles_give_the_same_bits_as_rows() {
        let mut rng = Rng(5);
        if !crate::simd::detect() {
            return;
        }
        for (rows, depth, cols) in [(6, 64, 16), (7, 33, 17), (1, 300, 40), (13, 259, 47), (64, 520, 5), (100, 100, 100)] {
            let (a, b) = (Matrix::random(rows, depth, 1.0, &mut rng), Matrix::random(depth, cols, 1.0, &mut rng));
            let mut want = Matrix::zeros(rows, cols);
            for r in 0..rows {
                for k in 0..depth {
                    let v = a.data[r * depth + k];
                    axpy(want.row_mut(r), v, b.row(k));
                }
            }
            let mut got = Matrix::zeros(rows, cols);
            got.tiled_product(&a, &b);
            assert!(got.data.iter().zip(&want.data).all(|(x, y)| x.to_bits() == y.to_bits()), "{rows} x {depth} x {cols}");
        }
    }

    #[test]
    fn transposed_product() {
        let at = m(3, 2, &[1., 4., 2., 5., 3., 6.]);
        let b = m(3, 2, &[7., 8., 9., 10., 11., 12.]);
        let mut c = Matrix::zeros(2, 2);
        c.set_transposed_product(&at, &b);
        assert_eq!(c.data, [58., 64., 139., 154.]);
    }
}
