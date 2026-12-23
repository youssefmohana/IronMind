//! Commands that work with text.

use crate::regex::{class, Regex, GROUPS};
use crate::run::{Res, Run, MAX_WORDS};
use crate::say;
use alloc::collections::BTreeSet;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

/// Lines without their ends.
pub fn lines(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    let data = data.strip_suffix(b"\n").map_or(data, |d| d);
    let none = data.is_empty();
    data.split(|b| *b == b'\n').skip(none as usize)
}

/// Like `lines`, but a file with only an empty line has one line.
fn all_lines(data: &[u8]) -> Vec<&[u8]> {
    if data == b"\n" {
        return vec![b""];
    }
    lines(data).collect()
}

/// `\n`, `\t` and so on. Returns false if the text ends with `\c`.
fn escapes(text: &str, out: &mut Vec<u8>) -> bool {
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
            continue;
        }
        match chars.next() {
            Some('n') => out.push(b'\n'),
            Some('t') => out.push(b'\t'),
            Some('r') => out.push(b'\r'),
            Some('a') => out.push(7),
            Some('e') => out.push(27),
            Some('\\') | None => out.push(b'\\'),
            Some('c') => return false,
            Some(kind @ ('0' | 'x')) => {
                let (radix, most) = if kind == 'x' { (16, 2) } else { (8, 3) };
                let mut v = 0;
                for _ in 0..most {
                    let Some(d) = chars.peek().and_then(|c| c.to_digit(radix)) else { break };
                    v = v * radix + d;
                    chars.next();
                }
                out.push(v as u8);
            }
            Some(c) => {
                out.push(b'\\');
                out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
            }
        }
    }
    true
}

pub fn echo(run: &mut Run, args: &[String]) -> Res {
    let mut list = &args[1..];
    let (mut newline, mut escape) = (true, false);
    while let Some(a) = list.first() {
        match a.as_str() {
            "-n" => newline = false,
            "-e" => escape = true,
            "-E" => escape = false,
            "-ne" | "-en" => (newline, escape) = (false, true),
            _ => break,
        }
        list = &list[1..];
    }
    let text = list.join(" ");
    let mut out = Vec::new();
    if escape {
        newline &= escapes(&text, &mut out);
    } else {
        out = text.into_bytes();
    }
    if newline {
        out.push(b'\n');
    }
    run.emit(&out)?;
    Ok(0)
}

pub fn printf(run: &mut Run, args: &[String]) -> Res {
    let format = args.get(1).ok_or("give it a format, such as '%s\\n'")?;
    let mut values = args[2..].iter();
    loop {
        let before = values.len();
        let mut out = Vec::new();
        let mut rest = format.as_str();
        while let Some(at) = rest.find('%') {
            escapes(&rest[..at], &mut out);
            rest = &rest[at + 1..];
            let end = rest.find(|c: char| !"-+ 0123456789.".contains(c)).ok_or("the format ends after '%'")?;
            let (options, after) = rest.split_at(end);
            let kind = after.chars().next().unwrap_or('%');
            rest = &after[kind.len_utf8()..];
            if kind == '%' {
                out.push(b'%');
                continue;
            }
            let value = values.next().map_or("", String::as_str);
            let (left, zeros) = (options.contains('-'), options.trim_start_matches(['-', '+', ' ']).starts_with('0'));
            let size = options.trim_start_matches(['-', '+', ' ']);
            let (width, digits) = size.split_once('.').map_or((size, None), |(w, d)| (w, Some(d)));
            let width = width.parse::<usize>().unwrap_or(0).min(1000);
            let digits = digits.map(|d| d.parse::<usize>().unwrap_or(0).min(30));
            let whole = |v: &str| -> Result<i64, String> {
                let v = v.trim();
                let parsed = v.strip_prefix("0x").map_or_else(|| v.parse(), |h| i64::from_str_radix(h, 16));
                if v.is_empty() { Ok(0) } else { parsed.map_err(|_| format!("'{v}' is not a whole number")) }
            };
            let text = match kind {
                's' => digits.map_or(value.into(), |d| value.chars().take(d).collect()),
                'b' => {
                    let mut b = Vec::new();
                    escapes(value, &mut b);
                    String::from_utf8_lossy(&b).into_owned()
                }
                'c' => value.chars().take(1).collect(),
                'd' | 'i' | 'u' => whole(value)?.to_string(),
                'x' => format!("{:x}", whole(value)?),
                'X' => format!("{:X}", whole(value)?),
                'o' => format!("{:o}", whole(value)?),
                'f' | 'g' => {
                    let v = if value.is_empty() { 0.0 } else { value.parse::<f64>().map_err(|_| format!("'{value}' is not a number"))? };
                    if kind == 'g' { v.to_string() } else { format!("{v:.*}", digits.unwrap_or(6)) }
                }
                _ => return Err(format!("'%{kind}' is not known here")),
            };
            let plus = if options.starts_with('+') && "dif".contains(kind) && !text.starts_with('-') { "+" } else { "" };
            let text = plus.to_string() + &text;
            let gap = width.saturating_sub(text.chars().count());
            if left {
                out.extend_from_slice(text.as_bytes());
                out.resize(out.len() + gap, b' ');
            } else if zeros && !"sbc".contains(kind) {
                let (sign, number) = text.split_at(text.starts_with(['-', '+']) as usize);
                out.extend_from_slice(sign.as_bytes());
                out.resize(out.len() + gap, b'0');
                out.extend_from_slice(number.as_bytes());
            } else {
                out.resize(out.len() + gap, b' ');
                out.extend_from_slice(text.as_bytes());
            }
        }
        escapes(rest, &mut out);
        run.emit(&out)?;
        // The format is used again until all values are.
        if values.len() == 0 || values.len() == before {
            return Ok(0);
        }
    }
}

pub fn head(run: &mut Run, args: &[String]) -> Res {
    part(run, args, true)
}
pub fn tail(run: &mut Run, args: &[String]) -> Res {
    part(run, args, false)
}

fn part(run: &mut Run, args: &[String], head: bool) -> Res {
    let o = run.options(args, "n:c:q")?;
    // `tail -n +3` starts at line 3.
    let from = o.get('n').and_then(|v| v.strip_prefix('+')).and_then(|v| v.parse::<usize>().ok()).filter(|_| !head);
    let n = if from.is_some() { 0 } else { o.number('n', 10)? };
    let many = o.rest.len() > 1 && !o.has('q');
    for (i, (name, data)) in run.inputs(&args[0], &o.rest)?.into_iter().enumerate() {
        if many {
            say!(run, "{}==> {name} <==", if i > 0 { "\n" } else { "" });
        }
        if o.has('c') {
            let n = o.number('c', 0)?.min(data.len());
            run.emit(if head { &data[..n] } else { &data[data.len() - n..] })?;
            continue;
        }
        let ends = |b: &(usize, &u8)| *b.1 == b'\n';
        let cut = if let Some(from) = from {
            data.iter().enumerate().filter(ends).nth(from.max(2) - 2).map_or(data.len(), |b| b.0 + 1) * (from > 1) as usize
        } else if n == 0 {
            if head { 0 } else { data.len() }
        } else if head {
            data.iter().enumerate().filter(ends).nth(n - 1).map_or(data.len(), |b| b.0 + 1)
        } else {
            let body = data.strip_suffix(b"\n").map_or(&data[..], |d| d);
            body.iter().enumerate().rev().filter(ends).nth(n - 1).map_or(0, |b| b.0 + 1)
        };
        if cut == data.len() && head && core::mem::take(&mut run.sh.more) {
            return Err("there is too much input".into());
        }
        run.emit(if head { &data[..cut] } else { &data[cut..] })?;
    }
    Ok(0)
}

pub fn wc(run: &mut Run, args: &[String]) -> Res {
    let o = run.options(args, "lwcm")?;
    let all = !"lwcm".contains(|c| o.has(c));
    let list = run.inputs("wc", &o.rest)?;
    let mut sums = [0; 4];
    let mut rows = Vec::new();
    for (name, data) in &list {
        let text = String::from_utf8_lossy(data);
        let counts = [
            data.iter().filter(|b| **b == b'\n').count(),
            data.split(u8::is_ascii_whitespace).filter(|w| !w.is_empty()).count(),
            data.len(),
            if o.has('m') { text.chars().count() } else { 0 },
        ];
        counts.iter().zip(&mut sums).for_each(|(c, s)| *s += c);
        rows.push((name.clone(), counts));
    }
    if rows.len() > 1 {
        rows.push(("total".into(), sums));
    }
    for (name, counts) in rows {
        let shown: Vec<usize> =
            "lwcm".chars().zip(counts).filter(|(c, _)| o.has(*c) || all && *c != 'm').map(|(_, n)| n).collect();
        let text = match shown.as_slice() {
            [one] => one.to_string(),
            many => many.iter().map(|n| format!("{n:>7}")).collect::<Vec<_>>().join(" "),
        };
        say!(run, "{text}{}{name}", if name.is_empty() { "" } else { " " });
    }
    Ok(0)
}

pub fn grep(run: &mut Run, args: &[String]) -> Res {
    let o = run.options(args, "ivnclrRowxqhHEFe:m:A:B:C:s")?;
    let mut files = o.rest.clone();
    let mut wanted = match o.get('e') {
        Some(p) => p.to_string(),
        None if files.is_empty() => return Err("give it a pattern: grep <pattern> <file>".into()),
        None => files.remove(0),
    };
    let extended = o.has('E') || args[0] == "egrep";
    let ignore = o.has('i');
    let mut regex = if o.has('F') || args[0] == "fgrep" {
        Regex::literal(&wanted, ignore)?
    } else {
        if o.has('w') || o.has('x') {
            let (open, close) = if extended { ("(", ")") } else { ("\\(", "\\)") };
            let edge = if o.has('x') { ("^", "$") } else { ("\\b", "\\b") };
            wanted = format!("{}{open}{wanted}{close}{}", edge.0, edge.1);
        }
        Regex::new(&wanted, extended, ignore)?
    };
    let deep = o.has('r') || o.has('R');
    if deep {
        if files.is_empty() {
            files.push(".".into());
        }
        let mut all = Vec::new();
        for f in &files {
            all.extend(run.walk(f, usize::MAX)?.into_iter().filter(|(_, i, _)| !i.dir).map(|(p, ..)| p));
        }
        files = all;
    }
    let names = (deep || files.len() > 1 || o.has('H')) && !o.has('h');
    let around = o.number('C', 0)?;
    let (above, below) = (o.number('B', around)?, o.number('A', around)?);
    let most = o.number('m', usize::MAX)?;
    let mut any = false;
    let single = files.is_empty();
    let count = files.len().max(1);
    for i in 0..count {
        let (name, data) = if single {
            (String::new(), run.input()?)
        } else {
            match run.read(&files[i]) {
                Ok(d) => (files[i].clone(), d),
                Err(_) if o.has('s') => continue,
                // Models and the like are too large to search. That is no surprise.
                Err(e) if deep && e.ends_with("too large for this") => continue,
                Err(e) => {
                    run.complain("grep", &e);
                    continue;
                }
            }
        };
        let binary = data[..data.len().min(8192)].contains(&0);
        let list = all_lines(&data);
        let front = |run: &Run, sign: &str| {
            if names { format!("{}{}", run.tint("35", &name), run.tint("36", sign)) } else { String::new() }
        };
        let mut hits = 0;
        // The first line that was not shown yet, and how many to show after a match.
        let (mut next, mut after) = (0, 0);
        for (n, line) in list.iter().enumerate() {
            let hit = regex.matches(line)? != o.has('v');
            if n % 1024 == 0 {
                run.check()?;
            }
            if !hit || hits == most {
                if after > 0 && !o.has('c') && !o.has('l') && !o.has('q') {
                    after -= 1;
                    next = n + 1;
                    show(run, &front(run, "-"), o.has('n').then_some((n, "-")), line, None)?;
                } else if hits == most {
                    break;
                }
                continue;
            }
            any = true;
            hits += 1;
            if o.has('q') {
                return Ok(0);
            }
            if o.has('l') {
                break;
            }
            if o.has('c') {
                continue;
            }
            if binary {
                say!(run, "{name}: matches, but it is not a text file");
                break;
            }
            let number = |n| o.has('n').then_some((n, ":"));
            if o.has('o') {
                let mut at = 0;
                while let Some((a, b)) = span(&mut regex, line, at)? {
                    if b > a {
                        show(run, &front(run, ":"), number(n), &line[a..b], None)?;
                    }
                    at = b.max(a + 1);
                    if at > line.len() {
                        break;
                    }
                }
                continue;
            }
            if above + below > 0 {
                let from = n.saturating_sub(above).max(next);
                if from > next && next > 0 {
                    say!(run, "--");
                }
                for (k, line) in list.iter().enumerate().take(n).skip(from) {
                    show(run, &front(run, "-"), o.has('n').then_some((k, "-")), line, None)?;
                }
            }
            next = n + 1;
            after = below;
            let marked = if o.has('v') { None } else { Some(&mut regex) };
            show(run, &front(run, ":"), number(n), line, marked)?;
        }
        if o.has('l') && hits > 0 {
            say!(run, "{}", run.tint("35", &name));
        }
        if o.has('c') {
            say!(run, "{}{hits}", front(run, ":"));
        }
    }
    Ok(!any as i32)
}

fn span(regex: &mut Regex, line: &[u8], from: usize) -> Result<Option<(usize, usize)>, String> {
    Ok(regex.find(line, from)?.and_then(|f| f[0].zip(f[1])))
}

/// Write one line of a search, with the matches in color.
fn show(run: &mut Run, front: &str, number: Option<(usize, &str)>, line: &[u8], marks: Option<&mut Regex>) -> Result<(), String> {
    let mut out = front.as_bytes().to_vec();
    if let Some((n, sign)) = number {
        out.extend_from_slice(run.tint("32", &(n + 1).to_string()).as_bytes());
        out.extend_from_slice(run.tint("36", sign).as_bytes());
    }
    let mut at = 0;
    if let Some(regex) = marks.filter(|_| run.sh.color && !run.piped()) {
        while let Some((a, b)) = span(regex, line, at)?.filter(|(a, b)| b > a) {
            out.extend_from_slice(&line[at..a]);
            out.extend_from_slice(b"\x1b[1;31m");
            out.extend_from_slice(&line[a..b]);
            out.extend_from_slice(b"\x1b[0m");
            at = b;
        }
    }
    out.extend_from_slice(&line[at..]);
    out.push(b'\n');
    run.emit(&out)
}

/// Where a `sed` command applies.
enum Place {
    Line(usize),
    Last,
    Match(Regex),
}

enum Edit {
    Replace { regex: Regex, with: Vec<char>, all: bool, nth: usize, print: bool },
    Delete,
    Print,
    Quit,
    Number,
    Append(String),
    Insert(String),
    Change(String),
    Swap(Vec<char>, Vec<char>),
}

struct Rule {
    from: Option<Place>,
    to: Option<Place>,
    not: bool,
    /// Inside a range of lines.
    active: bool,
    edit: Edit,
}

struct Script<'a> {
    text: &'a [char],
    at: usize,
    extended: bool,
}

impl Script<'_> {
    fn peek(&self) -> Option<char> {
        self.text.get(self.at).copied()
    }
    fn skip(&mut self, set: &str) {
        while self.peek().is_some_and(|c| set.contains(c)) {
            self.at += 1;
        }
    }
    /// Text up to `end`, which a backslash protects.
    fn until(&mut self, end: char) -> Result<String, String> {
        let mut out = String::new();
        while let Some(c) = self.peek() {
            self.at += 1;
            if c == end {
                return Ok(out);
            }
            if c == '\\' && self.peek().is_some() {
                let next = self.text[self.at];
                self.at += 1;
                if next != end {
                    out.push('\\');
                }
                out.push(next);
                continue;
            }
            out.push(c);
        }
        Err(format!("a '{end}' is missing"))
    }
    fn number(&mut self) -> Option<usize> {
        let start = self.at;
        self.skip("0123456789");
        self.text[start..self.at].iter().collect::<String>().parse().ok()
    }
    fn place(&mut self) -> Result<Option<Place>, String> {
        Ok(match self.peek() {
            Some('0'..='9') => self.number().map(Place::Line),
            Some('$') => {
                self.at += 1;
                Some(Place::Last)
            }
            Some('/') => {
                self.at += 1;
                let pattern = self.until('/')?;
                Some(Place::Match(Regex::new(&pattern, self.extended, false)?))
            }
            _ => None,
        })
    }

    fn rules(&mut self) -> Result<Vec<Rule>, String> {
        let mut rules = Vec::new();
        loop {
            self.skip(" \t\n;");
            if self.peek().is_none() {
                return Ok(rules);
            }
            let from = self.place()?;
            let mut to = None;
            if self.peek() == Some(',') {
                self.at += 1;
                to = Some(self.place()?.ok_or("a place is missing after ','")?);
            }
            self.skip(" ");
            let not = self.peek() == Some('!');
            self.at += not as usize;
            let c = self.peek().ok_or("the command is missing")?;
            self.at += 1;
            let edit = match c {
                's' => {
                    let end = self.peek().ok_or("write it as s/old/new/")?;
                    self.at += 1;
                    let pattern = self.until(end)?;
                    let with: Vec<char> = self.until(end).map_err(|_| "write it as s/old/new/")?.chars().collect();
                    let (mut all, mut print, mut ignore, mut nth) = (false, false, false, 1);
                    loop {
                        match self.peek() {
                            Some('g') => all = true,
                            Some('p') => print = true,
                            Some('i' | 'I') => ignore = true,
                            Some('1'..='9') => {
                                nth = self.number().unwrap_or(1);
                                continue;
                            }
                            _ => break,
                        }
                        self.at += 1;
                    }
                    Edit::Replace { regex: Regex::new(&pattern, self.extended, ignore)?, with, all, nth, print }
                }
                'y' => {
                    let end = self.peek().ok_or("write it as y/abc/xyz/")?;
                    self.at += 1;
                    let (a, b): (Vec<char>, Vec<char>) = (self.until(end)?.chars().collect(), self.until(end)?.chars().collect());
                    if a.len() != b.len() {
                        return Err("both sides of y/// need the same length".into());
                    }
                    Edit::Swap(a, b)
                }
                'd' => Edit::Delete,
                'p' => Edit::Print,
                'q' => Edit::Quit,
                '=' => Edit::Number,
                'a' | 'i' | 'c' => {
                    self.skip(" \\\n");
                    let end = self.text[self.at..].iter().position(|c| *c == '\n').map_or(self.text.len(), |i| self.at + i);
                    let text = self.text[self.at..end].iter().collect();
                    self.at = end;
                    match c {
                        'a' => Edit::Append(text),
                        'i' => Edit::Insert(text),
                        _ => Edit::Change(text),
                    }
                }
                c => return Err(format!("'{c}' is not known here, see: help sed")),
            };
            self.skip(" ");
            if self.peek().is_some_and(|c| !";\n".contains(c)) {
                return Err(format!("unexpected '{}'", self.text[self.at]));
            }
            rules.push(Rule { from, to, not, active: false, edit });
        }
    }
}

pub fn sed(run: &mut Run, args: &[String]) -> Res {
    let o = run.options(args, "nEre:i")?;
    let mut files = o.rest.clone();
    let script = match o.get('e') {
        Some(s) => s.to_string(),
        None if files.is_empty() => return Err("give it an edit: sed s/old/new/ <file>".into()),
        None => files.remove(0),
    };
    let text: Vec<char> = script.chars().collect();
    let mut rules = Script { text: &text, at: 0, extended: o.has('E') || o.has('r') }.rules()?;
    if o.has('i') {
        if files.is_empty() {
            return Err("-i needs a file".into());
        }
        for f in files {
            let data = run.read(&f)?;
            let mut result = Ok(());
            let new = run.capture(|run| result = edit(run, &mut rules, &data, o.has('n')))?;
            result?;
            run.write(&f, &new)?;
        }
        return Ok(0);
    }
    let mut all = Vec::new();
    for (_, data) in run.inputs("sed", &files)? {
        if !all.is_empty() && all.last() != Some(&b'\n') {
            all.push(b'\n');
        }
        all.extend_from_slice(&data);
    }
    edit(run, &mut rules, &all, o.has('n'))?;
    Ok(0)
}

fn edit(run: &mut Run, rules: &mut [Rule], data: &[u8], quiet: bool) -> Result<(), String> {
    let list = all_lines(data);
    let last = list.len();
    'lines: for (i, line) in list.into_iter().enumerate() {
        let n = i + 1;
        let mut line = line.to_vec();
        let mut later = Vec::new();
        let mut quit = false;
        for rule in rules.iter_mut() {
            let at = |p: &mut Place| match p {
                Place::Line(want) => Ok(n == *want),
                Place::Last => Ok(n == last),
                Place::Match(r) => r.matches(&line),
            };
            let here = match (&mut rule.from, &mut rule.to) {
                (None, _) => true,
                (Some(from), None) => at(from)?,
                (Some(from), Some(to)) => {
                    if rule.active {
                        rule.active = !(at(to)? || matches!(to, Place::Line(want) if n >= *want));
                        true
                    } else if at(from)? {
                        // A range can end on its first line only by number.
                        rule.active = !matches!(to, Place::Line(want) if n >= *want) && n != last;
                        true
                    } else {
                        false
                    }
                }
            };
            if here == rule.not {
                continue;
            }
            match &mut rule.edit {
                Edit::Delete => {
                    continue 'lines;
                }
                Edit::Print => put_line(run, &line)?,
                Edit::Quit => {
                    quit = true;
                    break;
                }
                Edit::Number => say!(run, "{n}"),
                Edit::Append(t) => later.push(t.clone()),
                Edit::Insert(t) => say!(run, "{t}"),
                Edit::Change(t) => {
                    say!(run, "{t}");
                    continue 'lines;
                }
                Edit::Swap(a, b) => {
                    let change = |c: char| a.iter().position(|x| *x == c).map_or(c, |i| b[i]);
                    line = String::from_utf8_lossy(&line).chars().map(change).collect::<String>().into_bytes();
                }
                Edit::Replace { regex, with, all, nth, print } => {
                    let (new, changed) = replace(regex, &line, with, *all, *nth)?;
                    if changed {
                        line = new;
                        if *print {
                            put_line(run, &line)?;
                        }
                    }
                }
            }
        }
        if !quiet {
            put_line(run, &line)?;
        }
        for t in later {
            say!(run, "{t}");
        }
        if quit {
            break;
        }
    }
    Ok(())
}

fn put_line(run: &mut Run, line: &[u8]) -> Result<(), String> {
    run.emit(line)?;
    run.emit(b"\n")
}

fn replace(regex: &mut Regex, line: &[u8], with: &[char], all: bool, nth: usize) -> Result<(Vec<u8>, bool), String> {
    let (mut out, mut at, mut count, mut changed) = (Vec::new(), 0, 0, false);
    while at <= line.len() {
        let Some(found) = regex.find(line, at)? else { break };
        let (a, b) = (found[0].unwrap_or(at), found[1].unwrap_or(at));
        count += 1;
        out.extend_from_slice(&line[at..a]);
        if count < nth {
            out.extend_from_slice(&line[a..b]);
        } else {
            changed = true;
            let mut chars = with.iter();
            while let Some(&c) = chars.next() {
                let group = match c {
                    '&' => 0,
                    '\\' => match chars.next() {
                        Some(d @ '0'..='9') => *d as usize - '0' as usize,
                        Some('n') => {
                            out.push(b'\n');
                            continue;
                        }
                        Some('t') => {
                            out.push(b'\t');
                            continue;
                        }
                        Some(c) => {
                            out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
                            continue;
                        }
                        None => continue,
                    },
                    c => {
                        out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
                        continue;
                    }
                };
                if let (true, Some(a), Some(b)) = (group < GROUPS, found[2 * group], found[2 * group + 1]) {
                    out.extend_from_slice(&line[a..b]);
                }
            }
        }
        at = b;
        if a == b {
            // An empty match: go on after the next character.
            if at < line.len() {
                out.push(line[at]);
            }
            at += 1;
        }
        if changed && !all {
            break;
        }
    }
    out.extend_from_slice(line.get(at..).unwrap_or(&[]));
    Ok((out, changed))
}

/// The number a text starts with. Others count as zero.
fn leading_number(text: &[u8]) -> f64 {
    let text = text.trim_ascii_start();
    let end = text.iter().enumerate().find(|(i, b)| !(b.is_ascii_digit() || **b == b'.' || *i == 0 && **b == b'-'));
    let part = &text[..end.map_or(text.len(), |e| e.0)];
    core::str::from_utf8(part).ok().and_then(|p| p.parse().ok()).unwrap_or(0.0)
}

/// One `-k` of `sort`: the first and last column, and how to compare them.
struct SortKey {
    from: usize,
    to: usize,
    numbers: bool,
    reverse: bool,
}

/// The part of a line from one column to another.
fn columns_of<'a>(line: &'a [u8], key: &SortKey, separator: Option<u8>) -> &'a [u8] {
    if key.from == 0 {
        return line;
    }
    // Where column `n`, counted from 0, starts and ends.
    let (mut at, mut n, mut start) = (0, 1, line.len());
    loop {
        let begin = at;
        match separator {
            Some(s) => at += line[at..].iter().position(|b| *b == s).unwrap_or(line.len() - at),
            None => {
                at += line[at..].iter().position(|b| !b.is_ascii_whitespace()).unwrap_or(line.len() - at);
                at += line[at..].iter().position(u8::is_ascii_whitespace).unwrap_or(line.len() - at);
            }
        }
        if n == key.from {
            start = begin;
        }
        if n == key.to || at == line.len() {
            return &line[start.min(at)..at];
        }
        n += 1;
        at += separator.is_some() as usize;
    }
}

pub fn sort(run: &mut Run, args: &[String]) -> Res {
    let o = run.options(args, "nrufhk:t:")?;
    let separator = o.get('t').and_then(|t| t.bytes().next());
    let mut keys = Vec::new();
    for k in o.all('k') {
        let wrong = || format!("'{k}' is not a column, write -k 2 or -k 2,3n");
        let letters = |s: &str, c| s.contains(c);
        let column = |s: &str| {
            let s = s.trim_end_matches(char::is_alphabetic);
            s.split('.').next().and_then(|n| n.parse::<usize>().ok()).filter(|n| *n > 0).ok_or_else(wrong)
        };
        let (from, to) = k.split_once(',').map_or((k, None), |(a, b)| (a, Some(b)));
        let own = k.contains(char::is_alphabetic);
        keys.push(SortKey {
            from: column(from)?,
            to: to.map_or(Ok(usize::MAX), column)?,
            numbers: letters(k, 'n') || !own && o.has('n'),
            reverse: letters(k, 'r') || !own && o.has('r'),
        });
    }
    if keys.is_empty() {
        keys.push(SortKey { from: 0, to: 0, numbers: o.has('n'), reverse: o.has('r') });
    }
    let data = run.inputs("sort", &o.rest)?;
    let mut list: Vec<&[u8]> = data.iter().flat_map(|(_, d)| all_lines(d)).collect();
    let size = |line: &[u8], key: &SortKey| {
        let text = columns_of(line, key, separator);
        let unit = match text.last() {
            Some(b'K') if o.has('h') => 1024.0,
            Some(b'M') if o.has('h') => 1048576.0,
            Some(b'G') if o.has('h') => 1073741824.0,
            _ => 1.0,
        };
        leading_number(text) * unit
    };
    let compare = |a: &[u8], b: &[u8], key: &SortKey| {
        let (a, b) = (columns_of(a, key, separator), columns_of(b, key, separator));
        if o.has('f') {
            a.iter().map(u8::to_ascii_uppercase).cmp(b.iter().map(u8::to_ascii_uppercase))
        } else {
            a.cmp(b)
        }
    };
    let turn = |order: core::cmp::Ordering, reverse: bool| if reverse { order.reverse() } else { order };
    let first = &keys[0];
    let numbers = first.numbers || o.has('h');
    // The number of the first key is compared most, so read it once.
    let mut pairs: Vec<(f64, &[u8])> = list.drain(..).map(|l| (if numbers { size(l, first) } else { 0.0 }, l)).collect();
    let by_keys = |a: &(f64, &[u8]), b: &(f64, &[u8])| {
        let mut order = if numbers { a.0.total_cmp(&b.0) } else { compare(a.1, b.1, first) };
        order = turn(order, first.reverse);
        for key in &keys[1..] {
            order = order.then_with(|| {
                turn(if key.numbers { size(a.1, key).total_cmp(&size(b.1, key)) } else { compare(a.1, b.1, key) }, key.reverse)
            });
        }
        order
    };
    if o.has('u') {
        pairs.sort_by(by_keys);
        pairs.dedup_by(|a, b| by_keys(a, b).is_eq());
    } else {
        pairs.sort_unstable_by(|a, b| by_keys(a, b).then_with(|| turn(a.1.cmp(b.1), o.has('r'))));
    }
    for (_, l) in pairs {
        put_line(run, l)?;
    }
    Ok(0)
}

pub fn uniq(run: &mut Run, args: &[String]) -> Res {
    let o = run.options(args, "cdui")?;
    let data = run.inputs("uniq", &o.rest)?;
    let list: Vec<&[u8]> = data.iter().flat_map(|(_, d)| all_lines(d)).collect();
    for group in list.chunk_by(|a, b| if o.has('i') { a.eq_ignore_ascii_case(b) } else { a == b }) {
        if o.has('d') && group.len() < 2 || o.has('u') && group.len() > 1 {
            continue;
        }
        if o.has('c') {
            run.emit(format!("{:>7} ", group.len()).as_bytes())?;
        }
        put_line(run, group[0])?;
    }
    Ok(0)
}

/// Parts of a list like `1,3-5,7-`.
fn ranges(text: &str) -> Result<Vec<(usize, usize)>, String> {
    let wrong = || format!("'{text}' is not a list like 1,3-5");
    text.split(',')
        .map(|p| {
            let number = |s: &str, other| if s.is_empty() { Ok(other) } else { s.parse::<usize>().map_err(|_| wrong()) };
            let (a, b) = match p.split_once('-') {
                Some((a, b)) if !(a.is_empty() && b.is_empty()) => (number(a, 1)?, number(b, usize::MAX)?),
                Some(_) => return Err(wrong()),
                None => (number(p, 0)?, number(p, 0)?),
            };
            if a == 0 { Err(wrong()) } else { Ok((a, b)) }
        })
        .collect()
}

pub fn cut(run: &mut Run, args: &[String]) -> Res {
    let o = run.options(args, "d:f:c:b:s")?;
    let fields = o.get('f').is_some();
    let list = o.get('f').or(o.get('c')).or(o.get('b')).ok_or("say what to cut: cut -d , -f 1")?;
    let list = ranges(list)?;
    let wanted = |n: usize| list.iter().any(|(a, b)| (*a..=*b).contains(&n));
    let separator = o.get('d').unwrap_or("\t").to_string();
    for (_, data) in run.inputs("cut", &o.rest)? {
        for line in all_lines(&data) {
            let text = String::from_utf8_lossy(line);
            if !fields {
                let part: String = text.chars().enumerate().filter(|(i, _)| wanted(i + 1)).map(|c| c.1).collect();
                say!(run, "{part}");
            } else if text.contains(&separator) {
                let parts: Vec<&str> = text.split(&separator).enumerate().filter(|(i, _)| wanted(i + 1)).map(|p| p.1).collect();
                say!(run, "{}", parts.join(&separator));
            } else if !o.has('s') {
                put_line(run, line)?;
            }
        }
    }
    Ok(0)
}

/// Characters of a set such as `a-z\n[:digit:]`.
fn letters(text: &str) -> Result<Vec<char>, String> {
    let mut plain = Vec::new();
    escapes(text, &mut plain);
    let chars: Vec<char> = String::from_utf8_lossy(&plain).chars().collect();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < chars.len() {
        if chars[i] == '[' && chars.get(i + 1) == Some(&':') {
            let rest: String = chars[i + 2..].iter().collect();
            if let Some((name, _)) = rest.split_once(":]") {
                let ranges = class(name).ok_or_else(|| format!("[:{name}:] is not known"))?;
                ranges.iter().for_each(|(a, b)| out.extend(*a..=*b));
                i += name.chars().count() + 4;
                continue;
            }
        }
        if chars.get(i + 1) == Some(&'-') && i + 2 < chars.len() {
            if chars[i + 2] < chars[i] || chars[i + 2] as u32 - chars[i] as u32 > 10_000 {
                return Err(format!("the range {}-{} is not right", chars[i], chars[i + 2]));
            }
            out.extend(chars[i]..=chars[i + 2]);
            i += 3;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    Ok(out)
}

pub fn tr(run: &mut Run, args: &[String]) -> Res {
    let o = run.options(args, "dscC")?;
    let first = letters(o.rest.first().ok_or("say what to replace: tr a-z A-Z")?)?;
    let second = o.rest.get(1).map(|s| letters(s)).transpose()?;
    if second.is_none() && !o.has('d') && !o.has('s') {
        return Err("say what to replace them with: tr a-z A-Z".into());
    }
    let set: BTreeSet<char> = first.iter().copied().collect();
    let other = o.has('c') || o.has('C');
    let has = |c: char| set.contains(&c) != other;
    // A table for the common case.
    let change = |c: char| match &second {
        Some(to) if !o.has('d') && has(c) && !to.is_empty() => {
            let i = if other { usize::MAX } else { first.iter().position(|x| *x == c).unwrap_or(0) };
            to[i.min(to.len() - 1)]
        }
        _ => c,
    };
    let table: Vec<char> = (0..128u8).map(|b| change(b as char)).collect();
    let squeeze: BTreeSet<char> = second.iter().flatten().copied().collect();
    let data = run.input()?;
    let mut out = String::with_capacity(data.len());
    let mut last = None;
    for c in String::from_utf8_lossy(&data).chars() {
        if o.has('d') && has(c) {
            continue;
        }
        let new = table.get(c as usize).copied().unwrap_or_else(|| change(c));
        let repeats = o.has('s') && last == Some(new) && if second.is_some() { squeeze.contains(&new) } else { has(new) };
        if !repeats {
            out.push(new);
        }
        last = Some(new);
    }
    run.emit(out.as_bytes())?;
    Ok(0)
}

pub fn rev(run: &mut Run, args: &[String]) -> Res {
    for (_, data) in run.inputs("rev", &args[1..])? {
        for line in all_lines(&data) {
            say!(run, "{}", String::from_utf8_lossy(line).chars().rev().collect::<String>());
        }
    }
    Ok(0)
}

pub fn tac(run: &mut Run, args: &[String]) -> Res {
    for (_, data) in run.inputs("tac", &args[1..])? {
        for line in all_lines(&data).into_iter().rev() {
            put_line(run, line)?;
        }
    }
    Ok(0)
}

pub fn nl(run: &mut Run, args: &[String]) -> Res {
    let mut n = 0;
    for (_, data) in run.inputs("nl", &args[1..])? {
        for line in all_lines(&data) {
            if line.is_empty() {
                say!(run, "");
                continue;
            }
            n += 1;
            run.emit(format!("{n:>6}  ").as_bytes())?;
            put_line(run, line)?;
        }
    }
    Ok(0)
}

pub fn paste(run: &mut Run, args: &[String]) -> Res {
    let o = run.options(args, "d:s")?;
    let between = o.get('d').unwrap_or("\t").to_string();
    let data = run.inputs("paste", &o.rest)?;
    let texts: Vec<Vec<String>> =
        data.iter().map(|(_, d)| all_lines(d).iter().map(|l| String::from_utf8_lossy(l).into_owned()).collect()).collect();
    if o.has('s') {
        for t in texts {
            say!(run, "{}", t.join(&between));
        }
        return Ok(0);
    }
    for i in 0..texts.iter().map(Vec::len).max().unwrap_or(0) {
        let row: Vec<&str> = texts.iter().map(|t| t.get(i).map_or("", String::as_str)).collect();
        say!(run, "{}", row.join(&between));
    }
    Ok(0)
}

pub fn column(run: &mut Run, args: &[String]) -> Res {
    let o = run.options(args, "ts:")?;
    let separator = o.get('s').map(String::from);
    let data = run.inputs("column", &o.rest)?;
    let rows: Vec<Vec<String>> = data
        .iter()
        .flat_map(|(_, d)| all_lines(d))
        .map(|l| {
            let text = String::from_utf8_lossy(l).into_owned();
            match &separator {
                Some(s) => text.split(s.as_str()).map(String::from).collect(),
                None => text.split_whitespace().map(String::from).collect(),
            }
        })
        .collect();
    let mut widths: Vec<usize> = Vec::new();
    for row in &rows {
        widths.resize(widths.len().max(row.len()), 0);
        row.iter().zip(&mut widths).for_each(|(c, w)| *w = (*w).max(c.chars().count()));
    }
    for row in rows {
        let line: String = row.iter().zip(&widths).map(|(c, w)| format!("{c:<w$}  ")).collect();
        say!(run, "{}", line.trim_end());
    }
    Ok(0)
}

pub fn fold(run: &mut Run, args: &[String]) -> Res {
    let o = run.options(args, "w:s")?;
    let width = o.number('w', 80)?.max(1);
    for (_, data) in run.inputs("fold", &o.rest)? {
        for line in all_lines(&data) {
            let chars: Vec<char> = String::from_utf8_lossy(line).chars().collect();
            let mut rest = &chars[..];
            while rest.len() > width {
                let space = rest[..width].iter().rposition(|c| *c == ' ').filter(|_| o.has('s'));
                let (a, b) = rest.split_at(space.map_or(width, |s| s + 1));
                say!(run, "{}", a.iter().collect::<String>());
                rest = b;
            }
            say!(run, "{}", rest.iter().collect::<String>());
        }
    }
    Ok(0)
}

pub fn seq(run: &mut Run, args: &[String]) -> Res {
    let mut list = &args[1..];
    let mut between = "\n".to_string();
    match list {
        [flag, s, rest @ ..] if flag == "-s" => (between, list) = (s.clone(), rest),
        [flag, rest @ ..] if flag.starts_with("-s") => (between, list) = (flag[2..].into(), rest),
        _ => {}
    }
    let number = |s: &String| s.parse::<f64>().map_err(|_| format!("'{s}' is not a number"));
    let (from, step, to) = match list {
        [to] => (1.0, 1.0, number(to)?),
        [from, to] => (number(from)?, 1.0, number(to)?),
        [from, step, to] => (number(from)?, number(step)?, number(to)?),
        _ => return Err("give it one to three numbers: seq 1 10".into()),
    };
    if step == 0.0 {
        return Err("the step cannot be zero".into());
    }
    let digits = list.iter().map(|s| s.split_once('.').map_or(0, |p| p.1.len())).max().unwrap_or(0);
    if digits == 0 {
        // Whole numbers are much faster.
        let (mut v, step, to) = (from as i64, step as i64, to as i64);
        let mut first = true;
        while if step > 0 { v <= to } else { v >= to } {
            let front = if first { "" } else { between.as_str() };
            run.emit(format!("{front}{v}").as_bytes())?;
            first = false;
            let Some(next) = v.checked_add(step) else { break };
            v = next;
        }
        run.emit(if first { b"" } else { b"\n" })?;
        return Ok(0);
    }
    let count = libm::floor((to - from) / step + 1e-9);
    let mut i = 0.0;
    while i <= count {
        let front = if i == 0.0 { "" } else { between.as_str() };
        run.emit(format!("{front}{:.digits$}", from + step * i).as_bytes())?;
        i += 1.0;
    }
    run.emit(if count < 0.0 { b"" } else { b"\n" })?;
    Ok(0)
}

pub fn yes(run: &mut Run, args: &[String]) -> Res {
    let word = if args.len() > 1 { args[1..].join(" ") } else { "y".into() };
    loop {
        say!(run, "{word}");
    }
}

pub fn xargs(run: &mut Run, args: &[String]) -> Res {
    let mut command: Vec<String> = args[1..].to_vec();
    let (mut most, mut place) = (usize::MAX, None);
    while command.first().is_some_and(|a| a.starts_with('-')) {
        let flag = command.remove(0);
        let value = if flag.len() > 2 { flag[2..].to_string() } else if command.is_empty() { String::new() } else { command.remove(0) };
        match &flag[..2.min(flag.len())] {
            "-n" => most = value.parse().ok().filter(|n| *n > 0).ok_or("-n needs a number")?,
            "-I" => place = Some(value),
            _ => return Err(format!("'{flag}' is not an option here, see: help xargs")),
        }
    }
    if command.is_empty() {
        command.push("echo".into());
    }
    let data = run.input()?;
    let text = String::from_utf8_lossy(&data).into_owned();
    let mut worst = 0;
    let mut go = |run: &mut Run, args: &[String]| {
        run.command(args);
        worst = worst.max(run.sh.status);
        run.check()
    };
    if let Some(place) = place {
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            let args: Vec<String> = command.iter().map(|a| a.replace(&place, line.trim())).collect();
            go(run, &args)?;
        }
    } else {
        let words: Vec<String> = text.split_whitespace().map(String::from).collect();
        if words.len() > MAX_WORDS {
            return Err("there are too many words".into());
        }
        for group in words.chunks(most.min(words.len().max(1))) {
            go(run, &[command.as_slice(), group].concat())?;
        }
    }
    Ok(worst)
}

pub fn shuf(run: &mut Run, args: &[String]) -> Res {
    let o = run.options(args, "n:e")?;
    let data = if o.has('e') { Vec::new() } else { run.inputs("shuf", &o.rest)? };
    let mut list: Vec<Vec<u8>> = if o.has('e') {
        o.rest.iter().map(|s| s.clone().into_bytes()).collect()
    } else {
        data.iter().flat_map(|(_, d)| all_lines(d)).map(<[u8]>::to_vec).collect()
    };
    let mut seed = run.os.micros() | 1;
    for i in (1..list.len()).rev() {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        list.swap(i, (seed % (i as u64 + 1)) as usize);
    }
    for l in list.iter().take(o.number('n', usize::MAX)?) {
        put_line(run, l)?;
    }
    Ok(0)
}

pub fn cmp(run: &mut Run, args: &[String]) -> Res {
    let [_, a, b] = args else { return Err("give it two files".into()) };
    let (x, y) = (run.read(a)?, run.read(b)?);
    match x.iter().zip(&y).position(|(a, b)| a != b) {
        Some(i) => {
            let line = x[..i].iter().filter(|b| **b == b'\n').count() + 1;
            say!(run, "{a} {b} differ: byte {}, line {line}", i + 1);
            Ok(1)
        }
        None if x.len() != y.len() => {
            say!(run, "{} ends first", if x.len() < y.len() { a } else { b });
            Ok(1)
        }
        None => Ok(0),
    }
}

pub fn diff(run: &mut Run, args: &[String]) -> Res {
    let o = run.options(args, "qu")?;
    let [a, b] = o.rest.as_slice() else { return Err("give it two files".into()) };
    let (x, y) = (run.read(a)?, run.read(b)?);
    if x == y {
        return Ok(0);
    }
    if o.has('q') {
        say!(run, "{a} and {b} differ");
        return Ok(1);
    }
    let (x, y) = (all_lines(&x), all_lines(&y));
    // Only the middle needs a comparison.
    let start = x.iter().zip(&y).take_while(|(a, b)| a == b).count();
    let end = x[start..].iter().rev().zip(y[start..].iter().rev()).take_while(|(a, b)| a == b).count();
    let (p, q) = (&x[start..x.len() - end], &y[start..y.len() - end]);
    if p.len() * q.len() > 16 << 20 {
        return Err("the files are too different to compare".into());
    }
    // Longest common part of p[i..] and q[j..], in lines.
    let wide = q.len() + 1;
    let mut table = vec![0u16; (p.len() + 1) * wide];
    for i in (0..p.len()).rev() {
        for j in (0..q.len()).rev() {
            table[i * wide + j] = if p[i] == q[j] {
                table[(i + 1) * wide + j + 1].saturating_add(1)
            } else {
                table[(i + 1) * wide + j].max(table[i * wide + j + 1])
            };
        }
        if i % 64 == 0 {
            run.check()?;
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < p.len() || j < q.len() {
        if i < p.len() && j < q.len() && p[i] == q[j] {
            (i, j) = (i + 1, j + 1);
            continue;
        }
        let (from_i, from_j) = (i, j);
        while i < p.len() || j < q.len() {
            if i < p.len() && j < q.len() && p[i] == q[j] {
                break;
            }
            if j == q.len() || i < p.len() && table[(i + 1) * wide + j] >= table[i * wide + j + 1] { i += 1 } else { j += 1 }
        }
        let place = |from: usize, to: usize| match to - from {
            0 => (start + from).to_string(),
            1 => (start + to).to_string(),
            _ => format!("{},{}", start + from + 1, start + to),
        };
        let kind = match (i > from_i, j > from_j) {
            (true, true) => 'c',
            (true, false) => 'd',
            _ => 'a',
        };
        say!(run, "{}", run.tint("36", &format!("{}{kind}{}", place(from_i, i), place(from_j, j))));
        for l in &p[from_i..i] {
            say!(run, "{}", run.tint("31", &format!("< {}", String::from_utf8_lossy(l))));
        }
        if kind == 'c' {
            say!(run, "---");
        }
        for l in &q[from_j..j] {
            say!(run, "{}", run.tint("32", &format!("> {}", String::from_utf8_lossy(l))));
        }
    }
    Ok(1)
}

pub fn hexdump(run: &mut Run, args: &[String]) -> Res {
    let o = run.options(args, "Cn:l:")?;
    let most = o.number('n', o.number('l', usize::MAX)?)?;
    for (_, data) in run.inputs("hexdump", &o.rest)? {
        for (i, part) in data[..data.len().min(most)].chunks(16).enumerate() {
            let hex: String = part.iter().enumerate().map(|(i, b)| format!("{}{b:02x}", if i % 2 == 0 { " " } else { "" })).collect();
            let text: String = part.iter().map(|b| if (32..127).contains(b) { *b as char } else { '.' }).collect();
            say!(run, "{:08x}:{hex:<40}  {text}", i * 16);
        }
    }
    Ok(0)
}

pub fn strings(run: &mut Run, args: &[String]) -> Res {
    let o = run.options(args, "n:")?;
    let least = o.number('n', 4)?.max(1);
    for (_, data) in run.inputs("strings", &o.rest)? {
        for part in data.split(|b| !(32..127).contains(b) && *b != b'\t').filter(|p| p.len() >= least) {
            put_line(run, part)?;
        }
    }
    Ok(0)
}

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64(run: &mut Run, args: &[String]) -> Res {
    let o = run.options(args, "dw:")?;
    let width = o.number('w', 76)?;
    for (_, data) in run.inputs("base64", &o.rest)? {
        if o.has('d') {
            let (mut bits, mut count, mut out) = (0u32, 0, Vec::new());
            for b in data.iter().filter(|b| !b.is_ascii_whitespace() && **b != b'=') {
                let v = BASE64.iter().position(|x| x == b).ok_or("that is not base64 text")?;
                bits = bits << 6 | v as u32;
                count += 6;
                if count >= 8 {
                    count -= 8;
                    out.push((bits >> count) as u8);
                }
            }
            run.emit(&out)?;
            continue;
        }
        let mut out = Vec::with_capacity(data.len() * 4 / 3 + 4);
        for part in data.chunks(3) {
            let v = part.iter().fold(0u32, |v, b| v << 8 | *b as u32) << (8 * (3 - part.len()));
            for i in 0..4 {
                out.push(if i <= part.len() { BASE64[(v >> (18 - 6 * i)) as usize & 63] } else { b'=' });
            }
        }
        for line in out.chunks(if width == 0 { usize::MAX } else { width }) {
            put_line(run, line)?;
        }
    }
    Ok(0)
}

pub fn sha256sum(run: &mut Run, args: &[String]) -> Res {
    for (name, data) in run.inputs("sha256sum", &args[1..])? {
        let mut sum = Sha256::new();
        sum.add(&data);
        let sum = sum.finish();
        say!(run, "{sum}  {}", if name.is_empty() { "-" } else { &name });
    }
    Ok(0)
}

/// The first 32 bits behind the point of a root of `n`.
const fn root_bits(n: u32, cube: bool) -> u32 {
    let n = n as u128;
    // The largest v with v^2 <= n * 2^64, or v^3 <= n * 2^96.
    let (mut low, mut high) = (0u128, 1 << 40);
    while low + 1 < high {
        let v = (low + high) / 2;
        let fits = if cube { v * v * v <= n << 96 } else { v * v <= n << 64 };
        if fits { low = v } else { high = v }
    }
    low as u32
}

/// SHA-256's constants: root bits of the first `N` primes. Made by the compiler.
const fn roots<const N: usize>(cube: bool) -> [u32; N] {
    let (mut out, mut found, mut n) = ([0; N], 0, 2);
    while found < N {
        let mut d = 2;
        while d * d <= n && n % d != 0 {
            d += 1;
        }
        if d * d > n {
            out[found] = root_bits(n, cube);
            found += 1;
        }
        n += 1;
    }
    out
}
const START: [u32; 8] = roots(false);
static ROUND: [u32; 64] = roots(true);

/// Whether the processor has BMI1 and BMI2. Asked once: `cpuid` is slow in a virtual machine.
#[cfg(target_arch = "x86_64")]
fn fast_rotate() -> bool {
    use core::sync::atomic::{AtomicU8, Ordering::Relaxed};
    static KNOWN: AtomicU8 = AtomicU8::new(0);
    match KNOWN.load(Relaxed) {
        0 => {
            #[allow(unused_unsafe)] // __cpuid became a safe function in newer toolchains
            let has = unsafe {
                use core::arch::x86_64::{__cpuid, __cpuid_count};
                __cpuid(0).eax >= 7 && __cpuid_count(7, 0).ebx & 0x108 == 0x108
            };
            KNOWN.store(1 + has as u8, Relaxed);
            has
        }
        known => known == 2,
    }
}

/// SHA-256 of data given in parts, such as a file read piece by piece.
pub struct Sha256 {
    h: [u32; 8],
    /// The start of a block that is not complete yet: `len % 64` bytes.
    part: [u8; 64],
    len: u64,
}

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256 {
    pub const fn new() -> Self {
        Sha256 { h: START, part: [0; 64], len: 0 }
    }

    pub fn add(&mut self, mut data: &[u8]) {
        let have = (self.len % 64) as usize;
        self.len += data.len() as u64;
        if have > 0 {
            let take = (64 - have).min(data.len());
            self.part[have..have + take].copy_from_slice(&data[..take]);
            data = &data[take..];
            if have + take < 64 {
                return;
            }
            let block = self.part;
            self.block(&block);
        }
        let blocks = data.chunks_exact(64);
        let rest = blocks.remainder();
        blocks.for_each(|b| self.block(b));
        self.part[..rest.len()].copy_from_slice(rest);
    }

    /// The sum in hexadecimal, as sha256sum prints it.
    pub fn finish(self) -> String {
        self.digest().iter().map(|v| format!("{v:02x}")).collect()
    }

    /// The sum as bytes.
    pub fn digest(mut self) -> [u8; 32] {
        let bits = (self.len * 8).to_be_bytes();
        let have = (self.len % 64) as usize;
        let mut tail = [0; 128];
        tail[..have].copy_from_slice(&self.part[..have]);
        tail[have] = 0x80;
        let end = if have < 56 { 64 } else { 128 };
        tail[end - 8..end].copy_from_slice(&bits);
        tail[..end].chunks_exact(64).for_each(|b| self.block(b));
        let mut out = [0; 32];
        out.chunks_exact_mut(4).zip(self.h).for_each(|(o, v)| o.copy_from_slice(&v.to_be_bytes()));
        out
    }

    fn block(&mut self, block: &[u8]) {
        #[cfg(target_arch = "x86_64")]
        if fast_rotate() {
            // SAFETY: the processor has these instructions, which use no vector registers.
            return unsafe { self.block_bmi(block) };
        }
        self.rounds(block);
    }

    /// The same, compiled for processors that rotate into another register.
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "bmi1,bmi2")]
    unsafe fn block_bmi(&mut self, block: &[u8]) {
        self.rounds(block);
    }

    #[inline(always)]
    fn rounds(&mut self, block: &[u8]) {
        let mut w = [0u32; 16];
        for (v, b) in w.iter_mut().zip(block.chunks_exact(4)) {
            *v = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        }
        // Each round changes two of the eight variables; giving the next round the
        // others under new names saves moving them.
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.h;
        macro_rules! round {
            ($a:ident $b:ident $c:ident $d:ident $e:ident $f:ident $g:ident $h:ident, $i:expr, $n:expr) => {
                if $i > 0 {
                    let (x, y) = (w[($n + 1) & 15], w[($n + 14) & 15]);
                    let s0 = x.rotate_right(7) ^ x.rotate_right(18) ^ x >> 3;
                    let s1 = y.rotate_right(17) ^ y.rotate_right(19) ^ y >> 10;
                    w[$n] = w[$n].wrapping_add(s0).wrapping_add(w[($n + 9) & 15]).wrapping_add(s1);
                }
                let s1 = $e.rotate_right(6) ^ $e.rotate_right(11) ^ $e.rotate_right(25);
                let choice = $g ^ $e & ($f ^ $g);
                let t1 = $h.wrapping_add(s1).wrapping_add(choice).wrapping_add(ROUND[$i + $n]).wrapping_add(w[$n]);
                let s0 = $a.rotate_right(2) ^ $a.rotate_right(13) ^ $a.rotate_right(22);
                $d = $d.wrapping_add(t1);
                $h = t1.wrapping_add(s0).wrapping_add($a & $b | $c & ($a | $b));
            };
        }
        for i in [0, 16, 32, 48] {
            round!(a b c d e f g h, i, 0);
            round!(h a b c d e f g, i, 1);
            round!(g h a b c d e f, i, 2);
            round!(f g h a b c d e, i, 3);
            round!(e f g h a b c d, i, 4);
            round!(d e f g h a b c, i, 5);
            round!(c d e f g h a b, i, 6);
            round!(b c d e f g h a, i, 7);
            round!(a b c d e f g h, i, 8);
            round!(h a b c d e f g, i, 9);
            round!(g h a b c d e f, i, 10);
            round!(f g h a b c d e, i, 11);
            round!(e f g h a b c d, i, 12);
            round!(d e f g h a b c, i, 13);
            round!(c d e f g h a b, i, 14);
            round!(b c d e f g h a, i, 15);
        }
        for (sum, v) in self.h.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *sum = sum.wrapping_add(v);
        }
    }
}
