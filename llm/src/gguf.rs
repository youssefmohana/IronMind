//! Reads GGUF model files in one pass from start to end, so that the file never
//! has to be in memory as a whole.
//!
//! If rows hold a multiple of 4 blocks, Q4_0, Q5_0 and Q4_K weights stay packed
//! in 4 or 5 bits and Q8_0 weights are split in 4-bit halves, all exactly as in
//! the file. Others become 8-bit on the way in: exact for Q4_0, Q5_0 and Q8_0, a
//! little less precise for Q6_K.

use crate::ops::{slot, Matrix, Packed, BLOCK};
use ai::parallel::for_pieces_beside;
use crate::tokenizer::Strings;
use crate::Error;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

/// A model file, read from start to end.
pub trait Source {
    /// Total size in bytes.
    fn size(&self) -> u64;
    /// Fill `buf` with the next bytes.
    fn read(&mut self, buf: &mut [u8]) -> Result<(), &'static str>;
}

/// Bytes read from the source at a time: a few large disk commands, within the 8 MB to spare in `memory_needed`.
const CHUNK: usize = 2 << 20;
const SHORT: Error = "the model file ends too early";
const DAMAGED: Error = "the model file is damaged";

pub struct Stream<'a, S: Source> {
    src: &'a mut S,
    buf: Vec<u8>,
    /// For `Tensor::matrix`: kept from one matrix to the next, so that they are
    /// cleared once rather than for every matrix.
    spare: [Vec<u8>; 2],
    at: usize,
    /// Bytes handed out so far.
    pub pos: u64,
    pub size: u64,
}

impl<'a, S: Source> Stream<'a, S> {
    pub fn new(src: &'a mut S) -> Self {
        let size = src.size();
        Stream { src, buf: Vec::new(), spare: [Vec::new(), Vec::new()], at: 0, pos: 0, size }
    }

    pub fn read(&mut self, mut out: &mut [u8]) -> Result<(), Error> {
        if out.len() as u64 > self.size - self.pos {
            return Err(SHORT);
        }
        while !out.is_empty() {
            if self.at == self.buf.len() {
                let left = self.size - self.pos;
                self.buf.resize(left.min(CHUNK as u64) as usize, 0);
                self.src.read(&mut self.buf)?;
                self.at = 0;
            }
            let n = out.len().min(self.buf.len() - self.at);
            let (now, later) = out.split_at_mut(n);
            now.copy_from_slice(&self.buf[self.at..][..n]);
            self.at += n;
            self.pos += n as u64;
            out = later;
        }
        Ok(())
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        let mut b = [0; N];
        self.read(&mut b)?;
        Ok(b)
    }
    fn u32(&mut self) -> Result<u32, Error> {
        Ok(u32::from_le_bytes(self.array()?))
    }
    fn u64(&mut self) -> Result<u64, Error> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    /// Append a length-prefixed string to `out`.
    fn bytes(&mut self, out: &mut Vec<u8>, limit: u64) -> Result<(), Error> {
        let n = self.u64()?;
        if n > limit || n > self.size - self.pos {
            return Err(DAMAGED);
        }
        let start = out.len();
        out.resize(start + n as usize, 0);
        self.read(&mut out[start..])
    }

    fn string(&mut self, limit: u64) -> Result<String, Error> {
        let mut b = Vec::new();
        self.bytes(&mut b, limit)?;
        String::from_utf8(b).map_err(|_| DAMAGED)
    }

    fn skip(&mut self, mut n: u64) -> Result<(), Error> {
        if n > self.size - self.pos {
            return Err(SHORT);
        }
        let mut b = [0; 512];
        while n > 0 {
            let part = n.min(512);
            self.read(&mut b[..part as usize])?;
            n -= part;
        }
        Ok(())
    }

    /// Read everything that is left, so that the source can verify the file.
    pub fn finish(&mut self) -> Result<(), Error> {
        self.skip(self.size - self.pos)
    }
}

#[derive(Default)]
pub struct Header {
    pub architecture: String,
    /// Integer and float settings by name, floats as their bits.
    numbers: Vec<(String, u64)>,
    pub tokenizer_kind: String,
    pub tokenizer_rules: String,
    pub tokens: Strings,
    pub token_types: Vec<u32>,
    pub merges: Strings,
    pub tensors: Vec<Tensor>,
    /// Size of a vocabulary that was not kept.
    entries: usize,
}

pub struct Tensor {
    pub name: String,
    pub cols: usize,
    pub rows: usize,
    format: u32,
    offset: u64,
}

impl Tensor {
    #[cfg(test)]
    pub fn format(&self) -> u32 {
        self.format
    }
}

impl Header {
    /// A setting of the model's architecture.
    fn setting(&self, name: &str) -> Option<u64> {
        let name_of = |k: &'_ String| k.strip_prefix(self.architecture.as_str())?.strip_prefix('.').map(|n| n == name);
        self.numbers.iter().find(|(k, _)| name_of(k) == Some(true)).map(|(_, v)| *v)
    }
    pub fn integer(&self, name: &str) -> Result<usize, Error> {
        self.setting(name).map(|v| v as usize).ok_or("the model file lacks a setting")
    }
    pub fn float(&self, name: &str) -> Result<f32, Error> {
        self.setting(name).map(|v| f32::from_bits(v as u32)).ok_or("the model file lacks a setting")
    }
}

/// Memory a model needs, without loading it. A little more than the exact amount.
pub fn memory_needed<S: Source>(src: &mut S, context: usize) -> Result<usize, Error> {
    let mut s = Stream::new(src);
    let h = read_header(&mut s, false)?;
    let weights: usize = h
        .tensors
        .iter()
        .map(|t| {
            let n = t.rows * t.cols;
            match t.format {
                0 => n * 4,
                // Values in 4 bits, factors as half floats (Q4_K: floats, and offsets),
                // fifth bits for Q5_0, and for 8-bit weights the low halves and the top
                // 2 bits that `Matrix::add_quarters` keeps.
                f if packs(f, t.cols) => {
                    let factors = if f == 12 { n / 4 } else { n / 16 };
                    n / 2 + factors + [0, n / 8][(f == 6) as usize] + [0, n / 2 + n / 4][(f == 8) as usize] + 64
                }
                _ => n / 8 * 9 + 64,
            }
        })
        .sum();
    let heads = h.integer("attention.head_count")?.max(1);
    let group = h.integer("embedding_length")? / heads * h.integer("attention.head_count_kv")?;
    let context = context.min(h.integer("context_length")?);
    let sizes = [h.integer("block_count")?, group, context, 8];
    let cache = sizes.iter().try_fold(1usize, |a, b| a.checked_mul(*b)).ok_or(DAMAGED)?;
    // The vocabulary is held twice while it is converted, in growing lists.
    let vocabulary = (s.pos as usize).checked_mul(4).ok_or(DAMAGED)? + h.entries * 80;
    // Room to work on `BATCH` tokens at once: their scores and other values.
    let batch = (h.entries + 8 * h.integer("feed_forward_length")?) * 4 * crate::model::BATCH;
    let fixed = vocabulary.checked_add(batch + (8 << 20)).ok_or(DAMAGED)?;
    weights.checked_add(cache).and_then(|n| n.checked_add(fixed)).ok_or(DAMAGED)
}

/// Without `vocabulary`, its strings are only counted.
pub fn read_header<S: Source>(s: &mut Stream<S>, vocabulary: bool) -> Result<Header, Error> {
    if s.size < 24 || s.array::<4>()? != *b"GGUF" {
        return Err("that is not a GGUF model file");
    }
    if !(2..=3).contains(&s.u32()?) {
        return Err("this GGUF version is not supported");
    }
    let (tensors, settings) = (s.u64()?, s.u64()?);
    if tensors > 10_000 || settings > 10_000 {
        return Err(DAMAGED);
    }
    let mut h = Header::default();
    for _ in 0..settings {
        let key = s.string(1 << 10)?;
        let kind = s.u32()?;
        match (key.as_str(), kind) {
            ("general.architecture", 8) => h.architecture = s.string(64)?,
            ("tokenizer.ggml.model", 8) => h.tokenizer_kind = s.string(64)?,
            ("tokenizer.ggml.pre", 8) => h.tokenizer_rules = s.string(64)?,
            ("tokenizer.ggml.tokens" | "tokenizer.ggml.merges" | "tokenizer.ggml.token_type", 9) if !vocabulary => {
                h.entries += skip_value(s, kind)? as usize;
            }
            ("tokenizer.ggml.tokens", 9) => h.tokens = strings(s)?,
            ("tokenizer.ggml.merges", 9) => h.merges = strings(s)?,
            ("tokenizer.ggml.token_type", 9) => {
                let (item, n) = (s.u32()?, s.u64()?);
                if !(4..=5).contains(&item) || n > 10_000_000 {
                    return Err(DAMAGED);
                }
                for _ in 0..n {
                    h.token_types.push(s.u32()?);
                }
            }
            (_, 4..=6) => {
                let v = s.u32()? as u64;
                h.numbers.push((key, v));
            }
            _ => {
                skip_value(s, kind)?;
            }
        }
    }
    for _ in 0..tensors {
        let name = s.string(256)?;
        let dims = s.u32()?;
        if !(1..=2).contains(&dims) {
            return Err(DAMAGED);
        }
        let cols = s.u64()?;
        let rows = if dims == 2 { s.u64()? } else { 1 };
        if cols == 0 || rows == 0 || cols > 1 << 24 || rows > 1 << 24 {
            return Err(DAMAGED);
        }
        let (format, offset) = (s.u32()?, s.u64()?);
        h.tensors.push(Tensor { name, cols: cols as usize, rows: rows as usize, format, offset });
    }
    let alignment = h.numbers.iter().find(|(k, _)| k == "general.alignment").map_or(32, |n| n.1);
    if alignment == 0 {
        return Err(DAMAGED);
    }
    s.skip((alignment - s.pos % alignment) % alignment)?;
    // Offsets count from here. Reading goes forward only.
    let start = s.pos;
    for t in &mut h.tensors {
        t.offset = t.offset.checked_add(start).ok_or(DAMAGED)?;
    }
    h.tensors.sort_by_key(|t| t.offset);
    Ok(h)
}

fn strings<S: Source>(s: &mut Stream<S>) -> Result<Strings, Error> {
    let (item, n) = (s.u32()?, s.u64()?);
    if item != 8 || n > 10_000_000 {
        return Err(DAMAGED);
    }
    let mut out = Strings::default();
    for _ in 0..n {
        s.bytes(&mut out.bytes, 1 << 16)?;
        out.end();
    }
    Ok(out)
}

/// Returns the number of items if it is a list.
fn skip_value<S: Source>(s: &mut Stream<S>, kind: u32) -> Result<u64, Error> {
    let size = |kind| match kind {
        0 | 1 | 7 => Some(1),
        2 | 3 => Some(2),
        4..=6 => Some(4),
        10..=12 => Some(8),
        _ => None,
    };
    match kind {
        8 => {
            let n = s.u64()?;
            s.skip(n)?;
            Ok(0)
        }
        9 => {
            let (item, n) = (s.u32()?, s.u64()?);
            if let Some(size) = size(item) {
                s.skip(n.checked_mul(size).ok_or(DAMAGED)?)?;
                return Ok(n);
            }
            if item != 8 {
                return Err(DAMAGED);
            }
            for _ in 0..n {
                let len = s.u64()?;
                s.skip(len)?;
            }
            Ok(n)
        }
        _ => s.skip(size(kind).ok_or(DAMAGED)?).map(|_| 0),
    }
}

impl Tensor {
    fn seek<S: Source>(&self, s: &mut Stream<S>) -> Result<(), Error> {
        s.skip(self.offset.checked_sub(s.pos).ok_or(DAMAGED)?)
    }

    fn check(&self, rows: usize, cols: usize) -> Result<(), Error> {
        if (self.rows, self.cols) == (rows, cols) {
            Ok(())
        } else {
            Err("a part of the model has an unexpected size")
        }
    }

    pub fn vector<S: Source>(&self, s: &mut Stream<S>, len: usize) -> Result<Vec<f32>, Error> {
        self.check(1, len)?;
        if self.format != 0 {
            return Err("the model uses a number format that is not supported");
        }
        self.seek(s)?;
        (0..len).map(|_| Ok(f32::from_bits(s.u32()?))).collect()
    }

    pub fn matrix<S: Source>(&self, s: &mut Stream<S>, rows: usize, cols: usize) -> Result<Matrix, Error> {
        self.check(rows, cols)?;
        // (values, bytes) of one group in the file.
        let (values, bytes) = match self.format {
            2 => (32, 18),
            6 => (32, 22),
            8 => (32, 34),
            12 => (256, 144),
            14 => (256, 210),
            _ => return Err("the model uses a number format that is not supported"),
        };
        if cols % values != 0 {
            return Err(DAMAGED);
        }
        let groups = rows * cols / values;
        self.seek(s)?;
        // Check before asking for memory.
        if (groups * bytes) as u64 > s.size - s.pos {
            return Err(SHORT);
        }
        let (n, format) = (rows * cols, self.format);
        let mut m = Matrix { rows, cols, data: Vec::new(), scales: Vec::new(), packed: None };
        // Not cleared first: converting fills every value, see `fill`.
        if packs(format, cols) {
            m.packed = Some(Packed {
                nibbles: room(true, n / 2),
                high: room(format == 6, n / BLOCK),
                low: room(format == 8, n / 2),
                quarters: Vec::new(),
                factors: room(format == 12, n / BLOCK),
                halves: room(format != 12, n / BLOCK),
                offsets: room(format == 12, n / BLOCK),
                times: match format {
                    2 => [1, 8],
                    6 => [1, 16],
                    8 => [16, 128],
                    _ => [1, 0],
                },
            });
        } else {
            (m.data, m.scales) = (room(true, n), room(true, n / BLOCK));
        }
        let out = Out::new(&mut m, cols / BLOCK);
        // Read about 1 MB at a time and convert it on every core, 64 groups to a
        // piece, while this core reads the next megabyte.
        let per_read = ((1 << 20) / bytes).min(groups).max(1);
        let (count, total) = (groups.div_ceil(per_read), groups * bytes);
        let len = |k: usize| (total - k * per_read * bytes).min(per_read * bytes);
        let [mut raw, mut next] = core::mem::take(&mut s.spare);
        for b in [&mut raw, &mut next] {
            if b.len() < per_read * bytes {
                b.resize(per_read * bytes, 0);
            }
        }
        s.read(&mut raw[..len(0)])?;
        for k in 0..count {
            // (first group, its bytes), 64 groups to a piece.
            let mut pieces: Vec<_> =
                raw[..len(k)].chunks(64 * bytes).enumerate().map(|(i, raw)| (k * per_read + i * 64, raw)).collect();
            let mut read = Ok(());
            let convert_all = |_, piece: &mut [(usize, &[u8])]| {
                for (first, raw) in piece.iter() {
                    for (i, group) in raw.chunks_exact(bytes).enumerate() {
                        // SAFETY: the group lies within the matrix, and only this call writes it.
                        unsafe { out.convert(format, values, first + i, group) };
                    }
                }
            };
            for_pieces_beside(&mut pieces, 1, convert_all, || {
                if k + 1 < count {
                    read = s.read(&mut next[..len(k + 1)]);
                }
            });
            drop(pieces);
            core::mem::swap(&mut raw, &mut next);
            if let Err(e) = read {
                s.spare = [raw, next];
                return Err(e);
            }
        }
        s.spare = [raw, next];
        // SAFETY: every group was converted, and `convert` writes every value of
        // every list a format has.
        unsafe { fill(&mut m, n) };
        Ok(m)
    }
}

/// Whether weights of this format and row length stay packed.
fn packs(format: u32, cols: usize) -> bool {
    matches!(format, 2 | 6 | 8 | 12) && (cols / BLOCK) % 4 == 0
}

/// An empty list with room for `len` values, or none if it is not used.
fn room<T>(used: bool, len: usize) -> Vec<T> {
    if used { Vec::with_capacity(len) } else { Vec::new() }
}

/// Marks the lists of a converted matrix of `n` weights as filled.
///
/// # Safety
/// Every value the lists were made with room for has been written.
unsafe fn fill(m: &mut Matrix, n: usize) {
    unsafe fn full<T>(v: &mut Vec<T>, len: usize) {
        if v.capacity() > 0 {
            debug_assert!(v.capacity() >= len);
            // SAFETY: as the caller promised.
            unsafe { v.set_len(len) };
        }
    }
    // SAFETY: as the caller promised.
    unsafe {
        full(&mut m.data, n);
        full(&mut m.scales, n / BLOCK);
        if let Some(p) = &mut m.packed {
            full(&mut p.nibbles, n / 2);
            full(&mut p.high, n / BLOCK);
            full(&mut p.low, n / 2);
            full(&mut p.factors, n / BLOCK);
            full(&mut p.halves, n / BLOCK);
            full(&mut p.offsets, n / BLOCK);
        }
    }
}

/// Where converted groups go, for cores that each write their own groups.
struct Out {
    /// Blocks in a row, for the order `Packed` keeps its factors in.
    row: usize,
    data: *mut i8,
    scales: *mut f32,
    nibbles: *mut u8,
    high: *mut u32,
    low: *mut u8,
    factors: *mut f32,
    halves: *mut u16,
    offsets: *mut f32,
}

// SAFETY: users write disjoint groups only.
unsafe impl Sync for Out {}

impl Out {
    fn new(m: &mut Matrix, row: usize) -> Out {
        // Null for lists the matrix does not use, which `convert` relies on.
        // The lists are empty, with room for all their values.
        fn at<T>(v: &mut Vec<T>) -> *mut T {
            if v.capacity() == 0 { core::ptr::null_mut() } else { v.as_mut_ptr() }
        }
        let mut none = Packed::default();
        let p = m.packed.as_mut().unwrap_or(&mut none);
        Out {
            row,
            data: at(&mut m.data),
            scales: at(&mut m.scales),
            nibbles: at(&mut p.nibbles),
            high: at(&mut p.high),
            low: at(&mut p.low),
            factors: at(&mut p.factors),
            halves: at(&mut p.halves),
            offsets: at(&mut p.offsets),
        }
    }

    /// Block `b`'s factor or offset, where `Packed` keeps it: in `slot` order.
    ///
    /// # Safety
    /// As for `convert`.
    unsafe fn put<T>(&self, list: *mut T, b: usize, v: T) {
        let (row, at) = (b / self.row, b % self.row);
        // SAFETY: the block lies within the matrix, and only this call writes it.
        unsafe { list.add(row * self.row + slot(at, self.row)).write(v) };
    }

    /// Block `b`'s fifth bits, laid out in pairs of blocks as `Packed` keeps them:
    /// bits 0-15 of A, of B, then bits 16-31 of A, of B. Each block writes its own
    /// halves, so the two blocks of a pair may be converted on different cores.
    ///
    /// # Safety
    /// As for `convert`.
    unsafe fn put_high(&self, b: usize, bits: u32) {
        let halves = self.high.cast::<u16>().wrapping_add(b / 2 * 4 + b % 2);
        // SAFETY: the pair lies within the list, and only this call writes these halves.
        unsafe {
            halves.write(bits as u16);
            halves.add(2).write((bits >> 16) as u16);
        }
    }

    /// Converts group `g`, of `values` weights.
    ///
    /// # Safety
    /// The group lies within the matrix, and no other call writes it at the same time.
    unsafe fn convert(&self, format: u32, values: usize, g: usize, b: &[u8]) {
        unsafe fn part<'a, T>(p: *mut T, g: usize, per: usize) -> &'a mut [T] {
            // SAFETY: as the caller promised.
            unsafe { core::slice::from_raw_parts_mut(p.add(g * per), per) }
        }
        let blocks = values / BLOCK;
        // SAFETY: as the caller promised, and each format fills only the lists it has.
        unsafe {
            match format {
                // The factor is the block's first two bytes, a half float, kept as it is.
                2 if self.data.is_null() => {
                    q4_0_packed(b, part(self.nibbles, g, values / 2));
                    self.put(self.halves, g, u16::from_le_bytes([b[0], b[1]]));
                }
                6 if self.data.is_null() => {
                    let mut h = [0];
                    q5_0_packed(b, part(self.nibbles, g, values / 2), &mut h);
                    self.put(self.halves, g, u16::from_le_bytes([b[0], b[1]]));
                    self.put_high(g, h[0]);
                }
                8 if self.data.is_null() => {
                    q8_0_split(b, part(self.nibbles, g, values / 2), part(self.low, g, values / 2));
                    self.put(self.halves, g, u16::from_le_bytes([b[0], b[1]]));
                }
                12 => {
                    let (mut f, mut o) = ([0.0; 8], [0.0; 8]);
                    q4_k(b, part(self.nibbles, g, values / 2), &mut f, &mut o);
                    for i in 0..8 {
                        self.put(self.factors, g * 8 + i, f[i]);
                        self.put(self.offsets, g * 8 + i, o[i]);
                    }
                }
                2 => q4_0(b, part(self.data, g, values), part(self.scales, g, blocks)),
                6 => q5_0(b, part(self.data, g, values), part(self.scales, g, blocks)),
                8 => q8_0(b, part(self.data, g, values), part(self.scales, g, blocks)),
                _ => q6_k(b, part(self.data, g, values), part(self.scales, g, blocks)),
            }
        }
    }
}

/// The half float at `b`.
pub(crate) fn half(b: &[u8]) -> f32 {
    let h = u16::from_le_bytes([b[0], b[1]]) as u32;
    let (sign, exponent, fraction) = ((h & 0x8000) << 16, h >> 10 & 31, h & 0x3FF);
    match exponent {
        0 => {
            let v = fraction as f32 / (1 << 24) as f32;
            if sign == 0 { v } else { -v }
        }
        31 => f32::from_bits(sign | 0x7F80_0000 | fraction << 13),
        _ => f32::from_bits(sign | (exponent + 112) << 23 | fraction << 13),
    }
}

fn q4_0(b: &[u8], out: &mut [i8], scales: &mut [f32]) {
    scales[0] = half(b);
    for i in 0..16 {
        out[i] = (b[2 + i] & 15) as i8 - 8;
        out[i + 16] = (b[2 + i] >> 4) as i8 - 8;
    }
}

fn q5_0(b: &[u8], out: &mut [i8], scales: &mut [f32]) {
    scales[0] = half(b);
    let high = u32::from_le_bytes([b[2], b[3], b[4], b[5]]);
    for i in 0..16 {
        out[i] = (b[6 + i] & 15 | (high >> i & 1) as u8 * 16) as i8 - 16;
        out[i + 16] = (b[6 + i] >> 4 | (high >> (i + 16) & 1) as u8 * 16) as i8 - 16;
    }
}

fn q8_0(b: &[u8], out: &mut [i8], scales: &mut [f32]) {
    scales[0] = half(b);
    for (o, &v) in out.iter_mut().zip(&b[2..]) {
        *o = (v as i8).max(-127);
    }
}

/// The file keeps each block's values the way `Packed` does.
fn q4_0_packed(b: &[u8], nibbles: &mut [u8]) {
    nibbles.copy_from_slice(&b[2..18]);
}

fn q5_0_packed(b: &[u8], nibbles: &mut [u8], high: &mut [u32]) {
    high[0] = u32::from_le_bytes([b[2], b[3], b[4], b[5]]);
    nibbles.copy_from_slice(&b[6..22]);
}

/// 8-bit values v = 16 h + l, with h kept as q = h + 8 and l in `low`.
fn q8_0_split(b: &[u8], nibbles: &mut [u8], low: &mut [u8]) {
    // Fixed sizes, so the loop has no bounds checks and becomes vector code.
    let v: &[u8; 32] = b[2..34].try_into().expect("a Q8_0 block");
    let (nibbles, low): (&mut [u8; 16], &mut [u8; 16]) =
        (nibbles.try_into().expect("16 bytes"), low.try_into().expect("16 bytes"));
    for i in 0..16 {
        let (a, c) = (v[i], v[i + 16]);
        // (a >> 4) + 8 on the signed value is the top 4 bits with the sign bit flipped.
        nibbles[i] = (a ^ 0x80) >> 4 | (c ^ 0x80) & 0xF0;
        low[i] = a & 15 | c << 4;
    }
}

/// Eight groups of 32, each with its own 6-bit factor and offset. The file keeps
/// groups 0 and 1 in the low and high halves of the same 32 bytes, and so on.
fn q4_k(b: &[u8], nibbles: &mut [u8], factors: &mut [f32], offsets: &mut [f32]) {
    let (factor, offset) = (half(b), half(&b[2..]));
    let (s, values) = b[4..].split_at(12);
    for g in 0..8 {
        let (f, o) = if g < 4 {
            (s[g] & 63, s[g + 4] & 63)
        } else {
            (s[g + 4] & 15 | (s[g - 4] >> 6) << 4, s[g + 4] >> 4 | (s[g] >> 6) << 4)
        };
        (factors[g], offsets[g]) = (factor * f as f32, offset * o as f32);
        let v = &values[g / 2 * 32..];
        for i in 0..16 {
            nibbles[g * 16 + i] = if g % 2 == 0 { v[i] & 15 | v[i + 16] << 4 } else { v[i] >> 4 | v[i + 16] & 0xF0 };
        }
    }
}

/// Sixteen groups of 16, each with its own 8-bit factor.
fn q6_k(b: &[u8], out: &mut [i8], scales: &mut [f32]) {
    let (low, rest) = b.split_at(128);
    let (high, rest) = rest.split_at(64);
    let (factors, scale) = rest.split_at(16);
    let scale = half(scale);
    let mut wide = [0i32; 256];
    for half in 0..2 {
        let (low, high) = (&low[half * 64..], &high[half * 32..]);
        for i in 0..32 {
            let h = high[i];
            for (k, v) in [
                low[i] & 15 | (h & 3) << 4,
                low[i + 32] & 15 | (h >> 2 & 3) << 4,
                low[i] >> 4 | (h >> 4 & 3) << 4,
                low[i + 32] >> 4 | (h >> 6) << 4,
            ]
            .into_iter()
            .enumerate()
            {
                let at = half * 128 + k * 32 + i;
                wide[at] = (v as i32 - 32) * factors[at / 16] as i8 as i32;
            }
        }
    }
    for (g, part) in wide.chunks_exact(BLOCK).enumerate() {
        let max = part.iter().map(|v| v.abs()).max().unwrap_or(0).max(1);
        scales[g] = scale * max as f32 / 127.0;
        let divide = Divide::new(2 * max as u32);
        for (o, &v) in out[g * BLOCK..][..BLOCK].iter_mut().zip(part) {
            // Rounded division: (254 |v| + max) / (2 max), with the sign of v.
            let q = divide.by(v.unsigned_abs() * 254 + max as u32) as i32;
            *o = (if v < 0 { -q } else { q }) as i8;
        }
    }
}

/// Division by a fixed number up to 2^13, for numbers below 2^21, as a
/// multiplication: exact, since 2^(21 + 14) / d is rounded up and 2^14 > d
/// (Granlund and Montgomery). Q6_K's values reach 32 * 128 = 4096, so the
/// numbers stay below 4096 * 255 < 2^21 and the divisor at most 8192.
struct Divide(u64);

impl Divide {
    fn new(d: u32) -> Self {
        debug_assert!((1..=1 << 13).contains(&d));
        Divide((1u64 << 35).div_ceil(d as u64))
    }
    fn by(&self, n: u32) -> u32 {
        debug_assert!(n < 1 << 21);
        ((n as u64 * self.0) >> 35) as u32
    }
}

pub fn unpack_name(name: &str) -> Option<(usize, String)> {
    let (n, rest) = name.strip_prefix("blk.")?.split_once('.')?;
    Some((n.parse().ok()?, rest.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn division_by_multiplication_is_exact() {
        for d in 1..=1 << 13 {
            let divide = Divide::new(d);
            // Every quotient's edges, and the largest number.
            for q in 0..=((1u32 << 21) - 1) / d {
                for n in [q * d, (q * d + d - 1).min((1 << 21) - 1)] {
                    assert_eq!(divide.by(n), n / d, "{n} / {d}");
                }
            }
        }
    }

    #[test]
    fn q8_0_split_keeps_every_value() {
        let mut b = vec![0u8, 0x3C];
        b.extend((0..32).map(|i| (i * 8 + 3) as u8));
        let (mut nibbles, mut low) = ([0u8; 16], [0u8; 16]);
        q8_0_split(&b, &mut nibbles, &mut low);
        for i in 0..32 {
            let (h, l) = if i < 16 { (nibbles[i] & 15, low[i] & 15) } else { (nibbles[i - 16] >> 4, low[i - 16] >> 4) };
            assert_eq!((h as i32 - 8) * 16 + l as i32, b[2 + i] as i8 as i32, "value {i}");
        }
    }

    #[test]
    fn half_precision() {
        for (bits, value) in [(0x3C00u16, 1.0f32), (0xC000, -2.0), (0x3555, 0.333_251_95), (0x0001, 5.960_464_5e-8), (0, 0.0)] {
            assert_eq!(half(&bits.to_le_bytes()), value);
        }
        assert!(half(&0x7C00u16.to_le_bytes()).is_infinite());
    }

    #[test]
    fn simple_formats_are_exact() {
        let one = 0x3C00u16.to_le_bytes();
        let (mut out, mut scale) = ([0i8; 32], [0.0]);
        let mut b = one.to_vec();
        b.extend((0..16).map(|i| i | (15 - i) << 4));
        q4_0(&b, &mut out, &mut scale);
        assert_eq!((out[0], out[15], out[16], out[31], scale[0]), (-8, 7, 7, -8, 1.0));

        let mut b = one.to_vec();
        b.extend(0xFFFF_0000u32.to_le_bytes());
        b.extend([0x21; 16]);
        q5_0(&b, &mut out, &mut scale);
        assert_eq!((out[0], out[16]), (1 - 16, 2 + 16 - 16));
    }

    struct Memory(Vec<u8>, usize);
    impl Source for Memory {
        fn size(&self) -> u64 {
            self.0.len() as u64
        }
        fn read(&mut self, buf: &mut [u8]) -> Result<(), &'static str> {
            buf.copy_from_slice(&self.0[self.1..][..buf.len()]);
            self.1 += buf.len();
            Ok(())
        }
    }

    /// The weights of one group, straight from the GGUF format's definition.
    fn dequantize(format: u32, b: &[u8]) -> Vec<f32> {
        let d = half(b);
        match format {
            2 => (0..32).map(|i| d * ((b[2 + i % 16] >> (i / 16 * 4) & 15) as f32 - 8.0)).collect(),
            8 => b[2..34].iter().map(|&v| d * v as i8 as f32).collect(),
            6 => {
                let high = u32::from_le_bytes([b[2], b[3], b[4], b[5]]);
                (0..32).map(|i| d * ((b[6 + i % 16] >> (i / 16 * 4) & 15 | (high >> i & 1) as u8 * 16) as f32 - 16.0)).collect()
            }
            _ => {
                let (min, s, q) = (half(&b[2..]), &b[4..16], &b[16..]);
                (0..256)
                    .map(|i| {
                        let g = i / 32;
                        let (f, o) = if g < 4 {
                            (s[g] & 63, s[g + 4] & 63)
                        } else {
                            (s[g + 4] & 15 | (s[g - 4] >> 6) << 4, s[g + 4] >> 4 | (s[g] >> 6) << 4)
                        };
                        let v = q[g / 2 * 32 + i % 32] >> (g % 2 * 4) & 15;
                        d * f as f32 * v as f32 - min * o as f32
                    })
                    .collect()
            }
        }
    }

    #[test]
    fn packed_formats_are_exact() {
        let mut seed = 5u64;
        let mut byte = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as u8
        };
        for (format, values, bytes, cols) in [(2, 32, 18, 128), (6, 32, 22, 384), (12, 256, 144, 768), (8, 32, 34, 256), (6, 32, 22, 96)] {
            let rows = 3;
            let mut raw: Vec<u8> = (0..rows * cols / values * bytes).map(|_| byte()).collect();
            // Keep the half-precision factors small and finite.
            for group in raw.chunks_exact_mut(bytes) {
                group[1] = 0x20 | group[1] & 0x0F;
                if format == 12 {
                    group[3] = 0x20 | group[3] & 0x0F;
                }
            }
            let tensor = Tensor { name: String::new(), cols, rows, format, offset: 0 };
            let mut src = Memory(raw.clone(), 0);
            let m = tensor.matrix(&mut Stream::new(&mut src), rows, cols).unwrap();
            assert_eq!(m.packed.is_some(), cols != 96, "rows of 3 blocks stay 8-bit");
            let want: Vec<f32> = raw.chunks_exact(bytes).flat_map(|g| dequantize(format, g)).collect();
            let mut got = vec![0.0; cols];
            for r in 0..rows {
                m.row(r, &mut got);
                for (i, (g, w)) in got.iter().zip(&want[r * cols..]).enumerate() {
                    // Exact, except that 8-bit Q5_0 holds the same values with a scale of its own.
                    assert!((g - w).abs() <= 1e-6 * w.abs(), "format {format}, row {r}, value {i}: {g} {w}");
                }
            }
        }
    }

    #[test]
    fn k_formats_stay_close() {
        let (mut out, mut scales) = ([0i8; 256], [0.0; 8]);
        let mut b = vec![0u8; 210];
        b[..128].fill(0x5A); // low nibble 10, high nibble 5
        b[192..208].copy_from_slice(&[100, 3, 100, 3, 100, 3, 100, 3, 100, 3, 100, 3, 100, 3, 100, 3]);
        b[208..].copy_from_slice(&0x3C00u16.to_le_bytes());
        q6_k(&b, &mut out, &mut scales);
        for (i, q) in [(0, 10), (16, 10), (64, 5), (200, 5)] {
            let want = (q - 32) as f32 * if i / 16 % 2 == 0 { 100.0 } else { 3.0 };
            let got = out[i] as f32 * scales[i / 32];
            assert!((got - want).abs() < 10.0, "{i}: {got} {want}");
        }
    }
}
