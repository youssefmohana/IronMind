//! Numbers modulo 2^255 - 19, in five limbs of 51 bits. No step depends on a value.

#[derive(Clone, Copy)]
pub struct Fe([u64; 5]);

const LOW: u64 = (1 << 51) - 1;

impl Fe {
    pub const ZERO: Fe = Fe([0; 5]);
    pub const ONE: Fe = Fe([1, 0, 0, 0, 0]);

    pub const fn small(n: u64) -> Fe {
        Fe([n, 0, 0, 0, 0])
    }

    /// Reads 255 bits, the lowest first. The highest bit is ignored.
    pub fn from_bytes(b: &[u8; 32]) -> Fe {
        let at = |i: usize| (0..8).rev().fold(0u64, |n, k| n << 8 | b[i + k] as u64);
        Fe([at(0) & LOW, at(6) >> 3 & LOW, at(12) >> 6 & LOW, at(19) >> 1 & LOW, at(24) >> 12 & LOW])
    }

    /// Pass on what a limb has beyond 51 bits. Each is below 2^52 then.
    fn carry(mut l: [u64; 5]) -> Fe {
        for i in 0..4 {
            l[i + 1] += l[i] >> 51;
            l[i] &= LOW;
        }
        l[0] += 19 * (l[4] >> 51);
        l[4] &= LOW;
        Fe(l)
    }

    /// The one way to write the number: below 2^255 - 19.
    pub fn to_bytes(self) -> [u8; 32] {
        let mut l = Self::carry(Self::carry(self.0).0).0;
        // Whether it is at least 2^255 - 19: adding 19 then goes past 2^255.
        let over = l.iter().fold(19, |c, x| (x + c) >> 51);
        l[0] += 19 * over;
        for i in 0..4 {
            l[i + 1] += l[i] >> 51;
            l[i] &= LOW;
        }
        l[4] &= LOW;
        let words = [l[0] | l[1] << 51, l[1] >> 13 | l[2] << 38, l[2] >> 26 | l[3] << 25, l[3] >> 39 | l[4] << 12];
        let mut out = [0; 32];
        out.chunks_exact_mut(8).zip(words).for_each(|(o, w)| o.copy_from_slice(&w.to_le_bytes()));
        out
    }

    pub fn add(self, o: Fe) -> Fe {
        Self::carry(core::array::from_fn(|i| self.0[i] + o.0[i]))
    }

    pub fn sub(self, o: Fe) -> Fe {
        // Four times the modulus first, so that no limb goes below zero.
        const FOUR: [u64; 5] = [4 * (LOW - 18), 4 * LOW, 4 * LOW, 4 * LOW, 4 * LOW];
        Self::carry(core::array::from_fn(|i| self.0[i] + FOUR[i] - o.0[i]))
    }

    pub fn neg(self) -> Fe {
        Fe::ZERO.sub(self)
    }

    pub fn mul(self, o: Fe) -> Fe {
        let (a, b) = (self.0, o.0);
        let m = |x: u64, y: u64| x as u128 * y as u128;
        let b19: [u64; 5] = core::array::from_fn(|i| 19 * b[i]);
        let mut r = [
            m(a[0], b[0]) + m(a[1], b19[4]) + m(a[2], b19[3]) + m(a[3], b19[2]) + m(a[4], b19[1]),
            m(a[0], b[1]) + m(a[1], b[0]) + m(a[2], b19[4]) + m(a[3], b19[3]) + m(a[4], b19[2]),
            m(a[0], b[2]) + m(a[1], b[1]) + m(a[2], b[0]) + m(a[3], b19[4]) + m(a[4], b19[3]),
            m(a[0], b[3]) + m(a[1], b[2]) + m(a[2], b[1]) + m(a[3], b[0]) + m(a[4], b19[4]),
            m(a[0], b[4]) + m(a[1], b[3]) + m(a[2], b[2]) + m(a[3], b[1]) + m(a[4], b[0]),
        ];
        for i in 0..4 {
            r[i + 1] += r[i] >> 51;
        }
        let mut l: [u64; 5] = core::array::from_fn(|i| r[i] as u64 & LOW);
        l[0] += 19 * (r[4] >> 51) as u64;
        l[1] += l[0] >> 51;
        l[0] &= LOW;
        Fe(l)
    }

    pub fn square(self) -> Fe {
        self.mul(self)
    }

    /// To the power of `e`, whose bits are no secret.
    pub fn power(self, e: &[u8; 32]) -> Fe {
        (0..256).rev().fold(Fe::ONE, |r, i| {
            let r = r.square();
            if e[i / 8] >> (i % 8) & 1 == 1 { r.mul(self) } else { r }
        })
    }

    pub fn invert(self) -> Fe {
        // 2^255 - 21
        let mut e = [0xFF; 32];
        (e[0], e[31]) = (0xEB, 0x7F);
        self.power(&e)
    }

    /// Exchange the two if `yes` is 1, and leave them if it is 0.
    pub fn swap(yes: u64, a: &mut Fe, b: &mut Fe) {
        let mask = core::hint::black_box(yes).wrapping_neg();
        for (x, y) in a.0.iter_mut().zip(&mut b.0) {
            let d = mask & (*x ^ *y);
            *x ^= d;
            *y ^= d;
        }
    }
}

impl PartialEq for Fe {
    fn eq(&self, o: &Fe) -> bool {
        self.to_bytes() == o.to_bytes()
    }
}
