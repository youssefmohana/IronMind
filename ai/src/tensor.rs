//! Row-major f32 matrices.

use crate::parallel::for_pieces;
use crate::simd::axpy;
use alloc::{vec, vec::Vec};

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
        // Small products are not worth sharing between cores.
        let row_cost = a.cols * b.cols;
        let rows = if a.rows * row_cost < 1 << 17 { a.rows } else { ((1 << 15) / row_cost).max(1) };
        for_pieces(&mut self.data, rows * b.cols, |start, piece| {
            piece.fill(0.0);
            for (r, out) in piece.chunks_mut(b.cols).enumerate() {
                for (k, &v) in a.row(start / b.cols + r).iter().enumerate() {
                    axpy(out, v, b.row(k));
                }
            }
        });
    }

    /// self = transpose(a) * b
    pub fn set_transposed_product(&mut self, a: &Matrix, b: &Matrix) {
        assert!(a.rows == b.rows && self.rows == a.cols && self.cols == b.cols);
        self.data.fill(0.0);
        for k in 0..a.rows {
            for i in 0..a.cols {
                axpy(self.row_mut(i), a.data[k * a.cols + i], b.row(k));
            }
        }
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
    fn transposed_product() {
        let at = m(3, 2, &[1., 4., 2., 5., 3., 6.]);
        let b = m(3, 2, &[7., 8., 9., 10., 11., 12.]);
        let mut c = Matrix::zeros(2, 2);
        c.set_transposed_product(&at, &b);
        assert_eq!(c.data, [58., 64., 139., 154.]);
    }
}
