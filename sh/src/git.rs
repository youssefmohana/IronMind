//! `git`: the local part of Git, on repositories that any other Git can use too.
//! Changes to many files take effect together (see `Run::whole`).
//! shortcut: no clone, push, merge or rebase here; the build machine has a whole Git
//! (`iron host`). Merges need three texts side by side, and the network HTTPS.

use crate::compare::compare;
use crate::regex::fits;
use crate::run::{Res, Run};
use crate::{say, time};
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use pack::git::{self, hex, unhex, Commit, Id, Kind, Object, Pack, Staged, FILE, FOLDER};

/// A link to another repository, which is left alone.
const OTHER: u32 = 0o160000;
const LINK: u32 = 0o120000;
const MAX_PACK: usize = 64 << 20;
/// Memory for comparing two texts.
const MAX_PAIRS: usize = 16 << 20;
/// Lines shown around a change.
const AROUND: usize = 3;
const NOWHERE: &str = "/dev/null";

type Files = BTreeMap<String, (u32, Id)>;

struct Repo {
    /// Its folder, "" for the root folder.
    root: String,
    packs: Option<Vec<Pack>>,
}

/// Where the last commit is, and the branch that follows it.
struct Head {
    branch: Option<String>,
    id: Option<Id>,
}

/// Without a message, the model suggests one. Nothing is committed.
fn draft(run: &mut Run, r: &mut Repo, staged: &[String]) -> Res {
    let changes = run.capture(|run| {
        let _ = r.diff(run, staged);
    })?;
    if changes.is_empty() {
        return Err("nothing to commit; choose files with: git add".into());
    }
    let ask = ["iron", "/", "message", &String::from_utf8_lossy(&changes)].map(String::from);
    match run.os.system(&ask) {
        Some(Ok(line)) => say!(run, "nothing was committed; a suggestion:\n  git commit -m \"{}\"", line.trim().replace('"', "'")),
        _ => return Err("say what it is about: git commit -m \"...\"".into()),
    }
    Ok(1)
}

pub fn git(run: &mut Run, args: &[String]) -> Res {
    let usage = "usage: git init | status | add | commit | log | show | diff | branch | switch | restore | merge | config, see: help git";
    let what = args.get(1).map(|s| s.as_str()).ok_or(usage)?;
    if what == "init" {
        return init(run, args.get(2).map_or(".", |s| s.as_str()));
    }
    if matches!(what, "clone" | "push" | "fetch" | "pull") {
        return Err(format!("{what} needs HTTPS, which IronMind does not have yet; a build machine can do it: iron host run git {what} ..."));
    }
    let mut r = Repo::find(run)?;
    // Options of the inner command: its name takes the place of "git".
    let args = &args[1..];
    match what {
        "status" => r.status(run),
        "add" => {
            let paths = if args[1..].iter().any(|a| a == "-A") { &[".".to_string()][..] } else { &args[1..] };
            run.whole("git add", |run| r.add(run, paths))
        }
        "commit" => {
            let o = run.options(args, "am:")?;
            let Some(text) = o.get('m').map(String::from) else {
                let staged = if o.has('a') { &[][..] } else { &["--cached".to_string()] };
                return draft(run, &mut r, staged);
            };
            run.whole("git commit", |run| {
                if o.has('a') {
                    r.add_known(run)?;
                }
                r.commit(run, &text)
            })
        }
        "log" => r.log(run, args),
        "show" => r.show(run, args.get(1).map_or("HEAD", |s| s.as_str())),
        "diff" => r.diff(run, &args[1..]),
        "branch" => r.branch(run, args.get(1)),
        "switch" | "checkout" => {
            let o = run.options(args, "cb")?;
            let [to] = o.rest.as_slice() else { return Err(format!("usage: git {what} [-c] <branch>")) };
            run.whole("git switch", |run| r.switch(run, to, o.has('c') || o.has('b')))
        }
        "restore" => {
            let o = run.options(args, "S")?;
            run.whole("git restore", |run| r.restore(run, &o.rest, o.has('S')))
        }
        "merge" => {
            let [_, from] = args else { return Err("usage: git merge <branch>".into()) };
            run.whole("git merge", |run| r.forward(run, from))
        }
        "config" => r.config(run, &args[1..]),
        "rev-parse" => {
            let id = r.resolve(run, args.get(1).map_or("HEAD", |s| s.as_str()))?;
            say!(run, "{}", hex(&id));
            Ok(0)
        }
        _ => Err(usage.into()),
    }
}

fn init(run: &mut Run, folder: &str) -> Res {
    let root = run.path(folder);
    let root = root.trim_end_matches('/');
    if run.os.info(&format!("{root}/.git")).is_ok() {
        return Err("there is a repository already".into());
    }
    if !root.is_empty() && run.os.info(root).is_err() {
        run.os.make_dir(root)?;
    }
    for f in [".git", ".git/objects", ".git/refs", ".git/refs/heads", ".git/refs/tags"] {
        run.os.make_dir(&format!("{root}/{f}"))?;
    }
    run.os.write(&format!("{root}/.git/HEAD"), b"ref: refs/heads/main\n")?;
    run.os.write(&format!("{root}/.git/config"), b"[core]\n\trepositoryformatversion = 0\n\tfilemode = false\n\tbare = false\n")?;
    say!(run, "an empty repository in {root}/.git");
    Ok(0)
}

fn lines(t: &[u8]) -> Vec<&[u8]> {
    let mut l: Vec<&[u8]> = t.split(|b| *b == b'\n').collect();
    if l.last().is_some_and(|l| l.is_empty()) {
        l.pop();
    }
    l
}

/// The differences of a file as other tools read them.
fn unified(run: &mut Run, path: &str, old: Option<&[u8]>, new: Option<&[u8]>) -> Result<(), String> {
    let side = |here: bool, p: &str| if here { format!("{p}/{path}") } else { NOWHERE.into() };
    say!(run, "{}", run.tint("1", &format!("--- {}", side(old.is_some(), "a"))));
    say!(run, "{}", run.tint("1", &format!("+++ {}", side(new.is_some(), "b"))));
    let (old, new) = (old.unwrap_or(b""), new.unwrap_or(b""));
    if old.contains(&0) || new.contains(&0) {
        say!(run, "binary files differ");
        return Ok(());
    }
    let (x, y) = (lines(old), lines(new));
    let parts = compare(&x, &y, MAX_PAIRS, || run.check())?;
    let mut at = 0;
    while at < parts.len() {
        // Parts whose surroundings touch are shown together.
        let mut last = at;
        while last + 1 < parts.len() && parts[last + 1].old.start - parts[last].old.end <= 2 * AROUND {
            last += 1;
        }
        let (first, end) = (&parts[at], &parts[last]);
        let before = first.old.start.min(AROUND);
        let after = (x.len() - end.old.end).min(AROUND);
        let (from_x, from_y) = (first.old.start - before, first.new.start - before);
        let (len_x, len_y) = (end.old.end + after - from_x, end.new.end + after - from_y);
        let place = |from: usize, len: usize| format!("{},{len}", if len == 0 { from } else { from + 1 });
        say!(run, "{}", run.tint("36", &format!("@@ -{} +{} @@", place(from_x, len_x), place(from_y, len_y))));
        let mut k = from_x;
        for p in &parts[at..=last] {
            for l in &x[k..p.old.start] {
                say!(run, " {}", String::from_utf8_lossy(l));
            }
            for l in &x[p.old.clone()] {
                say!(run, "{}", run.tint("31", &format!("-{}", String::from_utf8_lossy(l))));
            }
            for l in &y[p.new.clone()] {
                say!(run, "{}", run.tint("32", &format!("+{}", String::from_utf8_lossy(l))));
            }
            k = p.old.end;
        }
        for l in &x[k..k + after] {
            say!(run, " {}", String::from_utf8_lossy(l));
        }
        at = last + 1;
    }
    Ok(())
}

impl Repo {
    /// The repository around the current folder.
    fn find(run: &mut Run) -> Result<Self, String> {
        let here = run.path(".");
        let mut root = here.trim_end_matches('/');
        loop {
            if run.os.info(&format!("{root}/.git")).is_ok_and(|i| i.dir) {
                return Ok(Repo { root: root.into(), packs: None });
            }
            root = root.rsplit_once('/').ok_or("not inside a repository, make one with: git init")?.0;
        }
    }

    fn at(&self, name: &str) -> String {
        format!("{}/.git/{name}", self.root)
    }

    fn text(&self, run: &mut Run, name: &str) -> Option<String> {
        let data = run.os.read(&self.at(name), 1 << 20).ok()?;
        String::from_utf8(data).ok()
    }

    /// A path from the user, seen from the repository's folder; "" for all of it.
    fn inside(&self, run: &Run, path: &str) -> Result<String, String> {
        let full = run.path(path);
        let full = full.trim_end_matches('/');
        let rest = full.strip_prefix(&self.root).filter(|r| r.is_empty() || r.starts_with('/'));
        let rest = rest.ok_or_else(|| format!("{path}: outside of this repository"))?.trim_start_matches('/');
        if rest == ".git" || rest.starts_with(".git/") {
            return Err("that is Git's own folder".into());
        }
        Ok(rest.into())
    }

    // ---- Objects

    fn packs(&mut self, run: &mut Run) -> Result<&[Pack], String> {
        if self.packs.is_none() {
            let folder = self.at("objects/pack");
            let mut list = Vec::new();
            for i in run.os.list(&folder).unwrap_or_default() {
                if let Some(name) = i.name.strip_suffix(".idx") {
                    let index = run.os.read(&format!("{folder}/{}", i.name), MAX_PACK)?;
                    let data = run.os.read(&format!("{folder}/{name}.pack"), MAX_PACK)?;
                    list.push(Pack { index, data });
                }
            }
            self.packs = Some(list);
        }
        Ok(self.packs.as_deref().unwrap_or(&[]))
    }

    fn object(&mut self, run: &mut Run, id: &Id) -> Result<Object, String> {
        run.check()?;
        let h = hex(id);
        if let Ok(file) = run.os.read(&self.at(&format!("objects/{}/{}", &h[..2], &h[2..])), git::MAX_OBJECT) {
            return Ok(git::read_loose(&file)?);
        }
        for p in self.packs(run)? {
            if let Some(at) = p.find(id) {
                return Ok(p.read(at, &mut |_| None)?);
            }
        }
        Err(format!("the repository lacks {h}"))
    }

    fn blob(&mut self, run: &mut Run, (mode, id): (u32, Id)) -> Result<Vec<u8>, String> {
        if mode == OTHER { Ok(format!("another repository at {}\n", hex(&id)).into_bytes()) } else { Ok(self.object(run, &id)?.1) }
    }

    fn keep(&mut self, run: &mut Run, kind: Kind, data: &[u8]) -> Result<Id, String> {
        let id = git::name(kind, data);
        let h = hex(&id);
        let folder = self.at(&format!("objects/{}", &h[..2]));
        let file = format!("{folder}/{}", &h[2..]);
        if run.os.info(&file).is_err() && !self.packs(run)?.iter().any(|p| p.find(&id).is_some()) {
            if run.os.info(&folder).is_err() {
                run.os.make_dir(&folder)?;
            }
            run.os.write(&file, &git::loose(kind, data))?;
        }
        Ok(id)
    }

    fn read_commit(&mut self, run: &mut Run, id: &Id) -> Result<Commit, String> {
        match self.object(run, id)? {
            (Kind::Commit, data) => Ok(git::commit(&data)?),
            _ => Err(format!("{} is not a commit", &hex(id)[..8])),
        }
    }

    /// All files of a commit's tree.
    fn files(&mut self, run: &mut Run, tree: Id) -> Result<Files, String> {
        let (mut todo, mut out) = (Vec::from([(String::new(), tree)]), Files::new());
        while let Some((folder, id)) = todo.pop() {
            for (mode, name, id) in git::tree(&self.object(run, &id)?.1)? {
                if name.contains('/') || matches!(name.as_str(), "" | "." | ".." | ".git") {
                    return Err("a tree in the repository has a dangerous name".into());
                }
                let path = format!("{folder}{name}");
                if mode == FOLDER {
                    todo.push((path + "/", id));
                } else {
                    out.insert(path, (mode, id));
                }
                if out.len() > crate::run::MAX_WORDS {
                    return Err("there are too many files".into());
                }
            }
        }
        Ok(out)
    }

    // ---- Names of commits

    fn head(&mut self, run: &mut Run) -> Result<Head, String> {
        let text = self.text(run, "HEAD").ok_or("the repository has no HEAD")?;
        Ok(match text.trim().strip_prefix("ref: ") {
            Some(name) => Head { branch: Some(name.trim_start_matches("refs/heads/").into()), id: self.reference(run, name) },
            None => Head { branch: None, id: unhex(text.trim()) },
        })
    }

    fn reference(&mut self, run: &mut Run, name: &str) -> Option<Id> {
        if name.split('/').any(|p| p == "..") {
            return None;
        }
        if let Some(id) = self.text(run, name).and_then(|t| unhex(t.trim())) {
            return Some(id);
        }
        let packed = self.text(run, "packed-refs")?;
        packed.lines().find_map(|l| l.split_once(' ').filter(|(_, n)| *n == name).and_then(|(id, _)| unhex(id)))
    }

    /// A branch, a tag, the start of a number, `HEAD`, with `~n` or `^` for earlier ones.
    fn resolve(&mut self, run: &mut Run, name: &str) -> Result<Id, String> {
        let unknown = || format!("'{name}' is not a branch, a tag or a commit here");
        let (base, back) = match name.split_once('~') {
            Some((b, n)) => (b, if n.is_empty() { 1 } else { n.parse().map_err(|_| unknown())? }),
            None => (name.trim_end_matches('^'), name.len() - name.trim_end_matches('^').len()),
        };
        let mut id = match base {
            "HEAD" | "@" => self.head(run)?.id,
            b => ["refs/heads/", "refs/tags/", "refs/remotes/", ""].iter().find_map(|p| self.reference(run, &format!("{p}{b}"))),
        };
        if id.is_none() && (4..=40).contains(&base.len()) && base.bytes().all(|b| b.is_ascii_hexdigit()) {
            let base = base.to_ascii_lowercase();
            let list = run.os.list(&self.at(&format!("objects/{}", &base[..2]))).unwrap_or_default();
            let mut found: BTreeSet<Id> = list.iter().filter_map(|i| unhex(&format!("{}{}", &base[..2], i.name))).filter(|i| hex(i).starts_with(&base)).collect();
            found.extend(self.packs(run)?.iter().flat_map(|p| p.like(&base)));
            if found.len() > 1 {
                return Err(format!("'{name}' could be several, give more of it"));
            }
            id = found.pop_first();
        }
        let mut id = id.ok_or_else(unknown)?;
        // A tag with a text of its own names the commit inside.
        if let (Kind::Tag, data) = self.object(run, &id)? {
            id = data.strip_prefix(b"object ").and_then(|d| core::str::from_utf8(d.get(..40)?).ok()).and_then(unhex).ok_or_else(unknown)?;
        }
        for _ in 0..back {
            id = *self.read_commit(run, &id)?.parents.first().ok_or("there is nothing before the first commit")?;
        }
        Ok(id)
    }

    fn head_files(&mut self, run: &mut Run) -> Result<Files, String> {
        match self.head(run)?.id {
            Some(id) => {
                let tree = self.read_commit(run, &id)?.tree;
                self.files(run, tree)
            }
            None => Ok(Files::new()),
        }
    }

    /// Let the branch, or HEAD itself, name this commit.
    fn advance(&mut self, run: &mut Run, head: &Head, id: Id) -> Result<(), String> {
        let name = head.branch.as_ref().map_or("HEAD".into(), |b| format!("refs/heads/{b}"));
        self.write_reference(run, &name, id)
    }

    fn write_reference(&mut self, run: &mut Run, name: &str, id: Id) -> Result<(), String> {
        let mut folder = self.at("");
        for part in name.split('/').rev().skip(1).collect::<Vec<_>>().into_iter().rev() {
            folder = format!("{}/{part}", folder.trim_end_matches('/'));
            if run.os.info(&folder).is_err() {
                run.os.make_dir(&folder)?;
            }
        }
        run.os.write(&self.at(name), format!("{}\n", hex(&id)).as_bytes())
    }

    // ---- The index and the files

    fn index(&mut self, run: &mut Run) -> Result<BTreeMap<String, Staged>, String> {
        let file = self.at("index");
        if run.os.info(&file).is_err() {
            return Ok(BTreeMap::new());
        }
        let data = run.os.read(&file, MAX_PACK)?;
        Ok(git::index(&data)?.into_iter().map(|s| (s.path.clone(), s)).collect())
    }

    fn write_index(&mut self, run: &mut Run, index: BTreeMap<String, Staged>) -> Result<(), String> {
        let list: Vec<Staged> = index.into_values().collect();
        run.os.write(&self.at("index"), &git::write_index(&list))
    }

    /// The files there are, with their sizes. New ones that `.gitignore` names are left out.
    fn working(&mut self, run: &mut Run, known: &BTreeMap<String, Staged>) -> Result<BTreeMap<String, u64>, String> {
        let root = if self.root.is_empty() { "/".into() } else { self.root.clone() };
        let rules = run.os.read(&format!("{}/.gitignore", self.root), 1 << 20).unwrap_or_default();
        let rules = String::from_utf8_lossy(&rules).into_owned();
        let rules: Vec<&str> = rules.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).collect();
        let start = if root == "/" { 1 } else { root.len() + 1 };
        let mut out = BTreeMap::new();
        let mut skip: Vec<String> = Vec::from([".git/".into()]);
        for (path, item, _) in run.walk(&root, usize::MAX)? {
            let Some(path) = path.get(start..).filter(|p| !p.is_empty()) else { continue };
            if path == ".git" || skip.iter().any(|s| path.starts_with(s.as_str())) {
                continue;
            }
            let ignored = ignored(&rules, path, item.dir);
            // Files in an ignored folder can still be known to Git.
            if item.dir {
                let inside = format!("{path}/");
                if ignored && known.range(inside.clone()..).next().is_none_or(|(k, _)| !k.starts_with(&inside)) {
                    skip.push(inside);
                }
            } else if !ignored || known.contains_key(path) {
                out.insert(path.into(), item.size);
            }
        }
        Ok(out)
    }

    fn differs(&mut self, run: &mut Run, s: &Staged, size: u64) -> Result<bool, String> {
        if s.mode == OTHER {
            return Ok(false);
        }
        if s.size as u64 != size && s.size != 0 {
            return Ok(true);
        }
        run.check()?;
        let data = run.os.read(&format!("{}/{}", self.root, s.path), git::MAX_OBJECT)?;
        Ok(git::name(Kind::Blob, &data) != s.id)
    }

    /// (what differs from the last commit in the index, and between index and files).
    #[allow(clippy::type_complexity)]
    fn changes(&mut self, run: &mut Run) -> Result<(Vec<(char, String)>, Vec<(char, String)>), String> {
        let (old, index) = (self.head_files(run)?, self.index(run)?);
        let there = self.working(run, &index)?;
        let (mut ready, mut not) = (Vec::new(), Vec::new());
        for path in old.keys().chain(index.keys()).collect::<BTreeSet<_>>() {
            match (old.get(path), index.get(path)) {
                (None, Some(_)) => ready.push(('A', path.clone())),
                (Some(_), None) => ready.push(('D', path.clone())),
                (Some(a), Some(b)) if *a != (b.mode, b.id) => ready.push(('M', path.clone())),
                _ => {}
            }
        }
        for path in index.keys().chain(there.keys()).collect::<BTreeSet<_>>() {
            match (index.get(path), there.get(path)) {
                (None, _) => not.push(('?', path.clone())),
                (Some(s), None) if s.mode != OTHER => not.push(('D', path.clone())),
                (Some(s), Some(&size)) if self.differs(run, s, size)? => not.push(('M', path.clone())),
                _ => {}
            }
        }
        Ok((ready, not))
    }

    fn status(&mut self, run: &mut Run) -> Res {
        let head = self.head(run)?;
        let (ready, not) = self.changes(run)?;
        let place = match (&head.branch, head.id) {
            (Some(b), Some(_)) => format!("on {b}"),
            (Some(b), None) => format!("on {b}, no commits yet"),
            (None, Some(id)) => format!("at {}, on no branch", &hex(&id)[..8]),
            (None, None) => return Err("the repository has no HEAD".into()),
        };
        say!(run, "{place}{}", if ready.is_empty() && not.is_empty() { ", nothing to commit" } else { "" });
        // The same letters as `git status --short`: index first, then files.
        for path in ready.iter().chain(&not).map(|c| &c.1).collect::<BTreeSet<_>>() {
            let of = |l: &[(char, String)]| l.iter().find(|c| c.1 == *path).map(|c| c.0);
            let (a, b) = match (of(&ready), of(&not)) {
                (_, Some('?')) => ("?".into(), "?".into()),
                (a, b) => (a.map_or(" ".into(), |c| c.to_string()), b.map_or(" ".into(), |c| c.to_string())),
            };
            say!(run, "{}{} {path}", run.tint("32", &a), run.tint("31", &b));
        }
        Ok(0)
    }

    fn stage(&mut self, run: &mut Run, index: &mut BTreeMap<String, Staged>, path: &str) -> Result<(), String> {
        let data = run.os.read(&format!("{}/{path}", self.root), git::MAX_OBJECT).map_err(|e| format!("{path}: {e}"))?;
        let id = self.keep(run, Kind::Blob, &data)?;
        // This system has no right to run a file, so what others gave it stays.
        let mode = index.get(path).map_or(FILE, |s| s.mode);
        index.insert(path.into(), Staged { path: path.into(), mode, id, size: data.len() as u32 });
        Ok(())
    }

    fn add(&mut self, run: &mut Run, paths: &[String]) -> Res {
        if paths.is_empty() {
            return Err("say what to add, for example: git add .".into());
        }
        let mut index = self.index(run)?;
        let there = self.working(run, &index)?;
        for p in paths {
            let path = self.inside(run, p)?;
            let below = if path.is_empty() { String::new() } else { format!("{path}/") };
            let of = |k: &String| *k == path || k.starts_with(&below);
            let new: Vec<String> = there.keys().filter(|k| of(k)).cloned().collect();
            let gone: Vec<String> = index.iter().filter(|(k, s)| of(k) && !there.contains_key(*k) && s.mode != OTHER).map(|(k, _)| k.clone()).collect();
            if new.is_empty() && gone.is_empty() && !path.is_empty() {
                return Err(format!("{p}: no such file, or .gitignore names it"));
            }
            gone.iter().for_each(|k| drop(index.remove(k)));
            for path in new {
                match index.get(&path).cloned() {
                    Some(s) if !self.differs(run, &s, there[&path])? => {}
                    _ => self.stage(run, &mut index, &path)?,
                }
            }
        }
        self.write_index(run, index)?;
        Ok(0)
    }

    /// Add what changed in files that Git knows, for `commit -a`.
    fn add_known(&mut self, run: &mut Run) -> Result<(), String> {
        let mut index = self.index(run)?;
        for (what, path) in self.changes(run)?.1 {
            match what {
                'M' => self.stage(run, &mut index, &path)?,
                'D' => drop(index.remove(&path)),
                _ => {}
            }
        }
        self.write_index(run, index)
    }

    fn commit(&mut self, run: &mut Run, text: &str) -> Res {
        let get = |r: &mut Self, run: &mut Run, key: &str| {
            r.setting(run, key).ok_or_else(|| format!("tell Git who you are first: git config {key} \"...\""))
        };
        let (name, mail) = (get(self, run, "user.name")?, get(self, run, "user.email")?);
        let head = self.head(run)?;
        let index = self.index(run)?;
        let files: Vec<_> = index.values().map(|s| (s.path.clone(), s.mode, s.id)).collect();
        let mut tree = Id::default();
        for (id, data) in git::trees(&files) {
            self.keep(run, Kind::Tree, &data)?;
            tree = id;
        }
        if match head.id {
            Some(id) => self.read_commit(run, &id)?.tree == tree,
            None => files.is_empty(),
        } {
            return Err("nothing to commit; choose files with: git add".into());
        }
        let author = format!("{name} <{mail}> {} +0000", run.os.time());
        let new = Commit { tree, parents: head.id.into_iter().collect(), author, text: format!("{}\n", text.trim_end()) };
        let id = self.keep(run, Kind::Commit, &git::write_commit(&new))?;
        self.advance(run, &head, id)?;
        say!(run, "[{} {}] {}", head.branch.as_deref().unwrap_or("no branch"), &hex(&id)[..8], text.lines().next().unwrap_or(""));
        Ok(0)
    }

    // ---- Looking back

    fn log(&mut self, run: &mut Run, args: &[String]) -> Res {
        let args: Vec<String> = args.iter().map(|a| if a == "--oneline" { "-1l".to_string() } else { a.clone() }).collect();
        let short = args.iter().any(|a| a == "-1l");
        let args: Vec<String> = args.into_iter().filter(|a| a != "-1l").collect();
        let o = run.options(&args, "n:")?;
        let most = o.number('n', usize::MAX)?;
        let start = self.resolve(run, o.rest.first().map_or("HEAD", |s| s.as_str()))?;
        // The latest of those that are known comes next.
        let first = self.read_commit(run, &start)?;
        let when = |c: &Commit| c.author.rsplit(' ').nth(1).and_then(|t| t.parse::<u64>().ok()).unwrap_or(0);
        let (mut todo, mut seen) = (BTreeMap::from([((when(&first), start), first)]), BTreeSet::from([start]));
        for _ in 0..most {
            let Some(((seconds, id), c)) = todo.pop_last() else { break };
            let title = c.text.lines().next().unwrap_or("");
            if short {
                say!(run, "{} {title}", run.tint("33", &hex(&id)[..8]));
            } else {
                say!(run, "{}", run.tint("33", &format!("commit {}", hex(&id))));
                let who = c.author.rsplitn(3, ' ').last().unwrap_or("");
                say!(run, "Author: {who}\nDate:   {}\n", time::stamp(seconds));
                for l in c.text.trim_end().lines() {
                    say!(run, "    {l}");
                }
                say!(run, "");
            }
            for p in c.parents {
                if seen.insert(p) {
                    // A clone can lack what lies further back.
                    if let Ok(c) = self.read_commit(run, &p) {
                        todo.insert((when(&c), p), c);
                    }
                }
            }
        }
        Ok(0)
    }

    fn compare(&mut self, run: &mut Run, old: &Files, new: &Files) -> Result<(), String> {
        for path in old.keys().chain(new.keys()).collect::<BTreeSet<_>>() {
            let (a, b) = (old.get(path), new.get(path));
            if a.map(|f| f.1) == b.map(|f| f.1) {
                continue;
            }
            let a = a.map(|f| self.blob(run, *f)).transpose()?;
            let b = b.map(|f| self.blob(run, *f)).transpose()?;
            unified(run, path, a.as_deref(), b.as_deref())?;
        }
        Ok(())
    }

    fn show(&mut self, run: &mut Run, name: &str) -> Res {
        let id = self.resolve(run, name)?;
        self.log(run, &["log".into(), "-n1".into(), hex(&id)])?;
        let c = self.read_commit(run, &id)?;
        let new = self.files(run, c.tree)?;
        let old = match c.parents.first() {
            Some(p) => {
                let tree = self.read_commit(run, p)?.tree;
                self.files(run, tree)?
            }
            None => Files::new(),
        };
        self.compare(run, &old, &new)?;
        Ok(0)
    }

    fn diff(&mut self, run: &mut Run, args: &[String]) -> Res {
        let staged = args.iter().any(|a| a == "--cached" || a == "--staged");
        let paths = args.iter().filter(|a| !a.starts_with("--")).map(|p| self.inside(run, p)).collect::<Result<Vec<_>, _>>()?;
        let wanted = |p: &str| paths.is_empty() || paths.iter().any(|w| w.is_empty() || p == w || p.strip_prefix(w.as_str()).is_some_and(|r| r.starts_with('/')));
        let index = self.index(run)?;
        if staged {
            let mut old = self.head_files(run)?;
            old.retain(|k, _| wanted(k));
            let new: Files = index.into_iter().filter(|(k, _)| wanted(k)).map(|(k, s)| (k, (s.mode, s.id))).collect();
            self.compare(run, &old, &new)?;
            return Ok(0);
        }
        for (what, path) in self.changes(run)?.1 {
            if what == '?' || !wanted(&path) {
                continue;
            }
            let s = &index[&path];
            let old = self.blob(run, (s.mode, s.id))?;
            let new = if what == 'D' { None } else { Some(run.os.read(&format!("{}/{path}", self.root), git::MAX_OBJECT)?) };
            unified(run, &path, Some(&old), new.as_deref())?;
        }
        Ok(0)
    }

    // ---- Branches

    fn branch(&mut self, run: &mut Run, new: Option<&String>) -> Res {
        let head = self.head(run)?;
        let Some(name) = new else {
            let mut names: BTreeSet<String> = BTreeSet::new();
            let folder = self.at("refs/heads");
            let below = run.walk(&folder, usize::MAX).unwrap_or_default();
            names.extend(below.iter().filter(|(_, i, _)| !i.dir).filter_map(|(p, ..)| p.strip_prefix(&folder)).map(|p| p.trim_start_matches('/').into()));
            let packed = self.text(run, "packed-refs").unwrap_or_default();
            names.extend(packed.lines().filter_map(|l| l.split_once(" refs/heads/")).map(|(_, n)| n.into()));
            for n in names {
                let here = head.branch.as_ref() == Some(&n);
                say!(run, "{}", if here { run.tint("32", &format!("* {n}")) } else { format!("  {n}") });
            }
            return Ok(0);
        };
        let id = head.id.ok_or("make a commit first")?;
        self.new_branch(run, name, id)?;
        Ok(0)
    }

    fn new_branch(&mut self, run: &mut Run, name: &str, id: Id) -> Result<(), String> {
        let good = |p: &str| !p.is_empty() && !p.starts_with(['.', '-']) && !p.ends_with(".lock") && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.+".contains(&b));
        if !name.split('/').all(good) || name == "HEAD" {
            return Err(format!("'{name}' cannot be the name of a branch"));
        }
        let full = format!("refs/heads/{name}");
        if self.reference(run, &full).is_some() {
            return Err(format!("there is a branch {name} already"));
        }
        self.write_reference(run, &full, id)
    }

    fn switch(&mut self, run: &mut Run, name: &str, new: bool) -> Res {
        let head = self.head(run)?;
        if new {
            match head.id {
                Some(id) => self.new_branch(run, name, id)?,
                None => return Err("make a commit first".into()),
            }
        } else {
            let id = self.resolve(run, name)?;
            self.go(run, id)?;
        }
        let branch = self.reference(run, &format!("refs/heads/{name}")).is_some();
        let text = if branch { format!("ref: refs/heads/{name}\n") } else { format!("{}\n", hex(&self.resolve(run, name)?)) };
        run.os.write(&self.at("HEAD"), text.as_bytes())?;
        say!(run, "{}", if branch { format!("on {name}") } else { format!("at {name}, on no branch: commits here belong to none") });
        Ok(0)
    }

    /// Change the files and the index to those of a commit. Refuses to touch a file
    /// with changes that are not in any commit.
    fn go(&mut self, run: &mut Run, id: Id) -> Result<(), String> {
        let tree = self.read_commit(run, &id)?.tree;
        let (old, new) = (self.head_files(run)?, self.files(run, tree)?);
        let (ready, not) = self.changes(run)?;
        for path in old.keys().chain(new.keys()).filter(|p| old.get(*p) != new.get(*p)) {
            if ready.iter().chain(&not).any(|c| c.1 == *path) {
                return Err(format!("{path} has changes that would be lost; commit them, or drop them with: git restore"));
            }
        }
        let mut index = self.index(run)?;
        for path in old.keys().filter(|p| !new.contains_key(*p)) {
            index.remove(path);
            self.drop_file(run, path)?;
        }
        for (path, &file) in new.iter().filter(|(p, f)| old.get(*p) != Some(f)) {
            self.put_file(run, &mut index, path, file)?;
        }
        self.write_index(run, index)
    }

    fn drop_file(&mut self, run: &mut Run, path: &str) -> Result<(), String> {
        run.os.remove(&format!("{}/{path}", self.root))?;
        // And folders that are empty now.
        let mut path = path;
        while let Some((folder, _)) = path.rsplit_once('/') {
            if run.os.remove(&format!("{}/{folder}", self.root)).is_err() {
                break;
            }
            path = folder;
        }
        Ok(())
    }

    fn put_file(&mut self, run: &mut Run, index: &mut BTreeMap<String, Staged>, path: &str, file: (u32, Id)) -> Result<(), String> {
        let mut size = 0;
        if file.0 == LINK {
            run.note(&format!("{path} is a link, written as a file with its target"));
        }
        if file.0 != OTHER {
            let data = self.blob(run, file)?;
            size = data.len() as u32;
            for (i, _) in path.match_indices('/') {
                let folder = format!("{}/{}", self.root, &path[..i]);
                if run.os.info(&folder).is_err() {
                    run.os.make_dir(&folder)?;
                }
            }
            run.os.write(&format!("{}/{path}", self.root), &data)?;
        }
        index.insert(path.into(), Staged { path: path.into(), mode: file.0, id: file.1, size });
        Ok(())
    }

    /// Take files back from the index, or with `staged` the index back from the last commit.
    fn restore(&mut self, run: &mut Run, paths: &[String], staged: bool) -> Res {
        if paths.is_empty() {
            return Err("say which files to take back".into());
        }
        let mut index = self.index(run)?;
        let old = if staged { self.head_files(run)? } else { index.iter().map(|(k, s)| (k.clone(), (s.mode, s.id))).collect() };
        for p in paths {
            let path = self.inside(run, p)?;
            let below = if path.is_empty() { String::new() } else { format!("{path}/") };
            let of = |k: &String| *k == path || k.starts_with(&below);
            let mut any = false;
            for (k, &file) in old.iter().filter(|(k, _)| of(k)) {
                any = true;
                if staged {
                    let size = self.blob(run, file)?.len() as u32;
                    index.insert(k.clone(), Staged { path: k.clone(), mode: file.0, id: file.1, size });
                } else {
                    self.put_file(run, &mut index, k, file)?;
                }
            }
            if staged {
                let gone: Vec<String> = index.keys().filter(|k| of(k) && !old.contains_key(*k)).cloned().collect();
                any |= !gone.is_empty();
                gone.iter().for_each(|k| drop(index.remove(k)));
            }
            if !any {
                return Err(format!("{p}: Git does not know it"));
            }
        }
        self.write_index(run, index)?;
        Ok(0)
    }

    /// Go on to a branch that holds all commits of this one and more.
    fn forward(&mut self, run: &mut Run, from: &str) -> Res {
        let to = self.resolve(run, from)?;
        let head = self.head(run)?;
        let mut ahead = head.id.is_none();
        let (mut todo, mut seen) = (Vec::from([to]), BTreeSet::new());
        while let (Some(id), false) = (todo.pop(), ahead) {
            ahead = head.id == Some(id);
            if seen.insert(id) {
                todo.extend(self.read_commit(run, &id)?.parents);
            }
        }
        if !ahead {
            return Err(format!("both have commits the other lacks; IronMind only merges when {from} is ahead"));
        }
        self.go(run, to)?;
        self.advance(run, &head, to)?;
        say!(run, "now at {}", &hex(&to)[..8]);
        Ok(0)
    }

    // ---- Settings

    /// `section.name` from the repository's settings, or the user's.
    fn setting(&mut self, run: &mut Run, key: &str) -> Option<String> {
        let (section, name) = key.split_once('.')?;
        let home = run.var("HOME").unwrap_or("/".into());
        let files = [self.at("config"), format!("{}/.gitconfig", home.trim_end_matches('/'))];
        files.iter().find_map(|f| {
            let text = String::from_utf8(run.os.read(f, 1 << 20).ok()?).ok()?;
            let mut here = false;
            let mut found = None;
            for l in text.lines().map(str::trim) {
                if let Some(s) = l.strip_prefix('[') {
                    here = s.trim_end_matches(']').eq_ignore_ascii_case(section);
                } else if let (true, Some((n, v))) = (here, l.split_once('=')) {
                    if n.trim().eq_ignore_ascii_case(name) {
                        found = Some(v.trim().trim_matches('"').to_string());
                    }
                }
            }
            found
        })
    }

    fn config(&mut self, run: &mut Run, args: &[String]) -> Res {
        match args {
            [key] => {
                let Some(v) = self.setting(run, key) else { return Ok(1) };
                say!(run, "{v}");
                Ok(0)
            }
            [key, value] => {
                let (section, name) = key.split_once('.').filter(|(s, n)| crate::is_name(s) && crate::is_name(n)).ok_or("a setting looks like user.name")?;
                if value.contains(['\n', '"', '\\']) {
                    return Err("the value has characters that do not work here".into());
                }
                // Later ones win, for every Git.
                let file = self.at("config");
                let mut text = run.os.read(&file, 1 << 20).unwrap_or_default();
                text.extend(format!("[{section}]\n\t{name} = \"{value}\"\n").as_bytes());
                run.os.write(&file, &text)?;
                Ok(0)
            }
            _ => Err("usage: git config <user.name | user.email> [value]".into()),
        }
    }
}

/// Whether the rules of `.gitignore` name this path. The last one that fits counts.
/// shortcut: only the file in the repository's own folder, and `*` in it also fits "/".
fn ignored(rules: &[&str], path: &str, dir: bool) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let hit = rules.iter().rev().find(|r| {
        let r = r.trim_start_matches('!');
        let (r, only_dirs) = (r.trim_end_matches('/'), r.ends_with('/'));
        (dir || !only_dirs) && if r.contains('/') { fits(r.trim_start_matches('/'), path, false) } else { fits(r, name, false) }
    });
    hit.is_some_and(|r| !r.starts_with('!'))
}
