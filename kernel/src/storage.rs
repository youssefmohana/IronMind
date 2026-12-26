//! The system disk and its files. Everything here may wait for the disk.
//!
//! All of it runs as a kernel call (see `sched::kernel_call`), so AI jobs can use
//! it too: the file table stays on the kernel heap, and a job is never stopped
//! while it holds the disk.
//!
//! Every call checks the rights of the task that makes it (`sched::current_user`),
//! and works on that task's held changes if it has some (`sched::current_held`).

use crate::nvme::Nvme;
use crate::sched::{self, kernel_call, Mutex};
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use fs::{Crc, Entry, Error, Fs, Need, Version, ROOT};

enum Storage {
    None,
    /// A disk without a file system that IronMind can use.
    Unusable(Nvme, Error),
    Ready(Fs<Nvme>),
}

static STORAGE: Mutex<Storage> = Mutex::new(Storage::None);

/// Find the disk and open its file system. Never writes to the disk.
pub fn init() -> Result<(), &'static str> {
    if let Some(disk) = Nvme::start()? {
        let state = match Fs::mount(disk) {
            Ok(fs) => Storage::Ready(fs),
            Err((disk, e)) => Storage::Unusable(disk, e),
        };
        STORAGE.with(|s| *s = state);
    }
    Ok(())
}

/// Run `f` if the current task may do `need` to each path.
fn checked<R>(needs: &[(&str, Need)], f: impl FnOnce(&mut Fs<Nvme>) -> Result<R, Error>) -> Result<R, &'static str> {
    let user = sched::current_user();
    with(|fs| {
        for &(path, need) in needs {
            fs.allowed(path, user, need)?;
        }
        f(fs)
    })
}

/// Run `f` on the files as the current task sees them.
fn with<R>(f: impl FnOnce(&mut Fs<Nvme>) -> Result<R, Error>) -> Result<R, &'static str> {
    match sched::current_held() {
        // Once they are accepted or discarded, this fails, and the live files stay as they are.
        Some(id) => live(|fs| fs.within(id, f)),
        None => live(f),
    }
}

/// Run `f` on the live files.
fn live<R>(f: impl FnOnce(&mut Fs<Nvme>) -> Result<R, Error>) -> Result<R, &'static str> {
    kernel_call(|| {
        STORAGE.with(|s| match s {
            Storage::Ready(fs) => {
                fs.spare = crate::memory::kernel_spare();
                f(fs).map_err(Error::message)
            }
            Storage::Unusable(_, e) => Err(e.message()),
            Storage::None => Err("there is no disk"),
        })
    })
}

/// Erase the disk. Only on the user's explicit request.
pub fn format() -> Result<(), &'static str> {
    if sched::current_user() != ROOT || sched::current_held().is_some() {
        return Err(Error::Denied.message());
    }
    kernel_call(|| {
        STORAGE.with(|s| {
            let disk = match core::mem::replace(s, Storage::None) {
                Storage::None => return Err("there is no disk"),
                Storage::Unusable(disk, _) => disk,
                Storage::Ready(fs) => fs.into_disk(),
            };
            match Fs::format(disk) {
                Ok(fs) => *s = Storage::Ready(fs),
                Err((disk, e)) => {
                    *s = Storage::Unusable(disk, e);
                    return Err(e.message());
                }
            }
            Ok(())
        })
    })
}

/// (used, total) bytes.
pub fn usage() -> Result<(u64, u64), &'static str> {
    with(|fs| Ok(fs.usage()))
}

/// Only for kernel tasks: the result lives on the kernel heap.
pub fn list(path: &str) -> Result<Vec<Entry>, &'static str> {
    checked(&[(path, Need::Read)], |fs| fs.list(path))
}

pub fn is_dir(path: &str) -> Result<bool, &'static str> {
    checked(&[(path, Need::Read)], |fs| fs.is_dir(path))
}

/// Identifies the contents of a file.
pub fn version(path: &str) -> Result<Version, &'static str> {
    checked(&[(path, Need::Read)], |fs| fs.version(path))
}

/// Goes up with every change to the disk.
pub fn commits() -> u64 {
    live(|fs| Ok(fs.commits())).unwrap_or(0)
}

/// Size, owner and rights. Needs only to reach the path, like `ls -l`.
pub fn stat(path: &str) -> Result<Entry, &'static str> {
    let parent = path.rsplit_once('/').map_or("/", |(p, _)| if p.is_empty() { "/" } else { p });
    checked(&[(parent, Need::Read)], |fs| fs.stat(path))
}

/// Only for kernel tasks, like `list`. Paths with a leading slash.
pub fn find(folder: &str, wanted: impl FnMut(&str, bool) -> bool) -> Result<Vec<(String, Entry)>, &'static str> {
    let user = sched::current_user();
    with(|fs| fs.find(folder, user, wanted))
}

/// The owner and root may set the rights of everyone else.
pub fn chmod(path: &str, mode: u8) -> Result<(), &'static str> {
    let user = sched::current_user();
    with(|fs| {
        let owner = fs.stat(path)?.owner;
        fs.allowed(path, user, Need::Read)?;
        if user != ROOT && user != owner {
            return Err(Error::Denied);
        }
        fs.chmod(path, mode)
    })
}

/// Only root gives files away.
pub fn chown(path: &str, owner: u16) -> Result<(), &'static str> {
    if sched::current_user() != ROOT {
        return Err(Error::Denied.message());
    }
    with(|fs| fs.chown(path, owner))
}

/// Zeros for a file, or an error where a plain `vec!` would stop the kernel.
fn room(size: u64) -> Result<Vec<u8>, &'static str> {
    let mut buf = Vec::new();
    buf.try_reserve_exact(size as usize).map_err(|_| "there is not enough memory for this file")?;
    buf.resize(size as usize, 0);
    Ok(buf)
}

pub fn size(path: &str) -> Result<u64, &'static str> {
    checked(&[(path, Need::Read)], |fs| fs.size(path))
}

/// Read a whole file into `buf`, which may be larger. Returns the file's size.
pub fn read_into(path: &str, buf: &mut [u8]) -> Result<usize, &'static str> {
    // One step: nobody may change the file between its size and its data.
    checked(&[(path, Need::Read)], |fs| {
        let size = fs.size(path)?;
        if size > buf.len() as u64 {
            return Err(Error::TooLarge);
        }
        fs.read(path, &mut buf[..size as usize])?;
        Ok(size as usize)
    })
}

/// For the kernel's own files, such as the users list: no rights are checked.
pub(crate) fn system_read(path: &str) -> Result<Vec<u8>, &'static str> {
    let size = live(|fs| fs.size(path))?;
    let mut buf = room(size)?;
    live(|fs| fs.read(path, &mut buf))?;
    Ok(buf)
}

/// Writes a root-owned file that only root may read, or makes a folder.
pub(crate) fn system_write(path: &str, data: &[u8]) -> Result<(), &'static str> {
    live(|fs| {
        let new = fs.stat(path).is_err();
        fs.write_as(path, data, ROOT)?;
        if new {
            fs.chmod(path, 0)?;
        }
        Ok(())
    })
}

/// Make `path` a folder of `owner` with `mode` for everyone else, if it is missing.
pub(crate) fn system_folder(path: &str, owner: u16, mode: u8) -> Result<(), &'static str> {
    live(|fs| match fs.stat(path) {
        Ok(e) if e.dir => Ok(()),
        Ok(_) => Err(Error::Exists),
        Err(_) => fs.make_dir_as(path, owner, mode),
    })
}

/// Set a folder's rights, for system folders made by older versions.
pub(crate) fn system_chmod(path: &str, mode: u8) -> Result<(), &'static str> {
    live(|fs| fs.chmod(path, mode))
}

/// Read a whole file of at most `limit` bytes. The memory is the caller's own.
pub fn read(path: &str, limit: usize) -> Result<Vec<u8>, &'static str> {
    let size = size(path)?;
    if size > limit as u64 {
        return Err("the file is too large for this");
    }
    let mut buf = room(size)?;
    with(|fs| {
        // Another task may have changed the file in between.
        if fs.size(path)? != size {
            return Err(Error::NotFound);
        }
        fs.read(path, &mut buf)
    })?;
    Ok(buf)
}

/// A file that is read from start to end, in parts. For files that are too large
/// to keep in memory.
pub struct File {
    path: String,
    version: Version,
    at: u64,
    crc: Crc,
    /// The SHA-256 that `<path>.sha256` pins the file to, and the sum so far.
    pinned: Option<(String, sh::Sha256)>,
}

impl File {
    pub fn open(path: &str) -> Result<Self, &'static str> {
        let version = checked(&[(path, Need::Read)], |fs| fs.version(path))?;
        let pin = alloc::format!("{path}.sha256");
        let pinned = match with(|fs| fs.size(&pin)) {
            Err(_) => None,
            Ok(_) => {
                let text = read(&pin, 4096)?;
                let sum = text.get(..64).filter(|s| s.iter().all(u8::is_ascii_hexdigit));
                let sum = sum.ok_or("the .sha256 file next to it does not start with a SHA-256 sum")?;
                Some((String::from_utf8_lossy(sum).to_ascii_lowercase(), sh::Sha256::new()))
            }
        };
        Ok(File { path: path.into(), version, at: 0, crc: Crc::START, pinned })
    }

    /// Bytes read so far.
    pub fn position(&self) -> u64 {
        self.at
    }
}

impl llm::Source for File {
    fn size(&self) -> u64 {
        self.version.size
    }
    /// Every part but the last must be whole blocks. The last one fails if the
    /// file turns out to be damaged.
    fn read(&mut self, buf: &mut [u8]) -> Result<(), &'static str> {
        with(|fs| fs.read_at(&self.path, self.version, self.at, buf))?;
        self.at += buf.len() as u64;
        add_on_all_cores(&mut self.crc, buf);
        if let Some((_, sum)) = &mut self.pinned {
            sum.add(buf);
        }
        if self.at == self.version.size {
            if !self.version.matches(self.crc) {
                return Err(Error::Corrupt.message());
            }
            if let Some((want, sum)) = self.pinned.take() {
                if sum.finish() != want {
                    return Err("the file is not the one its .sha256 file pins");
                }
            }
        }
        Ok(())
    }
}

/// A new file belongs to the writer, and everyone else may read it.
pub fn write(path: &str, data: &[u8]) -> Result<(), &'static str> {
    let user = sched::current_user();
    checked(&[(path, Need::Change)], |fs| fs.write_as(path, data, user))
}
pub fn make_dir(path: &str) -> Result<(), &'static str> {
    let user = sched::current_user();
    checked(&[(path, Need::Create)], |fs| fs.make_dir_as(path, user, fs::READ))
}
pub fn remove(path: &str) -> Result<(), &'static str> {
    checked(&[(path, Need::Remove)], |fs| fs.remove(path))
}
pub fn rename(from: &str, to: &str) -> Result<(), &'static str> {
    checked(&[(from, Need::Remove), (to, Need::Create)], |fs| fs.rename(from, to))
}

// ---- Held changes, see the `fs` crate

/// Start holding changes for the current user. The caller decides who works in them.
pub fn hold(name: &str) -> Result<u32, &'static str> {
    if sched::current_held().is_some() {
        return Err("changes are held already");
    }
    let user = sched::current_user();
    live(|fs| fs.hold(name, user))
}

/// Run `f` if held changes `id` belong to the current user, who is not working in
/// held changes: nothing accepts its own work.
fn judged<R>(id: u32, f: impl FnOnce(&mut Fs<Nvme>, u16) -> Result<R, Error>) -> Result<R, &'static str> {
    if sched::current_held().is_some() {
        return Err("not from inside held changes");
    }
    let user = sched::current_user();
    live(|fs| {
        let owner = fs.held().iter().find(|h| h.id == id).ok_or(Error::NotHeld)?.owner;
        if user != ROOT && user != owner {
            return Err(Error::Denied);
        }
        f(fs, user)
    })
}

/// What the current user may accept.
pub fn held() -> Result<Vec<fs::HeldInfo>, &'static str> {
    let user = sched::current_user();
    live(|fs| Ok(fs.held().into_iter().filter(|h| user == ROOT || h.owner == user).collect()))
}

pub fn changes(id: u32) -> Result<Vec<fs::Change>, &'static str> {
    judged(id, |fs, _| fs.changes(id))
}

/// A file as held changes have it, or as it was when they began. On the kernel heap.
pub fn read_held(id: u32, before: bool, path: &str, limit: usize) -> Result<Vec<u8>, &'static str> {
    judged(id, |fs, _| {
        let size = |e: &Option<Entry>| e.as_ref().map_or(0, |e| e.size);
        let c = fs.changes(id)?.into_iter().find(|c| c.path == path.trim_start_matches('/')).ok_or(Error::NotFound)?;
        if size(if before { &c.before } else { &c.after }) > limit as u64 {
            return Err(Error::TooLarge);
        }
        if before {
            return fs.read_before(id, path);
        }
        fs.within(id, |fs| {
            let mut buf = vec![0; fs.size(path)? as usize];
            fs.read(path, &mut buf)?;
            Ok(buf)
        })
    })
}

/// Make held changes real: all or none.
pub fn accept(id: u32) -> Result<usize, String> {
    if let Some(job) = sched::job_holding(id) {
        return Err(alloc::format!("job {job} still works on them"));
    }
    let done = judged(id, |fs, user| Ok(fs.accept(id, user)))?;
    done.map_err(|no| match (no.why, no.path.as_str()) {
        (Error::Exists, path) => alloc::format!("/{path} was changed by somebody else meanwhile; nothing was accepted. To go on without it: discard {id} /{path}"),
        (why, "") => why.message().into(),
        (why, path) => alloc::format!("/{path}: {}; nothing was accepted", why.message()),
    })
}

/// Drop held changes, or only those at and below `path`.
pub fn discard(id: u32, path: Option<&str>) -> Result<(), &'static str> {
    judged(id, |fs, _| fs.discard(id, path))
}

/// The work in them is over: drop them if nothing changed. Returns how much did.
pub(crate) fn settle(id: u32) -> Result<usize, &'static str> {
    live(|fs| {
        let n = fs.held().iter().find(|h| h.id == id).ok_or(Error::NotHeld)?.changes;
        if n == 0 {
            fs.discard(id, None)?;
        }
        Ok(n)
    })
}

/// Checksum `data` in 256 KB pieces on every core, then combine the pieces.
fn add_on_all_cores(crc: &mut Crc, data: &[u8]) {
    const PIECE: usize = 256 << 10;
    let mut parts = vec![0u32; data.len().div_ceil(PIECE)];
    ai::parallel::for_pieces(&mut parts, 1, |i, out| out[0] = fs::crc32(&data[i * PIECE..][..PIECE.min(data.len() - i * PIECE)]));
    for (part, piece) in parts.into_iter().zip(data.chunks(PIECE)) {
        crc.append(part, piece.len() as u64);
    }
}
