//! DEFLATE (RFC 1951) in its two wrappers: gzip (RFC 1952) and zlib (RFC 1950).
//! Unpacks everything. Packs with the fixed codes and the nearest match only.

use alloc::vec;
use alloc::vec::Vec;

const DAMAGED: &str = "the compressed data is damaged";

struct Bits<'a> {
    data: &'a [u8],
    at: usize,
    word: u64,
    have: u32,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8]) -> Self {
        Bits { data, at: 0, word: 0, have: 0 }
    }
    /// Look at `n` bits, up to 16. Past the end there are zeros, which `drop` refuses.
    fn peek(&mut self, n: u32) -> usize {
        while self.have <= 48 && self.at < self.data.len() {
            self.word |= (self.data[self.at] as u64) << self.have;
            self.at += 1;
            self.have += 8;
        }
        (self.word & ((1 << n) - 1)) as usize
    }
    fn drop(&mut self, n: u32) -> Result<(), &'static str> {
        if n > self.have {
            return Err(DAMAGED);
        }
        self.word >>= n;
        self.have -= n;
        Ok(())
    }
    fn take(&mut self, n: u32) -> Result<usize, &'static str> {
        let v = self.peek(n);
        self.drop(n)?;
        Ok(v)
    }
    /// Go to the next whole byte and return where that is.
    fn whole(&mut self) -> usize {
        let at = self.at - self.have as usize / 8;
        (self.at, self.word, self.have) = (at, 0, 0);
        at
    }
}

const LONGEST: usize = 15;
/// Codes up to this long are found in one step.
const QUICK: u32 = 9;

/// Codes of different lengths: how many of each length, the symbols in their order,
/// and for the next `QUICK` bits the symbol << 4 | length.
struct Codes {
    count: [u16; LONGEST + 1],
    symbols: Vec<u16>,
    quick: Vec<u16>,
}

impl Codes {
    fn new(lengths: &[u8]) -> Result<Self, &'static str> {
        let mut count = [0u16; LONGEST + 1];
        lengths.iter().for_each(|&l| count[l as usize] += 1);
        count[0] = 0;
        let (mut left, mut first, mut code) = (1i32, [0usize; LONGEST + 2], [0usize; LONGEST + 2]);
        for l in 1..=LONGEST {
            left = left * 2 - count[l] as i32;
            if left < 0 {
                return Err(DAMAGED); // more codes than there can be
            }
            first[l + 1] = first[l] + count[l] as usize;
            code[l + 1] = (code[l] + count[l] as usize) << 1;
        }
        let mut symbols = vec![0; first[LONGEST + 1]];
        let mut quick = vec![0; 1 << QUICK];
        for (s, &l) in lengths.iter().enumerate().filter(|(_, l)| **l > 0) {
            let l = l as usize;
            symbols[first[l]] = s as u16;
            first[l] += 1;
            if l as u32 <= QUICK {
                // The code's first bit comes first, so it stands reversed in what `peek` gives.
                let from = code[l].reverse_bits() >> (usize::BITS as usize - l);
                (from..1 << QUICK).step_by(1 << l).for_each(|i| quick[i] = (s << 4 | l) as u16);
            }
            code[l] += 1;
        }
        Ok(Codes { count, symbols, quick })
    }

    fn next(&self, bits: &mut Bits) -> Result<usize, &'static str> {
        let peeked = bits.peek(LONGEST as u32);
        let q = self.quick[peeked & ((1 << QUICK) - 1)] as usize;
        if q != 0 {
            bits.drop(q as u32 & 15)?;
            return Ok(q >> 4);
        }
        let (mut code, mut first, mut index) = (0usize, 0usize, 0usize);
        for l in 1..=LONGEST {
            code |= peeked >> (l - 1) & 1;
            let count = self.count[l] as usize;
            if code < first + count {
                bits.drop(l as u32)?;
                return Ok(self.symbols[index + code - first] as usize);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(DAMAGED)
    }
}

const LENGTHS: [(u16, u8); 29] = [
    (3, 0), (4, 0), (5, 0), (6, 0), (7, 0), (8, 0), (9, 0), (10, 0), (11, 1), (13, 1), (15, 1), (17, 1), (19, 2), (23, 2), (27, 2), (31, 2), (35, 3),
    (43, 3), (51, 3), (59, 3), (67, 4), (83, 4), (99, 4), (115, 4), (131, 5), (163, 5), (195, 5), (227, 5), (258, 0),
];

/// Distance code `d`: the smallest distance, and how many bits follow.
fn distance(d: usize) -> (usize, u32) {
    if d < 4 { (d + 1, 0) } else { ((2 + d % 2 << (d / 2 - 1)) + 1, d as u32 / 2 - 1) }
}

fn fixed() -> [u8; 288] {
    core::array::from_fn(|i| match i {
        0..=143 => 8,
        144..=255 => 9,
        256..=279 => 7,
        _ => 8,
    })
}

/// Unpack bare DEFLATE data of at most `limit` bytes. Returns how much of `data` it was.
fn inflate(data: &[u8], limit: usize, out: &mut Vec<u8>) -> Result<usize, &'static str> {
    let mut bits = Bits::new(data);
    loop {
        let last = bits.take(1)? == 1;
        let (literals, distances) = match bits.take(2)? {
            0 => {
                let at = bits.whole();
                let head = data.get(at..at + 4).ok_or(DAMAGED)?;
                let len = u16::from_le_bytes([head[0], head[1]]);
                if len != !u16::from_le_bytes([head[2], head[3]]) {
                    return Err(DAMAGED);
                }
                let part = data.get(at + 4..at + 4 + len as usize).ok_or(DAMAGED)?;
                if out.len() + part.len() > limit {
                    return Err("there is more in it than fits here");
                }
                out.extend_from_slice(part);
                bits.at = at + 4 + len as usize;
                if last {
                    return Ok(bits.at);
                }
                continue;
            }
            1 => (Codes::new(&fixed())?, Codes::new(&[5; 30])?),
            2 => tables(&mut bits)?,
            _ => return Err(DAMAGED),
        };
        loop {
            match literals.next(&mut bits)? {
                s @ 0..=255 => {
                    if out.len() == limit {
                        return Err("there is more in it than fits here");
                    }
                    out.push(s as u8);
                }
                256 => break,
                s => {
                    let (len, more) = *LENGTHS.get(s - 257).ok_or(DAMAGED)?;
                    let len = len as usize + bits.take(more as u32)?;
                    let (far, more) = distance(distances.next(&mut bits)?);
                    let far = far + bits.take(more)?;
                    if far > out.len() {
                        return Err(DAMAGED);
                    }
                    if out.len() + len > limit {
                        return Err("there is more in it than fits here");
                    }
                    let from = out.len() - far;
                    if far >= len {
                        out.extend_from_within(from..from + len);
                    } else {
                        // It copies what it has just written.
                        (0..len).for_each(|i| out.push(out[from + i]));
                    }
                }
            }
        }
        if last {
            return Ok(bits.whole());
        }
    }
}

fn tables(bits: &mut Bits) -> Result<(Codes, Codes), &'static str> {
    const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
    let (literals, distances, lengths) = (bits.take(5)? + 257, bits.take(5)? + 1, bits.take(4)? + 4);
    if literals > 286 || distances > 30 {
        return Err(DAMAGED);
    }
    let mut l = [0u8; 19];
    for &i in &ORDER[..lengths] {
        l[i] = bits.take(3)? as u8;
    }
    let codes = Codes::new(&l)?;
    let mut all = Vec::with_capacity(320);
    while all.len() < literals + distances {
        let (what, times) = match codes.next(bits)? {
            s @ 0..=15 => (s as u8, 1),
            16 => (*all.last().ok_or(DAMAGED)?, 3 + bits.take(2)?),
            17 => (0, 3 + bits.take(3)?),
            _ => (0, 11 + bits.take(7)?),
        };
        all.resize(all.len() + times, what);
    }
    if all.len() > literals + distances || all[256] == 0 {
        return Err(DAMAGED);
    }
    Ok((Codes::new(&all[..literals])?, Codes::new(&all[literals..])?))
}

pub fn is_gzip(data: &[u8]) -> bool {
    data.starts_with(&[0x1F, 0x8B, 8])
}

/// Unpack a gzip file of at most `limit` bytes inside.
pub fn gunzip(data: &[u8], limit: usize) -> Result<Vec<u8>, &'static str> {
    if !is_gzip(data) || data.len() < 18 {
        return Err("not a gzip file");
    }
    let flags = data[3];
    let mut at = 10;
    if flags & 4 != 0 {
        at += 2 + u16::from_le_bytes([data[at], data[at + 1]]) as usize;
    }
    for flag in [8, 16] {
        if flags & flag != 0 {
            at += data.get(at..).and_then(|d| d.iter().position(|&b| b == 0)).ok_or(DAMAGED)? + 1;
        }
    }
    if flags & 2 != 0 {
        at += 2;
    }
    let mut out = Vec::new();
    let end = at + inflate(data.get(at..).ok_or(DAMAGED)?, limit, &mut out)?;
    let sum = data.get(end..end + 4).ok_or(DAMAGED)?;
    if fs::crc32(&out).to_le_bytes() != sum {
        return Err(DAMAGED);
    }
    Ok(out)
}

fn adler(data: &[u8]) -> [u8; 4] {
    let (mut a, mut b) = (1u32, 0u32);
    // So many additions cannot overflow.
    for part in data.chunks(5552) {
        part.iter().for_each(|&x| {
            a += x as u32;
            b += a;
        });
        (a, b) = (a % 65521, b % 65521);
    }
    (b << 16 | a).to_be_bytes()
}

/// Unpack zlib data. Returns also how many bytes of `data` it took.
pub fn unzlib(data: &[u8], limit: usize) -> Result<(Vec<u8>, usize), &'static str> {
    if data.len() < 6 || data[0] & 15 != 8 || (data[0] as u32 * 256 + data[1] as u32) % 31 != 0 || data[1] & 32 != 0 {
        return Err(DAMAGED);
    }
    let mut out = Vec::new();
    let end = 2 + inflate(&data[2..], limit, &mut out)?;
    if data.get(end..end + 4) != Some(&adler(&out)[..]) {
        return Err(DAMAGED);
    }
    Ok((out, end + 4))
}

/// Pack as zlib.
pub fn zlib(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let (mut word, mut have) = (0u64, 0u32);
    let mut put = |v: u64, n: u32, out: &mut Vec<u8>| {
        word |= v << have;
        have += n;
        while have >= 8 {
            out.push(word as u8);
            word >>= 8;
            have -= 8;
        }
    };
    let code = |s: usize| {
        let (c, n) = match s {
            0..=143 => (0x30 + s, 8),
            144..=255 => (0x190 + s - 144, 9),
            256..=279 => (s - 256, 7),
            _ => (0xC0 + s - 280, 8),
        };
        ((c as u64).reverse_bits() >> (64 - n), n)
    };
    put(0b011, 3, &mut out); // the last block, with the fixed codes
    // Where three bytes with this sum were last seen, plus 1.
    let mut seen = vec![0u32; 1 << 12];
    let mut at = 0;
    while at < data.len() {
        let mut len = 0;
        let mut far = 0;
        if at + 3 <= data.len() {
            let sum = (data[at] as usize) << 16 | (data[at + 1] as usize) << 8 | data[at + 2] as usize;
            let slot = &mut seen[sum.wrapping_mul(0x9E37_79B1) >> 15 & 0xFFF];
            let from = *slot as usize;
            *slot = at as u32 + 1;
            if from > 0 && at + 1 - from <= 32768 {
                far = at + 1 - from;
                len = data[from - 1..].iter().zip(&data[at..]).take(258).take_while(|(a, b)| a == b).count();
            }
        }
        if len < 3 {
            let (c, n) = code(data[at] as usize);
            put(c, n, &mut out);
            at += 1;
            continue;
        }
        let i = LENGTHS.iter().rposition(|l| l.0 as usize <= len).unwrap_or(0);
        let (c, n) = code(257 + i);
        put(c, n, &mut out);
        put((len - LENGTHS[i].0 as usize) as u64, LENGTHS[i].1 as u32, &mut out);
        let d = (0..30).rfind(|&d| distance(d).0 <= far).unwrap_or(0);
        put((d as u64).reverse_bits() >> 59, 5, &mut out);
        put((far - distance(d).0) as u64, distance(d).1, &mut out);
        at += len;
    }
    let (c, n) = code(256);
    put(c, n, &mut out);
    put(0, 7, &mut out); // up to a whole byte
    out.extend(adler(data));
    out
}
