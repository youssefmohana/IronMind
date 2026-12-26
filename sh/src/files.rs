//! Commands that work with files and folders.

use crate::run::{Res, Run, MAX_WORDS};
use crate::{resolve, say, Item, READ, WRITE};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

/// The last part of a path.
pub fn base(path: &str) -> &str {
    let path = path.trim_end_matches('/');
    match path.rsplit('/').next() {
        Some("") | None => "/",
        Some(name) => name,
    }
}

/// Everything before the last part.
fn parent(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rsplit_once('/') {
        Some(("", _)) => "/",
        Some((p, _)) => p,
        None if trimmed.is_empty() && !path.is_empty() => "/",
        None => ".",
    }
}

fn inside(folder: &str, name: &str) -> String {
    format!("{}/{name}", folder.trim_end_matches('/'))
}

/// 1536 becomes 1.5K.
pub fn human(n: u64) -> String {
    if n < 1024 {
        return n.to_string();
    }
    let (mut value, mut unit) = (n * 10 / 1024, 0);
    while value >= 10240 {
        value /= 1024;
        unit += 1;
    }
    let letter = ["K", "M", "G", "T", "P", "E"][unit];
    if value < 100 {
        format!("{}.{}{letter}", value / 10, value % 10)
    } else {
        format!("{}{letter}", value / 10)
    }
}

/// Show names in as many columns as fit. Each has its text with colors, too.
pub fn columns(run: &mut Run, names: &[(String, String)]) -> Result<(), String> {
    if run.piped() {
        for n in names {
            say!(run, "{}", n.0);
        }
        return Ok(());
    }
    let lengths: Vec<usize> = names.iter().map(|n| n.0.chars().count() + 2).collect();
    let width = run.sh.width.max(20);
    let mut rows = 1;
    let widths = loop {
        let widths: Vec<usize> = lengths.chunks(rows).map(|c| c.iter().copied().max().unwrap_or(0)).collect();
        if rows >= names.len() || widths.iter().sum::<usize>() <= width + 1 {
            break widths;
        }
        rows += 1;
    };
    for row in 0..rows.min(names.len()) {
        let mut line = String::new();
        let mut gap = 0;
        for (col, w) in widths.iter().enumerate() {
            let Some((name, tinted)) = names.get(col * rows + row) else { break };
            line.extend(core::iter::repeat_n(' ', gap));
            line += tinted;
            gap = w - name.chars().count();
        }
        say!(run, "{line}");
    }
    Ok(())
}

impl Run<'_> {
    /// A file name in the color of its kind.
    fn named(&self, item: &Item) -> (String, String) {
        let plain = if item.dir && !self.piped() { format!("{}/", item.name) } else { item.name.clone() };
        let code = match item.name.rsplit_once('.') {
            _ if item.dir => "1;34",
            Some((_, "sh")) => "32",
            Some((_, "gguf" | "rnn")) => "35",
            _ => return (plain.clone(), plain),
        };
        let tinted = self.tint(code, &plain);
        (plain, tinted)
    }

    fn is_dir(&mut self, path: &str) -> bool {
        let full = self.path(path);
        self.os.info(&full).is_ok_and(|i| i.dir)
    }

    fn exists(&mut self, path: &str) -> bool {
        let full = self.path(path);
        self.os.info(&full).is_ok()
    }

    fn info(&mut self, path: &str) -> Result<Item, String> {
        let full = self.path(path);
        self.os.info(&full).map_err(|e| format!("{path}: {e}"))
    }

    /// Everything in a folder and below, as written paths. Parents come first.
    pub fn walk(&mut self, start: &str, deepest: usize) -> Result<Vec<(String, Item, usize)>, String> {
        let full = self.path(start);
        let item = self.info(start)?;
        if !item.dir || deepest == 0 {
            return Ok(Vec::from([(start.to_string(), item, 0)]));
        }
        if let Some(all) = self.os.walk(&full) {
            let mut all = all.map_err(|e| format!("{start}: {e}"))?;
            // The order of the walk below: parents first, then names in order.
            all.sort_by(|a, b| a.0.split('/').cmp(b.0.split('/')));
            let base = full.trim_end_matches('/').len();
            let mut out = Vec::from([(start.to_string(), item, 0)]);
            for (path, item) in all {
                let rest = path.get(base + 1..).unwrap_or("");
                let depth = rest.split('/').count();
                if depth <= deepest && !rest.is_empty() {
                    if out.len() > MAX_WORDS {
                        return Err("there are too many files".into());
                    }
                    out.push((inside(start, rest), item, depth));
                }
            }
            return Ok(out);
        }
        let mut out = Vec::new();
        let mut todo = Vec::from([(start.to_string(), self.info(start)?, 0)]);
        while let Some((path, item, depth)) = todo.pop() {
            self.check()?;
            if out.len() > MAX_WORDS {
                return Err("there are too many files".into());
            }
            if item.dir && depth < deepest {
                let full = self.path(&path);
                let mut list = self.os.list(&full).map_err(|e| format!("{path}: {e}"))?;
                list.sort_by(|a, b| b.name.cmp(&a.name));
                todo.extend(list.into_iter().map(|i| (inside(&path, &i.name), i, depth + 1)));
            }
            out.push((path, item, depth));
        }
        Ok(out)
    }

    /// Where something ends up: inside `to` if that is a folder.
    fn target(&mut self, from: &str, to: &str) -> String {
        if self.is_dir(to) {
            inside(to, base(&self.path(from)))
        } else {
            to.into()
        }
    }
}

pub fn ls(run: &mut Run, args: &[String]) -> Res {
    let o = run.options(args, "laAhr1RSdFt")?;
    let mut paths = o.rest.clone();
    if paths.is_empty() {
        paths.push(".".into());
    }
    let (mut files, mut folders) = (Vec::new(), Vec::new());
    for p in paths {
        match run.info(&p) {
            Ok(i) if i.dir && !o.has('d') => folders.push(p),
            Ok(i) => files.push(Item { name: p, ..i }),
            Err(e) => run.complain("ls", &e),
        }
    }
    let headings = folders.len() + files.len() > 1 || o.has('R');
    let show = |run: &mut Run, mut items: Vec<Item>| -> Result<(), String> {
        items.sort_by(|a, b| a.name.cmp(&b.name));
        if o.has('S') {
            items.sort_by_key(|i| core::cmp::Reverse(i.size));
        }
        if o.has('r') {
            items.reverse();
        }
        if !o.has('l') {
            let names: Vec<_> = items.iter().map(|i| run.named(i)).collect();
            if o.has('1') {
                for n in names {
                    say!(run, "{}", n.1);
                }
                return Ok(());
            }
            return columns(run, &names);
        }
        let size = |i: &Item| match (i.dir, o.has('h')) {
            (true, _) => String::from("-"),
            (_, true) => human(i.size),
            _ => i.size.to_string(),
        };
        let width = items.iter().map(|i| size(i).len()).max().unwrap_or(1);
        let owners = items.iter().filter_map(|i| i.owner.as_ref()).map(|o| o.len()).max();
        for i in &items {
            match (&i.owner, owners) {
                (Some(owner), Some(w)) => {
                    say!(run, "{}  {owner:<w$}  {:>width$}  {}", rights(i), size(i), run.named(i).1)
                }
                _ => {
                    let kind = if i.dir { "dir " } else { "file" };
                    say!(run, "{kind}  {:>width$}  {}", size(i), run.named(i).1);
                }
            }
        }
        Ok(())
    };
    let some = !files.is_empty();
    if some {
        show(run, files)?;
    }
    let mut todo: Vec<String> = folders.into_iter().rev().collect();
    let mut first = !some;
    while let Some(path) = todo.pop() {
        if headings {
            if !first {
                say!(run, "");
            }
            say!(run, "{path}:");
        }
        first = false;
        let full = run.path(&path);
        let mut items = run.os.list(&full).map_err(|e| format!("{path}: {e}"))?;
        if !o.has('a') && !o.has('A') {
            items.retain(|i| !i.name.starts_with('.'));
        }
        if o.has('R') {
            let mut below: Vec<String> = items.iter().filter(|i| i.dir).map(|i| inside(&path, &i.name)).collect();
            below.sort_by(|a, b| b.cmp(a));
            todo.append(&mut below);
        }
        show(run, items)?;
    }
    Ok(0)
}

pub fn cd(run: &mut Run, args: &[String]) -> Res {
    let to = match args.get(1).map(String::as_str) {
        None => run.var("HOME").unwrap_or("/".into()),
        Some("-") => {
            let before = run.sh.before.clone();
            say!(run, "{before}");
            before
        }
        Some(p) => p.into(),
    };
    if !run.info(&to)?.dir {
        return Err(format!("{to}: that is not a folder"));
    }
    let full = run.path(&to);
    run.sh.before = core::mem::replace(&mut run.sh.folder, full);
    Ok(0)
}

pub fn pwd(run: &mut Run, _: &[String]) -> Res {
    say!(run, "{}", run.sh.folder);
    Ok(0)
}

pub fn cat(run: &mut Run, args: &[String]) -> Res {
    let o = run.options(args, "n")?;
    let mut line = 1;
    for (_, data) in run.inputs("cat", &o.rest)? {
        if !run.piped() && data.contains(&0) {
            return Err("that is not a text file, try: hexdump".into());
        }
        if o.has('n') {
            for l in crate::text::lines(&data) {
                run.emit(format!("{line:>6}  ").as_bytes())?;
                run.emit(l)?;
                run.emit(b"\n")?;
                line += 1;
            }
            continue;
        }
        for part in data.chunks(16 << 10) {
            run.emit(part)?;
        }
        // Start the prompt on its own line.
        if !run.piped() && data.last().is_some_and(|b| *b != b'\n') {
            run.emit(b"\n")?;
        }
    }
    Ok(0)
}

pub fn touch(run: &mut Run, args: &[String]) -> Res {
    if args.len() < 2 {
        return Err("give it a file name".into());
    }
    for f in &args[1..] {
        if !run.exists(f) {
            run.write(f, b"")?;
        }
    }
    Ok(0)
}

pub fn mkdir(run: &mut Run, args: &[String]) -> Res {
    let o = run.options(args, "pv")?;
    if o.rest.is_empty() {
        return Err("give it a folder name".into());
    }
    for f in &o.rest {
        let full = run.path(f);
        let mut todo = Vec::from([full.as_str()]);
        if o.has('p') {
            let mut at = full.as_str();
            while parent(at) != "/" {
                at = parent(at);
                todo.push(at);
            }
        }
        for path in todo.into_iter().rev() {
            if o.has('p') && run.os.info(path).is_ok_and(|i| i.dir) {
                continue;
            }
            match run.os.make_dir(path) {
                Ok(()) if o.has('v') => say!(run, "made {path}"),
                Ok(()) => {}
                Err(e) => {
                    run.complain("mkdir", &format!("{f}: {e}"));
                    break;
                }
            }
        }
    }
    Ok(0)
}

pub fn rmdir(run: &mut Run, args: &[String]) -> Res {
    for f in &args[1..] {
        if !run.info(f)?.dir {
            return Err(format!("{f}: that is not a folder"));
        }
        let full = run.path(f);
        run.os.remove(&full).map_err(|e| format!("{f}: {e}"))?;
    }
    Ok(0)
}

pub fn rm(run: &mut Run, args: &[String]) -> Res {
    let o = run.options(args, "rRfv")?;
    let deep = o.has('r') || o.has('R');
    if o.rest.is_empty() && !o.has('f') {
        return Err("give it a file name".into());
    }
    if deep {
        return run.whole("rm", |run| delete(run, args));
    }
    delete(run, args)
}

fn delete(run: &mut Run, args: &[String]) -> Res {
    let o = run.options(args, "rRfv")?;
    let deep = o.has('r') || o.has('R');
    for f in &o.rest {
        let full = run.path(f);
        if full == "/" {
            return Err("that is the whole disk. To erase it: format --erase".into());
        }
        let item = match run.os.info(&full) {
            Ok(i) => i,
            Err(_) if o.has('f') => continue,
            Err(e) => {
                run.complain("rm", &format!("{f}: {e}"));
                continue;
            }
        };
        let list = if item.dir && deep { run.walk(f, usize::MAX)? } else { Vec::from([(f.clone(), item, 0)]) };
        for (path, ..) in list.into_iter().rev() {
            run.check()?;
            let full = run.path(&path);
            match run.os.remove(&full) {
                Ok(()) if o.has('v') => say!(run, "removed {path}"),
                Ok(()) => {}
                Err(e) => {
                    run.complain("rm", &format!("{path}: {e}"));
                    break;
                }
            }
        }
        // Do not stay in a folder that is gone.
        while run.os.info(&run.sh.folder.clone()).is_err() && run.sh.folder != "/" {
            run.sh.folder = resolve(&run.sh.folder, "..");
        }
    }
    Ok(0)
}

pub fn mv(run: &mut Run, args: &[String]) -> Res {
    let o = run.options(args, "fnv")?;
    let Some((to, from)) = o.rest.split_last().filter(|(_, f)| !f.is_empty()) else {
        return Err("say what to move and where: mv <from> <to>".into());
    };
    if from.len() > 1 && !run.is_dir(to) {
        return Err(format!("{to}: that is not a folder"));
    }
    for f in from {
        let goal = run.target(f, to);
        let (a, b) = (run.path(f), run.path(&goal));
        if a == b {
            return Err(format!("{f}: that is the same place"));
        }
        let item = run.info(f)?;
        if let Ok(old) = run.os.info(&b) {
            if o.has('n') {
                continue;
            }
            if item.dir || old.dir {
                return Err(format!("{goal}: that name is already in use"));
            }
            run.os.remove(&b).map_err(|e| format!("{goal}: {e}"))?;
        }
        run.os.rename(&a, &b).map_err(|e| format!("{f}: {e}"))?;
        if o.has('v') {
            say!(run, "{f} -> {goal}");
        }
    }
    Ok(0)
}

/// Larger than other commands allow, for models.
const COPY: usize = 32 << 20;

pub fn cp(run: &mut Run, args: &[String]) -> Res {
    let o = run.options(args, "rRafnv")?;
    if o.has('r') || o.has('R') || o.has('a') {
        return run.whole("cp", |run| copy(run, args));
    }
    copy(run, args)
}

fn copy(run: &mut Run, args: &[String]) -> Res {
    let o = run.options(args, "rRafnv")?;
    let deep = o.has('r') || o.has('R') || o.has('a');
    let Some((to, from)) = o.rest.split_last().filter(|(_, f)| !f.is_empty()) else {
        return Err("say what to copy and where: cp <from> <to>".into());
    };
    if from.len() > 1 && !run.is_dir(to) {
        return Err(format!("{to}: that is not a folder"));
    }
    for f in from {
        let goal = run.target(f, to);
        let (a, b) = (run.path(f), run.path(&goal));
        let item = run.info(f)?;
        if item.dir && !deep {
            run.complain("cp", &format!("{f}: that is a folder, use: cp -r"));
            continue;
        }
        if a == b || item.dir && (b.clone() + "/").starts_with(&(a.trim_end_matches('/').to_string() + "/")) {
            return Err(format!("{f}: cannot copy it into itself"));
        }
        for (path, item, _) in run.walk(&a, usize::MAX)? {
            run.check()?;
            let new = b.clone() + &path[a.len()..];
            let known = run.os.info(&new);
            let result = if item.dir {
                if known.is_ok_and(|i| i.dir) { Ok(()) } else { run.os.make_dir(&new) }
            } else if known.is_ok() && o.has('n') {
                Ok(())
            } else {
                run.os.read(&path, COPY).and_then(|data| run.os.write(&new, &data))
            };
            result.map_err(|e| format!("{path}: {e}"))?;
            if o.has('v') {
                say!(run, "{path} -> {new}");
            }
        }
    }
    Ok(0)
}

/// Like Linux shows them. The owner always reads and writes; everyone else
/// (Linux's group and others) has `mode`. Folders show x where they can be read.
fn rights(i: &Item) -> String {
    let (r, w) = (i.mode & READ != 0, i.mode & WRITE != 0);
    let other = match (i.dir, r, w) {
        (true, true, true) => "rwx",
        (true, true, false) => "r-x",
        (false, true, true) => "rw-",
        (false, true, false) => "r--",
        (_, false, true) => "-w-",
        _ => "---",
    };
    format!("{}{}{other}{other}", if i.dir { 'd' } else { '-' }, if i.dir { "rwx" } else { "rw-" })
}

/// The rights of everyone but the owner that a `chmod` mode leads to: 644, 600,
/// 666, o+r, a-w, go=r and the like. Only the last digit and the bits of
/// everyone else count, as owners always read and write.
pub fn parse_mode(text: &str, old: u8) -> Result<u8, String> {
    let bad = || format!("{text}: not a mode, try 644, 600, 666, o+r or a-w");
    if text.len() == 3 && text.bytes().all(|b| (b'0'..=b'7').contains(&b)) {
        let d = text.as_bytes()[2] - b'0';
        return Ok(if d & 4 != 0 { READ } else { 0 } | if d & 2 != 0 { WRITE } else { 0 });
    }
    let at = text.find(['+', '-', '=']).ok_or_else(bad)?;
    let (who, rest) = text.split_at(at);
    if !who.chars().all(|c| "ugoa".contains(c)) {
        return Err(bad());
    }
    if who == "u" {
        return Err("owners always read and write, give rights with o+r or a+w".into());
    }
    let (op, what) = rest.split_at(1);
    if what.is_empty() || !what.chars().all(|c| "rwx".contains(c)) {
        return Err(bad());
    }
    let bits = if what.contains('r') { READ } else { 0 } | if what.contains('w') { WRITE } else { 0 };
    Ok(match op {
        "+" => old | bits,
        "-" => old & !bits,
        _ => bits,
    })
}

pub fn chmod(run: &mut Run, args: &[String]) -> Res {
    let [_, mode, paths @ ..] = args else { return Err("usage: chmod <mode> <file ...>, for example: chmod 600 notes.txt".into()) };
    if paths.is_empty() {
        return Err("say which files".into());
    }
    let mut status = 0;
    for p in paths {
        let full = run.path(p);
        let done = run.info(p).and_then(|i| parse_mode(mode, i.mode)).and_then(|m| run.os.chmod(&full, m));
        if let Err(e) = done {
            run.complain("chmod", &format!("{p}: {e}"));
            status = 1;
        }
    }
    Ok(status)
}

pub fn chown(run: &mut Run, args: &[String]) -> Res {
    let [_, user, paths @ ..] = args else { return Err("usage: chown <user> <file ...>".into()) };
    if paths.is_empty() {
        return Err("say which files".into());
    }
    let mut status = 0;
    for p in paths {
        let full = run.path(p);
        if let Err(e) = run.os.chown(&full, user) {
            run.complain("chown", &format!("{p}: {e}"));
            status = 1;
        }
    }
    Ok(status)
}

pub fn tree(run: &mut Run, args: &[String]) -> Res {
    let o = run.options(args, "aL:d")?;
    let deepest = o.number('L', usize::MAX)?;
    let starts = if o.rest.is_empty() { Vec::from([".".to_string()]) } else { o.rest.clone() };
    let (mut folders, mut files) = (0, 0);
    for start in starts {
        let mut list = run.walk(&start, deepest)?;
        list.retain(|(p, i, d)| {
            *d == 0 || (o.has('a') || !p[start.trim_end_matches('/').len()..].contains("/.")) && (i.dir || !o.has('d'))
        });
        say!(run, "{}", run.tint("1;34", &start));
        // Whether more follows on each level, found from the end.
        let mut more = Vec::new();
        let mut lines = Vec::new();
        for (_, item, depth) in list[1..].iter().rev() {
            more.resize(*depth, false);
            let mut line = String::new();
            for m in &more[..depth - 1] {
                line += if *m { "\u{2502}   " } else { "    " };
            }
            line += if more[depth - 1] { "\u{251c}\u{2500}\u{2500} " } else { "\u{2514}\u{2500}\u{2500} " };
            more[depth - 1] = true;
            lines.push(line + &run.named(item).1);
            if item.dir { folders += 1 } else { files += 1 }
        }
        for l in lines.iter().rev() {
            say!(run, "{l}");
        }
    }
    say!(run, "\n{folders} folders, {files} files");
    Ok(0)
}

/// The tests of `find`, all of which must hold.
enum Test {
    Name(String, bool),
    Path(String),
    Kind(bool),
    /// Smaller, equal or larger, in units of this many bytes.
    Size(core::cmp::Ordering, u64, u64),
    Empty,
}

pub fn find(run: &mut Run, args: &[String]) -> Res {
    let mut list = args[1..].iter().peekable();
    let mut starts = Vec::new();
    while let Some(a) = list.next_if(|a| !a.starts_with('-')) {
        starts.push(a.clone());
    }
    if starts.is_empty() {
        starts.push(".".into());
    }
    let (mut tests, mut deepest, mut delete, mut exec) = (Vec::new(), usize::MAX, false, None);
    while let Some(a) = list.next() {
        let mut value = || list.next().cloned().ok_or(format!("{a} needs a value"));
        match a.as_str() {
            "-name" => tests.push(Test::Name(value()?, false)),
            "-iname" => tests.push(Test::Name(value()?, true)),
            "-path" => tests.push(Test::Path(value()?)),
            "-type" => tests.push(Test::Kind(match value()?.as_str() {
                "d" => true,
                "f" => false,
                _ => return Err("-type is f for files or d for folders".into()),
            })),
            "-size" => {
                let v = value()?;
                let (order, rest) = match v.strip_prefix(['+', '-']) {
                    Some(rest) if v.starts_with('+') => (core::cmp::Ordering::Greater, rest),
                    Some(rest) => (core::cmp::Ordering::Less, rest),
                    None => (core::cmp::Ordering::Equal, v.as_str()),
                };
                let digits = rest.trim_end_matches(|c: char| !c.is_ascii_digit());
                let unit = match &rest[digits.len()..] {
                    "c" => 1,
                    "k" => 1 << 10,
                    "M" => 1 << 20,
                    "G" => 1 << 30,
                    "" => 512,
                    _ => return Err("-size takes sizes like +10k or -5M".into()),
                };
                let n = digits.parse().map_err(|_| "-size takes sizes like +10k or -5M")?;
                tests.push(Test::Size(order, n, unit));
            }
            "-empty" => tests.push(Test::Empty),
            "-maxdepth" => deepest = value()?.parse().map_err(|_| "-maxdepth needs a number")?,
            "-print" => {}
            "-delete" => delete = true,
            "-exec" => {
                let command: Vec<String> = list.by_ref().take_while(|a| !matches!(a.as_str(), ";" | "+")).cloned().collect();
                if command.is_empty() {
                    return Err("-exec needs a command".into());
                }
                exec = Some(command);
            }
            _ => return Err(format!("'{a}' is not known here, see: help find")),
        }
    }
    for start in starts {
        let mut found = run.walk(&start, deepest)?;
        if delete {
            found.reverse(); // what is in a folder goes first
        }
        for (path, item, _) in found {
            run.check()?;
            let mut good = true;
            for t in &tests {
                good = match t {
                    Test::Name(p, ignore) => crate::regex::fits(p, base(&path), *ignore),
                    Test::Path(p) => crate::regex::fits(p, &path, false),
                    Test::Kind(dir) => item.dir == *dir,
                    Test::Size(order, n, unit) => !item.dir && item.size.div_ceil(*unit).cmp(n) == *order,
                    Test::Empty if item.dir => {
                        let full = run.path(&path);
                        run.os.list(&full).is_ok_and(|l| l.is_empty())
                    }
                    Test::Empty => item.size == 0,
                };
                if !good {
                    break;
                }
            }
            if !good {
                continue;
            }
            if let Some(command) = &exec {
                let args: Vec<String> = command.iter().map(|a| a.replace("{}", &path)).collect();
                run.command(&args);
            } else if delete {
                let full = run.path(&path);
                if full != "/" {
                    run.os.remove(&full).map_err(|e| format!("{path}: {e}"))?;
                }
            } else {
                say!(run, "{path}");
            }
        }
    }
    Ok(0)
}

pub fn stat(run: &mut Run, args: &[String]) -> Res {
    for f in &args[1..] {
        let i = run.info(f)?;
        let kind = if i.dir { "folder" } else { "file" };
        say!(run, "  Path: {}\n  Type: {kind}\n  Size: {} bytes, {} blocks of 4096", run.path(f), i.size, i.size.div_ceil(4096));
    }
    Ok(0)
}

/// What a file holds, judged by its first bytes.
pub fn file(run: &mut Run, args: &[String]) -> Res {
    for f in &args[1..] {
        let i = run.info(f)?;
        let kind = if i.dir {
            "folder"
        } else if f.ends_with(".gguf") {
            "language model, GGUF"
        } else if f.ends_with(".rnn") {
            "IronMind neural network"
        } else {
            match run.read(f)? {
                d if d.is_empty() => "empty",
                d if d.starts_with(b"\x89PNG") => "PNG picture",
                d if d.starts_with(b"\xFF\xD8") => "JPEG picture",
                d if d.starts_with(b"PK") => "ZIP archive",
                d if d.starts_with(b"\x7FELF") => "Linux program",
                d if d.starts_with(b"MZ") => "Windows or UEFI program",
                d if d.starts_with(b"#!") => "script",
                d if d.contains(&0) => "data",
                d if d.is_ascii() => "ASCII text",
                d if core::str::from_utf8(&d).is_ok() => "UTF-8 text",
                _ => "data",
            }
        };
        say!(run, "{f}: {kind}");
    }
    Ok(0)
}

pub fn du(run: &mut Run, args: &[String]) -> Res {
    let o = run.options(args, "shad:")?;
    let shown = if o.has('s') { 0 } else { o.number('d', usize::MAX)? };
    let starts = if o.rest.is_empty() { Vec::from([".".to_string()]) } else { o.rest.clone() };
    for start in starts {
        let list = run.walk(&start, usize::MAX)?;
        // Parents come before what is inside, so add up from the end.
        let mut sums: Vec<u64> = Vec::new();
        let mut lines = Vec::new();
        for (path, item, depth) in list.iter().rev() {
            sums.resize((depth + 2).max(sums.len()), 0);
            let total = if item.dir { core::mem::take(&mut sums[depth + 1]) } else { item.size };
            sums[*depth] += total;
            if *depth <= shown && (item.dir || o.has('a') || *depth == 0) {
                let size = if o.has('h') { human(total) } else { total.div_ceil(1024).to_string() };
                lines.push(format!("{size:<8}{path}"));
            }
        }
        for l in lines {
            say!(run, "{l}");
        }
    }
    Ok(0)
}

pub fn df(run: &mut Run, args: &[String]) -> Res {
    run.options(args, "h")?;
    let (used, total) = run.os.usage()?;
    say!(run, "{:<12}{:>8}{:>8}{:>8}{:>6}  Mounted on", "Filesystem", "Size", "Used", "Free", "Use%");
    let percent = (used * 100).div_ceil(total.max(1));
    say!(run, "{:<12}{:>8}{:>8}{:>8}{:>5}%  /", "ironmindfs", human(total), human(used), human(total - used), percent);
    Ok(0)
}

pub fn basename(run: &mut Run, args: &[String]) -> Res {
    let name = base(args.get(1).ok_or("give it a path")?);
    let end = args.get(2).map_or("", String::as_str);
    say!(run, "{}", name.strip_suffix(end).filter(|n| !n.is_empty()).unwrap_or(name));
    Ok(0)
}

pub fn dirname(run: &mut Run, args: &[String]) -> Res {
    say!(run, "{}", parent(args.get(1).ok_or("give it a path")?));
    Ok(0)
}

pub fn realpath(run: &mut Run, args: &[String]) -> Res {
    for f in &args[1..] {
        run.info(f)?;
        say!(run, "{}", run.path(f));
    }
    Ok(0)
}

/// `write <file> <text>`
pub fn write(run: &mut Run, args: &[String]) -> Res {
    if args.len() < 3 {
        return Err("give it a file name and the text".into());
    }
    run.write(&args[1], (args[2..].join(" ") + "\n").as_bytes())?;
    Ok(0)
}

pub fn tee(run: &mut Run, args: &[String]) -> Res {
    let o = run.options(args, "a")?;
    let data = run.input()?;
    for f in &o.rest {
        if o.has('a') {
            run.append(f, &data)?;
        } else {
            run.write(f, &data)?;
        }
    }
    run.emit(&data)?;
    Ok(0)
}

/// `test`, and `[`.
pub fn test(run: &mut Run, args: &[String]) -> Res {
    let mut list = &args[1..];
    if args[0] == "[" {
        match list.split_last() {
            Some((last, rest)) if last == "]" => list = rest,
            _ => return Err("a ']' is missing".into()),
        }
    }
    // Weakest first: -o, then -a, then !.
    let mut any = false;
    for either in list.split(|a| a == "-o") {
        let mut all = true;
        for one in either.split(|a| a == "-a") {
            all &= holds(run, one)?;
        }
        any |= all;
    }
    Ok(!any as i32)
}

fn holds(run: &mut Run, args: &[String]) -> Result<bool, String> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    Ok(match args.as_slice() {
        [] => false,
        ["!", rest @ ..] if !rest.is_empty() => {
            let rest: Vec<String> = rest.iter().map(|s| s.to_string()).collect();
            !holds(run, &rest)?
        }
        [a] => !a.is_empty(),
        ["-e", f] => run.exists(f),
        ["-d", f] => run.is_dir(f),
        ["-f", f] => run.exists(f) && !run.is_dir(f),
        ["-s", f] => run.info(f).is_ok_and(|i| i.size > 0),
        ["-r" | "-w" | "-x", f] => run.exists(f),
        ["-z", s] => s.is_empty(),
        ["-n", s] => !s.is_empty(),
        [a, "=" | "==", b] => a == b,
        [a, "!=", b] => a != b,
        [a, op, b] => {
            let number = |s: &str| s.trim().parse::<i64>().map_err(|_| format!("'{s}' is not a whole number"));
            let order = match *op {
                "-eq" | "-ne" | "-lt" | "-le" | "-gt" | "-ge" => number(a)?.cmp(&number(b)?),
                _ => return Err(format!("'{op}' is not known here, see: help test")),
            };
            match *op {
                "-eq" => order.is_eq(),
                "-ne" => order.is_ne(),
                "-lt" => order.is_lt(),
                "-le" => order.is_le(),
                "-gt" => order.is_gt(),
                _ => order.is_ge(),
            }
        }
        _ => return Err("that is not a test, see: help test".into()),
    })
}
