//! Regular expressions for `grep` and `sed`. The time for a search grows only in
//! proportion to the pattern and the text, whatever they contain.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use alloc::format;

#[derive(Clone, Debug)]
enum Tree {
    Char(char),
    Any,
    Set(Set),
    Start,
    End,
    /// A word begins or ends here.
    Edge,
    Cat(Vec<Tree>),
    Or(Vec<Tree>),
    Repeat(Box<Tree>, u32, Option<u32>),
    Group(Box<Tree>, usize),
}

#[derive(Clone, Debug, Default)]
struct Set {
    not: bool,
    ranges: Vec<(char, char)>,
}

impl Set {
    fn has(&self, c: char) -> bool {
        self.ranges.iter().any(|(a, b)| (*a..=*b).contains(&c)) != self.not
    }
}

#[derive(Clone, Debug)]
enum Step {
    Char(char),
    Any,
    Set(Set),
    Start,
    End,
    Edge,
    Save(usize),
    Jump(usize),
    /// Try the first, then the second.
    Split(usize, usize),
    Done,
}

pub struct Regex {
    steps: Vec<Step>,
    /// The pattern, if it has no special characters.
    plain: Option<Vec<u8>>,
    ignore_case: bool,
    /// Bytes that a match can start with, unless it can be empty.
    first: Option<Box<[bool; 256]>>,
    /// Places already tried, one bit per step and position.
    seen: Vec<u64>,
    todo: Vec<Todo>,
}

enum Todo {
    Try(usize, usize),
    /// Put back an earlier value of a group's edge.
    Restore(usize, Option<usize>),
}

const MAX_STEPS: usize = 4000;
pub const GROUPS: usize = 10;
/// Start and end of the match, then of each group.
pub type Found = [Option<usize>; 2 * GROUPS];

struct Parser {
    text: Vec<char>,
    at: usize,
    /// `(`, `|`, `+`, `?` and `{` are special without a backslash.
    extended: bool,
    groups: usize,
    depth: usize,
}

impl Parser {
    /// Whether the special character `c` comes next. Skips it if so.
    fn special(&mut self, c: char) -> bool {
        let escaped = self.text.get(self.at) == Some(&'\\');
        let found = escaped != self.extended && self.text.get(self.at + escaped as usize) == Some(&c);
        if found {
            self.at += 1 + escaped as usize;
        }
        found
    }
    fn sees(&mut self, c: char) -> bool {
        let at = self.at;
        let found = self.special(c);
        self.at = at;
        found
    }

    fn any_of(&mut self) -> Result<Tree, String> {
        self.depth += 1;
        if self.depth > 20 {
            return Err("the pattern is nested too deeply".into());
        }
        let mut options = Vec::new();
        loop {
            let mut list = Vec::new();
            while self.at < self.text.len() && !self.sees('|') && !self.sees(')') {
                let one = self.one(list.is_empty())?;
                list.push(self.repeated(one)?);
            }
            options.push(Tree::Cat(list));
            if !self.special('|') {
                break;
            }
        }
        self.depth -= 1;
        Ok(if options.len() == 1 { options.remove(0) } else { Tree::Or(options) })
    }

    fn repeated(&mut self, mut tree: Tree) -> Result<Tree, String> {
        loop {
            let (min, max) = if self.text.get(self.at) == Some(&'*') {
                self.at += 1;
                (0, None)
            } else if self.special('+') {
                (1, None)
            } else if self.special('?') {
                (0, Some(1))
            } else if self.special('{') {
                let min = self.number();
                let max = if self.text.get(self.at) == Some(&',') {
                    self.at += 1;
                    self.number()
                } else {
                    min
                };
                let max = if min.is_none() && max.is_none() { return Err("'{' needs a number".into()) } else { max };
                if !self.special('}') {
                    return Err("a '}' is missing".into());
                }
                (min.unwrap_or(0), max)
            } else {
                return Ok(tree);
            };
            if min > 1000 || max.is_some_and(|m| m > 1000 || m < min) {
                return Err("the number of repetitions is out of range".into());
            }
            tree = Tree::Repeat(Box::new(tree), min, max);
        }
    }

    fn number(&mut self) -> Option<u32> {
        let start = self.at;
        while self.text.get(self.at).is_some_and(char::is_ascii_digit) {
            self.at += 1;
        }
        self.text[start..self.at].iter().collect::<String>().parse().ok()
    }

    fn one(&mut self, first: bool) -> Result<Tree, String> {
        if self.special('(') {
            self.groups += 1;
            let n = self.groups;
            let inside = self.any_of()?;
            if !self.special(')') {
                return Err("a ')' is missing".into());
            }
            return Ok(Tree::Group(Box::new(inside), n));
        }
        let c = self.text[self.at];
        self.at += 1;
        Ok(match c {
            '.' => Tree::Any,
            '^' if first || self.extended => Tree::Start,
            '$' if self.at == self.text.len() || self.sees('|') || self.sees(')') => Tree::End,
            '[' => Tree::Set(self.set()?),
            '*' if first => Tree::Char('*'),
            '+' | '?' if first && self.extended => return Err(format!("nothing to repeat before '{c}'")),
            '\\' => {
                let c = *self.text.get(self.at).ok_or("the pattern ends with a backslash")?;
                self.at += 1;
                let digits = [('0', '9')];
                let words = [('a', 'z'), ('A', 'Z'), ('0', '9'), ('_', '_')];
                let spaces = [(' ', ' '), ('\t', '\r')];
                let set = |not, ranges: &[(char, char)]| Tree::Set(Set { not, ranges: ranges.to_vec() });
                match c {
                    'd' | 'D' => set(c == 'D', &digits),
                    'w' | 'W' => set(c == 'W', &words),
                    's' | 'S' => set(c == 'S', &spaces),
                    'b' | '<' | '>' => Tree::Edge,
                    'n' => Tree::Char('\n'),
                    't' => Tree::Char('\t'),
                    c => Tree::Char(c),
                }
            }
            c => Tree::Char(c),
        })
    }

    fn set(&mut self) -> Result<Set, String> {
        let missing = "a ']' is missing";
        let mut set = Set::default();
        if self.text.get(self.at) == Some(&'^') {
            set.not = true;
            self.at += 1;
        }
        let start = self.at;
        loop {
            let c = *self.text.get(self.at).ok_or(missing)?;
            self.at += 1;
            if c == ']' && self.at - 1 > start {
                return Ok(set);
            }
            if c == '[' && self.text.get(self.at) == Some(&':') {
                let rest: String = self.text[self.at + 1..].iter().collect();
                let name = rest.split(":]").next().unwrap_or("");
                let ranges = class(name).ok_or_else(|| format!("[:{name}:] is not known"))?;
                set.ranges.extend_from_slice(ranges);
                self.at += name.chars().count() + 3;
                continue;
            }
            let dash = self.text.get(self.at) == Some(&'-') && self.text.get(self.at + 1).is_some_and(|c| *c != ']');
            let to = if dash { self.text[self.at + 1] } else { c };
            self.at += 2 * dash as usize;
            if to < c {
                return Err(format!("the range {c}-{to} is the wrong way round"));
            }
            set.ranges.push((c, to));
        }
    }
}

/// Characters of a named class, such as `[:alpha:]`.
pub fn class(name: &str) -> Option<&'static [(char, char)]> {
    Some(match name {
        "alpha" => &[('A', 'Z'), ('a', 'z')],
        "digit" => &[('0', '9')],
        "alnum" => &[('0', '9'), ('A', 'Z'), ('a', 'z')],
        "upper" => &[('A', 'Z')],
        "lower" => &[('a', 'z')],
        "space" => &[('\t', '\r'), (' ', ' ')],
        "blank" => &[('\t', '\t'), (' ', ' ')],
        "punct" => &[('!', '/'), (':', '@'), ('[', '`'), ('{', '~')],
        "xdigit" => &[('0', '9'), ('A', 'F'), ('a', 'f')],
        _ => return None,
    })
}

/// The character at `at` and its length. Bytes that are not text count as one.
fn char_at(text: &[u8], at: usize) -> Option<(char, usize)> {
    let b = *text.get(at)?;
    if b < 0x80 {
        return Some((b as char, 1));
    }
    let len = match b {
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        _ => 4,
    };
    let part = text.get(at..at + len).and_then(|p| core::str::from_utf8(p).ok());
    Some(part.and_then(|p| p.chars().next()).map_or(('\u{FFFD}', 1), |c| (c, len)))
}

fn is_word(b: Option<&u8>) -> bool {
    b.is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b >= 0x80)
}

/// Position of `what` in `text`.
pub fn find_bytes(text: &[u8], what: &[u8]) -> Option<usize> {
    let Some(&first) = what.first() else { return Some(0) };
    let mut from = 0;
    while let Some(i) = text[from..].iter().position(|b| *b == first) {
        let at = from + i;
        if text[at..].starts_with(what) {
            return Some(at);
        }
        from = at + 1;
    }
    None
}

impl Regex {
    pub fn new(pattern: &str, extended: bool, ignore_case: bool) -> Result<Self, String> {
        let special = |c: char| "\\.[]*^$".contains(c) || extended && "(){}|+?".contains(c);
        let plain = (!ignore_case && !pattern.contains(special)).then(|| pattern.as_bytes().to_vec());
        let text = if ignore_case { lower(pattern) } else { pattern.into() };
        let mut p = Parser { text: text.chars().collect(), at: 0, extended, groups: 0, depth: 0 };
        let tree = p.any_of()?;
        if p.at < p.text.len() {
            return Err("there is a ')' too many".into());
        }
        let mut r = Regex { steps: Vec::new(), plain, ignore_case, first: None, seen: Vec::new(), todo: Vec::new() };
        r.add(&Tree::Group(Box::new(tree), 0))?;
        r.steps.push(Step::Done);
        r.first = r.first_bytes();
        Ok(r)
    }

    fn first_bytes(&self) -> Option<Box<[bool; 256]>> {
        let mut first = Box::new([false; 256]);
        let mut known = vec![false; self.steps.len()];
        let mut todo = vec![0];
        while let Some(i) = todo.pop() {
            if core::mem::replace(&mut known[i], true) {
                continue;
            }
            let has = |c: char| match &self.steps[i] {
                Step::Char(want) => c == *want,
                Step::Set(set) => set.has(c),
                _ => false,
            };
            match &self.steps[i] {
                Step::Char(_) | Step::Set(_) => {
                    for b in 0..=255u8 {
                        let c = b as char;
                        first[b as usize] |= !b.is_ascii() || has(if self.ignore_case { c.to_ascii_lowercase() } else { c });
                    }
                }
                Step::Any | Step::End | Step::Done => return None,
                Step::Start | Step::Edge | Step::Save(_) => todo.push(i + 1),
                Step::Jump(to) => todo.push(*to),
                Step::Split(a, b) => todo.extend([*a, *b]),
            }
        }
        Some(first)
    }

    /// Matches only `text` itself.
    pub fn literal(text: &str, ignore_case: bool) -> Result<Self, String> {
        let escaped: String = text.chars().flat_map(|c| ["\\.[*^$".contains(c).then_some('\\'), Some(c)]).flatten().collect();
        let mut r = Self::new(&escaped, false, ignore_case)?;
        r.plain = (!ignore_case).then(|| text.as_bytes().to_vec());
        Ok(r)
    }

    fn add(&mut self, tree: &Tree) -> Result<(), String> {
        if self.steps.len() > MAX_STEPS {
            return Err("the pattern is too large".into());
        }
        match tree {
            Tree::Char(c) => self.steps.push(Step::Char(*c)),
            Tree::Any => self.steps.push(Step::Any),
            Tree::Set(s) => self.steps.push(Step::Set(s.clone())),
            Tree::Start => self.steps.push(Step::Start),
            Tree::End => self.steps.push(Step::End),
            Tree::Edge => self.steps.push(Step::Edge),
            Tree::Cat(list) => list.iter().try_for_each(|t| self.add(t))?,
            Tree::Group(t, n) => {
                if *n < GROUPS {
                    self.steps.push(Step::Save(2 * n));
                }
                self.add(t)?;
                if *n < GROUPS {
                    self.steps.push(Step::Save(2 * n + 1));
                }
            }
            Tree::Or(options) => {
                let mut ends = Vec::new();
                for (i, t) in options.iter().enumerate() {
                    let split = self.steps.len();
                    if i + 1 < options.len() {
                        self.steps.push(Step::Split(split + 1, 0));
                    }
                    self.add(t)?;
                    if i + 1 < options.len() {
                        ends.push(self.steps.len());
                        self.steps.push(Step::Jump(0));
                        self.steps[split] = Step::Split(split + 1, self.steps.len());
                    }
                }
                for e in ends {
                    self.steps[e] = Step::Jump(self.steps.len());
                }
            }
            Tree::Repeat(t, min, max) => {
                for _ in 0..*min {
                    self.add(t)?;
                }
                match max {
                    None => {
                        let split = self.steps.len();
                        self.steps.push(Step::Split(split + 1, 0));
                        self.add(t)?;
                        self.steps.push(Step::Jump(split));
                        self.steps[split] = Step::Split(split + 1, self.steps.len());
                    }
                    Some(max) => {
                        let mut splits = Vec::new();
                        for _ in *min..*max {
                            splits.push(self.steps.len());
                            self.steps.push(Step::Split(self.steps.len() + 1, 0));
                            self.add(t)?;
                        }
                        for s in splits {
                            self.steps[s] = Step::Split(s + 1, self.steps.len());
                        }
                    }
                }
            }
        }
        Ok(())
    }

    pub fn matches(&mut self, text: &[u8]) -> Result<bool, String> {
        if let Some(p) = &self.plain {
            return Ok(find_bytes(text, p).is_some());
        }
        Ok(self.find(text, 0)?.is_some())
    }

    /// The first match that starts at `from` or later.
    pub fn find(&mut self, text: &[u8], from: usize) -> Result<Option<Found>, String> {
        if let Some(p) = &self.plain {
            return Ok(find_bytes(&text[from..], p).map(|i| {
                let mut found = [None; 2 * GROUPS];
                (found[0], found[1]) = (Some(from + i), Some(from + i + p.len()));
                found
            }));
        }
        let cells = self.steps.len() * (text.len() + 1);
        if cells > 64 << 20 {
            return Err("a line is too long for this pattern".into());
        }
        let mut start = from;
        let mut clean = false;
        while start <= text.len() {
            if let Some(first) = &self.first {
                let Some(skip) = text[start..].iter().position(|b| first[*b as usize]) else { break };
                start += skip;
            }
            if !clean {
                self.seen.clear();
                self.seen.resize(cells / 64 + 1, 0);
                clean = true;
            }
            if let Some(found) = self.try_at(text, start) {
                return Ok(Some(found));
            }
            start += char_at(text, start).map_or(1, |c| c.1);
        }
        Ok(None)
    }

    fn try_at(&mut self, text: &[u8], start: usize) -> Option<Found> {
        let mut found: Found = [None; 2 * GROUPS];
        self.todo.clear();
        self.todo.push(Todo::Try(0, start));
        while let Some(next) = self.todo.pop() {
            let (mut step, mut at) = match next {
                Todo::Try(step, at) => (step, at),
                Todo::Restore(i, old) => {
                    found[i] = old;
                    continue;
                }
            };
            loop {
                let cell = step * (text.len() + 1) + at;
                if self.seen[cell / 64] >> (cell % 64) & 1 == 1 {
                    break;
                }
                self.seen[cell / 64] |= 1 << (cell % 64);
                let here = || {
                    let (c, len) = char_at(text, at)?;
                    Some((if self.ignore_case { c.to_ascii_lowercase() } else { c }, len))
                };
                let next = |ok: bool| ok.then_some((step + 1, at));
                let after = match &self.steps[step] {
                    Step::Char(want) => here().filter(|(c, _)| c == want).map(|(_, n)| (step + 1, at + n)),
                    Step::Any => here().map(|(_, n)| (step + 1, at + n)),
                    Step::Set(s) => here().filter(|(c, _)| s.has(*c)).map(|(_, n)| (step + 1, at + n)),
                    Step::Start => next(at == 0),
                    Step::End => next(at == text.len()),
                    Step::Edge => next(is_word(text.get(at)) != (at > 0 && is_word(text.get(at - 1)))),
                    Step::Save(i) => {
                        self.todo.push(Todo::Restore(*i, found[*i]));
                        found[*i] = Some(at);
                        next(true)
                    }
                    Step::Jump(to) => Some((*to, at)),
                    Step::Split(a, b) => {
                        self.todo.push(Todo::Try(*b, at));
                        Some((*a, at))
                    }
                    Step::Done => return Some(found),
                };
                match after {
                    Some(a) => (step, at) = a,
                    None => break,
                }
            }
        }
        None
    }
}

/// Small letters, except after a backslash, where they would mean something else.
fn lower(pattern: &str) -> String {
    let mut escaped = false;
    pattern
        .chars()
        .map(|c| {
            let keep = escaped;
            escaped = c == '\\' && !escaped;
            if keep { c } else { c.to_ascii_lowercase() }
        })
        .collect()
}

/// Match a whole name against a pattern with `*`, `?` and `[...]`. Characters
/// marked true stand for themselves.
pub fn wild(pattern: &[(char, bool)], name: &[char]) -> bool {
    let (mut p, mut n) = (0, 0);
    let mut star = None;
    loop {
        let fits = match pattern.get(p) {
            Some(('*', false)) => {
                star = Some((p, n));
                p += 1;
                continue;
            }
            None if n == name.len() => return true,
            None => None,
            Some(&(c, literal)) => match (c, literal, name.get(n)) {
                (_, _, None) => None,
                ('?', false, Some(_)) => Some(p + 1),
                ('[', false, Some(&x)) => match wild_set(&pattern[p + 1..], x) {
                    Some((true, len)) => Some(p + 1 + len),
                    Some((false, _)) => None,
                    None => (x == '[').then_some(p + 1),
                },
                (c, _, Some(x)) => (c == *x).then_some(p + 1),
            },
        };
        match (fits, star) {
            (Some(next), _) => (p, n) = (next, n + 1),
            // Let the last star take one more character.
            (None, Some((at, from))) if from < name.len() => {
                star = Some((at, from + 1));
                (p, n) = (at + 1, from + 1);
            }
            _ => return false,
        }
    }
}

/// Whether `x` is in the set, and the length of the set with its `]`.
fn wild_set(set: &[(char, bool)], x: char) -> Option<(bool, usize)> {
    let not = matches!(set.first(), Some(('!' | '^', false)));
    let first = not as usize;
    let end = first + 1 + set.get(first + 1..)?.iter().position(|c| *c == (']', false))?;
    let (mut i, mut found) = (first, false);
    while i < end {
        let a = set[i].0;
        let range = i + 2 < end && set[i + 1].0 == '-';
        let b = if range { set[i + 2].0 } else { a };
        found |= (a..=b).contains(&x);
        i += if range { 3 } else { 1 };
    }
    Some((found != not, end + 1))
}

/// Whether a name matches a pattern with wildcards.
pub fn fits(wanted: &str, name: &str, ignore_case: bool) -> bool {
    let change = |s: &str| if ignore_case { s.to_lowercase() } else { s.into() };
    wild(&pattern(&change(wanted)), &change(name).chars().collect::<Vec<_>>())
}

fn pattern(text: &str) -> Vec<(char, bool)> {
    text.chars().map(|c| (c, false)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(pattern: &str, text: &str) -> Option<String> {
        let mut r = Regex::new(pattern, true, false).unwrap();
        let f = r.find(text.as_bytes(), 0).unwrap()?;
        Some(text[f[0].unwrap()..f[1].unwrap()].into())
    }

    #[test]
    fn patterns() {
        for (pattern, text, want) in [
            ("b+", "abbbc", Some("bbb")),
            ("^a.c$", "abc", Some("abc")),
            ("^b", "ab", None),
            ("a|bc|d", "xbc", Some("bc")),
            ("(ab)*c", "ababc", Some("ababc")),
            ("[0-9]{2,3}", "a1b2345", Some("234")),
            ("[^a-y]", "abz", Some("z")),
            ("[[:upper:]]+", "abCDe", Some("CD")),
            ("[]x]", "]", Some("]")),
            (r"\bcat\b", "concat cat", Some("cat")),
            (r"\d+\.\d*", "pi 3.14", Some("3.14")),
            ("a.b", "a\u{e9}b", Some("a\u{e9}b")),
            ("(a*)*b", "aaac", None),
            ("", "x", Some("")),
            ("a{0,2}", "aaa", Some("aa")),
            ("x?y", "xxy", Some("xy")),
            ("(a|ab)(c|bcd)", "abcd", Some("abcd")),
        ] {
            assert_eq!(found(pattern, text).as_deref(), want, "{pattern} in {text}");
        }
        for bad in ["(", "a)", "[a", "*a+?{", "+", "a{5,2}", "\\", "a{999}{999}", "[[:nope:]]"] {
            assert!(Regex::new(bad, true, false).is_err(), "{bad}");
        }
    }

    #[test]
    fn basic_patterns_need_backslashes() {
        let go = |p: &str, t: &str| Regex::new(p, false, true).unwrap().matches(t.as_bytes()).unwrap();
        assert!(go("a+(b)", "xA+(B)") && !go("a+", "aa"));
        assert!(go(r"\(ab\)\{2\}", "abAB") && go(r"a\|b", "b") && go(r"\S", "x") && !go(r"\S", " "));
    }

    #[test]
    fn hard_patterns_are_fast() {
        let text = "a".repeat(5000);
        assert_eq!(found("(a|aa)+$b", &text), None);
        assert_eq!(found("(a*)*(a*)*(a*)*b", &text), None);
    }

    #[test]
    fn wildcards() {
        for (p, name, want) in [
            ("*.rs", "main.rs", true),
            ("*.rs", "main.rst", false),
            ("a*b*c", "axxbyybzc", true),
            ("?[a-c]?", "xbz", true),
            ("[!x]*", "xy", false),
            ("*", "", true),
            ("[", "[", true),
            ("a", "ab", false),
            ("**a", "bba", true),
        ] {
            let name: Vec<char> = name.chars().collect();
            assert_eq!(wild(&pattern(p), &name), want, "{p} {name:?}");
        }
        let slow: Vec<char> = vec!['a'; 3000];
        assert!(!wild(&pattern(&("*aa".repeat(20) + "b")), &slow));
    }
}
