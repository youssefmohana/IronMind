//! Changes that wait for a yes.
//!
//! Held changes are a second file table that starts as a copy of the live one and
//! points at the same blocks. Work on it goes to free blocks as always, but is not
//! committed. Accepting moves every change into the live table with one commit, so
//! a power cut leaves all of them or none. The copy it started from is kept too:
//! its blocks are not reused, so what the work reads stays the same, and a file
//! that somebody else changed meanwhile is recognised by its blocks.
//!
//! shortcut: held changes live in memory and a restart drops them, and every
//! table is a full copy; upgrade with a third catalog area and shared trees when
//! disks hold more than some 50,000 files.

use super::*;

type Table = BTreeMap<String, Node>;
/// Changes held at once.
const MAX_HELD: usize = 16;

pub(crate) struct Held {
    id: u32,
    name: String,
    owner: u16,
    base: Table,
    /// While `Fs::within` runs, this is the live table instead.
    nodes: Table,
}

impl Held {
    /// Files in both tables.
    pub(crate) fn files(&self) -> usize {
        self.base.len() + self.nodes.len()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeldInfo {
    pub id: u32,
    /// What made the changes.
    pub name: String,
    pub owner: u16,
    /// Files and folders that differ.
    pub changes: usize,
}

/// A path that differs, without a leading slash. `None` is "not there".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub path: String,
    pub before: Option<Entry>,
    pub after: Option<Entry>,
}

/// Why changes were not accepted, and at which path. They stay held.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    pub path: String,
    pub why: Error,
}

fn entry(path: &str, n: &Node) -> Entry {
    let name = path.rsplit('/').next().unwrap_or("").to_string();
    Entry { name, dir: n.dir, size: n.size, owner: n.owner, mode: n.mode }
}

/// Paths whose nodes differ, in order.
fn differing<'a>(a: &'a Table, b: &'a Table) -> Vec<&'a String> {
    let mut out: Vec<&String> = a.iter().filter(|(p, n)| b.get(*p) != Some(n)).map(|(p, _)| p).collect();
    out.extend(b.keys().filter(|p| !a.contains_key(*p)));
    out.sort();
    out
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(p, _)| p)
}

impl<D: Disk> Fs<D> {
    fn at(&self, id: u32) -> Result<usize> {
        self.held.iter().position(|h| h.id == id).ok_or(Error::NotHeld)
    }

    /// Start holding changes, for `within`.
    pub fn hold(&mut self, name: &str, owner: u16) -> Result<u32> {
        if self.held.len() >= MAX_HELD {
            return Err(Error::TooManyHeld);
        }
        self.fits(4 * weight(&self.nodes))?;
        self.last_held += 1;
        let (base, nodes) = (self.nodes.clone(), self.nodes.clone());
        self.held.push(Held { id: self.last_held, name: name.to_string(), owner, base, nodes });
        Ok(self.last_held)
    }

    /// Run `f` on the files as held changes `id` have them, and hold what it changes.
    pub fn within<R>(&mut self, id: u32, f: impl FnOnce(&mut Self) -> Result<R>) -> Result<R> {
        let i = self.at(id)?;
        core::mem::swap(&mut self.nodes, &mut self.held[i].nodes);
        self.holding = true;
        let result = f(self);
        self.holding = false;
        core::mem::swap(&mut self.nodes, &mut self.held[i].nodes);
        result
    }

    /// Read a file as it was when the changes began.
    pub fn read_before(&mut self, id: u32, path: &str) -> Result<Vec<u8>> {
        let path = clean(path)?;
        let node = self.held[self.at(id)?].base.get(&path).filter(|n| !n.dir).ok_or(Error::NotFound)?.clone();
        let mut buf = vec![0; node.size as usize];
        self.read_blocks(&node.extents, 0, &mut buf)?;
        if crc32(&buf) == node.crc { Ok(buf) } else { Err(Error::Corrupt) }
    }

    pub fn held(&self) -> Vec<HeldInfo> {
        let info = |h: &Held| HeldInfo { id: h.id, name: h.name.clone(), owner: h.owner, changes: differing(&h.base, &h.nodes).len() };
        self.held.iter().map(info).collect()
    }

    pub fn changes(&self, id: u32) -> Result<Vec<Change>> {
        let h = &self.held[self.at(id)?];
        let side = |t: &Table, p: &String| t.get(p).map(|n| entry(p, n));
        let (mut out, mut taken) = (Vec::new(), 0);
        for p in differing(&h.base, &h.nodes) {
            self.lists(&mut taken, 3 * p.len())?;
            out.push(Change { path: p.clone(), before: side(&h.base, p), after: side(&h.nodes, p) });
        }
        Ok(out)
    }

    /// Drop held changes: all, or those at `path` and below it.
    pub fn discard(&mut self, id: u32, path: Option<&str>) -> Result<()> {
        let i = self.at(id)?;
        match path {
            None => drop(self.held.remove(i)),
            Some(path) => {
                let path = clean(path)?;
                let inside = path.clone() + "/";
                let h = &mut self.held[i];
                let mut paths: Vec<String> = differing(&h.base, &h.nodes)
                    .into_iter()
                    .filter(|p| **p == path || p.starts_with(&inside))
                    .cloned()
                    .collect();
                if paths.is_empty() {
                    return Err(Error::NotFound);
                }
                // A file that comes back needs the folders above it.
                if h.base.contains_key(&path) {
                    paths.extend(path.match_indices('/').map(|(i, _)| path[..i].to_string()).filter(|p| !h.nodes.contains_key(p)));
                }
                for p in paths {
                    match h.base.get(&p) {
                        Some(n) => h.nodes.insert(p, n.clone()),
                        None => h.nodes.remove(&p),
                    };
                }
            }
        }
        self.free = self.unused().ok_or(Error::Corrupt)?;
        Ok(())
    }

    /// Make held changes real, with the rights of `user`: all of them in one
    /// commit, or none. Returns how many there were.
    pub fn accept(&mut self, id: u32, user: u16) -> core::result::Result<usize, Refused> {
        let all = |why| Refused { path: String::new(), why };
        let i = self.at(id).map_err(all)?;
        // The merged table, the live one kept in case of an error, and the catalog.
        self.fits(3 * (weight(&self.nodes) + weight(&self.held[i].nodes))).map_err(all)?;
        let (merged, count) = self.merged(&self.held[i], user)?;
        // Out of the list first, so that the commit frees the blocks only it used.
        let h = self.held.remove(i);
        if count > 0 {
            if let Err(e) = self.change(|nodes| *nodes = merged) {
                self.held.insert(i, h);
                return Err(all(e));
            }
        } else {
            self.free = self.unused().ok_or(all(Error::Corrupt))?;
        }
        Ok(count)
    }

    /// The live table with the changes of `h` in it.
    fn merged(&self, h: &Held, user: u16) -> core::result::Result<(Table, usize), Refused> {
        let paths = differing(&h.base, &h.nodes);
        let no = |path: &str, why| Refused { path: path.to_string(), why };
        let mut merged = self.nodes.clone();
        for p in &paths {
            let (live, old, new) = (self.nodes.get(*p), h.base.get(*p), h.nodes.get(*p));
            if live != old {
                return Err(no(p, Error::Exists));
            }
            let need = match (old, new) {
                (Some(_), None) => Some(Need::Remove),
                (Some(_), Some(_)) => Some(Need::Change),
                // Below a folder that is new as well, that folder's check counts.
                _ if parent(p).is_empty() || self.nodes.contains_key(parent(p)) => Some(Need::Create),
                _ => None,
            };
            if let Some(need) = need {
                self.allowed(p, user, need).map_err(|e| no(p, e))?;
            }
            match new {
                Some(n) => merged.insert((*p).clone(), n.clone()),
                None => merged.remove(*p),
            };
        }
        // Others may have made or removed files around them meanwhile.
        for p in &paths {
            let here = merged.contains_key(*p);
            let up = parent(p);
            if here && !up.is_empty() && !merged.get(up).is_some_and(|n| n.dir) {
                return Err(no(p, Error::NotDirectory));
            }
            let inside = (*p).clone() + "/";
            if !merged.get(*p).is_some_and(|n| n.dir) && merged.range(inside.clone()..).next().is_some_and(|(q, _)| q.starts_with(&inside)) {
                return Err(no(p, Error::NotEmpty));
            }
        }
        Ok((merged, paths.len()))
    }

    /// Blocks that neither the live files nor held changes use.
    pub(crate) fn unused(&self) -> Option<Vec<Extent>> {
        let tables = self.held.iter().flat_map(|h| [&h.base, &h.nodes]).chain([&self.nodes]);
        let mut used: Vec<Extent> = tables.flat_map(|t| t.values()).flat_map(|n| n.extents.iter().copied()).collect();
        // Tables share the blocks of what is the same in both.
        used.sort_by_key(|e| (e.start, e.len));
        used.dedup();
        free_between(used, self.blocks)
    }

    /// Blocks for a write. Held ones are taken out of `free` at once, as no commit
    /// does it, and leave the live files a twentieth of the disk.
    pub(crate) fn allocate_here(&mut self, count: u64) -> Result<Vec<Extent>> {
        if !self.holding {
            return self.allocate(count);
        }
        let reserve = (self.blocks - data_start(self.blocks)) / 20;
        let room = |free: &[Extent]| free.iter().map(|e| e.len).sum::<u64>() >= count + reserve;
        if !room(&self.free) {
            // What was written and replaced since the last look may be enough.
            self.free = self.unused().ok_or(Error::Corrupt)?;
            if !room(&self.free) {
                return Err(Error::NoSpace);
            }
        }
        let got = self.allocate(count)?;
        for e in &got {
            // `allocate` takes from the start of a free piece.
            if let Some(f) = self.free.iter_mut().find(|f| f.start == e.start) {
                *f = Extent { start: f.start + e.len, len: f.len - e.len };
            }
        }
        self.free.retain(|f| f.len > 0);
        Ok(got)
    }
}
