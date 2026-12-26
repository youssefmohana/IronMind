//! The files Git keeps: objects, alone or in packs, trees, commits and the index.
//! Only their formats; `sh/src/git.rs` has the commands. SHA-1 repositories.

use crate::deflate::{unzlib, zlib};
use crate::Sha1;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

pub type Id = [u8; 20];
/// Largest object that is read, and longest row of changes on changes in a pack.
pub const MAX_OBJECT: usize = 32 << 20;
const MAX_CHAIN: usize = 4096;
const DAMAGED: &str = "a file of the repository is damaged";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Commit = 1,
    Tree,
    Blob,
    Tag,
}

impl Kind {
    const ALL: [Kind; 4] = [Kind::Commit, Kind::Tree, Kind::Blob, Kind::Tag];
    pub fn name(self) -> &'static str {
        ["commit", "tree", "blob", "tag"][self as usize - 1]
    }
}

pub type Object = (Kind, Vec<u8>);

pub fn hex(id: &[u8]) -> String {
    id.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

pub fn unhex(s: &str) -> Option<Id> {
    let b = s.as_bytes();
    let digit = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    if b.len() != 40 {
        return None;
    }
    let mut out = [0; 20];
    for (o, p) in out.iter_mut().zip(b.chunks_exact(2)) {
        *o = digit(p[0])? << 4 | digit(p[1])?;
    }
    Some(out)
}

fn header(kind: Kind, len: usize) -> String {
    format!("{} {len}\0", kind.name())
}

/// The name of an object.
pub fn name(kind: Kind, data: &[u8]) -> Id {
    Sha1::of(&[header(kind, data.len()).as_bytes(), data])
}

/// An object as a file of its own.
pub fn loose(kind: Kind, data: &[u8]) -> Vec<u8> {
    zlib(&[header(kind, data.len()).as_bytes(), data].concat())
}

pub fn read_loose(file: &[u8]) -> Result<Object, &'static str> {
    let (mut all, _) = unzlib(file, MAX_OBJECT)?;
    let end = all.iter().take(32).position(|b| *b == 0).ok_or(DAMAGED)?;
    let head = core::str::from_utf8(&all[..end]).map_err(|_| DAMAGED)?;
    let (kind, len) = head.split_once(' ').ok_or(DAMAGED)?;
    let kind = Kind::ALL.into_iter().find(|k| k.name() == kind).ok_or(DAMAGED)?;
    if len.parse() != Ok(all.len() - end - 1) {
        return Err(DAMAGED);
    }
    all.drain(..=end);
    Ok((kind, all))
}

/// Objects in one file, with its index (version 2).
pub struct Pack {
    pub index: Vec<u8>,
    pub data: Vec<u8>,
}

fn u32_at(b: &[u8], at: usize) -> Option<usize> {
    b.get(at..at + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
}

impl Pack {
    fn count(&self) -> Option<usize> {
        self.index.starts_with(b"\xFFtOc\0\0\0\x02").then(|| u32_at(&self.index, 8 + 255 * 4)).flatten()
    }

    /// All names that begin like `id`, up to two.
    pub fn like(&self, id: &str) -> Vec<Id> {
        let count = self.count().unwrap_or(0);
        let names = self.index.get(1032..).unwrap_or(&[]).chunks_exact(20).take(count);
        names.filter(|n| hex(n).starts_with(id)).take(2).filter_map(|n| n.try_into().ok()).collect()
    }

    /// Where an object lies in `data`.
    pub fn find(&self, id: &Id) -> Option<usize> {
        let count = self.count()?;
        let first = id[0] as usize;
        let mut low = if first == 0 { 0 } else { u32_at(&self.index, 8 + (first - 1) * 4)? };
        let mut high = u32_at(&self.index, 8 + first * 4)?.min(count);
        while low < high {
            let middle = (low + high) / 2;
            let at = 1032 + middle * 20;
            match self.index.get(at..at + 20)?.cmp(&id[..]) {
                core::cmp::Ordering::Less => low = middle + 1,
                core::cmp::Ordering::Greater => high = middle,
                core::cmp::Ordering::Equal => {
                    let at = u32_at(&self.index, 1032 + count * 24 + middle * 4)?;
                    // Packs of over 2 GB do not fit in memory anyway.
                    return (at < 1 << 31).then_some(at);
                }
            }
        }
        None
    }

    /// The object at `at`. `other` finds a base that is not in this pack.
    pub fn read(&self, mut at: usize, other: &mut dyn FnMut(&Id) -> Option<Object>) -> Result<Object, &'static str> {
        let mut changes: Vec<Vec<u8>> = Vec::new();
        let (kind, mut data) = loop {
            if changes.len() > MAX_CHAIN {
                return Err(DAMAGED);
            }
            let start = at;
            let byte = |at: &mut usize| {
                *at += 1;
                self.data.get(*at - 1).copied().ok_or(DAMAGED)
            };
            let mut b = byte(&mut at)?;
            let kind = b >> 4 & 7;
            // The size follows in 7 bits each; unpacking finds it by itself.
            while b & 128 != 0 {
                b = byte(&mut at)?;
            }
            let unpack = |at: usize| Ok::<_, &'static str>(unzlib(self.data.get(at..).ok_or(DAMAGED)?, MAX_OBJECT)?.0);
            match kind {
                1..=4 => break (Kind::ALL[kind as usize - 1], unpack(at)?),
                6 => {
                    let mut b = byte(&mut at)?;
                    let mut back = (b & 127) as usize;
                    while b & 128 != 0 {
                        b = byte(&mut at)?;
                        back = (back + 1).checked_mul(128).ok_or(DAMAGED)? | (b & 127) as usize;
                    }
                    changes.push(unpack(at)?);
                    // Always further to the front, so this ends.
                    at = start.checked_sub(back).filter(|_| back > 0).ok_or(DAMAGED)?;
                }
                7 => {
                    let base: Id = self.data.get(at..at + 20).and_then(|b| b.try_into().ok()).ok_or(DAMAGED)?;
                    changes.push(unpack(at + 20)?);
                    match self.find(&base) {
                        Some(b) => at = b,
                        None => break other(&base).ok_or(DAMAGED)?,
                    }
                }
                _ => return Err(DAMAGED),
            }
        };
        for c in changes.iter().rev() {
            data = apply(&data, c).ok_or(DAMAGED)?;
        }
        Ok((kind, data))
    }
}

/// A new text from an old one and a list of "copy that part" and "add these bytes".
pub fn apply(base: &[u8], change: &[u8]) -> Option<Vec<u8>> {
    let mut at = 0;
    let mut byte = || {
        at += 1;
        change.get(at - 1).copied()
    };
    let mut size = || {
        let (mut n, mut shift) = (0usize, 0);
        loop {
            let b = byte()?;
            n |= ((b & 127) as usize).checked_shl(shift)?;
            shift += 7;
            if b & 128 == 0 {
                return Some(n);
            }
        }
    };
    let (from, to) = (size()?, size()?);
    if from != base.len() || to > MAX_OBJECT {
        return None;
    }
    let mut out = Vec::with_capacity(to);
    while at < change.len() {
        let op = change[at];
        at += 1;
        if op & 128 == 0 {
            out.extend_from_slice(change.get(at..at + op as usize).filter(|p| !p.is_empty())?);
            at += op as usize;
        } else {
            let mut n = [0usize; 7];
            for (i, n) in n.iter_mut().enumerate() {
                if op >> i & 1 == 1 {
                    *n = *change.get(at)? as usize;
                    at += 1;
                }
            }
            let start = n[0] | n[1] << 8 | n[2] << 16 | n[3] << 24;
            let len = n[4] | n[5] << 8 | n[6] << 16;
            out.extend_from_slice(base.get(start..start + if len == 0 { 1 << 16 } else { len })?);
        }
        if out.len() > to {
            return None;
        }
    }
    (out.len() == to).then_some(out)
}

pub const FOLDER: u32 = 0o40000;
pub const FILE: u32 = 0o100644;

/// (mode, name, id) of each entry of a tree.
pub fn tree(data: &[u8]) -> Result<Vec<(u32, String, Id)>, &'static str> {
    let (mut rest, mut out) = (data, Vec::new());
    while !rest.is_empty() {
        let end = rest.iter().position(|b| *b == 0).ok_or(DAMAGED)?;
        let head = core::str::from_utf8(&rest[..end]).map_err(|_| "a name in the repository is not UTF-8")?;
        let (mode, name) = head.split_once(' ').ok_or(DAMAGED)?;
        let id = rest.get(end + 1..end + 21).and_then(|b| b.try_into().ok()).ok_or(DAMAGED)?;
        out.push((u32::from_str_radix(mode, 8).map_err(|_| DAMAGED)?, name.into(), id));
        rest = &rest[end + 21..];
    }
    Ok(out)
}

/// The objects for the folders of a sorted list of (path, mode, id): each folder's
/// tree, the root's last.
pub fn trees(files: &[(String, u32, Id)]) -> Vec<(Id, Vec<u8>)> {
    // For each open folder its depth's name and what is in it so far.
    let mut open: Vec<(String, Vec<u8>)> = [(String::new(), Vec::new())].into();
    let mut out = Vec::new();
    let add = |into: &mut Vec<u8>, mode: u32, name: &str, id: &Id| {
        into.extend_from_slice(format!("{mode:o} {name}\0").as_bytes());
        into.extend_from_slice(id);
    };
    let mut close = |open: &mut Vec<(String, Vec<u8>)>| {
        let Some((name, data)) = open.pop() else { return };
        let id = self::name(Kind::Tree, &data);
        if let Some((_, parent)) = open.last_mut() {
            add(parent, FOLDER, &name, &id);
        }
        out.push((id, data));
    };
    for (path, mode, id) in files {
        let mut parts: Vec<&str> = path.split('/').collect();
        let name = parts.pop().unwrap_or("");
        let same = open[1..].iter().zip(&parts).take_while(|(o, p)| o.0 == **p).count();
        while open.len() > same + 1 {
            close(&mut open);
        }
        open.extend(parts[same..].iter().map(|p| (String::from(*p), Vec::new())));
        if let Some((_, data)) = open.last_mut() {
            add(data, *mode, name, id);
        }
    }
    while !open.is_empty() {
        close(&mut open);
    }
    out
}

/// A folder sorts as if its name ended in "/", which is also the order of full paths.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Staged {
    pub path: String,
    pub mode: u32,
    pub id: Id,
    pub size: u32,
}

/// The index, versions 2 and 3. What this system does not know in it is left out.
pub fn index(data: &[u8]) -> Result<Vec<Staged>, &'static str> {
    let (body, sum) = data.split_last_chunk::<20>().ok_or(DAMAGED)?;
    if Sha1::of(&[body]) != *sum || !body.starts_with(b"DIRC\0\0\0") {
        return Err(DAMAGED);
    }
    if !matches!(body.get(7), Some(2 | 3)) {
        return Err("the index has a version IronMind does not know; on a PC: git update-index --index-version 2");
    }
    let count = u32_at(body, 8).ok_or(DAMAGED)?;
    let (mut at, mut out) = (12, Vec::new());
    for _ in 0..count {
        let e = body.get(at..).filter(|e| e.len() >= 62).ok_or(DAMAGED)?;
        let flags = u16::from_be_bytes([e[60], e[61]]);
        if flags >> 12 & 3 != 0 {
            return Err("a merge is not finished in this repository; finish it on a PC");
        }
        let from = if flags & 0x4000 != 0 { 64 } else { 62 };
        let len = e.get(from..).and_then(|n| n.iter().position(|b| *b == 0)).ok_or(DAMAGED)?;
        let path = core::str::from_utf8(&e[from..from + len]).map_err(|_| "a name in the repository is not UTF-8")?;
        let id = e[40..60].try_into().map_err(|_| DAMAGED)?;
        out.push(Staged { path: path.into(), mode: u32_at(e, 24).ok_or(DAMAGED)? as u32, id, size: u32_at(e, 36).ok_or(DAMAGED)? as u32 });
        at += (from + len + 8) / 8 * 8;
    }
    Ok(out)
}

pub fn write_index(list: &[Staged]) -> Vec<u8> {
    let mut out = b"DIRC\0\0\0\x02".to_vec();
    out.extend((list.len() as u32).to_be_bytes());
    for s in list {
        let start = out.len();
        // No times: another Git compares the content once and fills them in.
        out.extend([0; 24]);
        out.extend(s.mode.to_be_bytes());
        out.extend([0; 8]);
        out.extend(s.size.to_be_bytes());
        out.extend(s.id);
        out.extend((s.path.len().min(0xFFF) as u16).to_be_bytes());
        out.extend(s.path.as_bytes());
        let len = (out.len() - start + 8) / 8 * 8;
        out.resize(start + len, 0);
    }
    let sum = Sha1::of(&[&out]);
    out.extend(sum);
    out
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Commit {
    pub tree: Id,
    pub parents: Vec<Id>,
    /// Name, address, seconds since 1970 and the time zone.
    pub author: String,
    pub text: String,
}

pub fn commit(data: &[u8]) -> Result<Commit, &'static str> {
    let all = String::from_utf8_lossy(data);
    let (head, text) = all.split_once("\n\n").unwrap_or((&all, ""));
    let mut c = Commit { text: text.into(), ..Commit::default() };
    for line in head.lines() {
        match line.split_once(' ') {
            Some(("tree", id)) => c.tree = unhex(id).ok_or(DAMAGED)?,
            Some(("parent", id)) => c.parents.push(unhex(id).ok_or(DAMAGED)?),
            Some(("author", who)) => c.author = who.into(),
            _ => {}
        }
    }
    Ok(c)
}

pub fn write_commit(c: &Commit) -> Vec<u8> {
    let mut out = format!("tree {}\n", hex(&c.tree));
    for p in &c.parents {
        let _ = writeln!(out, "parent {}", hex(p));
    }
    let _ = write!(out, "author {}\ncommitter {}\n\n{}", c.author, c.author, c.text);
    out.into_bytes()
}
