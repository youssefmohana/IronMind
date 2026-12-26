//! The files of an app. It sees only the folders `Host::folders` names, at the names
//! given there, and no path leads out of them. What `Host` writes the kernel holds
//! until the app's user accepts it.
//!
//! An open file is a copy in memory, inside the app's budget, and goes back when the
//! app closes it, asks for that, or ends.
// shortcut: two openings of one file do not see each other's changes until they are
// written, and the last one wins. Share the copy when an app needs that.

use crate::Host;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// Why something with files did not work, with WASI's numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum Fault {
    Denied = 2,
    NotOpen = 8,
    /// It pointed outside of its memory.
    Pointer = 21,
    Exists = 20,
    TooLarge = 22,
    Invalid = 28,
    Broken = 29,
    IsFolder = 31,
    NotFound = 44,
    NoMemory = 48,
    Full = 51,
    NoSuchCall = 52,
    NotFolder = 54,
    NotEmpty = 55,
    NotSupported = 58,
    /// The path leads out of the folder it starts from.
    Outside = 76,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    pub dir: bool,
    pub size: u64,
}

enum Open {
    Folder(String),
    File { path: String, data: Vec<u8>, at: usize, append: bool, reads: bool, writes: bool, changed: bool },
}

/// What `path_open` was asked for.
#[derive(Clone, Copy, Default)]
pub struct How {
    pub create: bool,
    pub folder: bool,
    pub new: bool,
    pub empty: bool,
    pub append: bool,
    pub reads: bool,
    pub writes: bool,
}

/// The first number after input, output and errors.
const FIRST: usize = 3;
const MOST: usize = 64;
const LONGEST: usize = 512;

pub struct Files {
    /// By number, from `FIRST` on. The shared folders come first.
    open: Vec<Option<Open>>,
    /// What the app calls the shared folders.
    names: Vec<String>,
    /// Bytes that open files may still take.
    room: usize,
}

impl Files {
    /// `folders` are (what the app calls it, its path).
    pub fn new(folders: Vec<(String, String)>, room: usize) -> Self {
        let (names, paths): (Vec<_>, Vec<_>) = folders.into_iter().unzip();
        Files { open: paths.into_iter().map(|f| Some(Open::Folder(f))).collect(), names, room }
    }

    fn get(&mut self, fd: i32) -> Result<&mut Open, Fault> {
        let i = usize::try_from(fd).ok().and_then(|n| n.checked_sub(FIRST)).ok_or(Fault::NotOpen)?;
        self.open.get_mut(i).and_then(Option::as_mut).ok_or(Fault::NotOpen)
    }

    /// The name of a shared folder, for `fd_prestat_get`.
    pub fn shared(&self, fd: i32) -> Result<&str, Fault> {
        let i = usize::try_from(fd).ok().and_then(|n| n.checked_sub(FIRST));
        i.and_then(|i| self.names.get(i)).map(String::as_str).ok_or(Fault::NotOpen)
    }

    /// The full path of `path`, which starts from the open folder `fd` and stays in it.
    pub fn path(&mut self, fd: i32, path: &[u8]) -> Result<String, Fault> {
        let Open::Folder(folder) = self.get(fd)? else { return Err(Fault::NotFolder) };
        let path = core::str::from_utf8(path).map_err(|_| Fault::Invalid)?;
        if path.len() > LONGEST || path.contains('\0') {
            return Err(Fault::Invalid);
        }
        if path.starts_with('/') {
            return Err(Fault::Outside);
        }
        let mut parts: Vec<&str> = Vec::new();
        for p in path.split('/') {
            match p {
                "" | "." => {}
                ".." => drop(parts.pop().ok_or(Fault::Outside)?),
                p => parts.push(p),
            }
        }
        let folder = folder.trim_end_matches('/');
        Ok(if parts.is_empty() { format!("{folder}/") } else { format!("{folder}/{}", parts.join("/")) })
    }

    pub fn open(&mut self, host: &mut dyn Host, fd: i32, path: &[u8], how: How) -> Result<i32, Fault> {
        let path = self.path(fd, path)?;
        let there = match host.stat(&path) {
            Ok(i) => Some(i),
            Err(Fault::NotFound) => None,
            Err(e) => return Err(e),
        };
        let new = match there {
            Some(_) if how.create && how.new => return Err(Fault::Exists),
            Some(i) if i.dir && (how.writes || how.empty) => return Err(Fault::IsFolder),
            Some(i) if i.dir => Open::Folder(path),
            Some(_) if how.folder => return Err(Fault::NotFolder),
            None if !how.create || how.folder => return Err(Fault::NotFound),
            there => {
                let size = there.map_or(0, |i| i.size);
                let keep = size > 0 && !how.empty;
                if keep && size > self.room as u64 {
                    return Err(Fault::NoMemory);
                }
                let data = if keep { host.read(&path, self.room)? } else { Vec::new() };
                // A file made or emptied is so at once: it may be all the app wants.
                if there_changes(size, keep, how) {
                    host.save(&path, &[])?;
                }
                Open::File { path, data, at: 0, append: how.append, reads: how.reads, writes: how.writes, changed: false }
            }
        };
        let i = match self.open.iter().position(Option::is_none) {
            Some(i) => i,
            None if self.open.len() >= MOST => return Err(Fault::NoMemory),
            None => {
                self.open.push(None);
                self.open.len() - 1
            }
        };
        if let Open::File { data, .. } = &new {
            self.room -= data.len();
        }
        self.open[i] = Some(new);
        Ok((i + FIRST) as i32)
    }

    pub fn close(&mut self, host: &mut dyn Host, fd: i32) -> Result<(), Fault> {
        if self.shared(fd).is_ok() {
            return Err(Fault::Denied);
        }
        let done = self.sync(host, fd);
        if done == Err(Fault::NotOpen) {
            return done;
        }
        if let Open::File { data, .. } = self.get(fd)? {
            self.room += data.len();
        }
        self.open[fd as usize - FIRST] = None;
        done
    }

    /// Write a file back, if the app changed it.
    pub fn sync(&mut self, host: &mut dyn Host, fd: i32) -> Result<(), Fault> {
        if let Open::File { path, data, changed: changed @ true, .. } = self.get(fd)? {
            host.save(path, data)?;
            *changed = false;
        }
        Ok(())
    }

    /// The app ends. Returns the first file that could not be written.
    pub fn end(&mut self, host: &mut dyn Host) -> Result<(), String> {
        for i in 0..self.open.len() {
            if let Err(e) = self.sync(host, (i + FIRST) as i32) {
                if let Some(Open::File { path, .. }) = &self.open[i] {
                    return Err(format!("{path} was not written: {e:?}"));
                }
            }
        }
        Ok(())
    }

    /// Copy from the file into `to`, from `from` or from where the last reading ended.
    pub fn read(&mut self, fd: i32, to: &mut [u8], from: Option<u64>) -> Result<usize, Fault> {
        match self.get(fd)? {
            Open::Folder(_) => Err(Fault::IsFolder),
            Open::File { reads: false, .. } => Err(Fault::NotOpen),
            Open::File { data, at, .. } => {
                let start = from.map_or(*at, |f| f.min(data.len() as u64) as usize).min(data.len());
                let n = to.len().min(data.len() - start);
                to[..n].copy_from_slice(&data[start..start + n]);
                if from.is_none() {
                    *at += n;
                }
                Ok(n)
            }
        }
    }

    pub fn write(&mut self, fd: i32, bytes: &[u8], from: Option<u64>) -> Result<usize, Fault> {
        let room = self.room;
        let grown = match self.get(fd)? {
            Open::Folder(_) => return Err(Fault::IsFolder),
            Open::File { writes: false, .. } => return Err(Fault::NotOpen),
            Open::File { data, at, append, changed, .. } => {
                let start = match from {
                    Some(f) => usize::try_from(f).map_err(|_| Fault::TooLarge)?,
                    None if *append => data.len(),
                    None => *at,
                };
                let end = start.checked_add(bytes.len()).ok_or(Fault::TooLarge)?;
                let more = end.saturating_sub(data.len());
                if more > room {
                    return Err(Fault::Full);
                }
                if more > 0 {
                    data.try_reserve(more).map_err(|_| Fault::Full)?;
                    data.resize(end, 0);
                }
                data[start..end].copy_from_slice(bytes);
                *changed |= !bytes.is_empty();
                if from.is_none() {
                    *at = end;
                }
                more
            }
        };
        self.room -= grown;
        Ok(bytes.len())
    }

    /// Go to `offset` from the start (0), from here (1) or from the end (2).
    pub fn seek(&mut self, fd: i32, offset: i64, whence: i32) -> Result<u64, Fault> {
        let Open::File { data, at, .. } = self.get(fd)? else { return Err(Fault::IsFolder) };
        let base = match whence {
            0 => 0,
            1 => *at as i64,
            2 => data.len() as i64,
            _ => return Err(Fault::Invalid),
        };
        let to = base.checked_add(offset).filter(|&n| n >= 0).ok_or(Fault::Invalid)?;
        *at = usize::try_from(to).map_err(|_| Fault::Invalid)?;
        Ok(to as u64)
    }

    pub fn resize(&mut self, fd: i32, size: u64) -> Result<(), Fault> {
        let room = self.room;
        let Open::File { data, writes: true, changed, .. } = self.get(fd)? else { return Err(Fault::Invalid) };
        let (old, size) = (data.len(), usize::try_from(size).map_err(|_| Fault::TooLarge)?);
        if size > old {
            if size - old > room {
                return Err(Fault::Full);
            }
            data.try_reserve(size - old).map_err(|_| Fault::Full)?;
        }
        data.resize(size, 0);
        *changed = true;
        self.room = room + old - size;
        Ok(())
    }

    /// What is open there: whether it is a folder, and the size.
    pub fn stat(&mut self, fd: i32) -> Result<(bool, u64), Fault> {
        Ok(match self.get(fd)? {
            Open::Folder(_) => (true, 0),
            Open::File { data, .. } => (false, data.len() as u64),
        })
    }

    pub fn list(&mut self, host: &mut dyn Host, fd: i32) -> Result<Vec<Item>, Fault> {
        let Open::Folder(f) = self.get(fd)? else { return Err(Fault::NotFolder) };
        host.list(f)
    }
}

/// Whether opening alone changes the file: it is made, or emptied.
fn there_changes(size: u64, keep: bool, how: How) -> bool {
    (how.create && size == 0 || how.empty) && !keep
}
