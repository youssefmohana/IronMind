//! Bringing a folder on another machine up to date: names and checksums first, then
//! only what differs. Both sides run the same code, `give` here and `take` there.

use crate::{Kind, MOST};
use alloc::string::{String, ToString};
use alloc::vec::Vec;

/// Files in one folder, and the size of one, that are sent at most.
pub const MOST_FILES: usize = 20_000;
pub const LARGEST: u64 = 32 << 20;
pub const BUILD_PORT: u16 = 7771;

/// The other side of a connection. Both calls wait.
pub trait Peer {
    fn send(&mut self, kind: Kind, text: &[u8]) -> Result<(), String>;
    fn receive(&mut self) -> Result<(Kind, Vec<u8>), String>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub path: String,
    pub size: u64,
    pub sum: [u8; 32],
}

/// A folder. Paths are relative, with "/".
pub trait Store {
    fn list(&mut self) -> Result<Vec<Listed>, String>;
    fn read(&mut self, path: &str) -> Result<Vec<u8>, String>;
    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), String>;
    fn remove(&mut self, path: &str) -> Result<(), String>;
}

/// A path from the other side that stays in the folder on every system.
pub fn safe(path: &str) -> bool {
    path.len() <= 1000 && !path.contains(['\\', ':', '\0']) && path.split('/').all(|p| !p.is_empty() && p != "." && p != "..")
}

// What a message begins with.
const NAME: u8 = b'n';
const WANT: u8 = b'w';
const BEGIN: u8 = b'b';
const DATA: u8 = b'd';
const END: u8 = b'e';

/// Texts of the same meaning, as many in one message as fit.
fn send_lines(to: &mut dyn Peer, mark: u8, lines: impl Iterator<Item = String>) -> Result<(), String> {
    let mut out = Vec::from([mark]);
    for l in lines {
        if out.len() + l.len() + 1 > MOST {
            to.send(Kind::File, &out)?;
            out.resize(1, 0);
        }
        out.extend_from_slice(l.as_bytes());
        out.push(b'\n');
    }
    if out.len() > 1 {
        to.send(Kind::File, &out)?;
    }
    to.send(Kind::File, &[END])
}

fn receive(from: &mut dyn Peer) -> Result<(u8, Vec<u8>), String> {
    loop {
        match from.receive()? {
            (Kind::Alive, _) => {}
            (Kind::File, mut text) if !text.is_empty() => return Ok((text.remove(0), text)),
            (Kind::End, text) => return Err(String::from_utf8_lossy(&text).into_owned()),
            _ => return Err("the other machine said something unexpected".to_string()),
        }
    }
}

fn receive_lines(from: &mut dyn Peer, mark: u8, mut each: impl FnMut(&str) -> Result<(), String>) -> Result<(), String> {
    loop {
        match receive(from)? {
            (END, _) => return Ok(()),
            (m, text) if m == mark => {
                let text = core::str::from_utf8(&text).map_err(|_| "a name is not UTF-8")?;
                text.lines().try_for_each(&mut each)?;
            }
            _ => return Err("the other machine said something unexpected".to_string()),
        }
    }
}

/// Send the files of `store` that the other side lacks. Returns (files, bytes) sent.
pub fn give(peer: &mut dyn Peer, store: &mut dyn Store) -> Result<(usize, u64), String> {
    use core::fmt::Write;
    let list = store.list()?;
    if list.len() > MOST_FILES {
        return Err("there are too many files".into());
    }
    send_lines(peer, NAME, list.iter().map(|f| {
        let mut line = String::new();
        for b in f.sum {
            let _ = write!(line, "{b:02x}");
        }
        let _ = write!(line, " {} {}", f.size, f.path);
        line
    }))?;
    let mut wanted = Vec::new();
    receive_lines(peer, WANT, |path| {
        // Only what was offered.
        let f = list.iter().find(|f| f.path == path).ok_or("the other machine wants a file that was not offered")?;
        wanted.push(f.path.clone());
        Ok(())
    })?;
    let mut bytes = 0;
    for path in &wanted {
        let data = store.read(path)?;
        bytes += data.len() as u64;
        peer.send(Kind::File, &[&[BEGIN], path.as_bytes()].concat())?;
        for part in data.chunks(MOST - 1) {
            peer.send(Kind::File, &[&[DATA], part].concat())?;
        }
    }
    peer.send(Kind::File, &[END])?;
    Ok((wanted.len(), bytes))
}

/// Receive what `give` offers. With `mirror`, files that it does not have go away here.
pub fn take(peer: &mut dyn Peer, store: &mut dyn Store, mirror: bool) -> Result<usize, String> {
    let mine: alloc::collections::BTreeMap<String, Listed> = store.list()?.into_iter().map(|f| (f.path.clone(), f)).collect();
    let mut theirs = alloc::collections::BTreeMap::new();
    receive_lines(peer, NAME, |line| {
        let mut parts = line.splitn(3, ' ');
        let (sum, size, path) = (parts.next().unwrap_or(""), parts.next().and_then(|s| s.parse::<u64>().ok()), parts.next().unwrap_or(""));
        let size = size.filter(|s| *s <= LARGEST && sum.len() == 64 && sum.is_ascii()).ok_or("the other machine's list is damaged")?;
        if !safe(path) {
            return Err(alloc::format!("the other machine sent the dangerous name {path:?}"));
        }
        if theirs.len() >= MOST_FILES {
            return Err("there are too many files".into());
        }
        let mut have = [0; 32];
        for (b, d) in have.iter_mut().zip(sum.as_bytes().chunks(2)) {
            *b = core::str::from_utf8(d).ok().and_then(|d| u8::from_str_radix(d, 16).ok()).ok_or("the other machine's list is damaged")?;
        }
        theirs.insert(path.to_string(), (size, have));
        Ok(())
    })?;
    if mirror {
        for path in mine.keys().filter(|p| !theirs.contains_key(*p)) {
            store.remove(path)?;
        }
    }
    let wanted: Vec<String> = theirs.iter().filter(|(p, f)| mine.get(*p).is_none_or(|m| (m.size, m.sum) != **f)).map(|(p, _)| p.clone()).collect();
    send_lines(peer, WANT, wanted.iter().cloned())?;
    let mut now: Option<(String, Vec<u8>)> = None;
    let mut done = 0;
    loop {
        let (mark, text) = receive(peer)?;
        if mark == DATA {
            let (path, data) = now.as_mut().ok_or("the other machine said something unexpected")?;
            if data.len() + text.len() > theirs[path].0 as usize {
                return Err(alloc::format!("{path} is longer than announced"));
            }
            data.extend_from_slice(&text);
            continue;
        }
        if let Some((path, data)) = now.take() {
            let mut sum = sh::Sha256::new();
            sum.add(&data);
            if sum.digest() != theirs[&path].1 {
                return Err(alloc::format!("{path} changed while it was sent, try again"));
            }
            store.write(&path, &data)?;
            done += 1;
        }
        match mark {
            END => return Ok(done),
            BEGIN => {
                let path = String::from_utf8(text).map_err(|_| "a name is not UTF-8")?;
                if !wanted.contains(&path) {
                    return Err("the other machine sent a file that nobody wanted".into());
                }
                let room = theirs[&path].0 as usize;
                now = Some((path, Vec::with_capacity(room)));
            }
            _ => return Err("the other machine said something unexpected".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::sync::mpsc::{channel, Receiver, Sender};

    struct Pipe(Sender<(Kind, Vec<u8>)>, Receiver<(Kind, Vec<u8>)>, usize);
    impl Peer for Pipe {
        fn send(&mut self, kind: Kind, text: &[u8]) -> Result<(), String> {
            assert!(text.len() <= MOST);
            self.2 += text.len();
            self.0.send((kind, text.into())).map_err(|_| "gone".into())
        }
        fn receive(&mut self) -> Result<(Kind, Vec<u8>), String> {
            self.1.recv().map_err(|_| "gone".into())
        }
    }
    fn pipes() -> (Pipe, Pipe) {
        let ((a, b), (c, d)) = (channel(), channel());
        (Pipe(a, d, 0), Pipe(c, b, 0))
    }

    #[derive(Clone, Debug, PartialEq, Default)]
    struct Map(BTreeMap<String, Vec<u8>>);
    impl Store for Map {
        fn list(&mut self) -> Result<Vec<Listed>, String> {
            let sum = |d: &[u8]| {
                let mut s = sh::Sha256::new();
                s.add(d);
                s.digest()
            };
            Ok(self.0.iter().map(|(p, d)| Listed { path: p.clone(), size: d.len() as u64, sum: sum(d) }).collect())
        }
        fn read(&mut self, path: &str) -> Result<Vec<u8>, String> {
            Ok(self.0[path].clone())
        }
        fn write(&mut self, path: &str, data: &[u8]) -> Result<(), String> {
            self.0.insert(path.into(), data.into());
            Ok(())
        }
        fn remove(&mut self, path: &str) -> Result<(), String> {
            self.0.remove(path);
            Ok(())
        }
    }

    #[test]
    fn folders_become_the_same_and_only_differences_travel() {
        let mut here = Map::default();
        for i in 0..3000 {
            here.0.insert(format!("src/a file {i}"), vec![i as u8; i]);
        }
        let mut there = Map::default();
        there.0.insert("old".into(), vec![1]);
        for round in 0..2 {
            let (mut a, mut b) = pipes();
            let mut other = there.clone();
            let t = std::thread::spawn(move || (take(&mut b, &mut other, true), other));
            let sent = give(&mut a, &mut here).unwrap();
            let (n, other) = t.join().unwrap();
            there = other;
            assert_eq!(there, here);
            assert_eq!((n, sent.0), if round == 0 { (Ok(3000), 3000) } else { (Ok(1), 1) });
            here.0.insert("src/a file 7".into(), b"new".to_vec());
        }
    }

    #[test]
    fn nothing_leaves_the_folder_and_lies_are_noticed() {
        let line = |path: &str| format!("{} 3 {path}\n", "0".repeat(64));
        let end = || (Kind::File, vec![END]);
        let try_it = |messages: Vec<(Kind, Vec<u8>)>| {
            let (mut a, mut b) = pipes();
            messages.into_iter().for_each(|(k, t)| a.send(k, &t).unwrap());
            let mut store = Map::default();
            let result = take(&mut b, &mut store, true);
            assert!(store.0.is_empty());
            result.unwrap_err()
        };
        for path in ["../x", "/etc/x", "a/../../x", "a//b", "C:/x", "a\\b", "", "."] {
            let e = try_it(vec![(Kind::File, [b"n", line(path).as_bytes()].concat()), end()]);
            assert!(e.contains("dangerous"), "{path}: {e}");
        }
        let list = || (Kind::File, [b"n", line("x").as_bytes()].concat());
        let file = |mark: u8, t: &[u8]| (Kind::File, [&[mark], t].concat());
        assert!(try_it(vec![list(), end(), file(BEGIN, b"y")]).contains("nobody wanted"));
        assert!(try_it(vec![list(), end(), file(BEGIN, b"x"), file(DATA, b"long")]).contains("longer"));
        assert!(try_it(vec![list(), end(), file(BEGIN, b"x"), file(DATA, b"abc"), end()]).contains("changed"));
        assert!(try_it(vec![(Kind::End, b"no".to_vec())]).contains("no"));
    }
}
