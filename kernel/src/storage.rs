//! The system disk and its files. Everything here may wait for the disk.
//!
//! All of it runs as a kernel call (see `sched::kernel_call`), so AI jobs can use
//! it too: the file table stays on the kernel heap, and a job is never stopped
//! while it holds the disk.
//!
//! Every call checks the rights of the task that makes it (`sched::current_user`).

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

fn with<R>(f: impl FnOnce(&mut Fs<Nvme>) -> Result<R, Error>) -> Result<R, &'static str> {
    kernel_call(|| {
        STORAGE.with(|s| match s {
            Storage::Ready(fs) => f(fs).map_err(Error::message),
            Storage::Unusable(_, e) => Err(e.message()),
            Storage::None => Err("there is no disk"),
        })
    })
}

/// Erase the disk. Only on the user's explicit request.
pub fn format() -> Result<(), &'static str> {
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

/// For the kernel's own files, such as the users list: no rights are checked.
pub(crate) fn system_read(path: &str) -> Result<Vec<u8>, &'static str> {
    let size = with(|fs| fs.size(path))?;
    let mut buf = vec![0; size as usize];
    with(|fs| fs.read(path, &mut buf))?;
    Ok(buf)
}

/// Writes a root-owned file that only root may read, or makes a folder.
pub(crate) fn system_write(path: &str, data: &[u8]) -> Result<(), &'static str> {
    with(|fs| {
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
    with(|fs| match fs.stat(path) {
        Ok(e) if e.dir => Ok(()),
        Ok(_) => Err(Error::Exists),
        Err(_) => fs.make_dir_as(path, owner, mode),
    })
}

/// Set a folder's rights, for system folders made by older versions.
pub(crate) fn system_chmod(path: &str, mode: u8) -> Result<(), &'static str> {
    with(|fs| fs.chmod(path, mode))
}

/// Read a whole file of at most `limit` bytes. The memory is the caller's own.
pub fn read(path: &str, limit: usize) -> Result<Vec<u8>, &'static str> {
    let size = checked(&[(path, Need::Read)], |fs| fs.size(path))?;
    if size > limit as u64 {
        return Err("the file is too large for this");
    }
    let mut buf = vec![0; size as usize];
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

    /// Read what the reader left, so that the checksum and any pin are always checked.
    pub fn finish(&mut self) -> Result<(), &'static str> {
        let mut buf = vec![0; 256 << 10];
        while self.at < self.version.size {
            let n = ((self.version.size - self.at) as usize).min(buf.len());
            llm::Source::read(self, &mut buf[..n])?;
        }
        Ok(())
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

/// Checksum `data` in 256 KB pieces on every core, then combine the pieces.
fn add_on_all_cores(crc: &mut Crc, data: &[u8]) {
    const PIECE: usize = 256 << 10;
    let mut parts = vec![0u32; data.len().div_ceil(PIECE)];
    ai::parallel::for_pieces(&mut parts, 1, |i, out| out[0] = fs::crc32(&data[i * PIECE..][..PIECE.min(data.len() - i * PIECE)]));
    for (part, piece) in parts.into_iter().zip(data.chunks(PIECE)) {
        crc.append(part, piece.len() as u64);
    }
}
