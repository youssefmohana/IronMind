//! The IronMind file system.
//!
//! Changes never overwrite live data. File contents go to free blocks, then the
//! whole file table ("catalog") is written to the spare one of two areas, and
//! only then does a new superblock make both take effect. If power fails at any
//! moment, the next start finds either the old state or the new one.
//!
//! Layout in 4096-byte blocks: two superblocks, two catalog areas, file data.
//! Generation N of the state uses superblock and area N % 2.
//! Every structure and every file carries a checksum.
//!
//! Every file and folder has an owner and rights for everyone else (see
//! `Fs::allowed`). The owner may always read and write, and root may do anything.
//!
//! Changes can be held (see `held`): they work on a second file table over the
//! same blocks, and take effect together, in one commit, or not at all.

#![cfg_attr(not(test), no_std)]
extern crate alloc;

use alloc::collections::BTreeMap;
use alloc::string::{String, ToString};
use alloc::{vec, vec::Vec};

mod held;
pub use held::{Change, HeldInfo, Refused};

pub const BLOCK: usize = 4096;
const MAGIC: &[u8; 8] = b"RUSTOSFS";
/// Version 2 added owners and rights. Version 1 disks are read as all root's,
/// readable by everyone, and written as version 2 from the first change on.
const VERSION: u32 = 2;
const SUPERBLOCK: usize = 56;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Disk,
    NotFormatted,
    Corrupt,
    ReadOnly,
    NotFound,
    Exists,
    IsDirectory,
    NotDirectory,
    NotEmpty,
    BadName,
    NoSpace,
    TooManyFiles,
    /// See `Fs::spare`.
    NoMemory,
    TooSmall,
    Denied,
    /// These held changes were accepted or discarded, or never were.
    NotHeld,
    TooManyHeld,
    TooLarge,
}

impl Error {
    pub fn message(self) -> &'static str {
        match self {
            Error::Disk => "the disk reported an error",
            Error::NotFormatted => "the disk has no IronMind file system",
            Error::Corrupt => "data on the disk is damaged",
            Error::ReadOnly => "a disk write failed earlier, restart before writing again",
            Error::NotFound => "no such file or folder",
            Error::Exists => "that name is already in use",
            Error::IsDirectory => "that is a folder",
            Error::NotDirectory => "the parent folder does not exist",
            Error::NotEmpty => "the folder is not empty",
            Error::BadName => "that is not a valid name",
            Error::NoSpace => "the disk is full",
            Error::TooManyFiles => "too many files for this disk",
            Error::NoMemory => "too little memory is left for that many files",
            Error::TooSmall => "the disk is too small",
            Error::Denied => "permission denied",
            Error::NotHeld => "there are no such held changes",
            Error::TooManyHeld => "too many changes are held, accept or discard some first",
            Error::TooLarge => "the file is too large for this",
        }
    }
}

pub type Result<T> = core::result::Result<T, Error>;

/// A disk addressed in 4096-byte blocks. Buffers are whole blocks.
pub trait Disk {
    fn blocks(&self) -> u64;
    fn read(&mut self, block: u64, buf: &mut [u8]) -> Result<()>;
    fn write(&mut self, block: u64, buf: &[u8]) -> Result<()>;
    /// Returns once everything written so far would survive a power cut.
    fn flush(&mut self) -> Result<()>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Extent {
    start: u64,
    len: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Node {
    dir: bool,
    size: u64,
    crc: u32,
    extents: Vec<Extent>,
    owner: u16,
    mode: u8,
}

pub const ROOT: u16 = 0;
/// Rights of everyone but the owner.
pub const READ: u8 = 1;
pub const WRITE: u8 = 2;

/// What a task wants to do with a path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    /// Read a file or list a folder.
    Read,
    /// Change an existing file's contents.
    Change,
    /// Make a new file or folder at the path.
    Create,
    /// Delete or move away what is at the path.
    Remove,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub dir: bool,
    pub size: u64,
    pub owner: u16,
    pub mode: u8,
}

/// Identifies the contents of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Version {
    pub size: u64,
    crc: u32,
}

impl Version {
    /// Whether the data that went through `crc` is the whole, undamaged file.
    pub fn matches(&self, crc: Crc) -> bool {
        self.crc == !crc.0
    }
}

pub struct Fs<D: Disk> {
    disk: D,
    blocks: u64,
    generation: u64,
    /// Full path, without a leading slash, to its node.
    nodes: BTreeMap<String, Node>,
    /// Unused data blocks, in order.
    free: Vec<Extent>,
    /// Set when a failed write leaves it unclear what the disk holds.
    read_only: bool,
    held: Vec<held::Held>,
    last_held: u32,
    /// `nodes` is the table of held changes: nothing is committed.
    holding: bool,
    /// Bytes of memory that file tables may still take. Whoever has little of it says so
    /// before each use, and a change that needs more is refused.
    pub spare: usize,
}

/// Memory for a file in a table besides its path and extents: its entry, in tree nodes
/// that are half full, and what the allocator adds.
const PER_FILE: usize = 192;
/// Memory per file, in all tables together, that stays free for lists of files.
const PER_LISTED: usize = 256;

fn weight(nodes: &BTreeMap<String, Node>) -> usize {
    nodes.iter().map(|(p, n)| PER_FILE + p.len() + n.extents.len() * size_of::<Extent>()).sum()
}

/// Blocks in each of the two catalog areas.
fn catalog_blocks(blocks: u64) -> u64 {
    (blocks / 256).clamp(4, 2048)
}

fn data_start(blocks: u64) -> u64 {
    2 + 2 * catalog_blocks(blocks)
}

impl<D: Disk> Fs<D> {
    /// Erase the disk and create an empty file system.
    pub fn format(mut disk: D) -> core::result::Result<Self, (D, Error)> {
        let blocks = disk.blocks();
        if blocks < 64 {
            return Err((disk, Error::TooSmall));
        }
        // Wipe both superblocks first, so that no earlier state can come back.
        let wiped = disk.write(0, &[0; 2 * BLOCK]).and_then(|_| disk.flush());
        if let Err(e) = wiped {
            return Err((disk, e));
        }
        let mut fs = Fs { disk, blocks, generation: 0, nodes: BTreeMap::new(), free: Vec::new(), read_only: false, held: Vec::new(), last_held: 0, holding: false, spare: usize::MAX };
        match fs.commit() {
            Ok(()) => Ok(fs),
            Err(e) => Err((fs.disk, e)),
        }
    }

    /// Open the newest intact state on the disk. Never writes.
    pub fn mount(mut disk: D) -> core::result::Result<Self, (D, Error)> {
        match Self::load(&mut disk) {
            Ok((blocks, generation, nodes, free)) => {
                Ok(Fs { disk, blocks, generation, nodes, free, read_only: false, held: Vec::new(), last_held: 0, holding: false, spare: usize::MAX })
            }
            Err(e) => Err((disk, e)),
        }
    }

    #[allow(clippy::type_complexity)]
    fn load(disk: &mut D) -> Result<(u64, u64, BTreeMap<String, Node>, Vec<Extent>)> {
        if disk.blocks() < 64 {
            return Err(Error::NotFormatted);
        }
        let mut supers = Vec::new();
        let mut seen = false;
        for slot in 0..2 {
            let mut b = vec![0; BLOCK];
            disk.read(slot, &mut b)?;
            seen |= b[..8] == *MAGIC;
            if let Some(s) = Superblock::parse(&b) {
                if s.generation % 2 == slot && s.blocks >= 64 && s.blocks <= disk.blocks() {
                    supers.push(s);
                }
            }
        }
        supers.sort_by_key(|s| core::cmp::Reverse(s.generation));
        for s in &supers {
            let area = catalog_blocks(s.blocks);
            if s.catalog_len > area * BLOCK as u64 {
                continue;
            }
            let mut bytes = vec![0; (s.catalog_len as usize).next_multiple_of(BLOCK)];
            disk.read(2 + (s.generation % 2) * area, &mut bytes)?;
            bytes.truncate(s.catalog_len as usize);
            if crc32(&bytes) != s.catalog_crc {
                continue;
            }
            if let Some(nodes) = parse_catalog(&bytes, s.version) {
                if let Some(free) = free_space(&nodes, s.blocks) {
                    return Ok((s.blocks, s.generation, nodes, free));
                }
            }
        }
        Err(if seen { Error::Corrupt } else { Error::NotFormatted })
    }

    pub fn into_disk(self) -> D {
        self.disk
    }

    /// Goes up with every change that reaches the disk, those to held changes too.
    pub fn commits(&self) -> u64 {
        self.generation
    }

    /// (used, total) bytes for file contents.
    pub fn usage(&self) -> (u64, u64) {
        let total = self.blocks - data_start(self.blocks);
        let free: u64 = self.free.iter().map(|e| e.len).sum();
        ((total - free) * BLOCK as u64, total * BLOCK as u64)
    }

    pub fn is_dir(&self, path: &str) -> Result<bool> {
        let path = clean(path)?;
        Ok(path.is_empty() || self.nodes.get(&path).ok_or(Error::NotFound)?.dir)
    }

    pub fn size(&self, path: &str) -> Result<u64> {
        Ok(self.file(path)?.size)
    }

    /// Folders first, then files, each by name.
    pub fn list(&self, path: &str) -> Result<Vec<Entry>> {
        let path = clean(path)?;
        if !path.is_empty() && !self.nodes.get(&path).ok_or(Error::NotFound)?.dir {
            return Err(Error::NotDirectory);
        }
        let prefix = if path.is_empty() { path } else { path + "/" };
        let (mut list, mut taken) = (Vec::new(), 0);
        for (p, n) in self.nodes.range(prefix.clone()..).take_while(|(p, _)| p.starts_with(&prefix)) {
            let name = &p[prefix.len()..];
            if !name.contains('/') {
                self.lists(&mut taken, name.len())?;
                list.push(Entry { name: name.to_string(), dir: n.dir, size: n.size, owner: n.owner, mode: n.mode });
            }
        }
        list.sort_by_key(|e| !e.dir);
        Ok(list)
    }

    /// What `list` would say about one path. The top folder is root's.
    pub fn stat(&self, path: &str) -> Result<Entry> {
        let path = clean(path)?;
        if path.is_empty() {
            return Ok(Entry { name: String::new(), dir: true, size: 0, owner: ROOT, mode: READ });
        }
        let n = self.nodes.get(&path).ok_or(Error::NotFound)?;
        let name = path.rsplit('/').next().unwrap_or("").to_string();
        Ok(Entry { name, dir: n.dir, size: n.size, owner: n.owner, mode: n.mode })
    }

    /// (owner, rights) of a clean path; the top folder is root's and readable.
    fn rights(&self, path: &str) -> Option<(u16, u8)> {
        if path.is_empty() {
            return Some((ROOT, READ));
        }
        self.nodes.get(path).map(|n| (n.owner, n.mode))
    }

    fn may(&self, path: &str, user: u16, right: u8) -> bool {
        self.rights(path).is_some_and(|(owner, mode)| user == ROOT || owner == user || mode & right != 0)
    }

    /// Whether `user` may reach `path`: read every folder above it.
    fn reaches(&self, path: &str, user: u16) -> bool {
        user == ROOT || path.match_indices('/').all(|(i, _)| self.may(&path[..i], user, READ)) && self.may("", user, READ)
    }

    /// Whether `user` may do `need` to `path`. A missing path is `NotFound`
    /// only for those who may look for it, `Denied` for the others.
    pub fn allowed(&self, path: &str, user: u16, need: Need) -> Result<()> {
        if user == ROOT {
            return Ok(());
        }
        let path = clean(path)?;
        if !self.reaches(&path, user) {
            return Err(Error::Denied);
        }
        let parent = path.rsplit_once('/').map_or("", |(p, _)| p);
        let ok = match need {
            Need::Read => self.may(&path, user, READ) || self.rights(&path).is_none(),
            Need::Change => self.may(&path, user, WRITE) || self.rights(&path).is_none() && self.may(parent, user, WRITE),
            Need::Create => !path.is_empty() && self.may(parent, user, WRITE),
            // In a folder that others may write, only an entry's owner or the
            // folder's may take it away.
            Need::Remove => {
                !path.is_empty()
                    && self.may(parent, user, WRITE)
                    && (self.rights(&path).is_none_or(|(o, _)| o == user) || self.rights(parent).is_some_and(|(o, _)| o == user))
            }
        };
        if ok {
            Ok(())
        } else {
            Err(Error::Denied)
        }
    }

    /// Set the rights of everyone but the owner (`READ`, `WRITE`).
    pub fn chmod(&mut self, path: &str, mode: u8) -> Result<()> {
        let path = clean(path)?;
        self.nodes.get(&path).ok_or(Error::NotFound)?;
        self.change(|nodes| nodes.get_mut(&path).map_or((), |n| n.mode = mode & (READ | WRITE)))
    }

    pub fn chown(&mut self, path: &str, owner: u16) -> Result<()> {
        let path = clean(path)?;
        self.nodes.get(&path).ok_or(Error::NotFound)?;
        self.change(|nodes| nodes.get_mut(&path).map_or((), |n| n.owner = owner))
    }

    /// Paths under `folder` (absolute, with a leading slash) whose name passes
    /// `wanted`, in order, leaving out what `user` may not reach. All in memory:
    /// the file table is sorted by path, so a folder's contents are one range.
    pub fn find(&self, folder: &str, user: u16, mut wanted: impl FnMut(&str, bool) -> bool) -> Result<Vec<(String, Entry)>> {
        let folder = clean(folder)?;
        if !self.reaches(&folder, user) || !self.may(&folder, user, READ) || !self.is_dir(&folder)? {
            return Err(if self.is_dir(&folder)? { Error::Denied } else { Error::NotDirectory });
        }
        let prefix = if folder.is_empty() { folder } else { folder + "/" };
        let (mut out, mut taken) = (Vec::new(), 0);
        // A folder the user may not read, whose contents are skipped.
        let mut closed: Option<String> = None;
        for (p, n) in self.nodes.range(prefix.clone()..).take_while(|(p, _)| p.starts_with(&prefix)) {
            if closed.as_ref().is_some_and(|c| p.len() > c.len() && p.starts_with(c.as_str()) && p.as_bytes()[c.len()] == b'/') {
                continue;
            }
            closed = None;
            let name = p.rsplit('/').next().unwrap_or("");
            if wanted(name, n.dir) {
                self.lists(&mut taken, p.len() + name.len())?;
                let e = Entry { name: name.to_string(), dir: n.dir, size: n.size, owner: n.owner, mode: n.mode };
                out.push((alloc::format!("/{p}"), e));
            }
            if n.dir && !(user == ROOT || n.owner == user || n.mode & READ != 0) {
                closed = Some(p.clone());
            }
        }
        Ok(out)
    }

    /// The current contents of a file, for reading it in parts.
    pub fn version(&self, path: &str) -> Result<Version> {
        let node = self.file(path)?;
        Ok(Version { size: node.size, crc: node.crc })
    }

    /// Read part of a file. `at` must be a multiple of `BLOCK`. Fails if the file
    /// has changed. The caller checks the contents, see `Version::matches`.
    pub fn read_at(&mut self, path: &str, version: Version, at: u64, buf: &mut [u8]) -> Result<()> {
        if self.version(path)? != version {
            return Err(Error::NotFound);
        }
        let end = at.checked_add(buf.len() as u64);
        assert!(at % BLOCK as u64 == 0 && end.is_some_and(|e| e <= version.size), "not a part of the file");
        let extents = self.file(path)?.extents.clone();
        self.read_blocks(&extents, at / BLOCK as u64, buf)
    }

    /// Read a whole file and verify its checksum. `buf` must have its exact size.
    pub fn read(&mut self, path: &str, buf: &mut [u8]) -> Result<()> {
        let node = self.file(path)?.clone();
        assert_eq!(buf.len() as u64, node.size, "buffer does not match the file size");
        self.read_blocks(&node.extents, 0, buf)?;
        if crc32(buf) == node.crc {
            Ok(())
        } else {
            Err(Error::Corrupt)
        }
    }

    /// Fill `buf` from a file's blocks, leaving out the first `skip`.
    fn read_blocks(&mut self, extents: &[Extent], mut skip: u64, buf: &mut [u8]) -> Result<()> {
        let mut rest = buf;
        for e in extents {
            let left_out = skip.min(e.len);
            skip -= left_out;
            let e = Extent { start: e.start + left_out, len: e.len - left_out };
            let here = rest.len().min(e.len as usize * BLOCK);
            let (part, after) = rest.split_at_mut(here);
            let whole = here / BLOCK * BLOCK;
            let (full, tail) = part.split_at_mut(whole);
            if !full.is_empty() {
                self.disk.read(e.start, full)?;
            }
            if !tail.is_empty() {
                let mut block = [0; BLOCK];
                self.disk.read(e.start + (whole / BLOCK) as u64, &mut block)?;
                tail.copy_from_slice(&block[..tail.len()]);
            }
            rest = after;
        }
        Ok(())
    }

    /// Create a file, or replace its contents.
    pub fn write(&mut self, path: &str, data: &[u8]) -> Result<()> {
        self.write_as(path, data, ROOT)
    }

    /// Like `write`. A new file belongs to `owner` and everyone may read it; an
    /// existing one keeps its owner and rights.
    pub fn write_as(&mut self, path: &str, data: &[u8], owner: u16) -> Result<()> {
        let path = self.new_path(path)?;
        if self.nodes.get(&path).is_some_and(|n| n.dir) {
            return Err(Error::IsDirectory);
        }
        self.check_writable()?;
        self.has_room(&path)?;
        let extents = self.allocate_here(data.len().div_ceil(BLOCK) as u64)?;
        let mut rest = data;
        for e in &extents {
            let (part, after) = rest.split_at(rest.len().min(e.len as usize * BLOCK));
            let whole = part.len() / BLOCK * BLOCK;
            if whole > 0 {
                self.disk.write(e.start, &part[..whole])?;
            }
            if whole < part.len() {
                let mut block = [0; BLOCK];
                block[..part.len() - whole].copy_from_slice(&part[whole..]);
                self.disk.write(e.start + (whole / BLOCK) as u64, &block)?;
            }
            rest = after;
        }
        let (owner, mode) = self.nodes.get(&path).map_or((owner, READ), |n| (n.owner, n.mode));
        let node = Node { dir: false, size: data.len() as u64, crc: crc32(data), extents, owner, mode };
        self.change(|nodes| {
            nodes.insert(path, node);
        })
    }

    pub fn make_dir(&mut self, path: &str) -> Result<()> {
        self.make_dir_as(path, ROOT, READ)
    }

    pub fn make_dir_as(&mut self, path: &str, owner: u16, mode: u8) -> Result<()> {
        let path = self.new_path(path)?;
        if self.nodes.contains_key(&path) {
            return Err(Error::Exists);
        }
        self.has_room(&path)?;
        self.change(|nodes| {
            nodes.insert(path, Node { dir: true, size: 0, crc: 0, extents: Vec::new(), owner, mode });
        })
    }

    /// Delete a file or an empty folder.
    pub fn remove(&mut self, path: &str) -> Result<()> {
        let path = clean(path)?;
        let inside = path.clone() + "/";
        let holds = || self.nodes.range(inside.clone()..).next().is_some_and(|(p, _)| p.starts_with(&inside));
        if self.nodes.get(&path).ok_or(Error::NotFound)?.dir && holds() {
            return Err(Error::NotEmpty);
        }
        self.change(|nodes| {
            nodes.remove(&path);
        })
    }

    /// Move or rename a file, or a folder with everything in it.
    pub fn rename(&mut self, from: &str, to: &str) -> Result<()> {
        let from = clean(from)?;
        if !self.nodes.contains_key(&from) {
            return Err(Error::NotFound);
        }
        let to = self.new_path(to)?;
        if self.nodes.contains_key(&to) {
            return Err(Error::Exists);
        }
        let inside = from.clone() + "/";
        if to.starts_with(&inside) {
            return Err(Error::BadName);
        }
        self.change(|nodes| {
            let moving: Vec<String> =
                nodes.keys().filter(|p| **p == from || p.starts_with(&inside)).cloned().collect();
            for old in moving {
                if let Some(node) = nodes.remove(&old) {
                    nodes.insert(to.clone() + &old[from.len()..], node);
                }
            }
        })
    }

    fn file(&self, path: &str) -> Result<&Node> {
        let path = clean(path)?;
        if path.is_empty() {
            return Err(Error::IsDirectory);
        }
        let node = self.nodes.get(&path).ok_or(Error::NotFound)?;
        if node.dir {
            return Err(Error::IsDirectory);
        }
        Ok(node)
    }

    /// Check a path that is about to be created: its parent must be a folder.
    fn new_path(&self, path: &str) -> Result<String> {
        let path = clean(path)?;
        if path.is_empty() {
            return Err(Error::BadName);
        }
        if let Some((parent, _)) = path.rsplit_once('/') {
            if !self.nodes.get(parent).is_some_and(|n| n.dir) {
                return Err(Error::NotDirectory);
            }
        }
        Ok(path)
    }

    fn check_writable(&self) -> Result<()> {
        if self.read_only {
            Err(Error::ReadOnly)
        } else {
            Ok(())
        }
    }

    /// Choose free blocks. They only become used when a change that refers to
    /// them is committed.
    fn allocate(&self, mut count: u64) -> Result<Vec<Extent>> {
        if count == 0 {
            return Ok(Vec::new());
        }
        if let Some(e) = self.free.iter().find(|e| e.len >= count) {
            return Ok(vec![Extent { start: e.start, len: count }]);
        }
        let mut by_size = self.free.clone();
        by_size.sort_by_key(|e| core::cmp::Reverse(e.len));
        let mut out = Vec::new();
        for e in by_size {
            let len = e.len.min(count);
            out.push(Extent { start: e.start, len });
            count -= len;
            if count == 0 {
                return Ok(out);
            }
        }
        Err(Error::NoSpace)
    }

    /// Is there memory for `more` bytes, with enough left to work with all tables?
    fn fits(&self, more: usize) -> Result<()> {
        let files = self.held.iter().map(|h| h.files()).sum::<usize>() + self.nodes.len();
        if files.saturating_mul(PER_LISTED).saturating_add(more) > self.spare { Err(Error::NoMemory) } else { Ok(()) }
    }

    /// Count one more line of a list, with `names` bytes of names in it. A list may take a
    /// quarter of what is left, as whoever asked makes something of it.
    pub(crate) fn lists(&self, taken: &mut usize, names: usize) -> Result<()> {
        *taken += PER_LISTED + names;
        if *taken > self.spare / 4 { Err(Error::NoMemory) } else { Ok(()) }
    }

    /// Is there memory for a file at `path`? Refuses while deleting still works.
    fn has_room(&self, path: &str) -> Result<()> {
        // A held change copies nothing until it is accepted.
        let copies = if self.holding { 0 } else { 4 * weight(&self.nodes) };
        self.fits(copies + PER_FILE + path.len())
    }

    /// Apply a change in memory and on disk, or not at all.
    fn change(&mut self, f: impl FnOnce(&mut BTreeMap<String, Node>)) -> Result<()> {
        self.check_writable()?;
        if self.holding {
            f(&mut self.nodes);
            return Ok(());
        }
        // This copy, and the catalog as it goes to the disk.
        self.fits(2 * weight(&self.nodes))?;
        let before = self.nodes.clone();
        f(&mut self.nodes);
        let result = self.commit();
        if result.is_err() {
            self.nodes = before;
        }
        result
    }

    fn commit(&mut self) -> Result<()> {
        let mut bytes = write_catalog(&self.nodes);
        let area = catalog_blocks(self.blocks);
        if bytes.len() as u64 > area * BLOCK as u64 {
            return Err(Error::TooManyFiles);
        }
        let generation = self.generation + 1;
        let slot = generation % 2;
        let superblock = Superblock {
            version: VERSION,
            generation,
            blocks: self.blocks,
            catalog_len: bytes.len() as u64,
            catalog_crc: crc32(&bytes),
        };
        let free = self.unused().ok_or(Error::Corrupt)?;
        bytes.resize(bytes.len().next_multiple_of(BLOCK), 0);
        self.disk.write(2 + slot * area, &bytes)?;
        self.disk.flush()?;
        // From here on, an error leaves it open which state the disk holds.
        let done = self.disk.write(slot, &superblock.to_block()).and_then(|_| self.disk.flush());
        if done.is_err() {
            self.read_only = true;
            return done;
        }
        self.generation = generation;
        self.free = free;
        Ok(())
    }
}

/// Normalise a path: no leading, trailing or double slashes. The top is "".
fn clean(path: &str) -> Result<String> {
    let mut out = String::new();
    for part in path.split('/').filter(|p| !p.is_empty()) {
        if part == "." || part == ".." || part.len() > 255 || part.chars().any(char::is_control) {
            return Err(Error::BadName);
        }
        if !out.is_empty() {
            out.push('/');
        }
        out.push_str(part);
    }
    if out.len() > 4096 {
        return Err(Error::BadName);
    }
    Ok(out)
}

struct Superblock {
    version: u32,
    generation: u64,
    blocks: u64,
    catalog_len: u64,
    catalog_crc: u32,
}

impl Superblock {
    fn to_block(&self) -> [u8; BLOCK] {
        self.to_block_as(self.version)
    }

    fn to_block_as(&self, version: u32) -> [u8; BLOCK] {
        let mut b = [0; BLOCK];
        b[..8].copy_from_slice(MAGIC);
        b[8..12].copy_from_slice(&version.to_le_bytes());
        b[16..24].copy_from_slice(&self.generation.to_le_bytes());
        b[24..32].copy_from_slice(&self.blocks.to_le_bytes());
        b[32..40].copy_from_slice(&self.catalog_len.to_le_bytes());
        b[40..44].copy_from_slice(&self.catalog_crc.to_le_bytes());
        let crc = crc32(&b[..SUPERBLOCK - 4]);
        b[SUPERBLOCK - 4..SUPERBLOCK].copy_from_slice(&crc.to_le_bytes());
        b
    }

    fn parse(b: &[u8]) -> Option<Self> {
        let mut r = Reader(b);
        let version = if r.take(8)? == MAGIC { r.u32()? } else { 0 };
        if !(1..=VERSION).contains(&version) || crc32(&b[..SUPERBLOCK - 4]) != Reader(&b[SUPERBLOCK - 4..]).u32()? {
            return None;
        }
        r.u32()?;
        Some(Superblock { version, generation: r.u64()?, blocks: r.u64()?, catalog_len: r.u64()?, catalog_crc: r.u32()? })
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if n > self.0.len() {
            return None;
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Some(a)
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
}

fn write_catalog(nodes: &BTreeMap<String, Node>) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend((nodes.len() as u32).to_le_bytes());
    for (path, n) in nodes {
        out.extend((path.len() as u16).to_le_bytes());
        out.extend(path.as_bytes());
        out.push(n.dir as u8);
        out.extend(n.size.to_le_bytes());
        out.extend(n.crc.to_le_bytes());
        out.extend(n.owner.to_le_bytes());
        out.push(n.mode);
        out.extend((n.extents.len() as u32).to_le_bytes());
        for e in &n.extents {
            out.extend(e.start.to_le_bytes());
            out.extend(e.len.to_le_bytes());
        }
    }
    out
}

fn parse_catalog(bytes: &[u8], version: u32) -> Option<BTreeMap<String, Node>> {
    let mut r = Reader(bytes);
    let mut nodes = BTreeMap::new();
    for _ in 0..r.u32()? {
        let len = r.u16()? as usize;
        let path = core::str::from_utf8(r.take(len)?).ok()?.to_string();
        let (dir, size, crc) = (r.u8()? != 0, r.u64()?, r.u32()?);
        let (owner, mode) = if version >= 2 { (r.u16()?, r.u8()?) } else { (ROOT, READ) };
        let mut extents = Vec::new();
        let mut room = 0u64;
        for _ in 0..r.u32()? {
            let e = Extent { start: r.u64()?, len: r.u64()? };
            room = room.checked_add(e.len)?;
            extents.push(e);
        }
        if room != size.div_ceil(BLOCK as u64) {
            return None;
        }
        nodes.insert(path, Node { dir, size, crc, extents, owner, mode });
    }
    Some(nodes)
}

/// The gaps between used blocks. `None` if files overlap or leave the data area.
fn free_space(nodes: &BTreeMap<String, Node>, blocks: u64) -> Option<Vec<Extent>> {
    free_between(nodes.values().flat_map(|n| n.extents.iter().copied()).collect(), blocks)
}

/// What lies between `used`, or `None` if two of them overlap.
fn free_between(mut used: Vec<Extent>, blocks: u64) -> Option<Vec<Extent>> {
    used.sort_by_key(|e| e.start);
    let mut free = Vec::new();
    let mut at = data_start(blocks);
    for e in used {
        if e.start < at || e.len == 0 {
            return None;
        }
        if e.start > at {
            free.push(Extent { start: at, len: e.start - at });
        }
        at = e.start.checked_add(e.len)?;
    }
    if at > blocks {
        return None;
    }
    if at < blocks {
        free.push(Extent { start: at, len: blocks - at });
    }
    Some(free)
}

const CRC_TABLE: [u32; 256] = {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 == 1 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            k += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
};

/// For 8 bytes at a time: `CRC_TABLES[k]` gives a byte's effect `k` bytes later.
const CRC_TABLES: [[u32; 256]; 8] = {
    let mut tables = [CRC_TABLE; 8];
    let mut k = 1;
    while k < 8 {
        let mut i = 0;
        while i < 256 {
            let c = tables[k - 1][i];
            tables[k][i] = (c >> 8) ^ CRC_TABLE[(c & 255) as usize];
            i += 1;
        }
        k += 1;
    }
    tables
};

/// A checksum built up in parts.
#[derive(Clone, Copy)]
pub struct Crc(u32);

impl Crc {
    pub const START: Crc = Crc(!0);
    pub fn add(&mut self, data: &[u8]) {
        let (folded, done) = fold::fold(data, self.0);
        let data = &data[done..];
        let t = &CRC_TABLES;
        let mut c = folded;
        let mut eights = data.chunks_exact(8);
        for b in &mut eights {
            let low = c ^ u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            let high = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
            let byte = |v: u32, n: u32| (v >> (8 * n) & 255) as usize;
            c = t[7][byte(low, 0)] ^ t[6][byte(low, 1)] ^ t[5][byte(low, 2)] ^ t[4][byte(low, 3)]
                ^ t[3][byte(high, 0)] ^ t[2][byte(high, 1)] ^ t[1][byte(high, 2)] ^ t[0][byte(high, 3)];
        }
        self.0 = eights.remainder().iter().fold(c, |c, &b| CRC_TABLE[((c ^ b as u32) & 255) as usize] ^ (c >> 8));
    }
}

impl Crc {
    /// Add `len` more bytes whose own `crc32` is `part`, worked out elsewhere,
    /// such as on another core: the checksum is the same as adding the bytes.
    pub fn append(&mut self, part: u32, len: u64) {
        self.0 = !(mul_mod(x_pow_8n(len), !self.0) ^ part);
    }
}

/// a * b modulo the CRC-32 polynomial, in its reversed bit order (zlib's multmodp).
const fn mul_mod(a: u32, mut b: u32) -> u32 {
    let (mut m, mut p) = (1u32 << 31, 0);
    while m != 0 {
        if a & m != 0 {
            p ^= b;
        }
        m >>= 1;
        b = if b & 1 != 0 { b >> 1 ^ 0xEDB8_8320 } else { b >> 1 };
    }
    p
}

/// x^(8n) modulo the polynomial: what appending n zero bytes multiplies by.
fn x_pow_8n(mut n: u64) -> u32 {
    // x^(2^k) for k = 3, 4, ...: x^8, x^16, ...
    let mut square = mul_mod(mul_mod(1 << 30, 1 << 30), mul_mod(1 << 30, 1 << 30));
    square = mul_mod(square, square);
    let mut p = 1 << 31;
    while n != 0 {
        if n & 1 != 0 {
            p = mul_mod(square, p);
        }
        square = mul_mod(square, square);
        n >>= 1;
    }
    p
}

pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = Crc::START;
    crc.add(data);
    !crc.0
}

mod fold;

#[cfg(test)]
mod tests;
