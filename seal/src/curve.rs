//! X25519 (RFC 7748) and the checking side of Ed25519 (RFC 8032).

use crate::field::Fe;
use crate::sha512::sha512;

/// The shared secret of my `secret` and the other side's public key: the other side
/// gets the same from its secret and mine. None if their key is one of the few that
/// give everyone the same.
pub fn agree(secret: &[u8; 32], theirs: &[u8; 32]) -> Option<[u8; 32]> {
    let mut k = *secret;
    k[0] &= 248;
    k[31] = k[31] & 127 | 64;
    let x1 = Fe::from_bytes(theirs);
    let (mut x2, mut z2, mut x3, mut z3) = (Fe::ONE, Fe::ZERO, x1, Fe::ONE);
    let mut swapped = 0;
    for i in (0..255).rev() {
        let bit = (k[i / 8] >> (i % 8) & 1) as u64;
        Fe::swap(swapped ^ bit, &mut x2, &mut x3);
        Fe::swap(swapped ^ bit, &mut z2, &mut z3);
        swapped = bit;
        let (a, b, c, d) = (x2.add(z2), x2.sub(z2), x3.add(z3), x3.sub(z3));
        let (aa, bb, da, cb) = (a.square(), b.square(), d.mul(a), c.mul(b));
        let e = aa.sub(bb);
        x3 = da.add(cb).square();
        z3 = x1.mul(da.sub(cb).square());
        x2 = aa.mul(bb);
        z2 = e.mul(aa.add(Fe::small(121665).mul(e)));
    }
    Fe::swap(swapped, &mut x2, &mut x3);
    Fe::swap(swapped, &mut z2, &mut z3);
    let shared = x2.mul(z2.invert()).to_bytes();
    (!crate::same(&shared, &[0; 32])).then_some(shared)
}

/// The public key of a secret one.
pub fn public(secret: &[u8; 32]) -> [u8; 32] {
    let mut base = [0; 32];
    base[0] = 9;
    // The base point is not one of the few.
    agree(secret, &base).unwrap_or_default()
}

/// A point on Edwards' curve: x = X/Z, y = Y/Z, xy = T/Z.
#[derive(Clone, Copy)]
struct Point {
    x: Fe,
    y: Fe,
    z: Fe,
    t: Fe,
}

const NOTHING: Point = Point { x: Fe::ZERO, y: Fe::ONE, z: Fe::ONE, t: Fe::ZERO };

struct Curve {
    d: Fe,
    /// A square root of -1.
    root: Fe,
}

impl Curve {
    fn new() -> Self {
        // 2 to the power of (p - 1) / 4
        let mut e = [0xFF; 32];
        (e[0], e[31]) = (0xFB, 0x1F);
        Curve { d: Fe::small(121665).neg().mul(Fe::small(121666).invert()), root: Fe::small(2).power(&e) }
    }

    fn add(&self, p: Point, q: Point) -> Point {
        let a = p.y.sub(p.x).mul(q.y.sub(q.x));
        let b = p.y.add(p.x).mul(q.y.add(q.x));
        let c = p.t.mul(q.t).mul(self.d.add(self.d));
        let zz = p.z.mul(q.z);
        let d = zz.add(zz);
        let (e, f, g, h) = (b.sub(a), d.sub(c), d.add(c), b.add(a));
        Point { x: e.mul(f), y: g.mul(h), z: f.mul(g), t: e.mul(h) }
    }

    /// `n` times `p`. Takes longer for some `n`: only for what is no secret.
    fn times(&self, n: &[u8; 32], p: Point) -> Point {
        (0..256).rev().fold(NOTHING, |r, i| {
            let r = self.add(r, r);
            if n[i / 8] >> (i % 8) & 1 == 1 { self.add(r, p) } else { r }
        })
    }

    fn point(&self, b: &[u8; 32]) -> Option<Point> {
        let y = Fe::from_bytes(b);
        let sign = b[31] >> 7;
        let mut low = *b;
        low[31] &= 127;
        if y.to_bytes() != low {
            return None; // written in a second way
        }
        let yy = y.square();
        // x^2 = u / v, and its root is u v^3 (u v^7)^((p - 5) / 8), maybe times the root of -1.
        let (u, v) = (yy.sub(Fe::ONE), yy.mul(self.d).add(Fe::ONE));
        let v3 = v.square().mul(v);
        let mut e = [0xFF; 32];
        (e[0], e[31]) = (0xFD, 0x0F);
        let mut x = u.mul(v3).mul(u.mul(v3.square()).mul(v).power(&e));
        let check = v.mul(x.square());
        if check == u.neg() {
            x = x.mul(self.root);
        } else if check != u {
            return None;
        }
        if x == Fe::ZERO && sign == 1 {
            return None;
        }
        if x.to_bytes()[0] & 1 != sign {
            x = x.neg();
        }
        Some(Point { x, y, z: Fe::ONE, t: x.mul(y) })
    }
}

fn bytes(p: Point) -> [u8; 32] {
    let z = p.z.invert();
    let mut out = p.y.mul(z).to_bytes();
    out[31] |= p.x.mul(z).to_bytes()[0] << 7;
    out
}

/// The number of points that the base point makes, in four words, the lowest first.
const ORDER: [u64; 4] = [0x5812631a5cf5d3ed, 0x14def9dea2f79cd6, 0, 0x1000000000000000];

fn words(b: &[u8]) -> [u64; 4] {
    core::array::from_fn(|i| (0..8).rev().fold(0, |n, k| n << 8 | b[i * 8 + k] as u64))
}

/// `a - ORDER`, if `a` is not below it.
fn less_order(a: [u64; 4]) -> Option<[u64; 4]> {
    let (mut out, mut borrow) = ([0; 4], false);
    for i in 0..4 {
        let (x, b1) = a[i].overflowing_sub(ORDER[i]);
        let (x, b2) = x.overflowing_sub(borrow as u64);
        (out[i], borrow) = (x, b1 | b2);
    }
    (!borrow).then_some(out)
}

/// A sum of 64 bytes, modulo the order.
fn reduce(sum: &[u8; 64]) -> [u8; 32] {
    let mut r = [0u64; 4];
    for i in (0..512).rev() {
        for k in (1..4).rev() {
            r[k] = r[k] << 1 | r[k - 1] >> 63;
        }
        r[0] = r[0] << 1 | (sum[i / 8] >> (i % 8) & 1) as u64;
        r = less_order(r).unwrap_or(r);
    }
    let mut out = [0; 32];
    out.chunks_exact_mut(8).zip(r).for_each(|(o, w)| o.copy_from_slice(&w.to_le_bytes()));
    out
}

/// Whether the owner of `key` signed `message`.
pub fn verify(key: &[u8; 32], message: &[u8], signature: &[u8; 64]) -> bool {
    let (Some(r), Some(s)) = (signature.first_chunk::<32>(), signature.last_chunk::<32>()) else { return false };
    if less_order(words(s)).is_some() {
        return false; // the same signature could be written in many ways
    }
    let curve = Curve::new();
    let mut base = [0x66; 32];
    base[0] = 0x58;
    let (Some(a), Some(base)) = (curve.point(key), curve.point(&base)) else { return false };
    let minus = Point { x: a.x.neg(), t: a.t.neg(), ..a };
    let k = reduce(&sha512(&[r, key, message]));
    bytes(curve.add(curve.times(s, base), curve.times(&k, minus))) == *r
}
