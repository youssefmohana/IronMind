//! Turns text into the model's tokens and back (byte-level BPE with Qwen's rules).

use crate::Error;
use alloc::{vec, vec::Vec};

/// Many strings in one allocation.
#[derive(Default)]
pub struct Strings {
    pub bytes: Vec<u8>,
    ends: Vec<u32>,
}

impl Strings {
    /// Finish the string whose bytes were just appended.
    pub fn end(&mut self) {
        self.ends.push(self.bytes.len() as u32);
    }
    pub fn len(&self) -> usize {
        self.ends.len()
    }
    pub fn get(&self, i: usize) -> &[u8] {
        let start = if i == 0 { 0 } else { self.ends[i - 1] as usize };
        &self.bytes[start..self.ends[i] as usize]
    }
}

const NONE: u32 = u32::MAX;

#[derive(Clone, Copy)]
struct Merge {
    left: u32,
    right: u32,
    rank: u32,
    result: u32,
}

pub struct Tokenizer {
    /// The real bytes of every token.
    tokens: Strings,
    /// Hash table from bytes to token.
    ids: Vec<u32>,
    /// Hash table from a pair of tokens to what they merge into.
    merges: Vec<Merge>,
    single: [u32; 256],
}

fn hash(bytes: &[u8]) -> usize {
    bytes.iter().fold(0xCBF2_9CE4_8422_2325u64, |h, &b| (h ^ b as u64).wrapping_mul(0x100_0000_01B3)) as usize
}

fn hash_pair(a: u32, b: u32) -> usize {
    ((a as u64) << 32 | b as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) as usize >> 20
}

/// GPT-2 vocabularies write each byte as a printable character. This undoes it.
fn real_bytes(written: &[u8], out: &mut Vec<u8>) -> Option<()> {
    for c in core::str::from_utf8(written).ok()?.chars() {
        let c = c as u32;
        out.push(match c {
            33..=126 | 161..=172 | 174..=255 => c as u8,
            256..=288 => (c - 256) as u8,          // 0 to 32
            289..=322 => (c - 289 + 127) as u8,    // 127 to 160
            323 => 173,
            _ => return None,
        });
    }
    Some(())
}

impl Tokenizer {
    pub fn new(written: &Strings, types: &[u32], merges: &Strings) -> Result<Self, Error> {
        let bad = "the model's vocabulary is damaged";
        if written.len() == 0 || types.len() != written.len() {
            return Err(bad);
        }
        let mut tokens = Strings::default();
        tokens.bytes.reserve(written.bytes.len());
        for (i, &kind) in types.iter().enumerate() {
            let start = tokens.bytes.len();
            // Only normal tokens (type 1) use the special spelling.
            if kind != 1 || real_bytes(written.get(i), &mut tokens.bytes).is_none() {
                tokens.bytes.truncate(start);
                tokens.bytes.extend_from_slice(written.get(i));
            }
            tokens.end();
        }

        let slots = (tokens.len() * 2).next_power_of_two();
        let mut ids = vec![NONE; slots];
        for i in 0..tokens.len() {
            let mut at = hash(tokens.get(i)) & (slots - 1);
            while ids[at] != NONE {
                at = (at + 1) & (slots - 1);
            }
            ids[at] = i as u32;
        }
        let empty = Merge { left: NONE, right: NONE, rank: 0, result: 0 };
        let slots = (merges.len() * 2).next_power_of_two();
        let mut t = Tokenizer { tokens, ids, merges: vec![empty; slots], single: [NONE; 256] };
        for b in 0..=255u8 {
            t.single[b as usize] = t.find(&[b]).ok_or(bad)?;
        }

        let mut pair = Vec::new();
        for rank in 0..merges.len() {
            let line = merges.get(rank);
            let space = line.iter().position(|&b| b == b' ').ok_or(bad)?;
            pair.clear();
            real_bytes(&line[..space], &mut pair).ok_or(bad)?;
            let middle = pair.len();
            real_bytes(&line[space + 1..], &mut pair).ok_or(bad)?;
            let (Some(left), Some(right), Some(result)) =
                (t.find(&pair[..middle]), t.find(&pair[middle..]), t.find(&pair))
            else {
                continue; // refers to tokens this vocabulary does not have
            };
            let mut at = hash_pair(left, right) & (slots - 1);
            while t.merges[at].left != NONE {
                at = (at + 1) & (slots - 1);
            }
            t.merges[at] = Merge { left, right, rank: rank as u32, result };
        }
        Ok(t)
    }

    pub fn len(&self) -> usize {
        self.tokens.len()
    }

    /// The token with exactly these bytes.
    pub fn find(&self, bytes: &[u8]) -> Option<u32> {
        let mut at = hash(bytes) & (self.ids.len() - 1);
        while self.ids[at] != NONE {
            if self.tokens.get(self.ids[at] as usize) == bytes {
                return Some(self.ids[at]);
            }
            at = (at + 1) & (self.ids.len() - 1);
        }
        None
    }

    fn merge(&self, left: u32, right: u32) -> Option<&Merge> {
        let mut at = hash_pair(left, right) & (self.merges.len() - 1);
        while self.merges[at].left != NONE {
            let m = &self.merges[at];
            if (m.left, m.right) == (left, right) {
                return Some(m);
            }
            at = (at + 1) & (self.merges.len() - 1);
        }
        None
    }

    pub fn bytes(&self, token: u32) -> &[u8] {
        self.tokens.get(token as usize)
    }

    /// Text that looks like a control token is treated as plain text.
    pub fn encode(&self, text: &str, out: &mut Vec<u32>) {
        let mut rest = text;
        while !rest.is_empty() {
            let (piece, after) = rest.split_at(piece_len(rest));
            rest = after;
            let start = out.len();
            out.extend(piece.bytes().map(|b| self.single[b as usize]));
            // Join the earliest learned pair until none is left.
            while let Some((at, m)) = (start..out.len().saturating_sub(1))
                .filter_map(|i| Some((i, self.merge(out[i], out[i + 1])?)))
                .min_by_key(|(_, m)| m.rank)
            {
                out[at] = m.result;
                out.remove(at + 1);
            }
        }
    }
}

/// Length in bytes of the next piece. Pieces are encoded on their own. This is
/// the pattern from Qwen's tokenizer:
/// 's|'t|'re|'ve|'m|'ll|'d | [^\r\n letter number]? letter+ | number |
/// space? [^space letter number]+ [\r\n]* | space* [\r\n]+ | space+ (?!not space) | space+
fn piece_len(s: &str) -> usize {
    let letter = char::is_alphabetic;
    let number = char::is_numeric;
    let space = char::is_whitespace;
    let newline = |c| c == '\r' || c == '\n';
    let run = |s: &str, f: &dyn Fn(char) -> bool| s.find(|c| !f(c)).unwrap_or(s.len());
    let Some(first) = s.chars().next() else { return 0 };

    if first == '\'' {
        for ending in ["'s", "'t", "'re", "'ve", "'m", "'ll", "'d"] {
            if s.get(..ending.len()).is_some_and(|p| p.eq_ignore_ascii_case(ending)) {
                return ending.len();
            }
        }
    }
    if letter(first) {
        return run(s, &letter);
    }
    let after = &s[first.len_utf8()..];
    if !newline(first) && !number(first) {
        let n = run(after, &letter);
        if n > 0 {
            return first.len_utf8() + n;
        }
    }
    if number(first) {
        return first.len_utf8();
    }
    let other = |c| !space(c) && !letter(c) && !number(c);
    let skip = if first == ' ' { 1 } else { 0 };
    let n = run(&s[skip..], &other);
    if n > 0 {
        let end = skip + n;
        return end + run(&s[end..], &newline);
    }
    // Whitespace up to and including the last line break in it.
    let blank = run(s, &space);
    if let Some(last) = s[..blank].rfind(newline) {
        return last + 1;
    }
    // Leave the last space to the next word.
    if blank < s.len() {
        let last = s[..blank].chars().next_back().map_or(0, char::len_utf8);
        if blank > last {
            return blank - last;
        }
    }
    blank
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pieces(mut s: &str) -> Vec<&str> {
        let mut out = Vec::new();
        while !s.is_empty() {
            let (a, b) = s.split_at(piece_len(s));
            out.push(a);
            s = b;
        }
        out
    }

    #[test]
    fn splits_like_the_original_pattern() {
        assert_eq!(pieces("Hello world, it's 2026!"), ["Hello", " world", ",", " it", "'s", " ", "2", "0", "2", "6", "!"]);
        assert_eq!(pieces("a  b\n\n  c   "), ["a", " ", " b", "\n\n", " ", " c", "   "]);
        assert_eq!(pieces("if x {\n    y();\n}"), ["if", " x", " {\n", "   ", " y", "();\n", "}"]);
        assert_eq!(pieces("I'LL ('quoted')"), ["I", "'LL", " ('", "quoted", "')"]);
        assert_eq!(pieces("\u{e9}t\u{e9} \u{4f60}\u{597d} \u{1f980}"), ["\u{e9}t\u{e9}", " \u{4f60}\u{597d}", " \u{1f980}"]);
        assert_eq!(pieces(" \t\n"), [" \t\n"]);
    }

    #[test]
    fn the_byte_spelling_is_undone() {
        // The printable bytes keep their place, the others follow from 256 on.
        let mut next = 256;
        for b in 0..=255u32 {
            let written = if matches!(b, 33..=126 | 161..=172 | 174..=255) {
                b
            } else {
                next += 1;
                next - 1
            };
            let mut out = Vec::new();
            let mut buf = [0; 4];
            real_bytes(char::from_u32(written).unwrap().encode_utf8(&mut buf).as_bytes(), &mut out).unwrap();
            assert_eq!(out, [b as u8]);
        }
    }
}
