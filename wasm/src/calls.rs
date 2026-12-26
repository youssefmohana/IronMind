//! The calls an app can make: WASI's, and IronMind's own for windows (`ui`), the
//! network and the model (`iron`). Every pointer and length comes from the app and is
//! checked; a bad one is an error number for the app, never a problem for the kernel.

use crate::files::{Fault, How, Item};
use crate::{State, MODULE};
use alloc::string::String;
use wasmi::{errors::LinkerError, Caller, Error, Extern, Linker};

/// The most one fd_write passes on; the app is told how much went, as POSIX allows.
pub(crate) const MAX_WRITE: usize = 64 << 10;
/// The most pieces one reading or writing may name.
const MAX_PIECES: i32 = 1024;

// Kinds of files.
const DEVICE: u8 = 2;
const FOLDER: u8 = 3;
const FILE: u8 = 4;

/// The app's memory, or None if it exports none.
fn memory<'a>(caller: &'a mut Caller<'_, State>) -> Option<(&'a mut [u8], &'a mut State)> {
    let m = caller.get_export("memory").and_then(Extern::into_memory)?;
    Some(m.data_and_store_mut(caller))
}

/// `len` bytes at `at`, if they lie within `mem`.
fn at(mem: &mut [u8], at: i32, len: usize) -> Result<&mut [u8], Fault> {
    let start = at as u32 as usize;
    start.checked_add(len).and_then(|end| mem.get_mut(start..end)).ok_or(Fault::Pointer)
}

fn put(mem: &mut [u8], to: i32, bytes: &[u8]) -> Result<(), Fault> {
    at(mem, to, bytes.len())?.copy_from_slice(bytes);
    Ok(())
}

fn put_u32(mem: &mut [u8], to: i32, v: u32) -> Result<(), Fault> {
    put(mem, to, &v.to_le_bytes())
}

fn get_u32(mem: &mut [u8], from: i32) -> Result<u32, Fault> {
    Ok(at(mem, from, 4)?.iter().rev().fold(0, |n, &b| n << 8 | b as u32))
}

fn after(p: i32, n: i32) -> Result<i32, Fault> {
    p.checked_add(n).ok_or(Fault::Pointer)
}

/// Piece `i` of a list of (pointer, length).
fn piece(mem: &mut [u8], list: i32, i: i32) -> Result<&mut [u8], Fault> {
    let from = after(list, i * 8)?;
    let (ptr, len) = (get_u32(mem, from)?, get_u32(mem, after(from, 4)?)?);
    at(mem, ptr as i32, len as usize)
}

fn pieces(count: i32) -> Result<core::ops::Range<i32>, Fault> {
    if (0..=MAX_PIECES).contains(&count) { Ok(0..count) } else { Err(Fault::Invalid) }
}

/// Copies an answer into the app's buffer and returns its whole length, or a
/// negative error number.
fn answer(mem: &mut [u8], to: i32, room: i32, bytes: &[u8]) -> Result<i32, Fault> {
    let n = bytes.len().min(room as u32 as usize);
    put(mem, to, &bytes[..n])?;
    i32::try_from(bytes.len()).map_err(|_| Fault::TooLarge)
}

fn text(mem: &mut [u8], from: i32, len: i32) -> Result<String, Fault> {
    let bytes = at(mem, from, len as u32 as usize)?;
    core::str::from_utf8(bytes).map(String::from).map_err(|_| Fault::Invalid)
}

/// The path at `ptr`, from the open folder `fd`.
fn path(mem: &mut [u8], s: &mut State, fd: i32, ptr: i32, len: i32) -> Result<String, Fault> {
    s.files.path(fd, at(mem, ptr, len as u32 as usize)?)
}

fn put_stat(mem: &mut [u8], to: i32, kind: u8, size: u64) -> Result<(), Fault> {
    let room = at(mem, to, 64)?;
    room.fill(0);
    room[16] = kind;
    room[24] = 1; // one name
    room[32..40].copy_from_slice(&size.to_le_bytes());
    Ok(())
}

/// Defines calls. Each body has the app's memory and state, and gives `Ok` or a
/// `Fault`, which goes to the app as WASI's number and to the inspector.
macro_rules! calls {
    ($l:ident, $module:expr, $($name:literal => |$mem:ident, $s:ident $(, $a:ident: $t:ty)*| $body:expr;)*) => {$(
        $l.func_wrap($module, $name, |mut c: Caller<'_, State>, $($a: $t),*| -> i32 {
            let Some(($mem, state)) = memory(&mut c) else { return Fault::Pointer as i32 };
            let result: Result<(), Fault> = (|| {
                let $s = &mut *state;
                $body
            })();
            state.host.called($name, result.err());
            result.err().map_or(0, |f| f as i32)
        })?;
    )*};
}

/// The same for calls that answer with a length, or a negative number.
macro_rules! asks {
    ($l:ident, $module:expr, $($name:literal => |$mem:ident, $s:ident $(, $a:ident: $t:ty)*| $body:expr;)*) => {$(
        $l.func_wrap($module, $name, |mut c: Caller<'_, State>, $($a: $t),*| -> i32 {
            let Some(($mem, state)) = memory(&mut c) else { return -(Fault::Pointer as i32) };
            let result: Result<i32, Fault> = (|| {
                let $s = &mut *state;
                $body
            })();
            state.host.called($name, result.err());
            result.unwrap_or_else(|f| -(f as i32))
        })?;
    )*};
}

pub(crate) fn define(l: &mut Linker<State>) -> Result<(), LinkerError> {
    l.func_wrap(MODULE, "proc_exit", |_: Caller<'_, State>, code: i32| -> Result<(), Error> { Err(Error::i32_exit(code)) })?;
    arguments_and_time(l)?;
    open_files(l)?;
    paths(l)?;
    asks! { l, "ui",
        "show" => |mem, s, list: i32, len: i32| s.host.show(at(mem, list, len as u32 as usize)?).map(|_| 0);
        "wait" => |mem, s, buf: i32, room: i32, ms: i32| {
            let event = s.host.wait(ms);
            answer(mem, buf, room, &event)
        };
    }
    asks! { l, "iron",
        "get" => |mem, s, url: i32, len: i32, buf: i32, room: i32| {
            let url = text(mem, url, len)?;
            let data = s.host.get(&url)?;
            answer(mem, buf, room, &data)
        };
        "ask" => |mem, s, question: i32, len: i32, buf: i32, room: i32| {
            let question = text(mem, question, len)?;
            let words = s.host.ask(&question)?;
            answer(mem, buf, room, words.as_bytes())
        };
    }
    Ok(())
}

fn arguments_and_time(l: &mut Linker<State>) -> Result<(), LinkerError> {
    calls! { l, MODULE,
        "args_sizes_get" => |mem, s, count: i32, size: i32| {
            put_u32(mem, count, s.args.len() as u32)?;
            put_u32(mem, size, s.args.iter().map(|a| a.len() + 1).sum::<usize>() as u32)
        };
        "args_get" => |mem, s, list: i32, buf: i32| {
            let mut to = buf;
            for (i, a) in s.args.iter().enumerate() {
                put_u32(mem, after(list, 4 * i as i32)?, to as u32)?;
                put(mem, to, a.as_bytes())?;
                to = after(to, a.len() as i32)?;
                put(mem, to, &[0])?;
                to = after(to, 1)?;
            }
            Ok(())
        };
        "environ_sizes_get" => |mem, _s, count: i32, size: i32| {
            put_u32(mem, count, 0)?;
            put_u32(mem, size, 0)
        };
        "environ_get" => |_mem, _s, _a: i32, _b: i32| Ok(());
        "clock_time_get" => |mem, s, _clock: i32, _precision: i64, time: i32| put(mem, time, &s.host.now().to_le_bytes());
        "clock_res_get" => |mem, _s, _clock: i32, to: i32| put(mem, to, &1000u64.to_le_bytes());
        "random_get" => |mem, s, buf: i32, len: i32| {
            s.host.random(at(mem, buf, len as u32 as usize)?);
            Ok(())
        };
        // Waits only for time: the shortest of the clocks asked for.
        "poll_oneoff" => |mem, s, asked: i32, events: i32, count: i32, happened: i32| {
            let mut first: Option<(u64, [u8; 8])> = None;
            for i in pieces(count)? {
                let one = at(mem, after(asked, i * 48)?, 48)?;
                if one[8] != 0 {
                    return Err(Fault::NotSupported);
                }
                let number = |b: &[u8]| b.iter().rev().fold(0u64, |n, &b| n << 8 | b as u64);
                let time = number(&one[24..32]);
                let time = if one[40] & 1 != 0 { time.saturating_sub(s.host.now()) } else { time };
                if first.is_none_or(|(t, _)| time < t) {
                    let mut user = [0; 8];
                    user.copy_from_slice(&one[..8]);
                    first = Some((time, user));
                }
            }
            let (time, user) = first.ok_or(Fault::Invalid)?;
            s.host.sleep(time / 1000);
            let event = at(mem, events, 32)?;
            event.fill(0);
            event[..8].copy_from_slice(&user);
            put_u32(mem, happened, 1)
        };
    }
    l.func_wrap(MODULE, "sched_yield", |_: Caller<'_, State>| -> i32 { 0 })?;
    Ok(())
}

fn open_files(l: &mut Linker<State>) -> Result<(), LinkerError> {
    calls! { l, MODULE,
        "fd_write" => |mem, s, fd: i32, list: i32, count: i32, written: i32| {
            let mut total = 0;
            for i in pieces(count)? {
                let bytes = piece(mem, list, i)?;
                if fd == 1 || fd == 2 {
                    let n = bytes.len().min(MAX_WRITE - total);
                    s.host.write(fd as u32, &bytes[..n]);
                    total += n;
                    if total == MAX_WRITE {
                        break;
                    }
                } else {
                    total += s.files.write(fd, bytes, None)?;
                }
            }
            put_u32(mem, written, total as u32)
        };
        "fd_pwrite" => |mem, s, fd: i32, list: i32, count: i32, from: i64, written: i32| {
            let mut total = 0;
            for i in pieces(count)? {
                total += s.files.write(fd, piece(mem, list, i)?, Some((from as u64).saturating_add(total as u64)))?;
            }
            put_u32(mem, written, total as u32)
        };
        "fd_read" => |mem, s, fd: i32, list: i32, count: i32, read: i32| {
            let mut total = 0;
            // No input: reading gives end of file.
            for i in if fd == 0 { 0..0 } else { pieces(count)? } {
                total += s.files.read(fd, piece(mem, list, i)?, None)?;
            }
            put_u32(mem, read, total as u32)
        };
        "fd_pread" => |mem, s, fd: i32, list: i32, count: i32, from: i64, read: i32| {
            let mut total = 0;
            for i in pieces(count)? {
                total += s.files.read(fd, piece(mem, list, i)?, Some((from as u64).saturating_add(total as u64)))?;
            }
            put_u32(mem, read, total as u32)
        };
        "fd_seek" => |mem, s, fd: i32, offset: i64, whence: i32, to: i32| {
            let now = s.files.seek(fd, offset, whence)?;
            put(mem, to, &now.to_le_bytes())
        };
        "fd_tell" => |mem, s, fd: i32, to: i32| {
            let now = s.files.seek(fd, 0, 1)?;
            put(mem, to, &now.to_le_bytes())
        };
        "fd_close" => |_mem, s, fd: i32| if (0..=2).contains(&fd) { Ok(()) } else { s.files.close(s.host.as_mut(), fd) };
        "fd_sync" => |_mem, s, fd: i32| s.files.sync(s.host.as_mut(), fd);
        "fd_datasync" => |_mem, s, fd: i32| s.files.sync(s.host.as_mut(), fd);
        "fd_fdstat_get" => |mem, s, fd: i32, to: i32| {
            let kind = match fd {
                0..=2 => DEVICE,
                _ if s.files.stat(fd)?.0 => FOLDER,
                _ => FILE,
            };
            let room = at(mem, to, 24)?;
            room.fill(0);
            room[0] = kind;
            room[8..].fill(0xFF); // all rights: ours are checked elsewhere
            Ok(())
        };
        "fd_fdstat_set_flags" => |_mem, s, fd: i32, _flags: i32| if fd <= 2 { Ok(()) } else { s.files.stat(fd).map(|_| ()) };
        "fd_filestat_get" => |mem, s, fd: i32, to: i32| {
            let (kind, size) = match fd {
                0..=2 => (DEVICE, 0),
                _ => match s.files.stat(fd)? {
                    (true, _) => (FOLDER, 0),
                    (false, size) => (FILE, size),
                },
            };
            put_stat(mem, to, kind, size)
        };
        "fd_filestat_set_size" => |_mem, s, fd: i32, size: i64| s.files.resize(fd, size as u64);
        "fd_prestat_get" => |mem, s, fd: i32, to: i32| {
            let len = s.files.shared(fd)?.len();
            put_u32(mem, to, 0)?;
            put_u32(mem, after(to, 4)?, len as u32)
        };
        "fd_prestat_dir_name" => |mem, s, fd: i32, to: i32, room: i32| {
            let name = s.files.shared(fd)?.as_bytes();
            put(mem, to, &name[..name.len().min(room as u32 as usize)])
        };
        "fd_readdir" => |mem, s, fd: i32, buf: i32, room: i32, from: i64, used: i32| {
            let list = s.files.list(s.host.as_mut(), fd)?;
            let out = at(mem, buf, room as u32 as usize)?;
            let mut n = 0;
            // A name that is cut off tells the app to come back with more room.
            for (i, item) in list.iter().enumerate().skip(from as u64 as usize) {
                let mut head = [0u8; 24];
                head[..8].copy_from_slice(&(i as u64 + 1).to_le_bytes());
                head[8..16].copy_from_slice(&(i as u64 + 1).to_le_bytes());
                head[16..20].copy_from_slice(&(item.name.len() as u32).to_le_bytes());
                head[20] = if item.dir { FOLDER } else { FILE };
                for part in [&head[..], item.name.as_bytes()] {
                    let len = part.len().min(out.len() - n);
                    out[n..n + len].copy_from_slice(&part[..len]);
                    n += len;
                }
                if n == out.len() {
                    break;
                }
            }
            put_u32(mem, used, n as u32)
        };
    }
    Ok(())
}

fn paths(l: &mut Linker<State>) -> Result<(), LinkerError> {
    calls! { l, MODULE,
        "path_open" => |mem, s, fd: i32, _follow: i32, ptr: i32, len: i32, how: i32, rights: i64, _later: i64, flags: i32, to: i32| {
            let how = How {
                create: how & 1 != 0,
                folder: how & 2 != 0,
                new: how & 4 != 0,
                empty: how & 8 != 0,
                append: flags & 1 != 0,
                reads: rights & 2 != 0,
                writes: rights & 64 != 0,
            };
            let name = at(mem, ptr, len as u32 as usize)?;
            let opened = s.files.open(s.host.as_mut(), fd, name, how)?;
            put_u32(mem, to, opened as u32)
        };
        "path_filestat_get" => |mem, s, fd: i32, _follow: i32, ptr: i32, len: i32, to: i32| {
            let path = path(mem, s, fd, ptr, len)?;
            let Item { dir, size, .. } = s.host.stat(&path)?;
            put_stat(mem, to, if dir { FOLDER } else { FILE }, size)
        };
        "path_create_directory" => |mem, s, fd: i32, ptr: i32, len: i32| {
            let path = path(mem, s, fd, ptr, len)?;
            s.host.make_dir(&path)
        };
        "path_unlink_file" => |mem, s, fd: i32, ptr: i32, len: i32| {
            let path = path(mem, s, fd, ptr, len)?;
            if s.host.stat(&path)?.dir { Err(Fault::IsFolder) } else { s.host.remove(&path) }
        };
        "path_remove_directory" => |mem, s, fd: i32, ptr: i32, len: i32| {
            let path = path(mem, s, fd, ptr, len)?;
            if path.ends_with('/') {
                return Err(Fault::Denied); // the shared folder itself
            }
            if s.host.stat(&path)?.dir { s.host.remove(&path) } else { Err(Fault::NotFolder) }
        };
        "path_rename" => |mem, s, fd: i32, ptr: i32, len: i32, fd2: i32, ptr2: i32, len2: i32| {
            let (from, to) = (path(mem, s, fd, ptr, len)?, path(mem, s, fd2, ptr2, len2)?);
            // Here a new name may replace a file, as in POSIX.
            if s.host.stat(&to).is_ok_and(|i| !i.dir) && !s.host.stat(&from)?.dir && from != to {
                s.host.remove(&to)?;
            }
            s.host.rename(&from, &to)
        };
    }
    Ok(())
}
