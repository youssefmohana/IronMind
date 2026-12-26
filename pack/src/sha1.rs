//! SHA-1, only because Git names things with it. It is broken as a protection against
//! somebody who wants two files with one name; do not use it for anything else.

pub struct Sha1 {
    h: [u32; 5],
    buf: [u8; 64],
    n: usize,
    len: u64,
}

impl Default for Sha1 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha1 {
    pub fn new() -> Self {
        Sha1 { h: [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0], buf: [0; 64], n: 0, len: 0 }
    }

    pub fn of(parts: &[&[u8]]) -> [u8; 20] {
        let mut s = Self::new();
        parts.iter().for_each(|p| s.add(p));
        s.digest()
    }

    fn block(h: &mut [u32; 5], bytes: &[u8]) {
        let mut w = [0u32; 80];
        for (w, b) in w.iter_mut().zip(bytes.chunks_exact(4)) {
            *w = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = *h;
        for (i, &w) in w.iter().enumerate() {
            let (f, k) = match i / 20 {
                0 => (b & c | !b & d, 0x5A827999),
                1 => (b ^ c ^ d, 0x6ED9EBA1),
                2 => (b & c | b & d | c & d, 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6u32),
            };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(w);
            (e, d, c, b, a) = (d, c, b.rotate_left(30), a, t);
        }
        h.iter_mut().zip([a, b, c, d, e]).for_each(|(h, v)| *h = h.wrapping_add(v));
    }

    pub fn add(&mut self, mut data: &[u8]) {
        self.len += data.len() as u64;
        while !data.is_empty() {
            if self.n == 0 && data.len() >= 64 {
                Self::block(&mut self.h, &data[..64]);
                data = &data[64..];
                continue;
            }
            let take = data.len().min(64 - self.n);
            self.buf[self.n..self.n + take].copy_from_slice(&data[..take]);
            (self.n, data) = (self.n + take, &data[take..]);
            if self.n == 64 {
                Self::block(&mut self.h, &self.buf);
                self.n = 0;
            }
        }
    }

    pub fn digest(mut self) -> [u8; 20] {
        let bits = self.len * 8;
        self.add(&[0x80]);
        while self.n != 56 {
            self.add(&[0]);
        }
        self.add(&bits.to_be_bytes());
        let mut out = [0; 20];
        out.chunks_exact_mut(4).zip(self.h).for_each(|(o, h)| o.copy_from_slice(&h.to_be_bytes()));
        out
    }
}
