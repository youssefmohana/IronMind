//! Options of a command, such as `-l` or `-n 5`.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

pub struct Options {
    set: Vec<(char, String)>,
    pub rest: Vec<String>,
}

impl Options {
    /// `flags` lists the letters that are allowed. A `:` follows those that need
    /// a value. `-5` is the same as `-n 5` if `n` is allowed.
    pub fn new(args: &[String], flags: &str) -> Result<Self, String> {
        let mut o = Options { set: Vec::new(), rest: Vec::new() };
        let mut list = args[1..].iter();
        while let Some(a) = list.next() {
            if a == "--" {
                o.rest.extend(list.cloned());
                break;
            }
            let Some(letters) = a.strip_prefix('-').filter(|l| !l.is_empty()) else {
                o.rest.push(a.clone());
                continue;
            };
            if flags.contains("n:") && letters.bytes().all(|b| b.is_ascii_digit()) {
                o.set.push(('n', letters.into()));
                continue;
            }
            for (i, c) in letters.char_indices() {
                let unknown = || format!("'{a}' is not an option here, see: help {}", args[0]);
                let at = flags.find(c).filter(|_| c != ':').ok_or_else(unknown)?;
                if !flags[at + 1..].starts_with(':') {
                    o.set.push((c, String::new()));
                    continue;
                }
                let here = &letters[i + c.len_utf8()..];
                let value = if here.is_empty() { list.next().cloned() } else { Some(here.into()) };
                o.set.push((c, value.ok_or_else(|| format!("-{c} needs a value"))?));
                break;
            }
        }
        Ok(o)
    }

    pub fn has(&self, c: char) -> bool {
        self.set.iter().any(|s| s.0 == c)
    }
    pub fn get(&self, c: char) -> Option<&str> {
        self.set.iter().rev().find(|s| s.0 == c).map(|s| s.1.as_str())
    }
    pub fn all(&self, c: char) -> impl Iterator<Item = &str> {
        self.set.iter().filter(move |s| s.0 == c).map(|s| s.1.as_str())
    }
    pub fn number(&self, c: char, default: usize) -> Result<usize, String> {
        self.get(c).map_or(Ok(default), |v| v.parse().map_err(|_| format!("-{c} needs a number, not '{v}'")))
    }
}
