//! A two-layer neural network trained by gradient descent.

use crate::simd::axpy;
use crate::tensor::{Matrix, Rng};

/// Binary classifier: input -> ReLU hidden layer -> sigmoid.
/// Inputs carry a constant 1 column in place of a bias.
pub struct Mlp {
    w1: Matrix,
    w2: Matrix,
    hidden: Matrix,
    out: Matrix,
    g1: Matrix,
    g2: Matrix,
    delta: Matrix,
}

pub struct Score {
    pub loss: f32,
    pub correct: usize,
}

impl Mlp {
    pub fn new(inputs: usize, hidden: usize, samples: usize, rng: &mut Rng) -> Self {
        Mlp {
            w1: Matrix::random(inputs, hidden, 1.0, rng),
            w2: Matrix::random(hidden, 1, 0.3, rng),
            hidden: Matrix::zeros(samples, hidden),
            out: Matrix::zeros(samples, 1),
            g1: Matrix::zeros(inputs, hidden),
            g2: Matrix::zeros(hidden, 1),
            delta: Matrix::zeros(samples, hidden),
        }
    }

    /// File format: "RNN1", input count, hidden count, then both weight
    /// matrices as little-endian f32.
    pub fn to_bytes(&self) -> alloc::vec::Vec<u8> {
        let mut out = alloc::vec::Vec::new();
        out.extend(b"RNN1");
        out.extend((self.w1.rows as u32).to_le_bytes());
        out.extend((self.w1.cols as u32).to_le_bytes());
        for w in self.w1.data.iter().chain(&self.w2.data) {
            out.extend(w.to_le_bytes());
        }
        out
    }

    /// `None` if this is not a complete and sensible network.
    pub fn from_bytes(bytes: &[u8], samples: usize) -> Option<Self> {
        let number = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?) as usize);
        let (inputs, hidden) = (number(4)?, number(8)?);
        if &bytes[..4] != b"RNN1" || !(1..=4096).contains(&inputs) || !(1..=4096).contains(&hidden) {
            return None;
        }
        if bytes.len() != 12 + 4 * (inputs * hidden + hidden) {
            return None;
        }
        let mut net = Mlp::new(inputs, hidden, samples, &mut Rng(1));
        let weights = net.w1.data.iter_mut().chain(&mut net.w2.data);
        for (w, b) in weights.zip(bytes[12..].chunks_exact(4)) {
            *w = f32::from_le_bytes(b.try_into().ok()?);
        }
        Some(net)
    }

    /// Probability of class 1 for each row of `x`.
    pub fn predict(&self, x: &Matrix) -> alloc::vec::Vec<f32> {
        let mut hidden = Matrix::zeros(x.rows, self.w1.cols);
        hidden.set_product(x, &self.w1);
        for v in &mut hidden.data {
            if *v < 0.0 {
                *v = 0.0;
            }
        }
        let mut out = Matrix::zeros(x.rows, 1);
        out.set_product(&hidden, &self.w2);
        out.data.iter().map(|&o| 1.0 / (1.0 + libm::expf(-o))).collect()
    }

    /// One full-batch step. Returns the score from before the update.
    pub fn step(&mut self, x: &Matrix, y: &[f32], rate: f32) -> Score {
        self.hidden.set_product(x, &self.w1);
        for v in &mut self.hidden.data {
            if *v < 0.0 {
                *v = 0.0;
            }
        }
        self.out.set_product(&self.hidden, &self.w2);

        let mut score = Score { loss: 0.0, correct: 0 };
        for (o, &t) in self.out.data.iter_mut().zip(y) {
            let p = (1.0 / (1.0 + libm::expf(-*o))).clamp(1e-6, 1.0 - 1e-6);
            score.loss -= libm::logf(if t > 0.5 { p } else { 1.0 - p });
            score.correct += ((p > 0.5) == (t > 0.5)) as usize;
            *o = p - t; // gradient of the loss with respect to the logit
        }
        score.loss /= y.len() as f32;

        self.delta.data.fill(0.0);
        for s in 0..x.rows {
            axpy(self.delta.row_mut(s), self.out.data[s], &self.w2.data);
            for (d, &h) in self.delta.row_mut(s).iter_mut().zip(self.hidden.row(s)) {
                if h <= 0.0 {
                    *d = 0.0;
                }
            }
        }
        self.g2.set_transposed_product(&self.hidden, &self.out);
        self.g1.set_transposed_product(x, &self.delta);
        let scale = -rate / x.rows as f32;
        axpy(&mut self.w1.data, scale, &self.g1.data);
        axpy(&mut self.w2.data, scale, &self.g2.data);
        score
    }
}

/// State of a running training job.
pub struct Progress<'a> {
    pub step: usize,
    pub loss: f32,
    pub correct: usize,
    net: &'a Mlp,
    x: &'a Matrix,
    y: &'a [f32],
}

impl Progress<'_> {
    /// Fill `grid` (square, top row first) with predictions over the input
    /// square, and `points` with the training data, all scaled to 0..=255.
    pub fn paint(&self, grid: &mut [u8], points: &mut [[u8; 3]]) {
        let side = (1..).find(|n| n * n >= grid.len()).unwrap_or(1);
        let mut x = Matrix::zeros(grid.len(), 3);
        let at = |i: usize| i as f32 * 2.0 / (side - 1) as f32 - 1.0;
        for i in 0..grid.len() {
            x.row_mut(i).copy_from_slice(&[at(i % side), at(i / side), 1.0]);
        }
        for (g, p) in grid.iter_mut().zip(self.net.predict(&x)) {
            *g = (p * 255.0) as u8;
        }
        let byte = |v: f32| ((v + 1.0) * 127.5) as u8;
        for (i, p) in points.iter_mut().enumerate().take(self.x.rows) {
            let r = self.x.row(i);
            *p = [byte(r[0]), byte(r[1]), self.y[i] as u8];
        }
    }
}

pub const CIRCLE_SAMPLES: usize = 256;

/// Measure a network on points it was not trained on.
pub fn test_circle(net: &mut Mlp, report: impl FnOnce(Progress)) -> bool {
    if net.w1.rows != 3 {
        return false;
    }
    let (x, y) = circle_data(CIRCLE_SAMPLES, &mut Rng(2026));
    let Score { loss, correct } = net.step(&x, &y, 0.0);
    report(Progress { step: 0, loss, correct, net, x: &x, y: &y });
    true
}

/// Train on the circle data. Reports every 1/100 of the way, and at the end.
pub fn train_circle(steps: usize, mut report: impl FnMut(Progress)) -> Mlp {
    let mut rng = Rng(42);
    let (x, y) = circle_data(CIRCLE_SAMPLES, &mut rng);
    let mut net = Mlp::new(3, 32, CIRCLE_SAMPLES, &mut rng);
    for step in 0..=steps {
        // The last round only measures.
        let rate = if step < steps { 0.5 } else { 0.0 };
        let Score { loss, correct } = net.step(&x, &y, rate);
        if step % (steps / 100).max(1) == 0 {
            report(Progress { step, loss, correct, net: &net, x: &x, y: &y });
        }
    }
    net
}

/// Points in a square, labelled 1 inside a circle. No straight line separates them.
pub fn circle_data(samples: usize, rng: &mut Rng) -> (Matrix, alloc::vec::Vec<f32>) {
    let mut x = Matrix::zeros(samples, 3);
    let mut y = alloc::vec![0.0; samples];
    for s in 0..samples {
        let (a, b) = (rng.uniform(), rng.uniform());
        x.row_mut(s).copy_from_slice(&[a, b, 1.0]);
        y[s] = if a * a + b * b < 0.55 { 1.0 } else { 0.0 };
    }
    (x, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn learns_a_nonlinear_boundary() {
        crate::simd::detect();
        let (mut first, mut last, mut reports) = (0.0, (0.0, 0), 0);
        let (mut grid, mut points) = (vec![0u8; 32 * 32], vec![[0u8; 3]; CIRCLE_SAMPLES]);
        let net = train_circle(1000, |p| {
            if p.step == 0 {
                first = p.loss;
            }
            last = (p.loss, p.correct);
            reports += 1;
            p.paint(&mut grid, &mut points);
        });
        assert_eq!(reports, 101);
        assert!(last.0 < first / 2.0);
        assert!(last.1 >= 243, "only {} of 256", last.1);
        let bytes = net.to_bytes();
        let mut loaded = Mlp::from_bytes(&bytes, CIRCLE_SAMPLES).unwrap();
        assert_eq!(loaded.to_bytes(), bytes);
        let mut unseen = 0;
        assert!(test_circle(&mut loaded, |p| unseen = p.correct));
        assert!(unseen >= 235, "only {unseen} of 256 new points");
        for bad in [&bytes[..bytes.len() - 1], b"RNN1", b"", b"RNN1\0\0\0\0\0\0\0\0"] {
            assert!(Mlp::from_bytes(bad, 1).is_none());
        }
        // Inside the circle is class 1, the corners are class 0.
        assert!(grid[16 * 32 + 16] > 200 && grid[0] < 50 && grid[32 * 32 - 1] < 50);
    }
}
